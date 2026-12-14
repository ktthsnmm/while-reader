//! 读书时查词（Beta）：阅读带旁边的查词小窗（原 `src/main/lookup.js`）。
//!
//! 阅读带所在的弹幕窗口是鼠标穿透的（这条底线不动），所以和悬停详情卡片一样，另开一个能点的小窗口。
//! 窗口里装的是查词页面（见 `wr_core::lookup`）：把带子上停着的那几小段交给它，分词、点词圈词查词典、收藏生词都是它的事。
//! 页面有两种（设置里的 lookupSource）：
//!   - 自带的（默认）：`src/renderer/lookup/`，查系统词典、收藏进「书名 生词」词库（这两件事在 lookup_words.rs）；
//!   - 课堂播放器的：它的服务在本机，播放器没开就不开小窗，阅读带照常只是停住。
//!
//! 什么时候开、什么时候收：
//!   - 鼠标在阅读带上停住（弹幕层报来 'book-hold'）→ 问一下能不能用（播放器的页面要看播放器开着没有）→ 把文字交给页面 → 页面报来高度 → 摆到带子旁边显示；
//!   - 鼠标在带子上、在小窗上，或者用户正在查词（页面报 busy）的时候，带子一直停着、小窗留着；
//!     都不是了、过一小会儿就收起来，带子接着滚；
//!   - 用户点了 ×（或者按了 Esc）就收起来，鼠标离开带子之前不再弹出来；
//!   - 收起来之后闲置一阵就销毁。
//!
//! 原来的事件 'shown'（小窗显示出来了）、'closed'（收起来了）只有自检脚本在听，这里不发。
//!
//! 和 Electron 版不一样的地方（Tauri 没有对应的接口）：
//!   - 没有 did-fail-load：页面压根没加载出来（播放器刚好停了），要等到「页面迟迟没准备好」那一刻才知道，那时按加载失败处理；
//!   - 没有 render-process-gone：页面进程崩了 Tauri 会自己重新加载，这里看到「同一个窗口又加载了一次」就当它崩过、把窗口销毁；
//!   - 「不落盘的独立会话」用的是 incognito：每个新窗口各是一份，不和上一个窗口共用；
//!   - 窗口的名字固定是 "lookup"：旧窗口还在销毁的路上时名字还占着，新窗口要等它没了再建。

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSPanel, NSWindow};
use objc2_foundation::{NSArray, NSString};
use serde_json::{json, Map, Value};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::{NewWindowResponse, PageLoadEvent, PermissionResponse};
use tauri::window::Color;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use wr_core::js::{now_ms, num_value};
use wr_core::lookup::{
    clean_lookup_origin, is_lookup_page_at, lookup_page_url_at, place_lookup, reader_message, strip_font_size, strip_theme,
    Area, Band, ReaderMessage, LOOKUP_ORIGIN, LOOKUP_START_LINK, OWN_LOOKUP_ORIGIN, OWN_LOOKUP_PATH, PLAYER_LOOKUP_PATH,
};

use crate::core::{Core, Reply, Tx};
use crate::mac::{self, FloatOptions, Rect, LEVEL_SCREEN_SAVER};
use crate::timers::Timer;

/// 小窗的名字（ipc.rs 的 lookup_msg、core.rs 的「窗口没了」都认这个）
pub const LABEL: &str = "lookup";

/// 页面和 Rust 之间转消息的桥。这个窗口里装的是别人的页面，不放 common.js 的那套接口
const BRIDGE: &str = include_str!("../bridge/lookup.js");

/// 问「播放器在不在」最多等这么久
const PING_TIMEOUT_MS: u64 = 1200;
/// 问过一次之后，这么久之内不重复问
const PING_FRESH_MS: i64 = 3000;
/// 鼠标离开阅读带和小窗这么久（又没在查词）才把小窗收起来：从带子挪到小窗的路上不算离开
const LEAVE_GRACE_MS: i64 = 500;
const WATCH_MS: u64 = 100;
/// 小窗收起来之后闲置这么久就销毁，不留着占内存
const IDLE_DESTROY_MS: u64 = 2 * 60_000;
/// 页面这么久还没准备好，就当这一次开不了
const READY_TIMEOUT_MS: u64 = 6000;
const HIT_PAD: f64 = 6.0;
/// 查词页面深色、浅色（护眼暖色）两套配色的底色：小窗自己的底用同一个颜色，窗口变高、页面还没来得及画的那一瞬间不闪别的颜色
const PAGE_BACKGROUND_DARK: Color = Color(0x1d, 0x1d, 0x20, 0xff); // #1d1d20
const PAGE_BACKGROUND_LIGHT: Color = Color(0xf6, 0xf0, 0xe2, 0xff); // #f6f0e2
/// 上一个小窗还在销毁的路上（名字还占着）：隔这么一会儿再建新的
const REBUILD_RETRY_MS: u64 = 50;

// ───────────────────────── 查词的来源 ─────────────────────────

/// 查词页面用哪一种（设置里的 lookupSource）。
///
/// 小窗怎么开、怎么摆、怎么收，和页面之间的消息（ready / size / busy / close），哪种都一样；
/// 不一样的只有下面这几样：能不能用、页面在哪、认哪个地址是查词页面。
/// 自带的页面另外会发 explain / save（查词典、收藏），由 lookup_words.rs 去办。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookupSource {
    /// While Reader 自带的查词页面（默认）：查系统词典
    Own,
    /// 课堂播放器的查词页面（见 `wr_core::lookup`）：要开着播放器，解释是播放器那边出的
    Player,
}

impl LookupSource {
    pub fn from_setting(value: &str) -> Self {
        if value == "player" {
            LookupSource::Player
        } else {
            LookupSource::Own
        }
    }

    /// 能不能用。要等网络，只在后台线程上调。自带的页面一直能用（联不上网的话，点词时页面上会说）
    fn available(self, player_origin: &str) -> bool {
        match self {
            LookupSource::Own => true,
            LookupSource::Player => ping_player(player_origin),
        }
    }

