//! 弹幕覆盖层（原 `src/main/overlay.js`）：每块屏幕一个透明、置顶、鼠标穿透的全屏窗口。
//!
//! 安全底线：全屏的弹幕窗口**永远不接收鼠标事件**。它盖着整块屏幕，一旦接管鼠标而程序又刚好
//! 卡住，用户就什么都点不了了。所以悬停时展开的详情卡片是另一个独立的小窗口——只有它能被点击，
//! 出了问题最多也就是屏幕上多一张小卡片。
//!
//! 弹幕窗口收不到鼠标事件，悬停靠这边轮询光标位置、把坐标发给弹幕层自己做命中判断。
//!
//! 原来的事件（'shown'、'gone'、'part'、'hover'、'mark'……）改成直接调用引擎、阅读器、查词小窗的方法，
//! 见文件末尾的「通知」一节。
//!
//! 读书（Beta）时，书的正文在其中一块屏幕（主显示器）的弹幕窗口里排成一条「阅读带」滚过去。这里只负责把阅读器
//! 要它做的转给那个窗口、再把窗口的回报转回去。

use std::collections::HashMap;

use rand::Rng;
use serde_json::{json, Value};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::core::Core;
use crate::mac::{self, Display, FloatOptions, Rect, LEVEL_SCREEN_SAVER};
use crate::timers::Timer;

const CURSOR_POLL_MS: u64 = 50;
const CARD_GAP: f64 = 8.0; // 详情卡片和弹幕之间的间距
const CARD_MAX_VISIBLE_MS: u64 = 60_000; // 兜底：卡片最多显示这么久
const CARD_IDLE_DESTROY_MS: u64 = 3 * 60_000; // 卡片窗口闲置这么久就销毁，省内存
// Touch Bar 上停住的那一条的卡片：贴着屏幕底边，留这么一点空（光标在 Touch Bar 上时，系统光标就停在屏幕最底下那一行，不能算在卡片上）
const TOUCHBAR_CARD_GAP: f64 = 10.0;
// 光标离开 Touch Bar 上的那一条、又不在卡片上这么久，卡片才收起：从 Touch Bar 挪到卡片上的路上不算离开
const TOUCHBAR_CARD_GRACE_MS: i64 = 600;
const TOUCHBAR_CARD_WATCH_MS: u64 = 100;

pub const CARD_LABEL: &str = "card";

const OVERLAY_BRIDGE: &str = concat!(include_str!("../bridge/common.js"), include_str!("../bridge/overlay.js"));
const CARD_BRIDGE: &str = concat!(include_str!("../bridge/common.js"), include_str!("../bridge/card.js"));

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

/// 弹幕从哪儿来的：屏幕上的弹幕窗口，还是 Touch Bar
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Screen,
    TouchBar,
}

