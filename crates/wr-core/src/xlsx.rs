//! 读 Excel 表格（.xlsx / .xlsm）：把每张工作表还原成 Tab 分隔的文本，交给导入解析（页面那边的 shared/parse-import.js）当表格处理
//! （原 `src/main/xlsx.js`，连同它用到的 `shared/parse-import.js` 里的 `isHeaderRow`）。
//!
//! .xlsx 是一个 ZIP 包：xl/workbook.xml 列着有哪些工作表，xl/worksheets/ 下每张表一个 XML（一行一个 <row>、一格一个 <c>）。
//! 文字大多不直接写在格子里，而是集中放在 xl/sharedStrings.xml，格子里只写序号；也有直接写在格子里的（inlineStr）。
//! 这里只取格子里的值（公式取上次算好的结果），样式只看一样：这个数字是不是日期、百分比。

use crate::i18n::tr;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::book_text::decode_entities;
use crate::epub::Error;
use crate::js;
use crate::parse_import::js_extra::number_to_string;
use crate::speech_text::JS_SPACE;
use crate::zipxml::{attr, decode_xml, posix_basename, posix_dirname, posix_join, tags, Pack, Zip};

/// 所有工作表加起来最多读这么多行（导入本来就有 5 万条的上限）
const MAX_ROWS: usize = 100_000;
/// 再靠右的列不读：词表用不到，防着孤零零写在很远处的一个格子把每一行都撑宽
const MAX_COLUMNS: f64 = 64.0;
/// 表头最晚出现在第几行（上面可以有标题、说明）
const HEADER_SCAN_ROWS: usize = 10;

/// 读不了的表格。code：'not-xlsx' 是压缩包但不是 Excel 表格、'broken' 文件坏了、'too-big' 太大、'empty' 里面没有内容
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxError {
    pub code: &'static str,
    pub message: String,
}

impl XlsxError {
    fn new(code: &'static str, message: &str) -> Self {
        XlsxError {
            code,
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for XlsxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for XlsxError {}

/// 读出来的一张工作表。rows 是不算表头的行数；text 可以直接交给 parseImport（文件名以 .xlsx 结尾）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetText {
    pub name: String,
    pub rows: usize,
    pub text: String,
}

/// `readXlsx` 的结果：sheets 是有内容的工作表；text 是所有工作表接在一起
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct XlsxBook {
    pub sheets: Vec<SheetText>,
    pub text: String,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("xlsx regex")
}

// ───────────────────────── 格子里的值 ─────────────────────────

static ROW_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"<row(?-u:\b)[^>]*?(?:/>|>((?s:.)*?)</row>)"));
static CELL_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<c(?-u:\b)([^>]*?)(?:/>|>((?s:.)*?)</c>)"));
static SHARED_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"<si(?-u:\b)[^>]*?(?:/>|>((?s:.)*?)</si>)"));
static TEXT_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<t(?-u:\b)[^>]*?(?:/>|>((?s:.)*?)</t>)"));
static VALUE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<v(?-u:\b)[^>]*>((?s:.)*?)</v>"));
static INLINE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<is(?-u:\b)[^>]*>((?s:.)*?)</is>"));
// 日文版 Excel 会把注音假名存在 <rPh> 里：它不是这一格的文字，不去掉的话会接在汉字后面
static PHONETIC_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<rPh(?-u:\b)(?s:.)*?</rPh>"));
static REF_RE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?-u:\b)r=["']([A-Z]+)[0-9]*["']"#));
static TYPE_RE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?-u:\b)t=["']([A-Za-z0-9_]+)["']"#));
static STYLE_RE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?-u:\b)s=["']([0-9]+)["']"#));
// Excel 把不能直接写进 XML 的字符（比如格子里换行时的回车）写成 _x000D_ 这样
static ESCAPED_CHAR_RE: LazyLock<Regex> = LazyLock::new(|| re(r"_x([0-9A-Fa-f]{4})_"));

/// 标签名前面的命名空间前缀去掉（有的软件写出来的是 <x:row>、<x:c>），后面就只按不带前缀的找。
fn strip_prefixes(xml: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| re(r"<(/?)[A-Za-z_][A-Za-z0-9_.\-]*:"));
    RE.replace_all(xml, "<$1").into_owned()
}

fn cell_string(raw: &str) -> String {
    let decoded = decode_entities(raw);
    // 每个 _xHHHH_ 是一个 UTF-16 码元：挨着的两个可能是一对代理（一个 emoji），攒起来一起解
    let mut out = String::with_capacity(decoded.len());
    let mut units: Vec<u16> = Vec::new();
    let mut last = 0;
    for m in ESCAPED_CHAR_RE.captures_iter(&decoded) {
        let whole = m.get(0).expect("match");
        if whole.start() > last {
            out.push_str(&String::from_utf16_lossy(&units));
            units.clear();
            out.push_str(&decoded[last..whole.start()]);
        }
        units.push(u16::from_str_radix(&m[1], 16).expect("hex"));
        last = whole.end();
    }
    out.push_str(&String::from_utf16_lossy(&units));
    out.push_str(&decoded[last..]);
    let out = out.replace("\r\n", "\n").replace('\r', "\n");
    js::trim(&out).to_string()
}

