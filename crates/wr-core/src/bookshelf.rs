//! 书架（读书 Beta）：导入的书和各自读到哪了（原 `src/main/bookshelf.js`）。
//!
//! 目录和进度存在 books.json 里（很小，常改）；每本书的正文单独存成 books/<id>.json（几百 KB 到几 MB，导入之后不再变），
//! 用到哪本才读哪本。
//! JS 版在书架或者进度变化时发出 'change' 事件；这里改成攒一个标记，由应用用 [`Bookshelf::take_changed`] 取走后去刷新界面。
//! 「稍后保存」也不自己开定时器：应用的事件循环看 [`Bookshelf::due`]，到点调 [`Bookshelf::flush_due`]，退出前调 [`Bookshelf::flush`]。

use crate::i18n::tr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};

use crate::book_text::{guess_book_lang, plain_text};
use crate::epub::{parse_epub_bytes, parse_epub_file, Chapter, Error, ParsedBook};
use crate::js;
use crate::speech_text::is_speech_lang;
use crate::store::{write_atomic, JsonFile};

const MAX_BOOKS: usize = 200;

/// `Math.max(0, Number(value) | 0)`
fn count(value: Option<&Value>) -> i64 {
    i64::from(js::to_int32(value).max(0))
}

/// 读到哪了：第几章、第几段、这一段里的第几小段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Pos {
    pub ch: i64,
    pub para: i64,
    pub seg: i64,
}

impl Pos {
    pub const START: Pos = Pos {
        ch: 0,
        para: 0,
        seg: 0,
    };
}

/// 读到哪了。来路不明的值规整成合法的。
pub fn clean_position(pos: Option<&Value>) -> Pos {
    let field = |name: &str| count(pos.and_then(|p| p.get(name)));
    Pos {
        ch: field("ch"),
        para: field("para"),
        seg: field("seg"),
    }
}

/// 书目里一章的大概：章名、几段、多少字
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ChapterInfo {
    pub title: String,
    pub paras: i64,
    pub chars: i64,
}

/// 书架上的一本书。字段名、顺序和 books.json 里的一样。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookEntry {
    pub id: String,
    pub title: String,
    pub author: String,
    /// 用户指定的朗读语言，'auto' 是按内容猜的那个（guess）
    pub lang: String,
    pub guess: String,
    #[serde(serialize_with = "js::ser_num")]
    pub added_at: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub read_at: f64,
    pub chars: i64,
    pub chapters: Vec<ChapterInfo>,
    pub pos: Pos,
    #[serde(serialize_with = "js::ser_num")]
    pub progress: f64,
    pub finished: bool,
}

/// 给界面用的书目里的一项
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookSummary {
    pub id: String,
    pub title: String,
    pub author: String,
    pub lang: String,
    pub speech_lang: String,
    pub chars: i64,
    pub chapters: Vec<ChapterInfo>,
    pub pos: Pos,
    #[serde(serialize_with = "js::ser_num")]
    pub progress: f64,
    pub finished: bool,
    #[serde(serialize_with = "js::ser_num")]
    pub read_at: f64,
}

/// 导入的结果：`{ ok: true, id, existed? }` 或者 `{ ok: false, reason, message }`（界面拿去直接显示）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum AddResult {
    Added {
        ok: bool,
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        existed: Option<bool>,
    },
    Failed {
        ok: bool,
        reason: String,
        message: String,
    },
}

impl AddResult {
    fn added(id: String, existed: bool) -> Self {
        AddResult::Added {
            ok: true,
            id,
            existed: existed.then_some(true),
        }
    }

    fn failed(reason: &str, message: impl Into<String>) -> Self {
        AddResult::Failed {
            ok: false,
            reason: reason.to_string(),
            message: message.into(),
        }
    }

    pub fn ok(&self) -> bool {
        matches!(self, AddResult::Added { .. })
    }

