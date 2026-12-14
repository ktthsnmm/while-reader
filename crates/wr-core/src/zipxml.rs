//! 读 EPUB、Excel 表格共用的 ZIP 和 XML 小工具（原 `src/main/epub.js` 里「ZIP」「XML 小工具」两节）。
//!
//! 只读目录，里面的文件用到哪个解压哪个：图片、样式、字体一概不碰（也就不解压），所以几百兆的书也只读用得着的那几块。
//! OPF、NCX、container.xml、Excel 的工作表结构都很简单，用不着完整的 XML 解析器：按标签名找、按属性名取就够了。
//! 标签和属性可能带命名空间前缀（`<opf:item>`、`<dc:title>`），匹配时一律不看前缀。
//!
//! 正则照 JS 的写法：JS 不带 `u` 标志时 `\b`、`\w`、`\d` 只认 ASCII，`/i` 也只是 ASCII 字母不分大小写，
//! 所以这里不用 Rust 正则的 Unicode 版 `\b`、`(?i)`，而是写成 `(?-u:\b)`、`[iI][tT][eE][mM]` 这样。

use crate::i18n::tr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use indexmap::IndexMap;
use regex::Regex;

use crate::book_text::decode_entities;
use crate::epub::{EpubError, Error};
use crate::js;
use crate::speech_text::JS_SPACE;

/// 单个文件解压出来最多这么大：正文一页不会比这更大，防着做了手脚的压缩包
pub const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

fn broken() -> EpubError {
    EpubError::new("broken", tr("这个文件不完整或者已经损坏。", "This file is incomplete or damaged."))
}

fn too_big_entry() -> EpubError {
    EpubError::new("too-big", tr("这本书里有一页大得不正常，读不了。", "A page in this book is abnormally large, so it can't be read."))
}

// ───────────────────────── ZIP ─────────────────────────

/// 一本书（或一个表格）的包：ZIP 压缩包，或者「图书」应用解开存成的文件夹。
pub trait Pack {
    /// 包里所有文件的名字
    fn names(&self) -> Vec<String>;
    /// 取出一个文件。没有这个文件是 None。
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error>;
}

#[derive(Debug, Clone, Copy)]
struct ZipEntry {
    flags: u16,
    method: u16,
    packed: u64,
    size: u64,
    offset: u64,
}

enum Source<'a> {
    Bytes(&'a [u8]),
    File(RefCell<fs::File>),
}

/// 打开的 ZIP 包。只读了目录，里面的文件用到哪个解压哪个（`openZip`）。
pub struct Zip<'a> {
    source: Source<'a>,
    size: u64,
    entries: IndexMap<String, ZipEntry>,
    /// 书里引用文件时大小写偶尔和包里的不一样
    lower: HashMap<String, String>,
}