/// 一段带格式的文字（<si> 或 <is> 里面）：一格里换了几次字体就有几段 <t>，接起来。
fn rich_text(fragment: &str) -> String {
    let plain = if fragment.contains("<rPh") {
        PHONETIC_RE.replace_all(fragment, "").into_owned()
    } else {
        fragment.to_string()
    };
    let mut out = String::new();
    for m in TEXT_RE.captures_iter(&plain) {
        out.push_str(m.get(1).map_or("", |t| t.as_str()));
    }
    cell_string(&out)
}

/// `n.toPrecision(p)` 再变回数：按 p 位有效数字四舍五入。正好在中间时 JS 往绝对值大的那边入
/// （Rust 的格式化是「四舍六入五成双」，只在正好是一半的时候不一样，那时候另算）。
fn to_precision(n: f64, p: usize) -> f64 {
    if !n.is_finite() || n == 0.0 {
        return n;
    }
    let a = n.abs();
    let mut value: f64 = format!("{:.*e}", p - 1, a).parse().expect("float");
    let approx = format!("{:.*e}", p + 1, a);
    let digits: String = approx
        .split('e')
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    if digits.get(p..) == Some("50") {
        // 可能正好在中间：看精确的十进制展开（双精度数的精确展开不超过 800 来位）
        let exact = format!("{a:.1100e}");
        let (mantissa, exp) = exact.split_once('e').unwrap_or((&exact, "0"));
        let all: String = mantissa.chars().filter(char::is_ascii_digit).collect();
        if all.as_bytes()[p] == b'5' && all.as_bytes()[p + 1..].iter().all(|&b| b == b'0') {
            let head: u64 = all[..p].parse().expect("digits");
            let exp: i64 = exp.parse().expect("exp");
            value = format!("{}e{}", head + 1, exp - (p as i64 - 1))
                .parse()
                .expect("float");
        }
    }
    if n < 0.0 {
        -value
    } else {
        value
    }
}

/// 浮点数存进文件时带着误差（0.1 + 0.2 存的是 0.30000000000000004）：按 Excel 的 15 位有效数字收一下。
fn tidy_number(n: f64) -> String {
    number_to_string(to_precision(n, 15))
}

fn pad(n: u32) -> String {
    format!("{n:02}")
}

/// Excel 里的日期是「从 1900 年算起的第几天」这样一个数，小数部分是一天里的时刻。
/// 写成 2024-01-05、2024-01-05 08:30、08:30 这样。
fn serial_to_date(serial: f64, date1904: bool) -> String {
    use chrono::{Datelike, Timelike};
    // 1904 那一套（老的 Mac 版 Excel）晚 1462 天；Excel 把并不存在的 1900 年 2 月 29 日算作第 60 天，这天之前的要补回一天
    let days = if date1904 {
        serial + 1462.0
    } else if serial < 60.0 {
        serial + 1.0
    } else {
        serial
    };
    let ms = js::round((days - 25569.0) * 86400.0) * 1000.0;
    // new Date(ms) 只认 ±8.64e15 毫秒以内
    let d = if ms.abs() <= 8.64e15 {
        chrono::DateTime::from_timestamp_millis(ms as i64)
    } else {
        None
    };
    let Some(d) = d else {
        return tidy_number(serial);
    };
    let date = format!("{}-{}-{}", d.year(), pad(d.month()), pad(d.day()));
    let seconds = d.second();
    let time = format!(
        "{}:{}{}",
        pad(d.hour()),
        pad(d.minute()),
        if seconds != 0 {
            format!(":{}", pad(seconds))
        } else {
            String::new()
        }
    );
    if serial < 1.0 {
        return time;
    }
    if ms % 86_400_000.0 == 0.0 {
        date
    } else {
        format!("{date} {time}")
    }
}

fn builtin_date_format(id: f64) -> bool {
    (14.0..=22.0).contains(&id)
        || (27.0..=36.0).contains(&id)
        || (45.0..=47.0).contains(&id)
        || (50.0..=58.0).contains(&id)
}

/// 一种数字格式显示出来是什么
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 日期或时间
    Date,
    /// 百分比
    Percent,
}

