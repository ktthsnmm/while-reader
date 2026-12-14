//! 读书（原 `src/main/reader.js`、`src/main/bookshelf.js` 和 main.js 里接它们的那几处）。
//!
//! 书架和阅读器本身在 `wr_core::bookshelf` / `wr_core::reader`，不碰外面的东西：阅读器要做的事攒成一串 `Effect`，
//! 这里取走以后照着做——交给弹幕层（overlay.rs）、朗读（speech.rs）、「别让屏幕睡着」，
//! 以及原来 main.js 接 'change' / 'progress' 事件的那几处（core.rs 的 `after_reader_change` 等）。
//! 阅读器的两个定时器（进度限频、外观改完之后重新排）只告诉我们下一个什么时候到，这里用一个 `ReaderTimer::Tick` 等着。
//!
//! JS 版的 Reader 在构造函数里接弹幕层的 'book-next' 'book-shown' 'book-done' 'book-host' 事件；
//! 这里由 overlay.rs 直接调 `reader_on_book_*`。

use std::path::Path;

use serde_json::{json, Value};
use wr_core::bookshelf::{chapter_value, clean_position, Bookshelf};
use wr_core::js;
use wr_core::reader::{Ctx, Effect, Reader};

use crate::core::Core;
use crate::overlay::BookBand;
use crate::timers::Timer;

/// 这一部分自己的定时器
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ReaderTimer {
    /// 阅读器的下一个定时器到点了（见 `Reader::next_deadline`）
    Tick,
}

/// 书架和阅读器（main.js 里的 `bookshelf`、`reader`）
pub struct ReaderState {
    /// 书架。启动时 `bookshelf_load` 才按数据目录建好
    pub shelf: Bookshelf,
    pub reader: Reader,
}

impl Default for ReaderState {
    fn default() -> Self {
        ReaderState {
            // 占位：还不知道数据目录，`bookshelf_load` 里换成真的（之前不会读写）
            shelf: Bookshelf::new(""),
            reader: Reader::new(),
        }
    }
}

/// `pos ? … : null`：JS 里算「有」的值
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

impl Core {
    /// 调阅读器的一个方法（给它书架、设置、现在几点、阅读带在不在），然后把它要做的事做掉
    fn reader_with<R>(&mut self, f: impl FnOnce(&mut Reader, &mut Ctx) -> R) -> R {
        let attached = self.overlay_book_attached();
        let ReaderState { shelf, reader } = &mut self.reader;
        let mut ctx = Ctx {
            shelf,
            settings: &self.settings.value,
            now: js::now_ms(),
            attached,
        };
        let result = f(reader, &mut ctx);
        self.reader_apply();
        result
    }

