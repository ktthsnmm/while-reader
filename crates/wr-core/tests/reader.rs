//! 对应 test/reader.test.js
//!
//! JS 版的阅读器直接调弹幕层、朗读，测试里拿假的弹幕层（FakeOverlay）、假的朗读冒充；Rust 版的阅读器只吐出
//! 一串 Effect，这里的 [`Harness`] 把它们照样记下来（states / segments / notices / said / awake / changes），
//! 用起来和 JS 测试一样。JS 用 `t.mock.timers` 拨钟，这里直接改 `Harness::now`。
//!
//! 「书的正文读不出来」那条里的 `t.mock.method(console, 'error')` 只是让日志别打出来，没有断言，不用移植。

use std::fs;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tempfile::TempDir;
use wr_core::book_text::{plain_text, ruby};
use wr_core::bookshelf::{Bookshelf, Pos};
use wr_core::defaults::Settings;
use wr_core::epub::{Chapter, ParsedBook};
use wr_core::reader::{Band, Ctx, Effect, Outcome, Reader, Segment};

/// 阅读器 + 书架 + 冒充的弹幕层和朗读
struct Harness {
    reader: Reader,
    shelf: Bookshelf,
    settings: Settings,
    now: Arc<AtomicI64>,
    /// `overlay.bookAttached`
    attached: bool,
    // ── 冒充弹幕层：记下阅读器让它做的事 ──
    states: Vec<Option<Band>>,
    segments: Vec<Segment>,
    notices: Vec<String>,
    // ── 冒充朗读 ──
    said: Vec<(String, String)>,
    /// 还没读完的那几句（编号）：`resolve_speech` 让第一句读完
    pending: Vec<i64>,
    cancelled: usize,
    // ── 其余的回报 ──
    awake: Vec<bool>,
    /// 'change' 事件：(started, activeChanged)
    changes: Vec<(bool, bool)>,
    id: String,
    _dir: TempDir,
}

fn chapter(title: &str, paras: &[&str], heads: &[i64]) -> Chapter {
    Chapter {
        title: title.to_string(),
        paras: paras.iter().map(|p| p.to_string()).collect(),
        heads: heads.to_vec(),
    }
}

fn book() -> ParsedBook {
    ParsedBook {
        title: "小书".to_string(),
        author: String::new(),
        lang: "zh".to_string(),
        chapters: vec![
            chapter(
                "第一章",
                &[
                    "第一章",
                    "甲一是第一句话。甲二是长一点的一句话。",
                    "乙一是这一章的最后一段。",
                ],
                &[0],
            ),
            chapter(
                "第二章",
                &["丙一是第二章的开头。", "丁一是全书的最后一句。"],
                &[],
            ),
        ],
    }
}

impl Harness {
    fn new(overrides: impl FnOnce(&mut Settings)) -> Self {
        Self::with_book(&book(), overrides)
    }

    fn with_book(book: &ParsedBook, overrides: impl FnOnce(&mut Settings)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let now = Arc::new(AtomicI64::new(1_700_000_000_000));
        let mut shelf = Bookshelf::new(dir.path());
        let clock = now.clone();
        shelf.set_clock(move || clock.load(Ordering::SeqCst));
        shelf.load();
        let id = shelf.add(book, "book.epub").id().unwrap().to_string();
        let mut settings = Settings {
            book_chunk: 30,
            ..Settings::default()
        };
        overrides(&mut settings);
        Harness {
            reader: Reader::new(),
            shelf,
            settings,
            now,
            attached: true,
            states: Vec::new(),
            segments: Vec::new(),
            notices: Vec::new(),
            said: Vec::new(),
            pending: Vec::new(),
            cancelled: 0,
            awake: Vec::new(),
            changes: Vec::new(),
            id,
            _dir: dir,
        }
    }

    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    /// `t.mock.timers.tick(ms)`：拨钟，到点的定时器办掉
    fn tick(&mut self, ms: i64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
        while self
            .reader
            .next_deadline()
            .is_some_and(|at| at <= self.now())
        {
            self.call(|r, c| r.on_timer(c));
        }
    }

