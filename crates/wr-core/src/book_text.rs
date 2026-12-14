//! 原 `src/shared/book-text.js`（`layoutPieces` 只有页面用，没有移植）。
//!
//! 读书（Beta）用到的文字处理，纯逻辑：
//!   EPUB 里的一页 XHTML → 一段一段的正文；
//!   一段正文 → 一句一句、长短合适的小段（弹幕就是一小段一小段地滚）；
//!   一小段 → 一个个词（用来做「分词留空」「词首加粗」）。
//!
//! 注音（日语书里标在汉字上面的振假名）：正文里用三个私用区的字符把「底字 + 读音」包起来——〈开〉底字〈隔〉读音〈闭〉。
//! 这样一段正文仍然是一个普通的字符串，存盘、切分都方便；要显示、要朗读、要数字数的时候再拆开
//! （`plain_text` 只留底字，`spoken_text` 换成读音，页面的 layoutPieces 给出带注音的排版）。
//!
//! 分词：JS 版用系统的 `Intl.Segmenter`（ICU4C），这里用 ICU4X 的分词器（只带中日文词典）。
//! ICU4X 的词典分词是「最长匹配」，ICU4C 是按词频算最优切法，所以中日文偶尔切得不一样（「来看｜看到｜底」对「来｜看看｜到底」）。

use std::collections::HashSet;
use std::sync::OnceLock;

use icu_provider::prelude::*;
use icu_segmenter::options::WordBreakOptions;
use icu_segmenter::provider::{
    Baked, SegmenterBreakGraphemeClusterV1, SegmenterBreakWordOverrideV1, SegmenterBreakWordV1,
    SegmenterDictionaryAutoV2, SegmenterDictionaryExtendedV2,
};
use icu_segmenter::WordSegmenter;
use regex::Regex;
use serde::Serialize;

use crate::js;
use crate::speech_text::{detect_language, JS_SPACE};

// 码位都用转义来写，源码里不出现看不见的字符
const RUBY_OPEN: char = '\u{E000}';
const RUBY_SEP: char = '\u{E001}';
const RUBY_CLOSE: char = '\u{E002}';

fn is_ruby_mark(c: char) -> bool {
    matches!(c, RUBY_OPEN | RUBY_SEP | RUBY_CLOSE)
}

fn ruby_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\x{E000}([^\x{E000}\x{E001}\x{E002}]*)\x{E001}([^\x{E000}\x{E001}\x{E002}]*)\x{E002}",
        )
        .expect("RUBY_RE")
    })
}

// 占一个字宽的字符：中日韩文字、假名、全角标点
fn in_wide_range(c: char) -> bool {
    matches!(
        c,
        '\u{1100}'..='\u{11FF}'
            | '\u{2E80}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
    )
}

/// 正文里用不着、留着只会捣乱的字符：软连字符、零宽字符、字节序标记
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}'
    )
}

/// JS 的 `isWide(ch)`：`ch.length > 1 || WIDE_RE.test(ch)`。参数可能是一个字，也可能是一组注音的底字（好几个字）。
fn is_wide(s: &str) -> bool {
    js::len(s) > 1 || s.chars().any(in_wide_range)
}

fn char_width(c: char) -> f64 {
    if c.len_utf16() > 1 || in_wide_range(c) {
        1.0
    } else {
        0.5
    }
}

/// `/\s/.test(s)`：里面有没有空白
fn has_space(s: &str) -> bool {
    s.chars().any(js::is_space)
}

// ───────────────────────── 注音 ─────────────────────────

/// 给一段底字标上读音。没有读音就是底字自己。
pub fn ruby(base: &str, reading: &str) -> String {
    if !base.is_empty() && !reading.is_empty() {
        format!("{RUBY_OPEN}{base}{RUBY_SEP}{reading}{RUBY_CLOSE}")
    } else {
        base.to_string()
    }
}

/// 看得见的正文：只留底字，读音去掉。
pub fn plain_text(marked: &str) -> String {
    ruby_re()
        .replace_all(marked, "$1")
        .chars()
        .filter(|&c| !is_ruby_mark(c))
        .collect()
}

/// 读出来的正文：标了读音的地方按读音读（作者特意标的，比语音自己猜的准）。
pub fn spoken_text(marked: &str) -> String {
    ruby_re()
        .replace_all(marked, "$2")
        .chars()
        .filter(|&c| !is_ruby_mark(c))
        .collect()
}

