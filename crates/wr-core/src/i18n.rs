//! 界面语言：`zh`（简体中文，默认）或 `en`（英文）。
//!
//! 启动时按设置 `uiLanguage` 定下来，整个进程用同一种；改了设置要重启才生效。
//! 中文是原文，英文译文就写在旁边：`tr("已眼熟", "Familiar")`。没设过（测试里）就是中文，输出和以前一样。

use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

/// 设定界面语言（`en` 之外都当中文）
pub fn set(lang: &str) {
    EN.store(lang == "en", Ordering::Relaxed);
}

pub fn is_en() -> bool {
    EN.load(Ordering::Relaxed)
}

/// `zh` 或 `en`
pub fn lang() -> &'static str {
    if is_en() {
        "en"
    } else {
        "zh"
    }
}

/// 按界面语言二选一
pub fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if is_en() {
        en
    } else {
        zh
    }
}

/// 带参数的版本：`trf!("第 {n} 次", "Time {n}")`，两边各是一个 format! 模板
#[macro_export]
macro_rules! trf {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() {
            format!($en $(, $arg)*)
        } else {
            format!($zh $(, $arg)*)
        }
    };
}

/// 系统的首选语言列表里有中文就用中文，否则用英文（只在第一次启动、还没有设置文件时用）
pub fn from_system(preferred: &[String]) -> &'static str {
    if preferred.is_empty() || preferred.iter().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("zh") || l.starts_with("yue")
    }) {
        "zh"
    } else {
        "en"
    }
}

#[cfg(test)]
mod tests {
    use super::from_system;

    #[test]
    fn chinese_anywhere_in_the_list_keeps_chinese() {
        let langs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(from_system(&langs(&["ja-JP", "zh-Hans-CN", "en-US"])), "zh");
        assert_eq!(from_system(&langs(&["zh-Hant-TW"])), "zh");
        assert_eq!(from_system(&langs(&["en-US", "ja-JP"])), "en");
        assert_eq!(from_system(&[]), "zh");
    }
}