pub struct Entry {
    pub display: u32,
    pub label: String,
    pub ready: bool,
    pub inside: bool,
    pub bounds: Rect,
    /// 这个窗口上现在飘着的弹幕：卡片 id → 几条
    pub afloat: HashMap<String, usize>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Anchor {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// 当前的悬停：哪块屏幕（Touch Bar 上的就没有）、哪张卡片、弹幕在哪
pub struct Hover {
    pub entry: Option<String>,
    pub source: Surface,
    pub card: Value,
    pub card_id: String,
    pub anchor: Anchor,
    pub x: f64,
    pub screen_x: f64,
    /// Touch Bar 上的那一条：光标什么时候离开它的（毫秒，0 是还在上面）
    pub released: i64,
    pub token: u64,
}

/// 阅读带现在该是什么样
#[derive(Clone, Debug, PartialEq)]
pub struct BookBand {
    pub session: i64,
    pub paused: bool,
    pub hint: Option<String>,
}

#[derive(Default)]
pub struct OverlayState {
    pub entries: Vec<Entry>,
    pub active: bool,
    /// 应用正在退出：此后不再创建任何窗口
    pub disposed: bool,
    polling: bool,
    last_cursor: Option<(f64, f64)>,
    pub hover: Option<Hover>,
    hover_seq: u64,
    card_ready: bool,
    card_exists: bool,
    pub book: Option<BookBand>,
    /// 放着阅读带的那个窗口
    pub book_host: Option<String>,
    /// 最近一次看到的显示器（找主显示器、内建屏幕用）
    displays: Vec<Display>,
    /// 下一条弹幕指定给哪个窗口（弹来弹去时碰了边的那个窗口要下一个词，不能换到别的显示器上去）
    pub prefer: Option<String>,
}

impl Core {
    // ───────────────────────── 弹幕窗口的集合 ─────────────────────────

    /// 弹幕总开关：关掉时直接销毁窗口，不占内存。
    pub fn overlay_set_active(&mut self, active: bool) {
        self.overlay.active = active;
        self.overlay_sync();
    }

    fn read_displays(&mut self) -> Vec<Display> {
        let displays = mac::on_main(&self.app, mac::displays).unwrap_or_default();
        if !displays.is_empty() {
            self.overlay.displays = displays.clone();
        }
        displays
    }

    /// 插拔显示器、改分辨率、Dock 位置变化都会改变可用区域：稍等一下再对一遍
    pub fn overlay_displays_changed(&mut self) {
        self.timers.set(Timer::OverlaySync, 300);
    }

    /// 让窗口集合与「当前应该有弹幕的屏幕」保持一致。
    pub fn overlay_sync(&mut self) {
        let all = self.read_displays();
        let displays: Vec<Display> = if !self.overlay.active || self.overlay.disposed {
            Vec::new()
        } else if self.settings.value.displays == "primary" {
            all.into_iter().filter(|d| d.primary).collect()
        } else {
            all
        };
        let gone: Vec<u32> = self
            .overlay
            .entries
            .iter()
            .filter(|e| !displays.iter().any(|d| d.id == e.display))
            .map(|e| e.display)
            .collect();
        for id in gone {
            self.overlay_destroy(id);
        }
        for display in &displays {
            if let Some(entry) = self.overlay.entries.iter_mut().find(|e| e.display == display.id) {
                entry.bounds = display.work_area;
                let label = entry.label.clone();
                let area = display.work_area;
                if let Some(win) = self.app.get_webview_window(&label) {
                    let _ = mac::on_main(&self.app, move |mtm| mac::set_frame(mtm, &win, area));
                }
            } else {
                self.overlay_create(display);
            }
        }
        if self.overlay.entries.is_empty() {
            self.overlay_destroy_card();
        }
        self.overlay_sync_cursor_polling();
        self.overlay_sync_book_host();
    }

    /// 应用退出时调用：立刻拿掉所有窗口，并且此后不再创建。
    pub fn overlay_dispose(&mut self) {
        self.overlay.disposed = true;
        self.overlay.active = false;
        self.timers.clear(&Timer::OverlaySync);
        let ids: Vec<u32> = self.overlay.entries.iter().map(|e| e.display).collect();
        for id in ids {
            self.overlay_destroy(id);
        }
        self.overlay_destroy_card();
        self.overlay_sync_cursor_polling();
    }

    pub fn overlay_apply_settings(&mut self, changed: &[String]) {
        let has = |key: &str| changed.iter().any(|c| c == key);
        if has("displays") {
            self.overlay_sync();
        }
        if has("hover") || has("speakOnHover") {
            self.overlay_sync_cursor_polling();
        }
        if has("hover") && !self.settings.value.hover {
            self.overlay_end_hover();
        }
        let protect = self.settings.value.hide_from_capture;
        for entry in &self.overlay.entries {
            if has("hideFromCapture") {
                if let Some(win) = self.app.get_webview_window(&entry.label) {
                    let _ = win.set_content_protected(protect);
                }
            }
            if entry.ready {
                self.emit_to(&entry.label, "overlay:settings", &self.settings.value);
            }
        }
        if has("hideFromCapture") {
            if let Some(card) = self.app.get_webview_window(CARD_LABEL) {
                let _ = card.set_content_protected(protect);
            }
        }
    }

    /// 把一条弹幕交给某块屏幕。多块屏幕时按宽度加权随机。没有就绪的窗口则返回 false。
    pub fn overlay_spawn(&mut self, payload: &Value) -> bool {
        let ready: Vec<&Entry> = self.overlay.entries.iter().filter(|e| e.ready).collect();
        if ready.is_empty() {
            return false;
        }
        if let Some(entry) = self.overlay.prefer.as_deref().and_then(|label| ready.iter().find(|e| e.label == label)) {
            self.emit_to(&entry.label, "overlay:spawn", payload);
            return true;
        }
        let total: f64 = ready.iter().map(|e| e.bounds.width).sum();
        let mut roll = rand::thread_rng().gen::<f64>() * total;
        let mut target = ready[ready.len() - 1];
        for entry in &ready {
            roll -= entry.bounds.width;
            if roll < 0.0 {
                target = entry;
                break;
            }
        }
        self.emit_to(&target.label, "overlay:spawn", payload);
        true
    }

    /// 这张卡片的弹幕不用再飘了（刚用快捷键标成了已眼熟）：屏幕上的这一条淡出。
    pub fn overlay_dismiss(&mut self, card_id: &str) {
        if self.overlay.hover.as_ref().is_some_and(|h| h.card_id == card_id) {
            self.overlay_end_hover();
        }
        self.overlay_broadcast("overlay:dismiss", &json!({ "id": card_id }));
    }

    /// 在屏幕下方闪一句话（快捷键操作的回执）。没有弹幕窗口时（比如只在 Touch Bar 上显示）就不显示。
    pub fn overlay_notice(&mut self, text: &str) {
        let text = wr_core::js::slice(text, 120).to_string();
        self.overlay_broadcast("overlay:notice", &json!({ "text": text }));
    }

    fn overlay_broadcast(&self, channel: &str, payload: &Value) {
        for entry in self.overlay.entries.iter().filter(|e| e.ready) {
            self.emit_to(&entry.label, channel, payload);
        }
    }

    pub fn overlay_has_ready_window(&self) -> bool {
        self.overlay.entries.iter().any(|e| e.ready)
    }

    /// 屏幕上现在飘着几条弹幕（所有显示器加起来）。
    pub fn overlay_afloat(&self) -> usize {
        self.overlay.entries.iter().flat_map(|e| e.afloat.values()).sum()
    }

    /// 这张卡片的弹幕现在有几条在屏幕上。
    pub fn overlay_afloat_of(&self, card_id: &str) -> usize {
        self.overlay.entries.iter().map(|e| e.afloat.get(card_id).copied().unwrap_or(0)).sum()
    }

    // ───────────────────────── 读书：阅读带 ─────────────────────────

    /// 阅读带该是什么样。None：没在读书，撤掉。
    /// session 变了就是换了一场（屏幕上的清掉、重新来要第一小段）；hint 是带子旁边那句提示（'user' 'idle' 'away' 'nudge'）
    pub fn overlay_set_book(&mut self, state: Option<BookBand>) {
        let before = self.overlay.book.as_ref().map(|b| b.session);
        self.overlay.book = state;
        if let Some(host) = self.overlay.book_host.clone() {
            self.emit_to(&host, "overlay:book", &self.book_payload());
        }
        if self.overlay.book.as_ref().map(|b| b.session) != before {
            self.on_overlay_book_session();
        }
    }

    fn book_payload(&self) -> Value {
        match &self.overlay.book {
            Some(book) => json!({ "active": true, "session": book.session, "paused": book.paused, "hint": book.hint }),
            None => json!({ "active": false }),
        }
    }

    /// 让阅读带先停着别滚（查词小窗开着的时候），或者放开。note：带子旁边顺带说一句（'offline'：课堂播放器没开，查不了词）
    pub fn overlay_pin_book(&mut self, pinned: bool, note: Option<&str>) {
        if let Some(host) = self.overlay.book_host.clone() {
            self.emit_to(&host, "overlay:book-pin", &json!({ "pinned": pinned, "note": note }));
        }
    }

    /// 放着阅读带的那个窗口占着屏幕的哪一块（屏幕坐标）；阅读带不在就是 None。
    pub fn overlay_book_area(&self) -> Option<Rect> {
        let host = self.overlay.book_host.as_ref()?;
        self.overlay.entries.iter().find(|e| &e.label == host).map(|e| e.bounds)
    }

    /// 把一小段正文交给阅读带。阅读带不在（弹幕窗口被收起了）就返回 false。
    pub fn overlay_send_book_segment(&mut self, payload: &Value) -> bool {
        let Some(host) = self.overlay.book_host.clone() else { return false };
        self.emit_to(&host, "overlay:book-segment", payload);
        true
    }

    /// 现在有没有能放阅读带的窗口。
    pub fn overlay_book_attached(&self) -> bool {
        self.overlay.book_host.is_some()
    }

    /// 阅读带放在主显示器的弹幕窗口里（它不在就用别的）。窗口换了的话告诉阅读器，让它重新开一场。
    fn overlay_sync_book_host(&mut self) {
        let primary = self.overlay.displays.iter().find(|d| d.primary).map(|d| d.id);
        let ready: Vec<&Entry> = self.overlay.entries.iter().filter(|e| e.ready).collect();
        let host = ready
            .iter()
            .find(|e| Some(e.display) == primary)
            .or_else(|| ready.first())
            .map(|e| e.label.clone());
        if host == self.overlay.book_host {
            return;
        }
        let former = std::mem::replace(&mut self.overlay.book_host, host);
        if let Some(former) = former {
            self.emit_to(&former, "overlay:book", &json!({ "active": false }));
        }
        self.on_overlay_book_host();
    }

    // ───────────────────────── 弹幕窗口 ─────────────────────────

    fn overlay_create(&mut self, display: &Display) {
        if self.overlay.disposed || self.quitting {
            return;
        }
        let label = format!("overlay-{}", display.id);
        let area = display.work_area;
        let built = WebviewWindowBuilder::new(&self.app, &label, WebviewUrl::App("renderer/overlay/index.html".into()))
            .title(wr_core::i18n::tr("While Reader 弹幕", "While Reader floating words"))
            .position(area.x, area.y)
            .inner_size(area.width, area.height)
            .visible(false)
            .focused(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .minimizable(false)
            .maximizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .content_protected(self.settings.value.hide_from_capture)
            // 这个窗口从不获得焦点，不关掉后台节流的话动画和计时器会被降频
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .initialization_script_for_all_frames(crate::helpers::lang_script())
            .initialization_script(OVERLAY_BRIDGE)
            .on_navigation(|url| url.scheme() == "tauri")
            .build();
        let win = match built {
            Ok(win) => win,
            Err(err) => {
                eprintln!("[overlay] 建不了弹幕窗口：{err}");
                return;
            }
        };
        // 只在这里设置一次，之后任何情况下都不改回来（见文件开头的安全底线）
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::make_floating_panel(
                mtm,
                &win,
                FloatOptions { level: LEVEL_SCREEN_SAVER, click_through: true, shadow: false },
            );
            mac::set_frame(mtm, &win, area);
        });
        self.overlay.entries.push(Entry {
            display: display.id,
            label,
            ready: false,
            inside: false,
            bounds: area,
            afloat: HashMap::new(),
        });
    }

    fn overlay_destroy(&mut self, display: u32) {
        let Some(index) = self.overlay.entries.iter().position(|e| e.display == display) else { return };
        let entry = self.overlay.entries.remove(index);
        if self.overlay.hover.as_ref().is_some_and(|h| h.entry.as_deref() == Some(&entry.label)) {
            self.overlay_end_hover();
        }
        if let Some(win) = self.app.get_webview_window(&entry.label) {
            close_panel(&self.app, win);
        }
        self.overlay_sync_book_host();
        self.overlay_drop_afloat(&entry);
    }

    /// 窗口自己没了（不是我们拆的）
    pub fn overlay_window_destroyed(&mut self, label: &str) {
        if label == CARD_LABEL {
            self.overlay.card_exists = false;
            self.overlay.card_ready = false;
            return;
        }
        let Some(index) = self.overlay.entries.iter().position(|e| e.label == label) else { return };
        let entry = self.overlay.entries.remove(index);
        if self.overlay.hover.as_ref().is_some_and(|h| h.entry.as_deref() == Some(label)) {
            self.overlay_end_hover();
        }
        self.overlay_sync_book_host();
        self.overlay_drop_afloat(&entry);
        // 弹幕窗口异常退出：还该有的话重建
        if self.overlay.active {
            self.overlay_sync();
        }
    }

    /// 这个窗口没了：上面飘着的弹幕也跟着没了。
    fn overlay_drop_afloat(&mut self, entry: &Entry) {
        if entry.afloat.is_empty() {
            return;
        }
        self.engine_on_gone(None, Surface::Screen);
    }

    fn entry_index(&self, label: &str) -> Option<usize> {
        self.overlay.entries.iter().position(|e| e.label == label)
    }

    /// 弹幕窗口发来的消息
    pub fn overlay_message(&mut self, label: &str, name: &str, args: Vec<Value>) {
        let Some(index) = self.entry_index(label) else { return };
        let arg = args.into_iter().next().unwrap_or(Value::Null);
        let is_book_host = self.overlay.book_host.as_deref() == Some(label);
        let session = arg.get("session").and_then(Value::as_i64).filter(|_| arg["session"].is_i64() || arg["session"].is_u64());
        let seq = arg.get("seq").and_then(Value::as_i64);
        match name {
            "ready" => {
                self.overlay.entries[index].ready = true;
                self.emit_to(label, "overlay:settings", &self.settings.value);
                if let Some(win) = self.app.get_webview_window(label) {
                    let _ = mac::on_main(&self.app, move |mtm| mac::show_inactive(mtm, &win));
                }
                self.overlay_sync_book_host();
            }
            // 阅读带的回报：只认放着阅读带的那个窗口
            "book-next" => {
                if let (true, Some(session)) = (is_book_host, session) {
                    self.reader_on_book_next(session);
                }
            }
            "book-shown" | "book-done" => {
                if let (true, Some(session), Some(seq)) = (is_book_host, session, seq) {
                    if name == "book-shown" {
                        self.reader_on_book_shown(session, seq);
                    } else {
                        self.reader_on_book_done(session, seq);
                    }
                }
            }
            // 鼠标在阅读带上停住了（带子在窗口里的上下边、带子上看得见的是哪几小段）/ 移开了
            "book-hold" => {
                let (true, Some(session)) = (is_book_host, session) else { return };
                if arg.get("held") != Some(&Value::Bool(true)) {
                    self.lookup_on_book_hold(session, None);
                    return;
                }
                let band = &arg["band"];
                let top = band.get("top").and_then(Value::as_f64);
                let bottom = band.get("bottom").and_then(Value::as_f64);
                let seqs: Option<Vec<i64>> = arg.get("seqs").and_then(Value::as_array).and_then(|a| {
                    (a.len() <= 64).then(|| a.iter().map(Value::as_i64).collect::<Option<Vec<i64>>>()).flatten()
                });
                if let (Some(top), Some(bottom), Some(seqs)) = (top, bottom, seqs) {
                    self.lookup_on_book_hold(session, Some(crate::lookup::Hold { top, bottom, seqs }));
                }
            }
            "shown" => {
                let Some(card_id) = arg.as_str() else { return };
                *self.overlay.entries[index].afloat.entry(card_id.to_string()).or_insert(0) += 1;
                self.engine_on_shown(card_id, Surface::Screen);
            }
            // 一条弹幕从屏幕上消失了：飘完了，或者被提前收掉了（标成了已眼熟、给阅读带让路）
            "gone" => {
                let Some(card_id) = arg.as_str() else { return };
                let afloat = &mut self.overlay.entries[index].afloat;
                let left = afloat.get(card_id).copied().unwrap_or(0).saturating_sub(1);
                if left > 0 {
                    afloat.insert(card_id.to_string(), left);
                } else {
                    afloat.remove(card_id);
                }
                self.engine_on_gone(Some(card_id), Surface::Screen);
            }
            // 弹幕的单词 / 例句完全飘进屏幕了（自动朗读等的就是这个时刻）
            "part" => {
                let id = arg.get("id").and_then(Value::as_str);
                let part = arg.get("part").and_then(Value::as_str).filter(|p| ["word", "back", "example"].contains(p));
                if let (Some(id), Some(part)) = (id, part) {
                    self.engine_on_part(Surface::Screen, id, part);
                }
            }
            // 弹来弹去的那条碰到了边：给这个窗口换下一个词
            "bounce" => self.engine_on_bounce(label),
            "hover-start" => self.overlay_start_hover(label, &arg),
            "hover-end" => {
                if self.overlay.hover.as_ref().is_some_and(|h| h.entry.as_deref() == Some(label)) {
                    self.overlay_end_hover();
                }
            }
            // 「悬停暂停」关着、只开了「悬停时朗读」：鼠标停到某条弹幕上，弹幕层只要求读它
            "speak" => {
                if let Some(card_id) = arg.as_str() {
                    let card_id = card_id.to_string();
                    self.engine_speak(&card_id, true, None, true, false, None);
                }
            }
            _ => {}
        }
    }

    // ───────────────────────── 悬停与详情卡片 ─────────────────────────

    fn overlay_start_hover(&mut self, label: &str, payload: &Value) {
        if self.overlay.disposed {
            return;
        }
        let card = &payload["card"];
        let anchor = &payload["anchor"];
        let num = |v: &Value| v.as_f64();
        let (Some(card_id), Some(left), Some(top), Some(right), Some(bottom), Some(x)) = (
            card.get("id").and_then(Value::as_str),
            num(&anchor["left"]),
            num(&anchor["top"]),
            num(&anchor["right"]),
            num(&anchor["bottom"]),
            num(&payload["x"]),
        ) else {
            return;
        };
        if !self.settings.value.hover {
            return;
        }
        if self.overlay.hover.is_some() {
            self.overlay_end_hover();
        }
        self.overlay.hover_seq += 1;
        let card_id = card_id.to_string();
        self.overlay.hover = Some(Hover {
            entry: Some(label.to_string()),
            source: Surface::Screen,
            card: card.clone(),
            card_id: card_id.clone(),
            anchor: Anchor { left, top, right, bottom },
            x,
            screen_x: f64::NAN,
            released: 0,
            token: self.overlay.hover_seq,
        });
        self.engine_on_hover(true);
        self.engine_on_hover_card(&card_id);

        self.overlay_ensure_card();
        self.overlay_send_card();
        // 兜底：无论弹幕层那边发生什么，卡片都不会一直留在屏幕上
        self.timers.set(Timer::CardHide, CARD_MAX_VISIBLE_MS);
    }

    pub fn overlay_end_hover(&mut self) {
        let Some(hover) = self.overlay.hover.take() else { return };
        self.timers.clear(&Timer::CardHide);
        self.timers.clear(&Timer::TouchBarCardWatch);
        if let Some(card) = self.app.get_webview_window(CARD_LABEL) {
            let _ = mac::on_main(&self.app, move |mtm| mac::hide(mtm, &card));
        }
        self.timers.set(Timer::CardDestroy, CARD_IDLE_DESTROY_MS);
        self.engine_on_hover(false);
        if hover.source == Surface::TouchBar {
            self.touchbar_resume(&hover.card_id);
        }
    }

    /// Touch Bar 上的一条弹幕被鼠标停住了（用 TouchBarCursor 在 Touch Bar 上移动鼠标时）：在屏幕最下面、它的正上方
    /// 显示它的详情卡片。光标离开 Touch Bar 上的这一条后（`overlay_release_touchbar_card`），挪到卡片上就一直留着，否则过一小会儿收起。
    /// screen_x：屏幕上正对着它的横坐标，不知道（NaN）就放在屏幕中间。没开「悬停暂停」就不显示，返回 false。
    pub fn overlay_show_touchbar_card(&mut self, card: &Value, screen_x: f64) -> bool {
        let Some(card_id) = card.get("id").and_then(Value::as_str).map(str::to_string) else { return false };
        if self.overlay.disposed || !self.settings.value.hover {
            return false;
        }
        // 光标从卡片上又回到了 Touch Bar 上的这一条
        if let Some(hover) = self.overlay.hover.as_mut() {
            if hover.source == Surface::TouchBar && hover.card_id == card_id {
                hover.released = 0;
                return true;
            }
        }
        if self.overlay.hover.is_some() {
            self.overlay_end_hover();
        }
        self.overlay.hover_seq += 1;
        self.overlay.hover = Some(Hover {
            entry: None,
            source: Surface::TouchBar,
            card: card.clone(),
            card_id: card_id.clone(),
            anchor: Anchor::default(),
            x: 0.0,
            screen_x,
            released: 0,
            token: self.overlay.hover_seq,
        });
        self.engine_on_hover(true);
        self.engine_on_hover_card(&card_id);

        self.overlay_ensure_card();
        self.overlay_send_card();
        self.timers.set(Timer::CardHide, CARD_MAX_VISIBLE_MS);
        true
    }

    /// 光标离开了 Touch Bar 上的这一条（挪到别处，或者离开了 Touch Bar）。
    pub fn overlay_release_touchbar_card(&mut self, card_id: &str) {
        let Some(hover) = self.overlay.hover.as_mut() else { return };
        if hover.source != Surface::TouchBar || hover.card_id != card_id {
            return;
        }
        hover.released = wr_core::js::now_ms();
        self.timers.set(Timer::TouchBarCardWatch, TOUCHBAR_CARD_WATCH_MS);
    }

    fn overlay_watch_touchbar_card(&mut self) {
        let released = match &self.overlay.hover {
            Some(h) if h.source == Surface::TouchBar && h.released != 0 => h.released,
            _ => return,
        };
        let (x, y) = mac::cursor_point();
        let bounds = self.app.get_webview_window(CARD_LABEL).and_then(|card| {
            mac::on_main(&self.app, move |mtm| mac::is_visible(mtm, &card).then(|| mac::frame(mtm, &card)).flatten())
                .flatten()
        });
        let now = wr_core::js::now_ms();
        if bounds.is_some_and(|b| b.contains(x, y)) {
            if let Some(h) = self.overlay.hover.as_mut() {
                h.released = now;
            }
        } else if now - released >= TOUCHBAR_CARD_GRACE_MS {
            self.overlay_end_hover();
            return;
        }
        self.timers.set(Timer::TouchBarCardWatch, TOUCHBAR_CARD_WATCH_MS);
    }

    fn overlay_ensure_card(&mut self) {
        self.timers.clear(&Timer::CardDestroy);
        if self.overlay.card_exists && self.app.get_webview_window(CARD_LABEL).is_some() {
            return;
        }
        if self.quitting {
            return;
        }
        self.overlay.card_ready = false;
        let built = WebviewWindowBuilder::new(&self.app, CARD_LABEL, WebviewUrl::App("renderer/card/index.html".into()))
            .title(wr_core::i18n::tr("While Reader 卡片", "While Reader card"))
            .inner_size(320.0, 120.0)
            .visible(false)
            .focused(false)
            .decorations(false)
            .resizable(false)
            .minimizable(false)
            .maximizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            // 窗口永远不会成为活动窗口，所以每次点击都是「第一次点击」，必须让它直达按钮
            .accept_first_mouse(true)
            .shadow(true)
            .background_color(tauri::window::Color(0x1b, 0x1c, 0x21, 0xff))
            .content_protected(self.settings.value.hide_from_capture)
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .initialization_script_for_all_frames(crate::helpers::lang_script())
            .initialization_script(CARD_BRIDGE)
            .on_navigation(|url| url.scheme() == "tauri")
            .build();
        match built {
            Ok(win) => {
                // 比弹幕层再高一级，盖在弹幕上面
                let _ = mac::on_main(&self.app, move |mtm| {
                    mac::make_floating_panel(
                        mtm,
                        &win,
                        FloatOptions { level: LEVEL_SCREEN_SAVER + 1, click_through: false, shadow: true },
                    )
                });
                self.overlay.card_exists = true;
            }
            Err(err) => eprintln!("[overlay] 建不了卡片窗口：{err}"),
        }
    }

    /// 弹幕窗口、卡片里的页面进程崩了（原来的 render-process-gone）。
    /// 弹幕窗口：把它拆掉，窗口没了之后按「窗口自己没了」处理（还该有的话重建）；卡片：收起来，下次悬停再建。
    pub fn overlay_page_gone(&mut self, label: &str) {
        if label == CARD_LABEL {
            self.overlay_destroy_card();
            return;
        }
        eprintln!("[overlay] 弹幕窗口异常（页面进程退出），重建");
        if let Some(win) = self.app.get_webview_window(label) {
            close_panel(&self.app, win);
        }
    }

    fn overlay_destroy_card(&mut self) {
        if self.overlay.hover.is_some() {
            self.overlay_end_hover();
        }
        self.timers.clear(&Timer::CardDestroy);
        self.timers.clear(&Timer::CardHide);
        self.overlay.card_exists = false;
        self.overlay.card_ready = false;
        if let Some(win) = self.app.get_webview_window(CARD_LABEL) {
            close_panel(&self.app, win);
        }
    }

    /// 把当前悬停的卡片内容发给卡片窗口；它渲染完会回报自己需要多大。
    fn overlay_send_card(&mut self) {
        let Some(hover) = &self.overlay.hover else { return };
        if !self.overlay.card_ready {
            return;
        }
        let mut payload = json!({ "token": hover.token });
        if let (Some(obj), Some(card)) = (payload.as_object_mut(), hover.card.as_object()) {
            for (k, v) in card {
                obj.insert(k.clone(), v.clone());
            }
        }
        self.emit_to(CARD_LABEL, "card:show", &payload);
    }

    /// 卡片窗口发来的消息
    pub fn card_message(&mut self, name: &str, args: Vec<Value>) {
        let arg = args.into_iter().next().unwrap_or(Value::Null);
        let token_ok = |core: &Core| {
            core.overlay.hover.as_ref().is_some_and(|h| arg.get("token").and_then(Value::as_u64) == Some(h.token))
        };
        match name {
            "ready" => {
                self.overlay.card_ready = true;
                self.overlay_send_card();
            }
            "size" => self.overlay_place_card(&arg),
            "speak" => {
                if token_ok(self) {
                    let card_id = self.overlay.hover.as_ref().map(|h| h.card_id.clone()).unwrap_or_default();
                    self.engine_speak(&card_id, true, None, true, false, None);
                }
            }
            "mark" => {
                // 卡片上只有一个标记：已眼熟
                if !token_ok(self) || arg.get("action").and_then(Value::as_str) != Some("familiar") {
                    return;
                }
                let Some(hover) = &self.overlay.hover else { return };
                let (entry, card_id, source) = (hover.entry.clone(), hover.card_id.clone(), hover.source);
                self.engine_on_mark(&card_id, source);
                // 让弹幕层收起悬停状态；标成已眼熟的这条直接淡出（Touch Bar 上的那一条由引擎收掉）
                if let Some(entry) = entry {
                    self.emit_to(&entry, "overlay:hover-dismiss", &json!({ "remove": true }));
                }
                self.overlay_end_hover();
            }
            _ => {}
        }
    }

    /// 卡片窗口量好尺寸了：摆到弹幕旁边再显示出来。
    fn overlay_place_card(&mut self, size: &Value) {
        let Some(hover) = &self.overlay.hover else { return };
        if size.get("token").and_then(Value::as_u64) != Some(hover.token) {
            return;
        }
        let Some(card) = self.app.get_webview_window(CARD_LABEL) else { return };
        let number = |v: &Value| wr_core::js::number(Some(v)).filter(|n| *n != 0.0).unwrap_or(0.0);
        let width = clamp(number(&size["width"]).ceil(), 200.0, 480.0);
        let height = clamp(number(&size["height"]).ceil(), 60.0, 440.0);
        if hover.source == Surface::TouchBar {
            // Touch Bar 在内建屏幕的下面：卡片贴着屏幕底边、在那一条的正上方，鼠标从 Touch Bar 往上一挪就到了卡片上
            let displays = if self.overlay.displays.is_empty() { self.read_displays() } else { self.overlay.displays.clone() };
            let Some(display) = displays.iter().find(|d| d.internal).or_else(|| displays.iter().find(|d| d.primary)) else {
                return;
            };
            let area = display.work_area;
            let hover = self.overlay.hover.as_ref().unwrap();
            let centre = if hover.screen_x.is_finite() { hover.screen_x } else { area.x + area.width / 2.0 };
            let left = wr_core::js::round(clamp(centre - width / 2.0, area.x + 8.0, area.x + area.width - width - 8.0));
            let top = wr_core::js::round(area.y + area.height - height - TOUCHBAR_CARD_GAP);
            let rect = Rect { x: left, y: top, width, height };
            let _ = mac::on_main(&self.app, move |mtm| {
                mac::set_frame(mtm, &card, rect);
                mac::show_inactive(mtm, &card);
            });
            return;
        }
        let Some(label) = hover.entry.clone() else { return };
        let Some(entry) = self.overlay.entries.iter().find(|e| e.label == label) else { return };
        let area = entry.bounds;
        let (anchor, x) = (hover.anchor, hover.x);

        // 水平方向跟着光标走（弹幕可能很长），垂直方向优先放在弹幕下面，放不下就放上面
        let left = wr_core::js::round(clamp(area.x + x - width / 2.0, area.x + 8.0, area.x + area.width - width - 8.0));
        let below = anchor.bottom + CARD_GAP + height <= area.height - 8.0;
        let top = wr_core::js::round(
            area.y + if below { anchor.bottom + CARD_GAP } else { (anchor.top - CARD_GAP - height).max(8.0) },
        );
        let rect = Rect { x: left, y: top, width, height };
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::set_frame(mtm, &card, rect);
            mac::show_inactive(mtm, &card);
        });
        // 告诉弹幕层卡片在哪（它的窗口坐标系），光标移到卡片上时悬停不能结束
        self.emit_to(
            &label,
            "overlay:card-rect",
            &json!({
                "left": left - area.x,
                "top": top - area.y,
                "right": left - area.x + width,
                "bottom": top - area.y + height,
            }),
        );
    }

    // ───────────────────────── 光标 ─────────────────────────

    fn overlay_sync_cursor_polling(&mut self) {
        let s = &self.settings.value;
        // 悬停暂停、悬停朗读都要知道光标在哪；两样都没开就不去读光标位置
        let need = !self.overlay.entries.is_empty() && (s.hover || s.speak_on_hover);
        if need && !self.overlay.polling {
            self.overlay.polling = true;
            self.overlay.last_cursor = None;
            self.timers.set(Timer::CursorPoll, CURSOR_POLL_MS);
        } else if !need && self.overlay.polling {
            self.overlay.polling = false;
            self.timers.clear(&Timer::CursorPoll);
        }
    }

    /// 只在光标真的动了的时候才通知弹幕层：静止的光标不会「接住」飘过来的弹幕。
    fn overlay_poll_cursor(&mut self) {
        if !self.overlay.polling {
            return;
        }
        self.timers.set(Timer::CursorPoll, CURSOR_POLL_MS);
        let point = mac::cursor_point();
        if self.overlay.last_cursor == Some(point) {
            return;
        }
        self.overlay.last_cursor = Some(point);
        let mut sends = Vec::new();
        for entry in self.overlay.entries.iter_mut().filter(|e| e.ready) {
            let b = entry.bounds;
            let inside = b.contains(point.0, point.1);
            if inside {
                sends.push((entry.label.clone(), json!({ "x": point.0 - b.x, "y": point.1 - b.y })));
            } else if entry.inside {
                sends.push((entry.label.clone(), Value::Null));
            }
            entry.inside = inside;
        }
        for (label, payload) in sends {
            self.emit_to(&label, "overlay:cursor", &payload);
        }
    }

    pub fn overlay_on_timer(&mut self, timer: &Timer) {
        match timer {
            Timer::OverlaySync => self.overlay_sync(),
            Timer::CursorPoll => self.overlay_poll_cursor(),
            Timer::CardHide => self.overlay_end_hover(),
            Timer::CardDestroy => self.overlay_destroy_card(),
            Timer::TouchBarCardWatch => self.overlay_watch_touchbar_card(),
            _ => {}
        }
    }

    // ───────────────────────── 通知（原来的事件） ─────────────────────────

    /// 'book-host'：放阅读带的窗口换了（刚建好、被收起……）
    fn on_overlay_book_host(&mut self) {
        self.reader_on_book_host();
        self.lookup_on_book_host();
    }

    /// 'book-session'：阅读带换了一场或者撤掉了（带子上原来那几句没了）
    fn on_overlay_book_session(&mut self) {
        self.lookup_close(false);
    }
}

/// 关掉一个面板窗口：先在主线程上把窗口类换回来（见 `mac::release_panel`），再关
fn close_panel(app: &tauri::AppHandle, win: tauri::WebviewWindow) {
    mac::on_main(app, move |mtm| {
        mac::release_panel(mtm, &win);
        let _ = win.destroy();
    });
}
