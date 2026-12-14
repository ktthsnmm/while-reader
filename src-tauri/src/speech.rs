//! 朗读（原 `src/main/speech.js`）。弹幕出现时、鼠标悬停时、点卡片上的小喇叭、在 Touch Bar 上点一下、设置页的试听——都走这里。
//!
//! 用哪种语音由设置决定：
//!   - 系统语音：系统自带的语音合成（Web Speech API）；
//!   - 在线语音：先向在线接口要一段音频（见 online_voice.rs），拿不到就这一句换回系统语音。
//!
//! 两种都在一个不显示的小窗口里播放（renderer/speech）：发声要用网页的接口，而弹幕窗口不一定开着
//! （比如只在 Touch Bar 上显示的时候）。
//!
//! JS 版里 `await` 的几处（等在线音频、等朗读窗口准备好、等窗口回话）在这里是存起来的回调：音频在后台线程上取，
//! 取回来用 `self.tx.call` 送回 core 线程，再看 `current` 还是不是那一次（不是就作废）。
//! JS 的 Promise 结果（`{ ok: true, engine: 'system' }` 这种）交给 `SpeakDone`，和 Promise 一样等这一轮处理完才调用。

use wr_core::i18n::tr;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use serde_json::{json, Value};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use wr_core::js;
use wr_core::speech_text::{chunk_speech_text, pick_cue_with_lang, speech_parts, SpeechCard, SpeechOptions, ONLINE_MAX_CHARS};

use crate::core::Core;
use crate::online_voice::{Clip, OnlineVoice};
use crate::timers::Timer;

/// 朗读窗口的 label（ipc.rs 只认这个窗口发来的 `speech:*`）
const LABEL: &str = "speech";
const BRIDGE: &str = concat!(include_str!("../bridge/common.js"), include_str!("../bridge/speech.js"));

/// 朗读窗口这么久没回报「读完了」，就当它读完了（免得之后的自动朗读一直被挡着）
const PLAY_WATCHDOG_MS: u64 = 45_000;
/// 「试听」等窗口回话最多等这么久
const START_TIMEOUT_MS: u64 = 8000;
/// 这么久没有东西要读，就把朗读窗口关掉
const IDLE_CLOSE_MS: u64 = 5 * 60_000;
/// 记住最近这么多张卡片「读了还是跳过了」（它们后面几部分出现时据此决定读不读）
const REMEMBERED_CARDS: usize = 32;
/// 一条弹幕占着「轮到它读」的位置，最多等它的下一部分这么久（它飘走了却没人来说一声时的兜底）
const HOLD_MS: i64 = 60_000;
/// 自测开考时让出声的设备醒多久（JS 版 prepare 的 awakeMs 默认值）
const PREPARE_AWAKE_MS: u64 = 120_000;
/// 在线语音的缓存：数据目录下的这个文件夹（和 Electron 版一样，老用户存下的接着用）
const VOICE_CACHE_DIR: &str = "voice-cache";

/// 这一部分自己的定时器
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpeechTimer {
    /// 见 PLAY_WATCHDOG_MS
    Watchdog,
    /// 见 IDLE_CLOSE_MS
    IdleClose,
    /// 等朗读窗口说「开始出声了」最多等到这时（参数是那一次的 token）
    Start(u64),
}

/// 要读的一张卡片。lang 是这张卡片所在词库的朗读语言
#[derive(Clone, Debug, Default)]
pub struct SpeakCard {
    pub id: Option<String>,
    pub front: String,
    pub reading: String,
    pub back: String,
    pub example: String,
    pub lang: String,
}

/// 只读其中几部分：提示语，或者 'word' 'back' 'example' 'translation' 里的几样
#[derive(Clone, Debug, PartialEq)]
pub enum SpeakPart {
    Cue,
    Roles(Vec<String>),
}

/// 见 JS 版 SpeechService.speak 的注释
#[derive(Clone, Debug, Default)]
pub struct SpeakOptions {
    pub interrupt: bool,
    pub hover: bool,
    pub part: Option<SpeakPart>,
    pub start: bool,
    pub piece: Option<String>,
    pub awaits: Option<Vec<String>>,
    /// 这一次用的语速倍率；None 就按设置里的「语速」（自测用正常语速，不跟着弹幕的语速走）
    pub rate: Option<f64>,
}

/// 读完（或者读不了）之后要做的事，拿到的是 JS 版 Promise 的结果，比如 `{ ok: true, engine: 'system' }`
pub type SpeakDone = Box<dyn FnOnce(&mut Core, Value) + Send>;