    /// 放上书架的（或者已经在书架上的）那本书
    pub fn id(&self) -> Option<&str> {
        match self {
            AddResult::Added { id, .. } => Some(id),
            AddResult::Failed { .. } => None,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            AddResult::Failed { reason, .. } => Some(reason),
            AddResult::Added { .. } => None,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            AddResult::Failed { message, .. } => Some(message),
            AddResult::Added { .. } => None,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// 一本书的全部正文
pub type Content = Arc<Vec<Chapter>>;

#[derive(Serialize)]
struct ShelfData<'a> {
    version: i64,
    books: &'a [BookEntry],
}

#[derive(Serialize)]
struct ContentData<'a> {
    version: i64,
    chapters: &'a [Chapter],
}

type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

pub struct Bookshelf {
    dir: PathBuf,
    file: JsonFile,
    books: Vec<BookEntry>,
    /// 最近用过的那本书的正文，免得翻一章读一次盘
    cache: Mutex<Option<(String, Content)>>,
    changed: bool,
    clock: Clock,
}

impl std::fmt::Debug for Bookshelf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bookshelf")
            .field("dir", &self.dir)
            .field("books", &self.books.len())
            .finish()
    }
}

static ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_\-]+$").expect("id regex"));

impl Bookshelf {
    /// 数据目录下的 books.json 和 books/。还没读，读要调 [`Bookshelf::load`]。
    pub fn new(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Bookshelf {
            dir: dir.join("books"),
            file: JsonFile::new(dir.join("books.json"), true),
            books: Vec::new(),
            cache: Mutex::new(None),
            changed: false,
            clock: Box::new(js::now_ms),
        }
    }

    /// 换掉时钟（毫秒时间戳）。测试用。
    pub fn set_clock(&mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        self.clock = Box::new(clock);
    }

    fn now(&self) -> f64 {
        (self.clock)() as f64
    }

    /// 正文存放的目录（books/）
    pub fn content_dir(&self) -> &Path {
        &self.dir
    }

    pub fn load(&mut self) {
        let raw = self.file.load();
        let now = self.now();
        let empty = Vec::new();
        let list = match raw.as_ref().and_then(|r| r.get("books")) {
            Some(Value::Array(list)) => list,
            _ => &empty,
        };
        self.books = list
            .iter()
            .filter(|b| {
                b.is_object()
                    && !js::text(b.get("id"), 40).is_empty()
                    && b["id"].as_str().is_some_and(|id| ID_RE.is_match(id))
            })
            .map(|b| BookEntry {
                id: b["id"].as_str().unwrap_or_default().to_string(),
                title: non_empty(js::text(b.get("title"), 200))
                    .unwrap_or_else(|| tr("未命名的书", "Untitled book").to_string()),
                author: js::text(b.get("author"), 120),
                lang: match b.get("lang") {
                    Some(Value::String(l)) if is_speech_lang(l) => l.clone(),
                    _ => "auto".to_string(),
                },
                guess: match b.get("guess") {
                    Some(Value::String(g)) if is_speech_lang(g) && g != "auto" => g.clone(),
                    _ => "zh-CN".to_string(),
                },
                added_at: or_zero(js::number(b.get("addedAt")))
                    .filter(|n| *n != 0.0)
                    .unwrap_or(now),
                read_at: or_zero(js::number(b.get("readAt"))).unwrap_or(0.0),
                chars: count(b.get("chars")),
                chapters: match b.get("chapters") {
                    Some(Value::Array(list)) => list
                        .iter()
                        .map(|c| ChapterInfo {
                            title: js::text(c.get("title"), 80),
                            paras: count(c.get("paras")),
                            chars: count(c.get("chars")),
                        })
                        .collect(),
                    _ => Vec::new(),
                },
                pos: clean_position(b.get("pos")),
                progress: js::number(b.get("progress")).unwrap_or(0.0).clamp(0.0, 1.0),
                finished: b.get("finished") == Some(&Value::Bool(true)),
            })
            .collect();
    }