fn u16_at(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

impl<'a> Zip<'a> {
    /// 直接给内容。
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Zip<'a>, Error> {
        Zip::init(Source::Bytes(bytes), bytes.len() as u64)
    }

    /// 给文件路径。
    pub fn open(path: &Path) -> Result<Zip<'static>, Error> {
        let file = fs::File::open(path)?;
        let size = file.metadata()?.len();
        Zip::init(Source::File(RefCell::new(file)), size)
    }

    fn read_at(&self, offset: u64, length: u64) -> Result<Vec<u8>, Error> {
        if offset.checked_add(length).is_none_or(|end| end > self.size) {
            return Err(broken().into());
        }
        match &self.source {
            Source::Bytes(bytes) => Ok(bytes[offset as usize..(offset + length) as usize].to_vec()),
            Source::File(file) => {
                let mut file = file.borrow_mut();
                file.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0u8; length as usize];
                match file.read_exact(&mut buf) {
                    Ok(()) => Ok(buf),
                    Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Err(broken().into()),
                    Err(err) => Err(err.into()),
                }
            }
        }
    }

    fn init(source: Source<'a>, size: u64) -> Result<Zip<'a>, Error> {
        let mut zip = Zip {
            source,
            size,
            entries: IndexMap::new(),
            lower: HashMap::new(),
        };
        // 文件末尾的「目录结束」记录：后面可能跟着一段注释，所以从后往前找它的标记
        let tail = zip.read_at(size.saturating_sub(22 + 65535), size.min(22 + 65535))?;
        let mut end = None;
        if tail.len() >= 22 {
            for i in (0..=tail.len() - 22).rev() {
                if u32_at(&tail, i) == 0x0605_4b50 {
                    end = Some(i);
                    break;
                }
            }
        }
        let Some(end) = end else {
            return Err(
                EpubError::new("not-epub", tr("这不是 EPUB 电子书（它不是一个 ZIP 包）。", "This isn't an EPUB book (it isn't a ZIP package).")).into(),
            );
        };
        let count = u16_at(&tail, end + 10);
        let dir_size = u32_at(&tail, end + 12);
        let dir_offset = u32_at(&tail, end + 16);
        if count == 0xffff || dir_offset == 0xffff_ffff {
            return Err(
                EpubError::new("too-big", tr("这个文件太大了（超过 4 GB 的压缩包读不了）。", "This file is too large (archives over 4 GB can't be read).")).into(),
            );
        }

        let dir = zip.read_at(u64::from(dir_offset), u64::from(dir_size))?;
        let mut at = 0usize;
        let mut n = 0;
        while n < count && at + 46 <= dir.len() {
            if u32_at(&dir, at) != 0x0201_4b50 {
                break;
            }
            let name_length = usize::from(u16_at(&dir, at + 28));
            let name_end = (at + 46 + name_length).min(dir.len());
            let name = String::from_utf8_lossy(&dir[at + 46..name_end]).into_owned();
            zip.entries.insert(
                name,
                ZipEntry {
                    flags: u16_at(&dir, at + 8),
                    method: u16_at(&dir, at + 10),
                    packed: u64::from(u32_at(&dir, at + 20)),
                    size: u64::from(u32_at(&dir, at + 24)),
                    offset: u64::from(u32_at(&dir, at + 42)),
                },
            );
            at += 46
                + name_length
                + usize::from(u16_at(&dir, at + 30))
                + usize::from(u16_at(&dir, at + 32));
            n += 1;
        }
        zip.lower = zip
            .entries
            .keys()
            .map(|name| (name.to_lowercase(), name.clone()))
            .collect();
        Ok(zip)
    }

    fn entry(&self, name: &str) -> Option<ZipEntry> {
        self.entries
            .get(name)
            .or_else(|| {
                self.lower
                    .get(&name.to_lowercase())
                    .and_then(|n| self.entries.get(n))
            })
            .copied()
    }
}

impl Pack for Zip<'_> {
    fn names(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(entry) = self.entry(name) else {
            return Ok(None);
        };
        if entry.flags & 1 != 0 {
            return Err(EpubError::new("drm", tr("这本书是加密的，读不出正文。", "This book is encrypted, so its text can't be read.")).into());
        }
        if entry.size > MAX_ENTRY_BYTES || entry.packed > MAX_ENTRY_BYTES {
            return Err(too_big_entry().into());
        }
        let head = self.read_at(entry.offset, 30)?;
        if u32_at(&head, 0) != 0x0403_4b50 {
            return Err(broken().into());
        }
        let start = entry.offset + 30 + u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
        let data = self.read_at(start, entry.packed)?;
        if entry.method == 0 {
            return Ok(Some(data));
        }
        if entry.method != 8 {
            return Err(EpubError::new("broken", tr("这本书用了不认识的压缩方式，读不了。", "This book uses a compression method that isn't supported.")).into());
        }
        match miniz_oxide::inflate::decompress_to_vec_with_limit(&data, MAX_ENTRY_BYTES as usize) {
            Ok(out) => Ok(Some(out)),
            Err(_) => Err(broken().into()),
        }
    }
}

/// 「图书」应用会把 EPUB 解开存成一个同名的文件夹：这种也认。
pub struct Folder {
    dir: PathBuf,
    names: Vec<String>,
    lower: HashMap<String, String>,
}

