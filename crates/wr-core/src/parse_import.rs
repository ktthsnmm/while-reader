//! 导入解析里主进程用到的那一部分（原 `src/shared/parse-import.js`）：JSON 输入的 `parseImport`、`cardsToCsv`、`deckToJson`。
//!
//! 收件箱的文件、第一次运行时放进去的示例词库（`assets/samples/*.json`）都是 JSON，走的是这里。
//! 分隔文本、CSV、Markdown、问答体、Anki 导出这些只有页面的导入预览用，还是页面那边的 JS 在解析，这里不移植：
//! 交来的文字不是 JSON 时 [`parse_import`] 返回 None（JS 版会去按文本猜）。

use std::collections::HashSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::js;
use crate::library::Card;
use crate::pitch::clean_accent_str;

use self::js_extra::{js_key_order, number_to_string};

const MAX_FRONT: usize = 200;
const MAX_READING: usize = 200;
const MAX_BACK: usize = 2000;
const MAX_EXAMPLE: usize = 1000;
const MAX_NOTE: usize = 2000;
pub const MAX_CARDS_PER_IMPORT: usize = 50000;

// 表头 / JSON 字段名 → 卡片的哪个字段。简体、繁体、日文界面的词典 App 导出来的列名都收在这里。
// （和 JS 版的列表一字不差：JSON 对象的字段名按这个顺序去找）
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

/// `{ "name": …, "cards": [...] }` 里装卡片列表的键，按这个顺序找第一个是数组的
const LIST_KEYS: &[&str] = &[
    "cards", "items", "words", "data", "list", "entries", "notes",
];

/// JS 正则里 `\s` 认的空白，写成字符类的内容（Rust 的 `\s` 认的不一样）
const WS: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

// "abandon [əˈbændən] v. 放弃"：紧跟在单词后面的音标是读音，不是释义
static LEADING_IPA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(\[[^\]]{{1,60}}\]|/[^/{WS}][^/]{{0,58}}/)[{WS}]+([^{WS}](?s:.*))$"
    ))
    .expect("ipa split regex")
});
static IPA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\[/][A-Za-z\x{C0}-\x{24F}\x{250}-\x{2FF}\x{300}-\x{36F}\x{370}-\x{3FF} .,'’()\-:]+[\]/]$")
        .expect("ipa regex")
});
/// 方括号里是词性（「[v.]」）时不当成音标
static BRACKET_POS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\[/][A-Za-z]{1,6}\.[\]/]$").expect("pos regex"));
static EXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.([A-Za-z0-9]+)$").expect("ext regex"));
static DIR_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^\n\r\x{2028}\x{2029}]*[\\/]").expect("dir regex"));
static SPACES_TABS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").expect("re"));
static MANY_NEWLINES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").expect("re"));

/// 一张卡片：正面（单词）、读音（假名 / 音标 / 拼音）、背面（释义）、例句、备注。除正面外都可以为空。
/// 日语词还可以带音调；没有音调的卡片上不留这个字段。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ParsedCard {
    pub front: String,
    pub reading: String,
    pub back: String,
    pub example: String,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

/// 解析结果，字段和 JS 版一样。这里只有 JSON 输入，所以 format 总是 "json"、delimiter 总是 null。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseResult {
    pub cards: Vec<ParsedCard>,
    pub format: &'static str,
    pub delimiter: Option<String>,
    pub duplicates: usize,
    pub truncated: bool,
    pub deck_name: String,
}

/// 还没规整的一张卡片（JS 里那些 `{ front, back, … }` 临时对象；没给的字段是空串）
#[derive(Default)]
struct RawCard {
    front: String,
    reading: String,
    back: String,
    example: String,
    note: String,
    accent: String,
}

/// `parseImport(text, { fileName })`，只管 JSON：文件名以 .json 结尾、或者内容以 `[` / `{` 开头时按 JSON 解析。
/// 不是 JSON（JS 版会接着按文本去猜）时返回 None。
pub fn parse_import(text: &str, file_name: &str) -> Option<ParseResult> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let src = text.replace("\r\n", "\n").replace('\r', "\n");
    let ext = file_ext(file_name);
    let looks_like_json = src.trim_start_matches(js::is_space).starts_with(['[', '{']);
    if ext != "json" && !looks_like_json {
        return None;
    }
    let value: Value = serde_json::from_str(&src).ok()?;
    Some(parse_import_value(&value, file_name))
}