    /// 调阅读器的一个方法，再把它要做的事做掉
    fn call<R>(&mut self, f: impl FnOnce(&mut Reader, &mut Ctx) -> R) -> R {
        let mut ctx = Ctx {
            shelf: &mut self.shelf,
            settings: &self.settings,
            now: self.now.load(Ordering::SeqCst),
            attached: self.attached,
        };
        let result = f(&mut self.reader, &mut ctx);
        self.apply();
        result
    }

    fn apply(&mut self) {
        // 被打断的朗读：Promise 照样 resolve，then 稍后才跑（这里在同步的这一串做完之后）
        let mut interrupted = Vec::new();
        loop {
            let effects = self.reader.take_effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                match effect {
                    Effect::SetBook(state) => self.states.push(state),
                    Effect::Segment(segment) => self.segments.push(segment),
                    Effect::Notice(text) => self.notices.push(text),
                    Effect::Speak { seq, text, lang } => {
                        self.said.push((text, lang));
                        self.pending.push(seq);
                    }
                    Effect::CancelSpeech => {
                        self.cancelled += 1;
                        interrupted.append(&mut self.pending);
                    }
                    Effect::KeepAwake(on) => self.awake.push(on),
                    Effect::Change {
                        started,
                        active_changed,
                    } => self.changes.push((started, active_changed)),
                    Effect::Progress => {}
                }
            }
        }
        for seq in interrupted {
            self.call(|r, c| r.on_spoken(c, seq));
        }
    }

    /// `speech.pending.shift()({ ok: true })`，然后等 then 跑完
    fn resolve_speech(&mut self) {
        let seq = self.pending.remove(0);
        self.call(|r, c| r.on_spoken(c, seq));
    }

    // ── 冒充弹幕层 ──

    /// `overlay.state`：最后一次 setBook 的参数
    fn state(&self) -> Option<Band> {
        self.states.last().cloned().flatten()
    }

    /// `overlay.session`
    fn session(&self) -> Option<i64> {
        self.state().map(|s| s.session)
    }

    /// 阅读带上有地方了：要下一小段，返回刚给的那一段
    fn next(&mut self) -> Option<Segment> {
        let before = self.segments.len();
        if let Some(session) = self.session() {
            self.call(|r, c| r.on_book_next(c, session));
        }
        (self.segments.len() > before).then(|| self.segments.last().cloned().unwrap())
    }

    fn shown(&mut self, segment: &Segment) {
        let (session, seq) = (segment.session(), segment.seq());
        self.call(|r, c| r.on_book_shown(c, session, seq));
    }

    fn done(&mut self, segment: &Segment) {
        let (session, seq) = (segment.session(), segment.seq());
        self.call(|r, c| r.on_book_done(c, session, seq));
    }

    /// 要一段、并且它马上露面了
    fn show(&mut self) -> Option<Segment> {
        let segment = self.next();
        if let Some(segment) = &segment {
            self.shown(segment);
        }
        segment
    }

    /// `overlay.show().text`
    fn show_text(&mut self) -> String {
        self.show()
            .and_then(|s| s.text().map(str::to_string))
            .unwrap()
    }

    fn texts(&self) -> Vec<String> {
        self.segments
            .iter()
            .map(|s| s.text().unwrap_or("【完】").to_string())
            .collect()
    }

    // ── 阅读器的方法 ──

    fn start(&mut self, id: &str, pos: Option<Pos>) -> Outcome {
        let id = id.to_string();
        self.call(|r, c| r.start(c, &id, pos))
    }

    fn start_book(&mut self) -> Outcome {
        let id = self.id.clone();
        self.start(&id, None)
    }

    fn status(&self) -> Value {
        self.reader.status(&self.shelf)
    }

    fn lookup(&self, seqs: Value) -> Value {
        self.reader
            .lookup(&self.shelf, &seqs)
            .unwrap_or(Value::Null)
    }

    fn pos(&self) -> Pos {
        self.shelf.book(&self.id).unwrap().pos
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.call(|r, c| r.dispose(c));
        self.shelf.flush();
    }
}

