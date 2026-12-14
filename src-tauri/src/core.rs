//! 应用的「事件循环」：一条线程独占全部状态，一件一件处理消息和到点的定时器（原 `src/main/main.js` 的主体）。

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tokio::sync::oneshot;
use wr_core::defaults::{BOOK_LAYOUT_SETTINGS, SHORTCUT_SETTINGS};
use wr_core::library::Library;

use crate::audio_watch::AudioWatchState;
use crate::engine::EngineState;
use crate::inbox_watch::InboxState;
use crate::lookup::LookupState;
use crate::manager::ManagerState;
use crate::overlay::OverlayState;
use crate::reader_host::ReaderState;
use crate::settings_store::SettingsStore;
use crate::shortcuts::ShortcutsState;
use crate::speech::SpeechState;
use crate::timers::{Timer, Timers};
use crate::touchbar::TouchBarState;
use crate::tray::TrayState;
use crate::updater::UpdateState;

pub type CoreFn = Box<dyn FnOnce(&mut Core) + Send>;

pub enum Msg {
    /// 在 core 线程上跑一段代码（菜单、快捷键、后台工作做完……都走这个）
    Call(CoreFn),
    /// 页面发来的调用
    Ipc(IpcCall),
}

/// 发消息给 core 线程的口子。哪个线程都能用，从不阻塞。
#[derive(Clone)]
pub struct Tx(mpsc::Sender<Msg>);

impl Tx {
    pub fn new(sender: mpsc::Sender<Msg>) -> Self {
        Tx(sender)
    }

    pub fn send(&self, msg: Msg) {
        let _ = self.0.send(msg);
    }

    pub fn call(&self, f: impl FnOnce(&mut Core) + Send + 'static) {
        self.send(Msg::Call(Box::new(f)));
    }
}

pub struct IpcCall {
    /// 发来的窗口
    pub label: String,
    pub channel: String,
    pub args: Vec<Value>,
    pub reply: Reply,
}

/// 给页面回话。可以先存起来以后再回（比如等对话框、等朗读读完）；没回就丢掉的话，页面收到 null（JS 的 undefined）。
pub struct Reply(Option<oneshot::Sender<Result<Value, String>>>);

impl Reply {
    pub fn new(sender: oneshot::Sender<Result<Value, String>>) -> Self {
        Reply(Some(sender))
    }

    /// 不用回话的（页面那头没在等）
    pub fn none() -> Self {
        Reply(None)
    }

    pub fn ok(mut self, value: impl Serialize) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(serde_json::to_value(value).map_err(|e| e.to_string()));
        }
    }

    pub fn err(mut self, message: impl Into<String>) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(Err(message.into()));
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(Ok(Value::Null));
        }
    }
}

const SAMPLE_DECKS: &[(&str, &str)] = &[
    ("english-words.json", include_str!("../../assets/samples/english-words.json")),
    ("knowledge.json", include_str!("../../assets/samples/knowledge.json")),
];

/// 英文界面的新用户拿到的示例词库：说英语的人学日语
const SAMPLE_DECKS_EN: &[(&str, &str)] = &[
    ("japanese-words-en.json", include_str!("../../assets/samples/japanese-words-en.json")),
    ("japanese-phrases-en.json", include_str!("../../assets/samples/japanese-phrases-en.json")),
];

// 重新启动时带给新实例的参数：重启前管理窗口开着的话，重启后接着打开（等号后面是当时在看的那一页）
pub const REOPEN_FLAG: &str = "--reopen-manager";

pub struct Core {
    pub app: AppHandle,
    pub tx: Tx,
    pub timers: Timers,
    pub data_dir: PathBuf,
    pub settings: SettingsStore,
    pub library: Library,
    pub manager: ManagerState,
    pub overlay: OverlayState,
    pub engine: EngineState,
    pub speech: SpeechState,
    pub touchbar: TouchBarState,
    pub audio: AudioWatchState,
    pub reader: ReaderState,
    pub lookup: LookupState,
    pub select: crate::select::SelectState,
    pub shortcuts: ShortcutsState,
    pub tray: TrayState,
    pub inbox: InboxState,
    /// 自动更新（updater.rs）
    pub update: UpdateState,
    /// 书是在弹幕窗口里滚的，所以读书要把弹幕总开关打开。开关原来关着（不想看词库弹幕）的话，这只是为了读书临时开的：
    /// 书收起来之后关回去。期间用户自己动过开关，就听用户的，不再替他关。
    pub enabled_for_reading: bool,
    switching_for_reading: bool,
    /// 锁屏 / 睡眠：这期间不在屏幕上留任何弹幕窗口，回来后恢复
    locked: bool,
    suspended: bool,
    /// 书正在滚的时候别让屏幕自己睡着
    awake: Option<u32>,
    /// 正在退出：此后不再建任何窗口
    pub quitting: bool,
    /// 收完尾了，事件循环可以结束
    pub done: bool,
}

