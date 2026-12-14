//! 对应 test/pitch.test.js（「导出再导入音调还在」那一条在 tests/parse_import.rs 里）。

use serde_json::{json, Value};
use wr_core::pitch::{accent_label, clean_accent, morae, pitch_beats};

fn clean(v: Value) -> String {
    clean_accent(Some(&v))
}

/// 音调：规整输入
#[test]
fn clean_input() {
    assert_eq!(clean(json!(3)), "3");
    assert_eq!(clean(json!("3,0")), "3,0");
    assert_eq!(clean(json!(" 3 , 0 ")), "3,0");
    assert_eq!(clean(json!("3，0")), "3,0");
    assert_eq!(clean(json!("0,0,2")), "0,2");
    for bad in [
        json!(""),
        json!("x"),
        json!("-1"),
        json!("1.5"),
        json!("123"),
        json!(null),
        json!({}),
        json!("1,2,3,4,5"),
    ] {
        assert_eq!(clean(bad.clone()), "", "{bad}");
    }
    assert_eq!(clean_accent(None), "");
}

/// 音调：读音拆成拍，拗音算一拍，促音、拨音、长音各算一拍
#[test]
fn morae_split() {
    assert_eq!(morae("きょうしつ"), ["きょ", "う", "し", "つ"]);
    assert_eq!(morae("がっこう"), ["が", "っ", "こ", "う"]);
    assert_eq!(morae("ガイダンス"), ["ガ", "イ", "ダ", "ン", "ス"]);
    assert_eq!(
        morae("モチベーション"),
        ["モ", "チ", "ベ", "ー", "ショ", "ン"]
    );
}

/// 音调：每一拍的高低
#[test]
fn beats() {
    let shape = |reading: &str, accent: &str| {
        pitch_beats(reading, accent).map(|beats| {
            beats
                .iter()
                .map(|b| {
                    format!(
                        "{}{}{}",
                        b.text,
                        if b.high { "‾" } else { "_" },
                        if b.drop { "↓" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
    };
    assert_eq!(shape("さきほど", "0").as_deref(), Some("さ_ き‾ ほ‾ ど‾"));
    assert_eq!(
        shape("がいだんす", "1").as_deref(),
        Some("が‾↓ い_ だ_ ん_ す_")
    );
    assert_eq!(shape("つとめる", "3").as_deref(), Some("つ_ と‾ め‾↓ る_"));
    assert_eq!(shape("はし", "2").as_deref(), Some("は_ し‾↓"));
    assert_eq!(
        shape("よみかた", "3,0").as_deref(),
        Some("よ_ み‾ か‾↓ た_")
    );
    assert_eq!(pitch_beats("さきほど", ""), None);
    assert_eq!(pitch_beats("/ɪˈstæblɪʃ/", "1"), None);
    assert_eq!(pitch_beats("はし", "5"), None);
}

/// 音调：圈码数字
#[test]
fn labels() {
    assert_eq!(accent_label("3,0"), "③⓪");
    assert_eq!(accent_label("0"), "⓪");
    assert_eq!(accent_label("12"), "[12]");
    assert_eq!(accent_label(""), "");
}