impl Folder {
    pub fn open(dir: &Path) -> Result<Folder, Error> {
        fn walk(dir: &Path, sub: &str, names: &mut Vec<String>) -> io::Result<()> {
            for entry in fs::read_dir(dir.join(sub))? {
                let entry = entry?;
                let file_name = entry.file_name().to_string_lossy().into_owned();
                let name = if sub.is_empty() {
                    file_name
                } else {
                    format!("{sub}/{file_name}")
                };
                // 和 readdir 的 withFileTypes 一样：不跟着符号链接走
                if entry.file_type()?.is_dir() {
                    walk(dir, &name, names)?;
                } else {
                    names.push(name);
                }
            }
            Ok(())
        }
        let mut names = Vec::new();
        walk(dir, "", &mut names)?;
        let lower = names
            .iter()
            .map(|name| (name.to_lowercase(), name.clone()))
            .collect();
        Ok(Folder {
            dir: dir.to_path_buf(),
            names,
            lower,
        })
    }
}

impl Pack for Folder {
    fn names(&self) -> Vec<String> {
        self.names.clone()
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let found = if self.names.iter().any(|n| n == name) {
            Some(name)
        } else {
            self.lower.get(&name.to_lowercase()).map(String::as_str)
        };
        let Some(found) = found else { return Ok(None) };
        let file = self.dir.join(found);
        if fs::metadata(&file)?.len() > MAX_ENTRY_BYTES {
            return Err(too_big_entry().into());
        }
        Ok(Some(fs::read(&file)?))
    }
}

// ───────────────────────── XML 小工具 ─────────────────────────

const ATTRS: &str = r#"((?:[^>"']|"[^"]*"|'[^']*')*)"#;
/// 命名空间前缀：`(?:[\w.-]+:)?`
const PREFIX: &str = r"(?:[A-Za-z0-9_.\-]+:)?";

/// 不分大小写地匹配一个标签名 / 属性名（JS 的 `/i`：只有 ASCII 字母不分大小写）。
pub(crate) fn ci(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_lowercase());
            out.push(c.to_ascii_uppercase());
            out.push(']');
        } else {
            out.push_str(&regex::escape(&c.to_string()));
        }
    }
    out
}

/// 按名字拼出来的正则：同一个名字只编译一次
fn cached(key: String, build: impl FnOnce() -> String) -> Regex {
    static CACHE: LazyLock<Mutex<HashMap<String, Regex>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(key)
        .or_insert_with(|| Regex::new(&build()).expect("xml regex"))
        .clone()
}

/// 把一个 XML 文件的字节按它声明的编码解成文字。
pub fn decode_xml(buf: &[u8]) -> String {
    static DECLARED_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"[eE][nN][cC][oO][dD][iI][nN][gG][\t\n\x0B\x0C\r \x{A0}]*=[\t\n\x0B\x0C\r \x{A0}]*["']([A-Za-z0-9_.\-]+)["']"#)
            .expect("encoding regex")
    });
    let mut encoding = String::from("utf-8");
    if buf.starts_with(&[0xff, 0xfe]) {
        encoding = "utf-16le".into();
    } else if buf.starts_with(&[0xfe, 0xff]) {
        encoding = "utf-16be".into();
    } else {
        // buf.subarray(0, 200).toString('latin1')
        let head: String = buf.iter().take(200).map(|&b| char::from(b)).collect();
        if let Some(m) = DECLARED_RE.captures(&head) {
            encoding = m[1].to_lowercase();
        }
    }
    // new TextDecoder(encoding)：不认识的编码（还有 'replacement'）会抛错，那就当 UTF-8
    let decoder = encoding_rs::Encoding::for_label(encoding.as_bytes())
        .filter(|e| *e != encoding_rs::REPLACEMENT)
        .unwrap_or(encoding_rs::UTF_8);
    // TextDecoder 默认会去掉和它自己的编码相符的字节序标记
    let (text, _) = decoder.decode_with_bom_removal(buf);
    let text = text.into_owned();
    match text.strip_prefix('\u{FEFF}') {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// 去掉 XML 注释
pub fn strip_comments(xml: &str) -> String {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("comment regex"));
    RE.replace_all(xml, "").into_owned()
}