/// 等朗读窗口回话的那一次拿到结果之后要做的事
type Settle = Box<dyn FnOnce(&mut Core, Value) + Send>;
/// 朗读窗口准备好了（Ok）或者没了（Err）之后要做的事
type WindowWaiter = Box<dyn FnOnce(&mut Core, Result<(), String>) + Send>;
/// 音频准备好之后要做的事
type Rendered = Box<dyn FnOnce(&mut Core, Vec<Item>) + Send>;

/// 要读的一段：role 是 'cue' 'word' 'back' 'example' 'translation' 'repeat'
#[derive(Clone, Debug)]
struct Part {
    role: String,
    text: String,
    lang: String,
}

/// 交给朗读窗口的一项：系统语音读的文字，或者现成的音频
enum Item {
    System { text: String, lang: String },
    Audio(Clip),
}

impl Item {
    /// 发给页面的样子。音频是二进制，JSON 里放不下：写成 base64，bridge/speech.js 再还原成 Uint8Array
    fn to_json(&self) -> Value {
        match self {
            Item::System { text, lang } => json!({ "kind": "system", "text": text, "lang": lang }),
            Item::Audio(clip) => json!({
                "kind": "audio",
                "data": base64::engine::general_purpose::STANDARD.encode(clip.data.as_slice()),
                "type": clip.mime,
            }),
        }
    }
}

/// 排在后面、等这一句读完接着读的
struct Queued {
    card: SpeakCard,
    part: Option<SpeakPart>,
}

/// 读了的那张卡片：已经读过哪几部分（done）、单词有没有再读过（repeated）
#[derive(Default)]
struct Progress {
    done: HashSet<String>,
    repeated: bool,
}

/// 占着「轮到它读」位置的那一条
struct Holder {
    id: String,
    awaiting: HashSet<String>,
    at: i64,
}

/// 读书时跟读的那一句
struct Saying {
    token: u64,
    done: Option<SpeakDone>,
}

/// 朗读窗口
#[derive(Default)]
enum Win {
    /// 没有（或者已经关了）
    #[default]
    Closed,
    /// 建了，页面还没说准备好；准备好之后要做的事排在这里
    Loading(Vec<WindowWaiter>),
    Ready,
}

#[derive(Default)]
pub struct SpeechState {
    /// 在线语音（用到的时候才建）
    online: Option<Arc<OnlineVoice>>,
    win: Win,
    disposed: bool,
    /// 给后台线程看的 disposed（预先取音频的循环据此停下）
    stop: Arc<AtomicBool>,
    seq: u64,
    /// 正在准备或正在读的那一次；读完清空（0）
    current: u64,
    /// 正在读的是哪张卡片
    current_card: Option<String>,
    /// 排在后面、等这一句读完接着读的（同一张卡片后面的几部分）
    queued: VecDeque<Queued>,
    /// 自动朗读时每张卡片的去留（旧的在前）：开头那部分因为别的正在读而跳过了（None），还是读了——
    /// 读了的话记下已经读过哪几部分（done）、单词有没有再读过（repeated）
    accepted: Vec<(String, Option<Progress>)>,
    /// 自动朗读时现在轮到谁：一条弹幕是分几次交来读的（单词、释义、例句各自露全了才读），两次之间会有空当。
    /// 空当里要是让别的弹幕插进来读，这一条就会读到一半没了下文，那一条又会缺头少尾。所以开头那部分读了的那一条
    /// 一直占着位置，直到它该读的几部分都交来了（awaiting 空了）或者它从屏幕上消失了（release）。
    holder: Option<Holder>,
    /// 上一次说的提示语：下一次换一句
    last_cue: Option<String>,
    /// 正在读的是不是自动朗读（不是用户主动要听的）
    current_auto: bool,
    /// 上一次读完的时刻
    finished_at: i64,
    /// 等朗读窗口回话的调用：token → 回调
    waiting: BTreeMap<u64, Settle>,
    /// 读书时跟读的那一句（见 say）：读完、被打断、被取消时都要回话，阅读器等着它才给下一句
    saying: Option<Saying>,
}

/// 把结果交给等着的那一方。像 Promise 一样：等这一轮处理完了才调用，免得它在我们改到一半的时候又调回来
fn answer(core: &Core, done: Option<SpeakDone>, value: Value) {
    if let Some(done) = done {
        core.tx.call(move |core| done(core, value));
    }
}

fn reason(reason: &str) -> Value {
    json!({ "ok": false, "reason": reason })
}

