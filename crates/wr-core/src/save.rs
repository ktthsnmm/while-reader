//! 查词页面（`src/renderer/lookup/`）收藏生词：页面发来的消息核对成我们认得的样子、做成一张卡片、决定放进哪个词库。
//! 查词本身是查系统词典（`src-tauri/src/dict.rs`）。

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::js;
use crate::pitch::clean_accent_str;

/// 页面发来的东西的长度上限
const TERM_MAX: usize = 200;
const TITLE_MAX: usize = 200;
const ID_MAX: usize = 40;

static LANG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$").expect("lang regex"));
static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").expect("id regex"));

/// 消息的编号（页面拿它对上回答）：只许字母、数字、横线、下划线，不长于 40
pub fn clean_id(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(id)) if id.len() <= ID_MAX && ID_RE.is_match(id) => Some(id.clone()),
        _ => None,
    }
}

/// 书的语言（'ja-JP' 这种），不像的话是空字符串
pub fn clean_lang(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(lang)) if LANG_RE.is_match(lang) => lang.clone(),
        _ => String::new(),
    }
}

fn book_title(data: &Value) -> String {
    js::text(data.get("book").and_then(|b| b.get("title")), TITLE_MAX)
}

/// 空白（换行、全角空格……）并成一个空格
fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn field(data: &Value, key: &str, max: usize) -> String {
    squash(&js::text(data.get(key), max))
}

/// 收藏：页面发来的 save `{ book: { title }, lang, term, reading, accent, meaning, explanation, sentence }`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveRequest {
    pub book_title: String,
    pub lang: String,
    /// 卡片内容（`clean_card_input` 认得的样子）
    pub card: Value,
}

/// 没有词就是 None。卡片：正面是词，读音、音调照页面给的，背面是释义，例句是书里那一句，备注是解释。
pub fn clean_save(data: &Value) -> Option<SaveRequest> {
    let term = field(data, "term", TERM_MAX);
    if term.is_empty() {
        return None;
    }
    let accent = clean_accent_str(&js::text(data.get("accent"), 40));
    let mut card = json!({
        "front": term,
        "reading": field(data, "reading", 200),
        "back": field(data, "meaning", 2000),
        "example": field(data, "sentence", 1000),
        "note": js::text(data.get("explanation"), 2000),
    });
    if !accent.is_empty() {
        card["accent"] = json!(accent);
    }
    Some(SaveRequest { book_title: book_title(data), lang: clean_lang(data.get("lang")), card })
}

/// 收藏的词放进哪个词库：每本书一个，叫「书名 生词」（英文界面叫「书名 words」）
pub fn deck_name(book_title: &str) -> String {
    deck_name_for(crate::i18n::is_en(), book_title)
}

/// 同上，语言由参数给
pub fn deck_name_for(en: bool, book_title: &str) -> String {
    let title = squash(book_title);
    if title.is_empty() {
        return if en { "Reading words" } else { "读书生词" }.to_string();
    }
    let title = js::slice(&title, 74);
    if en {
        format!("{title} words")
    } else {
        format!("{title} 生词")
    }
}

/// 这本书的生词词库可能叫的名字：先是当前语言的，再是另一种语言的（换过界面语言的话，接着用原来那个词库）
pub fn deck_names(book_title: &str) -> [String; 2] {
    let en = crate::i18n::is_en();
    [deck_name_for(en, book_title), deck_name_for(!en, book_title)]
}

/// 划词查词收藏的词放进哪个词库（英文界面叫 My words）。先是当前语言的名字，再是另一种语言的
pub fn word_deck_names() -> [String; 2] {
    let (zh, en) = ("生词本".to_string(), "My words".to_string());
    if crate::i18n::is_en() {
        [en, zh]
    } else {
        [zh, en]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain() {
        assert_eq!(clean_id(Some(&json!("x-1_2"))), Some("x-1_2".into()));
        assert_eq!(clean_id(Some(&json!("a b"))), None);
        assert_eq!(clean_id(Some(&json!("x".repeat(41)))), None);
        assert_eq!(clean_id(Some(&json!(3))), None);
        assert_eq!(clean_id(None), None);
    }

    #[test]
    fn save_makes_a_card() {
        let data = json!({ "book": { "title": "雪国" }, "lang": "ja-JP", "term": "抜ける", "reading": "ぬける", "accent": "0", "meaning": "穿过", "explanation": "这里是穿过隧道。", "sentence": "トンネルを抜けると雪国であった。" });
        let save = clean_save(&data).unwrap();
        assert_eq!(save.book_title, "雪国");
        assert_eq!(
            save.card,
            json!({ "front": "抜ける", "reading": "ぬける", "back": "穿过", "example": "トンネルを抜けると雪国であった。", "note": "这里是穿过隧道。", "accent": "0" })
        );
        assert!(clean_save(&json!({ "meaning": "x" })).is_none());
        // 没有音调就不带这个字段
        assert!(clean_save(&json!({ "term": "cat" })).unwrap().card.get("accent").is_none());
    }

    #[test]
    fn deck_is_named_after_the_book() {
        assert_eq!(deck_name(" 雪国 "), "雪国 生词");
        assert_eq!(deck_name(""), "读书生词");
        assert_eq!(deck_name(&"长".repeat(100)).chars().count(), 77);
    }
}