/// 一种数字格式显示出来是什么：日期或时间、百分比，None 是普通数字。
fn format_kind(id: f64, code: Option<&str>) -> Option<Kind> {
    static BARE_RE: LazyLock<Regex> =
        LazyLock::new(|| re(r#""[^"]*"|\[[^\]]*\]|\\[^\n\r\x{2028}\x{2029}]"#));
    static DATE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"[dmyhsDMYHS]"));
    let Some(code) = code else {
        if builtin_date_format(id) {
            return Some(Kind::Date);
        }
        return (id == 9.0 || id == 10.0).then_some(Kind::Percent);
    };
    // 引号里的字、方括号里的颜色和条件、反斜杠后面的字符都不是格式符
    let bare = BARE_RE.replace_all(code, "");
    if DATE_RE.is_match(&bare) {
        return Some(Kind::Date);
    }
    bare.contains('%').then_some(Kind::Percent)
}

/// JS 的 Map 用数当键（SameValueZero：0 和 -0 一样，NaN 和 NaN 一样）
fn num_key(n: f64) -> u64 {
    if n.is_nan() {
        f64::NAN.to_bits()
    } else if n == 0.0 {
        0
    } else {
        n.to_bits()
    }
}

/// styles.xml → 每种单元格样式（格子的 s 属性指的就是它的序号）显示成什么。
fn read_styles(xml: Option<&str>) -> Vec<Option<Kind>> {
    static XFS_RE: LazyLock<Regex> =
        LazyLock::new(|| re(r"<cellXfs(?-u:\b)[^>]*>((?s:.)*?)</cellXfs>"));
    let Some(xml) = xml.filter(|x| !x.is_empty()) else {
        return Vec::new();
    };
    let number = |s: &str| js::parse_number(s).unwrap_or(f64::NAN);
    let custom: HashMap<u64, String> = tags(xml, "numFmt")
        .iter()
        .map(|a| {
            (
                num_key(number(&attr(Some(a), "numFmtId"))),
                attr(Some(a), "formatCode"),
            )
        })
        .collect();
    let xfs = XFS_RE
        .captures(xml)
        .map_or("", |m| m.get(1).map_or("", |x| x.as_str()));
    tags(xfs, "xf")
        .iter()
        .map(|a| {
            // Number(…) || 0
            let id = number(&attr(Some(a), "numFmtId"));
            let id = if id.is_nan() { 0.0 } else { id };
            format_kind(id, custom.get(&num_key(id)).map(String::as_str))
        })
        .collect()
}

fn read_shared_strings(xml: Option<&str>) -> Vec<String> {
    let Some(xml) = xml.filter(|x| !x.is_empty()) else {
        return Vec::new();
    };
    SHARED_RE
        .captures_iter(xml)
        .map(|m| match m.get(1).map(|s| s.as_str()) {
            Some(inner) if !inner.is_empty() => rich_text(inner),
            _ => String::new(),
        })
        .collect()
}

/// 列号：A → 0，Z → 25，AA → 26
fn column_index(letters: &str) -> f64 {
    let mut n = 0.0;
    for c in letters.bytes() {
        n = n * 26.0 + f64::from(c - 64);
    }
    n - 1.0
}

struct Workbook {
    strings: Vec<String>,
    styles: Vec<Option<Kind>>,
    date1904: bool,
}

/// attrs：<c> 的属性；inner：<c> 里面的内容
fn cell_value(attrs: &str, inner: Option<&str>, book: &Workbook) -> String {
    static T_DATE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"T00:00:00(?:\.0+)?Z?$"));
    static Z_RE: LazyLock<Regex> = LazyLock::new(|| re(r"Z$"));
    let Some(inner) = inner.filter(|i| !i.is_empty()) else {
        return String::new();
    };
    let kind_of_cell = TYPE_RE
        .captures(attrs)
        .map_or("n".to_string(), |m| m[1].to_string());
    if kind_of_cell == "inlineStr" {
        return match INLINE_RE.captures(inner) {
            Some(m) => rich_text(&m[1]),
            None => String::new(),
        };
    }
    let raw = VALUE_RE
        .captures(inner)
        .map_or(String::new(), |m| m[1].to_string());
    if raw.is_empty() {
        return String::new();
    }
    match kind_of_cell.as_str() {
        "s" => {
            return match js::parse_number(&raw) {
                Some(i) if i >= 0.0 && i.fract() == 0.0 && (i as usize) < book.strings.len() => {
                    book.strings[i as usize].clone()
                }
                _ => String::new(),
            };
        }
        // 公式算出来的文字
        "str" => return cell_string(&raw),
        "b" => return if raw == "1" { "TRUE" } else { "FALSE" }.to_string(),
        // #N/A、#DIV/0! 这类出错的格子不是内容
        "e" => return String::new(),
        // 直接写成 2024-01-05T00:00:00Z 的日期
        "d" => {
            let s = cell_string(&raw);
            let s = T_DATE_RE.replace(&s, "").replacen('T', " ", 1);
            return Z_RE.replace(&s, "").into_owned();
        }
        _ => {}
    }

    let Some(n) = js::parse_number(&raw).filter(|n| n.is_finite()) else {
        return cell_string(&raw);
    };
    let style = STYLE_RE
        .captures(attrs)
        .map_or(0.0, |m| js::parse_number(&m[1]).unwrap_or(f64::NAN));
    let kind = if style >= 0.0 && style.fract() == 0.0 {
        book.styles.get(style as usize).copied().flatten()
    } else {
        None
    };
    if kind == Some(Kind::Date) && (0.0..2_958_466.0).contains(&n) {
        return serial_to_date(n, book.date1904);
    }
    if kind == Some(Kind::Percent) {
        return format!("{}%", tidy_number(n * 100.0));
    }
    tidy_number(n)
}