/// 一张卡片按这些选项要读的几段
fn card_parts(card: &SpeakCard, options: &SpeechOptions) -> Vec<Part> {
    let speech_card = SpeechCard { front: &card.front, reading: &card.reading, back: &card.back, example: &card.example };
    speech_parts(&speech_card, &card.lang, options)
        .into_iter()
        .map(|p| Part { role: p.role.as_str().to_string(), text: p.text, lang: p.lang })
        .collect()
}

/// 一段要读的文字 → 在线音频；哪一段拿不到，那一段就交给系统语音。（后台线程上调）
fn render_online(online: &Arc<OnlineVoice>, parts: Vec<(String, String)>) -> Vec<Item> {
    let chunks: Vec<(String, String)> = parts
        .into_iter()
        .flat_map(|(text, lang)| {
            chunk_speech_text(&text, ONLINE_MAX_CHARS).into_iter().map(move |chunk| (chunk, lang.clone()))
        })
        .collect();
    // 每一块一起去要（JS 的 Promise.all）
    let clips: Vec<Option<Clip>> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks.iter().map(|(chunk, lang)| scope.spawn(move || online.get(chunk, lang))).collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    chunks
        .into_iter()
        .zip(clips)
        .map(|((text, lang), clip)| match clip {
            Some(clip) => Item::Audio(clip),
            None => Item::System { text, lang },
        })
        .collect()
}

/// JS 的真假值
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// 页面回报里的 token
fn token_of(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value.as_u64().or_else(|| value.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64))
}

impl Core {
    /// 此刻是不是正在读（或者正在准备读）。
    pub fn speech_busy(&self) -> bool {
        self.speech.current != 0
    }

    /// 什么都没在读，也没有排着等读的。
    pub fn speech_idle(&self) -> bool {
        !self.speech_busy() && self.speech.queued.is_empty()
    }

    /// 最近一次在读的时刻：正在读就是现在。
    pub fn speech_last_active_at(&self) -> i64 {
        if self.speech_busy() {
            js::now_ms()
        } else {
            self.speech.finished_at
        }
    }

    /// 正在读的是哪张卡片
    pub fn speech_current_card(&self) -> Option<String> {
        self.speech.current_card.clone()
    }