    /// 照着阅读器攒下的事一件一件做（JS 版里它直接调的那些）。
    /// 做的过程中可能又调回阅读器（比如 'change' 让引擎重新安排、弹幕窗口换了），那一层自己把新攒的做掉。
    fn reader_apply(&mut self) {
        loop {
            let effects = self.reader.reader.take_effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                match effect {
                    Effect::SetBook(band) => self.overlay_set_book(band.map(|b| BookBand {
                        session: b.session,
                        paused: b.paused,
                        hint: b.hint,
                    })),
                    Effect::Segment(segment) => {
                        let payload = serde_json::to_value(&segment).unwrap_or(Value::Null);
                        self.overlay_send_book_segment(&payload);
                    }
                    Effect::Notice(text) => self.overlay_notice(&text),
                    Effect::Speak { seq, text, lang } => {
                        // say() 的 Promise 的 then：读完、读不了、被打断都一样，稍后再告诉阅读器（不在 say 当中同步调回来）
                        let done = Box::new(move |core: &mut Core, _result: Value| {
                            core.tx.call(move |core| core.reader_on_spoken(seq));
                        });
                        self.speech_say(&text, &lang, Some(done));
                    }
                    Effect::CancelSpeech => self.speech_cancel(),
                    Effect::KeepAwake(on) => self.keep_awake(on),
                    Effect::Change { started, active_changed } => self.after_reader_change(started, active_changed),
                    Effect::Progress => self.after_reader_progress(),
                }
            }
        }
        self.reader_schedule();
        self.bookshelf_changed();
    }

    /// 阅读器的下一个定时器
    fn reader_schedule(&mut self) {
        let timer = Timer::Reader(ReaderTimer::Tick);
        match self.reader.reader.next_deadline() {
            Some(at) => self.timers.set(timer, (at - js::now_ms()).max(0) as u64),
            None => self.timers.clear(&timer),
        }
    }

    /// 书架的 'change' 事件
    fn bookshelf_changed(&mut self) {
        if self.reader.shelf.take_changed() {
            self.after_bookshelf_change();
        }
    }

    // ───────────────────────── 阅读器 ─────────────────────────

    /// 有书开着（不管停没停）
    pub fn reader_active(&self) -> bool {
        self.reader.reader.active()
    }
    /// 书正在滚
    pub fn reader_playing(&self) -> bool {
        self.reader.reader.playing()
    }
    pub fn reader_book_id(&self) -> Option<String> {
        self.reader.reader.book_id().map(str::to_string)
    }
    /// 给界面看的现状
    pub fn reader_status(&self) -> Value {
        self.reader.reader.status(&self.reader.shelf)
    }
    /// 开始读一本书（或者跳到某一段接着读）。`pos` 是页面传来的，规整过再用
    pub fn reader_start(&mut self, book_id: &str, pos: Option<Value>) -> Value {
        let pos = pos.filter(truthy).map(|pos| clean_position(Some(&pos)));
        self.reader_with(|r, c| r.start(c, book_id, pos)).to_value()
    }
    pub fn reader_toggle(&mut self) -> Value {
        self.reader_with(|r, c| r.toggle(c)).to_value()
    }
    pub fn reader_stop(&mut self) -> Value {
        self.reader_with(|r, c| r.stop(c)).to_value()
    }
    pub fn reader_step(&mut self, direction: i64) -> Value {
        self.reader_with(|r, c| r.step(c, direction)).to_value()
    }
    pub fn reader_back_to_left(&mut self) -> Value {
        self.reader_with(|r, c| r.back_to_left(c)).to_value()
    }
    /// 人不在了：'idle' 太久没操作，'away' 锁屏或睡眠
    pub fn reader_auto_pause(&mut self, reason: &str) {
        self.reader_with(|r, c| r.auto_pause(c, reason));
    }
    /// 正在滚的时候引擎每隔几秒来报一次「键鼠已经多久没动了」
    pub fn reader_heartbeat(&mut self, idle_sec: f64) {
        self.reader_with(|r, c| r.heartbeat(c, idle_sec));
    }
    /// 外观、速度这些设置变了
    pub fn reader_relayout(&mut self) {
        self.reader_with(|r, c| r.relayout(c));
    }
    /// 跟读的开关、书的语言可能变了
    pub fn reader_refresh(&mut self) {
        self.reader_with(|r, c| r.refresh(c));
    }
    pub fn reader_dispose(&mut self) {
        self.reader_with(|r, c| r.dispose(c));
    }
    /// 'book-host'：放阅读带的窗口换了
    pub fn reader_on_book_host(&mut self) {
        self.reader_with(|r, c| r.on_book_host(c));
    }
    /// 'book-next'：阅读带上有地方了
    pub fn reader_on_book_next(&mut self, session: i64) {
        self.reader_with(|r, c| r.on_book_next(c, session));
    }
    /// 'book-shown'：一小段开始露面了
    pub fn reader_on_book_shown(&mut self, session: i64, seq: i64) {
        self.reader_with(|r, c| r.on_book_shown(c, session, seq));
    }
    /// 'book-done'：一小段完全滚出去了
    pub fn reader_on_book_done(&mut self, session: i64, seq: i64) {
        self.reader_with(|r, c| r.on_book_done(c, session, seq));
    }
    /// 跟读的那一句读完了（或者读不了、被打断了）
    pub fn reader_on_spoken(&mut self, seq: i64) {
        self.reader_with(|r, c| r.on_spoken(c, seq));
    }
    pub fn reader_on_timer(&mut self, timer: &Timer) {
        if let Timer::Reader(ReaderTimer::Tick) = timer {
            self.reader_with(|r, c| r.on_timer(c));
        }
    }
    /// JS 版在构造函数里接弹幕层的事件；这里 overlay.rs 直接调 `reader_on_book_*`，没有要做的
    pub fn reader_init(&mut self) {}

    /// 给查词小窗：阅读带上这几小段的文字和所在的整段，`{ book: { id, title }, lang, text, context }`；没有就是 None
    pub fn reader_lookup(&self, seqs: &[i64]) -> Option<Value> {
        let seqs = Value::Array(seqs.iter().map(|&s| json!(s)).collect());
        self.reader.reader.lookup(&self.reader.shelf, &seqs)
    }

    // ───────── 书架（原 src/main/bookshelf.js 的那一层） ─────────

    pub fn bookshelf_load(&mut self) {
        self.reader.shelf = Bookshelf::new(&self.data_dir);
        self.reader.shelf.load();
        // 启动时读进来的不算「变了」
        self.reader.shelf.take_changed();
    }
    pub fn bookshelf_due(&self) -> Option<std::time::Instant> {
        self.reader.shelf.due()
    }
    pub fn bookshelf_flush_due(&mut self, now: std::time::Instant) {
        self.reader.shelf.flush_due(now);
    }
    pub fn bookshelf_flush(&mut self) {
        self.reader.shelf.flush();
    }
    /// 给界面看的书目（最近读的在前）
    pub fn bookshelf_summaries(&self) -> Value {
        serde_json::to_value(self.reader.shelf.summaries()).unwrap_or_else(|_| json!([]))
    }
    pub fn bookshelf_has_books(&self) -> bool {
        !self.reader.shelf.books().is_empty()
    }
    /// 导入一本 EPUB（也可以是「图书」应用解开的文件夹）。读不了的不报错，原因在返回值里
    pub fn bookshelf_import_file(&mut self, path: &Path) -> Value {
        let result = self.reader.shelf.import_file(path).to_value();
        self.bookshelf_changed();
        result
    }
    /// 拖进窗口的电子书（页面直接交来文件内容）
    pub fn bookshelf_import_bytes(&mut self, name: &str, bytes: &[u8]) -> Value {
        let result = self.reader.shelf.import_bytes(bytes, name).to_value();
        self.bookshelf_changed();
        result
    }
    /// 一章的正文 `{ title, paras, heads }`；没有就是 null
    pub fn bookshelf_chapter(&self, book_id: &str, index: i64) -> Value {
        chapter_value(self.reader.shelf.chapter(book_id, index))
    }
    /// 改书名、作者、朗读语言
    pub fn bookshelf_update(&mut self, book_id: &str, patch: &Value) -> bool {
        let ok = self.reader.shelf.update(book_id, patch).is_some();
        self.bookshelf_changed();
        ok
    }
    pub fn bookshelf_remove(&mut self, book_id: &str) -> bool {
        let ok = self.reader.shelf.remove(book_id);
        self.bookshelf_changed();
        ok
    }
}
