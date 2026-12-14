//! 阅读器（读书 Beta）：把一本书一小段一小段地交给屏幕上的弹幕层去滚，并记住读到哪了（原 `src/main/reader.js`）。
//!
//! 节奏由弹幕层来定：它那条「阅读带」上有地方了，就来要下一小段（overlay 的 'book-next' 事件），这里只管按顺序给。
//! 每一小段开始露面（'book-shown'）、完全滚出屏幕（'book-done'）时弹幕层各回报一次——
//! 「读到哪了」记的是屏幕上最靠左（最早出来）的那一小段：下次从它开始重新滚，宁可重读一两句，也不漏掉没来得及看的。
//!
//! 三种状态：'off' 没在读；'playing' 正在滚；'paused' 停在原地（字还留在屏幕上）。
//! 读书的时候词库弹幕先不飘（见应用的 engine.rs）。
//!
//! ## 和 JS 版的不同：不碰外面的东西
//!
//! JS 版直接调弹幕层、朗读、「别让屏幕睡着」，自己开定时器，发 'change' / 'progress' 事件。这里一概不做，
//! 要做的事攒成一串 [`Effect`]，由应用用 [`Reader::take_effects`] 取走后按顺序去做：
//!
//! - [`Effect::SetBook`] / [`Effect::Segment`] / [`Effect::Notice`]：`overlay.setBook` / `sendBookSegment` / `notice`；
//! - [`Effect::Speak`] / [`Effect::CancelSpeech`]：`speech.say` / `speech.cancel`。`say` 读完（或者读不了、被打断）之后，
//!   应用要调 [`Reader::on_spoken`]（JS 里 `say()` 返回的 Promise 的 `then`，所以也要像 `then` 一样稍后再调，不要在执行
//!   Speak 的当中同步调回来）；
//! - [`Effect::KeepAwake`]：正在滚的时候别让屏幕自己睡着；
//! - [`Effect::Change`] / [`Effect::Progress`]：原来的 'change' / 'progress' 事件。
//!
//! 定时器（进度限频、外观改完之后重新排）只记到期时刻：应用看 [`Reader::next_deadline`]，到点调 [`Reader::on_timer`]。
//! 每个方法收一个 [`Ctx`]：书架、设置、现在几点（`Date.now()`，毫秒）、弹幕层现在有没有能放阅读带的窗口。

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Value};

use crate::book_text::{plain_text, segment_paragraph, spoken_text};
use crate::bookshelf::{BookEntry, Bookshelf, Content, Pos};
use crate::defaults::Settings;
use crate::js;

/// 快到「没人操作就暂停」之前这么久，先在屏幕上问一声「还在读吗」
const NUDGE_SEC: f64 = 60.0;
/// 键鼠这么久之内动过，就当人还在电脑前
const PRESENT_SEC: f64 = 20.0;
/// 自动暂停时，人已经走开了这么久以上，才提出「回到离开前读到的地方」
const LEFT_MIN_MS: i64 = 2 * 60_000;
/// 回来之后接着读了这么久还没用上「回到离开前」，就不再提了
const LEFT_KEEP_MS: i64 = 3 * 60_000;
/// 进度最多这么频繁地通知界面一次
pub const PROGRESS_THROTTLE_MS: i64 = 400;
/// 外观设置连着改（拖滑块）时，停手这么久再让屏幕上的字重新排
pub const RELAYOUT_DELAY_MS: i64 = 220;

/// 阅读器每个方法要用到的外面的东西
pub struct Ctx<'a> {
    pub shelf: &'a mut Bookshelf,
    pub settings: &'a Settings,
    /// `Date.now()`（毫秒）。定时器的到期时刻也按这个钟算
    pub now: i64,
    /// `overlay.bookAttached`：弹幕层现在有没有能放阅读带的窗口
    pub attached: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderState {
    Off,
    Playing,
    Paused,
}

impl ReaderState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReaderState::Off => "off",
            ReaderState::Playing => "playing",
            ReaderState::Paused => "paused",
        }
    }
}

/// 阅读带该是什么样（`overlay.setBook` 的参数）。hint 是带子旁边那句提示：'user' 'idle' 'away' 'nudge'
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Band {
    pub session: i64,
    pub paused: bool,
    pub hint: Option<String>,
}

/// 交给阅读带的一小段（`overlay.sendBookSegment` 的参数），或者最后那条「读完了」
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Segment {
    #[serde(rename_all = "camelCase")]
    Text {
        session: i64,
        seq: i64,
        text: String,
        head: bool,
        para_end: bool,
        lang: String,
        /// 这一章读了多少（0–1）
        #[serde(serialize_with = "js::ser_num")]
        progress: f64,
    },
    End {
        session: i64,
        seq: i64,
        end: bool,
        title: String,
    },
}

