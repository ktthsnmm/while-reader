//! 对应 test/library.test.js

use std::fs;
use std::path::Path;

use chrono::Datelike;
use serde_json::{json, Value};
use tempfile::TempDir;
use wr_core::defaults::state as STATE;
use wr_core::js;
use wr_core::library::Library;
use wr_core::scheduler::{Entry, PROGRESS_VERSION, REVIVE_DAYS};

const DAY: f64 = 86_400_000.0;

/// 在临时目录里放一份词库和学习进度，载入后返回
fn setup(card_count: usize, progress: Value) -> (Library, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let cards: Vec<Value> = (0..card_count)
        .map(|i| json!({ "id": format!("c{i}"), "front": format!("词{i}"), "back": "释义" }))
        .collect();
    fs::write(
        dir.path().join("library.json"),
        json!({ "version": 1, "decks": [{ "id": "d1", "name": "测试", "enabled": true, "cards": cards }] }).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("progress.json"), progress.to_string()).unwrap();
    let mut library = Library::new(dir.path());
    library.load();
    (library, dir)
}

fn saved(dir: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join("progress.json")).unwrap()).unwrap()
}

fn entry(values: [f64; 6]) -> Entry {
    Entry(values)
}

const NEW: f64 = STATE::NEW as f64;
const LEARNING: f64 = STATE::LEARNING as f64;
const FAMILIAR: f64 = STATE::FAMILIAR as f64;

fn brief(library: &Library, deck: &str) -> Vec<(i64, f64, f64, bool)> {
    library
        .cards(deck)
        .iter()
        .map(|c| (c.state, c.stage, c.due, c.returning))
        .collect()
}

fn counts(library: &Library) -> Value {
    serde_json::to_value(library.summaries()[0].counts).unwrap()
}

/// 老版本的学习进度载入时换算成两种状态，并存成新版本；老文件原样留一份
#[test]
fn migrates_old_progress() {
    let before = js::now_ms() as f64;
    let year = chrono::Local::now().year();
    let (mut library, dir) = setup(
        5,
        json!({
            "version": 1,
            "cards": {
                "c0": [3, 20, 5, 1000],          // 用户标的「已掌握」
                "c1": [2, 15, 15, 5000, 1, 99_999], // 飘够次数自动判的「已眼熟」
                "c2": [1, 9, 4, 3000, 2, 0],     // 轮换中（以前自动返生回来的）
                "c3": [0, 2, 2, 800],            // 待轮换
                "gone": [3, 1, 1, 1],            // 卡片已经删了：记录清掉
            },
            "daily": { format!("{year}-01-01"): { "shown": 9, "graduated": 4, "mastered": 2 } },
        }),
    );

    let cards = &library.progress().cards;
    // 「已掌握」→ 已眼熟，排在最长的间隔（180 天）之后才返生
    assert_eq!(
        cards["c0"][..5],
        [FAMILIAR, 20.0, 0.0, 1000.0, REVIVE_DAYS.len() as f64]
    );
    assert!(
        cards["c0"][5] >= before + 180.0 * DAY
            && cards["c0"][5] <= js::now_ms() as f64 + 180.0 * DAY
    );
    // 自动判的「已眼熟」→ 未眼熟，留在轮换池里
    assert_eq!(cards["c1"], entry([LEARNING, 15.0, 0.0, 5000.0, 0.0, 0.0]));
    assert_eq!(cards["c2"], entry([LEARNING, 9.0, 4.0, 3000.0, 0.0, 0.0]));
    assert_eq!(cards["c3"], entry([NEW, 2.0, 2.0, 800.0, 0.0, 0.0]));
    assert!(!cards.contains_key("gone"));
    assert_eq!(
        counts(&library),
        json!({ "total": 5, "unfamiliar": 4, "familiar": 1, "rotating": 2, "returning": 0 })
    );

    // 换算的结果会存下来，下次启动不用再换算
    library.flush();
    assert_eq!(saved(dir.path())["version"], json!(PROGRESS_VERSION));
    assert_eq!(
        saved(dir.path())["cards"]["c1"],
        json!([LEARNING as i64, 15, 0, 5000, 0, 0])
    );
    // 换算是单向的，所以老文件原样留了一份
    let backup: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("progress.v1.json")).unwrap())
            .unwrap();
    assert_eq!(backup["version"], json!(1));
    assert_eq!(backup["cards"]["c0"], json!([3, 20, 5, 1000]));
    assert_eq!(backup["cards"]["c1"], json!([2, 15, 15, 5000, 1, 99_999]));
    // 再启动一次：已经是新版本了，不再换算，也不会去动那份备份
    let mut again = Library::new(dir.path());
    again.load();
    assert_eq!(
        again.progress().cards["c1"],
        entry([LEARNING, 15.0, 0.0, 5000.0, 0.0, 0.0])
    );
    assert_eq!(again.progress().cards["c0"], library.progress().cards["c0"]);
    let backup: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("progress.v1.json")).unwrap())
            .unwrap();
    assert_eq!(backup["version"], json!(1));
}

