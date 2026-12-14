//! 对应 test/pace.test.js

use std::collections::BTreeSet;

use serde_json::json;
use wr_core::defaults::{sanitize, Settings};
use wr_core::pace::{awaited_parts, clear_for_next, LastSpawn, SPAWN_GRACE_MS};

fn last(f: impl FnOnce(&mut LastSpawn)) -> LastSpawn {
    let mut l = LastSpawn {
        at: 0,
        shown: true,
        gone: false,
        ..Default::default()
    };
    f(&mut l);
    l
}

fn parts(list: &[&'static str]) -> BTreeSet<&'static str> {
    list.iter().copied().collect()
}

fn off() -> Settings {
    Settings {
        one_at_a_time: false,
        wait_for_speech: false,
        speak_on_appear: true,
        ..Settings::default()
    }
}

/// 两个选项默认都关着，设置里只认布尔值
#[test]
fn defaults_and_booleans() {
    let d = Settings::default();
    assert!(!d.one_at_a_time);
    assert!(!d.wait_for_speech);
    assert!(sanitize(&json!({ "oneAtATime": true, "waitForSpeech": true })).one_at_a_time);
    assert!(!sanitize(&json!({ "oneAtATime": "yes", "waitForSpeech": 1 })).wait_for_speech);
}

/// 都没开：随时能出下一条
#[test]
fn both_off() {
    let l = last(|l| l.parts = parts(&["word"]));
    assert!(clear_for_next(&off(), 10_000, 5, false, Some(&l)));
}

/// 飘完一条再飘下一条：屏幕上还有就等着
#[test]
fn one_at_a_time() {
    let on = Settings {
        one_at_a_time: true,
        ..off()
    };
    assert!(!clear_for_next(&on, 10_000, 1, true, None));
    assert!(clear_for_next(
        &on,
        10_000,
        0,
        true,
        Some(&last(|l| l.gone = true))
    ));
    assert!(clear_for_next(&on, 10_000, 0, false, None));
    assert!(!clear_for_next(
        &on,
        500,
        0,
        true,
        Some(&last(|l| l.shown = false))
    ));
    assert!(clear_for_next(
        &on,
        SPAWN_GRACE_MS,
        0,
        true,
        Some(&last(|l| l.shown = false))
    ));
}

/// 读完一条再飘下一条：还在读、还有没露全的部分就等着
#[test]
fn wait_for_speech() {
    let on = Settings {
        wait_for_speech: true,
        ..off()
    };
    assert!(clear_for_next(&on, 10_000, 3, true, None));
    assert!(!clear_for_next(&on, 10_000, 0, false, None));
    assert!(!clear_for_next(
        &on,
        10_000,
        0,
        true,
        Some(&last(|l| l.parts = parts(&["example"])))
    ));
    assert!(clear_for_next(&on, 10_000, 0, true, Some(&last(|_| {}))));
    assert!(clear_for_next(
        &on,
        10_000,
        0,
        true,
        Some(&last(|l| {
            l.gone = true;
            l.parts = parts(&["example"]);
        }))
    ));
    assert!(!clear_for_next(
        &on,
        500,
        0,
        true,
        Some(&last(|l| l.shown = false))
    ));
    let quiet = Settings {
        speak_on_appear: false,
        ..on
    };
    assert!(clear_for_next(
        &quiet,
        10_000,
        0,
        false,
        Some(&last(|l| l.parts = parts(&["word"])))
    ));
}

/// 一条弹幕有哪几部分要等露全了才读
#[test]
fn awaited() {
    let s = Settings {
        speak_back: true,
        speak_example: true,
        content: "both".into(),
        show_example: true,
        ..Settings::default()
    };
    assert_eq!(
        awaited_parts("失调", "栄養失調。", &s),
        ["word", "back", "example"]
    );
    assert_eq!(
        awaited_parts(
            "失调",
            "栄養失調。",
            &Settings {
                speak_back: false,
                ..s.clone()
            }
        ),
        ["word", "example"]
    );
    assert_eq!(
        awaited_parts(
            "失调",
            "栄養失調。",
            &Settings {
                content: "front".into(),
                show_example: false,
                ..s.clone()
            }
        ),
        ["word"]
    );
    assert_eq!(awaited_parts("", "", &s), ["word"]);
}

/// 飘法：默认横着飘，只认 scroll / bounce
#[test]
fn motion_setting() {
    assert_eq!(Settings::default().motion, "scroll");
    assert_eq!(sanitize(&json!({ "motion": "bounce" })).motion, "bounce");
    assert_eq!(sanitize(&json!({ "motion": "spin" })).motion, "scroll");
}
