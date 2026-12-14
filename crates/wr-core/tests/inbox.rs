//! 对应 test/inbox.test.js
//!
//! Rust 版的 Inbox 不监听目录、也不开定时器（由应用监听 inbox/ 再调 drain），所以下面两条改了写法：
//!   「start 之后放进来的文件会被自动收走」：改成 start 之后放进文件（先写 .tmp 再改名），调一次 drain 就收走；
//!   「文件监听漏掉的，兜底扫描会收走」：没有移植——兜底扫描就是应用每隔 RESCAN_MS 调一次 drain，
//!     对 Inbox 来说和上一条是同一件事。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tempfile::TempDir;
use wr_core::defaults::state as STATE;
use wr_core::inbox::{Inbox, FEATURES_FILE};
use wr_core::library::Library;

/// 一个临时数据目录里的词库和收件箱
struct Env {
    library: Library,
    inbox: Inbox,
    dir: PathBuf,
    _tmp: TempDir,
}

fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let mut library = Library::new(tmp.path());
    library.load();
    let dir = tmp.path().join("inbox");
    fs::create_dir(&dir).unwrap();
    Env {
        library,
        inbox: Inbox::new(&dir),
        dir,
        _tmp: tmp,
    }
}

impl Env {
    fn drop(&self, name: &str, content: Value) {
        fs::write(self.dir.join(name), content.to_string()).unwrap();
    }

    fn drop_raw(&self, name: &str, content: &str) {
        fs::write(self.dir.join(name), content).unwrap();
    }

    fn drain(&mut self) -> Value {
        serde_json::to_value(self.inbox.drain(&mut self.library)).unwrap()
    }

    fn create_deck(&mut self, input: Value) -> String {
        self.library.create_deck(&input).id.clone()
    }

    /// 加卡片，返回新卡片的 id
    fn add_cards(&mut self, deck_id: &str, inputs: Value) -> Vec<String> {
        self.library
            .add_cards(deck_id, &inputs, false)
            .cards
            .into_iter()
            .map(|c| c.id)
            .collect()
    }

    fn deck_names(&self) -> Vec<String> {
        self.library
            .decks()
            .iter()
            .map(|d| d.name.clone())
            .collect()
    }

    fn deck_sizes(&self) -> Vec<(String, usize)> {
        self.library
            .decks()
            .iter()
            .map(|d| (d.name.clone(), d.cards.len()))
            .collect()
    }

    fn fronts_and_backs(&self, deck_id: &str) -> Vec<(String, String)> {
        self.library
            .deck(deck_id)
            .unwrap()
            .cards
            .iter()
            .map(|c| (c.front.clone(), c.back.clone()))
            .collect()
    }

    fn has_progress(&self, card_id: &str) -> bool {
        self.library.progress().cards.contains_key(card_id)
    }
}

/// 目录里的文件名（排好序）
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn card() -> Value {
    json!({ "front": "欠席扱い", "reading": "けっせきあつかい", "back": "按缺席处理", "example": "欠席扱いになる。/会被算作缺席", "note": "【名詞】" })
}

fn s(text: &str) -> String {
    text.to_string()
}

fn fb(front: &str, back: &str) -> (String, String) {
    (s(front), s(back))
}

/// 收件箱：收进同名词库，收完删掉文件
#[test]
fn collects_into_deck_with_same_name() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.drop("a.json", json!({ "name": "课堂播放器", "cards": [card()] }));

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 1, "skipped": 0, "removed": 0 }])
    );
    assert_eq!(env.library.decks().len(), 1);
    let saved = &env.library.deck(&deck).unwrap().cards[0];
    let mut saved = serde_json::to_value(saved).unwrap();
    saved.as_object_mut().unwrap().remove("id");
    assert_eq!(saved, card());
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：没有同名词库就新建
#[test]
fn creates_missing_deck() {
    let mut env = setup();
    env.drop("a.json", json!({ "name": "课堂播放器", "cards": [card()] }));

    env.drain();
    assert_eq!(env.deck_sizes(), [(s("课堂播放器"), 1)]);
}

