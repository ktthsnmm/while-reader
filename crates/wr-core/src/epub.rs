//! 读 EPUB 电子书：把正文一章一章、一段一段地取出来（原 `src/main/epub.js`；ZIP、XML 小工具在 `zipxml.rs`）。
//!
//! EPUB 是一个 ZIP 包：META-INF/container.xml 指向一个 .opf 文件，里面列着书名、所有文件（manifest）和阅读顺序（spine）；
//! 正文是一页页的 XHTML；目录在 nav 文档（EPUB 3）或者 .ncx 文件（EPUB 2）里。
//! 这里只取文字，图片、样式、字体一概不碰（也就不解压），所以几百兆的书也只读用得着的那几块。

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::Serialize;

use crate::book_text::{html_to_blocks, plain_text, Block};
use crate::js;
use crate::speech_text::JS_SPACE;
use crate::zipxml::{
    attr, decode_xml, element_text, inner_text, posix_dirname, resolve_href, strip_comments, tags,
    Folder, Pack, Zip,
};

/// 整本书最多这么多字
const MAX_BOOK_CHARS: usize = 20_000_000;
const MAX_CHAPTERS: usize = 5000;

/// 读不了的书。code：'not-epub' 不是 EPUB、'broken' 文件坏了、'drm' 有版权保护、'no-text' 里面没有文字、'too-big' 太大
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubError {
    pub code: &'static str,
    pub message: String,
}

impl EpubError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        EpubError {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for EpubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for EpubError {}

/// 读书时出的错：读不了的书（JS 的 EpubError），或者读文件本身出错（JS 里 fs 抛出来的那种，带 err.code）。
#[derive(Debug)]
pub enum Error {
    Epub(EpubError),
    Io(io::Error),
}

impl From<EpubError> for Error {
    fn from(err: EpubError) -> Self {
        Error::Epub(err)
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Epub(err) => err.fmt(f),
            Error::Io(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// 是 EpubError 的话，它的 code
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Error::Epub(err) => Some(err.code),
            Error::Io(_) => None,
        }
    }
}

/// 一章：paras 是一段段正文（日语书的注音留在里面，见 book_text.rs）；heads 是其中哪几段是标题。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Chapter {
    pub title: String,
    pub paras: Vec<String>,
    pub heads: Vec<i64>,
}

/// 读出来的一本书
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ParsedBook {
    pub title: String,
    pub author: String,
    pub lang: String,
    pub chapters: Vec<Chapter>,
}

// ───────────────────────── 目录 ─────────────────────────

const ATTRS: &str = r#"((?:[^>"']|"[^"]*"|'[^']*')*)"#;

#[derive(Debug, Clone)]
struct TocEntry {
    file: String,
    fragment: String,
    title: String,
}

/// EPUB 3 的 nav 文档：<nav epub:type="toc"> 里的一串链接。
fn read_nav(xhtml: &str, dir: &str) -> Vec<TocEntry> {
    static NAV_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"<[nN][aA][vV](?-u:\b){ATTRS}>((?s:.)*?)</[nN][aA][vV][{JS_SPACE}]*>"
        ))
        .expect("nav regex")
    });
    static TOC_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?-u:\b)toc(?-u:\b)").expect("toc regex"));
    static A_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"<[aA](?-u:\b){ATTRS}>((?s:.)*?)</[aA][{JS_SPACE}]*>"
        ))
        .expect("a regex")
    });
    static RT_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"<[rR][tT](?-u:\b)(?s:.)*?</[rR][tT][{JS_SPACE}]*>"
        ))
        .expect("rt regex")
    });
    let navs: Vec<regex::Captures> = NAV_RE.captures_iter(xhtml).collect();
    let toc = navs
        .iter()
        .find(|m| TOC_RE.is_match(&attr(Some(&m[1]), "type")))
        .or_else(|| navs.first());
    let Some(toc) = toc else { return Vec::new() };
    A_RE.captures_iter(&toc[2])
        .map(|m| {
            let href = resolve_href(&attr(Some(&m[1]), "href"), dir);
            TocEntry {
                file: href.file,
                fragment: href.fragment,
                title: inner_text(&RT_RE.replace_all(&m[2], "")),
            }
        })
        .filter(|entry| !entry.file.is_empty() && !entry.title.is_empty())
        .collect()
}