/// 一张工作表 → 一行一行的格子（空行不要，每行末尾空着的格子不要）。
fn read_rows(xml: &str, book: &Workbook, max_rows: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for row in ROW_RE.captures_iter(xml) {
        let Some(inner) = row.get(1).map(|m| m.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut cells: Vec<String> = Vec::new();
        let mut next = 0.0;
        for c in CELL_RE.captures_iter(inner) {
            // 格子一般都写着自己的位置（r="B3"）；没写的就是紧挨着上一格
            let col = match REF_RE.captures(&c[1]) {
                Some(r) => column_index(&r[1]),
                None => next,
            };
            next = col + 1.0;
            if col >= MAX_COLUMNS {
                continue;
            }
            let value = cell_value(&c[1], c.get(2).map(|m| m.as_str()), book);
            if !value.is_empty() {
                let col = col as usize;
                if cells.len() <= col {
                    cells.resize(col + 1, String::new());
                }
                cells[col] = value;
            }
        }
        if cells.is_empty() {
            continue;
        }
        rows.push(cells);
        if rows.len() >= max_rows {
            break;
        }
    }
    rows
}

// ───────────────────────── 表格 → 文本 ─────────────────────────

fn filled_count(row: &[String]) -> usize {
    row.iter().filter(|c| !c.is_empty()).count()
}

fn tsv_cell(cell: &str) -> String {
    if cell.starts_with('"') || cell.contains(['\t', '\n']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

/// 整理好的一张工作表。count：不算表头有多少行
struct Tidy {
    title: String,
    lines: Vec<String>,
    wide: bool,
    count: usize,
}

/// 把一张工作表的格子整理成能交给导入解析的几行文本。
///   - 整列都空着的列去掉（表格没从 A 列开始、中间空了一列）；
///   - 表头上面的标题、说明去掉（那几行都只填了一格，多半是合并单元格的大标题）；头一个当作标题；
///   - 只有一列的表不是表格，一格一行，原样交出去让导入解析按普通文本去猜。
fn tidy_sheet(rows: &[Vec<String>]) -> Tidy {
    static NEWLINE_RE: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"[{JS_SPACE}]*\n[{JS_SPACE}]*")));
    let mut used: Vec<bool> = Vec::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if !cell.is_empty() {
                if used.len() <= i {
                    used.resize(i + 1, false);
                }
                used[i] = true;
            }
        }
    }
    let keep: Vec<usize> = (0..used.len()).filter(|&i| used[i]).collect();
    let mut table: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            let mut cells: Vec<String> = keep
                .iter()
                .map(|&i| row.get(i).cloned().unwrap_or_default())
                .collect();
            while cells.last().is_some_and(String::is_empty) {
                cells.pop();
            }
            cells
        })
        .collect();

    let mut title = String::new();
    let mut has_header = false;
    for i in 0..table.len().min(HEADER_SCAN_ROWS) {
        if filled_count(&table[i]) < 2 || !is_header_row(&table[i]) {
            continue;
        }
        let above = &table[..i];
        // 上面有填了好几格的行：那是没有表头的数据，下面这行只是碰巧长得像表头
        if above.iter().any(|row| filled_count(row) != 1) {
            break;
        }
        title = above
            .first()
            .and_then(|row| row.iter().find(|c| !c.is_empty()).cloned())
            .unwrap_or_default();
        table.drain(..i);
        has_header = true;
        break;
    }

    let wide = table.iter().any(|row| row.len() > 1);
    let lines = table
        .iter()
        .map(|row| {
            if wide {
                row.iter()
                    .map(|c| tsv_cell(c))
                    .collect::<Vec<_>>()
                    .join("\t")
            } else {
                NEWLINE_RE.replace_all(&row[0], " ").into_owned()
            }
        })
        .collect();
    Tidy {
        title,
        lines,
        wide,
        count: table.len() - usize::from(has_header),
    }
}