fn band(session: i64, paused: bool, hint: Option<&str>) -> Option<Band> {
    Some(Band {
        session,
        paused,
        hint: hint.map(str::to_string),
    })
}

fn p(ch: i64, para: i64, seg: i64) -> Pos {
    Pos { ch, para, seg }
}

/// 开始读：按顺序一小段一小段地给，标题、段落结尾都标出来
#[test]
fn start_feeds_segments_in_order() {
    let mut h = Harness::new(|_| {});
    assert_eq!(h.status()["state"], "off");
    assert_eq!(h.start_book().to_value(), json!({ "ok": true }));
    assert_eq!(h.changes, vec![(true, true)]);
    assert_eq!(h.state(), band(h.session().unwrap(), false, None));
    // 正在滚的时候别让屏幕睡着
    assert_eq!(h.awake, vec![true]);

    let got: Vec<Segment> = (0..4).map(|_| h.show().unwrap()).collect();
    let session = h.session().unwrap();
    let rows: Vec<(String, bool, bool)> = got
        .iter()
        .map(|s| match s {
            Segment::Text {
                text,
                head,
                para_end,
                ..
            } => (text.clone(), *head, *para_end),
            Segment::End { .. } => panic!("还没到头"),
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("第一章".to_string(), true, true),
            ("甲一是第一句话。".to_string(), false, false),
            ("甲二是长一点的一句话。".to_string(), false, true),
            ("乙一是这一章的最后一段。".to_string(), false, true),
        ]
    );
    assert!(got.iter().all(
        |s| matches!(s, Segment::Text { lang, .. } if lang == "zh-CN") && s.session() == session
    ));
    // 每一段带着「这一章读了多少」
    let progress: Vec<f64> = got
        .iter()
        .map(|s| match s {
            Segment::Text { progress, .. } => *progress,
            Segment::End { .. } => unreachable!(),
        })
        .collect();
    assert_eq!(progress[0], 0.0);
    assert!(progress[3] > progress[1] && progress[3] < 1.0);
}

/// 读到哪了：记的是屏幕上最早出来的那一小段，滚出去了才往后挪
#[test]
fn position_is_the_leftmost_segment() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let a = h.show().unwrap(); // 第一章
    let b = h.show().unwrap(); // 甲一是第一句话。
    h.show(); // 甲二……
    assert_eq!(h.reader.position(), p(0, 0, 0));
    h.done(&a);
    assert_eq!(h.reader.position(), p(0, 1, 0));
    assert_eq!(h.pos(), p(0, 1, 0));
    h.done(&b);
    assert_eq!(h.pos(), p(0, 1, 1));
    assert!(h.shelf.book(&h.id).unwrap().progress > 0.0);
    let status = h.status();
    assert_eq!(status["state"], "playing");
    assert_eq!(status["title"], "小书");
    assert_eq!(status["chapter"], "第一章");
}