    /// 读一张卡片：先读单词，设置里开了的话接着读例句。
    ///
    /// 弹幕自动朗读时是分几次来的：弹幕刚出现时说一句提示语（part: Cue，开了才有），单词完全露出来时读单词
    /// （'word'），例句完全露出来时再读例句（'example'）。第一部分（start）决定这一条读不读：那时别的弹幕正在读，
    /// 这一条就整条跳过，后面几部分也不读；读了的话，后面几部分来的时候如果它自己的上一部分还没读完，就排在后面接着读。
    ///
    /// options：
    ///   interrupt：打断正在读的（用户主动要听）；否则上一条还没读完时这一条直接不读，免得越积越多。
    ///   hover：是鼠标停上去触发的（不像点一下那么确定是想听）：麦克风在用时不读。
    ///   part：只读其中几部分（'word' 'back' 'example' 'translation'，或者提示语 Cue）；不给就是整张卡片（读哪些按设置）。
    ///   start：这是这一条的第一部分
    ///   piece：这一次是弹幕的哪一部分露全了（'word' 'back' 'example'）；awaits：这一条总共有哪几部分要等露全了才读（start 时给）
    ///
    /// done 拿到 `{ ok, reason?: 'empty' | 'busy' | 'novoice' | 'closed' | 'quiet', engine?, queued? }`
    pub fn speech_speak(&mut self, card: SpeakCard, options: SpeakOptions, done: Option<SpeakDone>) {
        let SpeakOptions { interrupt, hover, part, start, piece, awaits, rate } = options;
        if self.speech.disposed {
            return answer(self, done, reason("closed"));
        }
        let settings = &self.settings.value;
        let back_chars = usize::try_from(settings.max_chars).unwrap_or(0);
        // 整张卡片按设置要读的：单词、（开了的）释义、例句、翻译，最后（开了的）把单词再读几遍
        let whole_options = SpeechOptions {
            with_back: settings.speak_back,
            with_example: settings.speak_example,
            with_translation: settings.speak_example && settings.speak_example_translation,
            back_chars,
            repeat_word: if settings.speak_repeat { usize::try_from(settings.speak_repeat_times).unwrap_or(0) } else { 0 },
        };
        let online = settings.voice_engine == "online" && crate::online_voice::available();
        let whole = || card_parts(&card, &whole_options);
        let mut parts = match &part {
            Some(SpeakPart::Cue) => {
                let (text, lang) = pick_cue_with_lang(&settings.cue_text, self.speech.last_cue.as_deref(), rand::random::<f64>);
                vec![Part { role: "cue".into(), text, lang: lang.into() }]
            }
            // 指定了读哪几部分（自动朗读时由引擎按设置决定）
            Some(SpeakPart::Roles(roles)) => {
                let all = SpeechOptions { with_back: true, with_example: true, with_translation: true, back_chars, repeat_word: 0 };
                card_parts(&card, &all).into_iter().filter(|p| roles.contains(&p.role)).collect()
            }
            // 整张卡片：读哪些按设置来
            None => whole(),
        };
        if parts.is_empty() {
            return answer(self, done, reason("empty"));
        }

        // 空串的 id 和没有一样（JS 里空串是假值）
        let card_id = card.id.clone().filter(|id| !id.is_empty());
        // 占着位置的那一条又来了一部分：这一部分不用再等了
        if !interrupt {
            if let Some(holder) = self.speech.holder.as_mut().filter(|h| card_id.as_ref() == Some(&h.id)) {
                if let Some(piece) = &piece {
                    holder.awaiting.remove(piece);
                }
                holder.at = js::now_ms();
            }
        }
        // 该安静的时候（别的应用在放声音、麦克风在用）：自动朗读不读（这一条整条跳过），悬停触发的也可能不读；
        // 用户点了要听的照读
        let trigger = if !interrupt {
            "auto"
        } else if hover {
            "hover"
        } else {
            "user"
        };
        if trigger != "user" && self.speech_should_stay_quiet(trigger) {
            // 这一条从这里起都不读了：过一会儿安静下来再读它后面的部分，听起来就是没头没尾的半句
            if !interrupt {
                self.speech_remember(card_id.as_deref(), false);
                self.speech_release(card_id.as_deref());
            }
            return answer(self, done, reason("quiet"));
        }
        if interrupt {
            self.speech.queued.clear();
        } else if start {
            let free = !self.speech_busy() && !self.speech_held_by_other(card_id.as_deref());
            self.speech_remember(card_id.as_deref(), free);
            if !free {
                return answer(self, done, reason("busy"));
            }
            let mut awaiting: HashSet<String> = awaits.unwrap_or_default().into_iter().collect();
            if let Some(piece) = &piece {
                awaiting.remove(piece);
            }
            self.speech.holder = match &card_id {
                Some(id) if !awaiting.is_empty() => Some(Holder { id: id.clone(), awaiting, at: js::now_ms() }),
                _ => None,
            };
        } else {
            // 这一条开头那部分被跳过了：后面的也不读
            if !self.speech_accepted(card_id.as_deref()) {
                return answer(self, done, reason("busy"));
            }
            if self.speech_busy() {
                // 正在读的是它自己的上一部分：排在后面接着读。正在读别的就算了
                if self.speech.current_card != card_id {
                    return answer(self, done, reason("busy"));
                }
                self.speech.queued.push_back(Queued { card, part });
                return answer(self, done, json!({ "ok": true, "queued": true }));
            }
        }
        match &part {
            Some(SpeakPart::Cue) => self.speech.last_cue = Some(parts[0].text.clone()),
            Some(SpeakPart::Roles(_)) => {
                let whole = whole();
                parts = self.speech_with_repeats(card_id.as_deref(), parts, whole);
            }
            None => {}
        }

        // 读书时正跟读着的那一句被这一条顶掉了
        self.speech_settle_saying(reason("interrupted"));
        self.speech.seq += 1;
        let token = self.speech.seq;
        self.speech.current = token;
        self.speech.current_card = card_id;
        self.speech.current_auto = !interrupt;
        self.speech_arm_watchdog();

        let texts = parts.into_iter().map(|p| (p.text, p.lang)).collect();
        self.speech_render(
            texts,
            online,
            Box::new(move |core, items| {
                // 准备音频的工夫里又来了一条要打断的：这一条作废
                if core.speech.current != token || core.speech.disposed {
                    return answer(core, done, reason("busy"));
                }
                core.speech_ensure_window(Box::new(move |core, ready| {
                    if let Err(err) = ready {
                        eprintln!("[speech] 朗读窗口打不开：{err}");
                        if core.speech.current == token {
                            core.speech_finish(None);
                        }
                        return answer(core, done, reason("closed"));
                    }
                    if core.speech.current != token || !core.speech_window_alive() {
                        return answer(core, done, reason("busy"));
                    }
                    let engine = if items.iter().any(|item| matches!(item, Item::Audio(_))) { "online" } else { "system" };
                    core.speech.waiting.insert(
                        token,
                        Box::new(move |core, mut result| {
                            result["engine"] = json!(engine);
                            answer(core, done, result);
                        }),
                    );
                    core.timers.set(Timer::Speech(SpeechTimer::Start(token)), START_TIMEOUT_MS);
                    core.speech_play(token, &items, rate);
                }));
            }),
        );
    }