    pub fn books(&self) -> &[BookEntry] {
        &self.books
    }

    pub fn book(&self, id: &str) -> Option<&BookEntry> {
        self.books.iter().find(|b| b.id == id)
    }

    /// 这本书用什么语言朗读、分词。
    pub fn speech_lang(&self, book: &BookEntry) -> String {
        if book.lang != "auto" {
            book.lang.clone()
        } else {
            book.guess.clone()
        }
    }

    /// 书架或者书目变了没有（JS 版的 'change' 事件）。取走后清掉。
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// 给界面用的书目：最近读过的排前面。
    pub fn summaries(&self) -> Vec<BookSummary> {
        let key = |b: &BookEntry| {
            if b.read_at != 0.0 {
                b.read_at
            } else {
                b.added_at
            }
        };
        let mut books: Vec<&BookEntry> = self.books.iter().collect();
        books.sort_by(|a, b| {
            key(b)
                .partial_cmp(&key(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        books
            .into_iter()
            .map(|b| BookSummary {
                id: b.id.clone(),
                title: b.title.clone(),
                author: b.author.clone(),
                lang: b.lang.clone(),
                speech_lang: self.speech_lang(b),
                chars: b.chars,
                chapters: b.chapters.clone(),
                pos: b.pos,
                progress: b.progress,
                finished: b.finished,
                read_at: b.read_at,
            })
            .collect()
    }

    // ───────── 导入 ─────────

    /// 从一个 EPUB 文件导入（也可以是「图书」应用解开的文件夹）。读不了的不报错，原因放在返回值里（界面拿去直接显示）。
    pub fn import_file(&mut self, file: &Path) -> AddResult {
        let file_name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match parse_epub_file(file) {
            Ok(parsed) => self.add(&parsed, &file_name),
            Err(err) => import_error(err),
        }
    }

    /// 从 EPUB 文件的内容导入（拖进窗口的文件）。`file_name` 是它的文件名，书里没写书名时用。
    pub fn import_bytes(&mut self, bytes: &[u8], file_name: &str) -> AddResult {
        match parse_epub_bytes(bytes) {
            Ok(parsed) => self.add(&parsed, file_name),
            Err(err) => import_error(err),
        }
    }

    /// 把解析好的书放上书架。`file_name`：书里没写书名时用文件名
    pub fn add(&mut self, parsed: &ParsedBook, file_name: &str) -> AddResult {
        static EPUB_EXT_RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\.[eE][pP][uU][bB]$").expect("ext regex"));
        let chapters: Vec<Chapter> = parsed.chapters.clone();
        let sizes: Vec<i64> = chapters
            .iter()
            .map(|c| c.paras.iter().map(|p| js::len(&plain_text(p)) as i64).sum())
            .collect();
        let chars: i64 = sizes.iter().sum();
        let title = non_empty(js::text(Some(&Value::String(parsed.title.clone())), 200))
            .or_else(|| {
                non_empty(js::text(
                    Some(&Value::String(
                        EPUB_EXT_RE.replace(file_name, "").into_owned(),
                    )),
                    200,
                ))
            })
            .unwrap_or_else(|| tr("未命名的书", "Untitled book").to_string());
        let author = js::text(Some(&Value::String(parsed.author.clone())), 120);
        // 同一本书（书名、作者、字数都一样）不放两遍
        if let Some(same) = self
            .books
            .iter()
            .find(|b| b.title == title && b.author == author && b.chars == chars)
        {
            return AddResult::added(same.id.clone(), true);
        }
        if self.books.len() >= MAX_BOOKS {
            return AddResult::failed(
                "full",
                crate::trf!(
                    "书架放满了（最多 {MAX_BOOKS} 本），先删几本再导入。",
                    "The bookshelf is full (up to {MAX_BOOKS} books). Delete a few before importing."
                ),
            );
        }

        // 抽一些段落出来看看是什么语言
        let all: Vec<&String> = chapters.iter().flat_map(|c| &c.paras).collect();
        let step = (all.len() / 200).max(1);
        let sample: Vec<&str> = all
            .iter()
            .enumerate()
            .filter(|(i, _)| i % step == 0)
            .map(|(_, p)| p.as_str())
            .collect();
        let book = BookEntry {
            id: js::new_id(),
            title,
            author,
            lang: "auto".to_string(),
            guess: guess_book_lang(&sample, &parsed.lang),
            added_at: self.now(),
            read_at: 0.0,
            chars,
            chapters: chapters
                .iter()
                .zip(&sizes)
                .map(|(c, &size)| ChapterInfo {
                    title: c.title.clone(),
                    paras: c.paras.len() as i64,
                    chars: size,
                })
                .collect(),
            pos: Pos::START,
            progress: 0.0,
            finished: false,
        };
        if let Err(err) = self.write_content(&book.id, &chapters) {
            eprintln!("[bookshelf] 保存正文失败：{err}");
            return AddResult::failed("save", crate::trf!("这本书存不下来：{err}", "Couldn't save this book: {err}"));
        }
        let id = book.id.clone();
        self.books.push(book);
        *self.cache_lock() = Some((id.clone(), Arc::new(chapters)));
        self.mark_changed();
        AddResult::added(id, false)
    }

    // ───────── 正文 ─────────

    fn cache_lock(&self) -> std::sync::MutexGuard<'_, Option<(String, Content)>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 一本书的全部正文。读不出来（文件被删了、坏了）返回 None。
    pub fn content(&self, id: &str) -> Option<Content> {
        if let Some((cached, chapters)) = self.cache_lock().as_ref() {
            if cached == id {
                return Some(chapters.clone());
            }
        }
        let book = self.book(id)?;
        let read = || -> Result<Vec<Chapter>, String> {
            let bytes = fs::read(self.content_file(id)).map_err(|e| e.to_string())?;
            // readFileSync(…, 'utf8') 遇到坏的 UTF-8 换成 U+FFFD，不报错
            let raw: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes))
                .map_err(|e| e.to_string())?;
            let empty = Vec::new();
            let list = match raw.get("chapters") {
                Some(Value::Array(list)) => list,
                _ => &empty,
            };
            Ok(list
                .iter()
                .map(|c| Chapter {
                    title: js::text(c.get("title"), 80),
                    paras: match c.get("paras") {
                        Some(Value::Array(paras)) => paras
                            .iter()
                            .filter_map(|p| {
                                p.as_str().filter(|s| !s.is_empty()).map(str::to_string)
                            })
                            .collect(),
                        _ => Vec::new(),
                    },
                    heads: match c.get("heads") {
                        // Number.isInteger
                        Some(Value::Array(heads)) => heads.iter().filter_map(integer).collect(),
                        _ => Vec::new(),
                    },
                })
                .collect())
        };
        match read() {
            Ok(chapters) => {
                let chapters = Arc::new(chapters);
                *self.cache_lock() = Some((id.to_string(), chapters.clone()));
                Some(chapters)
            }
            Err(err) => {
                eprintln!("[bookshelf] 读不出《{}》的正文：{err}", book.title);
                None
            }
        }
    }

    /// 一章的正文（管理窗口翻到哪章取哪章）。
    pub fn chapter(&self, id: &str, index: i64) -> Option<Chapter> {
        let content = self.content(id)?;
        usize::try_from(index)
            .ok()
            .and_then(|i| content.get(i))
            .cloned()
    }

    /// 正文缓存清掉（测试里模拟「下次从盘上读」）
    pub fn clear_cache(&self) {
        *self.cache_lock() = None;
    }

    // ───────── 修改 ─────────

    /// 改书名、朗读语言。没有这本书返回 None。
    pub fn update(&mut self, id: &str, patch: &Value) -> Option<&BookEntry> {
        let index = self.books.iter().position(|b| b.id == id)?;
        let book = &mut self.books[index];
        if let Some(Value::String(_)) = patch.get("title") {
            let title = js::text(patch.get("title"), 200);
            if !title.is_empty() {
                book.title = title;
            }
        }
        if let Some(Value::String(lang)) = patch.get("lang") {
            if is_speech_lang(lang) {
                book.lang = lang.clone();
            }
        }
        self.mark_changed();
        Some(&self.books[index])
    }

    /// 记下读到哪了。阅读的时候每滚过一小段就来记一次，所以只标记「稍后保存」，不发事件（进度由阅读器另外通知界面）。
    /// `progress`：整本书读了多少（0–1）
    pub fn set_position(&mut self, id: &str, pos: Pos, progress: f64, finished: bool) {
        let now = self.now();
        let Some(book) = self.books.iter_mut().find(|b| b.id == id) else {
            return;
        };
        book.pos = Pos {
            ch: pos.ch.clamp(0, i64::from(i32::MAX)),
            para: pos.para.clamp(0, i64::from(i32::MAX)),
            seg: pos.seg.clamp(0, i64::from(i32::MAX)),
        };
        book.progress = if progress.is_nan() {
            0.0
        } else {
            progress.clamp(0.0, 1.0)
        };
        book.finished = finished;
        book.read_at = now;
        self.file.save_soon(3000);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(index) = self.books.iter().position(|b| b.id == id) else {
            return false;
        };
        self.books.remove(index);
        {
            let mut cache = self.cache_lock();
            if cache.as_ref().is_some_and(|(cached, _)| cached == id) {
                *cache = None;
            }
        }
        match fs::remove_file(self.content_file(id)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("[bookshelf] 删除正文失败：{err}"),
        }
        self.mark_changed();
        true
    }

    /// 什么时候该写 books.json 了（没有要写的就是 None）。
    pub fn due(&self) -> Option<Instant> {
        self.file.due()
    }

    /// 到点了就写下去。
    pub fn flush_due(&mut self, now: Instant) {
        if self.file.is_due(now) {
            self.flush();
        }
    }

    /// 有修改就写下去（退出前）。
    pub fn flush(&mut self) {
        self.file.flush(&ShelfData {
            version: 1,
            books: &self.books,
        });
    }

    fn content_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// 先写临时文件再改名，写到一半断电也不会留下半本书。
    fn write_content(&self, id: &str, chapters: &[Chapter]) -> std::io::Result<()> {
        let text = serde_json::to_string(&ContentData {
            version: 1,
            chapters,
        })
        .map_err(std::io::Error::other)?;
        write_atomic(&self.content_file(id), text.as_bytes())
    }

    fn mark_changed(&mut self) {
        self.file.save_soon(400);
        self.changed = true;
    }
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// `Number(x) || 0` 里的 `Number(x)`：NaN 是 None
fn or_zero(n: Option<f64>) -> Option<f64> {
    n.filter(|n| !n.is_nan())
}

/// `Number.isInteger(x)`（放得进 i64 的）
fn integer(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    (n.fract() == 0.0 && n.abs() < 9.2e18).then_some(n as i64)
}

/// 读不了的书：不报错，原因放在返回值里
fn import_error(err: Error) -> AddResult {
    match err {
        Error::Epub(err) => AddResult::failed(err.code, err.message),
        Error::Io(err) if err.kind() == std::io::ErrorKind::NotFound => {
            AddResult::failed("broken", tr("找不到这个文件。", "Can't find this file."))
        }
        Error::Io(err) => {
            eprintln!("[bookshelf] {err}");
            AddResult::failed("broken", tr("这个文件读不了，可能不完整或者已经损坏。", "Can't read this file. It may be incomplete or damaged."))
        }
    }
}

/// `chapter()` 给页面的样子：`{ title, paras, heads }`，没有就是 null
pub fn chapter_value(chapter: Option<Chapter>) -> Value {
    match chapter {
        Some(c) => json!({ "title": c.title, "paras": c.paras, "heads": c.heads }),
        None => Value::Null,
    }
}