impl Segment {
    pub fn session(&self) -> i64 {
        match self {
            Segment::Text { session, .. } | Segment::End { session, .. } => *session,
        }
    }

    pub fn seq(&self) -> i64 {
        match self {
            Segment::Text { seq, .. } | Segment::End { seq, .. } => *seq,
        }
    }

    /// 正文；「读完了」那一条是 None
    pub fn text(&self) -> Option<&str> {
        match self {
            Segment::Text { text, .. } => Some(text),
            Segment::End { .. } => None,
        }
    }

    pub fn is_end(&self) -> bool {
        matches!(self, Segment::End { .. })
    }
}

/// 阅读器要应用去做的事（按顺序做）
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// `overlay.setBook(state)`：None 是把阅读带撤掉
    SetBook(Option<Band>),
    /// `overlay.sendBookSegment(payload)`
    Segment(Segment),
    /// `overlay.notice(text)`：在屏幕下方闪一句话
    Notice(String),
    /// `speech.say(text, lang)`：读完（或者读不了、被打断）之后调 [`Reader::on_spoken`]`(seq)`
    Speak {
        seq: i64,
        text: String,
        lang: String,
    },
    /// `speech.cancel()`
    CancelSpeech,
    /// `keepAwake(on)`：正在滚的时候别让屏幕自己睡着
    KeepAwake(bool),
    /// `emit('change', { started, activeChanged })`：状态变了。started：用户刚要求开始 / 继续读；
    /// active_changed：从没在读变成在读，或者反过来
    Change { started: bool, active_changed: bool },
    /// `emit('progress')`：读到的位置变了（已经限过频率）
    Progress,
}

/// 用户操作的结果：`{ ok }` 或者 `{ ok: false, reason: 'missing' }`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

impl Outcome {
    const OK: Outcome = Outcome {
        ok: true,
        reason: None,
    };
    const FAILED: Outcome = Outcome {
        ok: false,
        reason: None,
    };
    const MISSING: Outcome = Outcome {
        ok: false,
        reason: Some("missing"),
    };

    pub fn to_value(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// 已经交给弹幕层、还没滚出屏幕的一小段
#[derive(Debug, Clone)]
struct Queued {
    seq: i64,
    pos: Pos,
    text: String,
}

/// 某个时候读到哪了
#[derive(Debug, Clone, Copy)]
struct Seen {
    pos: Pos,
    at: i64,
}

/// 自动暂停时提出的「回到离开前读到的地方」
#[derive(Debug, Clone, Copy)]
struct Left {
    pos: Pos,
    at: i64,
    paused_at: i64,
    /// 回来之后按了继续的时刻（0 是还没有）
    resumed_at: i64,
}

/// 按顺序取出来的一小段
struct Taken {
    pos: Pos,
    text: String,
    head: bool,
    para_end: bool,
}

pub struct Reader {
    state: ReaderState,
    book_id: Option<String>,
    /// 正在读的这本书在书目里的那一条（书架上找不到它时用；平时以书架上的为准，书名、语言改了马上就用新的）
    book: Option<BookEntry>,
    /// 全部正文
    chapters: Option<Content>,
    /// 朗读和分词用的语言
    lang: String,
    /// 下一个要交出去的小段
    cursor: Pos,
    /// 已经交给弹幕层、还没滚出屏幕的小段，按出场顺序
    queue: Vec<Queued>,
    /// 弹幕层每换一次场（重新开始滚）编号加一：上一场的回报一律不认
    session: i64,
    seq: i64,
    /// 「读完了」那一条的编号
    end_seq: i64,
    /// 为什么停着：'user' 用户自己暂停的；'idle' 太久没操作；'away' 锁屏或睡眠了
    pause_reason: Option<String>,
    /// 正在问「还在读吗」
    nudge: bool,
    /// 最后一次确定人还在的时候读到哪了
    seen: Option<Seen>,
    /// 自动暂停时提出的「回到离开前读到的地方」
    left: Option<Left>,
    /// 正在跟读的那一小段的编号；跟读没读完之前，下一小段先不给
    speaking_seq: i64,
    pending_next: bool,
    awake: bool,
    disposed: bool,
    /// 两个定时器的到期时刻（按 Ctx::now 的钟）
    progress_due: Option<i64>,
    relayout_due: Option<i64>,
    segment_cache: HashMap<String, Arc<Vec<String>>>,
    /// 每一章从全书的第几个字开始、每一段结束时是这一章的第几个字、全书多少字（算进度用）
    chapter_starts: Vec<i64>,
    para_ends: Vec<Vec<i64>>,
    total: i64,
    effects: Vec<Effect>,
}

impl Default for Reader {
    fn default() -> Self {
        Reader::new()
    }
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader")
            .field("state", &self.state)
            .field("book_id", &self.book_id)
            .field("session", &self.session)
            .field("cursor", &self.cursor)
            .finish()
    }
}

fn same_pos(a: &Pos, b: &Pos) -> bool {
    a.ch == b.ch && a.para == b.para && a.seg == b.seg
}

/// `arr[i]`：负数、越界都是没有
fn at<T>(list: &[T], index: i64) -> Option<&T> {
    usize::try_from(index).ok().and_then(|i| list.get(i))
}

impl Reader {
    pub fn new() -> Self {
        Reader {
            state: ReaderState::Off,
            book_id: None,
            book: None,
            chapters: None,
            lang: "zh-CN".to_string(),
            cursor: Pos::START,
            queue: Vec::new(),
            session: 0,
            seq: 0,
            end_seq: 0,
            pause_reason: None,
            nudge: false,
            seen: None,
            left: None,
            speaking_seq: 0,
            pending_next: false,
            awake: false,
            disposed: false,
            progress_due: None,
            relayout_due: None,
            segment_cache: HashMap::new(),
            chapter_starts: Vec::new(),
            para_ends: Vec::new(),
            total: 1,
            effects: Vec::new(),
        }
    }