/// 收件箱：正面相同的跳过，已有卡片不被改动
#[test]
fn skips_existing_fronts() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.add_cards(
        &deck,
        json!([{ "front": "欠席扱い", "back": "我自己改过的释义" }]),
    );
    env.drop(
        "a.json",
        json!({ "name": "课堂播放器", "cards": [card(), { "front": "減点", "back": "扣分" }] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 1, "skipped": 1, "removed": 0 }])
    );
    assert_eq!(
        env.fronts_and_backs(&deck),
        [fb("欠席扱い", "我自己改过的释义"), fb("減点", "扣分")]
    );
}

/// 收件箱：坏文件改名留着，不影响别的文件；没写完的 .tmp 不碰
#[test]
fn bad_files_are_renamed() {
    let mut env = setup();
    env.drop_raw("1-bad.json", "{ 这不是 JSON");
    env.drop(
        "2-good.json",
        json!({ "name": "课堂播放器", "cards": [card()] }),
    );
    env.drop_raw(
        "3-writing.json.tmp",
        r#"{"name":"课堂播放器","cards":[{"front":"写了一半"#,
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "2-good.json", "deck": "课堂播放器", "added": 1, "skipped": 0, "removed": 0 }])
    );
    assert_eq!(env.library.decks()[0].cards.len(), 1);
    assert_eq!(files(&env.dir), ["1-bad.json.bad", "3-writing.json.tmp"]);
    // 坏文件不会被反复重试
    assert_eq!(env.drain(), json!([]));
}