    /// 页面在哪个地址下（player_origin：播放器的服务在哪）
    pub fn origin(self, player_origin: &str) -> &str {
        match self {
            LookupSource::Own => OWN_LOOKUP_ORIGIN,
            LookupSource::Player => player_origin,
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            LookupSource::Own => OWN_LOOKUP_PATH,
            LookupSource::Player => PLAYER_LOOKUP_PATH,
        }
    }

    /// 小窗里装的页面（theme：配色）
    fn page_url(self, player_origin: &str, theme: &str) -> String {
        lookup_page_url_at(self.origin(player_origin), self.path(), "strip", Some(theme), false)
    }

    /// 这个地址是不是查词页面：窗口、框架里只许装它，也只认它发来的消息
    fn is_page(self, player_origin: &str, url: &str) -> bool {
        is_lookup_page_at(self.origin(player_origin), url, self.path())
    }
}

/// 播放器的服务在哪。开发、自检时可以用环境变量 WR_LOOKUP_ORIGIN 把它指到别处（比如冒充的），
/// 打包后的应用只认默认的那个（和 `Core::packaged` 一样按编译方式分）。
pub fn lookup_origin() -> String {
    if cfg!(debug_assertions) {
        clean_lookup_origin(std::env::var("WR_LOOKUP_ORIGIN").ok().as_deref())
    } else {
        LOOKUP_ORIGIN.to_string()
    }
}

/// 问一下播放器在不在（会等网络，只在后台线程上调）。
fn ping_player(origin: &str) -> bool {
    // 那个端口上可能是别的程序（开发用的服务器之类）：要它自己报上名来才算。
    // 连不上、答非所问都是没开；接了连接却一直不回话的，到时间也算没开
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(PING_TIMEOUT_MS)).build();
    let Ok(response) = agent.get(&format!("{origin}/api/ping")).call() else { return false };
    if !(200..300).contains(&response.status()) {
        return false;
    }
    response.into_json::<Value>().is_ok_and(|body| body.get("app").and_then(Value::as_str) == Some("lecture-player"))
}

/// 管理窗口的读书页里嵌着查词页面，它想去别的地址的时候来问：只许它待在查词页面上。
/// 它要是想打开播放器（服务停了的时候页面自己有一个「重新启动」的链接），就替它打开。
/// 不用经过 core 线程：管理窗口的 on_navigation（在主线程上）可以直接用。
pub fn frame_may_go(tx: &Tx, origin: &str, url: &str) -> bool {
    if url == LOOKUP_START_LINK {
        tx.call(|core| core.lookup_open_player(Reply::none()));
        return false;
    }
    // 自带的页面是 tauri:// 的，管理窗口那边本来就放行；这里只管播放器的
    LookupSource::Player.is_page(origin, url)
}

/// 用系统打开一个链接（原 shell.openExternal），等它打开完。activate = false：不把接管它的应用切到前台。
pub(crate) fn open_link(url: &str, activate: bool) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/open");
    if !activate {
        command.arg("-g");
    }
    let output = command.arg(url).output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

// ───────────────────────── 状态 ─────────────────────────

/// 这一部分自己的定时器
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LookupTimer {
    /// 小窗开着的时候盯着光标（原来的 setInterval）
    Watch,
    /// 收起来之后闲置一阵就销毁
    Destroy,
    /// 页面迟迟没准备好
    Ready,
    /// 问「播放器在不在」，到时间还没回话就算没开
    PingLate,
    /// 等上一个小窗销毁完再建新的
    Rebuild,
}

/// 鼠标停在阅读带上：带子在窗口里的上下边、带子上看得见的是哪几小段
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub top: f64,
    pub bottom: f64,
    pub seqs: Vec<i64>,
}

/// 要显示、还没交给页面的
struct Request {
    /// 第几次（原来比的是对象是不是同一个）
    id: u64,
    key: String,
    payload: Value,
    band: Band,
    area: Area,
    cursor_x: f64,
}

/// 这一次摆在哪：带子在哪、哪块屏幕、光标的横坐标、放带子下面还是上面
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    band: Band,
    area: Area,
    cursor_x: f64,
    below: bool,
}

/// 等着「播放器在不在」的答案的（原来 await 着同一个 Promise 的那几处）
enum PingWaiter {
    /// 管理窗口问的
    Status(Reply),
    /// 鼠标停在阅读带上那一次（Request 的 id）
    Hold(u64),
}

pub struct LookupState {
    /// 播放器的服务在哪（自检时换成冒充的）
    origin: String,
    /// 小窗：第几个窗口，None 是没有。窗口的名字固定，用这个序号分辨新旧
    win: Option<u64>,
    win_seq: u64,
    /// 页面开始加载了（Tauri 没有 did-fail-load，靠这个分辨「压根没加载出来」）
    loaded: bool,
    /// 页面准备好了，可以交文字给它了
    ready: bool,
    visible: bool,
    /// 用户正在小窗里查词（圈着字、开着解释卡片……）
    busy: bool,
    /// 鼠标停在阅读带上
    on_band: bool,
    /// 用户刚把小窗关掉：鼠标离开带子之前不再弹出来
    dismissed: bool,
    /// 小窗里现在是哪几小段
    shown_key: String,
    /// 要显示、还没交给页面的
    pending: Option<Request>,
    request_seq: u64,
    /// 这一次摆在哪
    anchor: Option<Anchor>,
    left_at: i64,
    ping_at: i64,
    ping_ok: bool,
    /// 正在问的是第几次（None：没在问）。迟到的旧答案按这个扔掉
    pinging: Option<u64>,
    ping_seq: u64,
    waiters: Vec<PingWaiter>,
    /// 叫销毁了、还没报来「没了」的窗口有几个：它们的「没了」不是意外
    destroying: usize,
    disposed: bool,
    // 这两样单独放着，自检时好调短：页面最多等多久、小窗闲置多久销毁
    pub ready_timeout_ms: u64,
    pub idle_destroy_ms: u64,
}

