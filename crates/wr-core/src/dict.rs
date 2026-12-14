//! 系统词典查到的内容怎么整理：哪些词值得查、显示多长，收进「生词本」时背面写什么。
//! 真正去查在应用本体里（`src-tauri/src/dict.rs`），这里只处理文字。

use serde::Serialize;

use crate::js;

/// 比这个长的是句子，词典查不了
pub const TERM_MAX: usize = 40;
/// 一本词典最多带这么多字给页面（run 这种词一本就有上万字）
const TEXT_MAX: usize = 6000;
/// 弹幕上飘的释义最多这么长
const GLOSS_MAX: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// 词典的名字
    pub name: String,
    /// 查到的全文（断好行、截过长度）
    pub text: String,
    /// 读音（认得出来才有）
    pub reading: String,
    /// 收进生词本时写在背面的短释义
    pub gloss: String,
    /// 短释义是中文的：中文界面收藏时优先用
    pub chinese: bool,
    /// 词条开头就是查的这个词（不是从别的语言反着查到的）：收藏时优先用这样的
    pub direct: bool,
}

pub fn worth_looking(term: &str) -> bool {
    let term = term.trim();
    !term.is_empty() && term.chars().count() <= TERM_MAX && !term.contains('\n')
}

pub fn entry(name: &str, term: &str, raw: &str) -> Option<Entry> {
    let raw = raw.trim();
    if raw.is_empty() || is_stray(term, raw) {
        return None;
    }
    let japanese = japanese_head(term, raw);
    let glued = is_glued(term, raw);
    let sound = english_reading(raw);
    let translation = glued.then(|| translation(raw)).flatten();
    let (reading, gloss) = match &japanese {
        Some((reading, rest)) => (reading.clone(), tidy(term, rest)),
        // 柯林斯这种把词头、读音、词形连着写的：只取后面跟着的中文释义
        None if glued => (String::new(), translation.clone().or_else(|| first_han(raw)).unwrap_or_else(|| tidy(term, raw))),
        // 竖线里的是读音、词形变化
        None if is_english(raw) => (sound.unwrap_or_default(), first_sense(raw)),
        None => (String::new(), tidy(term, raw)),
    };
    Some(Entry {
        name: name.trim().to_string(),
        text: js::slice(&break_lines(raw), TEXT_MAX).to_string(),
        chinese: translation.is_some(),
        reading,
        gloss,
        direct: !glued && (japanese.is_some() || is_direct(term, raw)),
    })
}