// ───────────────────────── 整个文件 ─────────────────────────

/// 关系文件（.rels）里的一条：谁指向哪个文件。kind 是 Type 那一长串网址的最后一段（worksheet、styles…）。
struct Rel {
    id: String,
    kind: String,
    file: String,
}

/// 关系文件（.rels）：谁指向哪个文件。
fn read_rels(xml: Option<&str>, dir: &str) -> Vec<Rel> {
    static TYPE_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^[^\n\r\x{2028}\x{2029}]*/"));
    tags(xml.unwrap_or(""), "Relationship")
        .iter()
        .map(|a| {
            let target = attr(Some(a), "Target");
            Rel {
                id: attr(Some(a), "Id"),
                kind: TYPE_TAIL_RE
                    .replace(&attr(Some(a), "Type"), "")
                    .into_owned(),
                // 以 / 开头的是从包的根算起，否则相对当前文件所在的目录
                file: match target.strip_prefix('/') {
                    Some(rest) => rest.to_string(),
                    None => posix_join(&[dir, &target]),
                },
            }
        })
        .collect()
}

/// 一个能按名字取 XML 文字的东西（ZIP 包）
type Read<'a> = dyn Fn(&str) -> Result<Option<String>, Error> + 'a;

fn read_workbook(read: &Read) -> Result<Vec<(String, Tidy)>, ReadError> {
    static WORKBOOK_RE: LazyLock<Regex> = LazyLock::new(|| re(r"<workbook(?-u:\b)"));
    static DATE1904_RE: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r#"<{}(?-u:\b)[^>]*(?-u:\b){}[{JS_SPACE}]*=[{JS_SPACE}]*["'](?:1|{})["']"#,
            crate::zipxml::ci("workbookPr"),
            crate::zipxml::ci("date1904"),
            crate::zipxml::ci("true")
        ))
    });
    static HIDDEN_RE: LazyLock<Regex> = LazyLock::new(|| re("[hH][iI][dD][dD][eE][nN]"));

    let book_file = read_rels(read("_rels/.rels")?.as_deref(), "")
        .into_iter()
        .find(|rel| rel.kind == "officeDocument")
        .map(|rel| rel.file)
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "xl/workbook.xml".to_string());
    let workbook = read(&book_file)?.unwrap_or_default();
    if workbook.is_empty() || !WORKBOOK_RE.is_match(&workbook) {
        return Err(XlsxError::new("not-xlsx", tr("这不是 Excel 表格（.xlsx）。", "This isn't an Excel spreadsheet (.xlsx).")).into());
    }
    let dir = posix_dirname(&book_file);
    let rels = read_rels(
        read(&format!("{dir}/_rels/{}.rels", posix_basename(&book_file)))?.as_deref(),
        &dir,
    );
    let file_of = |kind: &str, fallback: &str| -> String {
        rels.iter()
            .find(|rel| rel.kind == kind)
            .map_or_else(|| format!("{dir}/{fallback}"), |rel| rel.file.clone())
    };

    let book = Workbook {
        strings: read_shared_strings(
            read(&file_of("sharedStrings", "sharedStrings.xml"))?.as_deref(),
        ),
        styles: read_styles(read(&file_of("styles", "styles.xml"))?.as_deref()),
        date1904: DATE1904_RE.is_match(&workbook),
    };

    struct Listed {
        name: String,
        hidden: bool,
        file: Option<String>,
    }
    let listed: Vec<Listed> = tags(&workbook, "sheet")
        .iter()
        .enumerate()
        .map(|(index, a)| {
            let id = attr(Some(a), "id");
            let rel = rels.iter().find(|r| r.id == id);
            let name = attr(Some(a), "name");
            Listed {
                name: if name.is_empty() {
                    crate::trf!("工作表 {}", "Sheet {}", index + 1)
                } else {
                    name
                },
                hidden: HIDDEN_RE.is_match(&attr(Some(a), "state")),
                // 图表页（chartsheet）之类不是表格
                file: match rel {
                    Some(rel) => (rel.kind == "worksheet").then(|| rel.file.clone()),
                    None => Some(format!("{dir}/worksheets/sheet{}.xml", index + 1)),
                },
            }
        })
        .collect();
    // 隐藏的工作表多半是给公式用的数据，不导入；全都藏着的话就都读
    let any_visible = listed.iter().any(|s| !s.hidden);
    let visible = listed.iter().filter(|s| !any_visible || !s.hidden);

    let mut sheets = Vec::new();
    let mut budget = MAX_ROWS;
    for sheet in visible {
        if budget == 0 {
            break;
        }
        let xml = match &sheet.file {
            Some(file) => read(file)?,
            None => None,
        };
        let Some(xml) = xml.filter(|x| !x.is_empty()) else {
            continue;
        };
        let rows = read_rows(&xml, &book, budget);
        if rows.is_empty() {
            continue;
        }
        budget -= rows.len();
        sheets.push((sheet.name.clone(), tidy_sheet(&rows)));
    }
    if sheets.is_empty() {
        return Err(XlsxError::new("empty", tr("这个表格是空的，里面没有内容。", "This spreadsheet is empty.")).into());
    }
    Ok(sheets)
}