impl Default for LookupState {
    fn default() -> Self {
        LookupState {
            origin: lookup_origin(),
            win: None,
            win_seq: 0,
            loaded: false,
            ready: false,
            visible: false,
            busy: false,
            on_band: false,
            dismissed: false,
            shown_key: String::new(),
            pending: None,
            request_seq: 0,
            anchor: None,
            left_at: 0,
            ping_at: 0,
            ping_ok: false,
            pinging: None,
            ping_seq: 0,
            waiters: Vec::new(),
            destroying: 0,
            disposed: false,
            ready_timeout_ms: READY_TIMEOUT_MS,
            idle_destroy_ms: IDLE_DESTROY_MS,
        }
    }
}

impl Core {
    // ───────────────────────── 给管理窗口、设置、退出 ─────────────────────────

    /// 播放器的服务在不在（原 available）。问过不久就用上次的结果（fresh：不管，重新问）。
    /// 答案交给 waiter：问过不久的马上就有，要不然等后台线程问完。
    fn lookup_available(&mut self, fresh: bool, waiter: PingWaiter) {
        if self.lookup.disposed {
            return self.lookup_answer(waiter, false);
        }
        if !fresh && now_ms() - self.lookup.ping_at < PING_FRESH_MS {
            let ok = self.lookup.ping_ok;
            return self.lookup_answer(waiter, ok);
        }
        // 正在问的话就等那一次的答案，不另问
        self.lookup.waiters.push(waiter);
        if self.lookup.pinging.is_none() {
            self.lookup_ping();
        }
    }

    fn lookup_answer(&mut self, waiter: PingWaiter, ok: bool) {
        match waiter {
            PingWaiter::Status(reply) => {
                let source = self.lookup_source();
                reply.ok(json!({
                    "ok": ok,
                    "source": if source == LookupSource::Own { "ai" } else { "player" },
                    "origin": source.origin(&self.lookup.origin),
                    "path": source.path(),
                }))
            }
            PingWaiter::Hold(id) => self.lookup_after_ping(id, ok),
        }
    }

    /// 现在用哪种查词页面
    pub fn lookup_source(&self) -> LookupSource {
        LookupSource::from_setting(&self.settings.value.lookup_source)
    }

    /// 给管理窗口：查词能不能用、页面在哪（`{ ok, source, origin, path }`）。
    pub fn lookup_status(&mut self, fresh: bool, reply: Reply) {
        self.lookup_available(fresh, PingWaiter::Status(reply));
    }

    /// 把课堂播放器打开：这条链接由它的启动器（一个没有窗口的小应用）接管，服务没在运行就启动起来，已经在运行就什么都不做。
    /// 不把那个启动器切到前台——它没有窗口，切过去只会让用户正用着的窗口变成不活动的。
    pub fn lookup_open_player(&mut self, reply: Reply) {
        let tx = self.tx.clone();
        let spawned = thread::Builder::new().name("lookup-open".into()).spawn(move || {
            let error = open_link(LOOKUP_START_LINK, false).err();
            tx.call(move |core| core.lookup_player_opened(error, reply));
        });
        if let Err(err) = spawned {
            eprintln!("[lookup] 打不开课堂播放器：{err}");
        }
    }

    fn lookup_player_opened(&mut self, error: Option<String>, reply: Reply) {
        match error {
            None => {
                self.lookup.ping_at = 0;
                reply.ok(true);
            }
            Some(err) => {
                eprintln!("[lookup] 打不开课堂播放器：{err}");
                reply.ok(false);
            }
        }
    }

    /// 管理窗口的读书页里嵌着查词页面，它想去别的地址的时候来问（见 `frame_may_go`）。
    pub fn lookup_frame_may_go(&self, url: &str) -> bool {
        frame_may_go(&self.tx, &self.lookup.origin, url)
    }

    /// 设置变了。
    pub fn lookup_apply_settings(&mut self, changed: &[String]) {
        let has = |key: &str| changed.iter().any(|c| c == key);
        if has("bookLookup") && !self.settings.value.book_lookup {
            self.lookup_close(false);
        }
        // 换了查词页面：旧的小窗拆掉（下次停住时装新的），上次问到的「能不能用」作废
        if has("lookupSource") {
            self.lookup_close(false);
            self.lookup_destroy();
            self.lookup.ping_at = 0;
        }
        if has("hideFromCapture") {
            if let Some(win) = self.lookup_window() {
                let _ = win.set_content_protected(self.settings.value.hide_from_capture);
            }
        }
    }

    /// 把小窗收起来，带子接着滚。dismissed：是用户自己关的。
    pub fn lookup_close(&mut self, dismissed: bool) {
        self.lookup.pending = None;
        self.lookup.anchor = None;
        self.lookup.shown_key.clear();
        self.lookup.busy = false;
        self.lookup.left_at = 0;
        self.timers.clear(&Timer::Lookup(LookupTimer::Watch));
        if dismissed && self.lookup.on_band {
            self.lookup.dismissed = true;
        }
        self.lookup.visible = false;
        if let Some(win) = self.lookup_window() {
            let _ = mac::on_main(&self.app, move |mtm| mac::hide(mtm, &win));
            self.timers.set(Timer::Lookup(LookupTimer::Destroy), self.lookup.idle_destroy_ms);
        }
        if !self.lookup.disposed {
            self.overlay_pin_book(false, None);
        }
    }

    pub fn lookup_dispose(&mut self) {
        self.lookup.disposed = true;
        self.lookup_close(false);
        self.lookup_destroy();
    }

    // ───────────────────────── 弹幕层那边来的 ─────────────────────────

    /// 阅读带换了窗口、换了一场（后退、前进、调了外观……）、书收起来了：小窗里的那几句已经不在屏幕上了
    pub fn lookup_on_book_host(&mut self) {
        // 原来那个窗口没了，它不会再来报「鼠标移开了」：鼠标在不在带子上、刚才是不是关过小窗，都从头算
        self.lookup.on_band = false;
        self.lookup.dismissed = false;
        self.lookup_close(false);
    }