/// 新版本的学习进度原样读回；老的每日统计里「已掌握」的数字算作当天标的已眼熟
#[test]
fn reads_current_progress() {
    let day = format!("{}-01-02", chrono::Local::now().year());
    let (mut library, dir) = setup(
        3,
        json!({
            "version": PROGRESS_VERSION,
            "cards": {
                "c0": [FAMILIAR as i64, 20, 0, 1000, 3, 999_999], // 标过 3 次已眼熟，定好了返生的时刻
                "c1": [LEARNING as i64, 9, 2, 3000, 2, 0],        // 以前眼熟过、返生回来的
            },
            "daily": { day.clone(): { "shown": 9, "graduated": 4, "mastered": 2 } },
        }),
    );
    assert_eq!(
        library.progress().cards["c0"],
        entry([FAMILIAR, 20.0, 0.0, 1000.0, 3.0, 999_999.0])
    );
    let rows = brief(&library, "d1");
    assert_eq!(rows[0], (STATE::FAMILIAR, 3.0, 999_999.0, false));
    assert_eq!(rows[1], (STATE::LEARNING, 2.0, 0.0, true));
    assert_eq!(rows[2], (STATE::NEW, 0.0, 0.0, false));
    assert_eq!(
        counts(&library),
        json!({ "total": 3, "unfamiliar": 2, "familiar": 1, "rotating": 1, "returning": 1 })
    );
    // 一月的日子可能已经超出保留期限被清掉了；还在的话换成新的写法
    if let Some(d) = library.progress().daily.get(&day) {
        assert_eq!(
            serde_json::to_value(d).unwrap(),
            json!({ "shown": 9, "familiar": 2 })
        );
    }

    library.record_shown();
    library.flush();
    assert_eq!(
        saved(dir.path())["cards"]["c1"],
        json!([LEARNING as i64, 9, 2, 3000, 2, 0])
    );
    // 本来就是新版本：不用换算，也就不留备份
    assert!(!dir.path().join("progress.v1.json").exists());
}

/// 用户标已眼熟 / 标回未眼熟：只有这两种，今天标了几条已眼熟记在统计里
#[test]
fn mark_and_unmark() {
    let (mut library, _dir) = setup(
        4,
        json!({ "version": PROGRESS_VERSION, "cards": {}, "daily": {} }),
    );
    let now = js::now_ms() as f64;
    assert_eq!(library.today().familiar, 0);

    // 弹幕悬停卡片上点「已眼熟」
    assert!(library.mark_card("c0", STATE::FAMILIAR));
    let first = &library.cards("d1")[0];
    assert_eq!(first.state, STATE::FAMILIAR);
    assert_eq!(first.stage, 1.0);
    assert!(
        (first.due - (now + DAY)).abs() < 5000.0,
        "第一次标已眼熟：一天后返生"
    );
    assert_eq!(library.today().familiar, 1);
    // 已经是已眼熟的再标一次不算
    assert!(!library.mark_card("c0", STATE::FAMILIAR));
    assert_eq!(library.today().familiar, 1);

    // 词库页里批量标
    assert_eq!(
        library.set_states(
            "d1",
            &json!(["c1", "c2", "不存在"]),
            &json!(STATE::FAMILIAR)
        ),
        2
    );
    assert_eq!(library.today().familiar, 3);
    assert_eq!(
        counts(&library),
        json!({ "total": 4, "unfamiliar": 1, "familiar": 3, "rotating": 0, "returning": 0 })
    );
    // 标回未眼熟：放回轮换；本来就没轮到的不用动
    assert_eq!(
        library.set_states("d1", &json!(["c1", "c3"]), &json!(STATE::LEARNING)),
        1
    );
    assert_eq!(
        counts(&library),
        json!({ "total": 4, "unfamiliar": 2, "familiar": 2, "rotating": 1, "returning": 0 })
    );
    // 别的状态一概不认（以前的「已掌握」是 3）
    assert_eq!(library.set_states("d1", &json!(["c3"]), &json!(3)), 0);
    assert_eq!(
        library.set_states("d1", &json!(["c3"]), &json!(STATE::NEW)),
        0
    );
    assert!(!library.mark_card("不存在", STATE::FAMILIAR));
}