/// 查词：把带子上那几小段的文字和所在的整段交出去（给查词小窗）
#[test]
fn lookup_gives_band_text_and_paragraphs() {
    let mut h = Harness::new(|_| {});
    // 没在读：没有东西可查
    assert_eq!(h.lookup(json!([1])), Value::Null);
    h.start_book();
    let a = h.show().unwrap(); // 第一章
    let b = h.show().unwrap(); // 甲一是第一句话。
    let c = h.show().unwrap(); // 甲二是长一点的一句话。

    // 带子上是同一段里的两小段：文字接起来，整段给全
    assert_eq!(
        h.lookup(json!([b.seq(), c.seq()])),
        json!({
            "book": { "id": h.id, "title": "小书" },
            "lang": "zh-CN",
            "text": "甲一是第一句话。甲二是长一点的一句话。",
            "context": "甲一是第一句话。甲二是长一点的一句话。",
        })
    );
    // 只有半句在带子上：整段照样给全（查词页面靠它把半句补成整句）
    assert_eq!(h.lookup(json!([c.seq()]))["text"], "甲二是长一点的一句话。");
    assert_eq!(
        h.lookup(json!([c.seq()]))["context"],
        "甲一是第一句话。甲二是长一点的一句话。"
    );
    // 跨着两段（标题 + 正文）：两段都给，按书里的顺序
    assert_eq!(
        h.lookup(json!([a.seq(), b.seq()]))["text"],
        "第一章甲一是第一句话。"
    );
    assert_eq!(
        h.lookup(json!([a.seq(), b.seq()]))["context"],
        "第一章\n甲一是第一句话。甲二是长一点的一句话。"
    );

    // 已经滚出去的、不认得的编号、乱七八糟的东西：没有
    h.done(&a);
    assert_eq!(h.lookup(json!([a.seq()])), Value::Null);
    assert_eq!(h.lookup(json!([999])), Value::Null);
    assert_eq!(h.lookup(json!([])), Value::Null);
    assert_eq!(h.lookup(json!("1")), Value::Null);
    // 书收起来了：没有
    h.call(|r, c| r.stop(c));
    assert_eq!(h.lookup(json!([b.seq()])), Value::Null);
}

/// 查词：注音标记去掉；英文的小段之间补回空格
#[test]
fn lookup_strips_ruby_and_spaces_english() {
    let ja = ParsedBook {
        title: "猫".to_string(),
        author: String::new(),
        lang: "ja".to_string(),
        chapters: vec![Chapter {
            title: "一".to_string(),
            paras: vec![format!(
                "{}は{}である。{}はまだ無い。",
                ruby("吾輩", "わがはい"),
                ruby("猫", "ねこ"),
                ruby("名前", "なまえ")
            )],
            heads: vec![],
        }],
    };
    let en = ParsedBook {
        title: "Cat".to_string(),
        author: String::new(),
        lang: "en".to_string(),
        chapters: vec![chapter(
            "One",
            &["I am a cat, and as yet I have no name. Where I was born is entirely unknown to me."],
            &[],
        )],
    };
    let mut h = Harness::with_book(&ja, |s| s.book_chunk = 20);
    let en_id = h.shelf.add(&en, "cat.epub").id().unwrap().to_string();
    let ja_id = h.id.clone();

    h.start(&ja_id, None);
    let first = h.show().unwrap();
    let second = h.show().unwrap();
    let found = h.lookup(json!([first.seq(), second.seq()]));
    assert_eq!(found["lang"], "ja-JP");
    assert_eq!(found["text"], "吾輩は猫である。名前はまだ無い。");
    assert_eq!(found["context"], "吾輩は猫である。名前はまだ無い。");

    h.start(&en_id, None);
    let one = h.show().unwrap();
    let two = h.show().unwrap();
    let english = h.lookup(json!([one.seq(), two.seq()]));
    assert_eq!(english["lang"], "en-US");
    // 每一小段两头没有空格，接起来的时候中间要补一个，不然 "cat," 和 "and" 就粘在一起了
    assert_eq!(
        english["text"],
        format!(
            "{} {}",
            plain_text(one.text().unwrap()),
            plain_text(two.text().unwrap())
        )
    );
    let squeeze = |v: &Value| v.as_str().unwrap().split_whitespace().collect::<String>();
    assert!(squeeze(&english["context"]).contains(&squeeze(&english["text"])));
}

/// 暂停、继续、收起：收起之后再打开，从读到的地方接着
#[test]
fn pause_resume_stop_and_reopen() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let a = h.show().unwrap();
    h.show();
    h.done(&a);
    let session = h.session().unwrap();

    h.call(|r, c| r.pause(c, "user"));
    assert_eq!(h.state(), band(session, true, Some("user")));
    assert_eq!(h.status()["state"], "paused");
    h.call(|r, c| r.toggle(c));
    assert_eq!(h.state(), band(session, false, None));
    // 继续 = 用户要读：主进程据此把弹幕总开关打开
    assert_eq!(h.changes.last(), Some(&(true, false)));

    h.call(|r, c| r.stop(c));
    assert_eq!(h.states.last(), Some(&None));
    assert_eq!(h.status()["state"], "off");
    assert_eq!(h.changes.last(), Some(&(false, true)));
    assert_eq!(h.awake, vec![true, false, true, false]);

    // 没在读的时候按快捷键：接着读最近读的那本，从「甲一是第一句话。」开始（它当时还在屏幕上）
    h.call(|r, c| r.toggle(c));
    assert_eq!(h.show_text(), "甲一是第一句话。");
}