/// 比词头用：不看分节点、重音记号、大小写
fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '･' | '·' | '‧' | '・' | ' ' | '-' | '(' | ')' | '\u{300}'..='\u{36f}'))
        .map(|c| match c {
            'á' | 'à' => 'a',
            'é' | 'è' => 'e',
            'í' | 'ì' => 'i',
            'ó' | 'ò' => 'o',
            'ú' | 'ù' => 'u',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// 查的是英文，出来的却是别的文字的词条、开头也没提到这个词（run 查到拼音 rùn 的「润」）：不算查到
fn is_stray(term: &str, raw: &str) -> bool {
    let latin_term = term.chars().all(|c| !c.is_alphabetic() || c < '\u{250}');
    let latin_head = raw.chars().find(|c| c.is_alphabetic()).is_some_and(|c| c < '\u{250}');
    latin_term && !latin_head && !raw.chars().take(TERM_MAX).collect::<String>().to_lowercase().contains(&term.to_lowercase())
}

/// embarked → em･bark、running → run：只比开头几个字母
fn is_direct(term: &str, raw: &str) -> bool {
    let term = compact(term);
    let len = term.chars().count();
    let stem: String = term.chars().take(len.saturating_sub(3).max(3)).collect();
    compact(&raw.chars().take(TERM_MAX * 2).collect::<String>()).starts_with(&stem)
}

fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ヿ')
}

/// 日语词典的开头是「たべる 【食べる】」：返回（读音，后面的内容）。查的是变形（食べた）时读音对不上，不给
fn japanese_head(term: &str, raw: &str) -> Option<(String, String)> {
    let (before, after) = raw.split_once('【')?;
    let (written, rest) = after.split_once('】')?;
    let sound: String = before.split_whitespace().next()?.chars().filter(|c| !matches!(c, '・' | '･' | '-' | '‐')).collect();
    if before.chars().count() > TERM_MAX || sound.is_empty() || !sound.chars().all(is_kana) {
        return None;
    }
    let written = compact(written);
    let stem: String = term.chars().take(term.chars().count().saturating_sub(1).max(1)).collect();
    if !written.starts_with(&compact(&stem)) && sound != term {
        return None;
    }
    let reading = if written == compact(term) && sound != term { sound } else { String::new() };
    Some((reading, rest.to_string()))
}

/// 「journeyjourneydʒɜː…」「embarkembark…」：开头同一个词连着写了两遍
fn is_glued(term: &str, raw: &str) -> bool {
    let head: Vec<char> = raw.chars().take(TERM_MAX * 2).flat_map(char::to_lowercase).collect();
    let start: Vec<char> = term.to_lowercase().chars().take(3).collect();
    // 两遍之间什么都不隔才算（WISDOM 的「set | set | …」是词头加读音，不算）
    let word = |chunk: &[char]| chunk.iter().all(|c| c.is_alphabetic() || matches!(c, ' ' | '-')) && chunk.last().is_some_and(|c| c.is_alphabetic());
    start.iter().all(char::is_ascii) && head.starts_with(&start) && (start.len()..=head.len() / 2).any(|n| head[..n] == head[n..n * 2] && word(&head[..n]))
}

fn is_kana_letter(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ')
}

/// 英和词典：「词头 | 音标 | 词形 | … | C1 ｟…｠ «…» 第一条释义 ▸ 例句 . 2 …」只要第一条释义
fn first_sense(raw: &str) -> String {
    // 竖线隔开的前几段是读音、词形，往后找到第一段真有释义的（派生词那几段排在后面）
    raw.split('▸').next().unwrap_or_default().split('|').map(sense_of).find(|s| !s.is_empty()).unwrap_or_default()
}

fn sense_of(body: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0u32;
    for c in body.chars() {
        match c {
            // 用法、语体、学科、主语提示
            '«' | '｟' | '〘' | '〖' | '〈' | '〚' | '【' => depth += 1,
            '»' | '｠' | '〙' | '〗' | '〉' | '〛' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    // 释义从第一个汉字、假名或括号开始；前面是词形、义项号、C/U
    let japanese = |c: char| is_kana_letter(c) || matches!(c, '\u{3400}'..='\u{9fff}' | '(' | '（' | '［' | '[');
    let mut text = plain.as_str();
    loop {
        text = &text[text.find(japanese).unwrap_or(text.len())..];
        // 「名詞複～s」的「複」是复数形式的意思
        let plural = text.strip_prefix('複').filter(|rest| rest.starts_with(['～', '~', ' ']));
        match ["自動詞", "他動詞", "名詞", "形容詞", "副詞", "動詞"].iter().find_map(|pos| text.strip_prefix(pos)).or(plural) {
            Some(rest) => text = rest,
            None => break,
        }
    }
    let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // 带 ! → 的括号是用法说明
    while let Some((from, to)) = words.match_indices(['(', '（']).find_map(|(from, _)| {
        let to = from + words[from..].find([')', '）'])?;
        let to = to + words[to..].chars().next()?.len_utf8();
        words[from..to].contains(['!', '→']).then_some((from, to))
    }) {
        words.replace_range(from..to, "");
    }
    let mut start = words.as_str();
    loop {
        let rest = start.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
        let rest = ["比較なし", "自動詞", "他動詞", "名詞", "形容詞", "CU"].iter().find_map(|label| rest.strip_prefix(label)).unwrap_or(rest);
        if rest.len() == start.len() {
            break;
        }
        start = rest;
    }
    // 下一个义项（「 2b」）、下一种词性、句号之后都不要
    let next_number = start.match_indices(' ').find(|(i, _)| start[i + 1..].starts_with(|c: char| c.is_ascii_digit())).map(|(i, _)| i);
    let marks = [" . ", ". ", " 他動詞", " 自動詞", " 名詞"];
    let end = marks.iter().filter_map(|mark| start.find(mark)).chain(next_number).min().unwrap_or(start.len());
    let words = start[..end].to_string();
    // 只剩括号、记号的（音标里的 (ː)）不算释义
    if !words.chars().any(|c| is_kana_letter(c) || matches!(c, '\u{3400}'..='\u{9fff}')) {
        return String::new();
    }
    js::slice(words.trim_end_matches(['.', ';', ',', ' ']), GLOSS_MAX).to_string()
}

/// 英文解释的句号后面跟着的那段中文（「…travel.旅行；行程There…」）。前面的「副词用法」之类只是小标题
fn translation(raw: &str) -> Option<String> {
    let found: Vec<String> = raw
        .match_indices('.')
        .filter_map(|(at, _)| {
            let rest = &raw[at + 1..];
            rest.starts_with(|c: char| matches!(c, '（' | '\u{3400}'..='\u{9fff}')).then(|| first_han(rest)).flatten()
        })
        // 语法说明（「副词用法」「在其大多数用法中，」「与…连用」）不是意思
        .filter(|text| text.chars().count() > 1 && !text.ends_with('，') && !["用法", "口语", "后接", "连用", "同上"].iter().any(|note| text.contains(note)))
        .collect();
    // 带分号的是「跑；奔跑」这种正经译文
    found.iter().find(|text| text.contains('；')).or(found.first()).cloned()
}

fn first_han(raw: &str) -> Option<String> {
    let han = |c: char| matches!(c, '\u{3400}'..='\u{9fff}');
    let from = raw.find(|c| han(c) || c == '（')?;
    let text: String = raw[from..].chars().take_while(|&c| han(c) || matches!(c, '；' | '，' | '、' | '（' | '）' | '…')).collect();
    Some(js::slice(&text, GLOSS_MAX).to_string())
}

/// 词典给的是一整段：在例句、义项前换行
fn break_lines(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 64);
    for c in raw.chars() {
        if matches!(c, '▸' | '①' | '②' | '③' | '④' | '⑤' | '⑥' | '⑦' | '⑧' | '⑨') && !out.is_empty() {
            out.push('\n');
        }
        out.push(c);
    }
    out
}

/// 英和词典的「词头 | 读音 | …」：第一条竖线前面是个短短的外文词头。中文词典也用竖线隔例句，那种不算
fn is_english(raw: &str) -> bool {
    let mut parts = raw.split('|');
    let (Some(head), Some(_), Some(_)) = (parts.next(), parts.next(), parts.next()) else { return false };
    head.chars().count() <= TERM_MAX && !head.chars().any(|c| matches!(c, '\u{3000}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}'))
}

/// 两条竖线中间的音标
fn english_reading(raw: &str) -> Option<String> {
    let mut parts = raw.split('|');
    let (head, sound, _) = (parts.next()?, parts.next()?.trim(), parts.next()?);
    let cjk = |c: char| matches!(c, '\u{3000}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}');
    let fits = |s: &str| !s.is_empty() && s.chars().count() <= TERM_MAX && !s.chars().any(cjk);
    (fits(head.trim()) && fits(sound)).then(|| sound.to_string())
}

fn tidy(term: &str, body: &str) -> String {
    let first = body.split('▸').next().unwrap_or_default();
    let mut text = String::new();
    // «from/to» 和带 ! → ↔ 的括号是用法提示，飘在弹幕上用不着
    let mut rest = first;
    while let Some(c) = rest.chars().next() {
        let close = match c {
            '«' => Some('»'),
            '(' => Some(')'),
            '（' => Some('）'),
            _ => None,
        };
        if let Some(end) = close.and_then(|close| rest.find(close).map(|i| i + close.len_utf8())) {
            let inside = &rest[..end];
            if c == '«' || inside.contains(['!', '→', '↔']) {
                rest = &rest[end..];
                continue;
            }
        }
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    let mut words = text.split_whitespace().peekable();
    // 开头的词条本身（或它的原形：查 embarked 到的是 em･bark）不用再写一遍
    let term = compact(term);
    if words.peek().map(|w| compact(w)).is_some_and(|w| w == term || (w.chars().count() >= 3 && term.starts_with(&w))) {
        words.next();
    }
    js::slice(&words.collect::<Vec<_>>().join(" "), GLOSS_MAX).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_terms_only() {
        assert!(worth_looking("journey"));
        assert!(!worth_looking(""));
        assert!(!worth_looking(&"a".repeat(41)));
        assert!(!worth_looking("two\nlines"));
    }

    #[test]
    fn english_japanese_entry() {
        let e = entry("ウィズダム", "embarked", "em･bark | ɪmbɑ́ːrk | 動詞～s | -s |; ～ing 自動詞1 【船に】乗船する(go on board) «on» (↔ disembark); «…へ» 船出する ▸ embark for Kobe.").unwrap();
        assert_eq!(e.reading, "ɪmbɑ́ːrk");
        assert!(e.direct);
        assert_eq!(e.gloss, "乗船する(go on board) (↔ disembark); 船出する");
        assert!(e.text.contains("\n▸"));
    }

    #[test]
    fn reverse_entry_is_marked() {
        let e = entry("大辞林", "journey", "ジャーニー 1journey旅。小旅行。").unwrap();
        assert!(!e.direct);
        assert_eq!(e.reading, "");
        assert_eq!(e.gloss, "ジャーニー 1journey旅。小旅行。");
    }

    #[test]
    fn headword_is_not_repeated_and_gloss_is_short() {
        let e = entry("成语", "光阴似箭", &format!("光阴似箭 guāng yīn▸ 例 {}", "长".repeat(9000))).unwrap();
        assert_eq!(e.gloss, "guāng yīn");
        assert!(e.text.chars().count() <= TEXT_MAX);
        assert!(entry("x", "a", "  ").is_none());
    }

    #[test]
    fn chinese_pipes_are_not_a_reading() {
        let e = entry("现汉", "饿", "饿 è ①肚子空，想吃东西：饥饿 | 现在很饿 | 挨饿。").unwrap();
        assert_eq!(e.reading, "");
        assert!(e.gloss.contains("现在很饿"), "{}", e.gloss);
    }

    #[test]
    fn japanese_headword() {
        let e = entry("大辞林", "食べる", "た・べる 2【食べる】（動バ下一）① 食物をかんで飲み込む。").unwrap();
        assert!(e.direct);
        assert_eq!(e.reading, "たべる");
        assert!(e.gloss.starts_with("（動バ下一）"), "{}", e.gloss);
        let past = entry("中日", "食べた", "たべる 【食べる】 1[食する] 吃").unwrap();
        assert!(past.direct);
        assert_eq!(past.reading, "");
    }

    #[test]
    fn glued_and_stray_entries() {
        let e = entry("柯林斯", "journey", "journeyjourneydʒɜːʳni journeys N-COUNTWhen you travel.旅行；行程There is").unwrap();
        assert!(!e.direct);
        assert_eq!(e.gloss, "旅行；行程");
        assert!(entry("中日", "run", "润 (繁潤) rùn 部首 氵").is_none());
        assert!(entry("英和", "took", "take | teɪk | 動詞").is_some());
        assert!(entry("英和", "carry out", "cárry(-)òut 他動詞 実行する").unwrap().direct);
    }

    #[test]
    fn only_the_first_sense() {
        let e = entry("英和", "evolved", "e･volve | ɪvɑ́(ː)lv|ɪvɔ́lv | 動詞～s | -z |; ～d | -d |; evolving 自動詞1 〘生物〙 «…から» (徐々に)進化する «from» . 2 〈物･事が〉 発達する").unwrap();
        assert_eq!(e.gloss, "(徐々に)進化する");
        let e = entry("英和", "frontier", "fron･tier | frʌntɪ́ər|-́- | 名詞複～s | -z | C1 ｟主に英｠ «…間の» 国境(地帯); 境界 «between» (→ border 類義 )▸ on").unwrap();
        assert!(e.gloss.starts_with("国境(地帯); 境界"), "{}", e.gloss);
        assert_eq!(e.gloss, "国境(地帯); 境界");
        let e = entry("英和", "serendipity", "ser･en･dip･i･ty | sèrəndɪ́pəti | 名詞U｟文｠ 偶然に大発見をする幸運(!文); その才能〘物語〙. sèr･en･díp･i･tous | -təs | 形容詞").unwrap();
        assert_eq!(e.gloss, "偶然に大発見をする幸運; その才能");
        assert!(entry("柯林斯", "embarked", "embarkembarkɪmbɑːk VERB start.着手；开始做He").unwrap().chinese);
        let e = entry("柯林斯", "run", "runrunrʌn RUN 的过去分词和原形相同。VERB When you run, you move quickly.跑；奔跑I run").unwrap();
        assert_eq!(e.gloss, "跑；奔跑");
        for word in ["set", "bed", "red", "send"] {
            let e = entry("英和", word, &format!("{word} | {word} | 名詞複～s | -z | C1 寝台")).unwrap();
            assert!(e.direct && !e.chinese, "{word}");
            assert_eq!(e.gloss, "寝台", "{word}");
        }
        let e = entry("英和", "get", "get | ɡet | 他動詞1 (!注) 1 買う 2b 手に入れる").unwrap();
        assert_eq!(e.gloss, "買う");
    }
}