/// 一段正文有多宽，按全角字算：一个汉字、假名算 1，一个字母、数字、半角标点算 0.5。
pub fn text_width(marked: &str) -> f64 {
    plain_text(marked).chars().map(char_width).sum()
}

/// 不能再分的小单位：一个字符，或者一组注音（底字和读音不能拆开）。t：原样（带标记）；p：看得见的字；w：宽度
#[derive(Debug, Clone)]
struct Unit {
    t: String,
    p: String,
    w: f64,
}

/// 把一段正文拆成不能再分的小单位。
fn to_units(marked: &str) -> Vec<Unit> {
    let chars: Vec<char> = marked.chars().collect();
    let mut units = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == RUBY_OPEN {
            let find = |mark: char| {
                chars[i + 1..]
                    .iter()
                    .position(|&c| c == mark)
                    .map(|p| p + i + 1)
            };
            if let (Some(sep), Some(close)) = (find(RUBY_SEP), find(RUBY_CLOSE)) {
                if close > sep {
                    let base: String = chars[i + 1..sep].iter().collect();
                    let reading: String = chars[sep + 1..close].iter().collect();
                    if !base.is_empty() {
                        units.push(Unit {
                            t: ruby(&base, &reading),
                            w: text_width(&base),
                            p: base,
                        });
                    }
                    i = close;
                }
            }
            i += 1;
            continue;
        }
        // 落单的标记：丢掉
        if ch == RUBY_SEP || ch == RUBY_CLOSE {
            i += 1;
            continue;
        }
        units.push(Unit {
            t: ch.to_string(),
            p: ch.to_string(),
            w: char_width(ch),
        });
        i += 1;
    }
    units
}

fn join_units(units: &[Unit]) -> String {
    units.iter().map(|u| u.t.as_str()).collect()
}

fn units_width(units: &[Unit]) -> f64 {
    units.iter().map(|u| u.w).sum()
}

// ───────────────────────── XHTML → 段落 ─────────────────────────

/// 拉丁一区的命名字符（&eacute; 之类），按码位顺序从 160 排到 255
const LATIN1_NAMES: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest \
Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig \
agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";

const ENTITY_CODES: &[(&str, u32)] = &[
    ("amp", 38),
    ("lt", 60),
    ("gt", 62),
    ("quot", 34),
    ("apos", 39),
    ("OElig", 0x152),
    ("oelig", 0x153),
    ("Scaron", 0x160),
    ("scaron", 0x161),
    ("Yuml", 0x178),
    ("ensp", 0x2002),
    ("emsp", 0x2003),
    ("thinsp", 0x2009),
    ("zwnj", 0x200c),
    ("zwj", 0x200d),
    ("ndash", 0x2013),
    ("mdash", 0x2014),
    ("lsquo", 0x2018),
    ("rsquo", 0x2019),
    ("sbquo", 0x201a),
    ("ldquo", 0x201c),
    ("rdquo", 0x201d),
    ("bdquo", 0x201e),
    ("dagger", 0x2020),
    ("Dagger", 0x2021),
    ("bull", 0x2022),
    ("hellip", 0x2026),
    ("permil", 0x2030),
    ("prime", 0x2032),
    ("Prime", 0x2033),
    ("lsaquo", 0x2039),
    ("rsaquo", 0x203a),
    ("euro", 0x20ac),
    ("trade", 0x2122),
    ("larr", 0x2190),
    ("rarr", 0x2192),
];

/// 命名字符 → 码位（名字区分大小写，和 JS 里查对象一样）
fn entity_code(name: &str) -> Option<u32> {
    if let Some(&(_, code)) = ENTITY_CODES.iter().find(|(n, _)| *n == name) {
        return Some(code);
    }
    LATIN1_NAMES
        .split(' ')
        .position(|n| n == name)
        .map(|i| 160 + i as u32)
}