/// 收件箱：没有卡片的文件直接清掉，不新建空词库
#[test]
fn empty_file_creates_nothing() {
    let mut env = setup();
    env.drop("a.json", json!({ "name": "课堂播放器", "cards": [] }));

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 0, "skipped": 0, "removed": 0 }])
    );
    assert_eq!(env.library.decks().len(), 0);
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：remove 删掉正面相同的卡片和它的学习进度，别的词库不受影响
#[test]
fn remove_deletes_cards_and_progress() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    let other = env.create_deck(json!({ "name": "新词库" }));
    let ids = env.add_cards(
        &deck,
        json!([{ "front": "減点", "back": "扣分" }, { "front": "Fellow", "back": "同胞" }]),
    );
    let (kept, gone) = (&ids[0], &ids[1]);
    env.add_cards(
        &other,
        json!([{ "front": "fellow", "back": "别的词库里同名的词" }]),
    );
    env.library.mark_card(gone, STATE::FAMILIAR);
    assert!(env.has_progress(gone));
    // 只有删除指令、没有 cards 的文件；正面不区分大小写；不存在的词直接忽略
    env.drop(
        "a.json",
        json!({ "name": "课堂播放器", "remove": ["fellow", "不存在的词", 42] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 0, "skipped": 0, "removed": 1 }])
    );
    let left: Vec<&str> = env
        .library
        .deck(&deck)
        .unwrap()
        .cards
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(left, [kept.as_str()]);
    assert!(!env.has_progress(gone));
    assert_eq!(env.library.deck(&other).unwrap().cards.len(), 1);
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：一个文件里先删后加，等于替换；对不存在的词库只有删除指令时不新建词库
#[test]
fn remove_then_add_replaces() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.add_cards(&deck, json!([{ "front": "欠席扱い", "back": "旧的释义" }]));
    env.drop(
        "1.json",
        json!({ "name": "课堂播放器", "remove": ["欠席扱い"], "cards": [card()] }),
    );
    env.drop(
        "2.json",
        json!({ "name": "没有这个词库", "remove": ["欠席扱い"] }),
    );

    assert_eq!(
        env.drain(),
        json!([
            { "file": "1.json", "deck": "课堂播放器", "added": 1, "skipped": 0, "removed": 1 },
            { "file": "2.json", "deck": "没有这个词库", "added": 0, "skipped": 0, "removed": 0 },
        ])
    );
    let decks: Vec<(String, Vec<String>)> = env
        .library
        .decks()
        .iter()
        .map(|d| {
            (
                d.name.clone(),
                d.cards.iter().map(|c| c.back.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(decks, [(s("课堂播放器"), vec![s("按缺席处理")])]);
}

/// 收件箱：带 update 的文件把已有卡片的内容换成新的，卡片和学习进度都还在；新的词照常添加
#[test]
fn update_replaces_content() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    let old = env.add_cards(
        &deck,
        json!([{ "front": "欠席扱い", "back": "旧的释义", "example": "旧的例句" }]),
    )[0]
    .clone();
    env.library.mark_card(&old, STATE::FAMILIAR);
    env.drop(
        "a.json",
        json!({ "name": "课堂播放器", "update": true, "cards": [card(), { "front": "減点", "back": "扣分" }] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 1, "skipped": 0, "removed": 0, "updated": 1 }])
    );
    let cards: Vec<(bool, String, String, String)> = env
        .library
        .deck(&deck)
        .unwrap()
        .cards
        .iter()
        .map(|c| {
            (
                c.id == old,
                c.front.clone(),
                c.back.clone(),
                c.example.clone(),
            )
        })
        .collect();
    assert_eq!(
        cards,
        [
            (
                true,
                s("欠席扱い"),
                s("按缺席处理"),
                s(card()["example"].as_str().unwrap())
            ),
            (false, s("減点"), s("扣分"), s("")),
        ]
    );
    assert!(env.has_progress(&old));
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：卡片可以带音调（accent）；update 时音调跟着换，新内容里没有就去掉
#[test]
fn accent_follows_update() {
    let mut env = setup();
    let mut accented = card();
    accented["accent"] = json!("3,0");
    env.drop(
        "1.json",
        json!({ "name": "课堂播放器", "cards": [accented, { "front": "減点", "back": "扣分", "accent": 0 }, { "front": "bad", "accent": "x" }] }),
    );
    env.drain();
    let deck = env.library.decks()[0].id.clone();
    let accents = |env: &Env| -> Vec<(String, Option<String>)> {
        env.library
            .deck(&deck)
            .unwrap()
            .cards
            .iter()
            .map(|c| (c.front.clone(), c.accent.clone()))
            .collect()
    };
    assert_eq!(
        accents(&env),
        [
            (s("欠席扱い"), Some(s("3,0"))),
            (s("減点"), Some(s("0"))),
            (s("bad"), None)
        ]
    );

    let mut accented = card();
    accented["accent"] = json!(5);
    env.drop(
        "2.json",
        json!({ "name": "课堂播放器", "update": true, "cards": [accented, { "front": "減点", "back": "扣分" }] }),
    );
    assert_eq!(
        env.drain(),
        json!([{ "file": "2.json", "deck": "课堂播放器", "added": 0, "skipped": 0, "removed": 0, "updated": 2 }])
    );
    assert_eq!(
        accents(&env),
        [
            (s("欠席扱い"), Some(s("5"))),
            (s("減点"), None),
            (s("bad"), None)
        ]
    );
    let second = serde_json::to_value(&env.library.deck(&deck).unwrap().cards[1]).unwrap();
    assert!(!second.as_object().unwrap().contains_key("accent"));
}

/// 收件箱：没带 update 时正面相同的照旧跳过（不会因为新指令改变原来的行为）
#[test]
fn update_must_be_true() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.add_cards(&deck, json!([{ "front": "欠席扱い", "back": "旧的释义" }]));
    env.drop(
        "a.json",
        json!({ "name": "课堂播放器", "update": "yes", "cards": [card()] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "课堂播放器", "added": 0, "skipped": 1, "removed": 0 }])
    );
    assert_eq!(env.library.deck(&deck).unwrap().cards[0].back, "旧的释义");
}