/// 已经是解析好的 JSON 时用这个（收件箱先自己 `JSON.parse` 过一遍）。结果和 [`parse_import`] 一样。
pub fn parse_import_value(value: &Value, file_name: &str) -> ParseResult {
    let mut result = ParseResult {
        cards: Vec::new(),
        format: "json",
        delimiter: None,
        duplicates: 0,
        truncated: false,
        deck_name: String::new(),
    };
    let raw = cards_from_json(value, &mut result.deck_name);

    let mut seen: HashSet<String> = HashSet::new();
    for item in raw {
        let Some(card) = normalize_card(&item) else {
            continue;
        };
        let key = format!("{}\u{0}{}", card.front, card.back);
        if seen.contains(&key) {
            result.duplicates += 1;
            continue;
        }
        seen.insert(key);
        if result.cards.len() >= MAX_CARDS_PER_IMPORT {
            result.truncated = true;
            break;
        }
        result.cards.push(card);
    }
    if result.deck_name.is_empty() && !file_name.is_empty() {
        let base = DIR_PREFIX_RE.replace(file_name, "");
        let base = EXT_RE.replace(&base, "");
        result.deck_name = js::trim(&base).to_string();
    }
    result
}

/// 文件名的扩展名，小写（没有就是空串）
fn file_ext(file_name: &str) -> String {
    EXT_RE
        .captures(file_name)
        .map(|c| c[1].to_ascii_lowercase())
        .unwrap_or_default()
}

// ───────────────────────── JSON ─────────────────────────

fn cards_from_json(value: &Value, deck_name: &mut String) -> Vec<RawCard> {
    let mut out = Vec::new();
    match value {
        Value::Array(items) => {
            for item in items {
                push_item(item, &mut out);
            }
        }
        Value::Object(map) => {
            if let Some(Value::Array(decks)) = map.get("decks") {
                for deck in decks {
                    out.extend(cards_from_json(deck, deck_name));
                }
                deck_name.clear();
                return out;
            }
            let list = LIST_KEYS.iter().find_map(|k| match map.get(*k) {
                Some(Value::Array(list)) => Some(list),
                _ => None,
            });
            if let Some(list) = list {
                // value.name ?? value.title ?? value.deck
                let name = ["name", "title", "deck"]
                    .iter()
                    .find_map(|k| map.get(*k).filter(|v| !v.is_null()));
                if let Some(Value::String(name)) = name {
                    if deck_name.is_empty() {
                        *deck_name = js::trim(name).to_string();
                    }
                }
                for item in list {
                    push_item(item, &mut out);
                }
            } else {
                // { "abandon": "放弃", ... }
                for (key, val) in js_key_order(map.iter()) {
                    out.push(RawCard {
                        front: key.clone(),
                        back: flatten(val),
                        ..RawCard::default()
                    });
                }
            }
        }
        _ => {}
    }
    out
}

fn push_item(item: &Value, out: &mut Vec<RawCard>) {
    match item {
        Value::String(s) => out.push(RawCard {
            front: s.clone(),
            ..RawCard::default()
        }),
        Value::Number(n) => out.push(RawCard {
            front: number_to_string(n.as_f64().unwrap_or(f64::NAN)),
            ..RawCard::default()
        }),
        Value::Array(cells) => out.push(row_by_position(cells.iter().map(flatten).collect())),
        Value::Object(obj) => out.push(card_from_object(obj)),
        // null 不要；true / false 也不收（JS 版对布尔值什么都不做）
        Value::Null | Value::Bool(_) => {}
    }
}

/// 没有表头时按位置来：第一列正面，第二列背面，其余并进备注。
fn row_by_position(row: Vec<String>) -> RawCard {
    let note = row
        .iter()
        .skip(2)
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut it = row.into_iter();
    RawCard {
        front: it.next().unwrap_or_default(),
        back: it.next().unwrap_or_default(),
        note,
        ..RawCard::default()
    }
}

