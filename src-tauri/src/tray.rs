//! 菜单栏图标和菜单（原 `src/main/tray.js`）。点菜单里的项目由 `on_menu`（core.rs）按 id 转到这里。

use wr_core::i18n::tr;
use serde_json::{json, Value};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::Wry;

use crate::core::Core;
use crate::shortcuts::to_hotkey;
use crate::timers::Timer;

const FREQUENCY_PRESETS: &[((&str, &str), f64)] = &[
    (("偶尔（约 180 秒一条）", "Occasional (about 1 every 180 s)"), 180.0),
    (("稀疏（约 15 秒一条）", "Sparse (about 1 every 15 s)"), 15.0),
    (("适中（约 6 秒一条）", "Moderate (about 1 every 6 s)"), 6.0),
    (("密集（约 3 秒一条）", "Dense (about 1 every 3 s)"), 3.0),
];
const SNOOZE_PRESETS: &[((&str, &str), i64)] = &[
    (("15 分钟", "15 minutes"), 15),
    (("30 分钟", "30 minutes"), 30),
    (("1 小时", "1 hour"), 60),
    (("2 小时", "2 hours"), 120),
];

// 文件名以 Template 结尾的那种：macOS 会按菜单栏的明暗自动着色（用 @2x 的，菜单栏上按 18 点高显示）
const ICON_ON: &[u8] = include_bytes!("../../assets/tray/trayTemplate@2x.png");
const ICON_OFF: &[u8] = include_bytes!("../../assets/tray/trayOffTemplate@2x.png");

#[derive(Default)]
pub struct TrayState {
    pub tray: Option<TrayIcon>,
    icon_state: Option<bool>,
}