impl Core {
    pub fn new(app: AppHandle, tx: Tx, data_dir: PathBuf) -> Self {
        Core {
            settings: SettingsStore::new(&data_dir),
            library: Library::new(&data_dir),
            app,
            tx,
            timers: Timers::default(),
            data_dir,
            manager: ManagerState::default(),
            overlay: OverlayState::default(),
            engine: EngineState::default(),
            speech: SpeechState::default(),
            touchbar: TouchBarState::default(),
            audio: AudioWatchState::default(),
            reader: ReaderState::default(),
            lookup: LookupState::default(),
            select: Default::default(),
            shortcuts: ShortcutsState::default(),
            tray: TrayState::default(),
            inbox: InboxState::default(),
            update: UpdateState::default(),
            enabled_for_reading: false,
            switching_for_reading: false,
            locked: false,
            suspended: false,
            awake: None,
            quitting: false,
            done: false,
        }
    }

    /// 启动（原 main.js 的 main()）
    pub fn start(&mut self, args: &[String]) {
        self.settings.load();
        self.library.load();
        let first_run = self.library.is_first_run;
        if first_run {
            self.seed_samples();
        }
        self.bookshelf_load();
        self.reader_init();
        crate::manager::build_app_menu(&self.app);
        self.sync_shortcuts();

        // 第一次运行、或者不是开机自启的后台模式时，启动就把管理窗口打开；
        // 是「重新启动」开起来的话，重启前管理窗口开着就接着打开
        let reopen = args.iter().find(|a| a.starts_with(REOPEN_FLAG)).cloned();
        let background = reopen.is_none()
            && (args.iter().any(|a| a == "--hidden") || (self.settings.value.launch_at_login && !first_run));

        self.tray_create();
        // 应用没开时攒下的文件在这里一次收完，要赶在引擎开始抽词之前
        self.inbox_start();
        // 收件箱收完再抄，刚收进来的词也在里面
        self.cloud_start();
        self.engine_refresh();
        self.dev_start();
        self.update_start();
        self.sync_audio_watch();
        let reopen_view = reopen.as_deref().and_then(|r| r.get(REOPEN_FLAG.len() + 1..)).map(str::to_string);
        if !background {
            let view = if first_run { Some("welcome".to_string()) } else { reopen_view.filter(|v| valid_reopen_view(v)) };
            self.show_manager(view);
        }
    }

    /// 第一次运行时放两个示例词库进去，装好就能看到弹幕。
    fn seed_samples(&mut self) {
        let samples = if wr_core::i18n::is_en() { SAMPLE_DECKS_EN } else { SAMPLE_DECKS };
        for (file, text) in samples {
            // 示例词库都是 JSON；解析不了（不是 JSON）就跳过
            let Some(parsed) = wr_core::parse_import::parse_import(text, file) else {
                eprintln!("[samples] {file}: 解析不了");
                continue;
            };
            if parsed.cards.is_empty() {
                continue;
            }
            let cards = serde_json::to_value(&parsed.cards).unwrap_or(Value::Null);
            let deck_id = self.library.create_deck(&json!({ "name": parsed.deck_name })).id.clone();
            self.library.add_cards(&deck_id, &cards, false);
        }
    }

