//! 对应 test/lookup.test.js
//!
//! Rust 版的参数是有类型的：JS 测试里传 undefined / null / 数字给只收字符串的函数的那几处，
//! 在这里是 None（clean_lookup_origin）或空串（is_lookup_page、strip_theme）；数字的地址本来就过不了检查。
//! JSON 里写不出 Infinity，`height: Infinity` 改成字符串 "Infinity"（Number('Infinity') 一样是 Infinity）。

use serde_json::{json, Value};
use wr_core::lookup::{
    clean_lookup_origin, is_lookup_page, is_lookup_page_at, lookup_page_url, lookup_page_url_at, place_lookup,
    reader_message, strip_font_size, strip_theme, Area, Band, Placement, ReaderMessage, LOOKUP_ORIGIN,
    LOOKUP_START_LINK, OWN_LOOKUP_ORIGIN, OWN_LOOKUP_PATH, PLAYER_LOOKUP_PATH,
};

/// 服务的地址：只认本机的 http://localhost:端口，别的一律退回默认的
#[test]
fn clean_origin_only_localhost() {
    assert_eq!(LOOKUP_ORIGIN, "http://localhost:5177");
    assert_eq!(
        clean_lookup_origin(Some("http://localhost:5199")),
        "http://localhost:5199"
    );
    assert_eq!(
        clean_lookup_origin(Some(" http://localhost:5199/ ")),
        "http://localhost:5199"
    );
    assert_eq!(clean_lookup_origin(None), LOOKUP_ORIGIN);
    for bad in [
        "5199",
        "",
        "localhost:5199",
        "https://localhost:5199",
        "http://127.0.0.1:5199",
        "http://example.com:5199",
        "http://localhost.example.com:5199",
        "http://localhost:5199/reader.html",
        "http://localhost:5199@example.com",
        "http://localhost:5",
        "file:///etc/passwd",
    ] {
        assert_eq!(clean_lookup_origin(Some(bad)), LOOKUP_ORIGIN, "{bad}");
    }
}

/// 查词页面的地址：小窗、整章；嵌在自己页面里时不要底色、配色跟着自己
#[test]
fn page_url() {
    assert_eq!(
        lookup_page_url(LOOKUP_ORIGIN, "strip", None, false),
        "http://localhost:5177/reader.html?mode=strip"
    );
    assert_eq!(
        lookup_page_url(LOOKUP_ORIGIN, "strip", Some("eye"), false),
        "http://localhost:5177/reader.html?mode=strip&theme=eye"
    );
    assert_eq!(
        lookup_page_url("http://localhost:5199", "page", Some("dark"), true),
        "http://localhost:5199/reader.html?mode=page&bg=none&theme=dark"
    );
    // 不认得的样子按整章算
    assert_eq!(
        lookup_page_url(LOOKUP_ORIGIN, "whatever", None, false),
        "http://localhost:5177/reader.html?mode=page"
    );
}

/// 窗口、框架里只许装查词页面：别的地址、别的页面、长得像的都不算
#[test]
fn only_lookup_page_allowed() {
    assert!(is_lookup_page(
        LOOKUP_ORIGIN,
        &lookup_page_url(LOOKUP_ORIGIN, "strip", Some("auto"), false)
    ));
    assert!(is_lookup_page(
        LOOKUP_ORIGIN,
        "http://localhost:5177/reader.html"
    ));
    for bad in [
        "http://localhost:5177/",
        "http://localhost:5177/index.html?next=/reader.html",
        "http://localhost:5177/reader.html.evil",
        "http://localhost:5177/x/reader.html",
        "http://localhost:51770/reader.html",
        "http://localhost:5177.example.com/reader.html",
        "http://example.com/reader.html",
        "https://localhost:5177/reader.html",
        "file:///reader.html",
        LOOKUP_START_LINK,
        "about:blank",
        "",
    ] {
        assert!(!is_lookup_page(LOOKUP_ORIGIN, bad), "{bad}");
    }
}

/// 小窗的配色、字号跟着阅读带：深色底配深色，米色底配暖色；带子的字调大了，小窗里的字也大一些
#[test]
fn strip_theme_and_font_size() {
    assert_eq!(strip_theme("dark"), "dark");
    assert_eq!(strip_theme("cream"), "eye");
    assert_eq!(strip_theme("clear"), "auto");
    assert_eq!(strip_theme(""), "auto");

    assert_eq!(strip_font_size(&json!(18)), 19.0);
    assert_eq!(strip_font_size(&json!(34)), 19.0);
    assert_eq!(strip_font_size(&json!(40)), 22.0);
    assert_eq!(strip_font_size(&json!(50)), 28.0);
    assert_eq!(strip_font_size(&json!(80)), 30.0);
    assert_eq!(strip_font_size(&json!("abc")), 19.0);
}

