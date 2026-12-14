//! 内置词表：四六级、考研、雅思、托福、日语 N5–N1……点一下就整份加成一个词库。
//!
//! 数据是 `scripts/gen-wordlists.mjs` 生成的两个 JSON（assets/wordlists/），编进应用里，不用联网：
//!   { "cards": [[正面, 读音, 背面, 备注], …], "lists": { "<词表>": [cards 里的下标, …] } }
//! 英语的来自 ECDICT（MIT），日语的来自 tanos.co.uk 的 JLPT 词表（CC BY，经 open-anki-jlpt-decks 整理，MIT），
//! 日语的中文释义是事先用 AI 翻好的。日语的「备注」放的是原表的英文释义：英文界面下拿它当背面。
//!
//! 英语词表的释义是中文的，英文界面下用不上，只列日语的。

use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::{json, Value};
use wr_core::i18n::{is_en, tr};

use crate::core::{Core, Reply};

const ENGLISH: &str = include_str!("../../assets/wordlists/english.json");
const JLPT: &str = include_str!("../../assets/wordlists/jlpt.json");

#[derive(Deserialize)]
struct Source {
    cards: Vec<[String; 4]>,
    lists: std::collections::HashMap<String, Vec<usize>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    English,
    Jlpt,
}

struct Entry {
    id: &'static str,
    kind: Kind,
    /// 在源文件 lists 里的名字
    key: &'static str,
    zh: &'static str,
    en: &'static str,
    /// 一句话说明，列表里名字下面那行小字
    zh_desc: &'static str,
    en_desc: &'static str,
}

const CATALOG: &[Entry] = &[
    Entry { id: "cet4", kind: Kind::English, key: "cet4", zh: "四级词汇（CET-4）", en: "", zh_desc: "大学英语四级", en_desc: "" },
    Entry { id: "cet6", kind: Kind::English, key: "cet6", zh: "六级词汇（CET-6）", en: "", zh_desc: "大学英语六级，大部分四级词也在里面", en_desc: "" },
    Entry { id: "kaoyan", kind: Kind::English, key: "ky", zh: "考研英语词汇", en: "", zh_desc: "全国硕士研究生入学考试", en_desc: "" },
    Entry { id: "ielts", kind: Kind::English, key: "ielts", zh: "雅思词汇（IELTS）", en: "", zh_desc: "", en_desc: "" },
    Entry { id: "toefl", kind: Kind::English, key: "toefl", zh: "托福词汇（TOEFL）", en: "", zh_desc: "", en_desc: "" },
    Entry { id: "gre", kind: Kind::English, key: "gre", zh: "GRE 词汇", en: "", zh_desc: "", en_desc: "" },
    Entry { id: "gaokao", kind: Kind::English, key: "gk", zh: "高考英语词汇", en: "", zh_desc: "", en_desc: "" },
    Entry { id: "zhongkao", kind: Kind::English, key: "zk", zh: "中考英语词汇", en: "", zh_desc: "", en_desc: "" },
    Entry { id: "jlpt-n5", kind: Kind::Jlpt, key: "N5", zh: "日语 N5 词汇", en: "JLPT N5 vocabulary", zh_desc: "日语能力考试 N5，最基础", en_desc: "Japanese-Language Proficiency Test, the easiest level" },
    Entry { id: "jlpt-n4", kind: Kind::Jlpt, key: "N4", zh: "日语 N4 词汇", en: "JLPT N4 vocabulary", zh_desc: "", en_desc: "" },
    Entry { id: "jlpt-n3", kind: Kind::Jlpt, key: "N3", zh: "日语 N3 词汇", en: "JLPT N3 vocabulary", zh_desc: "", en_desc: "" },
    Entry { id: "jlpt-n2", kind: Kind::Jlpt, key: "N2", zh: "日语 N2 词汇", en: "JLPT N2 vocabulary", zh_desc: "", en_desc: "" },
    Entry { id: "jlpt-n1", kind: Kind::Jlpt, key: "N1", zh: "日语 N1 词汇", en: "JLPT N1 vocabulary", zh_desc: "日语能力考试最高一级", en_desc: "The hardest level" },
];

fn source(kind: Kind) -> &'static Source {
    static ENGLISH_SRC: OnceLock<Source> = OnceLock::new();
    static JLPT_SRC: OnceLock<Source> = OnceLock::new();
    let (cell, text) = match kind {
        Kind::English => (&ENGLISH_SRC, ENGLISH),
        Kind::Jlpt => (&JLPT_SRC, JLPT),
    };
    cell.get_or_init(|| serde_json::from_str(text).expect("内置词表的 JSON 是生成的，应该总能解析"))
}