    pub fn run(&mut self, rx: mpsc::Receiver<Msg>) {
        while !self.done {
            let msg = match self.next_deadline() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(msg) => Some(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => break,
                },
            };
            if let Some(msg) = msg {
                match msg {
                    Msg::Call(f) => f(self),
                    Msg::Ipc(call) => self.on_ipc(call),
                }
            }
            let now = Instant::now();
            for timer in self.timers.take_due(now) {
                self.on_timer(timer);
            }
            self.flush_due(now);
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        [
            self.timers.next_deadline(),
            self.settings.file.due(),
            self.library.due(),
            self.bookshelf_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn flush_due(&mut self, now: Instant) {
        if self.settings.file.is_due(now) {
            self.settings.flush();
        }
        self.library.flush_due(now);
        self.bookshelf_flush_due(now);
    }

    /// 全部写下去（退出时）
    pub fn flush_all(&mut self) {
        self.settings.flush();
        self.library.flush();
        self.bookshelf_flush();
    }

    fn on_timer(&mut self, timer: Timer) {
        match timer {
            Timer::PushState => self.push_state_now(),
            Timer::TrayUpdate => self.tray_update(),
            Timer::DockHide => self.manager_hide_dock(),
            Timer::UpdateCheck => self.update_on_timer(),
            Timer::ForceExit => std::process::exit(0),
            Timer::EngineTick | Timer::EngineSnooze => self.engine_on_timer(&timer),
            Timer::OverlaySync | Timer::CursorPoll | Timer::CardHide | Timer::CardDestroy | Timer::TouchBarCardWatch => {
                self.overlay_on_timer(&timer)
            }
            Timer::InboxDrain | Timer::InboxRescan | Timer::CloudWrite => self.inbox_on_timer(&timer),
            Timer::Speech(_) => self.speech_on_timer(&timer),
            Timer::TouchBar(_) => self.touchbar_on_timer(&timer),
            Timer::Audio(_) => self.audio_on_timer(&timer),
            Timer::Reader(_) => self.reader_on_timer(&timer),
            Timer::Lookup(_) => self.lookup_on_timer(&timer),
            Timer::PickHide => self.select_hide_pick(),
            Timer::DevEval => self.dev_poll(),
        }
    }

    // ───────────────────────── 设置 ─────────────────────────

    pub fn update_settings(&mut self, patch: &Value) {
        let changed = self.settings.update(patch);
        if !changed.is_empty() {
            self.on_settings_change(&changed);
        }
    }

    fn on_settings_change(&mut self, changed: &[String]) {
        let has = |key: &str| changed.iter().any(|c| c == key);
        let next = self.settings.value.clone();
        self.overlay_apply_settings(changed);
        self.lookup_apply_settings(changed);
        self.select_apply_settings(changed);
        if has("enabled") {
            if !self.switching_for_reading {
                self.enabled_for_reading = false;
            }
            // 手动打开开关等于「别暂停了」
            if next.enabled {
                self.engine_clear_snooze();
            }
            self.engine_refresh();
        } else if has("target") {
            self.engine_retarget();
        }
        // 朗读刚被关掉、或者换了语音：正在读的别读完了
        let speak_off = (has("speakOnAppear") || has("speakOnHover")) && !next.speak_on_appear && !next.speak_on_hover;
        if speak_off || has("voiceEngine") {
            self.speech_cancel();
        }
        if ["quietWhenAudio", "quietWhenMic", "speakOnAppear", "speakOnHover", "bookSpeak", "enabled"].iter().any(|k| has(k)) {
            self.sync_audio_watch();
        }
        if has("audioIgnore") || has("micIgnore") {
            self.audio_refresh();
        }
        if has("intervalSec") {
            self.engine_rearm();
        }
        if SHORTCUT_SETTINGS.iter().any(|(_, key)| has(key)) {
            self.sync_shortcuts();
        }
        if has("launchAtLogin") {
            self.apply_login_item(next.launch_at_login);
        }
        // 读书的外观、速度变了：屏幕上正在滚的按新的样子重新排
        if BOOK_LAYOUT_SETTINGS.iter().any(|k| has(k)) {
            self.reader_relayout();
        }
        if has("bookSpeak") {
            self.reader_refresh();
        }
        self.tray_update_soon();
        self.push_state();
    }

    /// 读书时临时打开 / 关回弹幕总开关
    pub fn switch_for_reading(&mut self, on: bool) {
        self.enabled_for_reading = on;
        self.switching_for_reading = true;
        self.update_settings(&json!({ "enabled": on }));
        self.switching_for_reading = false;
    }

    /// 别的应用在放声音时，自动朗读先安静；麦克风在用时（开会、听写、录音），自动朗读和悬停朗读都先安静
    pub fn speech_should_stay_quiet(&self, trigger: &str) -> bool {
        let s = &self.settings.value;
        if s.quiet_when_mic && self.audio_mic_on() {
            return true;
        }
        trigger == "auto" && s.quiet_when_audio && self.audio_loud()
    }

    fn sync_audio_watch(&mut self) {
        let s = &self.settings.value;
        // 朗读一样都没开的话，没什么可安静的，不用看着。读书时的跟读也算自动朗读
        let sound = s.quiet_when_audio && (s.speak_on_appear || s.book_speak);
        let mic = s.quiet_when_mic && (s.speak_on_appear || s.speak_on_hover || s.book_speak);
        let active = s.enabled && (sound || mic);
        self.audio_set_active(active);
    }

    /// 按现在的情况登记全局快捷键。读书的那几个只在用得上的时候才占着组合键：
    /// 书架上有书才登记「开始 / 暂停」，有书开着才登记「后退 / 前进」——不读书的时候不去抢别的应用的快捷键。
    pub fn sync_shortcuts(&mut self) {
        let has_books = self.bookshelf_has_books();
        let active = self.reader_active();
        for (name, key) in SHORTCUT_SETTINGS {
            let wanted = match *name {
                "bookToggle" => has_books,
                "bookBack" | "bookForward" => active,
                _ => true,
            };
            let accelerator = if wanted { self.settings.value.shortcut(key).to_string() } else { String::new() };
            self.shortcut_apply(name, &accelerator);
        }
    }

    /// 读书快捷键「开始 / 暂停」
    pub fn book_toggle_shortcut(&mut self) {
        // 书开着、但弹幕被关掉或者暂停了（阅读带不在屏幕上）：这时候按，是想接着读——把弹幕打开，而不是把书暂停
        if self.reader_playing() && !self.engine_active() {
            self.engine_clear_snooze();
            if self.settings.value.enabled {
                self.engine_refresh();
            } else {
                self.switch_for_reading(true);
            }
        } else {
            self.reader_toggle();
        }
    }

    // ───────────────────────── 别的部分变了（原来的 'change' 事件） ─────────────────────────

    /// 词库变了（内容或学习进度）
    pub fn after_library_change(&mut self) {
        if self.library.take_changed() {
            self.cloud_library_changed();
            self.tray_update_soon();
            self.push_state();
        }
    }

    /// 书架变了
    pub fn after_bookshelf_change(&mut self) {
        self.reader_refresh();
        self.sync_shortcuts();
        self.tray_update_soon();
        self.push_state();
    }

    /// 阅读器的状态变了。started：用户要开始 / 继续读；active_changed：有没有书开着变了
    pub fn after_reader_change(&mut self, started: bool, active_changed: bool) {
        // 用户要开始 / 继续读：等于「把弹幕打开、别暂停了」
        if started {
            self.engine_clear_snooze();
            if !self.settings.value.enabled {
                self.switch_for_reading(true);
            }
        }
        // 书收起来了：为了读书临时打开的弹幕关回去
        if active_changed && !self.reader_active() && self.enabled_for_reading {
            self.switch_for_reading(false);
        }
        // 有书开着的时候词库弹幕不飘、屏幕上的弹幕窗口一定要在：让引擎按新情况重新安排
        if started || active_changed {
            self.engine_refresh();
        }
        if active_changed {
            self.sync_shortcuts();
        }
        self.tray_update_soon();
        self.push_state();
    }

    /// 读到的位置一直在变：只把这一小块推给管理窗口，不重发整份状态
    pub fn after_reader_progress(&mut self) {
        let reading = self.reader_status();
        let books = self.bookshelf_summaries();
        self.manager_send(json!({ "type": "reading", "reading": reading, "books": books }));
    }

    /// 书正在滚的时候人多半不碰键盘鼠标：别让屏幕自己睡着（暂停、收起之后就不拦了）
    pub fn keep_awake(&mut self, on: bool) {
        if let Some(id) = self.awake.take() {
            crate::mac::allow_sleep(id);
        }
        if on {
            self.awake = crate::mac::prevent_display_sleep(wr_core::i18n::tr("While Reader 正在读书", "While Reader is reading a book"));
        }
    }

    // ───────────────────────── 管理窗口的状态 ─────────────────────────

    pub fn build_state(&self) -> Value {
        json!({
            "settings": self.settings.value,
            "decks": self.library.summaries(),
            "status": self.engine_status(),
            "today": self.library.today(),
            "shortcutOk": self.shortcut_ok("toggle"),
            "shortcutFamiliarOk": self.shortcut_ok("familiar"),
            "shortcutBookToggleOk": self.shortcut_ok("bookToggle"),
            "shortcutBookBackOk": self.shortcut_ok("bookBack"),
            "shortcutBookForwardOk": self.shortcut_ok("bookForward"),
            "shortcutLookupOk": self.shortcut_ok("lookup"),
            // 划词查词要「辅助功能」权限才读得到别的应用里选中的文字
            "axTrusted": crate::ax::trusted(),
            // 读书（Beta）：书架上的书、现在读着哪本读到哪了
            "books": self.bookshelf_summaries(),
            "reading": self.reader_status(),
            // 系统里实际有没有登记开机自启；开发模式下不适用
            "loginItem": if self.packaged() { Value::Bool(crate::mac::login_item_enabled()) } else { Value::Null },
            "env": {
                "platform": "darwin",
                "packaged": self.packaged(),
                "version": self.app.package_info().version.to_string(),
                "dataDir": self.data_dir.to_string_lossy(),
                // 这台机器能不能在 Touch Bar 上飘弹幕：'ok' | 'esc' | 'none' | 'missing' | 'failed'
                "touchBar": self.touchbar_availability(),
                // 这个版本有没有在线语音（给别人的版本没有，见 online_voice.rs）
                "onlineVoice": crate::online_voice::available(),
                // 这个版本会不会查更新（自己用的那一版、开发版不会）
                "updates": self.update_enabled(),
                // 「支持作者」：哪几个地址填了（设置页只显示填了的）
                "support": {
                    "afdian": wr_core::support::by_name("afdian").is_some(),
                    "kofi": wr_core::support::by_name("kofi").is_some(),
                },
            },
            // 有新版本时：{ version, notes, installing, error }；没有是 null
            "update": self.update_view(),
            // 「别的应用在放声音」的现状：设置页拿来显示是哪些应用
            "audio": self.audio_state(),
        })
    }

    /// 稍后把整份状态推给管理窗口（40 毫秒内的多次变化合成一次）
    pub fn push_state(&mut self) {
        self.timers.set_if_unset(Timer::PushState, 40);
    }

    fn push_state_now(&mut self) {
        if !self.manager_open() {
            return;
        }
        let state = self.build_state();
        self.manager_send(json!({ "type": "state", "state": state }));
    }

    /// 是打包好的应用（而不是开发时从源码跑的）
    pub fn packaged(&self) -> bool {
        !cfg!(debug_assertions)
    }

    // ───────────────────────── 系统事件 ─────────────────────────

    pub fn on_system(&mut self, event: crate::mac::SystemEvent) {
        use crate::mac::SystemEvent::*;
        match event {
            Lock => self.locked = true,
            Unlock => self.locked = false,
            Suspend => self.suspended = true,
            Resume => self.suspended = false,
            Displays => {
                self.overlay_displays_changed();
                return;
            }
        }
        let away = self.locked || self.suspended;
        self.engine_set_away(away);
    }

    pub fn on_menu(&mut self, id: &str) {
        match id {
            "settings" => self.show_manager(Some("settings".into())),
            "quit" => self.quit(),
            _ if id.starts_with("tray:") => self.tray_click(id),
            _ => {}
        }
    }

    /// 某个窗口里的页面进程退出了（WebKit 的网页进程崩溃、被系统收掉；原来 Electron 的 render-process-gone）。
    /// 管理窗口重新加载；别的窗口各自收拾（拆掉，需要时再建）。
    pub fn on_page_gone(&mut self, label: &str) {
        eprintln!("[page] {label} 的页面进程退出了");
        match label {
            "speech" => self.speech_page_gone(),
            "lookup" => self.lookup_page_gone(),
            _ if label == crate::overlay::CARD_LABEL || label.starts_with("overlay-") => self.overlay_page_gone(label),
            _ => {
                if let Some(win) = self.app.get_webview_window(label) {
                    let _ = win.reload();
                }
            }
        }
    }

    pub fn on_window_destroyed(&mut self, label: &str) {
        match label {
            crate::manager::LABEL => self.manager_closed(),
            crate::overlay::CARD_LABEL => self.overlay_window_destroyed(label),
            "speech" => self.speech_window_destroyed(),
            "lookup" => self.lookup_window_destroyed(),
            _ if label.starts_with("overlay-") => self.overlay_window_destroyed(label),
            _ if label.starts_with("popup-") || label.starts_with("pick-") => self.select_window_destroyed(label),
            _ => {}
        }
    }

    /// 只在用户拨动「开机自动启动」开关时调用，启动时不去碰系统的登录项。
    fn apply_login_item(&mut self, enabled: bool) {
        // 开发模式下注册的会是开发版的程序，没有意义
        if !self.packaged() {
            return;
        }
        if let Err(err) = crate::mac::set_login_item(enabled) {
            eprintln!("[login-item] {err}");
        }
    }

    /// 退出：先让引擎停工、把盖着整块屏幕的弹幕窗口拿掉（并且不许再建），再做别的收尾，数据落盘后真的退出。
    /// 顺序很重要：引擎的定时器如果在退出途中又把窗口建回来，应用就退不掉了。
    pub fn quit(&mut self) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.engine_stop();
        self.lookup_dispose();
        self.select_dispose();
        self.reader_dispose();
        // 读着书退出的：为了读书临时打开的弹幕开关关回去，不然下次启动词库弹幕会自己飘起来
        if self.enabled_for_reading {
            self.switch_for_reading(false);
        }
        self.overlay_dispose();
        self.touchbar_dispose();
        self.audio_dispose();
        self.speech_dispose();
        self.inbox_dispose();
        self.keep_awake(false);
        self.flush_all();
        self.shortcuts_dispose();
        // 数据已经落盘。万一有什么卡住，几秒后强制结束，不留一个退不掉的进程
        self.timers.set(Timer::ForceExit, 4000);
        crate::lookup::wait_panels_closed();
        crate::mac::on_main(&self.app, crate::mac::release_all_panels);
        self.app.exit(0);
    }

    /// 重新启动：先正常退出（数据落盘、小助手收掉），随后自动再开起来。
    /// 管理窗口开着的话，重启后接着打开、停在原来那一页；没开就安静地回到菜单栏。
    pub fn restart(&mut self, view: Option<String>) {
        let flag = if self.manager_open() {
            let view = view.filter(|v| valid_reopen_view(v)).unwrap_or_else(|| "decks".into());
            format!("{REOPEN_FLAG}={view}")
        } else {
            "--hidden".to_string()
        };
        // 等这个进程真的退出了再开新的（只许开一个：新的开早了会把自己关掉）
        let pid = std::process::id();
        let exe = std::env::current_exe().unwrap_or_default();
        let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(|p| p.to_path_buf());
        let launch = match bundle {
            Some(app) => format!("/usr/bin/open -n {} --args {}", shell_quote(&app.to_string_lossy()), shell_quote(&flag)),
            None => format!("{} {} >/dev/null 2>&1 &", shell_quote(&exe.to_string_lossy()), shell_quote(&flag)),
        };
        let script = format!("while kill -0 {pid} 2>/dev/null; do sleep 0.1; done; {launch}");
        let spawned = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Err(err) = spawned {
            eprintln!("[restart] {err}");
        }
        self.quit();
    }

    // ───────────────────────── 给页面发消息 ─────────────────────────

    /// 让某个窗口里的页面收到一条消息（页面那边 `__wr.on(channel, …)` 接）
    pub fn emit_to(&self, label: &str, channel: &str, payload: &impl Serialize) {
        let Some(webview) = self.app.get_webview_window(label) else { return };
        let (Ok(channel), Ok(payload)) = (serde_json::to_string(channel), serde_json::to_string(payload)) else { return };
        let _ = webview.eval(format!("window.__wr&&window.__wr.emit({channel},{payload})"));
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `/^(settings|quiz|book(:[\w-]+)?)$/`
pub fn valid_reopen_view(view: &str) -> bool {
    match view {
        "settings" | "quiz" | "book" => true,
        _ => view
            .strip_prefix("book:")
            .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')),
    }
}