fn message(data: Value) -> Option<Value> {
    reader_message(&data).map(|m| serde_json::to_value(m).unwrap())
}

/// 查词页面发来的消息：认得的核对成固定的样子，不认得的、缺东西的一律不要
#[test]
fn reader_messages() {
    assert_eq!(
        message(
            json!({ "from": "reader", "type": "ready", "mode": "strip", "version": 1, "extra": "x" })
        ),
        Some(json!({ "type": "ready" }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "close" })),
        Some(json!({ "type": "close" }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "down" })),
        Some(json!({ "type": "down" }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "up" })),
        Some(json!({ "type": "up" }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "size", "height": 123.2 })),
        Some(json!({ "type": "size", "height": 124 }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "size", "height": 0 })),
        Some(json!({ "type": "size", "height": 0 }))
    );
    // 高得离谱的压到一个上限
    assert_eq!(
        message(json!({ "from": "reader", "type": "size", "height": 1e9 })),
        Some(json!({ "type": "size", "height": 4000 }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "busy", "busy": true })),
        Some(json!({ "type": "busy", "busy": true }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "busy", "busy": "yes" })),
        Some(json!({ "type": "busy", "busy": false }))
    );
    assert_eq!(
        message(json!({ "from": "reader", "type": "read-from", "para": 7 })),
        Some(json!({ "type": "read-from", "para": 7 }))
    );

    for bad in [
        json!(null),
        json!("ready"),
        json!(42),
        json!([]),
        json!({}),
        json!({ "type": "ready" }),
        json!({ "from": "host", "type": "ready" }),
        json!({ "from": "reader" }),
        json!({ "from": "reader", "type": "eval", "code": "x" }),
        json!({ "from": "reader", "type": "size" }),
        json!({ "from": "reader", "type": "size", "height": -1 }),
        json!({ "from": "reader", "type": "size", "height": "tall" }),
        json!({ "from": "reader", "type": "size", "height": "Infinity" }),
        json!({ "from": "reader", "type": "read-from" }),
        json!({ "from": "reader", "type": "read-from", "para": -1 }),
        json!({ "from": "reader", "type": "read-from", "para": 1.5 }),
        json!({ "from": "reader", "type": "read-from", "para": "3" }),
    ] {
        assert_eq!(reader_message(&bad), None, "{bad}");
    }
}

/// 一块 1440×900 的屏幕，可用区域从菜单栏下面开始
const AREA: Area = Area {
    x: 0.0,
    y: 25.0,
    width: 1440.0,
    height: 875.0,
};

/// 小窗摆在哪：带子在上面、中间时放下面，跟着光标左右走，不出屏幕
#[test]
fn place_below_band() {
    let band = Band {
        top: 40.0,
        bottom: 110.0,
    };
    let at = place_lookup(AREA, band, 180.0, 700.0, Some(true));
    assert_eq!(
        at,
        Placement {
            x: 340.0,
            y: 25.0 + 110.0 + 10.0,
            width: 720.0,
            height: 180.0,
            below: true
        }
    );

    // 光标在屏幕最左、最右：靠边留一点空，不出去
    assert_eq!(place_lookup(AREA, band, 180.0, 5.0, Some(true)).x, 12.0);
    assert_eq!(
        place_lookup(AREA, band, 180.0, 1439.0, Some(true)).x,
        1440.0 - 720.0 - 12.0
    );

    // 内容比带子下面的地方还高：只占到屏幕底，剩下的在小窗里滚
    let tall = place_lookup(AREA, band, 3000.0, 700.0, Some(true));
    assert_eq!(tall.y, 145.0);
    assert_eq!(tall.y + tall.height, 25.0 + 875.0 - 12.0);
    // 内容还没排出来（高度是 0）：先给一个最小的高度
    assert_eq!(
        place_lookup(AREA, band, 0.0, 700.0, Some(true)).height,
        64.0
    );
}

/// 小窗摆在哪：带子在屏幕下方时放上面，内容变高时底边不动、往上长
#[test]
fn place_above_band() {
    let band = Band {
        top: 760.0,
        bottom: 830.0,
    };
    let short = place_lookup(AREA, band, 120.0, 700.0, Some(false));
    let long = place_lookup(AREA, band, 420.0, 700.0, Some(false));
    assert!(!short.below);
    assert_eq!(short.y + short.height, 25.0 + 760.0 - 10.0);
    assert_eq!(long.y + long.height, 25.0 + 760.0 - 10.0);
    assert_eq!(long.height, 420.0);
    assert!(long.y < short.y);
    // 再高也不顶出屏幕上边
    let huge = place_lookup(AREA, band, 3000.0, 700.0, Some(false));
    assert_eq!(huge.y, 25.0 + 12.0);
    assert_eq!(huge.y + huge.height, 25.0 + 760.0 - 10.0);
}