/// 把 &amp; &#8212; &#x2014; 这类写法换回字符。不认识的原样留着。
/// （JS 的 `String.fromCodePoint` 碰上代理区的码位会造出半个字，Rust 的字符串存不了，这里换成 U+FFFD。）
pub fn decode_entities(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)&(#x[0-9a-f]+|#[0-9]+|[a-z][a-z0-9]*);").expect("entity regex")
    });
    re.replace_all(text, |caps: &regex::Captures| {
        let whole = &caps[0];
        let name = &caps[1];
        let code: Option<u64> = if let Some(num) = name.strip_prefix('#') {
            if let Some(hex) = num.strip_prefix(['x', 'X']) {
                // 位数太多的，JS 的 parseInt 得到一个很大的数，下面一样当不认识
                u64::from_str_radix(hex, 16).ok().or(Some(u64::MAX))
            } else {
                num.parse::<u64>().ok().or(Some(u64::MAX))
            }
        } else {
            entity_code(name).map(u64::from)
        };
        match code {
            Some(c) if c > 0 && c <= 0x10ffff => {
                char::from_u32(c as u32).unwrap_or('\u{FFFD}').to_string()
            }
            _ => whole.to_string(),
        }
    })
    .into_owned()
}

/// 这些标签一开始、一结束，都意味着换了一段
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "br",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "html",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
    "ul",
];
/// 这些标签连同里面的东西都不是正文
const SKIP_TAGS: &[&str] = &[
    "head", "script", "style", "svg", "math", "rp", "rtc", "template", "noscript", "iframe",
    "object",
];

/// 一段正文，或者目录指到的一个位置
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Block {
    /// `{ text }`，标题是 `{ text, head: true }`
    Text {
        text: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        head: bool,
    },
    /// `{ anchor }`
    Anchor { anchor: String },
}

struct Regexes {
    comment: Regex,
    cdata: Regex,
    pi: Regex,
    doctype: Regex,
    tag: Regex,
    id: Regex,
    note_mark: Regex,
}

fn regexes() -> &'static Regexes {
    static RES: OnceLock<Regexes> = OnceLock::new();
    RES.get_or_init(|| {
        Regexes {
            comment: Regex::new(r"(?s)<!--.*?-->").expect("comment"),
            cdata: Regex::new(r"(?s)<!\[CDATA\[.*?\]\]>").expect("cdata"),
            pi: Regex::new(r"(?s)<\?.*?\?>").expect("pi"),
            doctype: Regex::new(r"(?i)<!DOCTYPE[^>]*>").expect("doctype"),
            tag: Regex::new(r#"<(/?)([A-Za-z][A-Za-z0-9_.-]*:)?([A-Za-z][A-Za-z0-9_.-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>"#)
                .expect("tag"),
            id: Regex::new(&format!(
                r#"(?i)(?:^|[{s}])id[{s}]*=[{s}]*(?:"([^"]*)"|'([^']*)')"#,
                s = JS_SPACE
            ))
            .expect("id"),
            // 上标里只有这些的话，是脚注的记号（[1]、①、*），不读
            note_mark: Regex::new(&format!(r"^[{}\[\](（）)【】〔〕*＊†‡注0-9①-⑳]+$", JS_SPACE)).expect("note"),
        }
    })
}

/// `<head>…</head>`、`<script>…</script>` 这些连同里面的东西去掉。
/// JS 里是 `/<(head|script|…)\b[^>]*>[\s\S]*?<\/\1\s*>/gi`；这里手写同样的匹配（在只转了 ASCII 小写的副本上找，字节位置不变）。
fn remove_skipped(source: &str) -> String {
    let lower = source.to_ascii_lowercase();
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    let mut pos = 0;
    while let Some(off) = lower[pos..].find('<') {
        let at = pos + off;
        match skip_match(&lower, at) {
            Some(end) => {
                out.push_str(&source[last..at]);
                last = end;
                pos = end;
            }
            None => pos = at + 1,
        }
    }
    out.push_str(&source[last..]);
    out
}