/// 时:分
fn clock(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

fn shorten(text: &str, max: usize) -> String {
    if wr_core::js::char_count(text) > max {
        format!("{}…", wr_core::js::char_slice(text, max))
    } else {
        text.to_string()
    }
}

fn percent(progress: &Value) -> String {
    let n = wr_core::js::number(Some(progress)).unwrap_or(0.0);
    format!("{}%", wr_core::js::round(n * 100.0))
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

enum Item {
    Label(String),
    Action(String, String, Option<String>),
    Check(String, String, bool, Option<String>, bool),
    Separator,
    Sub(String, bool, Vec<Item>),
}

impl Core {
    pub fn tray_create(&mut self) {
        let running = self.engine_status()["state"] == "running";
        let menu = match self.tray_menu() {
            Ok(menu) => menu,
            Err(err) => {
                eprintln!("[tray] {err}");
                return;
            }
        };
        let icon = Image::from_bytes(if running { ICON_ON } else { ICON_OFF });
        let mut builder = TrayIconBuilder::with_id("main").tooltip("While Reader").menu(&menu).show_menu_on_left_click(true);
        if let Ok(icon) = icon {
            builder = builder.icon(icon).icon_as_template(true);
        }
        match builder.build(&self.app) {
            Ok(tray) => {
                // 自检隐身：菜单栏上不露图标（菜单的动作自检直接调，不靠点图标）
                if crate::dev::invisible() {
                    let _ = tray.set_visible(false);
                }
                self.tray.tray = Some(tray);
                self.tray.icon_state = Some(running);
            }
            Err(err) => eprintln!("[tray] {err}"),
        }
    }

    /// 状态变化后重建菜单。短时间内的多次调用合并成一次。
    pub fn tray_update_soon(&mut self) {
        self.timers.set_if_unset(Timer::TrayUpdate, 250);
    }

    pub fn tray_update(&mut self) {
        let Some(tray) = self.tray.tray.clone() else { return };
        let running = self.engine_status()["state"] == "running";
        if self.tray.icon_state != Some(running) {
            self.tray.icon_state = Some(running);
            if let Ok(icon) = Image::from_bytes(if running { ICON_ON } else { ICON_OFF }) {
                let _ = tray.set_icon(Some(icon));
                let _ = tray.set_icon_as_template(true);
            }
        }
        match self.tray_menu() {
            Ok(menu) => {
                let _ = tray.set_menu(Some(menu));
            }
            Err(err) => eprintln!("[tray] {err}"),
        }
    }

    fn tray_items(&self) -> Vec<Item> {
        let s = &self.settings.value;
        let status = self.engine_status();
        let today = serde_json::to_value(self.library.today()).unwrap_or(Value::Null);
        let decks = serde_json::to_value(self.library.summaries()).unwrap_or(json!([]));
        let reading = self.reader_status();
        let reading_state = reading["state"].as_str().unwrap_or("off");

        let status_label = match status["state"].as_str() {
            Some("running") if reading_state == "off" => tr("弹幕正在飘", "Floating words are running").to_string(),
            Some("running") => wr_core::trf!(
                "{}《{}》",
                "{}\u{201c}{}\u{201d}",
                if reading_state == "paused" { tr("书停着", "Book paused: ") } else { tr("正在读", "Reading: ") },
                shorten(&text(&reading["title"]), 16)
            ),
            Some("snoozed") => wr_core::trf!("已暂停，{} 恢复", "Paused, resumes at {}", clock(status["until"].as_i64().unwrap_or(0))),
            _ => tr("弹幕已关闭", "Floating words are off").to_string(),
        };
        let second = if reading_state == "off" {
            {
                let n = text(&today["shown"]);
                if n == "1" { tr("今天已飘过 1 次", "Shown once today").to_string() } else { wr_core::trf!("今天已飘过 {} 次", "Shown {} times today", n) }
            }
        } else {
            wr_core::trf!("读到 {} · {}", "At {} · {}", percent(&reading["progress"]), shorten(&text(&reading["chapter"]), 18))
        };
        let hint = |key: &str| Some(s.shortcut(key).to_string()).filter(|k| !k.is_empty());

        let mut items = vec![
            Item::Label(status_label),
            Item::Label(second),
            Item::Separator,
            Item::Check("tray:toggle".into(), tr("显示弹幕", "Show floating words").into(), s.enabled, hint("shortcutToggle"), true),
        ];
        if status["state"] == "snoozed" {
            items.push(Item::Action("tray:resume".into(), tr("立即恢复", "Resume now").into(), None));
        } else {
            items.push(Item::Sub(
                tr("暂停一会儿", "Pause for a while").into(),
                s.enabled,
                SNOOZE_PRESETS.iter().map(|(label, m)| Item::Action(format!("tray:snooze:{m}"), tr(label.0, label.1).into(), None)).collect(),
            ));
        }
        items.push(Item::Separator);
        let deck_items: Vec<Item> = match decks.as_array() {
            Some(list) if !list.is_empty() => list
                .iter()
                .map(|d| {
                    Item::Check(
                        format!("tray:deck:{}", text(&d["id"])),
                        wr_core::trf!("{}（{}）", "{} ({})", text(&d["name"]), text(&d["counts"]["total"])),
                        d["enabled"] == true,
                        None,
                        true,
                    )
                })
                .collect(),
            _ => vec![Item::Label(tr("还没有词库", "No decks yet").into())],
        };
        items.push(Item::Sub(tr("词库", "Decks").into(), true, deck_items));
        // 不用单选：用户在设置里调成别的数值时，哪一项都不该勾上
        items.push(Item::Sub(
            tr("出现频率", "Frequency").into(),
            true,
            FREQUENCY_PRESETS
                .iter()
                .map(|(label, sec)| Item::Check(format!("tray:freq:{sec}"), tr(label.0, label.1).into(), s.interval_sec == *sec, None, true))
                .collect(),
        ));
        items.push(Item::Sub(tr("读书（Beta）", "Reading (Beta)").into(), true, self.tray_book_items(&reading)));
        // 有新版本：只在这里放一项，不弹窗打扰；点了才出带更新说明的确认框
        if let Some(label) = self.update_menu_label() {
            items.push(Item::Separator);
            items.push(Item::Action("tray:update".into(), label, None));
        }
        items.extend([
            Item::Separator,
            Item::Action("tray:decks".into(), tr("词库管理…", "Manage decks…").into(), None),
            Item::Action("tray:settings".into(), tr("设置…", "Settings…").into(), None),
        ]);
        // 支持作者：地址填了才有这一项（见 wr_core::support）
        if wr_core::support::preferred(wr_core::i18n::is_en()).is_some() {
            items.push(Item::Action("tray:support".into(), tr("支持作者 ☕…", "Support While Reader ☕…").into(), None));
        }
        items.extend([
            Item::Separator,
            Item::Action("tray:restart".into(), tr("重新启动", "Restart").into(), None),
            Item::Action("tray:quit".into(), tr("退出 While Reader", "Quit While Reader").into(), None),
        ]);
        items
    }

    /// 「读书」子菜单：有书开着时是暂停、后退、收起这些；下面是书架上的书，点一本就开始读。
    fn tray_book_items(&self, reading: &Value) -> Vec<Item> {
        let s = &self.settings.value;
        let hint = |key: &str| Some(s.shortcut(key).to_string()).filter(|k| !k.is_empty());
        let state = reading["state"].as_str().unwrap_or("off");
        let mut items = Vec::new();
        if state != "off" {
            items.push(Item::Action(
                "tray:book-toggle".into(),
                if state == "paused" { tr("继续读", "Resume reading") } else { tr("暂停", "Pause") }.into(),
                hint("shortcutBookToggle"),
            ));
            items.push(Item::Action("tray:book-back".into(), tr("后退一句", "Back one sentence").into(), hint("shortcutBookBack")));
            items.push(Item::Action("tray:book-forward".into(), tr("前进一句", "Forward one sentence").into(), hint("shortcutBookForward")));
            if reading["left"].is_object() {
                items.push(Item::Action(
                    "tray:book-left".into(),
                    wr_core::trf!("回到离开前读到的地方（约 {} 分钟前）", "Return to where you left off (about {} min ago)", text(&reading["left"]["minutes"])),
                    None,
                ));
            }
            items.push(Item::Action("tray:book-stop".into(), tr("把书收起来，接着飘词库弹幕", "Put the book away and go back to deck words").into(), None));
            items.push(Item::Separator);
        }
        let books = self.bookshelf_summaries();
        let books: Vec<&Value> = books.as_array().map(|a| a.iter().take(12).collect()).unwrap_or_default();
        for book in &books {
            let finished = book["finished"] == true;
            items.push(Item::Check(
                format!("tray:book:{}", text(&book["id"])),
                format!(
                    "{} · {}",
                    shorten(&text(&book["title"]), 24),
                    if finished { tr("读完了", "Finished").to_string() } else { percent(&book["progress"]) }
                ),
                reading["bookId"] == book["id"],
                None,
                true,
            ));
        }
        if !books.is_empty() {
            items.push(Item::Separator);
        }
        items.push(Item::Action("tray:import-book".into(), tr("导入 EPUB 电子书…", "Import EPUB book…").into(), None));
        items
    }

    fn tray_menu(&self) -> tauri::Result<Menu<Wry>> {
        let app = &self.app;
        fn build(app: &tauri::AppHandle, item: &Item) -> tauri::Result<Box<dyn IsMenuItem<Wry>>> {
            // 这里的快捷键只是提示（菜单开着时才管用），真正的全局快捷键由 shortcuts.rs 注册
            let accel = |a: &Option<String>| a.as_deref().filter(|a| to_hotkey(a).is_some()).map(str::to_string);
            Ok(match item {
                Item::Label(label) => Box::new(MenuItem::new(app, label, false, None::<&str>)?),
                Item::Action(id, label, a) => Box::new(MenuItem::with_id(app, id, label, true, accel(a))?),
                Item::Check(id, label, checked, a, enabled) => {
                    Box::new(CheckMenuItem::with_id(app, id, label, *enabled, *checked, accel(a))?)
                }
                Item::Separator => Box::new(PredefinedMenuItem::separator(app)?),
                Item::Sub(label, enabled, children) => {
                    let built: Vec<Box<dyn IsMenuItem<Wry>>> = children.iter().map(|c| build(app, c)).collect::<tauri::Result<_>>()?;
                    let refs: Vec<&dyn IsMenuItem<Wry>> = built.iter().map(|b| b.as_ref()).collect();
                    Box::new(Submenu::with_items(app, label, *enabled, &refs)?)
                }
            })
        }
        let built: Vec<Box<dyn IsMenuItem<Wry>>> = self.tray_items().iter().map(|i| build(app, i)).collect::<tauri::Result<_>>()?;
        let refs: Vec<&dyn IsMenuItem<Wry>> = built.iter().map(|b| b.as_ref()).collect();
        Menu::with_items(app, &refs)
    }

    /// 点了菜单栏菜单里的一项
    pub fn tray_click(&mut self, id: &str) {
        let id = id.strip_prefix("tray:").unwrap_or(id);
        match id {
            "toggle" => {
                let enabled = self.settings.value.enabled;
                self.update_settings(&json!({ "enabled": !enabled }));
            }
            "resume" => self.engine_resume(),
            "decks" => self.show_manager(Some("decks".into())),
            "settings" => self.show_manager(Some("settings".into())),
            "update" => self.update_prompt(),
            "support" => {
                if let Some(url) = wr_core::support::preferred(wr_core::i18n::is_en()) {
                    if let Err(err) = crate::lookup::open_link(url, true) {
                        eprintln!("[support] 打不开 {url}: {err}");
                    }
                }
            }
            "restart" => self.restart(None),
            "quit" => self.quit(),
            "book-toggle" => {
                self.reader_toggle();
            }
            "book-back" => {
                self.reader_step(-1);
            }
            "book-forward" => {
                self.reader_step(1);
            }
            "book-left" => {
                self.reader_back_to_left();
            }
            "book-stop" => {
                self.reader_stop();
            }
            "import-book" => self.tray_import_book(),
            _ => {
                if let Some(minutes) = id.strip_prefix("snooze:") {
                    self.engine_snooze(&json!(minutes.parse::<i64>().unwrap_or(30)));
                } else if let Some(deck_id) = id.strip_prefix("deck:") {
                    let enabled = self.library.deck(deck_id).map(|d| d.enabled);
                    if let Some(enabled) = enabled {
                        self.library.update_deck(deck_id, &json!({ "enabled": !enabled }));
                        self.after_library_change();
                    }
                } else if let Some(sec) = id.strip_prefix("freq:") {
                    let sec: f64 = sec.parse().unwrap_or(15.0);
                    self.update_settings(&json!({ "intervalSec": sec }));
                } else if let Some(book_id) = id.strip_prefix("book:") {
                    if self.reader_book_id().as_deref() == Some(book_id) {
                        self.show_manager(Some(format!("book:{book_id}")));
                    } else {
                        self.reader_start(book_id, None);
                    }
                }
            }
        }
        // 勾选框点了以后系统会自己翻过去：按真实状态重画一遍
        self.tray_update_soon();
    }
}