    /// 读一段文字，读完（或者读不了、被打断）才算完——读书时跟读用：阅读器等这一句读完了再放下一句出来。
    /// 算自动朗读：别的应用在放声音、麦克风在用而设置里说了要安静的时候不读，直接回话。
    /// done 拿到 `{ ok, reason?: 'empty' | 'quiet' | 'closed' | 'interrupted' | 'novoice' }`
    pub fn speech_say(&mut self, text: &str, lang: &str, done: Option<SpeakDone>) {
        if self.speech.disposed {
            return answer(self, done, reason("closed"));
        }
        let source = js::trim(text).to_string();
        if source.is_empty() {
            return answer(self, done, reason("empty"));
        }
        if self.speech_should_stay_quiet("auto") {
            return answer(self, done, reason("quiet"));
        }
        let online = self.settings.value.voice_engine == "online" && crate::online_voice::available();

        self.speech_settle_saying(reason("interrupted"));
        self.speech.queued.clear();
        self.speech.seq += 1;
        let token = self.speech.seq;
        self.speech.current = token;
        self.speech.current_card = None;
        self.speech.current_auto = true;
        self.speech_arm_watchdog();
        self.speech.saying = Some(Saying { token, done });

        self.speech_render(
            vec![(source, lang.to_string())],
            online,
            Box::new(move |core, items| {
                if core.speech.current != token || core.speech.disposed {
                    return;
                }
                core.speech_ensure_window(Box::new(move |core, ready| {
                    if let Err(err) = ready {
                        eprintln!("[speech] 朗读窗口打不开：{err}");
                        if core.speech.current == token {
                            core.speech_finish(Some(reason("closed")));
                        }
                        return;
                    }
                    if core.speech.current != token || !core.speech_window_alive() {
                        return;
                    }
                    core.speech_play(token, &items, None);
                }));
            }),
        );
    }

    /// 马上要读这些了，先准备着，到时候张口就来（自测页开考时调用）：
    ///   - 用在线语音的话，把每张卡片单词的音频先取回来存好（存过的不会再取）；
    ///   - 把出声的设备叫醒并让它醒一阵子（见朗读窗口里的 wakeOutput），到时候不用再等它。
    ///
    /// cards 是空的就只是让设备醒着。
    pub fn speech_prepare(&mut self, cards: Vec<SpeakCard>) {
        if self.speech.disposed {
            return;
        }
        self.speech_ensure_window(Box::new(|core, ready| {
            if ready.is_err() {
                return;
            }
            core.emit_to(LABEL, "speech:wake", &json!({ "ms": PREPARE_AWAKE_MS }));
            if !core.speech_busy() {
                core.speech_arm_idle_close();
            }
        }));
        if self.settings.value.voice_engine != "online" || !crate::online_voice::available() {
            return;
        }
        // 自测只读单词：只取单词的音频
        let word_only = SpeechOptions::default();
        let chunks: VecDeque<(String, String)> = cards
            .iter()
            .flat_map(|card| card_parts(card, &word_only))
            .filter(|p| p.role == "word")
            .flat_map(|p| {
                let lang = p.lang;
                chunk_speech_text(&p.text, ONLINE_MAX_CHARS).into_iter().map(move |text| (text, lang.clone()))
            })
            .collect();
        if chunks.is_empty() {
            return;
        }
        let online = self.speech_online();
        let stop = self.speech.stop.clone();
        std::thread::spawn(move || {
            let chunks = Mutex::new(chunks);
            let next = || loop {
                let chunk = chunks.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pop_front();
                let Some((text, lang)) = chunk else { break };
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                online.get(&text, &lang);
            };
            // 两路一起取：太多路同时去要，在线接口会嫌烦
            std::thread::scope(|scope| {
                scope.spawn(next);
                scope.spawn(next);
            });
        });
    }

    /// 正在读的如果是自动朗读，停下（别的应用开始放声音了）。用户主动要听的不管。
    pub fn speech_cancel_auto(&mut self) {
        if self.speech_busy() && self.speech.current_auto {
            self.speech_cancel();
        }
    }

    /// 这张卡片的弹幕从屏幕上消失了（None：都没了）：它后面不会再有哪一部分露出来，不用再给它占着位置。
    pub fn speech_release(&mut self, card_id: Option<&str>) {
        if self.speech.holder.as_ref().is_some_and(|h| card_id.is_none_or(|id| h.id == id)) {
            self.speech.holder = None;
        }
    }