/// 从 `at`（一个 `<`）开始能不能匹配上 SKIP_RE；能的话返回匹配的结尾。
fn skip_match(lower: &str, at: usize) -> Option<usize> {
    let rest = &lower[at + 1..];
    for name in SKIP_TAGS {
        if !rest.starts_with(name) {
            continue;
        }
        let after = at + 1 + name.len();
        // \b（不带 u 标志，只认 ASCII 的字母数字下划线）
        if lower[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        // [^>]*>
        let Some(gt) = lower[after..].find('>') else {
            continue;
        };
        let closing = format!("</{name}");
        let mut search = after + gt + 1;
        // [\s\S]*?<\/\1\s*>：找第一个对得上的结束标签
        while let Some(off) = lower[search..].find(&closing) {
            let tail = &lower[search + off + closing.len()..];
            let spaces = tail.len() - tail.trim_start_matches(js::is_space).len();
            if tail[spaces..].starts_with('>') {
                return Some(search + off + closing.len() + spaces + 1);
            }
            search += off + 1;
        }
    }
    None
}

/// 源文件里一段话中间折了行：两边都是中日文的话直接接上，不留空格（西文折行处留一个空格，由后面的合并空白来做）。
/// JS 里是 `/(?<=[WIDE〈闭〉])[ \t]*[\r\n]+[ \t]*(?=[WIDE〈开〉])/g`。
fn join_wrapped_lines(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_blank = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if !is_blank(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_blank(chars[i]) {
            i += 1;
        }
        let run = &chars[start..i];
        // 只有整段空白都能被匹配上（前面紧挨着中日文、后面紧挨着中日文），而且换行连成一片、前后只有空格和制表符
        let before =
            start > 0 && (in_wide_range(chars[start - 1]) || chars[start - 1] == RUBY_CLOSE);
        let after = i < chars.len() && (in_wide_range(chars[i]) || chars[i] == RUBY_OPEN);
        let first_nl = run.iter().position(|&c| c == '\r' || c == '\n');
        let shape = first_nl.is_some_and(|f| {
            let nl_end = run[f..]
                .iter()
                .position(|&c| c != '\r' && c != '\n')
                .map_or(run.len(), |p| f + p);
            run[nl_end..].iter().all(|&c| c == ' ' || c == '\t')
        });
        if !(before && after && shape) {
            out.extend(run);
        }
    }
    out
}

/// JS 里的字符串下标是 UTF-16 的：换成字节位置（超出长度的算到末尾，和 `slice` 一样）。
fn byte_at_utf16(s: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

/// EPUB 里的一页 XHTML → 一段一段的正文。
/// 标题（h1–h6）会标出来；日语书的注音（ruby）留在正文里（见文件开头的说明）；脚注记号、图片、样式都不要。
/// `anchors`：目录指到这一页里的哪些位置（元素的 id）。碰到了就在那里放一个记号，调用方据此把一页拆成几章（有的书整本只有一页）。
pub fn html_to_blocks(html: &str, anchors: Option<&HashSet<String>>) -> Vec<Block> {
    let re = regexes();
    let source: String = html.chars().filter(|&c| !is_ruby_mark(c)).collect();
    let source = re.comment.replace_all(&source, "");
    let source = re.cdata.replace_all(&source, "");
    let source = re.pi.replace_all(&source, "");
    let source = re.doctype.replace_all(&source, "");
    let source = remove_skipped(&source);

    let mut state = BlockState::default();
    let mut last = 0;
    let anchors = anchors.filter(|a| !a.is_empty());
    for caps in re.tag.captures_iter(&source) {
        let whole = caps.get(0).expect("match");
        state.add_text(&source[last..whole.start()]);
        last = whole.end();
        let closing = &caps[1] == "/";
        let name = caps[3].to_lowercase();
        let attrs = &caps[4];

        if let (false, Some(anchors)) = (closing, anchors) {
            if let Some(id) = re.id.captures(attrs) {
                let value = id.get(1).or_else(|| id.get(2)).map_or("", |m| m.as_str());
                if !value.is_empty() && anchors.contains(value) {
                    state.flush();
                    state.blocks.push(Block::Anchor {
                        anchor: value.to_string(),
                    });
                }
            }
        }

        let heading_level = match name.as_bytes() {
            [b'h', d @ b'1'..=b'6'] => Some(d - b'0'),
            _ => None,
        };
        if let Some(level) = heading_level {
            state.flush();
            state.heading = if closing { 0 } else { level };
        } else if BLOCK_TAGS.contains(&name.as_str()) {
            state.flush();
        } else if name == "td" || name == "th" {
            state.buf.push(' ');
        } else if name == "ruby" {
            state.ruby_from = if closing {
                None
            } else {
                Some(js::len(&state.buf))
            };
            state.rt = None;
        } else if name == "rt" {
            if !closing {
                state.rt = Some(String::new());
            } else if let Some(rt) = state.rt.take() {
                if let Some(from) = state.ruby_from {
                    let from = byte_at_utf16(&state.buf, from);
                    let base: String = state.buf[from..]
                        .chars()
                        .filter(|&c| !is_space_or_nbsp(c))
                        .collect();
                    let reading: String = rt
                        .chars()
                        .filter(|&c| !is_invisible(c) && !is_space_or_nbsp(c))
                        .collect();
                    state.buf.truncate(from);
                    state.buf.push_str(&ruby(&base, &reading));
                    // 一个 ruby 里可以有好几组「底字 + 读音」
                    state.ruby_from = Some(js::len(&state.buf));
                }
            }
        } else if name == "sup" {
            if !closing {
                state.sup_from = Some(js::len(&state.buf));
            } else if let Some(from) = state.sup_from.take() {
                let from = byte_at_utf16(&state.buf, from);
                if re.note_mark.is_match(&state.buf[from..]) {
                    state.buf.truncate(from);
                }
            }
        }
    }
    state.add_text(&source[last..]);
    state.flush();
    state.blocks
}

/// `[\s ]`
fn is_space_or_nbsp(c: char) -> bool {
    js::is_space(c)
}

#[derive(Default)]
struct BlockState {
    blocks: Vec<Block>,
    buf: String,
    heading: u8,
    // 注音：底字从 buf 的哪里开始（和 JS 一样记 UTF-16 下标）；正在读音标签里的话，读音先攒在 rt 里
    ruby_from: Option<usize>,
    rt: Option<String>,
    // 上标从 buf 的哪里开始
    sup_from: Option<usize>,
}

impl BlockState {
    fn flush(&mut self) {
        let buf = std::mem::take(&mut self.buf);
        let text: String = buf.chars().filter(|&c| !is_invisible(c)).collect();
        let text = join_wrapped_lines(&text);
        let text = js::trim(&js::collapse_spaces(&text)).to_string();
        self.ruby_from = None;
        self.sup_from = None;
        if !text.is_empty() {
            self.blocks.push(Block::Text {
                text,
                head: self.heading != 0,
            });
        }
    }

    fn add_text(&mut self, raw: &str) {
        if raw.is_empty() {
            return;
        }
        let text = decode_entities(raw);
        match &mut self.rt {
            Some(rt) => rt.push_str(&text),
            None => self.buf.push_str(&text),
        }
    }
}

// ───────────────────────── 段落 → 一句一句 ─────────────────────────

const TERMINATORS: &str = "。！？!?…‥";
const CLOSERS: &str = "”’」』）)】》〉］]〕｝}";
const STRAIGHT_QUOTES: &str = "\"'";
const CLAUSE_MARKS: &str = "，、；：,;:";
/// 句点前面是这些的话，是缩写，不是句子结束
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "mt", "vs", "etc", "no", "fig", "gen",
    "col", "lt", "capt", "sgt", "rev", "hon", "mme", "mlle", "inc", "ltd", "co", "vol", "pp", "ca",
    "approx", "e.g", "i.e", "a.m", "p.m", "u.s", "u.k",
];
/// 比这还短的碎句不单独占一条
const MIN_WIDTH: f64 = 5.0;
/// 一句话只比上限长出这么一点的话，不拆
const OVERFLOW: f64 = 1.15;

fn has_lowercase_letter(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\p{Ll}").expect("Ll"))
        .is_match(s)
}

/// 这个半角句点是不是一句话的结束（而不是小数点、缩写、人名缩写）。
fn is_sentence_period(units: &[Unit], i: usize) -> bool {
    let n = units.len();
    let mut j = i + 1;
    while j < n && units[j].p == "." {
        j += 1;
    }
    while j < n
        && (CLOSERS.contains(units[j].p.as_str()) || STRAIGHT_QUOTES.contains(units[j].p.as_str()))
    {
        j += 1;
    }
    if j >= n {
        return true;
    }
    // 后面紧跟着字（没有空格）：是中日文才算句末；是字母数字（3.14、example.com）不算
    if !has_space(&units[j].p) {
        return is_wide(&units[j].p);
    }
    while j < n && has_space(&units[j].p) {
        j += 1;
    }
    if j >= n {
        return true;
    }
    // 后面是小写字母：多半是缩写（approx. five）
    if has_lowercase_letter(&units[j].p) {
        return false;
    }
    let mut word = String::new();
    let mut k = i;
    while k > 0
        && units[k - 1]
            .p
            .chars()
            .any(|c| c.is_ascii_alphabetic() || c == '.')
    {
        word.insert_str(0, &units[k - 1].p);
        k -= 1;
    }
    if ABBREVIATIONS.contains(&word.to_lowercase().as_str()) {
        return false;
    }
    // 单个字母：人名缩写（J. K. Rowling）
    let mut chars = word.chars();
    !matches!((chars.next(), chars.next()), (Some(c), None) if c.is_ascii_alphabetic())
}

/// 一段正文 → 一句一句。句末标点和紧跟着的右引号、右括号留在前一句。
pub fn split_sentences(marked: &str) -> Vec<String> {
    let units = to_units(marked);
    let n = units.len();
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut cut = |start: &mut usize, end: usize| {
        let sentence = join_units(&units[*start..end]);
        let sentence = js::trim(&sentence);
        if !sentence.is_empty() {
            sentences.push(sentence.to_string());
        }
        *start = end;
    };
    let mut i = 0;
    while i < n {
        let ch = units[i].p.as_str();
        if !(TERMINATORS.contains(ch) || (ch == "." && is_sentence_period(&units, i))) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < n && (TERMINATORS.contains(units[end].p.as_str()) || units[end].p == ".") {
            end += 1;
        }
        while end < n && CLOSERS.contains(units[end].p.as_str()) {
            end += 1;
        }
        // 直引号分不出左右：后面是空格或者到头了，才当它是右引号
        if end < n
            && STRAIGHT_QUOTES.contains(units[end].p.as_str())
            && (end + 1 >= n || has_space(&units[end + 1].p))
        {
            end += 1;
        }
        cut(&mut start, end);
        i = end;
    }
    cut(&mut start, n);
    sentences
}

/// 两小段接起来：西文之间要补一个空格，中日文之间不用。
fn glue(a: &str, b: &str) -> String {
    let tail = plain_text(a)
        .chars()
        .last()
        .map(String::from)
        .unwrap_or_default();
    let head = plain_text(b)
        .chars()
        .next()
        .map(String::from)
        .unwrap_or_default();
    if is_wide(&tail) || is_wide(&head) {
        format!("{a}{b}")
    } else {
        format!("{a} {b}")
    }
}

// ───────────────────────── 分词 ─────────────────────────

/// 只给分词器中日文的词典，不要东南亚文字的词典（省下差不多 1 MB）。
struct CjOnly;

macro_rules! delegate_to_baked {
    ($($marker:ty),*) => {$(
        impl DataProvider<$marker> for CjOnly {
            fn load(&self, req: DataRequest) -> Result<DataResponse<$marker>, DataError> {
                Baked.load(req)
            }
        }
    )*};
}
delegate_to_baked!(
    SegmenterBreakWordV1,
    SegmenterBreakWordOverrideV1,
    SegmenterDictionaryAutoV2,
    SegmenterBreakGraphemeClusterV1
);

impl DataProvider<SegmenterDictionaryExtendedV2> for CjOnly {
    fn load(
        &self,
        req: DataRequest,
    ) -> Result<DataResponse<SegmenterDictionaryExtendedV2>, DataError> {
        Err(DataErrorKind::IdentifierNotFound.with_req(SegmenterDictionaryExtendedV2::INFO, req))
    }
}

thread_local! {
    static WORD_SEGMENTER: WordSegmenter =
        WordSegmenter::try_new_dictionary_unstable(&CjOnly, WordBreakOptions::default())
            .expect("ICU4X 自带的分词数据");
}

/// 词和词的交界（字节位置，含开头的 0 和结尾）。中日文按词典分词，西文按空格、标点。
/// JS 版按书的语言建分词器（`new Intl.Segmenter(locale)`），但 ICU 对中文、日文、英文的切法其实一样，这里不分语言。
pub fn word_bounds(text: &str) -> Vec<usize> {
    WORD_SEGMENTER.with(|segmenter| segmenter.as_borrowed().segment_str(text).collect())
}

/// 中日文里哪些位置是词和词的交界（可以在那里断开）。日语的助词、词尾跟着前面的词，不在它们前面断。
/// 返回可以在第几个单位前面断。
fn word_breaks(units: &[Unit], lang: &str) -> HashSet<usize> {
    let mut unit_at = std::collections::HashMap::new();
    let mut offset = 0;
    let mut joined = String::new();
    for (i, unit) in units.iter().enumerate() {
        unit_at.insert(offset, i);
        offset += unit.p.len();
        joined.push_str(&unit.p);
    }
    let japanese = lang.starts_with("ja");
    let bounds = word_bounds(&joined);
    let mut breaks = HashSet::new();
    for w in bounds.windows(2) {
        let segment = &joined[w[0]..w[1]];
        if let Some(&i) = unit_at.get(&w[0]) {
            if !(japanese && attaches_in_japanese(segment)) {
                breaks.insert(i);
            }
        }
    }
    breaks
}

/// 一个分句自己就超长：西文在空格处断开，中日文在词和词之间平均切成差不多长的几段。
fn hard_split(units: &[Unit], limit: f64, lang: &str) -> Vec<Vec<Unit>> {
    let total = units_width(units);
    let target = total / (total / limit).ceil();
    let no_break_before = format!("{TERMINATORS}{CLOSERS}{CLAUSE_MARKS}");
    let allowed = units
        .iter()
        .any(|u| is_wide(&u.p))
        .then(|| word_breaks(units, lang));
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut width = 0.0;
    let mut last_break: Option<usize> = None;
    for i in 0..units.len() {
        width += units[i].w;
        let Some(next) = units.get(i + 1) else { break };
        // 这个字后面能不能断：它是空格，或者它和下一个字里有一个是中日文、而且这里是两个词之间；标点不能落在下一段开头
        let between = (is_wide(&units[i].p) || is_wide(&next.p))
            && allowed.as_ref().is_none_or(|a| a.contains(&(i + 1)));
        if (units[i].p == " " || between) && !no_break_before.contains(next.p.as_str()) {
            last_break = Some(i + 1);
        }
        // 够长了、而且这里正好能断，就断；一直等不到能断的地方、眼看要超过上限了，退回上一个能断的地方
        let here = last_break == Some(i + 1);
        if let Some(lb) =
            last_break.filter(|&lb| (width >= target && here) || (width > limit && lb > start))
        {
            out.push(units[start..lb].to_vec());
            width = units_width(&units[lb..=i]);
            start = lb;
            last_break = None;
        }
    }
    if start < units.len() {
        out.push(units[start..].to_vec());
    }
    out
}

fn has_ascii_digit(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_digit())
}