    /// 取走攒下的要做的事（按顺序做）。
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// 有一本书开着（正在滚，或者停在原地）。
    pub fn active(&self) -> bool {
        self.state != ReaderState::Off
    }

    pub fn playing(&self) -> bool {
        self.state == ReaderState::Playing
    }

    pub fn state(&self) -> ReaderState {
        self.state
    }

    pub fn book_id(&self) -> Option<&str> {
        self.book_id.as_deref()
    }

    /// 朗读和分词用的语言
    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// 阅读带现在是第几场
    pub fn session(&self) -> i64 {
        self.session
    }

    /// 读到哪了：屏幕上最早出来的那一小段；屏幕上没有的话，就是下一个要出来的。
    pub fn position(&self) -> Pos {
        self.queue.first().map_or(self.cursor, |item| item.pos)
    }

    fn chapters(&self) -> &[crate::epub::Chapter] {
        self.chapters.as_deref().map_or(&[], Vec::as_slice)
    }

    fn chapter_count(&self) -> i64 {
        self.chapters().len() as i64
    }

    /// 正在读的这本书：书架上的那一条（书名、语言改了就是新的）；书架上没有了就用开始读时的那一条
    fn current_book<'s>(&'s self, shelf: &'s Bookshelf) -> Option<&'s BookEntry> {
        let id = self.book_id.as_deref()?;
        shelf.book(id).or(self.book.as_ref())
    }

    fn title(&self, shelf: &Bookshelf) -> String {
        self.current_book(shelf)
            .map(|b| b.title.clone())
            .unwrap_or_default()
    }

    /// 给界面看的现状。
    pub fn status(&self, shelf: &Bookshelf) -> Value {
        if !self.active() {
            return json!({ "state": "off", "bookId": null });
        }
        let pos = self.position();
        let chapter_title =
            |ch: i64| at(self.chapters(), ch).map_or(String::new(), |c| c.title.clone());
        json!({
            "state": self.state.as_str(),
            "bookId": self.book_id,
            "title": self.title(shelf),
            "pos": pos,
            "chapter": chapter_title(pos.ch),
            "progress": js::num_value(self.book_progress(&pos)),
            "reason": self.pause_reason,
            "nudge": self.nudge,
            "left": self.left.map(|left| json!({
                "ch": left.pos.ch,
                "para": left.pos.para,
                "chapter": chapter_title(left.pos.ch),
                "minutes": js::num_value(js::round((left.paused_at - left.at) as f64 / 60_000.0).max(1.0)),
            })),
        })
    }

    // ───────────────────────── 用户的操作 ─────────────────────────