fn card_from_object(obj: &Map<String, Value>) -> RawCard {
    // 字段名不分大小写、两头的空白不算。同一个名字出现两次时用后面那个（位置算前面那个的，和 JS 的 Map 一样）
    let mut lower: IndexMap<String, &String> = IndexMap::new();
    for (k, _) in js_key_order(obj.iter()) {
        lower.insert(js::trim(k).to_lowercase(), k);
    }
    let mut take = |keys: &[&str]| -> String {
        for k in keys {
            if let Some(actual) = lower.get(*k) {
                let v = &obj[actual.as_str()];
                if !v.is_null() && v.as_str() != Some("") {
                    lower.shift_remove(*k);
                    return flatten(v);
                }
            }
        }
        String::new()
    };
    let mut front = take(FRONT_KEYS);
    let reading = take(READING_KEYS);
    // 音调只认这一个字段名：它是给程序之间传数据用的（收件箱、导出再导入），不去猜别的写法
    let accent = take(&["accent"]);
    let pos = take(POS_KEYS);
    let mut back = take(BACK_KEYS);
    let example = take(EXAMPLE_KEYS);
    let mut note = take(NOTE_KEYS);
    // 词性放在释义前面："v. 放弃"
    if !pos.is_empty() {
        back = if back.is_empty() {
            pos
        } else {
            format!("{pos} {back}")
        };
    }
    if front.is_empty() {
        // 字段名认不出来：按出现顺序取前三个文本字段（序号之类的不算）
        for key in SKIP_KEYS {
            lower.shift_remove(*key);
        }
        let mut rest = lower
            .values()
            .map(|k| flatten(&obj[k.as_str()]))
            .filter(|s| !s.is_empty());
        front = rest.next().unwrap_or_default();
        if back.is_empty() {
            back = rest.next().unwrap_or_default();
        }
        if note.is_empty() {
            note = rest.next().unwrap_or_default();
        }
    }
    RawCard {
        front,
        reading,
        back,
        example,
        note,
        accent,
    }
}

/// 任意 JSON 值压成一段文字：数组用「；」连，对象把各个值用空格连。
fn flatten(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => items
            .iter()
            .map(flatten)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("；"),
        Value::Object(map) => js_key_order(map.iter())
            .into_iter()
            .map(|(_, v)| flatten(v))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    }
}

// ───────────────────────── 规整 ─────────────────────────

fn limit(s: String, max: usize) -> String {
    if js::len(&s) > max {
        format!("{}…", js::slice(&s, max - 1))
    } else {
        s
    }
}

/// 不间断空格、全角空格换成普通空格，再去掉两头的空白
fn clean(value: &str) -> String {
    js::trim(&value.replace(['\u{A0}', '\u{3000}'], " ")).to_string()
}

fn multiline(value: &str) -> String {
    let s = clean(value);
    let s = SPACES_TABS_RE.replace_all(&s, " ");
    MANY_NEWLINES_RE.replace_all(&s, "\n\n").into_owned()
}

fn normalize_card(item: &RawCard) -> Option<ParsedCard> {
    let mut front = js::collapse_spaces(&clean(&item.front));
    let mut reading = js::collapse_spaces(&clean(&item.reading));
    let mut back = multiline(&item.back);
    let example = multiline(&item.example);
    let note = multiline(&item.note);
    if front.is_empty() && !back.is_empty() {
        front = js::collapse_spaces(&back);
        back = String::new();
    }
    if front.is_empty() {
        return None;
    }

    // "abandon [əˈbændən] v. 放弃"：紧跟在单词后面的音标是读音，不是释义
    if reading.is_empty() && front.starts_with(|c: char| c.is_ascii_alphabetic()) {
        if let Some(m) = LEADING_IPA_RE.captures(&back) {
            if IPA_RE.is_match(&m[1]) && !BRACKET_POS_RE.is_match(&m[1]) {
                reading = m[1].to_string();
                back = m[2].to_string();
            }
        }
    }
    let accent = clean_accent_str(&item.accent);
    Some(ParsedCard {
        front: limit(front, MAX_FRONT),
        reading: limit(reading, MAX_READING),
        back: limit(back, MAX_BACK),
        example: limit(example, MAX_EXAMPLE),
        note: limit(note, MAX_NOTE),
        accent: (!accent.is_empty()).then_some(accent),
    })
}

// ───────────────────────── 导出 ─────────────────────────

const EXPORT_FIELDS: [&str; 5] = ["front", "reading", "back", "example", "note"];

fn export_fields(c: &Card) -> [&str; 5] {
    [&c.front, &c.reading, &c.back, &c.example, &c.note]
}