/// 一句话太长：先在逗号、顿号、分号处分开，再把相邻的拼回去，每段长短差不多、都不超过上限。
fn split_long(marked: &str, limit: f64, lang: &str) -> Vec<String> {
    let units = to_units(marked);
    let n = units.len();
    let mut clauses: Vec<Vec<Unit>> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < n {
        let ch = units[i].p.as_str();
        if !CLAUSE_MARKS.contains(ch) {
            i += 1;
            continue;
        }
        // 数字里的逗号、冒号（1,000、12:30）不算
        let prev = if i > 0 { units[i - 1].p.as_str() } else { "" };
        let next = units.get(i + 1).map_or("", |u| u.p.as_str());
        if (ch == "," || ch == ":") && has_ascii_digit(prev) && has_ascii_digit(next) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < n && CLOSERS.contains(units[end].p.as_str()) {
            end += 1;
        }
        clauses.push(units[start..end].to_vec());
        start = end;
        i = end;
    }
    if start < n {
        clauses.push(units[start..].to_vec());
    }

    let pieces: Vec<Vec<Unit>> = clauses
        .into_iter()
        .flat_map(|clause| {
            if units_width(&clause) > limit {
                hard_split(&clause, limit, lang)
            } else {
                vec![clause]
            }
        })
        .collect();
    let total = units_width(&units);
    // 不是一味塞满：按「分成几段」平均下来的长度去拼，免得最后剩一小截
    let target = limit.min((total / (total / limit).ceil()) * 1.15);
    let mut out: Vec<Vec<Unit>> = Vec::new();
    let mut current: Vec<Unit> = Vec::new();
    for piece in pieces {
        if !current.is_empty() && units_width(&current) + units_width(&piece) > target {
            out.push(std::mem::take(&mut current));
        }
        current.extend(piece);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out.iter()
        .map(|chunk| js::trim(&join_units(chunk)).to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 一段正文 → 弹幕上一条一条滚过去的小段：一句一条；太短的碎句（「嗯。」「他……」）并到旁边那句里；
/// 太长的句子在逗号处拆开（只超出一点点的就不拆了）。
/// `max`：一条大约最多多宽（按全角字算，见 `text_width`；JS 里默认 32）；
/// `lang`：这本书的语言（JS 里默认 'zh-CN'）：没有逗号可拆的长句要在词和词之间断开，日语不在助词前面断。
pub fn segment_paragraph(marked: &str, max: f64, lang: &str) -> Vec<String> {
    // Math.max(8, Number(max) || 32)
    let limit = if max.is_nan() || max == 0.0 {
        32.0
    } else {
        max
    }
    .max(8.0);
    let mut merged: Vec<String> = Vec::new();
    for sentence in split_sentences(marked) {
        let width = text_width(&sentence);
        if let Some(last) = merged.last_mut() {
            let last_width = text_width(last);
            if (last_width < MIN_WIDTH || width < MIN_WIDTH) && last_width + width <= limit {
                *last = glue(last, &sentence);
                continue;
            }
        }
        merged.push(sentence);
    }
    merged
        .into_iter()
        .flat_map(|sentence| {
            if text_width(&sentence) > limit * OVERFLOW {
                split_long(&sentence, limit, lang)
            } else {
                vec![sentence]
            }
        })
        .collect()
}

// ───────────────────────── 一小段 → 词 ─────────────────────────

// 日语分词会把助词、词尾单独分出来（宵山｜の｜万華鏡｜を）。留空的时候让它们跟着前面的词，像儿童读物那样按「文節」空开
const JA_ATTACHED: &[&str] = &[
    "から",
    "まで",
    "より",
    "です",
    "ます",
    "でし",
    "まし",
    "ない",
    "たい",
    "だけ",
    "ので",
    "のに",
    "など",
    "って",
    "では",
    "には",
    "とは",
    "にも",
    "でも",
    "へは",
    "ある",
    "いる",
    "する",
    "した",
    "して",
    "だっ",
    "たら",
    "なら",
    "れる",
    "られ",
    "せる",
    "ながら",
    "けど",
    "けれど",
];

fn attaches_in_japanese(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| matches!(c, '\u{3040}'..='\u{309F}'))
        && (text.chars().count() == 1 || JA_ATTACHED.contains(&text))
}

/// 词首加粗时，一个词开头加粗几个字。西文加粗前面将近一半；中日文两个字以上的词加粗第一个字。
pub fn emphasis_length(word: &str) -> usize {
    let n = word.chars().count();
    if word.chars().any(|c| char_width(c) == 1.0) {
        return if n >= 2 { 1 } else { 0 };
    }
    ((n as f64 * 0.4).ceil() as usize).max(1)
}

// ───────────────────────── 这本书是什么语言 ─────────────────────────

/// 书里写的语言（dc:language）→ 朗读用的语言代码
fn declared_lang(declared: &str) -> Option<&'static str> {
    let d = js::trim(declared).to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| d.starts_with(p));
    Some(if starts(&["ja"]) {
        "ja-JP"
    } else if starts(&["zh-tw", "zh_tw", "zh-hant", "zh_hant"]) {
        "zh-TW"
    } else if starts(&["zh-hk", "zh_hk"]) {
        "zh-HK"
    } else if starts(&["zh"]) {
        "zh-CN"
    } else if starts(&["en-gb", "en_gb"]) {
        "en-GB"
    } else if starts(&["en"]) {
        "en-US"
    } else if starts(&["ko"]) {
        "ko-KR"
    } else if starts(&["fr"]) {
        "fr-FR"
    } else if starts(&["de"]) {
        "de-DE"
    } else if starts(&["es"]) {
        "es-ES"
    } else if starts(&["it"]) {
        "it-IT"
    } else if starts(&["pt"]) {
        "pt-BR"
    } else if starts(&["ru"]) {
        "ru-RU"
    } else {
        return None;
    })
}

/// 一本书用什么语言读、怎么分词。书里自己写的语言（dc:language）经常是错的（转换工具随手填的 en），
/// 所以先看正文是什么文字，对得上才信书里写的。
/// `paras`：正文里抽出来的一些段落；`declared`：书里写的语言。返回朗读用的语言代码（见 `speech_text::SPEECH_LANGS`）。
pub fn guess_book_lang<S: AsRef<str>>(paras: &[S], declared: &str) -> String {
    let plain: Vec<String> = paras.iter().map(|p| plain_text(p.as_ref())).collect();
    let cards: Vec<(&str, &str)> = plain.iter().map(|p| (p.as_str(), "")).collect();
    let detected = detect_language(&cards);
    let Some(mapped) = declared_lang(declared) else {
        return detected;
    };
    let family = |code: &str| code.chars().take(2).collect::<String>();
    if family(mapped) == family(&detected) {
        return mapped.to_string();
    }
    // 正文是拉丁字母，书里写的也是一种用拉丁字母的语言（法语、德语……）：听书里的
    let latin = ["en", "fr", "de", "es", "it", "pt"];
    if latin.contains(&family(&detected).as_str()) && latin.contains(&family(mapped).as_str()) {
        return mapped.to_string();
    }
    detected
}