/// 读的过程中出的错：ZIP 那边的（要换成说表格的话），或者已经是说表格的
enum ReadError {
    Zip(Error),
    Xlsx(XlsxError),
}

impl From<Error> for ReadError {
    fn from(err: Error) -> Self {
        ReadError::Zip(err)
    }
}

impl From<XlsxError> for ReadError {
    fn from(err: XlsxError) -> Self {
        ReadError::Xlsx(err)
    }
}

/// 读一个 Excel 表格文件的内容。
/// sheets：有内容的工作表，rows 是不算表头的行数；text 可以直接交给 parseImport（文件名以 .xlsx 结尾）：
/// Tab 分隔，表头上面有标题的话写成开头的 "# 标题" 行。
/// 最外面的 text 是所有工作表接在一起：每张表前面一行 "## 表名"，各用各的表头。
pub fn read_xlsx(bytes: &[u8]) -> Result<XlsxBook, XlsxError> {
    let result = Zip::from_bytes(bytes)
        .map_err(ReadError::from)
        .and_then(|zip| {
            let read = |name: &str| -> Result<Option<String>, Error> {
                Ok(zip.read(name)?.map(|buf| strip_prefixes(&decode_xml(&buf))))
            };
            read_workbook(&read)
        });
    let sheets = match result {
        Ok(sheets) => sheets,
        Err(ReadError::Xlsx(err)) => return Err(err),
        // ZIP 读取是从读电子书那边借来的，报错说的是「这本书」：换成说表格的
        Err(ReadError::Zip(err)) => {
            return Err(match err.code() {
                Some("not-epub") => XlsxError::new("not-xlsx", tr("这不是 Excel 表格（.xlsx）。", "This isn't an Excel spreadsheet (.xlsx).")),
                Some("too-big") => XlsxError::new(
                    "too-big",
                    tr(
                        "这个表格太大了，读不了。可以拆成几个小一点的文件，或者另存为 CSV 再导入。",
                        "This spreadsheet is too large to read. Split it into smaller files, or save it as CSV and import that.",
                    ),
                ),
                Some("drm") => {
                    XlsxError::new("broken", tr("这个表格是加密的，读不了。请先去掉密码再导入。", "This spreadsheet is encrypted. Remove the password and import it again."))
                }
                _ => XlsxError::new("broken", tr("这个 Excel 文件不完整或者已经损坏。", "This Excel file is incomplete or damaged.")),
            });
        }
    };
    let single = |sheet: &Tidy| -> String {
        let title = if sheet.title.is_empty() {
            String::new()
        } else {
            format!("# {}\n", sheet.title)
        };
        format!("{title}{}\n", sheet.lines.join("\n"))
    };
    // "## 表名" 只有当表格解析时才是分组的标题行；每张表都只有一列的话是当普通文本解析的，那里标题行另有含义，不加
    let sectioned = sheets.len() > 1 && sheets.iter().any(|(_, sheet)| sheet.wide);
    let text = if sheets.len() == 1 {
        single(&sheets[0].1)
    } else {
        let parts: Vec<String> = sheets
            .iter()
            .map(|(name, sheet)| {
                let head = if sectioned {
                    format!("## {name}\n")
                } else {
                    String::new()
                };
                format!("{head}{}", sheet.lines.join("\n"))
            })
            .collect();
        format!("{}\n", parts.join("\n"))
    };
    Ok(XlsxBook {
        sheets: sheets
            .iter()
            .map(|(name, sheet)| SheetText {
                name: name.clone(),
                rows: sheet.count,
                text: single(sheet),
            })
            .collect(),
        text,
    })
}

// ───────────────────────── 表头（原 shared/parse-import.js 的 isHeaderRow） ─────────────────────────
// 页面那边的导入解析还在用 JS 版；PDF 表格还原、Excel 表格都靠它找表头，两边的规则要一致。