/// 挪卡片：卡片还是那一张，学习进度跟着走；目标词库里有同名的，留学得久的那张
#[test]
fn move_cards() {
    let (mut library, _dir) = setup(
        5,
        json!({ "version": PROGRESS_VERSION, "cards": {}, "daily": {} }),
    );
    let other = library.create_deck(&json!({ "name": "另一个" })).id.clone();
    let added = library.add_cards(
        &other,
        &json!([{ "front": "词1", "back": "那边的 1" }, { "front": "词2", "back": "那边的 2" }, { "front": "词3", "back": "那边的 3" }]),
        false,
    );
    let [same1, same2, same3] = [0, 1, 2].map(|i| added.cards[i].id.clone());
    library.mark_card("c0", STATE::FAMILIAR);
    // 词1：这边标过已眼熟，那边没有 → 留这边的；词2：那边标过 → 留那边的；词3：两边都没学过 → 留那边原来的
    library.mark_card("c1", STATE::FAMILIAR);
    library.mark_card(&same2, STATE::FAMILIAR);

    // 不在这个词库里的 id、没点名的卡片都不动
    let ids: Vec<String> = ["c0", "c1", "c2", "c3", "不存在"]
        .map(String::from)
        .to_vec();
    let result = library.move_cards("d1", &other, &ids);
    assert_eq!((result.moved, result.merged), (4, 3));
    let ids_of = |library: &Library, deck: &str| -> Vec<String> {
        library
            .deck(deck)
            .unwrap()
            .cards
            .iter()
            .map(|c| c.id.clone())
            .collect()
    };
    assert_eq!(ids_of(&library, "d1"), ["c4"]);
    let there: Vec<(String, String)> = library
        .deck(&other)
        .unwrap()
        .cards
        .iter()
        .map(|c| (c.id.clone(), c.back.clone()))
        .collect();
    assert_eq!(
        there,
        [
            ("c1".to_string(), "释义".to_string()),
            (same2.clone(), "那边的 2".to_string()),
            (same3.clone(), "那边的 3".to_string()),
            ("c0".to_string(), "释义".to_string()),
        ]
    );
    // 挪过去的进度还在；并掉的那一张的进度清掉了
    let state = |id: &str| {
        library
            .cards(&other)
            .into_iter()
            .find(|c| c.card.id == id)
            .unwrap()
            .state
    };
    assert_eq!(state("c0"), STATE::FAMILIAR);
    assert_eq!(state("c1"), STATE::FAMILIAR);
    assert_eq!(state(&same2), STATE::FAMILIAR);
    assert!(!library.progress().cards.contains_key(&same1));
    assert!(!library.progress().cards.contains_key("c2"));
    assert!(library.find_card(&same1).is_none());

    // 挪给自己、挪给不存在的词库：什么都不做
    let c4 = vec!["c4".to_string()];
    assert_eq!(library.move_cards("d1", "d1", &c4), Default::default());
    assert_eq!(library.move_cards("d1", "不存在", &c4), Default::default());
    assert_eq!(library.deck("d1").unwrap().cards.len(), 1);
}

/// 撤销刚标的已眼熟：进度恢复成标之前的样子，今天标了几条也减回去
#[test]
fn undo_familiar() {
    let (mut library, _dir) = setup(
        3,
        json!({
            "version": PROGRESS_VERSION,
            "cards": { "c0": [LEARNING as i64, 12, 7, 5000, 2, 0] }, // 以前标过两次、返生回来正在轮换的
            "daily": {},
        }),
    );
    // 标之前先留一份（是拷贝，不会跟着后面的改动变）
    let before = library.snapshot("c0");
    assert_eq!(before, Some(entry([LEARNING, 12.0, 7.0, 5000.0, 2.0, 0.0])));
    assert_eq!(library.snapshot("c1"), None);

    assert!(library.mark_card("c0", STATE::FAMILIAR));
    assert!(library.mark_card("c1", STATE::FAMILIAR));
    assert_eq!(library.today().familiar, 2);
    assert_eq!(before, Some(entry([LEARNING, 12.0, 7.0, 5000.0, 2.0, 0.0])));

    // 撤销：轮换池里的次数、标过几次都回到原样（不是从头再来）
    assert!(library.unmark_familiar("c0", before.as_ref()));
    assert_eq!(
        library.progress().cards["c0"],
        entry([LEARNING, 12.0, 7.0, 5000.0, 2.0, 0.0])
    );
    assert_eq!(library.today().familiar, 1);
    // 标之前还没有记录的：撤销后记录也没了
    assert!(library.unmark_familiar("c1", None));
    assert!(!library.progress().cards.contains_key("c1"));
    assert_eq!(library.today().familiar, 0);

    // 现在不是已眼熟的（别处已经改过了）、不存在的：不动
    assert!(!library.unmark_familiar("c0", Some(&entry([NEW, 0.0, 0.0, 0.0, 0.0, 0.0]))));
    assert_eq!(
        library.progress().cards["c0"],
        entry([LEARNING, 12.0, 7.0, 5000.0, 2.0, 0.0])
    );
    assert!(!library.unmark_familiar("不存在", None));
}

