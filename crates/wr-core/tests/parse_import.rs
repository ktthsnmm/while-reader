//! 对应 test/parse-import.test.js 里走 JSON 输入、cardsToCsv、deckToJson 的几条，
//! 以及 test/pitch.test.js 里「导出的 JSON 再导入，音调还在」那一条。
//!
//! Rust 版只移植了主进程用到的 JSON 解析（收件箱、示例词库），文本 / CSV / Markdown 的解析还在页面的 JS 里，
//! 所以 parse-import.test.js 里下面这些只测页面那部分的没有移植：
//!   Tab 分隔；无分隔符的单词表；单词后面的音标是读音，不是释义（文本输入；JSON 输入的同一条规则在夹具里测了）；
//!   方括号里是词性或数组时不当成音标；中文知识点：破折号、冒号；切分位置靠前的分隔符优先；网址和时间里的冒号不算分隔符；
//!   CSV：引号、引号内逗号和换行、表头；CSV 表头列顺序颠倒时按列名对应；表头里的「发音 / 例句」列对应到读音和例句；
//!   表头只认出一部分列时……；表头带序号、词性这类额外的列……；表头里有一两列认不出来也算表头……；
//!   日文、繁体界面导出的表头……；内容行不会被误当成表头……；某一行比表头多出格子时……；
//!   从 PDF 还原出来的表格……；Markdown 表格也按表头的列名对应；粘贴的简单 CSV 能自动认出逗号；
//!   句子里的逗号不会被当成 CSV；引号不配对时把引号当普通字符；Markdown 列表与编号；小数开头的行不会被当成编号列表；
//!   Markdown 表格：跳过表头和分隔行；Markdown 标题 + 段落 = 一张卡片；Markdown 笔记混排……；
//!   标题下面是一串短行时……；标题下面带分隔符的行各自成卡；问答体；Anki 导出文本……；
//!   交换正反面、去重、空行（swap 只有页面用；JSON 的去重在夹具里测了）；列名前面带语言名……；
//!   表格被标题行分成几段时……；手动指定分隔方式；等号不会误切 == 和 =>；
//!   超长内容截断，空输入安全（用的是 Tab 文本；JSON 的截断在夹具里测了，空输入不是 JSON，返回 None）；
//!   解码：UTF-8 BOM、UTF-16LE、GBK（decodeBytes 只有页面用）。
//! 「本应用导出的 JSON / CSV 能原样导回」里 CSV 导回那一半是 CSV 解析，改成直接核对 cardsToCsv 写出来的字符串。
//!
//! 另外 tests/fixtures/parse_import_json.json 是拿 JS 版跑出来的一批 JSON 输入的标准答案（示例词库、各种怪形状），
//! 生成脚本是同目录的 gen_parse_import.mjs。

use std::path::PathBuf;

use serde_json::{json, Value};
use wr_core::library::Card;
use wr_core::parse_import::{
    cards_to_csv, deck_to_json, parse_import, ParsedCard, MAX_CARDS_PER_IMPORT,
};

fn pairs(text: &str) -> Vec<(String, String)> {
    parse_import(text, "")
        .expect("JSON")
        .cards
        .into_iter()
        .map(|c| (c.front, c.back))
        .collect()
}