/// EPUB 2 的 NCX：<navPoint> 里一个 <text> 配一个 <content src>。
fn read_ncx(xml: &str, dir: &str) -> Vec<TocEntry> {
    const P: &str = r"(?:[A-Za-z0-9_.\-]+:)?";
    static MAP_RE: LazyLock<Regex> = LazyLock::new(|| {
        let name = crate::zipxml::ci("navMap");
        Regex::new(&format!(
            r"<{P}{name}(?-u:\b)(?s:.)*</{P}{name}[{JS_SPACE}]*>"
        ))
        .expect("navMap regex")
    });
    static ITEM_RE: LazyLock<Regex> = LazyLock::new(|| {
        let text = crate::zipxml::ci("text");
        let content = crate::zipxml::ci("content");
        Regex::new(&format!(
            r"<{P}{text}(?-u:\b)[^>]*>((?s:.)*?)</{P}{text}[{JS_SPACE}]*>|<{P}{content}(?-u:\b){ATTRS}>"
        ))
        .expect("ncx regex")
    });
    let map = MAP_RE.find(xml).map_or("", |m| m.as_str());
    let mut entries = Vec::new();
    let mut title: Option<String> = None;
    for m in ITEM_RE.captures_iter(map) {
        if let Some(text) = m.get(1) {
            title = Some(inner_text(text.as_str()));
        } else if let Some(t) = title.take() {
            let src = attr(m.get(2).map(|a| a.as_str()), "src");
            if !src.is_empty() && !t.is_empty() {
                let href = resolve_href(&src, dir);
                entries.push(TocEntry {
                    file: href.file,
                    fragment: href.fragment,
                    title: t,
                });
            }
        }
    }
    entries
}

// ───────────────────────── 整本书 ─────────────────────────

/// `[...text]` 超过 max 个字就截短，末尾加省略号
fn clip(text: &str, max: usize) -> String {
    if js::char_count(text) > max {
        format!("{}…", js::char_slice(text, max - 1))
    } else {
        text.to_string()
    }
}

/// 清单里的一项
struct Item {
    file: String,
    kind: String,
    props: String,
}

/// 读一本 EPUB 文件（也可以是「图书」应用解开的文件夹）。
pub fn parse_epub_file(path: &Path) -> Result<ParsedBook, Error> {
    if fs::metadata(path)?.is_dir() {
        parse_pack(&Folder::open(path)?)
    } else {
        parse_pack(&Zip::open(path)?)
    }
}

/// 读一本 EPUB（直接给文件内容）。
pub fn parse_epub_bytes(bytes: &[u8]) -> Result<ParsedBook, Error> {
    parse_pack(&Zip::from_bytes(bytes)?)
}