/// 收件箱：remove 里的词和卡片进来时一样规整过再比，带全角空格、连续空格、超长的也删得掉
#[test]
fn remove_normalizes_terms() {
    let mut env = setup();
    // 送文件的一方加和删用的是同一个原样的词；进词库时正面被规整过（空白并成一个空格，超过 200 字截断）
    let long = "x".repeat(205);
    let terms = [
        "単位\u{3000}認定",
        "look  forward to",
        "a\u{00A0}b",
        "tab\there",
        long.as_str(),
    ];
    let mut cards: Vec<Value> = terms
        .iter()
        .map(|front| json!({ "front": front, "back": "释义" }))
        .collect();
    cards.push(json!({ "front": "減点", "back": "扣分" }));
    env.drop("1.json", json!({ "name": "课堂播放器", "cards": cards }));
    env.drain();
    let fronts: Vec<String> = env.library.decks()[0].cards[..4]
        .iter()
        .map(|c| c.front.clone())
        .collect();
    assert_eq!(fronts, ["単位 認定", "look forward to", "a b", "tab here"]);
    env.drop("2.json", json!({ "name": "课堂播放器", "remove": terms }));

    assert_eq!(
        env.drain(),
        json!([{ "file": "2.json", "deck": "课堂播放器", "added": 0, "skipped": 0, "removed": 5 }])
    );
    let fronts: Vec<String> = env.library.decks()[0]
        .cards
        .iter()
        .map(|c| c.front.clone())
        .collect();
    assert_eq!(fronts, ["減点"]);
}

/// 收件箱：是合法 JSON 但不是词库文件的也算坏文件，不会被猜成卡片，也不会悄悄删掉
#[test]
fn valid_json_but_not_a_deck_is_bad() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.add_cards(&deck, json!([{ "front": "欠席扱い", "back": "旧的释义" }]));
    env.drop(
        "1-remove-string.json",
        json!({ "name": "课堂播放器", "remove": "欠席扱い" }),
    );
    env.drop(
        "2-cards-object.json",
        json!({ "name": "课堂播放器", "cards": { "欠席扱い": "按缺席处理" } }),
    );
    env.drop(
        "3-package.json",
        json!({ "name": "lecture-player", "version": "0.1.0", "private": true }),
    );
    env.drop_raw("4-number.json", "42");
    env.drop_raw("5-string.json", "\"hello\"");
    env.drop_raw("6-null.json", "null");
    env.drop_raw("7-empty.json", "{}");
    // remove 写错了的「替换」：当成只加不删的话，旧卡片会因为正面相同而留着，等于什么都没做
    env.drop(
        "8-replace-remove-string.json",
        json!({ "name": "课堂播放器", "remove": "欠席扱い", "cards": [card()] }),
    );
    // 顶层直接是卡片列表的照常收（词库用文件名）
    env.drop("9-list.json", json!([{ "front": "減点", "back": "扣分" }]));

    assert_eq!(
        env.drain(),
        json!([{ "file": "9-list.json", "deck": "9-list", "added": 1, "skipped": 0, "removed": 0 }])
    );
    let decks: Vec<(String, Vec<String>)> = env
        .library
        .decks()
        .iter()
        .map(|d| {
            (
                d.name.clone(),
                d.cards.iter().map(|c| c.back.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(
        decks,
        [
            (s("课堂播放器"), vec![s("旧的释义")]),
            (s("9-list"), vec![s("扣分")])
        ]
    );
    assert_eq!(
        files(&env.dir),
        [
            "1-remove-string.json.bad",
            "2-cards-object.json.bad",
            "3-package.json.bad",
            "4-number.json.bad",
            "5-string.json.bad",
            "6-null.json.bad",
            "7-empty.json.bad",
            "8-replace-remove-string.json.bad",
        ]
    );
    assert_eq!(env.drain(), json!([]));
}

/// 收件箱：rename 给词库改名，卡片、学习进度、颜色都不动；同一个文件里的卡片收进改了名的词库
#[test]
fn rename_keeps_cards() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "政治学", "color": "#123456" }));
    let old = env.add_cards(&deck, json!([{ "front": "欠席扱い", "back": "旧的释义" }]))[0].clone();
    env.library.mark_card(&old, STATE::FAMILIAR);
    env.drop(
        "1.json",
        json!({ "name": "政治学入門", "rename": "政治学", "cards": [card(), { "front": "減点", "back": "扣分" }] }),
    );
    // 没有叫旧名字的词库：什么都不做，也不新建空词库
    env.drop(
        "2.json",
        json!({ "name": "新名字", "rename": "没有这个词库", "cards": [] }),
    );
    // 新旧名字一样：不算改名
    env.drop(
        "3.json",
        json!({ "name": "政治学入門", "rename": "政治学入門", "cards": [] }),
    );

    assert_eq!(
        env.drain(),
        json!([
            { "file": "1.json", "deck": "政治学入門", "added": 1, "skipped": 1, "removed": 0, "renamed": true },
            { "file": "2.json", "deck": "新名字", "added": 0, "skipped": 0, "removed": 0, "renamed": false },
            { "file": "3.json", "deck": "政治学入門", "added": 0, "skipped": 0, "removed": 0, "renamed": false },
        ])
    );
    let decks: Vec<(String, String, String)> = env
        .library
        .decks()
        .iter()
        .map(|d| (d.id.clone(), d.name.clone(), d.color.clone()))
        .collect();
    assert_eq!(decks, [(deck.clone(), s("政治学入門"), s("#123456"))]);
    let cards: Vec<(bool, String, String)> = env
        .library
        .deck(&deck)
        .unwrap()
        .cards
        .iter()
        .map(|c| (c.id == old, c.front.clone(), c.back.clone()))
        .collect();
    assert_eq!(
        cards,
        [
            (true, s("欠席扱い"), s("旧的释义")),
            (false, s("減点"), s("扣分"))
        ]
    );
    assert_eq!(env.library.cards(&deck)[0].state, STATE::FAMILIAR);
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：rename 的新名字已经有词库了，旧词库的卡片并进去，旧词库删掉
#[test]
fn rename_into_existing_deck_merges() {
    let mut env = setup();
    let old = env.create_deck(json!({ "name": "政治学" }));
    let fresh = env.create_deck(json!({ "name": "政治学入門" }));
    let ids = env.add_cards(
        &old,
        json!([{ "front": "欠席扱い", "back": "学过的" }, { "front": "減点", "back": "扣分" }]),
    );
    let (learned, plain) = (ids[0].clone(), ids[1].clone());
    let dupe = env.add_cards(
        &fresh,
        json!([{ "front": "欠席扱い", "back": "后来又加的" }, { "front": "単位", "back": "学分" }]),
    )[0]
    .clone();
    env.library.mark_card(&learned, STATE::FAMILIAR);
    env.drop(
        "a.json",
        json!({ "name": "政治学入門", "rename": "政治学", "cards": [] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "政治学入門", "added": 0, "skipped": 0, "removed": 0, "renamed": true }])
    );
    assert_eq!(env.deck_names(), ["政治学入門"]);
    // 正面相同的两张留学过的那张；别的都在
    let cards = &env.library.deck(&fresh).unwrap().cards;
    let pairs: Vec<(String, String)> = cards
        .iter()
        .map(|c| (c.id.clone(), c.back.clone()))
        .collect();
    assert_eq!(
        pairs,
        [
            (learned.clone(), s("学过的")),
            (cards[1].id.clone(), s("学分")),
            (plain.clone(), s("扣分")),
        ]
    );
    assert_eq!(env.library.cards(&fresh)[0].state, STATE::FAMILIAR);
    assert!(!env.has_progress(&dupe));
}