/// 上一场的回报不认：换场之后迟到的「滚出去了」不会把进度带偏
#[test]
fn reports_from_old_session_are_ignored() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let old = h.show().unwrap();
    h.show();
    h.call(|r, c| r.step(c, 1));
    assert_ne!(h.session(), Some(old.session()));
    h.done(&old);
    h.call(|r, c| r.on_book_next(c, old.session()));
    assert_eq!(h.reader.position(), p(0, 1, 1));
    assert_eq!(h.show_text(), "甲二是长一点的一句话。");
}

/// 后退一句：从屏幕上最左边那句的前一句重新滚，连着按就一句一句往回退；前进：屏幕上的都跳过
#[test]
fn step_back_and_forward() {
    let mut h = Harness::new(|_| {});
    let id = h.id.clone();
    h.start(&id, Some(p(0, 2, 0)));
    assert_eq!(h.show_text(), "乙一是这一章的最后一段。");
    assert_eq!(h.show_text(), "丙一是第二章的开头。");

    h.call(|r, c| r.step(c, -1));
    assert_eq!(h.show_text(), "甲二是长一点的一句话。");
    h.call(|r, c| r.step(c, -1));
    assert_eq!(h.show_text(), "甲一是第一句话。");
    h.call(|r, c| r.step(c, -1));
    h.call(|r, c| r.step(c, -1));
    // 已经是全书第一段了
    assert_eq!(h.show_text(), "第一章");
    assert_eq!(h.reader.position(), p(0, 0, 0));

    h.show();
    h.call(|r, c| r.step(c, 1));
    assert_eq!(h.show_text(), "甲二是长一点的一句话。");
}

/// 整本书读完：滚一条「读完了」，它也滚出去之后收场，下次从头读
#[test]
fn finishing_the_book() {
    let mut h = Harness::new(|_| {});
    let id = h.id.clone();
    h.start(&id, Some(p(1, 1, 0)));
    let last = h.show().unwrap();
    assert_eq!(last.text(), Some("丁一是全书的最后一句。"));
    let end = h.next().unwrap();
    assert!(end.is_end());
    assert!(matches!(&end, Segment::End { title, end: true, .. } if title == "小书"));
    h.done(&last);
    assert_eq!(h.status()["state"], "playing");
    h.done(&end);
    assert_eq!(h.status()["state"], "off");
    assert_eq!(h.states.last(), Some(&None));
    assert!(h.shelf.book(&id).unwrap().finished);
    assert_eq!(h.shelf.book(&id).unwrap().progress, 1.0);
    let notice = &h.notices[0];
    assert!(
        notice
            .find("小书")
            .is_some_and(|i| notice[i..].contains("读完了")),
        "{notice}"
    );

    h.start(&id, None);
    assert_eq!(h.show_text(), "第一章");
    assert!(!h.shelf.book(&id).unwrap().finished);
}

/// 弹幕窗口换了（被收起又回来）：从读到的地方重新开一场；停着的还是停着
#[test]
fn new_overlay_window_restarts_session() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let a = h.show().unwrap();
    h.show();
    h.done(&a);
    h.call(|r, c| r.pause(c, "user"));
    let before = h.session().unwrap();

    h.attached = false;
    h.call(|r, c| r.on_book_host(c));
    h.attached = true;
    h.call(|r, c| r.on_book_host(c));
    assert!(h.session().unwrap() > before);
    assert!(h.state().unwrap().paused);
    // 停着也给第一小段：好让人看到停在哪
    assert_eq!(h.show_text(), "甲一是第一句话。");
    assert_eq!(h.awake.last(), Some(&false));
}

