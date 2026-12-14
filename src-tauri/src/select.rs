//! 划词查词：在任何应用里选中单词（或一句话），弹出释义，可以收进「生词本」。
//!
//! 两个入口：
//!   - 用鼠标拖选、双击选中文字后，光标旁冒出一个「查」字小按钮，点它才查（设置里的 selectButton，可以关）；
//!   - 全局快捷键（默认 ⌃⌥E），直接查选中的内容。
//! 点了按钮、按了快捷键，查系统自带的词典（dict.rs，不联网）。
//! 光是选中文字什么都不查。
//!
//! 小按钮和查词小窗都是每次现开、用完销毁的小面板：不让本应用变成活动应用，用户原来选中的东西还在。
//! 小窗里装的是自带的查词页面（`renderer/lookup/`，solo 样子），查词、收藏在 lookup_words.rs。

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::window::Color;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use wr_core::i18n::tr;
use wr_core::lookup::{reader_message, Area, ReaderMessage, OWN_LOOKUP_ORIGIN};
use wr_core::select::{clean_term, guess_lang, place_popup, surrounding, too_long, POPUP_WIDTH};

use crate::ax::{self, Input, Probe};
use crate::core::{Core, Tx};
use crate::lookup::{close_panel, take_focus_on_click};
use crate::mac::{self, FloatOptions, Rect, LEVEL_NO_KEY, LEVEL_SCREEN_SAVER};
use crate::timers::Timer;

/// 小按钮多大
const PICK_SIZE: f64 = 34.0;
/// 小按钮放这么久没人点就收掉
const PICK_MS: u64 = 6000;
/// 松开鼠标后等这么久再读：有的应用选区更新得慢
const SETTLE_MS: u64 = 150;
const FONT_SIZE: f64 = 17.0;

/// 选中的内容
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub term: String,
    pub sentence: String,
    pub context: String,
}

impl Picked {
    fn new(selected: &str, around: Option<(String, usize, usize)>) -> Option<Self> {
        let term = clean_term(selected)?;
        let (sentence, context) = around
            .and_then(|(full, start, len)| surrounding(&full, start, len))
            // 有的应用报的位置和选中的字对不上：切出来的那一句里没有这个词就不用
            .filter(|(sentence, _)| sentence.contains(&term))
            .unwrap_or_else(|| (term.clone(), String::new()));
        Some(Picked { term, sentence, context })
    }
}

struct Pick {
    label: String,
    point: (f64, f64),
    /// 已经读到的内容；None 是这个应用要点了按钮才能复制出来
    picked: Option<Picked>,
    /// 选字的是哪个应用：复制之前要是前台变成了本应用，切回它
    app: Option<i32>,
}

struct Popup {
    label: String,
    point: (f64, f64),
    /// None：什么都没读到，小窗里说一声
    picked: Option<Picked>,
    /// 放在光标下面还是上面（第一次摆的时候定下）
    below: Option<bool>,
    visible: bool,
}

#[derive(Default)]
pub struct SelectState {
    pick: Option<Pick>,
    popup: Option<Popup>,
    seq: u64,
    /// 鼠标每按下一次加一：读选区是在后台做的，回来时用户已经点了别处的就不要了
    generation: u64,
    /// 这一次按下鼠标那会儿选中着什么（是第几次按下的、选中的字和位置）：拖窗口、双击标题栏时选区没动，别当成又选了字
    before: Option<(u64, Selection)>,
    /// 自检用：当作别的应用里选中了这段文字（只有开发版能设）
    pub fake: Option<String>,
}

/// 监听别的应用里的鼠标和键盘，转给 core 线程。在主线程上、启动时调一次
pub fn watch_input(mtm: objc2::MainThreadMarker, tx: Tx) {
    // 自检时不听真的鼠标和键盘：跑测试的时候有人在用电脑，点一下别处小窗就收掉了
    #[cfg(debug_assertions)]
    if std::env::var_os("WR_DEV_EVAL").is_some() {
        return;
    }
    ax::watch(mtm, move |input| {
        tx.call(move |core| match input {
            Input::Down => {
                core.select_dismiss();
                core.select_remember();
            }
            Input::Selected { point, ibeam, browser } => core.select_gesture(point, ibeam, browser),
            Input::Moved => core.select_hide_pick(),
        })
    });
}

/// 选中的字和它在全文里的位置
type Selection = Option<(String, Option<usize>)>;

fn selection_of(probe: &Probe) -> Selection {
    match probe {
        Probe::Text { selected, around } => Some((selected.clone(), around.as_ref().map(|a| a.1))),
        _ => None,
    }
}