fn parse_pack(pack: &dyn Pack) -> Result<ParsedBook, Error> {
    let xml = |name: &str| -> Result<Option<String>, Error> {
        Ok(pack.read(name)?.map(|buf| decode_xml(&buf)))
    };
    let not_epub = |message: &str| -> Error { EpubError::new("not-epub", message).into() };

    let container = xml("META-INF/container.xml")?;
    let opf_path = match &container {
        Some(container) => attr(
            tags(container, "rootfile").first().map(String::as_str),
            "full-path",
        ),
        None => String::new(),
    };
    let opf_raw = if opf_path.is_empty() {
        None
    } else {
        xml(&opf_path)?
    };
    let Some(opf_raw) = opf_raw.filter(|s| !s.is_empty()) else {
        return Err(not_epub(tr("这不是 EPUB 电子书，或者它的结构不完整。", "This isn't an EPUB book, or its structure is incomplete.")));
    };
    let opf = strip_comments(&opf_raw);
    let opf_dir = posix_dirname(&opf_path);

    // 文件清单：id → 文件
    let mut items: IndexMap<String, Item> = IndexMap::new();
    for item in tags(&opf, "item") {
        let id = attr(Some(&item), "id");
        let href = attr(Some(&item), "href");
        if !id.is_empty() && !href.is_empty() {
            items.insert(
                id,
                Item {
                    file: resolve_href(&href, &opf_dir).file,
                    kind: attr(Some(&item), "media-type"),
                    props: attr(Some(&item), "properties"),
                },
            );
        }
    }
    // 阅读顺序（清单里的第几项）
    let spine: Vec<usize> = tags(&opf, "itemref")
        .iter()
        .filter(|r| attr(Some(r), "linear").to_lowercase() != "no")
        .filter_map(|r| items.get_index_of(&attr(Some(r), "idref")))
        .filter(|&i| !items[i].kind.starts_with("image/"))
        .collect();
    if spine.is_empty() {
        return Err(not_epub(tr("这本书里没有列出正文。", "This book doesn't list any text.")));
    }

    // 版权保护：正文被加密了的读不了（只加密了字体的不碍事）
    if let Some(encryption) = xml("META-INF/encryption.xml")?.filter(|s| !s.is_empty()) {
        let locked: HashSet<String> = tags(&strip_comments(&encryption), "CipherReference")
            .iter()
            .map(|r| resolve_href(&attr(Some(r), "URI"), ".").file)
            .collect();
        if spine.iter().any(|&i| locked.contains(&items[i].file)) {
            return Err(EpubError::new("drm", tr("这本书有版权保护（DRM），读不出正文。", "This book is copy-protected (DRM), so its text can't be read.")).into());
        }
    }

    // 目录：先看 EPUB 3 的 nav，没有再看 EPUB 2 的 NCX
    static NAV_PROP_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?-u:\b)nav(?-u:\b)").expect("nav prop"));
    let nav_item = items
        .values()
        .position(|item| NAV_PROP_RE.is_match(&item.props));
    let spine_toc = attr(tags(&opf, "spine").first().map(String::as_str), "toc");
    let ncx_item = items.get_index_of(&spine_toc).or_else(|| {
        items
            .values()
            .position(|item| item.kind == "application/x-dtbncx+xml")
    });
    let mut toc = Vec::new();
    if let Some(nav) = nav_item {
        let file = &items[nav].file;
        toc = read_nav(
            &strip_comments(&xml(file)?.unwrap_or_default()),
            &posix_dirname(file),
        );
    }
    if toc.is_empty() {
        if let Some(ncx) = ncx_item {
            let file = &items[ncx].file;
            toc = read_ncx(
                &strip_comments(&xml(file)?.unwrap_or_default()),
                &posix_dirname(file),
            );
        }
    }
    // 文件 → 目录里指向它的条目（按出现顺序）
    let mut toc_by_file: HashMap<&str, Vec<&TocEntry>> = HashMap::new();
    for entry in &toc {
        toc_by_file
            .entry(entry.file.as_str())
            .or_default()
            .push(entry);
    }
    let has_toc = spine
        .iter()
        .any(|&i| toc_by_file.contains_key(items[i].file.as_str()));

    // 一页页读正文，按目录分章。目录里没提到的那些页（一章被拆成了好几个文件）并进前一章
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut current: Option<usize> = None;
    let mut chars = 0usize;
    let open = |chapters: &mut Vec<Chapter>, current: &mut Option<usize>, title: Option<&str>| {
        chapters.push(Chapter {
            title: title.unwrap_or("").to_string(),
            ..Chapter::default()
        });
        *current = Some(chapters.len() - 1);
    };
    for &index in &spine {
        // 目录页自己不算正文
        if Some(index) == nav_item {
            continue;
        }
        let file = &items[index].file;
        let Some(html) = xml(file)?.filter(|s| !s.is_empty()) else {
            continue;
        };
        let entries: &[&TocEntry] = toc_by_file.get(file.as_str()).map_or(&[], Vec::as_slice);
        let anchors: HashSet<String> = entries
            .iter()
            .map(|e| e.fragment.clone())
            .filter(|f| !f.is_empty())
            .collect();
        let whole = entries.iter().find(|e| e.fragment.is_empty());
        if whole.is_some() || current.is_none() || !has_toc {
            open(&mut chapters, &mut current, whole.map(|e| e.title.as_str()));
        }
        for block in html_to_blocks(&html, Some(&anchors)) {
            let cur = current.expect("有一章开着");
            match block {
                Block::Anchor { anchor } => {
                    let title = entries
                        .iter()
                        .find(|e| e.fragment == anchor)
                        .map(|e| e.title.as_str());
                    // 这一章还一个字都没有：标题直接用上；否则从这里另起一章
                    if chapters[cur].paras.is_empty() && chapters[cur].title.is_empty() {
                        chapters[cur].title = title.unwrap_or("").to_string();
                    } else {
                        open(&mut chapters, &mut current, title);
                    }
                }
                Block::Text { text, head } => {
                    chars += js::len(&text);
                    let chapter = &mut chapters[cur];
                    chapter.paras.push(text);
                    if head {
                        chapter.heads.push(chapter.paras.len() as i64 - 1);
                    }
                    if chars > MAX_BOOK_CHARS {
                        return Err(EpubError::new("too-big", tr("这本书太长了，读不了。", "This book is too long to read.")).into());
                    }
                }
            }
        }
    }

    let mut filled: Vec<Chapter> = chapters
        .into_iter()
        .filter(|c| !c.paras.is_empty())
        .take(MAX_CHAPTERS)
        .collect();
    if !filled
        .iter()
        .any(|c| c.paras.iter().any(|p| !plain_text(p).is_empty()))
    {
        return Err(EpubError::new(
            "no-text",
            tr(
                "这本书里没有文字（可能是漫画、图册或扫描版），没法变成弹幕。",
                "This book has no text (it may be a comic, an image book or a scan), so it can't become floating words.",
            ),
        )
        .into());
    }
    let squash = |text: &str| -> String {
        plain_text(text)
            .chars()
            .filter(|&c| !js::is_space(c))
            .collect()
    };
    let count = filled.len();
    for (i, chapter) in filled.iter_mut().enumerate() {
        // 没有名字的章：用它开头的标题；没有标题的话，目录前面的那些页（封面、扉页）叫「开头」，其余的编号
        if chapter.title.is_empty() {
            chapter.title = match chapter.heads.first() {
                Some(&head) => plain_text(&chapter.paras[head as usize]),
                None if count == 1 => tr("正文", "Text").to_string(),
                None if has_toc && i == 0 => tr("开头", "Beginning").to_string(),
                None => crate::trf!("第 {} 节", "Section {}", i + 1),
            };
        }
        chapter.title = clip(&chapter.title, 80);
        // 有的书章名不是用标题标签写的：开头那一段就是章名的话，也当标题
        if !chapter.heads.contains(&0) && squash(&chapter.paras[0]) == squash(&chapter.title) {
            chapter.heads.insert(0, 0);
        }
    }

    static METADATA_RE: LazyLock<Regex> = LazyLock::new(|| {
        const P: &str = r"(?:[A-Za-z0-9_.\-]+:)?";
        let name = crate::zipxml::ci("metadata");
        Regex::new(&format!(
            r"<{P}{name}(?-u:\b)(?s:.)*?</{P}{name}[{JS_SPACE}]*>"
        ))
        .expect("metadata regex")
    });
    let metadata = METADATA_RE.find(&opf).map_or(opf.as_str(), |m| m.as_str());
    Ok(ParsedBook {
        title: clip(&element_text(metadata, "title"), 200),
        author: clip(&element_text(metadata, "creator"), 120),
        lang: element_text(metadata, "language"),
        chapters: filled,
    })
}