/// 跟读：滚到哪句读哪句（注音按读音读），这一句读完下一句才给；暂停就不读了
#[test]
fn read_aloud_follows_the_band() {
    let mut h = Harness::new(|s| s.book_speak = true);
    h.start_book();
    let first = h.show();
    assert_eq!(h.said, vec![("第一章".to_string(), "zh-CN".to_string())]);
    // 还没读完：下一小段先不给
    assert!(h.next().is_none());
    h.resolve_speech();
    // 读完了，刚才要的那一段补上
    assert_eq!(h.texts(), vec!["第一章", "甲一是第一句话。"]);
    let last = h.segments.last().cloned().unwrap();
    h.shown(&last);
    assert_eq!(h.said.len(), 2);
    assert!(h.next().is_none());

    // 暂停：正在读的停下，欠着的那一段照给（它停在屏幕外面，继续之后才滚进来）
    h.call(|r, c| r.pause(c, "user"));
    assert_eq!(h.cancelled, 1);
    assert_eq!(
        h.texts(),
        vec!["第一章", "甲一是第一句话。", "甲二是长一点的一句话。"]
    );
    let last = h.segments.last().cloned().unwrap();
    h.shown(&last);
    assert_eq!(h.said.len(), 2);

    // 关掉跟读之后不再读
    h.call(|r, c| r.resume(c));
    h.settings.book_speak = false;
    h.call(|r, c| r.refresh(c));
    h.show();
    assert_eq!(h.said.len(), 2);
    assert!(first.is_some());
}

/// 太久没操作：先问一声，再自动暂停；人走开之后书还滚了一阵的话，可以一步跳回离开前读到的地方
#[test]
fn idle_nudge_auto_pause_and_back_to_left() {
    let mut h = Harness::new(|s| s.book_idle_min = 10);
    h.start_book();
    let a = h.show().unwrap();
    h.call(|r, c| r.heartbeat(c, 3.0)); // 人在：记下这时读到「第一章」
    assert_eq!(h.state().unwrap().hint, None);

    // 人走了，书接着滚
    h.tick(5 * 60_000);
    h.show();
    h.show();
    h.done(&a);
    h.call(|r, c| r.heartbeat(c, 5.0 * 60.0));
    assert_eq!(h.state().unwrap().hint, None);
    h.tick(4 * 60_000 + 5000);
    h.call(|r, c| r.heartbeat(c, 9.0 * 60.0 + 5.0));
    assert_eq!(h.state().unwrap().hint.as_deref(), Some("nudge"));
    assert_eq!(h.status()["nudge"], true);

    // 动了一下鼠标：不问了
    h.call(|r, c| r.heartbeat(c, 1.0));
    assert_eq!(h.state().unwrap().hint, None);

    // 这回真的没人：引擎判定人不在了
    h.tick(10 * 60_000);
    let b = h.segments[h.segments.len() - 2].clone();
    h.done(&b);
    h.call(|r, c| r.auto_pause(c, "idle"));
    assert_eq!(h.status()["state"], "paused");
    assert_eq!(h.status()["reason"], "idle");
    assert_eq!(h.state().unwrap().hint.as_deref(), Some("idle"));
    let left = h.status()["left"].clone();
    assert_eq!(
        [
            &left["ch"],
            &left["para"],
            &left["chapter"],
            &left["minutes"]
        ],
        [&json!(0), &json!(1), &json!("第一章"), &json!(10)]
    );

    h.call(|r, c| r.back_to_left(c));
    assert_eq!(h.status()["state"], "playing");
    assert_eq!(h.status()["left"], Value::Null);
    assert_eq!(h.show_text(), "甲一是第一句话。");
}