fn p(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

/// 一张完整的卡片：没给的字段都是空字符串
fn card(front: &str, reading: &str, back: &str, example: &str, note: &str) -> ParsedCard {
    ParsedCard {
        front: front.into(),
        reading: reading.into(),
        back: back.into(),
        example: example.into(),
        note: note.into(),
        accent: None,
    }
}

fn to_library_card(c: &ParsedCard) -> Card {
    Card {
        id: String::new(),
        front: c.front.clone(),
        reading: c.reading.clone(),
        back: c.back.clone(),
        example: c.example.clone(),
        note: c.note.clone(),
        accent: c.accent.clone(),
    }
}

/// JSON 对象里的词性和序号
#[test]
fn json_pos_and_index() {
    let text = json!([
        { "id": 1, "word": "abandon", "pos": "v.", "meaning": "放弃" },
        { "id": 2, "jp": "生じる", "cn": "产生" },
    ])
    .to_string();
    assert_eq!(pairs(&text), [p("abandon", "v. 放弃"), p("生じる", "产生")]);
}

/// JSON：对象数组、字段别名、数组的数组、字符串数组
#[test]
fn json_arrays_and_aliases() {
    assert_eq!(
        parse_import(
            r#"[{"word":"apple","phonetic":"ˈæpl","meaning":"苹果","example":"an apple a day","tip":"水果"}]"#,
            ""
        )
        .unwrap()
        .cards,
        [card("apple", "ˈæpl", "苹果", "an apple a day", "水果")]
    );
    assert_eq!(pairs(r#"[{"问题":"1+1","答案":2}]"#), [p("1+1", "2")]);
    assert_eq!(
        pairs(r#"[["a","甲"],["b","乙"]]"#),
        [p("a", "甲"), p("b", "乙")]
    );
    assert_eq!(pairs(r#"["只有正面"]"#), [p("只有正面", "")]);
}

/// JSON：对象映射、认不出的字段名、嵌套数组
#[test]
fn json_maps_and_unknown_fields() {
    assert_eq!(
        pairs(r#"{"apple":"苹果","pear":["梨","梨子"]}"#),
        [p("apple", "苹果"), p("pear", "梨；梨子")]
    );
    assert_eq!(pairs(r#"[{"en":"cat","zh":"猫"}]"#), [p("cat", "猫")]);
}

/// 本应用导出的 JSON / CSV 能原样导回
#[test]
fn export_round_trip() {
    let cards = vec![
        card("take off", "", "起飞, 脱下", "", "多行\n备注"),
        card("\"引号\"", "", "", "", ""),
        card(
            "見透かす",
            "みすかす",
            "看透，看穿",
            "相手の考えを見透かす。/看穿对方的想法。",
            "他动词",
        ),
    ];
    let lib_cards: Vec<Card> = cards.iter().map(to_library_card).collect();
    let from_json = parse_import(&deck_to_json("我的词库", &lib_cards), "x.json").unwrap();
    assert_eq!(from_json.format, "json");
    assert_eq!(from_json.deck_name, "我的词库");
    assert_eq!(from_json.cards, cards);
    // CSV 导回是页面那边的事；这里核对写出来的 CSV 和 JS 版一字不差
    assert_eq!(
        cards_to_csv(&lib_cards),
        "\u{FEFF}front,reading,back,example,note\r\ntake off,,\"起飞, 脱下\",,\"多行\n备注\"\r\n\"\"\"引号\"\"\",,,,\r\n見透かす,みすかす,看透，看穿,相手の考えを見透かす。/看穿对方的想法。,他动词\r\n"
    );
}

/// 音调：导出的 JSON 再导入，音调还在；没有音调的卡片上不多出字段（pitch.test.js）
#[test]
fn accent_survives_export() {
    let cards = vec![
        ParsedCard {
            accent: Some("3".into()),
            ..card("務める", "つとめる", "担任", "", "")
        },
        card("apple", "", "苹果", "", ""),
    ];
    let lib_cards: Vec<Card> = cards.iter().map(to_library_card).collect();
    let back = parse_import(&deck_to_json("词库", &lib_cards), "x.json")
        .unwrap()
        .cards;
    assert_eq!(back, cards);
    let json = serde_json::to_value(&back[1]).unwrap();
    assert!(!json.as_object().unwrap().contains_key("accent"));
}

// ───────────── 额外：和 JS 版逐个对照 ─────────────

fn fixtures() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parse_import_json.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// （额外）一批 JSON 输入（示例词库、各种怪形状）的结果和 JS 版一样；JS 版当文本去猜的，这里返回 None
#[test]
fn matches_js_on_fixtures() {
    let all = fixtures();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cases = all["cases"].as_array().unwrap();
    assert!(cases.len() > 40);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let file_name = case["fileName"].as_str().unwrap();
        let text = match case.get("sample").and_then(Value::as_str) {
            Some(sample) => {
                std::fs::read_to_string(root.join("assets/samples").join(sample)).unwrap()
            }
            None => case["text"].as_str().unwrap().to_string(),
        };
        let actual = parse_import(&text, file_name).map(|r| serde_json::to_value(r).unwrap());
        let expected = &case["expected"];
        match actual {
            None => assert!(expected.is_null(), "{name}: Rust 没当成 JSON，JS 当成了"),
            Some(actual) => assert_eq!(&actual, expected, "{name}"),
        }
    }
}

/// （额外）cardsToCsv、deckToJson 写出来的字符串和 JS 版一字不差
#[test]
fn exports_match_js() {
    let all = fixtures();
    let exports = &all["exports"];
    let cards: Vec<Card> = exports["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| Card {
            id: String::new(),
            front: c["front"].as_str().unwrap().into(),
            reading: c["reading"].as_str().unwrap().into(),
            back: c["back"].as_str().unwrap().into(),
            example: c["example"].as_str().unwrap().into(),
            note: c["note"].as_str().unwrap().into(),
            accent: c.get("accent").and_then(Value::as_str).map(String::from),
        })
        .collect();
    assert_eq!(cards_to_csv(&cards), exports["csv"].as_str().unwrap());
    assert_eq!(
        deck_to_json("词库 \"名\"", &cards),
        exports["json"].as_str().unwrap()
    );
    assert_eq!(cards_to_csv(&[]), exports["emptyCsv"].as_str().unwrap());
    assert_eq!(
        deck_to_json("", &[]),
        exports["emptyJson"].as_str().unwrap()
    );
}

/// （额外）一次最多导入 50000 张，超出的截掉并标出来；截掉之后的重复不再计数（和 JS 一样）
#[test]
fn import_limit() {
    let many: Vec<Value> = (0..50002)
        .map(|i| json!({ "front": format!("w{}", i % 50001) }))
        .collect();
    let r = parse_import(&Value::Array(many).to_string(), "").unwrap();
    assert_eq!(r.cards.len(), MAX_CARDS_PER_IMPORT);
    assert!(r.truncated);
    assert_eq!(r.duplicates, 0);
    assert_eq!(r.cards.last().unwrap().front, "w49999");
    let mut exact: Vec<Value> = (0..50000).map(|i| json!(format!("w{i}"))).collect();
    exact.push(json!("w0"));
    exact.push(json!("w1"));
    let r = parse_import(&Value::Array(exact).to_string(), "").unwrap();
    assert_eq!(
        (r.cards.len(), r.truncated, r.duplicates),
        (50000, false, 2)
    );
}

/// （额外）不是 JSON 的交给页面：返回 None
#[test]
fn not_json_is_none() {
    assert!(parse_import("", "").is_none());
    assert!(parse_import("   \n\n", "").is_none());
    assert!(parse_import("a\tb", "x.txt").is_none());
    assert!(parse_import("{ broken", "x.json").is_none());
}