    /// 鼠标在阅读带上停住了 / 移开了（None）。
    /// session：阅读带的第几场；hold.top / bottom：带子在弹幕窗口里的上下边；hold.seqs：带子上看得见的是哪几小段
    pub fn lookup_on_book_hold(&mut self, session: i64, hold: Option<Hold>) {
        let Some(hold) = hold else {
            self.lookup.on_band = false;
            self.lookup.dismissed = false;
            // 小窗还没显示出来鼠标就走了：这一次作废（正在加载的窗口闲置一阵后销毁），带子上那句「播放器没开」的提示也撤掉。
            // 已经显示出来的不在这里收：鼠标多半是挪到小窗上去了，由 lookup_watch 盯着
            if !self.lookup.visible {
                self.lookup_close(false);
            }
            return;
        };
        self.lookup.on_band = true;
        if self.lookup.disposed || !self.settings.value.book_lookup || self.lookup.dismissed || self.lookup.busy {
            return;
        }
        let payload = self.lookup_reader_text(&hold.seqs);
        let area = self.overlay_book_area();
        let (Some(payload), Some(area)) = (payload, area) else { return };
        let key = hold_key(session, &hold.seqs);
        if self.lookup.visible && key == self.lookup.shown_key {
            return;
        }

        self.lookup.request_seq += 1;
        let id = self.lookup.request_seq;
        self.lookup.pending = Some(Request {
            id,
            key,
            payload,
            band: Band { top: hold.top, bottom: hold.bottom },
            area: Area { x: area.x, y: area.y, width: area.width, height: area.height },
            cursor_x: mac::cursor_point().0,
        });
        self.lookup_available(false, PingWaiter::Hold(id));
    }

    /// 问完了播放器在不在，接着 lookup_on_book_hold 往下做。
    fn lookup_after_ping(&mut self, id: u64, ok: bool) {
        // 问的这一会儿里鼠标已经走了、或者换了一批文字：这一次作废
        if self.lookup.pending.as_ref().map(|r| r.id) != Some(id) || !self.lookup.on_band || self.lookup.disposed {
            return;
        }
        if !ok {
            self.lookup.pending = None;
            self.overlay_pin_book(false, Some("offline"));
            return;
        }
        self.lookup_ensure_window();
        if self.lookup.ready {
            self.lookup_show();
        }
    }

    /// 阅读带上这几小段的文字和它们所在的整段（原 `this.reader.lookup(hold.seqs)`）：
    /// `{ book: { id, title }, lang, text, context }`，没在读书、对不上就是 None。
    fn lookup_reader_text(&self, seqs: &[i64]) -> Option<Value> {
        self.reader_lookup(seqs)
    }

    // ───────────────────────── 小窗 ─────────────────────────

    /// 在后台线程上问一次播放器在不在，答案送回 core 线程（lookup_ping_done）。
    fn lookup_ping(&mut self) {
        self.lookup.ping_seq += 1;
        let generation = self.lookup.ping_seq;
        self.lookup.pinging = Some(generation);
        // 接了连接却一直不回话的，到时间也算没开
        self.timers.set(Timer::Lookup(LookupTimer::PingLate), PING_TIMEOUT_MS + 200);
        let origin = self.lookup.origin.clone();
        let source = self.lookup_source();
        let tx = self.tx.clone();
        let spawned = thread::Builder::new().name("lookup-ping".into()).spawn(move || {
            let ok = source.available(&origin);
            tx.call(move |core| core.lookup_ping_done(generation, ok));
        });
        if spawned.is_err() {
            self.lookup_ping_done(generation, false);
        }
    }

    fn lookup_ping_done(&mut self, generation: u64, ok: bool) {
        if self.lookup.pinging != Some(generation) {
            return;
        }
        self.timers.clear(&Timer::Lookup(LookupTimer::PingLate));
        self.lookup.ping_at = now_ms();
        self.lookup.ping_ok = ok;
        self.lookup.pinging = None;
        for waiter in std::mem::take(&mut self.lookup.waiters) {
            self.lookup_answer(waiter, ok);
        }
    }