/// 刚走开就锁屏的不用提「跳回去」；没在滚的时候引擎来报到也没事
#[test]
fn locking_right_away_offers_no_jump_back() {
    let mut h = Harness::new(|_| {});
    h.call(|r, c| r.heartbeat(c, 0.0));
    h.call(|r, c| r.auto_pause(c, "away"));
    assert_eq!(h.status()["state"], "off");

    h.start_book();
    h.show();
    h.call(|r, c| r.heartbeat(c, 2.0));
    h.call(|r, c| r.auto_pause(c, "away"));
    assert_eq!(h.status()["reason"], "away");
    assert_eq!(h.status()["left"], Value::Null);
    assert_eq!(h.state().unwrap().hint.as_deref(), Some("away"));
}

/// 外观设置连着改：停手之后才重新排一次
#[test]
fn relayout_is_debounced() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    h.show();
    let session = h.session().unwrap();
    h.call(|r, c| r.relayout(c));
    h.call(|r, c| r.relayout(c));
    h.call(|r, c| r.relayout(c));
    assert_eq!(h.session(), Some(session));
    h.tick(300);
    assert_eq!(h.session(), Some(session + 1));
    // 屏幕上那一句还没滚出去：重新排的时候从它开始
    assert_eq!(h.show_text(), "第一章");
}

/// 书的正文读不出来：开始不了，也不会变成「正在读」
#[test]
fn missing_content_cannot_start() {
    let mut h = Harness::new(|_| {});
    assert_eq!(
        h.start("没有这本", None).to_value(),
        json!({ "ok": false, "reason": "missing" })
    );
    h.shelf.clear_cache();
    let id = h.id.clone();
    fs::remove_file(h.shelf.content_dir().join(format!("{id}.json"))).unwrap();
    assert_eq!(
        h.start(&id, None).to_value(),
        json!({ "ok": false, "reason": "missing" })
    );
    assert!(!h.reader.active());
    assert_eq!(h.states.len(), 0);
}

/// 书的语言改了：按新的语言重新切、重新滚；没改就不动
#[test]
fn language_change_restarts() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    h.show();
    let session = h.session().unwrap();
    h.call(|r, c| r.refresh(c));
    assert_eq!(h.session(), Some(session));
    let id = h.id.clone();
    h.shelf.update(&id, &json!({ "lang": "ja-JP" }));
    h.call(|r, c| r.refresh(c));
    assert_eq!(h.session(), Some(session + 1));
    assert!(matches!(h.show(), Some(Segment::Text { lang, .. }) if lang == "ja-JP"));
}

/// 回来之后接着读了好一会儿，就不再提「回到离开前」了
#[test]
fn jump_back_offer_expires() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let a = h.show().unwrap();
    h.call(|r, c| r.heartbeat(c, 0.0));
    h.tick(15 * 60_000);
    h.show();
    h.done(&a);
    h.call(|r, c| r.auto_pause(c, "idle"));
    assert!(!h.status()["left"].is_null());
    h.call(|r, c| r.resume(c));
    h.call(|r, c| r.heartbeat(c, 0.0));
    assert!(!h.status()["left"].is_null());
    h.tick(4 * 60_000);
    h.call(|r, c| r.heartbeat(c, 0.0));
    assert_eq!(h.status()["left"], Value::Null);
}

// ───────────────────────── 新加的：Rust 版的定时器、进度通知 ─────────────────────────

/// 进度通知限频：连着变只报一次，到点才报
#[test]
fn progress_is_throttled() {
    let mut h = Harness::new(|_| {});
    h.start_book();
    let a = h.show().unwrap();
    let b = h.show().unwrap();
    h.done(&a);
    h.done(&b);
    assert_eq!(
        h.reader.next_deadline(),
        Some(h.now() + wr_core::reader::PROGRESS_THROTTLE_MS)
    );
    let mut ctx = Ctx {
        shelf: &mut h.shelf,
        settings: &h.settings,
        now: h.now.load(Ordering::SeqCst) + wr_core::reader::PROGRESS_THROTTLE_MS,
        attached: true,
    };
    h.reader.on_timer(&mut ctx);
    assert_eq!(h.reader.take_effects(), vec![Effect::Progress]);
    assert_eq!(h.reader.next_deadline(), None);
}