/// 收件箱：from 把另一个词库里已有的卡片挪过来（学习进度跟着走），那边没有的照常添加
#[test]
fn from_moves_existing_cards() {
    let mut env = setup();
    let main = env.create_deck(json!({ "name": "课堂播放器" }));
    env.library
        .update_deck(&main, &json!({ "enabled": false, "lang": "ja-JP" }));
    let ids = env.add_cards(
        &main,
        json!([{ "front": "欠席扱い", "back": "旧的释义" }, { "front": "減点", "back": "扣分" }]),
    );
    let (moving, staying) = (ids[0].clone(), ids[1].clone());
    env.library.mark_card(&moving, STATE::FAMILIAR);
    env.drop(
        "a.json",
        json!({ "name": "政治学", "from": "课堂播放器", "cards": [card(), { "front": "単位", "back": "学分" }] }),
    );

    assert_eq!(
        env.drain(),
        json!([{ "file": "a.json", "deck": "政治学", "added": 1, "skipped": 1, "removed": 0, "moved": 1 }])
    );
    let main_lang = env.library.deck(&main).unwrap().lang.clone();
    let target = env
        .library
        .decks()
        .iter()
        .find(|d| d.name == "政治学")
        .unwrap();
    // 新建的词库沿用原来那个的「出现在弹幕里」和朗读语言
    assert_eq!((target.enabled, target.lang.clone()), (false, main_lang));
    // 挪过来的还是那一张：内容没被换掉，进度还在
    let cards: Vec<(bool, String, String)> = target
        .cards
        .iter()
        .map(|c| (c.id == moving, c.front.clone(), c.back.clone()))
        .collect();
    assert_eq!(
        cards,
        [
            (true, s("欠席扱い"), s("旧的释义")),
            (false, s("単位"), s("学分"))
        ]
    );
    let target_id = target.id.clone();
    assert_eq!(env.library.cards(&target_id)[0].state, STATE::FAMILIAR);
    // 没点名的留在原来的词库里；没说 tidy，原来的词库也留着
    let left: Vec<String> = env
        .library
        .deck(&main)
        .unwrap()
        .cards
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(left, [staying]);
    assert!(files(&env.dir).is_empty());
}