    fn lookup_ensure_window(&mut self) {
        self.timers.clear(&Timer::Lookup(LookupTimer::Destroy));
        if self.lookup.win.is_some() || self.quitting {
            return;
        }
        if self.app.get_webview_window(LABEL).is_some() {
            // 上一个小窗还在销毁的路上，名字还占着：等它没了再建
            self.timers.set(Timer::Lookup(LookupTimer::Rebuild), REBUILD_RETRY_MS);
            return;
        }
        self.lookup.ready = false;
        self.lookup.loaded = false;
        let theme = strip_theme(&self.settings.value.book_theme);
        let protect = self.settings.value.hide_from_capture;
        let background = self.lookup_panel_background(theme);
        let source = self.lookup_source();
        let url = match source.page_url(&self.lookup.origin, theme).parse() {
            Ok(url) => url,
            Err(err) => {
                eprintln!("[lookup] 查词页面的地址不对：{err}");
                return;
            }
        };
        self.lookup.win_seq += 1;
        let instance = self.lookup.win_seq;
        let origin = self.lookup.origin.clone();
        let (nav_tx, load_tx, close_tx) = (self.tx.clone(), self.tx.clone(), self.tx.clone());

        let built = WebviewWindowBuilder::new(&self.app, LABEL, WebviewUrl::External(url))
            .title(wr_core::i18n::tr("While Reader 查词", "While Reader lookup"))
            .inner_size(560.0, 120.0)
            .visible(false)
            .focused(false)
            .decorations(false)
            .resizable(false)
            .minimizable(false)
            .maximizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            // 窗口平时不是活动窗口：第一下点击就要直达页面里的词
            .accept_first_mouse(true)
            .shadow(true)
            .background_color(background)
            .content_protected(protect)
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            // 小窗用一个不落盘的独立会话：页面可能不是我们自己的，不和别的窗口共用存储，要什么权限一律不给
            .incognito(true)
            .on_permission_request(|_, _| PermissionResponse::Deny)
            .initialization_script_for_all_frames(crate::helpers::lang_script())
            .initialization_script(BRIDGE)
            // 只许待在查词页面上：不许跳去别处，不许开新窗口。
            // 两个例外都交给系统去办：页面想打开播放器（服务停了时它自己的「重新启动」）；解释里的网页链接用浏览器打开
            .on_navigation(move |url| {
                if url.as_str() == LOOKUP_START_LINK {
                    nav_tx.call(|core| core.lookup_open_player(Reply::none()));
                    return false;
                }
                // 第一次加载自己也要过这一关（Electron 的 will-navigate 不管第一次加载）
                source.is_page(&origin, url.as_str())
            })
            .on_new_window(|url, _features| {
                if matches!(url.scheme(), "http" | "https") {
                    let url = url.to_string();
                    thread::spawn(move || {
                        let _ = open_link(&url, true);
                    });
                }
                NewWindowResponse::Deny
            })
            .on_page_load(move |_, payload| {
                if payload.event() == PageLoadEvent::Started {
                    load_tx.call(move |core| core.lookup_page_started(instance));
                }
            })
            .build();
        let win = match built {
            Ok(win) => win,
            Err(err) => {
                eprintln!("[lookup] 建不了查词小窗：{err}");
                return;
            }
        };
        let panel = win.clone();
        let _ = mac::on_main(&self.app, move |mtm| {
            // 和详情卡片一样，比弹幕层高一级，盖在阅读带上面
            mac::make_floating_panel(
                mtm,
                &panel,
                FloatOptions { level: LEVEL_SCREEN_SAVER + 1, click_through: false, shadow: true },
            );
            take_focus_on_click(mtm, &panel);
        });
        // 小窗拿着焦点时被系统关掉（比如按了 ⌘W）：面板窗口不能直接关，要先换回原来的类再销毁（不然应用会崩）。
        // 拦下来，当成「窗口没了」（原来的 'closed'）
        win.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                close_tx.call(move |core| core.lookup_close_requested(instance));
            }
        });
        self.lookup.win = Some(instance);
        self.timers.set(Timer::Lookup(LookupTimer::Ready), self.lookup.ready_timeout_ms);
    }

    /// 页面开始加载了（Tauri 的 on_page_load）。
    fn lookup_page_started(&mut self, instance: u64) {
        if self.lookup.win != Some(instance) {
            return;
        }
        if !self.lookup.loaded {
            self.lookup.loaded = true;
            return;
        }
        // 同一个窗口又加载了一次：页面进程崩过、Tauri 自己重新加载了（原来的 render-process-gone）
        self.lookup_destroy();
    }

    /// 查词小窗里的页面进程崩了：拆掉，下次停住时重建
    pub fn lookup_page_gone(&mut self) {
        self.lookup_destroy();
    }

    /// 页面迟迟没准备好：这一次开不了。
    fn lookup_ready_timeout(&mut self) {
        if self.lookup.win.is_none() || self.lookup.ready {
            return;
        }
        if self.lookup.loaded {
            self.lookup_close(false);
            self.lookup_destroy();
            return;
        }
        // 连加载都没开始：页面没加载出来（Tauri 没有 did-fail-load，到这时候才知道），按加载失败处理
        self.lookup_load_failed();
    }

    /// 页面没加载出来（原来的 did-fail-load）
    fn lookup_load_failed(&mut self) {
        // 刚才还在、这会儿连不上了：当它没开
        self.lookup.ping_at = now_ms();
        self.lookup.ping_ok = false;
        let waiting = self.lookup.pending.is_some();
        self.lookup_close(false);
        self.lookup_destroy();
        if waiting && self.lookup.on_band && !self.lookup.disposed {
            self.overlay_pin_book(false, Some("offline"));
        }
    }

    /// 窗口被系统关掉（已经拦下来了）：当成窗口没了
    fn lookup_close_requested(&mut self, instance: u64) {
        if self.lookup.win == Some(instance) {
            self.lookup_destroy();
        }
    }

    /// 把窗口销毁。还显示着的话先收起来——不然带子会一直以为小窗开着、停在那里不滚。
    fn lookup_destroy(&mut self) {
        if self.lookup.visible {
            self.lookup_close(false);
        }
        self.timers.clear(&Timer::Lookup(LookupTimer::Destroy));
        self.timers.clear(&Timer::Lookup(LookupTimer::Ready));
        self.timers.clear(&Timer::Lookup(LookupTimer::Rebuild));
        let win = self.lookup_window();
        self.lookup.win = None;
        self.lookup.ready = false;
        self.lookup.loaded = false;
        if let Some(win) = win {
            self.lookup.destroying += 1;
            close_panel(&self.app, win);
        }
    }

    /// 窗口没了（core.rs 收到系统的「窗口没了」时调用）
    pub fn lookup_window_destroyed(&mut self) {
        // 自己销毁的
        if self.lookup.destroying > 0 {
            self.lookup.destroying -= 1;
            return;
        }
        if self.lookup.win.is_none() {
            return;
        }
        self.lookup.win = None;
        self.lookup.ready = false;
        self.lookup.loaded = false;
        if self.lookup.visible {
            self.lookup_close(false);
        }
    }

    /// 把要显示的那几小段交给页面；页面排好之后会报来高度，那时候再摆、再显示。
    fn lookup_show(&mut self) {
        if !self.lookup.ready || self.lookup.pending.is_none() {
            return;
        }
        let Some(win) = self.lookup_window() else { return };
        let Some(request) = self.lookup.pending.take() else { return };
        let settings = &self.settings.value;
        self.lookup.shown_key = request.key;
        // 带子在屏幕下方时小窗放上面，否则放下面
        self.lookup.anchor = Some(Anchor {
            band: request.band,
            area: request.area,
            cursor_x: request.cursor_x,
            below: settings.book_position != "bottom",
        });
        let theme = strip_theme(&settings.book_theme);
        let font_size = strip_font_size(&json!(settings.book_font_size));
        let _ = win.set_background_color(Some(self.lookup_panel_background(theme)));
        let mut message = show_message(&request.payload, theme, font_size);
        // 自带的页面：这本书收藏过的词带底色
        if self.lookup_source() == LookupSource::Own {
            let title = request.payload.pointer("/book/title").and_then(Value::as_str).unwrap_or("");
            message["saved"] = json!(self.saved_terms(title));
        }
        self.lookup_send(&message);
    }

    /// 页面报来了内容的高度：摆到带子旁边。还没显示的话现在显示。
    fn lookup_place(&mut self, height: f64) {
        let Some(anchor) = self.lookup.anchor else { return };
        let Some(win) = self.lookup_window() else { return };
        let placed = place_lookup(anchor.area, anchor.band, height, anchor.cursor_x, Some(anchor.below));
        let rect = Rect { x: placed.x, y: placed.y, width: placed.width, height: placed.height };
        let show = !self.lookup.visible;
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::set_frame(mtm, &win, rect);
            // 不抢焦点：用户正在别的应用里干活，只是把鼠标挪过来看一眼。要圈词的时候在小窗里点一下，焦点自然就过来了
            if show {
                mac::show_inactive(mtm, &win);
            }
        });
        if !show {
            return;
        }
        self.lookup.visible = true;
        self.lookup.left_at = 0;
        self.overlay_pin_book(true, None);
        self.timers.set(Timer::Lookup(LookupTimer::Watch), WATCH_MS);
    }

    /// 小窗开着的时候盯着光标：不在带子上、不在小窗上、也没在查词，过一小会儿就收起来。
    fn lookup_watch(&mut self) {
        if !self.lookup.visible {
            return;
        }
        let Some(win) = self.lookup_window() else { return };
        if self.lookup.on_band || self.lookup.busy || self.lookup_cursor_near(win) {
            self.lookup.left_at = 0;
            return;
        }
        let now = now_ms();
        if self.lookup.left_at == 0 {
            self.lookup.left_at = now;
        } else if now - self.lookup.left_at >= LEAVE_GRACE_MS {
            self.lookup_close(false);
        }
    }

    /// 光标在小窗上，或者在小窗和带子中间的那道缝里。
    fn lookup_cursor_near(&self, win: WebviewWindow) -> bool {
        let point = mac::cursor_point();
        let Some(bounds) = mac::on_main(&self.app, move |mtm| mac::frame(mtm, &win)).flatten() else { return false };
        cursor_near(point, bounds, self.lookup.anchor.as_ref())
    }

    /// 查词页面发来的消息（ipc.rs 的 lookup_msg 转过来，url 是小窗现在的地址）。
    /// 只认小窗自己的主框架、而且它确实还待在查词页面上。
    pub fn lookup_message(&mut self, url: &str, msg: Value) {
        let source = self.lookup_source();
        if self.lookup.win.is_none() || !source.is_page(&self.lookup.origin, url) {
            return;
        }
        let Some(message) = reader_message(&msg) else { return };
        match message {
            ReaderMessage::Ready => {
                self.lookup.ready = true;
                self.timers.clear(&Timer::Lookup(LookupTimer::Ready));
                self.lookup_show();
            }
            ReaderMessage::Size { height } => self.lookup_place(height),
            ReaderMessage::Busy { busy } => self.lookup.busy = busy,
            ReaderMessage::Close => self.lookup_close(true),
            ReaderMessage::Down => {
                // 用着用着播放器停了：页面自己顶上有提示。这里只记下它不在了，下次不白开
                self.lookup.ping_at = now_ms();
                self.lookup.ping_ok = false;
            }
            ReaderMessage::Up => self.lookup.ping_at = 0,
            ReaderMessage::ReadFrom { .. } => {}
            // 自带的页面：查一个词、收藏。答案发回页面（小窗那时可能已经换了一个，那就算了）
            ReaderMessage::Explain { id, data } if source == LookupSource::Own => {
                let win = self.lookup.win;
                self.lookup_term(&data, move |core, answer| {
                    if core.lookup.win == win {
                        core.lookup_send(&answer_message("explained", &id, answer));
                    }
                });
            }
            ReaderMessage::Save { id, data } if source == LookupSource::Own => {
                let answer = self.save_term(&data);
                self.lookup_send(&answer_message("saved", &id, answer));
            }
            ReaderMessage::Explain { .. } | ReaderMessage::Save { .. } => {}
        }
    }

    pub fn lookup_on_timer(&mut self, timer: &Timer) {
        let Timer::Lookup(timer) = timer else { return };
        match timer {
            LookupTimer::Watch => {
                // setInterval：收起来（lookup_close）时才停
                self.timers.set(Timer::Lookup(LookupTimer::Watch), WATCH_MS);
                self.lookup_watch();
            }
            LookupTimer::Destroy => self.lookup_destroy(),
            LookupTimer::Ready => self.lookup_ready_timeout(),
            LookupTimer::PingLate => {
                if let Some(generation) = self.lookup.pinging {
                    self.lookup_ping_done(generation, false);
                }
            }
            LookupTimer::Rebuild => {
                if self.lookup.win.is_none()
                    && self.lookup.pending.is_some()
                    && self.lookup.on_band
                    && !self.lookup.disposed
                {
                    self.lookup_ensure_window();
                }
            }
        }
    }

    // ───────────────────────── 小工具 ─────────────────────────

    fn lookup_window(&self) -> Option<WebviewWindow> {
        self.lookup.win?;
        self.app.get_webview_window(LABEL)
    }

    /// 发给页面（原 webContents.send('lookup:send', …)：bridge 里的 __wrLookupSend 转成页面收到的 postMessage）
    fn lookup_send(&self, message: &Value) {
        let Some(win) = self.lookup_window() else { return };
        let Ok(json) = serde_json::to_string(message) else { return };
        let _ = win.eval(format!("window.__wrLookupSend&&window.__wrLookupSend({json})"));
    }

    /// 这套配色下小窗的底色（'auto' 跟系统）。
    pub(crate) fn lookup_panel_background(&self, theme: &str) -> Color {
        panel_background(theme, || mac::on_main(&self.app, system_dark).unwrap_or(false))
    }
}