/// 读选中的内容。copy：读不到时替用户按一次 ⌘C。会等对方应用，只在后台线程上调
fn capture(fake: Option<String>, copy: bool) -> Option<Picked> {
    if let Some(text) = fake {
        return Picked::new(&text, None);
    }
    match ax::probe() {
        Probe::Text { selected, around } => Picked::new(&selected, around),
        Probe::Secure => None,
        Probe::Nothing if copy => Picked::new(&ax::copy_selection()?, None),
        Probe::Nothing => None,
    }
}

impl Core {
    fn select_can_read(&self) -> bool {
        self.select.fake.is_some() || ax::trusted()
    }

    /// 有没有「辅助功能」权限；ask = true 时向系统要
    pub fn select_access(&mut self, ask: bool) -> Value {
        json!({ "trusted": if ask { ax::prompt_trust() } else { ax::trusted() } })
    }

    /// 按了划词查词的快捷键
    pub fn select_shortcut(&mut self) {
        if self.quitting {
            return;
        }
        if !self.select_can_read() {
            // 没给权限读不到选中的文字：弹系统的提示，并打开设置里说明这件事的那一栏
            self.select_access(true);
            self.show_manager(Some("select".into()));
            return;
        }
        self.select_dismiss();
        let point = mac::cursor_point();
        self.select_read(point, None, None);
    }

    /// 在后台读选中的内容（读不到就复制），读完打开查词小窗
    fn select_read(&mut self, point: (f64, f64), known: Option<Picked>, from: Option<i32>) {
        if let Some(picked) = known {
            return self.select_open(point, Some(picked));
        }
        let (tx, fake, generation) = (self.tx.clone(), self.select.fake.clone(), self.select.generation);
        let spawned = thread::Builder::new().name("select".into()).spawn(move || {
            if let Some(pid) = from {
                ax::give_back_front(pid);
            }
            let picked = capture(fake, true);
            tx.call(move |core| {
                if core.select.generation == generation {
                    core.select_open(point, picked);
                }
            });
        });
        if spawned.is_err() {
            eprintln!("[select] 开不了线程");
        }
    }

    /// 鼠标按下时记一下现在选中着什么
    fn select_remember(&mut self) {
        if self.quitting || !self.settings.value.select_button || !ax::trusted() {
            return;
        }
        let (tx, generation) = (self.tx.clone(), self.select.generation);
        let _ = thread::Builder::new().name("select-before".into()).spawn(move || {
            let selection = selection_of(&ax::probe());
            tx.call(move |core| core.select.before = Some((generation, selection)));
        });
    }

    /// 在别的应用里拖选、双击了：读得到选中的文字，或者光标是文字光标、最前面是浏览器，就在旁边放一个小按钮
    pub fn select_gesture(&mut self, point: (f64, f64), ibeam: bool, browser: bool) {
        if self.quitting || !self.settings.value.select_button || !self.select_can_read() {
            return;
        }
        let (tx, fake, generation) = (self.tx.clone(), self.select.fake.clone(), self.select.generation);
        let spawned = thread::Builder::new().name("select-probe".into()).spawn(move || {
            thread::sleep(Duration::from_millis(SETTLE_MS));
            let (found, selection) = match fake {
                Some(text) => (Some(Picked::new(&text, None)), None),
                None => {
                    let probe = ax::probe();
                    let selection = selection_of(&probe);
                    let found = match probe {
                        // 读到了但不是能查的东西（纯数字、符号）就不冒按钮
                        Probe::Text { selected, around } => Picked::new(&selected, around).map(Some),
                        Probe::Secure => None,
                        Probe::Nothing => (ibeam || browser).then_some(None),
                    };
                    (found, selection)
                }
            };
            let Some(picked) = found else { return };
            tx.call(move |core| {
                // 不是在文字上松的手（光标不是文字光标），选区又和按下时一模一样：拖的是别的东西
                let unchanged = !ibeam && selection.is_some() && core.select.before.as_ref().is_some_and(|(g, s)| *g == generation && *s == selection);
                if core.select.generation == generation && !unchanged {
                    core.select_show_pick(point, picked);
                }
            });
        });
        if spawned.is_err() {
            eprintln!("[select] 开不了线程");
        }
    }

