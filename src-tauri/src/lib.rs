//! While Reader 应用本体（原 Electron 主进程 `src/main/*.js`）。
//!
//! 结构：所有状态都在一个 `Core` 里，由一条专门的线程（core 线程）独占，像 JS 的事件循环一样一件一件处理消息：
//! 页面发来的调用、菜单栏和快捷键、定时器到点、后台工作做完……（见 `core.rs`）。
//! 各部分（弹幕窗口、引擎、朗读……）各占一个文件，状态是 `Core` 的一个字段，方法写成 `impl Core`，互相直接调用。
//! 窗口、菜单这些系统的东西在主线程上，core 线程要用时送过去（`mac::on_main`）；主线程只往 core 线程发消息，从不等它，
//! 这样两边不会互相卡住。

mod audio_watch;
mod ax;
mod core;
mod dev;
mod dict;
mod engine;
mod helpers;
mod inbox_watch;
mod ipc;
mod lookup;
mod lookup_words;
mod mac;
mod manager;
mod online_voice;
mod overlay;
mod reader_host;
mod select;
mod settings_store;
mod shortcuts;
mod speech;
mod timers;
mod touchbar;
mod tray;
mod updater;
mod wordlists;

use std::path::PathBuf;
use std::sync::mpsc;

use tauri::RunEvent;

pub use crate::core::{Core, Msg, Tx};

/// 数据放在哪：和 Electron 版一样是 `~/Library/Application Support/While Reader`，老用户的词库、进度、设置原样接着用。
/// 开发 / 测试时可以用环境变量 WR_USER_DATA 指到别处，不碰真实数据。
fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WR_USER_DATA").filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(dir);
        return if dir.is_absolute() {
            dir
        } else {
            std::env::current_dir().unwrap_or_default().join(dir)
        };
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library").join("Application Support").join("While Reader")
}

pub fn run() {
    #[cfg(debug_assertions)]
    mac::log_objc_exceptions();
    let (tx, rx) = mpsc::channel::<Msg>();
    let tx = Tx::new(tx);
    let second = tx.clone();
    let menu_tx = tx.clone();
    let window_tx = tx.clone();
    let setup_tx = tx.clone();
    let run_tx = tx.clone();
    let crash_tx = tx.clone();

    let mut builder = tauri::Builder::default();
    // 只许开一个：再打开一次等于把管理窗口叫出来。
    // 用 WR_USER_DATA 指到别处的（开发、测试用的）不受这个限制，免得和正在用的那个互相顶掉
    if std::env::var_os("WR_USER_DATA").is_none_or(|v| v.is_empty()) {
        builder = builder.plugin(tauri_plugin_single_instance::init(move |_app, _args, _cwd| {
            second.call(|core| core.show_manager(None));
        }));
    }
    // 自动更新插件：自己用的那一版（google-tts）不装它，公开版的更新就换不掉它
    if !updater::DISABLED_BUILD {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let app = builder
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(tx.clone())
        .invoke_handler(tauri::generate_handler![
            ipc::ipc,
            ipc::read_xlsx,
            ipc::pdf_asset,
            ipc::import_book,
            ipc::lookup_msg,
            dev::dev_log,
            dev::dev_result
        ])
        // 页面要摄像头、麦克风、定位这些权限一律不给：自己的页面用不着，嵌进来的查词页面是别的程序的
        .on_permission_request(|_, _| tauri::webview::PermissionResponse::Deny)
        // 页面进程崩了：交给 core 收拾（不设的话 Tauri 只会把页面重新加载一遍）
        .on_web_content_process_terminate(move |webview| {
            let label = webview.label().to_string();
            crash_tx.call(move |core| core.on_page_gone(&label));
        })
        .on_menu_event(move |_app, event| {
            let id = event.id().0.clone();
            menu_tx.call(move |core| core.on_menu(&id));
        })
        .on_window_event(move |window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let label = window.label().to_string();
                window_tx.call(move |core| core.on_window_destroyed(&label));
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            dev::start_invisible(&handle);
            let dir = data_dir();
            let args: Vec<String> = std::env::args().skip(1).collect();
            let tx = setup_tx.clone();
            // 系统通知（锁屏、睡眠、屏幕变化）：在主线程上登记，来了就转给 core 线程
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                let tx = tx.clone();
                mac::watch_system(mtm, move |event| tx.call(move |core| core.on_system(event)));
                // 划词查词：盯着别的应用里的鼠标（选中文字后冒小按钮、点别处收掉查词窗口）
                select::watch_input(mtm, setup_tx.clone());
            }
            std::thread::Builder::new().name("core".into()).spawn(move || {
                let mut core = Core::new(handle, tx, dir);
                core.start(&args);
                core.run(rx);
            })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("While Reader 启动失败");

    app.run(move |_app, event| match event {
        // 关掉管理窗口不退出：应用继续待在菜单栏里飘弹幕。真要退出走 core 的 quit（它收完尾自己调 exit）
        RunEvent::ExitRequested { code, api, .. } => {
            if code.is_none() {
                api.prevent_exit();
            }
        }
        // 点 Dock 图标
        RunEvent::Reopen { .. } => run_tx.call(|core| core.show_manager(None)),
        // 系统要关机、注销等直接结束应用的情况：最后再把数据写一遍（最多等两秒）
        RunEvent::Exit => {
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            run_tx.call(move |core| {
                core.flush_all();
                let _ = done_tx.send(());
            });
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
        _ => {}
    });
}
