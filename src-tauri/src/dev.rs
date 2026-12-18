//! 开发 / 测试用的小钩子（只在开发版里有，打包好的应用里没有）。环境变量 WR_DEV_EVAL 指向一个文件夹时，每隔一会儿看一眼里面：
//!
//! - `<窗口>__<编号>.js`：拿到那个窗口里执行一次再删掉（比如 `manager__import.js`）。脚本里用
//!   `window.__wr.invoke('dev_result', { id, value })` 交回结果（写到 `out/<编号>.json`），
//!   或者 `window.__wr.invoke('dev_log', { msg })` 往应用的标准错误输出里写一行。
//! - `core__<编号>.json`：`{ "op": …, "arg": … }`，在 core 线程上做一件事（读状态、点菜单、按快捷键、假装锁屏……），
//!   结果写到 `out/<编号>.json`：`{ "ok": true, "value": … }` 或 `{ "ok": false, "error": "…" }`。
//!
//! 端到端自检（`scripts/e2e.mjs`）就是靠这两样，不动鼠标键盘、像用户一样把页面上的流程走一遍，再核对数据。
//! 没设这个环境变量时什么也不做。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::Manager;

use crate::core::Core;
use crate::mac::SystemEvent;
use crate::timers::Timer;

const POLL_MS: u64 = 300;

/// 自检时「隐身」（只在开发版）：环境变量 WR_INVISIBLE=1 时，所有窗口全透明、鼠标点击穿过去，
/// 不抢焦点、不在 Dock 和菜单栏露面——自检照常跑，用户的屏幕上看不到（2026-12-19 用户要的：测试别占他的屏幕）。
/// 给 GitHub 首页截图（scripts/readme/capture.mjs）时不能用它，那要真的画出来。
pub fn invisible() -> bool {
    cfg!(debug_assertions) && std::env::var("WR_INVISIBLE").is_ok_and(|v| v == "1")
}

/// 隐身模式：每隔一小会儿把所有窗口（包括刚建、还没显示的）设成全透明、鼠标穿透
pub fn start_invisible(app: &tauri::AppHandle) {
    if !invisible() {
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new().name("invisible".into()).spawn(move || loop {
        crate::mac::on_main(&app, |mtm| crate::mac::make_windows_invisible(mtm));
        std::thread::sleep(std::time::Duration::from_millis(30));
    });
}

fn dev_dir() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var_os("WR_DEV_EVAL").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// 编号只许是字母、数字、横线、下划线（拿来当文件名）
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn write_out(dir: &Path, id: &str, result: &Value) {
    if !valid_id(id) {
        return;
    }
    let out = dir.join("out");
    let _ = std::fs::create_dir_all(&out);
    // 先写到临时文件再改名：测试脚本不会读到写了一半的结果
    let tmp = out.join(format!(".{id}.tmp"));
    if std::fs::write(&tmp, serde_json::to_vec(result).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, out.join(format!("{id}.json")));
    }
}

impl Core {
    pub fn dev_start(&mut self) {
        if dev_dir().is_some() {
            self.timers.set(Timer::DevEval, POLL_MS);
        }
    }

    pub fn dev_poll(&mut self) {
        let Some(dir) = dev_dir() else { return };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        files.retain(|p| p.extension().is_some_and(|e| e == "js" || e == "json"));
        files.sort();
        for path in files {
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
            let Some((label, rest)) = name.split_once("__") else { continue };
            if label == "core" {
                let Some(id) = rest.strip_suffix(".json") else { continue };
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let _ = std::fs::remove_file(&path);
                let request: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let op = request.get("op").and_then(Value::as_str).unwrap_or("").to_string();
                let result = match self.dev_core(&op, request.get("arg").unwrap_or(&Value::Null)) {
                    Ok(value) => json!({ "ok": true, "value": value }),
                    Err(error) => json!({ "ok": false, "error": error }),
                };
                write_out(&dir, id, &result);
                continue;
            }
            if !name.ends_with(".js") {
                continue;
            }
            let Some(win) = self.app.get_webview_window(label) else { continue };
            let script = std::fs::read_to_string(&path).unwrap_or_default();
            let _ = std::fs::remove_file(&path);
            eprintln!("[dev] 执行 {name}");
            if let Err(err) = win.eval(&script) {
                eprintln!("[dev] {name}: {err}");
            }
        }
        if !self.quitting {
            self.timers.set(Timer::DevEval, POLL_MS);
        }
    }