/// 小窗里现在是哪几小段：`第几场:小段,小段`
fn hold_key(session: i64, seqs: &[i64]) -> String {
    let seqs: Vec<String> = seqs.iter().map(i64::to_string).collect();
    format!("{session}:{}", seqs.join(","))
}

/// 交给页面的 show：`{ type: 'show', ...阅读器给的, theme, fontSize }`
fn show_message(payload: &Value, theme: &str, font_size: f64) -> Value {
    let mut message = Map::new();
    message.insert("type".into(), json!("show"));
    if let Some(fields) = payload.as_object() {
        for (key, value) in fields {
            message.insert(key.clone(), value.clone());
        }
    }
    message.insert("theme".into(), json!(theme));
    message.insert("fontSize".into(), num_value(font_size));
    Value::Object(message)
}

/// 解释、收藏的答案：`{ type, id, ...answer }`
fn answer_message(kind: &str, id: &str, answer: Value) -> Value {
    let mut message = Map::new();
    message.insert("type".into(), json!(kind));
    message.insert("id".into(), json!(id));
    if let Value::Object(fields) = answer {
        message.extend(fields);
    }
    Value::Object(message)
}

/// 这套配色下小窗的底色。system_dark 只在跟系统（'auto'）时才去问。
fn panel_background(theme: &str, system_dark: impl FnOnce() -> bool) -> Color {
    let dark = theme == "dark" || (theme == "auto" && system_dark());
    if dark {
        PAGE_BACKGROUND_DARK
    } else {
        PAGE_BACKGROUND_LIGHT
    }
}