/// 小窗摆在哪：第二块屏幕（坐标不从零开始）、很窄的屏幕、没说放哪边
#[test]
fn place_on_other_screens() {
    // 第二块屏幕在右边
    let second = Area {
        x: 1440.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let at = place_lookup(
        second,
        Band {
            top: 500.0,
            bottom: 580.0,
        },
        200.0,
        1440.0 + 960.0,
        Some(true),
    );
    assert_eq!(
        at,
        Placement {
            x: 1440.0 + 960.0 - 360.0,
            y: 590.0,
            width: 720.0,
            height: 200.0,
            below: true
        }
    );

    // 很窄的屏幕：宽度至少 360，但不超过屏幕
    let narrow_band = Band {
        top: 10.0,
        bottom: 80.0,
    };
    let narrow = |width: f64| Area {
        x: 0.0,
        y: 0.0,
        width,
        height: 800.0,
    };
    assert_eq!(
        place_lookup(narrow(600.0), narrow_band, 100.0, 300.0, None).width,
        360.0
    );
    assert_eq!(
        place_lookup(narrow(300.0), narrow_band, 100.0, 150.0, None).width,
        276.0
    );

    // 没说放哪边：哪边地方大放哪边
    let top_band = Band {
        top: 40.0,
        bottom: 110.0,
    };
    let bottom_band = Band {
        top: 760.0,
        bottom: 830.0,
    };
    assert!(place_lookup(AREA, top_band, 100.0, 700.0, None).below);
    assert!(!place_lookup(AREA, bottom_band, 100.0, 700.0, None).below);
}

/// 自带的查词页面：地址、只认它自己的那一页
#[test]
fn own_lookup_page() {
    let origin = OWN_LOOKUP_ORIGIN;
    assert_eq!(origin, "tauri://localhost");
    assert_eq!(OWN_LOOKUP_PATH, "/renderer/lookup/index.html");
    assert_eq!(
        lookup_page_url_at(origin, OWN_LOOKUP_PATH, "strip", Some("eye"), false),
        "tauri://localhost/renderer/lookup/index.html?mode=strip&theme=eye"
    );
    assert_eq!(
        lookup_page_url_at(origin, OWN_LOOKUP_PATH, "page", None, true),
        "tauri://localhost/renderer/lookup/index.html?mode=page&bg=none"
    );
    assert!(is_lookup_page_at(origin, "tauri://localhost/renderer/lookup/index.html?mode=strip", OWN_LOOKUP_PATH));
    assert!(!is_lookup_page_at(origin, "tauri://localhost/renderer/manager/index.html", OWN_LOOKUP_PATH));
    assert!(!is_lookup_page_at(origin, "tauri://localhost/reader.html", OWN_LOOKUP_PATH));
    assert!(!is_lookup_page_at(origin, "tauri://evil/renderer/lookup/index.html", OWN_LOOKUP_PATH));
    // 不给 path 还是播放器的那一页
    assert!(!is_lookup_page(origin, "tauri://localhost/renderer/lookup/index.html"));
    assert_eq!(PLAYER_LOOKUP_PATH, "/reader.html");
}

/// 查词、收藏：只核对编号，内容交给 save 模块
#[test]
fn explain_and_save_messages() {
    let explain = json!({ "from": "reader", "type": "explain", "id": "e-1", "term": "猫", "sentence": "猫がいる。" });
    assert_eq!(reader_message(&explain), Some(ReaderMessage::Explain { id: "e-1".into(), data: explain.clone() }));
    let save = json!({ "from": "reader", "type": "save", "id": "s_2", "term": "猫" });
    assert_eq!(reader_message(&save), Some(ReaderMessage::Save { id: "s_2".into(), data: save.clone() }));
    let long = "x".repeat(41);
    for id in [Value::Null, json!(3), json!(""), json!("a b"), json!(long), json!("<x>")] {
        assert_eq!(reader_message(&json!({ "from": "reader", "type": "explain", "id": id })), None, "{id}");
    }
    assert_eq!(reader_message(&json!({ "from": "host", "type": "explain", "id": "e" })), None);    // 会员已经去掉了：旧页面发来的「开通会员」不认
    assert_eq!(reader_message(&json!({ "from": "reader", "type": "open-membership" })), None);
}