/// 收件箱：from 加上 update，挪过来的卡片顺便换成新内容；from 那个词库不存在就是普通的添加
#[test]
fn from_with_update() {
    let mut env = setup();
    let main = env.create_deck(json!({ "name": "课堂播放器" }));
    let moving =
        env.add_cards(&main, json!([{ "front": "欠席扱い", "back": "旧的释义" }]))[0].clone();
    env.drop(
        "1.json",
        json!({ "name": "政治学", "from": "课堂播放器", "update": true, "cards": [card()] }),
    );
    env.drop(
        "2.json",
        json!({ "name": "政治学", "from": "没有这个词库", "cards": [{ "front": "減点", "back": "扣分" }] }),
    );
    // from 就是自己：不挪
    env.drop(
        "3.json",
        json!({ "name": "政治学", "from": "政治学", "tidy": true, "cards": [card()] }),
    );

    assert_eq!(
        env.drain(),
        json!([
            { "file": "1.json", "deck": "政治学", "added": 0, "skipped": 0, "removed": 0, "updated": 1, "moved": 1 },
            { "file": "2.json", "deck": "政治学", "added": 1, "skipped": 0, "removed": 0, "moved": 0 },
            { "file": "3.json", "deck": "政治学", "added": 0, "skipped": 1, "removed": 0, "moved": 0 },
        ])
    );
    let target = env
        .library
        .decks()
        .iter()
        .find(|d| d.name == "政治学")
        .unwrap();
    let cards: Vec<(bool, String, String)> = target
        .cards
        .iter()
        .map(|c| (c.id == moving, c.front.clone(), c.back.clone()))
        .collect();
    assert_eq!(
        cards,
        [
            (true, s("欠席扱い"), s("按缺席处理")),
            (false, s("減点"), s("扣分"))
        ]
    );
    assert_eq!(env.deck_sizes(), [(s("课堂播放器"), 0), (s("政治学"), 2)]);
}