/// 光标在小窗上，或者在小窗和带子中间的那道缝里（point、bounds 都是屏幕坐标）。
fn cursor_near(point: (f64, f64), bounds: Rect, anchor: Option<&Anchor>) -> bool {
    let (x, y) = point;
    let mut top = bounds.y - HIT_PAD;
    let mut bottom = bounds.y + bounds.height + HIT_PAD;
    if let Some(Anchor { band, area, .. }) = anchor {
        top = top.min(area.y + band.top);
        bottom = bottom.max(area.y + band.bottom);
    }
    x >= bounds.x - HIT_PAD && x <= bounds.x + bounds.width + HIT_PAD && y >= top && y <= bottom
}

/// 系统现在是不是深色（同 Electron 的 nativeTheme.shouldUseDarkColors）。
fn system_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    let names = NSArray::from_retained_slice(&[
        NSString::from_str("NSAppearanceNameAqua"),
        NSString::from_str("NSAppearanceNameDarkAqua"),
    ]);
    // SAFETY: effectiveAppearance、bestMatchFromAppearancesWithNames: 是 NSApplication、NSAppearance 公开的方法，
    // 返回的对象由 Retained 管着；只在主线程上调
    unsafe {
        let appearance: Option<Retained<AnyObject>> = msg_send![&*app, effectiveAppearance];
        let Some(appearance) = appearance else { return false };
        let best: Option<Retained<NSString>> = msg_send![&*appearance, bestMatchFromAppearancesWithNames: &*names];
        best.is_some_and(|name| name.to_string() == "NSAppearanceNameDarkAqua")
    }
}

/// 面板默认「点到要打字的地方才拿焦点」，网页里点哪都不算——那样圈词、按 Esc 都收不到键盘。
/// 这个窗口要能拿到焦点（和 Electron 的 type: 'panel' 一样，点一下就拿到）。面板窗口拿焦点不会把整个应用带到前面来
pub(crate) fn take_focus_on_click(_mtm: MainThreadMarker, window: &WebviewWindow) {
    let Ok(ptr) = window.ns_window() else { return };
    // SAFETY: Tauri 给的就是这个窗口的 NSWindow；窗口活着期间指针有效，只在主线程上用
    let Some(ns) = (unsafe { (ptr as *const NSWindow).as_ref() }) else { return };
    if let Some(panel) = ns.downcast_ref::<NSPanel>() {
        panel.setBecomesKeyOnlyIfNeeded(false);
    }
}

/// 面板收起来以后过这么久才销毁
const CLOSE_SETTLE_MS: u64 = 200;
/// 收起来了、还没销毁的面板有几个
static CLOSING: AtomicUsize = AtomicUsize::new(0);