    fn select_show_pick(&mut self, point: (f64, f64), picked: Option<Picked>) {
        self.select_hide_pick();
        if picked.as_ref().is_some_and(|p| too_long(&p.term)) || self.quitting {
            return;
        }
        let Some(area) = self.select_area(point) else { return };
        let x = (point.0 + 10.0).min(area.x + area.width - PICK_SIZE);
        // 默认放在右下方，贴着屏幕底就放上面
        let below = point.1 + 14.0;
        let y = if below + PICK_SIZE > area.y + area.height { point.1 - PICK_SIZE - 14.0 } else { below };
        self.select.seq += 1;
        let label = format!("pick-{}", self.select.seq);
        let Some(win) = self.select_window(&label, "/renderer/pick/index.html", (PICK_SIZE, PICK_SIZE), None) else { return };
        let rect = Rect { x, y, width: PICK_SIZE, height: PICK_SIZE };
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::make_floating_panel(mtm, &win, FloatOptions { level: LEVEL_NO_KEY, click_through: false, shadow: false });
            mac::set_frame(mtm, &win, rect);
            mac::show_inactive(mtm, &win);
        });
        self.select.pick = Some(Pick { label, point, picked, app: ax::frontmost_pid() });
        self.select_sync_flag();
        self.timers.set(Timer::PickHide, PICK_MS);
    }

    fn select_open(&mut self, point: (f64, f64), picked: Option<Picked>) {
        self.select_close_popup();
        if self.quitting {
            return;
        }
        self.select.seq += 1;
        let label = format!("popup-{}", self.select.seq);
        let background = self.lookup_panel_background("auto");
        let Some(win) = self.select_window(&label, "/renderer/lookup/index.html?mode=strip&theme=auto", (POPUP_WIDTH, 120.0), Some(background)) else {
            return;
        };
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::make_floating_panel(mtm, &win, FloatOptions { level: LEVEL_SCREEN_SAVER + 1, click_through: false, shadow: true });
            take_focus_on_click(mtm, &win);
        });
        self.select.popup = Some(Popup { label, point, picked, below: None, visible: false });
        self.select_sync_flag();
    }

    /// 建一个装着自带页面的小面板（还没显示）。background 是 None 的话窗口是透明的
    fn select_window(&mut self, label: &str, path: &str, size: (f64, f64), background: Option<Color>) -> Option<WebviewWindow> {
        let url = format!("{OWN_LOOKUP_ORIGIN}{path}").parse().ok()?;
        let close_tx = self.tx.clone();
        let closing = label.to_string();
        let mut builder = WebviewWindowBuilder::new(&self.app, label, WebviewUrl::External(url))
            .title(tr("While Reader 划词查词", "While Reader selection lookup"))
            .inner_size(size.0, size.1)
            .visible(false)
            .focused(false)
            .decorations(false)
            .resizable(false)
            .minimizable(false)
            .maximizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .accept_first_mouse(true)
            .content_protected(self.settings.value.hide_from_capture)
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .initialization_script(crate::helpers::lang_script())
            .initialization_script(include_str!("../bridge/lookup.js"))
            // 只许待在自己的页面上；解释里的网页链接交给系统浏览器
            .on_navigation(|url| url.scheme() == "tauri" && url.host_str() == Some("localhost"))
            .on_new_window(|url, _| {
                if matches!(url.scheme(), "http" | "https") {
                    let url = url.to_string();
                    thread::spawn(move || {
                        let _ = crate::lookup::open_link(&url, true);
                    });
                }
                tauri::webview::NewWindowResponse::Deny
            });
        builder = match background {
            Some(color) => builder.background_color(color).shadow(true),
            None => builder.transparent(true).shadow(false),
        };
        let win = match builder.build() {
            Ok(win) => win,
            Err(err) => {
                eprintln!("[select] 建不了窗口：{err}");
                return None;
            }
        };
        // 拿着焦点时按了 ⌘W：面板窗口不能直接关（应用会崩），拦下来按我们的办法收掉
        win.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let label = closing.clone();
                close_tx.call(move |core| core.select_close(&label));
            }
        });
        Some(win)
    }

    /// 这个点在哪块屏幕的可用区域里
    fn select_area(&self, point: (f64, f64)) -> Option<Rect> {
        let displays = mac::on_main(&self.app, mac::displays)?;
        displays.iter().find(|d| d.bounds.contains(point.0, point.1)).or_else(|| displays.first()).map(|d| d.work_area)
    }

    fn select_sync_flag(&self) {
        ax::PANELS_OPEN.store(self.select.pick.is_some() || self.select.popup.is_some(), Ordering::Relaxed);
    }

    /// 在别处按下了鼠标：两个都收掉
    pub fn select_dismiss(&mut self) {
        self.select.generation += 1;
        self.select_hide_pick();
        self.select_close_popup();
    }

    pub fn select_hide_pick(&mut self) {
        self.timers.clear(&Timer::PickHide);
        if let Some(pick) = self.select.pick.take() {
            self.select_destroy(&pick.label);
        }
        self.select_sync_flag();
    }

    fn select_close_popup(&mut self) {
        if let Some(popup) = self.select.popup.take() {
            self.select_destroy(&popup.label);
        }
        self.select_sync_flag();
    }

    fn select_close(&mut self, label: &str) {
        if self.select.popup.as_ref().is_some_and(|p| p.label == label) {
            self.select_close_popup();
        } else if self.select.pick.as_ref().is_some_and(|p| p.label == label) {
            self.select_hide_pick();
        }
    }

    fn select_destroy(&self, label: &str) {
        if let Some(win) = self.app.get_webview_window(label) {
            close_panel(&self.app, win);
        }
    }

    /// 窗口没了（自己销毁的已经从状态里拿掉了；这里是系统弄没的）
    pub fn select_window_destroyed(&mut self, label: &str) {
        if self.select.popup.as_ref().is_some_and(|p| p.label == label) {
            self.select.popup = None;
        }
        if self.select.pick.as_ref().is_some_and(|p| p.label == label) {
            self.select.pick = None;
        }
        self.select_sync_flag();
    }

    pub fn select_apply_settings(&mut self, changed: &[String]) {
        if changed.iter().any(|c| c == "selectButton") && !self.settings.value.select_button {
            self.select_hide_pick();
        }
    }

    pub fn select_dispose(&mut self) {
        self.select_dismiss();
    }

    fn select_send(&self, label: &str, message: &Value) {
        let Some(win) = self.app.get_webview_window(label) else { return };
        let Ok(json) = serde_json::to_string(message) else { return };
        let _ = win.eval(format!("window.__wrLookupSend&&window.__wrLookupSend({json})"));
    }

    /// 小按钮、查词小窗里的页面发来的消息
    pub fn select_message(&mut self, label: &str, msg: Value) {
        if self.select.pick.as_ref().is_some_and(|p| p.label == label) {
            if msg.get("type").and_then(Value::as_str) == Some("pick") {
                if let Some(pick) = self.select.pick.take() {
                    self.timers.clear(&Timer::PickHide);
                    self.select_destroy(&pick.label);
                    self.select_sync_flag();
                    self.select_read(pick.point, pick.picked, pick.app);
                }
            }
            return;
        }
        if self.select.popup.as_ref().is_none_or(|p| p.label != label) {
            return;
        }
        let Some(message) = reader_message(&msg) else { return };
        match message {
            ReaderMessage::Ready => self.select_show_text(label),
            ReaderMessage::Size { height } => self.select_place(height),
            ReaderMessage::Close => self.select_close_popup(),
            ReaderMessage::Explain { id, data } => self.select_explain(label.to_string(), id, data),
            ReaderMessage::Save { id, data } => {
                let mut answer = self.save_word(&data);
                answer["type"] = json!("saved");
                answer["id"] = json!(id);
                self.select_send(label, &answer);
            }
            _ => {}
        }
    }

    /// 查系统自带的词典。答案发回页面（小窗已经关了就算了）
    fn select_explain(&mut self, label: String, id: String, data: Value) {
        self.lookup_term(&data, move |core, mut answer| {
            if core.select.popup.as_ref().is_none_or(|p| p.label != label) {
                return;
            }
            answer["type"] = json!("explained");
            answer["id"] = json!(id);
            core.select_send(&label, &answer);
        });
    }

    /// 页面准备好了：把选中的内容交给它
    fn select_show_text(&mut self, label: &str) {
        let Some(popup) = self.select.popup.as_ref() else { return };
        let mut message = json!({ "type": "show", "solo": true, "book": { "id": "", "title": "" }, "theme": "auto", "fontSize": FONT_SIZE, "saved": self.saved_words() });
        match &popup.picked {
            Some(picked) if !too_long(&picked.term) => {
                message["term"] = json!(picked.term);
                message["text"] = json!(picked.sentence);
                message["context"] = json!(picked.context);
                message["lang"] = json!(guess_lang(&picked.term, &picked.context));
            }
            Some(_) => message["notice"] = json!(tr("选得太长了，最多 200 个字。", "That selection is too long (200 characters at most).")),
            None => message["notice"] = json!(tr("没读到选中的文字。先选中一个词再试。", "Couldn’t read the selected text. Select a word and try again.")),
        }
        self.select_send(label, &message);
    }

    /// 页面报来了内容的高度：摆到光标旁边。还没显示的话现在显示
    fn select_place(&mut self, height: f64) {
        let Some((label, point, below, visible)) = self.select.popup.as_ref().map(|p| (p.label.clone(), p.point, p.below, p.visible)) else { return };
        let Some(area) = self.select_area(point) else { return };
        let Some(win) = self.app.get_webview_window(&label) else { return };
        let area = Area { x: area.x, y: area.y, width: area.width, height: area.height };
        let (x, y, width, height, under) = place_popup(area, point, height, below);
        if let Some(popup) = self.select.popup.as_mut() {
            popup.below = Some(under);
            popup.visible = true;
        }
        let _ = mac::on_main(&self.app, move |mtm| {
            mac::set_frame(mtm, &win, Rect { x, y, width, height });
            // 拿键盘焦点（本应用不会变成活动应用），这样按 Esc 就能收掉
            if !visible {
                mac::show_key(mtm, &win);
            }
        });
    }
}