/// 带 BOM 的 UTF-8 CSV，Excel 直接打开不会乱码；表头能被导入逻辑认出来。
pub fn cards_to_csv(cards: &[Card]) -> String {
    let esc = |s: &str| {
        if s.contains(['"', ',', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut lines = vec![EXPORT_FIELDS.join(",")];
    for c in cards {
        lines.push(export_fields(c).map(esc).join(","));
    }
    format!("\u{FEFF}{}\r\n", lines.join("\r\n"))
}

#[derive(Serialize)]
struct ExportCard<'a> {
    front: &'a str,
    reading: &'a str,
    back: &'a str,
    example: &'a str,
    note: &'a str,
    // 音调只有日语词才有，有的才写出来
    #[serde(skip_serializing_if = "Option::is_none")]
    accent: Option<&'a str>,
}

#[derive(Serialize)]
struct ExportDeck<'a> {
    app: &'static str,
    version: i64,
    name: &'a str,
    cards: Vec<ExportCard<'a>>,
}

/// 导出词库的 JSON（缩进两格，和 JS 的 `JSON.stringify(…, null, 2)` 一样）
pub fn deck_to_json(name: &str, cards: &[Card]) -> String {
    let deck = ExportDeck {
        app: "while-reader",
        version: 1,
        name,
        cards: cards
            .iter()
            .map(|c| ExportCard {
                front: &c.front,
                reading: &c.reading,
                back: &c.back,
                example: &c.example,
                note: &c.note,
                accent: c.accent.as_deref().filter(|a| !a.is_empty()),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&deck).unwrap_or_default()
}

/// 照着 JS 语义写的几个小工具，词库、收件箱、Touch Bar 等模块也在用。
/// （按理应该放进 `crate::js`，按分工那个文件这次不改，先放在这里。）
pub mod js_extra {
    use serde_json::Value;

    /// `Number.prototype.toString()`：整数不带小数点，很大、很小的数用 `1e+21`、`1e-7` 这种写法。
    pub fn number_to_string(n: f64) -> String {
        if n.is_nan() {
            return "NaN".to_string();
        }
        if n == 0.0 {
            return "0".to_string();
        }
        if n.is_infinite() {
            return if n > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
        }
        // Rust 的 {:e} 给的是能原样读回来的最短写法，和 JS 取的数字一样，只是摆法不同
        let sci = format!("{:e}", n.abs());
        let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
        let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
        let k = digits.len() as i64;
        let point = exp.parse::<i64>().unwrap_or(0) + 1;
        let body = if k <= point && point <= 21 {
            format!("{digits}{}", "0".repeat((point - k) as usize))
        } else if 0 < point && point <= 21 {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        } else if -6 < point && point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else {
            let e = point - 1;
            let sign = if e >= 0 { '+' } else { '-' };
            if k == 1 {
                format!("{digits}e{sign}{}", e.abs())
            } else {
                format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs())
            }
        };
        if n < 0.0 {
            format!("-{body}")
        } else {
            body
        }
    }

    /// `String(value)`
    pub fn js_string(value: &Value) -> String {
        match value {
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => s.clone(),
            // [1, [2, 3], null].toString() === '1,2,3,'
            Value::Array(items) => items
                .iter()
                .map(|v| match v {
                    Value::Null => String::new(),
                    other => js_string(other),
                })
                .collect::<Vec<_>>()
                .join(","),
            Value::Object(_) => "[object Object]".to_string(),
        }
    }

    /// JS 的真假：null、false、0、空串是假的；对象、数组（哪怕是空的）是真的。
    pub fn truthy(value: &Value) -> bool {
        match value {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
            Value::String(s) => !s.is_empty(),
            Value::Array(_) | Value::Object(_) => true,
        }
    }

    /// `String(value || '')`
    pub fn js_string_or_empty(value: Option<&Value>) -> String {
        match value {
            Some(v) if truthy(v) => js_string(v),
            _ => String::new(),
        }
    }

    /// 键是不是 JS 里的「数组下标」（"0"、"12"，不带前导零，小于 2³²−1）
    pub fn array_index(key: &str) -> Option<u32> {
        if key.is_empty() || key.len() > 10 || !key.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if key.len() > 1 && key.starts_with('0') {
            return None;
        }
        let n: u64 = key.parse().ok()?;
        u32::try_from(n).ok().filter(|n| *n != u32::MAX)
    }

    /// JS 对象的键的顺序（`Object.keys`、`Object.entries`、`JSON.stringify` 都是这样）：
    /// 像数组下标的键排在最前面、按数值从小到大，其余的按加进去的顺序。
    pub fn js_key_order<'a, V>(
        entries: impl Iterator<Item = (&'a String, V)>,
    ) -> Vec<(&'a String, V)> {
        let mut indexed: Vec<(u32, (&'a String, V))> = Vec::new();
        let mut rest: Vec<(&'a String, V)> = Vec::new();
        for (k, v) in entries {
            match array_index(k) {
                Some(i) => indexed.push((i, (k, v))),
                None => rest.push((k, v)),
            }
        }
        indexed.sort_by_key(|(i, _)| *i);
        indexed.into_iter().map(|(_, e)| e).chain(rest).collect()
    }
}