/// 所有名叫 name 的标签的属性部分。
pub fn tags(xml: &str, name: &str) -> Vec<String> {
    let re = cached(format!("tags:{name}"), || {
        format!(r"<{PREFIX}{}(?-u:\b){ATTRS}>", ci(name))
    });
    re.captures_iter(xml).map(|m| m[1].to_string()).collect()
}

/// 一个属性的值（实体换回字符、两头的空白去掉）。没有这个属性就是空串。
pub fn attr(attrs: Option<&str>, name: &str) -> String {
    let re = cached(format!("attr:{name}"), || {
        format!(
            r#"(?:^|[{JS_SPACE}]){PREFIX}{}[{JS_SPACE}]*=[{JS_SPACE}]*(?:"([^"]*)"|'([^']*)')"#,
            ci(name)
        )
    });
    match re.captures(attrs.unwrap_or("")) {
        Some(m) => {
            let value = m.get(1).or_else(|| m.get(2)).map_or("", |v| v.as_str());
            js::trim(&decode_entities(value)).to_string()
        }
        None => String::new(),
    }
}

/// 一段带标签的内容里的文字。
pub fn inner_text(fragment: &str) -> String {
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("tag regex"));
    let text = decode_entities(&TAG_RE.replace_all(fragment, ""));
    js::trim(&js::collapse_spaces(&text)).to_string()
}

/// 第一个名叫 name 的元素里的文字。
pub fn element_text(xml: &str, name: &str) -> String {
    let re = cached(format!("element:{name}"), || {
        let n = ci(name);
        format!(r"<{PREFIX}{n}(?-u:\b){ATTRS}>((?s:.)*?)</{PREFIX}{n}[{JS_SPACE}]*>")
    });
    match re.captures(xml) {
        Some(m) => inner_text(&m[2]),
        None => String::new(),
    }
}

/// 包里的一个位置：文件，和 # 后面的锚点
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Href {
    pub file: String,
    pub fragment: String,
}

/// 包里的相对路径：href 是相对 from 所在目录写的，可能带 #锚点、带 %20 这样的转义。
pub fn resolve_href(href: &str, from_dir: &str) -> Href {
    let mut parts = href.split('#');
    let file = parts.next().unwrap_or("");
    let fragment = parts.next().unwrap_or("").to_string();
    // 转义写坏了：原样用
    let decoded = decode_uri_component(file).unwrap_or_else(|| file.to_string());
    let joined = posix_normalize(&posix_join(&[
        if from_dir == "." { "" } else { from_dir },
        &decoded,
    ]));
    let mut rest = joined.as_str();
    while let Some(r) = rest.strip_prefix("../") {
        rest = r;
    }
    Href {
        file: rest.to_string(),
        fragment,
    }
}

// ───────────────────────── JS 的路径和网址函数 ─────────────────────────

/// `decodeURIComponent(s)`：转义写坏了（不是 %XX、不是合法的 UTF-8）返回 None（JS 里是抛 URIError）。
pub fn decode_uri_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    // bytes[i] 是 '%'：取它后面的两位十六进制数
    let hex = |i: usize| -> Option<u8> {
        let pair = bytes.get(i + 1..i + 3)?;
        if !pair.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()
    };
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            // 原样留着的部分：一次拷一整个字符
            let len = s[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&s[i..i + len]);
            i += len;
            continue;
        }
        let first = hex(i)?;
        i += 3;
        let extra = match first {
            0x00..=0x7f => 0,
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf7 => 3,
            _ => return None,
        };
        let mut seq = vec![first];
        for _ in 0..extra {
            if bytes.get(i) != Some(&b'%') {
                return None;
            }
            let b = hex(i)?;
            if b & 0xc0 != 0x80 {
                return None;
            }
            seq.push(b);
            i += 3;
        }
        // 过长的写法、代理区的码位都不算合法（和 JS 一样）
        out.push_str(std::str::from_utf8(&seq).ok()?);
    }
    Some(out)
}

