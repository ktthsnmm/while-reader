//! 「一条一条来」：上一条弹幕飘完了 / 读完了，下一条才出来（原 `src/shared/pace.js`）。
//! 这里只有判断，不碰窗口和计时器（由弹幕引擎来用）。

use std::collections::BTreeSet;

use crate::defaults::Settings;

/// 一条交出去之后这么久还没回报「飘出来了」，就当它没飘成，不再等它
pub const SPAWN_GRACE_MS: i64 = 1500;

/// 弹幕的哪一部分
pub type Part = &'static str;

/// 自动朗读时，这张卡片的弹幕有哪几部分是「露全了才读」的。
/// 弹幕上不显示的部分（只显示正面时的释义、关掉了显示的例句）是跟在单词后面一起读的，不单算。
pub fn awaited_parts(back: &str, example: &str, settings: &Settings) -> Vec<Part> {
    let mut parts = vec!["word"];
    if settings.speak_back && settings.content != "front" && !back.is_empty() {
        parts.push("back");
    }
    if settings.speak_example && settings.show_example && !example.is_empty() {
        parts.push("example");
    }
    parts
}

/// 上一条交出去的弹幕
#[derive(Debug, Clone, Default)]
pub struct LastSpawn {
    pub id: String,
    /// 什么时候交的
    pub at: i64,
    /// 飘出来了没有
    pub shown: bool,
    /// 是不是已经从屏幕上消失了
    pub gone: bool,
    /// 交出去那一刻屏幕上已经有几条同一张卡片的弹幕（它们先飘完，那不算这一条飘完）
    pub older: usize,
    /// 还有哪几部分没露全
    pub parts: BTreeSet<&'static str>,
}

/// 现在能不能出下一条。两个选项都没开的话随时能出。
/// afloat：屏幕上（和 Touch Bar 上）现在飘着几条；speech_idle：什么都没在读、也没有排着等读的。
pub fn clear_for_next(
    settings: &Settings,
    now: i64,
    afloat: usize,
    speech_idle: bool,
    last: Option<&LastSpawn>,
) -> bool {
    // 刚交出去、还没回话：等它飘出来再说
    let pending = last.is_some_and(|l| !l.shown && now - l.at < SPAWN_GRACE_MS);
    if settings.one_at_a_time && (afloat > 0 || pending) {
        return false;
    }
    // 没开自动朗读就没有什么可等的
    if settings.wait_for_speech && settings.speak_on_appear {
        if pending || !speech_idle {
            return false;
        }
        // 还在屏幕上、还有没露全的部分：那部分露全了还要读
        if let Some(l) = last {
            if l.shown && !l.gone && !l.parts.is_empty() {
                return false;
            }
        }
    }
    true
}