    /// 开始读一本书。正在读别的就换成这一本；正在读的就是这本、又给了位置，就是跳过去。
    /// `pos`：从哪里读（已经规整过，见 `bookshelf::clean_position`）；不给就接着上次的（读完了的书从头来）
    pub fn start(&mut self, ctx: &mut Ctx, book_id: &str, pos: Option<Pos>) -> Outcome {
        if self.disposed {
            return Outcome::MISSING;
        }
        let Some(book) = ctx.shelf.book(book_id).cloned() else {
            return Outcome::MISSING;
        };
        let Some(chapters) = ctx.shelf.content(book_id).filter(|c| !c.is_empty()) else {
            return Outcome::MISSING;
        };
        let was_active = self.active();
        self.stop_speaking(ctx);
        if self.book_id.as_deref() != Some(book_id) {
            self.segment_cache.clear();
        }
        self.book_id = Some(book_id.to_string());
        self.lang = ctx.shelf.speech_lang(&book);
        self.chapters = Some(chapters);
        let from = match pos {
            Some(pos) => pos,
            None if book.finished => Pos::START,
            None => book.pos,
        };
        self.book = Some(book);
        self.measure();
        self.state = ReaderState::Playing;
        self.pause_reason = None;
        self.nudge = false;
        self.seen = None;
        self.left = None;
        let from = self.clamp(from);
        self.restart(ctx, Some(from));
        self.save(ctx);
        self.sync_awake(ctx);
        self.effects.push(Effect::Change {
            started: true,
            active_changed: !was_active,
        });
        Outcome::OK
    }

    /// 快捷键：正在滚就暂停，停着就继续；没在读就接着读最近读的那本。
    pub fn toggle(&mut self, ctx: &mut Ctx) -> Outcome {
        match self.state {
            ReaderState::Playing => self.pause(ctx, "user"),
            ReaderState::Paused => self.resume(ctx),
            ReaderState::Off => match ctx.shelf.summaries().first() {
                Some(last) => {
                    let id = last.id.clone();
                    self.start(ctx, &id, None)
                }
                None => Outcome::MISSING,
            },
        }
    }

    /// 停在原地：屏幕上的字不动了，再继续的时候接着滚。`reason` 默认是 'user'
    pub fn pause(&mut self, ctx: &mut Ctx, reason: &str) -> Outcome {
        if self.state != ReaderState::Playing {
            return Outcome::FAILED;
        }
        self.state = ReaderState::Paused;
        self.pause_reason = Some(reason.to_string());
        self.nudge = false;
        self.stop_speaking(ctx);
        self.push();
        self.sync_awake(ctx);
        self.effects.push(Effect::Change {
            started: false,
            active_changed: false,
        });
        Outcome::OK
    }

    pub fn resume(&mut self, ctx: &mut Ctx) -> Outcome {
        if self.state != ReaderState::Paused {
            return Outcome::FAILED;
        }
        self.state = ReaderState::Playing;
        self.pause_reason = None;
        // 按了继续，说明人就在这儿
        self.seen = Some(Seen {
            pos: self.position(),
            at: ctx.now,
        });
        if let Some(left) = &mut self.left {
            left.resumed_at = ctx.now;
        }
        self.push();
        self.sync_awake(ctx);
        self.effects.push(Effect::Change {
            started: true,
            active_changed: false,
        });
        Outcome::OK
    }

    /// 把书收起来：阅读带撤掉，词库弹幕接着飘。读到哪了已经记下。
    pub fn stop(&mut self, ctx: &mut Ctx) -> Outcome {
        if !self.active() {
            return Outcome::FAILED;
        }
        self.stop_speaking(ctx);
        self.save(ctx);
        self.state = ReaderState::Off;
        self.book_id = None;
        self.book = None;
        self.chapters = None;
        self.queue.clear();
        self.pause_reason = None;
        self.nudge = false;
        self.left = None;
        self.session += 1;
        self.effects.push(Effect::SetBook(None));
        self.sync_awake(ctx);
        self.effects.push(Effect::Change {
            started: false,
            active_changed: true,
        });
        Outcome::OK
    }

    /// 后退 / 前进一句。
    /// 后退：从屏幕上最靠左那一句的前一句重新滚（走神了，往回找一找）；连着按就一句一句往回退。
    /// 前进：屏幕上这几句都跳过，从下一句开始。
    /// `direction`：负数后退，正数前进
    pub fn step(&mut self, ctx: &mut Ctx, direction: i64) -> Outcome {
        if !self.active() {
            return Outcome::FAILED;
        }
        self.left = None;
        let from = if direction < 0 {
            self.before(ctx, self.position())
        } else {
            self.cursor
        };
        self.restart(ctx, Some(from));
        self.save(ctx);
        self.progress_soon(ctx);
        Outcome::OK
    }

