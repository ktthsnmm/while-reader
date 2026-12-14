//! 划词查词：在任何应用里选中单词之后弹出释义。这里是纯逻辑（系统那部分在 `src-tauri/src/ax.rs`、`src-tauri/src/select.rs`）：
//! 选中的文字核对、猜语言、从整段文字里切出所在的那一句、小窗摆在哪。

use crate::lookup::Area;

/// 选中的文字最长这么多个字，再长就不是「查一个词、一句话」了
pub const TERM_MAX: usize = 200;
/// 前后文最多带这么多个字
const CONTEXT_EACH_SIDE: usize = 300;

/// 选中的文字收拾干净：空白并成一个空格。没有字母、汉字这类内容的返回 None
pub fn clean_term(text: &str) -> Option<String> {
    let term = text.split_whitespace().collect::<Vec<_>>().join(" ");
    term.chars().any(char::is_alphabetic).then_some(term)
}

pub fn too_long(term: &str) -> bool {
    term.chars().count() > TERM_MAX
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{ff66}'..='\u{ff9f}')
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// 猜这个词是什么语言，只认得靠文字本身就能认出来的几种；认不出（拉丁字母可能是英语也可能是法语）给空字符串
pub fn guess_lang(term: &str, context: &str) -> &'static str {
    let has = |text: &str, f: fn(char) -> bool| text.chars().any(f);
    if has(term, is_kana) {
        "ja-JP"
    } else if has(term, |c| matches!(c, '\u{ac00}'..='\u{d7af}' | '\u{1100}'..='\u{11ff}')) {
        "ko-KR"
    } else if has(term, is_han) {
        // 只有汉字：看前后文，有假名就是日语。没有前后文（靠 ⌘C 读的应用）分不出中日文，给空字符串
        if has(context, is_kana) {
            "ja-JP"
        } else if context.is_empty() {
            ""
        } else {
            "zh-CN"
        }
    } else if has(term, |c| matches!(c, '\u{0400}'..='\u{04ff}')) {
        "ru-RU"
    } else {
        ""
    }
}

/// 整段文字里，选区（按 UTF-16 的开头和长度，系统就是这么给的）所在的那一句和前后文。
/// 位置对不上的返回 None。
pub fn surrounding(full: &str, start: usize, len: usize) -> Option<(String, String)> {
    let mut at = 0;
    let (mut from, mut to) = (None, None);
    let chars: Vec<char> = full.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if at == start {
            from = Some(i);
        }
        if at == start + len {
            to = Some(i);
            break;
        }
        at += c.len_utf16();
    }
    if to.is_none() && at == start + len {
        to = Some(chars.len());
    }
    let (from, to) = (from?, to?);
    if from >= to {
        return None;
    }
    // 句号、叹号、问号、换行算一句的结束；英文的点后面要跟着空白（3.14、e.g 中间的不算）
    let ends = |i: usize| match chars[i] {
        '。' | '！' | '？' | '\n' | '\r' => true,
        '.' | '!' | '?' => chars.get(i + 1).is_none_or(|n| n.is_whitespace()),
        _ => false,
    };
    let low = from.saturating_sub(CONTEXT_EACH_SIDE);
    let high = (to + CONTEXT_EACH_SIDE).min(chars.len());
    let sentence_start = (low..from).rev().find(|&i| ends(i)).map_or(low, |i| i + 1);
    let sentence_end = (to.saturating_sub(1)..high).find(|&i| ends(i)).map_or(high, |i| i + 1).max(to);
    let join = |range: &[char]| range.iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    Some((join(&chars[sentence_start..sentence_end]), join(&chars[low..high])))
}

/// 小窗和光标之间、和屏幕边缘之间留的空
const GAP: f64 = 18.0;
const MARGIN: f64 = 12.0;
const MIN_HEIGHT: f64 = 64.0;
pub const POPUP_WIDTH: f64 = 440.0;

/// 查词小窗摆在哪：光标下面，下面地方不够就上面。below 给了就照它（内容变高时不来回跳）。
/// 返回 (x, y, 宽, 高, 放在下面没有)
pub fn place_popup(area: Area, cursor: (f64, f64), height: f64, below: Option<bool>) -> (f64, f64, f64, f64, bool) {
    let width = POPUP_WIDTH.min(area.width - MARGIN * 2.0);
    let space_below = area.y + area.height - cursor.1 - GAP - MARGIN;
    let space_above = cursor.1 - area.y - GAP - MARGIN;
    // 解释出来以后会高很多：下面放得下一张卡片的高度就放下面
    let under = below.unwrap_or(space_below >= 380.0 || space_below >= space_above);
    let room = if under { space_below } else { space_above }.max(MIN_HEIGHT);
    let tall = height.clamp(MIN_HEIGHT, room).round();
    let x = (cursor.0 - width / 2.0).clamp(area.x + MARGIN, (area.x + area.width - width - MARGIN).max(area.x + MARGIN));
    let y = if under { cursor.1 + GAP } else { cursor.1 - GAP - tall };
    (x.round(), y.max(area.y + MARGIN).round(), width.round(), tall, under)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_is_cleaned() {
        assert_eq!(clean_term("  hello \n world ").as_deref(), Some("hello world"));
        assert_eq!(clean_term("123 ... "), None);
        assert_eq!(clean_term(""), None);
        assert!(too_long(&"a".repeat(201)));
        assert!(!too_long(&"字".repeat(200)));
    }

    #[test]
    fn language_is_guessed() {
        assert_eq!(guess_lang("食べる", ""), "ja-JP");
        assert_eq!(guess_lang("勉強", "毎日勉強しています"), "ja-JP");
        assert_eq!(guess_lang("学习", "我在学习"), "zh-CN");
        assert_eq!(guess_lang("勉強", ""), "");
        assert_eq!(guess_lang("사랑", ""), "ko-KR");
        assert_eq!(guess_lang("apple", "苹果 apple"), "");
    }

    #[test]
    fn sentence_around_selection() {
        let text = "First one. The cat sat on the mat. Pi is 3.14 ok.";
        let at = text.find("sat").unwrap();
        let (sentence, context) = surrounding(text, at, 3).unwrap();
        assert_eq!(sentence, "The cat sat on the mat.");
        assert_eq!(context, text);
        let at = text.find("Pi").unwrap();
        assert_eq!(surrounding(text, at, 2).unwrap().0, "Pi is 3.14 ok.");
        // UTF-16 的位置：前面有表情符号（占两个单位）
        let (sentence, _) = surrounding("😀。今日は晴れ。", 3, 2).unwrap();
        assert_eq!(sentence, "今日は晴れ。");
        // 选到最末尾
        assert_eq!(surrounding("abc", 0, 3).unwrap().0, "abc");
        assert!(surrounding("abc", 2, 9).is_none());
        assert!(surrounding("abc", 1, 0).is_none());
    }

    #[test]
    fn popup_stays_on_screen() {
        let area = Area { x: 0.0, y: 25.0, width: 1440.0, height: 875.0 };
        let (x, y, w, h, below) = place_popup(area, (5.0, 100.0), 120.0, None);
        assert_eq!((x, y, w, h, below), (12.0, 118.0, 440.0, 120.0, true));
        // 靠近底部：放上面
        let (x, y, _, h, below) = place_popup(area, (1439.0, 880.0), 120.0, None);
        assert!(!below);
        assert_eq!((x, y + h), (988.0, 862.0));
        // 内容再高也不出屏幕
        let (_, y, _, h, _) = place_popup(area, (700.0, 500.0), 4000.0, Some(true));
        assert!(y + h <= area.y + area.height);
    }
}