    /// 测试脚本要 core 线程做的一件事
    fn dev_core(&mut self, op: &str, arg: &Value) -> Result<Value, String> {
        let text = || arg.as_str().map(str::to_string).ok_or_else(|| format!("{op}: 要一个字符串参数"));
        match op {
            // 管理窗口拿到的那一整份状态，外加此刻开着哪些窗口
            "state" => {
                let all = self.app.webview_windows();
                let mut windows: Vec<String> = all.keys().cloned().collect();
                windows.sort();
                let mut visible: Vec<String> =
                    all.iter().filter(|(_, w)| w.is_visible().unwrap_or(false)).map(|(k, _)| k.clone()).collect();
                visible.sort();
                Ok(json!({
                    "state": self.build_state(),
                    "windows": windows,
                    "visible": visible,
                    "speechBusy": self.speech_busy(),
                    // 阅读带在哪个弹幕窗口里
                    "bookHost": self.overlay.book_host,
                    "hover": self.overlay.hover.as_ref().map(|h| json!({ "token": h.token, "cardId": h.card_id })),
                    "quitting": self.quitting,
                }))
            }
            // 点菜单栏菜单里的一项（`tray:toggle`、`tray:snooze:30`……）或者应用菜单（`settings`、`quit`）
            "menu" => {
                self.on_menu(&text()?);
                Ok(Value::Null)
            }
            // 按一下全局快捷键（`toggle`、`familiar`、`bookToggle`、`bookBack`、`bookForward`）
            "shortcut" => {
                self.on_shortcut(&text()?);
                Ok(Value::Null)
            }
            // 假装锁屏 / 解锁 / 睡眠 / 醒来 / 屏幕变了
            "system" => {
                let event = match text()?.as_str() {
                    "lock" => SystemEvent::Lock,
                    "unlock" => SystemEvent::Unlock,
                    "suspend" => SystemEvent::Suspend,
                    "resume" => SystemEvent::Resume,
                    "displays" => SystemEvent::Displays,
                    other => return Err(format!("不认识的系统事件 {other}")),
                };
                self.on_system(event);
                Ok(Value::Null)
            }
            // 冒充弹幕层报一件事：`{ "name": "part", "arg": { "id": 卡片, "part": "word" } }`、`{ "name": "shown", "arg": 卡片 }`……
            "overlay" => {
                let label = self.overlay.entries.first().map(|e| e.label.clone()).ok_or("没有弹幕窗口")?;
                let name = arg.get("name").and_then(Value::as_str).ok_or("overlay: 要 name")?.to_string();
                self.overlay_message(&label, &name, vec![arg.get("arg").cloned().unwrap_or(Value::Null)]);
                Ok(Value::Null)
            }
            // 冒充「鼠标在阅读带上停住了」：`{ "top", "bottom", "seqs": [看得见的小段] }`；null 是移开了
            // 划词查词：当作别的应用里选中了这段文字（快捷键用 "shortcut": "lookup"）
            "fakeSelection" => {
                self.select.fake = arg.as_str().map(str::to_string);
                Ok(Value::Null)
            }
            // 冒充在别的应用里用鼠标选了字
            "selectGesture" => {
                self.select_gesture((600.0, 300.0), true, false);
                Ok(Value::Null)
            }
            "bookHold" => {
                let session = self.overlay.book.as_ref().map(|b| b.session).ok_or("没在读书")?;
                if arg.is_null() {
                    self.lookup_on_book_hold(session, None);
                    return Ok(Value::Null);
                }
                let num = |key: &str| arg.get(key).and_then(Value::as_f64).ok_or(format!("bookHold: 要 {key}"));
                let seqs = arg.get("seqs").and_then(Value::as_array).ok_or("bookHold: 要 seqs")?;
                let seqs = seqs.iter().filter_map(Value::as_i64).collect();
                self.lookup_on_book_hold(session, Some(crate::lookup::Hold { top: num("top")?, bottom: num("bottom")?, seqs }));
                Ok(Value::Null)
            }
            // 立刻把数据写到磁盘上（平时是攒一会儿再写）
            "flush" => {
                self.flush_all();
                Ok(Value::Null)
            }
            // 改设置（和设置页一样走校验）
            "settings" => {
                self.update_settings(arg);
                Ok(json!(self.settings.value))
            }
            _ => Err(format!("不认识的操作 {op}")),
        }
    }
}

/// 测试脚本往标准错误输出写一行（只有开发版、设了 WR_DEV_EVAL 才写）
#[tauri::command]
pub fn dev_log(msg: String) {
    if dev_dir().is_some() {
        eprintln!("[dev] {msg}");
    }
}

/// 测试脚本交回一个结果（写到 WR_DEV_EVAL/out/<id>.json）
#[tauri::command]
pub fn dev_result(id: String, value: Value) {
    if let Some(dir) = dev_dir() {
        write_out(&dir, &id, &value);
    }
}