    /// 现在是不是轮到别的弹幕读（它还有没露全的部分要读）。
    fn speech_held_by_other(&mut self, card_id: Option<&str>) -> bool {
        let Some(holder) = &self.speech.holder else { return false };
        if Some(holder.id.as_str()) == card_id {
            return false;
        }
        if !holder.awaiting.is_empty() && js::now_ms() - holder.at < HOLD_MS {
            return true;
        }
        self.speech.holder = None;
        false
    }

    /// 别读了。
    pub fn speech_cancel(&mut self) {
        self.speech.seq += 1;
        self.speech.holder = None;
        self.speech.queued.clear();
        self.emit_to(LABEL, "speech:cancel", &Value::Null);
        self.speech_finish(None);
    }

    pub fn speech_dispose(&mut self) {
        self.speech.disposed = true;
        self.speech.stop.store(true, Ordering::SeqCst);
        self.speech_cancel();
        self.timers.clear(&Timer::Speech(SpeechTimer::IdleClose));
        let tokens: Vec<u64> = self.speech.waiting.keys().copied().collect();
        for token in tokens {
            self.speech_settle(token, reason("closed"));
        }
        self.speech_destroy_window();
    }

    /// 朗读窗口发来的消息（ipc.rs 已经核对过是朗读窗口）
    pub fn speech_message(&mut self, name: &str, args: Vec<Value>) {
        match name {
            "ready" => self.speech_window_ready(),
            // 第一句真的开始出声了
            "started" => {
                if matches!(self.speech.win, Win::Closed) {
                    return;
                }
                if let Some(token) = token_of(args.first()) {
                    self.speech_settle(token, json!({ "ok": true }));
                }
            }
            // 这一组读完了（或者被打断了）；spoke：有没有哪一句真的读出来
            "done" => {
                if matches!(self.speech.win, Win::Closed) {
                    return;
                }
                let payload = args.first();
                let Some(token) = token_of(payload.and_then(|p| p.get("token"))) else { return };
                // 一句都没读出来：系统里没有这种语言的语音
                let spoke = payload.and_then(|p| p.get("spoke")).is_some_and(truthy);
                let result = if spoke { json!({ "ok": true }) } else { reason("novoice") };
                self.speech_settle(token, result.clone());
                if token == self.speech.current {
                    self.speech_finish(Some(result));
                }
            }
            _ => {}
        }
    }

    /// 朗读窗口没了（不是我们关的：WebView 出了问题之类）
    pub fn speech_window_destroyed(&mut self) {
        // 已经又建了一个新的：这是旧窗口迟到的消息
        if self.speech_window_alive() {
            return;
        }
        self.speech_window_lost(tr("窗口已关闭", "The window was closed"));
    }

    /// 朗读窗口里的页面进程没了（JS 版的 render-process-gone；这里是 WebKit 的 WebContent 进程崩溃或者被系统结束）：
    /// 把窗口拆掉，下次要读的时候再建一个新的
    pub fn speech_page_gone(&mut self) {
        if let Some(win) = self.app.get_webview_window(LABEL) {
            let _ = win.destroy();
        }
        self.speech_window_lost(tr("渲染进程退出", "The page process exited"));
    }

    fn speech_window_lost(&mut self, why: &str) {
        let was = std::mem::take(&mut self.speech.win);
        // 是我们自己关的，该收拾的那时候已经收拾了
        if matches!(was, Win::Closed) {
            return;
        }
        // 读到一半窗口没了：别让「正在读」的状态一直挂着
        if self.speech_busy() {
            self.speech_finish(None);
        }
        if let Win::Loading(waiters) = was {
            for waiter in waiters {
                waiter(self, Err(why.to_string()));
            }
        }
    }

    pub fn speech_on_timer(&mut self, timer: &Timer) {
        let Timer::Speech(timer) = timer else { return };
        match timer {
            SpeechTimer::Watchdog => self.speech_finish(None),
            SpeechTimer::IdleClose => self.speech_close_window(),
            SpeechTimer::Start(token) => self.speech_settle(*token, json!({ "ok": true })),
        }
    }

    // ───────────────────────── 内部 ─────────────────────────

    fn speech_online(&mut self) -> Arc<OnlineVoice> {
        let dir = self.data_dir.join(VOICE_CACHE_DIR);
        self.speech.online.get_or_insert_with(|| Arc::new(OnlineVoice::new(dir))).clone()
    }

