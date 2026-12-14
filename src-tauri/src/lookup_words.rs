//! 自带查词页面（`src/renderer/lookup/`）要的两件事：查一个词、把词收藏进词库。
//! 阅读带旁边的小窗（lookup.rs 转过来的 explain / save 消息）、读书页的「正文」（管理窗口的 lookupExplain / lookupSave）、
//! 划词查词的小窗（select.rs）都走这里。
//!
//! 查词：查 macOS 自带的词典（dict.rs，不联网、不花钱）。2026-12-15 用户定的：AI 功能全部去掉，只用词典。
//! 收藏：每本书一个词库，叫「书名 生词」，没有就新建；卡片的正面是词，背面是释义，例句是书里那一句，备注是词典原文。

use std::thread;

use serde_json::{json, Value};
use wr_core::dict::worth_looking;
use wr_core::i18n::tr;
use wr_core::save::{clean_save, deck_names, word_deck_names, SaveRequest};
use wr_core::speech_text::is_speech_lang;

use crate::core::Core;
use crate::dict;

impl Core {
    /// 查一个词。data 是页面发来的（还没核对），用的是里面的 term。
    /// done 在 core 线程上拿到 `{ ok: true, dict: [词条…], term: 实际查的词 }` 或 `{ ok: false, error: 给用户看的话 }`。
    pub fn lookup_term(&mut self, data: &Value, done: impl FnOnce(&mut Core, Value) + Send + 'static) {
        let term = data.get("term").and_then(Value::as_str).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        if term.is_empty() {
            return done(self, json!({ "ok": false, "error": tr("没有选中要查的词。", "Nothing is selected to look up.") }));
        }
        if !worth_looking(&term) {
            return done(self, json!({ "ok": false, "error": tr("选得太长了，词典只查得了单词和短语。", "That’s too long. The dictionary can only look up words and short phrases.") }));
        }
        let sentence = data.get("sentence").and_then(Value::as_str).unwrap_or_default().chars().take(1000).collect::<String>();
        let tx = self.tx.clone();
        let spawned = thread::Builder::new().name("lookup-dict".into()).spawn(move || {
            // 日语动词这类：点中的是切开的一截，系统在句子里能认出整个词（見 dict::lookup_in）
            let (looked, entries) = dict::lookup_in(&term, &sentence);
            let answer = if entries.is_empty() {
                json!({ "ok": false, "error": tr(
                    &format!("词典里没查到「{term}」。在「词典」应用的设置里多勾几本词典（比如英汉、日汉），能查到的会多一些。"),
                    &format!("“{term}” isn’t in your dictionaries. Turn on more dictionaries in the Dictionary app’s settings to find more words."),
                ) })
            } else {
                // term：实际查的词（比点中的长时，卡片标题、收藏都用它）
                json!({ "ok": true, "dict": entries, "term": looked })
            };
            tx.call(move |core| done(core, answer));
        });
        if spawned.is_err() {
            eprintln!("[lookup] 开不了线程");
        }
    }

    /// 收藏一个词：放进这本书的生词词库（没有就新建，朗读语言设成书的语言）。
    /// 回 `{ ok, added, term, deck }`：added = false 是这个词库里已经有了。
    pub fn save_term(&mut self, data: &Value) -> Value {
        let Some(save) = clean_save(data) else { return json!({ "ok": false }) };
        let names = deck_names(&save.book_title);
        self.save_card(&names, is_speech_lang(&save.lang).then_some(save.lang.clone()), save)
    }

    /// 划词查词里收藏：放进「生词本」。里面什么语言的词都有，朗读语言留着「自动识别」。
    pub fn save_word(&mut self, data: &Value) -> Value {
        let Some(save) = clean_save(data) else { return json!({ "ok": false }) };
        self.save_card(&word_deck_names(), None, save)
    }

    fn save_card(&mut self, names: &[String; 2], lang: Option<String>, save: SaveRequest) -> Value {
        let existing = names.iter().find_map(|n| self.library.decks().iter().find(|d| &d.name == n).map(|d| (d.id.clone(), d.name.clone())));
        let (deck_id, name) = match existing {
            Some(found) => found,
            None => {
                let name = names[0].clone();
                let id = self.library.create_deck(&json!({ "name": name })).id.clone();
                if let Some(lang) = lang {
                    self.library.update_deck(&id, &json!({ "lang": lang }));
                }
                (id, name)
            }
        };
        let term = save.card["front"].clone();
        let result = self.library.add_cards(&deck_id, &json!([save.card]), true);
        self.after_library_change();
        json!({ "ok": true, "added": result.added > 0, "term": term, "deck": name })
    }

    /// 生词本里有哪些词（划词查词的页面给它们带上底色、点亮星号）
    pub fn saved_words(&self) -> Vec<String> {
        self.fronts_in(&word_deck_names())
    }

    /// 这本书收藏过哪些词（页面给它们带上底色）
    pub fn saved_terms(&self, book_title: &str) -> Vec<String> {
        self.fronts_in(&deck_names(book_title))
    }

    fn fronts_in(&self, names: &[String; 2]) -> Vec<String> {
        self.library
            .decks()
            .iter()
            .find(|d| names.contains(&d.name))
            .map(|deck| deck.cards.iter().map(|c| c.front.clone()).collect())
            .unwrap_or_default()
    }
}
