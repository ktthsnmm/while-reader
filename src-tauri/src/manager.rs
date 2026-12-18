//! 词库管理 / 设置窗口（原 `src/main/manager-window.js`），和应用菜单（原 main.js 的 buildAppMenu）。
//!
//! macOS 上应用平时只待在菜单栏（没有 Dock 图标），这样弹幕窗口才不会出现在 ⌘Tab 里。
//! 但管理窗口打开时用户往往要在浏览器和它之间来回切（复制单词过来粘贴），
//! 所以窗口打开期间临时显示 Dock 图标，关掉后再藏起来。

use wr_core::i18n::tr;
use serde_json::Value;
use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::webview::PageLoadEvent;
use tauri::{ActivationPolicy, AppHandle, LogicalPosition, Manager, TitleBarStyle, WebviewUrl, WebviewWindowBuilder};

use crate::core::Core;
use crate::timers::Timer;

pub const LABEL: &str = "manager";

const BRIDGE: &str = concat!(include_str!("../bridge/common.js"), include_str!("../bridge/manager.js"));

#[derive(Default)]
pub struct ManagerState {
    /// 窗口打开后跳到哪个页面（页面加载完会来取一次）
    pub pending_view: Option<String>,
}

impl Core {
    pub fn manager_open(&self) -> bool {
        self.app.get_webview_window(LABEL).is_some()
    }

    /// 打开管理窗口；`view` 是打开后跳到哪个页面，比如 'settings'
    pub fn show_manager(&mut self, view: Option<String>) {
        if self.quitting {
            return;
        }
        if let Some(win) = self.app.get_webview_window(LABEL) {
            if win.is_minimized().unwrap_or(false) {
                let _ = win.unminimize();
            }
            let _ = win.show();
            if !crate::dev::invisible() {
                let _ = win.set_focus();
            }
            if let Some(view) = view {
                self.manager_send(serde_json::json!({ "type": "navigate", "view": view }));
            }
            return;
        }
        self.manager.pending_view = view;
        self.timers.clear(&Timer::DockHide);
        // 自检隐身时不出 Dock 图标、不把应用切到前台
        if !crate::dev::invisible() {
            let _ = self.app.set_activation_policy(ActivationPolicy::Regular);
        }

        let lookup_tx = self.tx.clone();
        let lookup_origin = crate::lookup::lookup_origin();
        let result = WebviewWindowBuilder::new(&self.app, LABEL, WebviewUrl::App("renderer/manager/index.html".into()))
            .title("While Reader")
            .inner_size(1040.0, 700.0)
            .min_inner_size(860.0, 560.0)
            .center()
            .visible(false)
            .title_bar_style(TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(LogicalPosition::new(18.0, 18.0))
            .initialization_script_for_all_frames(crate::helpers::lang_script())
            .initialization_script(BRIDGE)
            // 拖进窗口的文件交给页面自己处理（和 Electron 一样走网页的拖放事件）
            .disable_drag_drop_handler()
            // 页面自己不能跳走；嵌在读书页里的查词页面只能待在课堂播放器的查词页面上（想打开播放器的话替它打开）。
            // 这里分不出是窗口本身还是里面的框架要跳，所以两条规则合在一起：自己的页面、空白页、查词页面
            .on_navigation(move |url| {
                url.scheme() == "tauri"
                    || url.as_str() == "about:blank"
                    || url.as_str() == "about:srcdoc"
                    || crate::lookup::frame_may_go(&lookup_tx, &lookup_origin, url.as_str())
            })
            // 页面加载好了再显示，免得先闪一下白
            .on_page_load(|win, payload| {
                if payload.event() == PageLoadEvent::Finished {
                    let _ = win.show();
                    if !crate::dev::invisible() {
                        let _ = win.set_focus();
                    }
                }
            })
            .build();
        if let Err(err) = result {
            eprintln!("[manager] {err}");
        }
    }

    /// 页面加载完会来取一次：窗口是为了打开哪个页面而创建的
    pub fn manager_take_pending_view(&mut self) -> Value {
        self.manager.pending_view.take().map(Value::String).unwrap_or(Value::Null)
    }

    pub fn manager_send(&self, payload: Value) {
        self.emit_to(LABEL, "wr:event", &payload);
    }

    pub fn manager_closed(&mut self) {
        // 稍等一下再藏 Dock 图标
        self.timers.set(Timer::DockHide, 1200);
    }

    pub fn manager_hide_dock(&mut self) {
        if !self.manager_open() {
            let _ = self.app.set_activation_policy(ActivationPolicy::Accessory);
        }
    }
}

/// 应用菜单：没有它的话 ⌘C / ⌘V 在页面里都不管用
pub fn build_app_menu(app: &AppHandle) {
    let build = || -> tauri::Result<Menu<tauri::Wry>> {
        let name = "While Reader";
        let about = AboutMetadata {
            name: Some(name.into()),
            version: Some(app.package_info().version.to_string()),
            credits: Some(tr("弹幕背词", "Learn vocabulary with floating words").into()),
            ..Default::default()
        };
        let app_menu = Submenu::with_items(
            app,
            name,
            true,
            &[
                &PredefinedMenuItem::about(app, Some(&wr_core::trf!("关于 {name}", "About {name}")), Some(about))?,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, "settings", tr("设置…", "Settings…"), true, Some("Command+,"))?,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::hide(app, Some(&wr_core::trf!("隐藏 {name}", "Hide {name}")))?,
                &PredefinedMenuItem::hide_others(app, Some(tr("隐藏其他", "Hide Others")))?,
                &PredefinedMenuItem::show_all(app, Some(tr("全部显示", "Show All")))?,
                &PredefinedMenuItem::separator(app)?,
                // 退出要先收尾，所以不用系统现成的「退出」
                &MenuItem::with_id(app, "quit", wr_core::trf!("退出 {name}", "Quit {name}"), true, Some("Command+Q"))?,
            ],
        )?;
        let edit_menu = Submenu::with_items(
            app,
            tr("编辑", "Edit"),
            true,
            &[
                &PredefinedMenuItem::undo(app, Some(tr("撤销", "Undo")))?,
                &PredefinedMenuItem::redo(app, Some(tr("重做", "Redo")))?,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::cut(app, Some(tr("剪切", "Cut")))?,
                &PredefinedMenuItem::copy(app, Some(tr("复制", "Copy")))?,
                &PredefinedMenuItem::paste(app, Some(tr("粘贴", "Paste")))?,
                &PredefinedMenuItem::select_all(app, Some(tr("全选", "Select All")))?,
            ],
        )?;
        let window_menu = Submenu::with_items(
            app,
            tr("窗口", "Window"),
            true,
            &[
                &PredefinedMenuItem::minimize(app, Some(tr("最小化", "Minimize")))?,
                &PredefinedMenuItem::close_window(app, Some(tr("关闭窗口", "Close Window")))?,
            ],
        )?;
        Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])
    };
    match build() {
        Ok(menu) => {
            let _ = app.set_menu(menu);
        }
        Err(err) => eprintln!("[menu] {err}"),
    }
}