/// 收件箱：tidy 把挪空了的词库删掉；还有别的卡片的留着
#[test]
fn tidy_deletes_emptied_decks() {
    let mut env = setup();
    let a = env.create_deck(json!({ "name": "政治学" }));
    let b = env.create_deck(json!({ "name": "経済学" }));
    env.add_cards(&a, json!([{ "front": "欠席扱い", "back": "按缺席处理" }]));
    env.add_cards(
        &b,
        json!([{ "front": "減点", "back": "扣分" }, { "front": "自己加的", "back": "不是送进来的" }]),
    );
    env.drop(
        "1.json",
        json!({ "name": "课堂播放器", "from": "政治学", "tidy": true, "cards": [card()] }),
    );
    env.drop(
        "2.json",
        json!({ "name": "课堂播放器", "from": "経済学", "tidy": true, "cards": [{ "front": "減点", "back": "扣分" }] }),
    );

    assert_eq!(
        env.drain(),
        json!([
            { "file": "1.json", "deck": "课堂播放器", "added": 0, "skipped": 1, "removed": 0, "moved": 1 },
            { "file": "2.json", "deck": "课堂播放器", "added": 0, "skipped": 1, "removed": 0, "moved": 1 },
        ])
    );
    let decks: Vec<(String, Vec<String>)> = env
        .library
        .decks()
        .iter()
        .map(|d| {
            (
                d.name.clone(),
                d.cards.iter().map(|c| c.front.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(
        decks,
        [
            (s("経済学"), vec![s("自己加的")]),
            (s("课堂播放器"), vec![s("欠席扱い"), s("減点")]),
        ]
    );
}

/// 收件箱：rename、from 写错了算坏文件，不会悄悄变成普通的添加
#[test]
fn bad_rename_or_from_is_bad_file() {
    let mut env = setup();
    let deck = env.create_deck(json!({ "name": "课堂播放器" }));
    env.add_cards(&deck, json!([{ "front": "欠席扱い", "back": "旧的释义" }]));
    env.drop(
        "1.json",
        json!({ "name": "政治学", "from": ["课堂播放器"], "cards": [card()] }),
    );
    env.drop(
        "2.json",
        json!({ "name": "政治学", "rename": 42, "cards": [] }),
    );
    env.drop(
        "3.json",
        json!({ "name": "政治学", "from": "  ", "cards": [card()] }),
    );
    env.drop(
        "4.json",
        json!({ "name": "", "rename": "课堂播放器", "cards": [] }),
    );

    assert_eq!(env.drain(), json!([]));
    assert_eq!(env.deck_sizes(), [(s("课堂播放器"), 1)]);
    assert_eq!(
        files(&env.dir),
        ["1.json.bad", "2.json.bad", "3.json.bad", "4.json.bad"]
    );
}

/// 收件箱：start 时写下说明文件，而且它不会被当成词库文件收走
#[test]
fn start_writes_features_file() {
    let mut env = setup();
    assert_eq!(env.inbox.start(&mut env.library), []);

    let features = fs::read_to_string(env.dir.join(FEATURES_FILE)).unwrap();
    let words: Vec<&str> = features.split_whitespace().collect();
    for word in ["remove", "update", "move", "rename"] {
        assert!(words.contains(&word), "{word}");
    }
    assert_eq!(env.drain(), json!([]));
    assert_eq!(env.library.decks().len(), 0);
    assert_eq!(files(&env.dir), [FEATURES_FILE]);
}

/// 收件箱：start 之后放进来的文件会被自动收走（Rust 版：应用听到目录有动静后调 drain）
#[test]
fn files_after_start_are_collected() {
    let mut env = setup();
    env.inbox.start(&mut env.library);
    env.drop(
        "a.json.tmp",
        json!({ "name": "课堂播放器", "cards": [card()] }),
    );
    // 写了一半的 .tmp 不收
    assert_eq!(env.drain(), json!([]));
    fs::rename(env.dir.join("a.json.tmp"), env.dir.join("a.json")).unwrap();

    env.drain();
    assert_eq!(env.deck_sizes(), [(s("课堂播放器"), 1)]);
    assert_eq!(files(&env.dir), [FEATURES_FILE]);
}

/// （额外）应用没开时放进来的文件，start 时一起收；目录不存在时 start 把它建出来
#[test]
fn start_collects_pending_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut library = Library::new(tmp.path());
    library.load();
    let dir = tmp.path().join("nested").join("inbox");
    let mut inbox = Inbox::new(&dir);
    assert_eq!(
        serde_json::to_value(inbox.drain(&mut library)).unwrap(),
        json!([])
    );
    assert_eq!(inbox.start(&mut library), []);
    fs::write(
        dir.join("b.json"),
        json!({ "name": "B", "cards": ["x"] }).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("a.json"),
        json!({ "name": "A", "cards": ["y"] }).to_string(),
    )
    .unwrap();
    let mut inbox = Inbox::new(&dir);
    let results = serde_json::to_value(inbox.start(&mut library)).unwrap();
    assert_eq!(
        results,
        json!([
            { "file": "a.json", "deck": "A", "added": 1, "skipped": 0, "removed": 0 },
            { "file": "b.json", "deck": "B", "added": 1, "skipped": 0, "removed": 0 },
        ])
    );
    assert!(library.take_changed());
}