    /// 回到离开电脑之前读到的地方（见 auto_pause），接着读。
    pub fn back_to_left(&mut self, ctx: &mut Ctx) -> Outcome {
        let (Some(left), Some(id)) = (self.left, self.book_id.clone()) else {
            return Outcome::FAILED;
        };
        if !self.active() {
            return Outcome::FAILED;
        }
        self.start(ctx, &id, Some(left.pos))
    }

    /// 给查词小窗（应用的 lookup.rs）：阅读带上这几小段的文字，和它们所在的整段。
    /// 文字都是去掉注音标记之后的；整段给了，查词页面才能把带子上的半句话补成完整的句子（收藏时当例句）。
    /// `seqs`：带子上看得见的那几小段的编号（页面传来的，不是数组就当没有）
    /// 返回 `{ book: { id, title }, lang, text, context }`，没有就是 None
    pub fn lookup(&self, shelf: &Bookshelf, seqs: &Value) -> Option<Value> {
        let Value::Array(seqs) = seqs else {
            return None;
        };
        if !self.active() {
            return None;
        }
        // seqs.includes(item.seq)：只认数（'1' 这样的字符串不等于 1）
        let wanted = |seq: i64| seqs.iter().any(|s| s.as_f64() == Some(seq as f64));
        let entries: Vec<&Queued> = self.queue.iter().filter(|item| wanted(item.seq)).collect();
        if entries.is_empty() {
            return None;
        }
        let mut paras: Vec<Pos> = Vec::new();
        for item in &entries {
            if !paras
                .iter()
                .any(|p| p.ch == item.pos.ch && p.para == item.pos.para)
            {
                paras.push(item.pos);
            }
        }
        let context = paras
            .iter()
            .map(|p| {
                let para = at(self.chapters(), p.ch).and_then(|c| at(&c.paras, p.para));
                plain_text(para.map_or("", String::as_str))
            })
            .collect::<Vec<_>>()
            .join("\n");
        // 切开的小段两头的空格已经去掉了：中文、日文直接接起来，其余的语言中间补回一个空格，免得两个词粘在一起
        let cjk = ["zh", "ja"].iter().any(|prefix| {
            self.lang.strip_prefix(prefix).is_some_and(|rest| {
                !rest
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        });
        let text = entries
            .iter()
            .map(|item| plain_text(&item.text))
            .collect::<Vec<_>>()
            .join(if cjk { "" } else { " " });
        Some(json!({
            "book": { "id": self.book_id, "title": self.title(shelf) },
            "lang": self.lang,
            "text": text,
            "context": js::slice(&context, 8000),
        }))
    }

    // ───────────────────────── 引擎那边来的 ─────────────────────────

    /// 正在滚的时候引擎每隔几秒来报一次「键鼠已经多久没动了」：
    /// 人还在的话记下这时读到哪了；快到自动暂停的时限了，就先在屏幕上问一声（动一下鼠标就算回答了）。
    pub fn heartbeat(&mut self, ctx: &mut Ctx, idle_sec: f64) {
        if self.state != ReaderState::Playing {
            return;
        }
        if idle_sec < PRESENT_SEC {
            self.seen = Some(Seen {
                pos: self.position(),
                at: ctx.now,
            });
        }
        if self
            .left
            .is_some_and(|left| left.resumed_at != 0 && ctx.now - left.resumed_at > LEFT_KEEP_MS)
        {
            self.left = None;
            self.effects.push(Effect::Change {
                started: false,
                active_changed: false,
            });
        }
        let limit = ctx.settings.book_idle_min as f64 * 60.0;
        let nudge = limit > 0.0 && idle_sec >= PRESENT_SEC.max(limit - NUDGE_SEC);
        if nudge != self.nudge {
            self.nudge = nudge;
            self.push();
        }
    }

    /// 人不在了（太久没操作、锁屏、睡眠）：先停下，不然书自己一直往后滚。
    /// 人走开之后书还滚了一阵的话，记下离开前读到的地方，回来可以一步跳回去。
    /// `reason`：'idle' 或 'away'
    pub fn auto_pause(&mut self, ctx: &mut Ctx, reason: &str) {
        if self.state != ReaderState::Playing {
            return;
        }
        let now = ctx.now;
        let position = self.position();
        self.left = match self.seen {
            Some(seen) if now - seen.at >= LEFT_MIN_MS && !same_pos(&seen.pos, &position) => {
                Some(Left {
                    pos: seen.pos,
                    at: seen.at,
                    paused_at: now,
                    resumed_at: 0,
                })
            }
            _ => None,
        };
        self.pause(ctx, reason);
    }

    /// 外观、速度这些设置变了：屏幕上的字按新的样子重新滚（从读到的地方）。
    pub fn relayout(&mut self, ctx: &mut Ctx) {
        if !self.active() || self.relayout_due.is_some() {
            return;
        }
        self.relayout_due = Some(ctx.now + RELAYOUT_DELAY_MS);
    }

    /// 跟读的开关、书的语言可能变了。
    pub fn refresh(&mut self, ctx: &mut Ctx) {
        if !self.active() {
            return;
        }
        if !ctx.settings.book_speak {
            self.stop_speaking(ctx);
        }
        let lang = match self.current_book(ctx.shelf) {
            Some(book) => ctx.shelf.speech_lang(book),
            None => return,
        };
        if lang == self.lang {
            return;
        }
        // 换了语言，分词和断句的结果都不一样了：重新切、重新滚
        self.lang = lang;
        self.segment_cache.clear();
        self.restart(ctx, None);
    }

    pub fn dispose(&mut self, ctx: &mut Ctx) {
        self.disposed = true;
        self.progress_due = None;
        self.relayout_due = None;
        if self.active() {
            self.save(ctx);
        }
        self.state = ReaderState::Off;
        self.sync_awake(ctx);
    }

    // ───────────────────────── 定时器 ─────────────────────────

    /// 下一个定时器什么时候到（按 Ctx::now 的钟，毫秒）。没有就是 None。
    pub fn next_deadline(&self) -> Option<i64> {
        [self.progress_due, self.relayout_due]
            .into_iter()
            .flatten()
            .min()
    }

    /// 到点了的定时器在这里办（先到的先办）。
    pub fn on_timer(&mut self, ctx: &mut Ctx) {
        let mut due: Vec<(i64, bool)> = Vec::new();
        if let Some(at) = self.relayout_due.filter(|at| *at <= ctx.now) {
            due.push((at, true));
        }
        if let Some(at) = self.progress_due.filter(|at| *at <= ctx.now) {
            due.push((at, false));
        }
        due.sort_by_key(|(at, _)| *at);
        for (_, relayout) in due {
            if relayout {
                self.relayout_due = None;
                if self.active() {
                    self.restart(ctx, None);
                }
            } else {
                self.progress_due = None;
                if !self.disposed {
                    self.effects.push(Effect::Progress);
                }
            }
        }
    }

    // ───────────────────────── 弹幕层那边来的 ─────────────────────────

    /// 'book-host'：弹幕窗口换了（刚建好、被收起、换了显示器）：屏幕上原来那几句已经没了，从读到的地方重新滚
    pub fn on_book_host(&mut self, ctx: &mut Ctx) {
        if self.active() {
            self.restart(ctx, None);
        }
        self.sync_awake(ctx);
    }

    /// 'book-next'：阅读带上有地方了：给下一小段。跟读还没读完的话等它读完。
    pub fn on_book_next(&mut self, ctx: &mut Ctx, session: i64) {
        if !self.active() || session != self.session {
            return;
        }
        if self.speaking_seq != 0 {
            self.pending_next = true;
        } else {
            self.feed(ctx);
        }
    }

    /// 'book-shown'：一小段开始露面了。
    pub fn on_book_shown(&mut self, ctx: &mut Ctx, session: i64, seq: i64) {
        if !self.active() || session != self.session {
            return;
        }
        let Some(entry) = self.queue.iter().find(|item| item.seq == seq).cloned() else {
            return;
        };
        self.save(ctx);
        self.progress_soon(ctx);
        if self.state == ReaderState::Playing && ctx.settings.book_speak {
            self.speak(&entry);
        }
    }

    /// 'book-done'：一小段完全滚出去了。
    pub fn on_book_done(&mut self, ctx: &mut Ctx, session: i64, seq: i64) {
        if !self.active() || session != self.session {
            return;
        }
        if seq == self.end_seq {
            self.finish(ctx);
            return;
        }
        let before = self.queue.len();
        let gone = self.queue.iter().take_while(|item| item.seq <= seq).count();
        self.queue.drain(..gone);
        if self.queue.len() == before {
            return;
        }
        self.save(ctx);
        self.progress_soon(ctx);
    }

    /// 跟读的那一句读完了（或者读不了、被打断了）：JS 里 `speech.say(…)` 那个 Promise 的 then。
    pub fn on_spoken(&mut self, ctx: &mut Ctx, seq: i64) {
        if self.speaking_seq != seq {
            return;
        }
        self.speaking_seq = 0;
        self.flush_pending(ctx);
    }

    fn feed(&mut self, ctx: &mut Ctx) {
        self.seq += 1;
        let seq = self.seq;
        let Some(item) = self.take(ctx) else {
            // 没有下一段了：滚一条「读完了」，等它也滚出去再收场
            self.end_seq = seq;
            let title = self.title(ctx.shelf);
            self.effects.push(Effect::Segment(Segment::End {
                session: self.session,
                seq,
                end: true,
                title,
            }));
            return;
        };
        let progress = self.chapter_progress(&item.pos);
        self.queue.push(Queued {
            seq,
            pos: item.pos,
            text: item.text.clone(),
        });
        self.effects.push(Effect::Segment(Segment::Text {
            session: self.session,
            seq,
            text: item.text,
            head: item.head,
            para_end: item.para_end,
            lang: self.lang.clone(),
            progress,
        }));
    }

    /// 按顺序取下一小段；整本书取完了返回 None。
    fn take(&mut self, ctx: &Ctx) -> Option<Taken> {
        let Pos {
            mut ch,
            mut para,
            mut seg,
        } = self.cursor;
        let chapters = self.chapters.clone().unwrap_or_default();
        while ch < chapters.len() as i64 {
            let chapter = &chapters[ch as usize];
            if para >= chapter.paras.len() as i64 {
                ch += 1;
                para = 0;
                seg = 0;
                continue;
            }
            let segments = self.segments(ctx, ch, para);
            if seg >= segments.len() as i64 {
                para += 1;
                seg = 0;
                continue;
            }
            self.cursor = Pos {
                ch,
                para,
                seg: seg + 1,
            };
            return Some(Taken {
                pos: Pos { ch, para, seg },
                text: segments[seg as usize].clone(),
                head: chapter.heads.contains(&para),
                para_end: seg == segments.len() as i64 - 1,
            });
        }
        self.cursor = Pos {
            ch,
            para: 0,
            seg: 0,
        };
        None
    }

    /// 整本书滚完了。
    fn finish(&mut self, ctx: &mut Ctx) {
        let title = self.title(ctx.shelf);
        if let Some(id) = self.book_id.clone() {
            ctx.shelf.set_position(&id, Pos::START, 1.0, true);
        }
        // stop() 里还会按「读到哪了」存一次：让它存的也是这个结果
        self.queue.clear();
        self.cursor = Pos {
            ch: self.chapter_count(),
            para: 0,
            seg: 0,
        };
        let short = if js::len(&title) > 20 {
            format!("{}…", js::slice(&title, 20))
        } else {
            title
        };
        self.effects
            .push(Effect::Notice(crate::trf!("《{short}》读完了", "Finished \u{201c}{short}\u{201d}")));
        self.stop(ctx);
    }

    // ───────────────────────── 内部 ─────────────────────────

    /// 换一场：屏幕上的清掉，从 pos 重新滚（不给就是读到的地方）。
    fn restart(&mut self, ctx: &mut Ctx, pos: Option<Pos>) {
        self.cursor = pos.unwrap_or_else(|| self.position());
        self.queue.clear();
        self.end_seq = 0;
        self.pending_next = false;
        self.stop_speaking(ctx);
        self.session += 1;
        self.push();
    }

    /// 把现状告诉弹幕层。
    fn push(&mut self) {
        if !self.active() {
            self.effects.push(Effect::SetBook(None));
            return;
        }
        let paused = self.state == ReaderState::Paused;
        let hint = if paused {
            Some(
                self.pause_reason
                    .clone()
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| "user".to_string()),
            )
        } else if self.nudge {
            Some("nudge".to_string())
        } else {
            None
        };
        self.effects.push(Effect::SetBook(Some(Band {
            session: self.session,
            paused,
            hint,
        })));
    }

    fn sync_awake(&mut self, ctx: &Ctx) {
        let want = self.state == ReaderState::Playing && ctx.attached;
        if want == self.awake {
            return;
        }
        self.awake = want;
        self.effects.push(Effect::KeepAwake(want));
    }

    fn speak(&mut self, entry: &Queued) {
        self.speaking_seq = entry.seq;
        self.effects.push(Effect::Speak {
            seq: entry.seq,
            text: spoken_text(&entry.text),
            lang: self.lang.clone(),
        });
    }

    fn stop_speaking(&mut self, ctx: &mut Ctx) {
        if self.speaking_seq == 0 {
            return;
        }
        self.speaking_seq = 0;
        self.effects.push(Effect::CancelSpeech);
        self.flush_pending(ctx);
    }

    /// 弹幕层要过下一小段、因为在跟读而没给：现在给。
    fn flush_pending(&mut self, ctx: &mut Ctx) {
        if !self.pending_next {
            return;
        }
        self.pending_next = false;
        if self.active() {
            self.feed(ctx);
        }
    }

    fn segments(&mut self, ctx: &Ctx, ch: i64, para: i64) -> Arc<Vec<String>> {
        let max = ctx.settings.book_chunk;
        let key = format!("{ch}:{para}:{max}");
        if let Some(segments) = self.segment_cache.get(&key) {
            return segments.clone();
        }
        // 这一段不存在（存下来的正文里有空章）：当它是空的
        let text = at(self.chapters(), ch)
            .and_then(|c| at(&c.paras, para))
            .map_or("", String::as_str);
        let segments = Arc::new(segment_paragraph(text, max as f64, &self.lang));
        if self.segment_cache.len() > 64 {
            self.segment_cache.clear();
        }
        self.segment_cache.insert(key, segments.clone());
        segments
    }

    /// pos 的前一小段（已经是全书第一段了就还是它）。
    fn before(&mut self, ctx: &Ctx, pos: Pos) -> Pos {
        let Pos {
            mut ch,
            mut para,
            mut seg,
        } = pos;
        let count = self.chapter_count();
        if ch >= count {
            ch = count - 1;
            para = at(self.chapters(), ch).map_or(0, |c| c.paras.len() as i64);
            seg = 0;
        }
        if seg > 0 {
            return Pos {
                ch,
                para,
                seg: seg - 1,
            };
        }
        if para > 0 {
            para -= 1;
        } else if ch > 0 {
            ch -= 1;
            para = at(self.chapters(), ch).map_or(0, |c| c.paras.len() as i64) - 1;
        } else {
            return Pos::START;
        }
        let segments = self.segments(ctx, ch, para);
        Pos {
            ch,
            para,
            seg: (segments.len() as i64 - 1).max(0),
        }
    }

    /// 位置落在书的范围之内（存下来的进度可能对不上现在的切分）。
    fn clamp(&self, pos: Pos) -> Pos {
        let ch = pos.ch.min(self.chapter_count() - 1);
        if ch != pos.ch {
            return Pos {
                ch,
                para: 0,
                seg: 0,
            };
        }
        let paras = at(self.chapters(), ch).map_or(0, |c| c.paras.len() as i64);
        let para = pos.para.min(paras - 1);
        if para == pos.para {
            Pos {
                ch,
                para,
                seg: pos.seg,
            }
        } else {
            Pos { ch, para, seg: 0 }
        }
    }

    /// 量一遍这本书：每一段结束时是这一章的第几个字、每一章从全书的第几个字开始。算进度用。
    fn measure(&mut self) {
        let mut total = 0i64;
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        for chapter in self.chapters() {
            starts.push(total);
            let mut sum = 0i64;
            let chapter_ends: Vec<i64> = chapter
                .paras
                .iter()
                .map(|para| {
                    sum += js::len(&plain_text(para)) as i64;
                    sum
                })
                .collect();
            total += sum;
            ends.push(chapter_ends);
        }
        self.chapter_starts = starts;
        self.para_ends = ends;
        self.total = total.max(1);
    }

    fn chars_before(&self, pos: &Pos) -> i64 {
        if pos.para > 0 {
            at(&self.para_ends, pos.ch)
                .and_then(|ends| at(ends, pos.para - 1))
                .copied()
                .unwrap_or(0)
        } else {
            0
        }
    }

    fn book_progress(&self, pos: &Pos) -> f64 {
        if pos.ch >= self.chapter_count() {
            return 1.0;
        }
        let start = at(&self.chapter_starts, pos.ch).copied().unwrap_or(0);
        (start + self.chars_before(pos)) as f64 / self.total as f64
    }

    fn chapter_progress(&self, pos: &Pos) -> f64 {
        // paraEnds[ch]?.at(-1) || 1
        let size = at(&self.para_ends, pos.ch)
            .and_then(|ends| ends.last())
            .copied()
            .filter(|n| *n != 0)
            .unwrap_or(1);
        self.chars_before(pos) as f64 / size as f64
    }

    fn save(&mut self, ctx: &mut Ctx) {
        let pos = self.position();
        if pos.ch >= self.chapter_count() {
            return;
        }
        let progress = self.book_progress(&pos);
        if let Some(id) = &self.book_id {
            ctx.shelf.set_position(id, pos, progress, false);
        }
    }

    fn progress_soon(&mut self, ctx: &Ctx) {
        if self.progress_due.is_some() {
            return;
        }
        self.progress_due = Some(ctx.now + PROGRESS_THROTTLE_MS);
    }
}