fn visible(entry: &Entry) -> bool {
    !is_en() || entry.kind == Kind::Jlpt
}

fn name(entry: &Entry) -> &'static str {
    tr(entry.zh, entry.en)
}

impl Core {
    /// 已经加过的那个词库：中文名、英文名都算（在中文界面加的，换成英文界面也认得出来）
    fn wordlist_deck(&self, entry: &Entry) -> Option<String> {
        self.library
            .decks()
            .iter()
            .find(|d| d.name == entry.zh || (!entry.en.is_empty() && d.name == entry.en))
            .map(|d| d.id.clone())
    }
}

/// 词表里的卡片，按界面语言挑背面
fn cards(entry: &Entry) -> Vec<Value> {
    let src = source(entry.kind);
    let en = is_en();
    src.lists
        .get(entry.key)
        .map(|indices| {
            indices
                .iter()
                .filter_map(|&i| src.cards.get(i))
                .map(|[front, reading, back, note]| match (entry.kind, en) {
                    // 英文界面：英文释义当背面
                    (Kind::Jlpt, true) => json!({ "front": front, "reading": reading, "back": note }),
                    // 中文界面：中文释义当背面，原表的英文释义放备注里，悬停卡片上能看到
                    (Kind::Jlpt, false) => json!({ "front": front, "reading": reading, "back": back, "note": note }),
                    (Kind::English, _) => json!({ "front": front, "reading": reading, "back": back }),
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Core {
    /// 给管理窗口列出能加的词表：分组、名字、多少个词、是不是已经有同名的词库了
    pub fn wordlists_catalog(&self) -> Value {
        let list: Vec<Value> = CATALOG
            .iter()
            .filter(|e| visible(e))
            .map(|e| {
                let existing = self.wordlist_deck(e);
                json!({
                    "id": e.id,
                    "group": match e.kind { Kind::English => tr("英语", "English"), Kind::Jlpt => tr("日语", "Japanese") },
                    "name": name(e),
                    "desc": tr(e.zh_desc, e.en_desc),
                    "count": source(e.kind).lists.get(e.key).map_or(0, Vec::len),
                    "deckId": existing,
                })
            })
            .collect();
        Value::Array(list)
    }

    /// 把一份词表整份加成一个新词库，回 { deckId, added }
    pub fn wordlists_add(&mut self, id: &str, reply: Reply) {
        let Some(entry) = CATALOG.iter().find(|e| e.id == id && visible(e)) else {
            return reply.err(tr("没有这个词表", "No such word list"));
        };
        // 已经有了就不再加一份（界面上也挡着，这里再保险一次）
        if let Some(deck_id) = self.wordlist_deck(entry) {
            return reply.ok(json!({ "deckId": deck_id, "added": 0 }));
        }
        let cards = cards(entry);
        let deck_id = self.library.create_deck(&json!({ "name": name(entry) })).id.clone();
        let lang = match entry.kind {
            Kind::English => "en-US",
            Kind::Jlpt => "ja-JP",
        };
        self.library.update_deck(&deck_id, &json!({ "lang": lang }));
        let result = self.library.add_cards(&deck_id, &Value::Array(cards), false);
        self.after_library_change();
        reply.ok(json!({ "deckId": deck_id, "added": result.added }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_list_has_words() {
        for e in CATALOG {
            let src = source(e.kind);
            let list = src.lists.get(e.key).unwrap_or_else(|| panic!("{} 没有词", e.id));
            assert!(list.len() > 500, "{} 只有 {} 个词", e.id, list.len());
            for &i in list {
                let [front, _, back, _] = &src.cards[i];
                assert!(!front.is_empty(), "{} 第 {i} 个词没有正面", e.id);
                // 释义里得有中文，不能只剩个「n. 」
                assert!(back.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "{} 的「{front}」释义是「{back}」", e.id);
            }
        }
    }

    #[test]
    fn jlpt_cards_carry_both_meanings() {
        let src = source(Kind::Jlpt);
        let i = src.cards.iter().position(|c| c[0] == "学生").expect("N5 里有「学生」");
        assert_eq!(src.cards[i][1], "がくせい");
        assert!(!src.cards[i][3].is_empty(), "备注里是英文释义");
    }
}