/// 退出前等收起来的面板销毁完（最多半秒多）：紧接着的 `mac::release_all_panels` 是立刻换类的，
/// 拿过焦点的小窗这时候换会崩。在 core 线程上调
pub(crate) fn wait_panels_closed() {
    for _ in 0..30 {
        if CLOSING.load(Ordering::SeqCst) == 0 {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// 关掉面板窗口：先收起来，隔一拍，在主线程上把窗口类换回来（见 `mac::release_panel`），再销毁。
///
/// 中间这一拍不能省：拿过键盘焦点的窗口，系统（Touch Bar 那一套）会在它身上挂观察者，收起来之后的下一轮画面刷新才摘掉；
/// 没等它摘掉就换类，摘的时候抛异常、整个应用崩掉。
pub(crate) fn close_panel(app: &AppHandle, win: WebviewWindow) {
    let target = win.clone();
    let _ = mac::on_main(app, move |mtm| mac::hide(mtm, &target));
    let app = app.clone();
    CLOSING.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(CLOSE_SETTLE_MS));
        let _ = mac::on_main(&app, move |mtm| {
            mac::release_panel(mtm, &win);
            let _ = win.destroy();
        });
        CLOSING.fetch_sub(1, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// 在本机开一个只回一次话的小服务，返回它的地址
    fn serve_once(reply: Option<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            match reply {
                Some(reply) => {
                    let _ = stream.write_all(reply.as_bytes());
                }
                // 接了连接却一直不回话
                None => thread::sleep(Duration::from_secs(5)),
            }
        });
        origin
    }

    fn http(status: &str, body: &str) -> &'static str {
        let text = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        Box::leak(text.into_boxed_str())
    }

    #[test]
    fn ping_needs_the_player_to_name_itself() {
        assert!(ping_player(&serve_once(Some(http("200 OK", r#"{"app":"lecture-player"}"#)))));
        assert!(!ping_player(&serve_once(Some(http("200 OK", r#"{"app":"something-else"}"#)))));
        assert!(!ping_player(&serve_once(Some(http("200 OK", "not json")))));
        assert!(!ping_player(&serve_once(Some(http("200 OK", "null")))));
        assert!(!ping_player(&serve_once(Some(http("500 Internal Server Error", r#"{"app":"lecture-player"}"#)))));
    }

    #[test]
    fn ping_gives_up_on_closed_or_silent_ports() {
        let closed = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port())
        };
        assert!(!ping_player(&closed));
        let started = Instant::now();
        assert!(!ping_player(&serve_once(None)));
        let waited = started.elapsed().as_millis() as u64;
        assert!((PING_TIMEOUT_MS - 100..PING_TIMEOUT_MS + 1000).contains(&waited), "等了 {waited} 毫秒");
    }

    #[test]
    fn hold_key_joins_like_js() {
        assert_eq!(hold_key(3, &[12, 13, 14]), "3:12,13,14");
        assert_eq!(hold_key(1, &[]), "1:");
    }

    #[test]
    fn show_message_spreads_the_payload() {
        let payload = json!({ "book": { "id": "b1", "title": "T" }, "lang": "ja-JP", "text": "猫", "context": "猫がいる" });
        let message = show_message(&payload, "eye", 21.0);
        assert_eq!(
            serde_json::to_string(&message).unwrap(),
            r#"{"type":"show","book":{"id":"b1","title":"T"},"lang":"ja-JP","text":"猫","context":"猫がいる","theme":"eye","fontSize":21}"#
        );
        // 字号跟着阅读带走（34 号的带子 → 19）
        assert_eq!(strip_font_size(&json!(34)), 19.0);
    }

    #[test]
    fn panel_background_follows_theme() {
        assert_eq!(panel_background("dark", || panic!("不该问系统")), PAGE_BACKGROUND_DARK);
        assert_eq!(panel_background("eye", || panic!("不该问系统")), PAGE_BACKGROUND_LIGHT);
        assert_eq!(panel_background("auto", || true), PAGE_BACKGROUND_DARK);
        assert_eq!(panel_background("auto", || false), PAGE_BACKGROUND_LIGHT);
    }

    #[test]
    fn cursor_near_covers_the_gap_to_the_band() {
        // 屏幕 1440×900，带子在下方（窗口里 780–840），小窗放在带子上面
        let area = Area { x: 0.0, y: 25.0, width: 1440.0, height: 875.0 };
        let band = Band { top: 780.0, bottom: 840.0 };
        let placed = place_lookup(area, band, 150.0, 700.0, Some(false));
        assert_eq!((placed.x, placed.y, placed.width, placed.height), (340.0, 645.0, 720.0, 150.0));
        let bounds = Rect { x: placed.x, y: placed.y, width: placed.width, height: placed.height };
        let anchor = Anchor { band, area, cursor_x: 700.0, below: false };
        // 小窗上、四边各多 6 像素
        assert!(cursor_near((700.0, 700.0), bounds, Some(&anchor)));
        assert!(cursor_near((334.0, 639.0), bounds, Some(&anchor)));
        assert!(!cursor_near((333.0, 700.0), bounds, Some(&anchor)));
        assert!(!cursor_near((700.0, 638.0), bounds, Some(&anchor)));
        // 小窗和带子中间的缝（小窗下边 795，带子上边 805）、带子本身（横向不超出小窗）都算
        assert!(cursor_near((700.0, 803.0), bounds, Some(&anchor)));
        assert!(cursor_near((700.0, 865.0), bounds, Some(&anchor)));
        assert!(!cursor_near((700.0, 866.0), bounds, Some(&anchor)));
        assert!(!cursor_near((1200.0, 820.0), bounds, Some(&anchor)));
        // 不知道带子在哪就只看小窗
        assert!(cursor_near((700.0, 801.0), bounds, None));
        assert!(!cursor_near((700.0, 803.0), bounds, None));
    }

    #[test]
    fn placement_below_when_band_is_not_at_the_bottom() {
        // bookPosition 'top' → below = true：小窗放在带子下面，窗口往下长
        let area = Area { x: 0.0, y: 25.0, width: 1440.0, height: 875.0 };
        let band = Band { top: 40.0, bottom: 100.0 };
        let placed = place_lookup(area, band, 200.0, 20.0, Some(true));
        assert_eq!((placed.x, placed.y, placed.width, placed.height, placed.below), (12.0, 135.0, 720.0, 200.0, true));
    }

    #[test]
    fn source_checks_pages_on_the_origin() {
        let origin = LOOKUP_ORIGIN;
        let player = LookupSource::Player;
        let url = player.page_url(origin, "eye");
        assert_eq!(url, "http://localhost:5177/reader.html?mode=strip&theme=eye");
        assert!(player.is_page(origin, &url));
        assert!(!player.is_page(origin, "http://localhost:5178/reader.html"));
        assert!(!player.is_page(origin, "http://localhost:5177/index.html"));
        assert!(!player.is_page(origin, "tauri://localhost/renderer/lookup/index.html"));
        // 自带的：不管播放器在哪
        let own = LookupSource::Own;
        let url = own.page_url(origin, "dark");
        assert_eq!(url, "tauri://localhost/renderer/lookup/index.html?mode=strip&theme=dark");
        assert!(own.is_page(origin, &url));
        assert!(!own.is_page(origin, "http://localhost:5177/reader.html"));
        assert!(!own.is_page(origin, "tauri://localhost/renderer/manager/index.html"));
        assert_eq!(LookupSource::from_setting("ai"), own);
        assert_eq!(LookupSource::from_setting("player"), player);
        assert_eq!(LookupSource::from_setting("???"), own);
        assert!(own.available(origin));
    }

    #[test]
    fn answers_carry_type_and_id() {
        let message = answer_message("explained", "e-1", json!({ "ok": true, "dict": [{ "name": "词典" }] }));
        assert_eq!(serde_json::to_string(&message).unwrap(), r#"{"type":"explained","id":"e-1","ok":true,"dict":[{"name":"词典"}]}"#);
    }
}