// ───────────── 额外：JS 版的测试没直接覆盖、但页面和磁盘格式依赖的地方 ─────────────

/// （额外）交给页面的 JSON 形状和 JS 版一样：summaries、cards、today、createDeck 返回的词库
#[test]
fn page_json_shapes() {
    let (mut library, _dir) = setup(
        1,
        json!({ "version": PROGRESS_VERSION, "cards": { "c0": [2, 3, 0, 1000, 1, 5000] }, "daily": {} }),
    );
    library.update_deck(
        "d1",
        &json!({ "lang": "ja-JP", "color": "#ABCDEF", "name": "  ", "enabled": "no" }),
    );
    assert_eq!(
        serde_json::to_value(library.summaries()).unwrap(),
        json!([{
            "id": "d1", "name": "测试", "color": "#ABCDEF", "enabled": true, "lang": "ja-JP", "speechLang": "ja-JP",
            "counts": { "total": 1, "unfamiliar": 0, "familiar": 1, "rotating": 0, "returning": 0 },
        }])
    );
    let text = serde_json::to_string(&library.cards("d1")).unwrap();
    assert_eq!(
        text,
        r#"[{"id":"c0","front":"词0","reading":"","back":"释义","example":"","note":"","state":2,"seen":3,"last":1000,"stage":1,"due":5000,"returning":false}]"#
    );
    assert_eq!(
        serde_json::to_value(library.today()).unwrap(),
        json!({ "shown": 0, "familiar": 0 })
    );
    let deck = serde_json::to_value(library.create_deck(&json!(null))).unwrap();
    assert_eq!(deck["name"], json!("未命名词库"));
    assert_eq!(deck["lang"], json!("auto"));
    assert_eq!(deck["cards"], json!([]));
    let keys: Vec<&String> = deck.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "id",
            "name",
            "color",
            "enabled",
            "lang",
            "createdAt",
            "cards"
        ]
    );
    // 第一个没用过的颜色（d1 用的是 #ABCDEF，不在调色板里）
    assert_eq!(deck["color"], json!("#34d399"));
    assert!(library.take_changed());
    assert!(!library.take_changed());
}

