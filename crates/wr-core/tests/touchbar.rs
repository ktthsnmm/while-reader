//! 对应 test/touchbar.test.js

use serde_json::{json, Value};
use wr_core::defaults::{merge, sanitize, Settings};
use wr_core::touchbar_item::{touch_bar_item, touch_bar_support, TouchBarItem};

fn card() -> Value {
    json!({
        "id": "c1",
        "front": "生じる",
        "reading": "しょうじる",
        "back": "生，长；产生，出现",
        "example": "カビが生じる。/发霉",
        "note": "自动词",
        "color": "#34d399",
        "lang": "ja-JP",
    })
}

/// `{ ...card, ...patch }`
fn with(patch: Value) -> Value {
    let mut card = card();
    for (k, v) in patch.as_object().unwrap() {
        card[k] = v.clone();
    }
    card
}

/// 默认设置上改几项，随机数总是 0
fn item(settings: Value, payload: &Value) -> TouchBarItem {
    touch_bar_item(
        payload,
        &merge(&Settings::default(), &settings),
        &mut || 0.0,
    )
}

fn styles(runs: &[wr_core::touchbar_item::TouchBarRun]) -> Vec<&str> {
    runs.iter().map(|r| r.style).collect()
}

/// 哪些机型能在 Touch Bar 上飘弹幕
#[test]
fn which_models_support_touch_bar() {
    // Esc 是实体键的 Touch Bar 机型
    for model in [
        "MacBookPro16,1",
        "MacBookPro16,2",
        "MacBookPro16,3",
        "MacBookPro16,4",
        "MacBookPro17,1",
        "Mac14,7",
    ] {
        assert_eq!(touch_bar_support(model), "ok", "{model}");
    }
    // Esc 也在 Touch Bar 上的老机型：有 Touch Bar，但不开放
    for model in [
        "MacBookPro13,2",
        "MacBookPro13,3",
        "MacBookPro14,2",
        "MacBookPro14,3",
        "MacBookPro15,1",
        "MacBookPro15,2",
        "MacBookPro15,4",
    ] {
        assert_eq!(touch_bar_support(model), "esc", "{model}");
    }
    // 没有 Touch Bar：同代的低配、之后的新机型、台式机（JS 版的 undefined 在这里就是空串）
    for model in [
        "MacBookPro13,1",
        "MacBookPro14,1",
        "MacBookPro18,3",
        "Mac14,9",
        "MacBookAir10,1",
        "Macmini9,1",
        "",
    ] {
        assert_eq!(touch_bar_support(model), "none", "{model}");
    }
    // sysctl 的输出末尾带换行
    assert_eq!(touch_bar_support("MacBookPro17,1\n"), "ok");
}

/// Touch Bar 上显示的内容：正面和读音一出场就有，背面和例句在后面
#[test]
fn front_and_reading_first() {
    assert_eq!(
        serde_json::to_value(item(json!({}), &card())).unwrap(),
        json!({
            "id": "c1",
            "speed": Settings::default().speed,
            "reveal": false,
            "main": [
                { "text": "生じる", "style": "front", "color": "#34d399", "lang": "ja" },
                { "text": "しょうじる", "style": "reading", "lang": "ja" },
            ],
            "rest": [
                { "text": "生，长；产生，出现", "style": "back" },
                { "text": "カビが生じる。/发霉", "style": "example", "lang": "ja" },
            ],
        })
    );
}