// 表头 / JSON 字段名 → 卡片的哪个字段。简体、繁体、日文界面的词典 App 导出来的列名都收在这里。
// （和 JS 版的列表一字不差）
const FRONT_KEYS: &[&str] = &[
    "front",
    "word",
    "term",
    "q",
    "question",
    "title",
    "name",
    "key",
    "headword",
    "vocab",
    "vocabulary",
    "expression",
    "entry",
    "lemma",
    "phrase",
    "kanji",
    "hanzi",
    "单词",
    "词",
    "词语",
    "词汇",
    "词条",
    "生词",
    "术语",
    "正面",
    "问题",
    "题目",
    "标题",
    "知识点",
    "名称",
    "概念",
    "原文",
    "英文",
    "英语",
    "日文",
    "日语",
    "韩文",
    "韩语",
    "汉字",
    "表达",
    "短语",
    "词组",
    "惯用语",
    "句型",
    "單詞",
    "單字",
    "詞彙",
    "詞條",
    "生詞",
    "漢字",
    "単語",
    "語彙",
    "見出し語",
    "見出し",
    "表記",
    "表達",
    "表現",
    "短語",
    "詞組",
    "慣用語",
    "慣用句",
    "熟語",
    "フレーズ",
];
const READING_KEYS: &[&str] = &[
    "reading",
    "pronunciation",
    "pron",
    "phonetic",
    "phonetics",
    "ipa",
    "kana",
    "hiragana",
    "furigana",
    "yomi",
    "yomigana",
    "pinyin",
    "zhuyin",
    "jyutping",
    "romaji",
    "romanization",
    "transcription",
    "发音",
    "读音",
    "读法",
    "假名",
    "音标",
    "拼音",
    "注音",
    "罗马音",
    "罗马字",
    "發音",
    "讀音",
    "讀法",
    "音標",
    "羅馬音",
    "発音",
    "読み",
    "読み方",
    "よみ",
    "よみがな",
    "ふりがな",
    "かな",
    "仮名",
    "振り仮名",
    "ローマ字",
];
const POS_KEYS: &[&str] = &[
    "pos",
    "part of speech",
    "word class",
    "词性",
    "词类",
    "詞性",
    "詞類",
    "品詞",
];
const BACK_KEYS: &[&str] = &[
    "back",
    "meaning",
    "meanings",
    "definition",
    "definitions",
    "def",
    "a",
    "answer",
    "translation",
    "trans",
    "desc",
    "description",
    "content",
    "value",
    "explanation",
    "interpretation",
    "gloss",
    "释义",
    "意思",
    "含义",
    "解释",
    "背面",
    "答案",
    "内容",
    "翻译",
    "译文",
    "中文",
    "中文释义",
    "中文意思",
    "中文翻译",
    "词义",
    "定义",
    "说明",
    "釋義",
    "解釋",
    "翻譯",
    "譯文",
    "詞義",
    "定義",
    "說明",
    "意味",
    "訳",
    "和訳",
    "翻訳",
    "日本語訳",
    "解釈",
    "語釈",
    "語義",
];
const EXAMPLE_KEYS: &[&str] = &[
    "example",
    "examples",
    "example sentence",
    "sentence",
    "sentences",
    "usage",
    "collocation",
    "collocations",
    "例句",
    "例子",
    "例文",
    "用例",
    "造句",
    "例",
    "范例",
    "範例",
    "用法",
    "搭配",
];
const NOTE_KEYS: &[&str] = &[
    "note", "notes", "tip", "hint", "remark", "remarks", "extra", "memo", "comment", "comments",
    "mnemonic", "备注", "笔记", "提示", "补充", "助记", "注释", "備註", "備考", "筆記", "註釋",
    "補充", "注釈", "メモ",
];
// 序号这类列不是卡片内容，直接丢掉
const SKIP_KEYS: &[&str] = &[
    "no", "no.", "#", "№", "id", "index", "seq", "序号", "序號", "编号", "編號", "番号",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Role {
    Front,
    Reading,
    Pos,
    Back,
    Example,
    Note,
    Skip,
}

/// 后面的覆盖前面的（和 JS 的 `new Map(ROLES.flatMap(…))` 一样）
static ROLE_BY_KEY: LazyLock<HashMap<&'static str, Role>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for (role, keys) in [
        (Role::Front, FRONT_KEYS),
        (Role::Reading, READING_KEYS),
        (Role::Pos, POS_KEYS),
        (Role::Back, BACK_KEYS),
        (Role::Example, EXAMPLE_KEYS),
        (Role::Note, NOTE_KEYS),
        (Role::Skip, SKIP_KEYS),
    ] {
        for key in keys {
            map.insert(*key, role);
        }
    }
    map
});