/// （额外）library.json 写出来和 JS 的 `JSON.stringify(data, null, 2)` 一样；坏数据载入时规整
#[test]
fn library_file_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("library.json"),
        json!({ "version": 1, "decks": [
            { "id": "d1", "name": "  词库  ", "color": "red", "enabled": 0, "lang": "xx", "createdAt": 5, "cards": [
                { "id": "", "front": "  a  ", "accent": 3 }, { "front": "" }, null, "x", { "front": "b", "reading": 7, "accent": "q" }
            ] },
            null, 7, [],
        ] })
        .to_string(),
    )
    .unwrap();
    let mut library = Library::new(dir.path());
    library.load();
    assert!(!library.is_first_run);
    let decks = library.decks();
    assert_eq!(decks.len(), 2);
    assert_eq!(
        (
            decks[0].name.as_str(),
            decks[0].color.as_str(),
            decks[0].enabled,
            decks[0].lang.as_str()
        ),
        ("词库", "#34d399", true, "auto")
    );
    assert_eq!(decks[0].created_at, 5.0);
    assert_eq!(decks[0].cards.len(), 2);
    assert_eq!(decks[0].cards[0].id.len(), 11);
    assert_eq!(decks[0].cards[0].accent.as_deref(), Some("3"));
    assert_eq!(decks[0].cards[1].reading, "");
    assert_eq!(decks[0].cards[1].accent, None);
    assert_eq!(
        (decks[1].name.as_str(), decks[1].color.as_str()),
        ("未命名词库", "#60a5fa")
    );

    library.update_card(
        "d1",
        &decks[0].cards[1].id.clone(),
        &json!({ "back": "乙" }),
    );
    library.flush();
    let text = fs::read_to_string(dir.path().join("library.json")).unwrap();
    let id0 = library.decks()[0].cards[0].id.clone();
    let id1 = library.decks()[0].cards[1].id.clone();
    let d2 = library.decks()[1].id.clone();
    let created = library.decks()[1].created_at;
    assert_eq!(
        text,
        format!(
            "{{\n  \"version\": 1,\n  \"decks\": [\n    {{\n      \"id\": \"d1\",\n      \"name\": \"词库\",\n      \"color\": \"#34d399\",\n      \"enabled\": true,\n      \"lang\": \"auto\",\n      \"createdAt\": 5,\n      \"cards\": [\n        {{\n          \"id\": \"{id0}\",\n          \"front\": \"a\",\n          \"reading\": \"\",\n          \"back\": \"\",\n          \"example\": \"\",\n          \"note\": \"\",\n          \"accent\": \"3\"\n        }},\n        {{\n          \"id\": \"{id1}\",\n          \"front\": \"b\",\n          \"reading\": \"\",\n          \"back\": \"乙\",\n          \"example\": \"\",\n          \"note\": \"\"\n        }}\n      ]\n    }},\n    {{\n      \"id\": \"{d2}\",\n      \"name\": \"未命名词库\",\n      \"color\": \"#60a5fa\",\n      \"enabled\": true,\n      \"lang\": \"auto\",\n      \"createdAt\": {created},\n      \"cards\": []\n    }}\n  ]\n}}"
        )
    );
}

/// （额外）第一次运行、删词库、删卡片会连同进度一起删、稍后保存的到期时刻
#[test]
fn first_run_and_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::new(dir.path());
    library.load();
    assert!(library.is_first_run);
    assert!(library.due().is_none());
    let deck = library.create_deck(&json!({ "name": "x" })).id.clone();
    assert!(library.due().is_some());
    let cards = library.add_cards(
        &deck,
        &json!([{ "front": "a" }, { "front": "A" }, { "front": "b" }, {}]),
        true,
    );
    assert_eq!((cards.added, cards.skipped), (2, 2));
    let a = cards.cards[0].id.clone();
    let b = cards.cards[1].id.clone();
    library.mark_card(&a, STATE::FAMILIAR);
    library.mark_card(&b, STATE::FAMILIAR);
    assert_eq!(library.delete_cards(&deck, &json!([a, 42])), 1);
    assert!(!library.progress().cards.contains_key(&a));
    assert!(library.progress().cards.contains_key(&b));
    assert!(library.delete_deck(&deck));
    assert!(library.progress().cards.is_empty());
    assert!(!library.delete_deck(&deck));
    library.flush_due(std::time::Instant::now() + std::time::Duration::from_secs(10));
    assert!(library.due().is_none());
    assert!(dir.path().join("library.json").exists());
    assert!(dir.path().join("progress.json").exists());
}

/// （额外）「自动」的朗读语言按内容猜，卡片数量变了重新猜；指定了语言就用指定的。
/// 要等 speech_text::detect_language 移植过来才过（现在那边是占位，总是 en-US）
#[test]
fn speech_lang_follows_cards() {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::new(dir.path());
    library.load();
    let deck = library.create_deck(&json!({ "name": "日语" })).id.clone();
    let lang = |library: &Library| library.speech_lang(library.deck(&deck).unwrap());
    assert_eq!(library.deck(&deck).unwrap().lang, "auto");
    assert_eq!(lang(&library), "en-US");
    library.add_cards(
        &deck,
        &json!([{ "front": "欠席扱い", "reading": "けっせきあつかい", "back": "按缺席处理" }, { "front": "減点", "back": "扣分" }]),
        false,
    );
    assert_eq!(lang(&library), "ja-JP");
    let english: Vec<Value> = ["apple", "banana", "cherry", "dog", "egg", "fish"]
        .iter()
        .map(|front| json!({ "front": front }))
        .collect();
    library.add_cards(&deck, &Value::Array(english), false);
    assert_eq!(lang(&library), "en-US");
    library.update_deck(&deck, &json!({ "lang": "fr-FR" }));
    assert_eq!(lang(&library), "fr-FR");
}