/// Touch Bar 上的内容跟着「显示读音 / 显示例句 / 显示内容」这些设置走
#[test]
fn follows_display_settings() {
    assert_eq!(
        styles(&item(json!({ "showReading": false }), &card()).main),
        ["front"]
    );
    assert_eq!(
        styles(&item(json!({ "showExample": false }), &card()).rest),
        ["back"]
    );
    assert_eq!(
        styles(&item(json!({ "content": "front" }), &card()).rest),
        ["example"]
    );
    assert!(item(json!({ "content": "reveal" }), &card()).reveal);
    // 没有可以「稍后揭晓」的内容时，不需要揭晓
    let bare = json!({ "id": "c2", "front": "TCP" });
    assert!(!item(json!({ "content": "reveal" }), &bare).reveal);
    assert_eq!(
        serde_json::to_value(item(json!({}), &bare)).unwrap(),
        json!({ "id": "c2", "speed": Settings::default().speed, "reveal": false, "main": [{ "text": "TCP", "style": "front", "color": "#ffffff" }], "rest": [] })
    );
}

/// Touch Bar 上的颜色、截断和语言标记
#[test]
fn color_clipping_and_lang() {
    assert_eq!(
        item(json!({ "colorMode": "white" }), &card()).main[0]
            .color
            .as_deref(),
        Some("#ffffff")
    );
    let random = item(json!({ "colorMode": "random" }), &card()).main[0]
        .color
        .clone()
        .unwrap();
    assert!(
        random.len() == 7
            && random.starts_with('#')
            && random[1..]
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{random}"
    );
    // 词库颜色不合法时用白色
    assert_eq!(
        item(json!({}), &with(json!({ "color": "red" }))).main[0]
            .color
            .as_deref(),
        Some("#ffffff")
    );

    let long = item(
        json!({ "maxChars": 10 }),
        &with(json!({ "back": "一二三四五六七八九十十一十二", "example": "例".repeat(100) })),
    );
    assert_eq!(long.rest[0].text, "一二三四五六七八九…");
    assert_eq!(long.rest[1].text.chars().count(), 60);

    // 换行、多余的空白都压成一个空格：Touch Bar 上只有一行
    assert_eq!(
        item(
            json!({}),
            &with(json!({ "back": "第一行\n第二行   第三段" }))
        )
        .rest[0]
            .text,
        "第一行 第二行 第三段"
    );

    assert_eq!(
        item(json!({}), &with(json!({ "lang": "zh-TW" }))).main[0].lang,
        Some("zh-Hant")
    );
    assert_eq!(
        item(json!({}), &with(json!({ "lang": "zh-CN" }))).main[0].lang,
        Some("zh-Hans")
    );
    assert_eq!(
        item(json!({}), &with(json!({ "lang": "ko-KR" }))).main[0].lang,
        Some("ko")
    );
    // 西文不需要标语言
    let western =
        serde_json::to_value(&item(json!({}), &with(json!({ "lang": "en-US" }))).main[0]).unwrap();
    assert!(!western.as_object().unwrap().contains_key("lang"));
}

/// 「显示位置」这项设置
#[test]
fn target_setting() {
    assert_eq!(Settings::default().target, "screen");
    assert_eq!(
        sanitize(&json!({ "target": "touchbar" })).target,
        "touchbar"
    );
    assert_eq!(sanitize(&json!({ "target": "both" })).target, "both");
    assert_eq!(sanitize(&json!({ "target": "window" })).target, "screen");
    assert_eq!(sanitize(&json!({})).target, "screen");
}

/// Touch Bar 上的读音后面跟音调的圈码数字；没有音调的不变
#[test]
fn reading_shows_accent() {
    let reading = |payload: Value| {
        item(json!({}), &payload)
            .main
            .iter()
            .find(|run| run.style == "reading")
            .map(|run| run.text.clone())
    };
    assert_eq!(
        reading(with(json!({ "accent": "3,0" }))).as_deref(),
        Some("しょうじる ③⓪")
    );
    assert_eq!(
        reading(with(json!({ "accent": 0 }))).as_deref(),
        Some("しょうじる ⓪")
    );
    assert_eq!(reading(card()).as_deref(), Some("しょうじる"));
    assert_eq!(
        reading(with(json!({ "accent": "abc" }))).as_deref(),
        Some("しょうじる")
    );
}