    /// 要读的几段 → 交给朗读窗口的几项。用系统语音就是原样；用在线语音的话到后台线程上去取音频，取回来再接着做
    fn speech_render(&mut self, parts: Vec<(String, String)>, online: bool, then: Rendered) {
        if !online {
            let items = parts.into_iter().map(|(text, lang)| Item::System { text, lang }).collect();
            return then(self, items);
        }
        let voice = self.speech_online();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let items = render_online(&voice, parts);
            tx.call(move |core| then(core, items));
        });
    }

    /// rate：这一次的语速倍率，None 就按设置
    fn speech_play(&self, token: u64, items: &[Item], rate: Option<f64>) {
        let settings = &self.settings.value;
        let payload = json!({
            "token": token,
            "items": items.iter().map(Item::to_json).collect::<Vec<_>>(),
            "rate": rate.unwrap_or(settings.speak_rate),
            "volume": settings.speak_volume,
        });
        self.emit_to(LABEL, "speech:play", &payload);
    }

    fn speech_settle(&mut self, token: u64, result: Value) {
        let Some(settle) = self.speech.waiting.remove(&token) else { return };
        self.timers.clear(&Timer::Speech(SpeechTimer::Start(token)));
        settle(self, result);
    }

    fn speech_settle_saying(&mut self, result: Value) {
        let Some(saying) = self.speech.saying.take() else { return };
        answer(self, saying.done, result);
    }

    fn speech_arm_watchdog(&mut self) {
        self.timers.set(Timer::Speech(SpeechTimer::Watchdog), PLAY_WATCHDOG_MS);
    }

    /// result：这一次读得怎么样（跟读的那一句等着这个结果）；None 是被打断了
    fn speech_finish(&mut self, result: Option<Value>) {
        let result = result.unwrap_or_else(|| reason("interrupted"));
        if self.speech.current != 0 {
            self.speech.finished_at = js::now_ms();
        }
        if self.speech.saying.as_ref().is_some_and(|s| s.token == self.speech.current) {
            self.speech_settle_saying(result);
        }
        self.speech.current = 0;
        self.speech.current_card = None;
        self.speech.current_auto = false;
        self.timers.clear(&Timer::Speech(SpeechTimer::Watchdog));
        self.speech_arm_idle_close();

        // 有排在后面的（刚读完的这张卡片的下一部分）：接着读
        match self.speech.queued.pop_front() {
            Some(next) if !self.speech.disposed => {
                let options = SpeakOptions { part: next.part, start: false, ..Default::default() };
                self.speech_speak(next.card, options, None);
            }
            // 读完了、后面也没有排着的了：「读完一条再飘下一条」等的就是这个
            _ => self.engine_settled(),
        }
    }

    /// 自动朗读是一部分一部分来的（单词、释义、例句各自飘进来了才读）：这一部分读了之后，这张卡片按设置要读的
    /// 就都读过了的话，把「再读几遍单词」接在这一部分后面。哪一部分最后到是不一定的（例句短的话会比释义先露全）。
    /// parts：这一次要读的；whole：整张卡片按设置要读的（含最后再读的单词）
    fn speech_with_repeats(&mut self, card_id: Option<&str>, parts: Vec<Part>, whole: Vec<Part>) -> Vec<Part> {
        let progress = card_id
            .and_then(|id| self.speech.accepted.iter_mut().find(|(k, _)| k == id))
            .and_then(|(_, progress)| progress.as_mut());
        let repeats: Vec<Part> = whole.iter().filter(|p| p.role == "repeat").cloned().collect();
        let Some(progress) = progress else { return parts };
        if progress.repeated || repeats.is_empty() {
            return parts;
        }
        for p in &parts {
            progress.done.insert(p.role.clone());
        }
        if !whole.iter().all(|p| p.role == "repeat" || progress.done.contains(&p.role)) {
            return parts;
        }
        progress.repeated = true;
        parts.into_iter().chain(repeats).collect()
    }

    /// 记下这张卡片这一次读了还是跳过了。
    fn speech_remember(&mut self, card_id: Option<&str>, accepted: bool) {
        let Some(id) = card_id else { return };
        let list = &mut self.speech.accepted;
        list.retain(|(k, _)| k != id);
        list.push((id.to_string(), accepted.then(Progress::default)));
        if list.len() > REMEMBERED_CARDS {
            list.remove(0);
        }
    }

    /// 这张卡片开头那部分读了没有
    fn speech_accepted(&self, card_id: Option<&str>) -> bool {
        card_id.is_some_and(|id| self.speech.accepted.iter().any(|(k, progress)| k == id && progress.is_some()))
    }

    fn speech_arm_idle_close(&mut self) {
        self.timers.set(Timer::Speech(SpeechTimer::IdleClose), IDLE_CLOSE_MS);
    }

    fn speech_window_alive(&self) -> bool {
        self.app.get_webview_window(LABEL).is_some()
    }

    fn speech_close_window(&mut self) {
        if self.speech_busy() {
            return;
        }
        self.speech_destroy_window();
    }

    /// 把朗读窗口关掉；还在等它准备好的，告诉它们窗口没了
    fn speech_destroy_window(&mut self) {
        if let Some(win) = self.app.get_webview_window(LABEL) {
            let _ = win.destroy();
        }
        if let Win::Loading(waiters) = std::mem::take(&mut self.speech.win) {
            for waiter in waiters {
                waiter(self, Err(tr("窗口已关闭", "The window was closed").into()));
            }
        }
    }

    /// 朗读窗口：从不显示，用到的时候才建，闲置一阵子就关掉。准备好了（页面说了 ready）就调 then。
    fn speech_ensure_window(&mut self, then: WindowWaiter) {
        if self.speech_window_alive() {
            if matches!(self.speech.win, Win::Ready) {
                return then(self, Ok(()));
            }
            if let Win::Loading(waiters) = &mut self.speech.win {
                waiters.push(then);
                return;
            }
        }
        if self.speech.disposed || self.quitting {
            return then(self, Err(tr("应用正在退出", "The app is quitting").into()));
        }
        // 窗口没了、消息还没到的话，原来等着的接着等新窗口
        let mut waiters = match std::mem::take(&mut self.speech.win) {
            Win::Loading(waiters) => waiters,
            _ => Vec::new(),
        };
        waiters.push(then);
        let built = WebviewWindowBuilder::new(&self.app, LABEL, WebviewUrl::App("renderer/speech/index.html".into()))
            .title(tr("While Reader 朗读", "While Reader speech"))
            .inner_size(320.0, 120.0)
            .visible(false)
            .focused(false)
            .focusable(false)
            .skip_taskbar(true)
            // 这个窗口从不显示，不关掉后台节流的话里面的计时器会被降频
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .initialization_script_for_all_frames(crate::helpers::lang_script())
            .initialization_script(BRIDGE)
            .on_navigation(|url| url.scheme() == "tauri")
            .build();
        match built {
            Ok(_) => self.speech.win = Win::Loading(waiters),
            Err(err) => {
                for waiter in waiters {
                    waiter(self, Err(err.to_string()));
                }
            }
        }
    }

    /// 页面说准备好了
    fn speech_window_ready(&mut self) {
        if !matches!(self.speech.win, Win::Loading(_)) {
            return;
        }
        if let Win::Loading(waiters) = std::mem::replace(&mut self.speech.win, Win::Ready) {
            for waiter in waiters {
                waiter(self, Ok(()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_items_go_out_as_base64() {
        let clip = Clip { data: Arc::new(vec![0xff, 0xf3, 0x00, 0x01]), mime: "audio/mpeg" };
        assert_eq!(Item::Audio(clip).to_json(), json!({ "kind": "audio", "data": "//MAAQ==", "type": "audio/mpeg" }));
        let text = Item::System { text: "hello".into(), lang: "en-US".into() };
        assert_eq!(text.to_json(), json!({ "kind": "system", "text": "hello", "lang": "en-US" }));
    }

    #[test]
    fn page_tokens() {
        assert_eq!(token_of(Some(&json!(3))), Some(3));
        assert_eq!(token_of(Some(&json!(3.0))), Some(3));
        assert_eq!(token_of(Some(&json!("3"))), None);
        assert_eq!(token_of(None), None);
        assert!(truthy(&json!(true)) && !truthy(&json!(false)) && !truthy(&Value::Null));
    }

    #[test]
    fn card_parts_follow_the_options() {
        let card = SpeakCard {
            id: Some("c1".into()),
            front: "apple".into(),
            back: "苹果".into(),
            example: "I ate an apple. 我吃了一个苹果。".into(),
            lang: "en-US".into(),
            ..Default::default()
        };
        let roles = |options: &SpeechOptions| card_parts(&card, options).into_iter().map(|p| p.role).collect::<Vec<_>>();
        assert_eq!(roles(&SpeechOptions::default()), ["word"]);
        let all = SpeechOptions { with_back: true, with_example: true, with_translation: true, back_chars: 60, repeat_word: 2 };
        assert_eq!(roles(&all), ["word", "back", "example", "translation", "repeat", "repeat"]);
    }
}