/// 列名规整：不分大小写，去掉括号里的补充说明、末尾的冒号星号和编号（「Word (JP)」「释义：」「例句1」），
/// 以及前面的语言名（「英文释义」）。
fn column_key(name: &str) -> String {
    static BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"[{JS_SPACE}]*[（(【\[][^（()）【】\[\]]*[)）】\]]$"
        ))
    });
    static TAIL_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"[{JS_SPACE}:：*＊]+$")));
    static NUMBER_RE: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"[{JS_SPACE}]*[0-9]{{1,2}}$")));
    // 列名前面的语言名：「英文释义」「日语例句」去掉它以后是认识的列名
    static LANGUAGE_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^(?:中文|汉语|漢語|英文|英语|英語|日文|日语|日語|日本語|韩文|韩语|韓文|韓語)の?")
    });
    let has = |key: &str| ROLE_BY_KEY.contains_key(key);
    let mut key = js::trim(name).to_lowercase();
    if has(&key) {
        return key;
    }
    key = BRACKET_RE.replace(&key, "").into_owned();
    key = TAIL_RE.replace(&key, "").into_owned();
    if has(&key) {
        return key;
    }
    let unnumbered = NUMBER_RE.replace(&key, "").into_owned();
    if js::len(&unnumbered) > 1 {
        key = unnumbered;
    }
    if has(&key) {
        return key;
    }
    let bare = LANGUAGE_PREFIX_RE.replace(&key, "").into_owned();
    if has(&bare) {
        bare
    } else {
        key
    }
}

fn role_of(name: &str) -> Option<Role> {
    ROLE_BY_KEY.get(column_key(name).as_str()).copied()
}

// 表头里认不出来的格子最多这么长；再长就是一句话，不是列名
const MAX_UNKNOWN_HEADER_CELL: usize = 20;

/// 这一行是不是表头（Excel 表格、PDF 表格还原时用它找表头）。
///
/// 算表头的条件：每一格都是认识的列名；或者认识的有两个以上、而且占多数（剩下的多半是「来源」「级别」
/// 这类卡片里没有对应字段的列）。另外要排除长得像表头的内容行：同一个字段既有英文列名又有中文列名，
/// 比如 "word,单词"、"answer,答案"——那是词汇表里的一行「单词 + 翻译」，只是这两个词碰巧都是列名。
pub fn is_header_row<S: AsRef<str>>(cells: &[S]) -> bool {
    static CJK_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"[\x{2E80}-\x{9FFF}\x{F900}-\x{FAFF}\x{3040}-\x{30FF}\x{AC00}-\x{D7AF}]")
    });
    let names: Vec<&str> = cells.iter().map(|c| js::trim(c.as_ref())).collect();
    let roles: Vec<Option<Role>> = names
        .iter()
        .map(|n| if n.is_empty() { None } else { role_of(n) })
        .collect();
    let filled = names.iter().filter(|n| !n.is_empty()).count();
    let known = roles.iter().filter(|r| r.is_some()).count();
    if known == 0 || (known < filled && !(known >= 2 && known as f64 >= filled as f64 * 0.6)) {
        return false;
    }
    if names
        .iter()
        .zip(&roles)
        .any(|(name, role)| role.is_none() && js::char_count(name) > MAX_UNKNOWN_HEADER_CELL)
    {
        return false;
    }

    let mut scripts: HashMap<Role, bool> = HashMap::new();
    for (name, role) in names.iter().zip(&roles) {
        let Some(role) = role.filter(|r| *r != Role::Skip) else {
            continue;
        };
        let cjk = CJK_NAME_RE.is_match(name);
        if scripts.get(&role).is_some_and(|&s| s != cjk) {
            return false;
        }
        scripts.insert(role, cjk);
    }

    // columnMap：正面 / 背面没对上的话，从没认出来的列里按顺序补
    let mut front = roles.iter().filter(|r| **r == Some(Role::Front)).count();
    let mut back = roles.iter().filter(|r| **r == Some(Role::Back)).count();
    let mut unclaimed = roles.iter().filter(|r| r.is_none()).count();
    if front == 0 && unclaimed > 0 {
        front += 1;
        unclaimed -= 1;
    }
    if back == 0 && unclaimed > 0 {
        back += 1;
    }
    // 只有备注、序号列的「表头」导不出任何卡片：那就不是表头
    front > 0 || back > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_number_like_js() {
        // 结果是拿 node 跑 String(Number(n.toPrecision(15))) 得来的
        assert_eq!(tidy_number(1_000_000_000_000_005.0), "1000000000000010");
        assert_eq!(tidy_number(-1_000_000_000_000_005.0), "-1000000000000010");
        assert_eq!(tidy_number(1_000_000_000_000_015.0), "1000000000000020");
        assert_eq!(tidy_number(2.5e-7), "2.5e-7");
        assert_eq!(
            tidy_number(123_456_789_012_345_680_000.0),
            "123456789012346000000"
        );
        assert_eq!(tidy_number(0.1 + 0.2), "0.3");
        assert_eq!(tidy_number(1e21 + 1.0), "1e+21");
        assert_eq!(tidy_number(5e-324), "5e-324");
    }
}