/// `path.posix.join(...parts)`
pub fn posix_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        return ".".into();
    }
    posix_normalize(&joined)
}

/// `path.posix.normalize(p)`
pub fn posix_normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|last| *last != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    let mut result = out.join("/");
    if result.is_empty() {
        if absolute {
            return "/".into();
        }
        return if trailing { "./".into() } else { ".".into() };
    }
    if trailing {
        result.push('/');
    }
    if absolute {
        format!("/{result}")
    } else {
        result
    }
}

/// `path.posix.dirname(p)`
pub fn posix_dirname(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.is_empty() {
        return ".".into();
    }
    let has_root = bytes[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => if has_root { "/" } else { "." }.into(),
        Some(1) if has_root => "//".into(),
        Some(end) => path[..end].to_string(),
    }
}

/// `path.posix.basename(p)`
pub fn posix_basename(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut start = 0;
    let mut end = None;
    let mut matched_slash = true;
    for i in (0..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                start = i + 1;
                break;
            }
        } else if end.is_none() {
            matched_slash = false;
            end = Some(i + 1);
        }
    }
    match end {
        None => String::new(),
        Some(end) => path[start..end].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_like_node() {
        assert_eq!(posix_join(&["", "a.xhtml"]), "a.xhtml");
        assert_eq!(posix_join(&["OEBPS", "../x/./y.html"]), "x/y.html");
        assert_eq!(posix_join(&["", ""]), ".");
        assert_eq!(posix_normalize("../../a"), "../../a");
        assert_eq!(posix_normalize("a/"), "a/");
        assert_eq!(posix_normalize("/../a"), "/a");
        assert_eq!(posix_dirname("OEBPS/content.opf"), "OEBPS");
        assert_eq!(posix_dirname("content.opf"), ".");
        assert_eq!(posix_dirname("/a"), "/");
        assert_eq!(posix_dirname("a/b/"), "a");
        assert_eq!(posix_basename("xl/workbook.xml"), "workbook.xml");
        assert_eq!(posix_basename("a/b/"), "b");
        assert_eq!(
            resolve_href("../../t%20x.html#p1", "OEBPS").file,
            "t x.html"
        );
        assert_eq!(resolve_href("a#b#c", ".").fragment, "b");
        assert_eq!(resolve_href("%E4%B8%AD", ".").file, "中");
        // 转义写坏了：原样
        assert_eq!(resolve_href("50%.html", ".").file, "50%.html");
        assert_eq!(decode_uri_component("%ED%A0%80"), None);
        assert_eq!(decode_uri_component("%C0%80"), None);
        assert_eq!(decode_uri_component("%2F%41"), Some("/A".into()));
    }

    #[test]
    fn xml_helpers() {
        let opf = r#"<opf:item id="a" href='x.html' media-type="application/xhtml+xml"/><item
            ID="b" href="y&amp;z.html"><itemref idref="a"/>"#;
        let items = tags(opf, "item");
        assert_eq!(items.len(), 2);
        assert_eq!(attr(Some(&items[0]), "href"), "x.html");
        assert_eq!(attr(Some(&items[1]), "id"), "b");
        assert_eq!(attr(Some(&items[1]), "href"), "y&z.html");
        assert_eq!(attr(None, "href"), "");
        assert_eq!(
            element_text("<dc:Title>  一 <b>二</b>\n三 </dc:title>", "title"),
            "一 二 三"
        );
        assert_eq!(decode_xml(b"\xEF\xBB\xBF<a/>"), "<a/>");
        assert_eq!(decode_xml(&[0xff, 0xfe, b'a', 0]), "a");
        assert_eq!(
            decode_xml(b"<?xml version='1.0' encoding='nonsense'?>x"),
            "<?xml version='1.0' encoding='nonsense'?>x"
        );
    }
}
