//! 日语音调（アクセント）（原 `src/shared/pitch.js`，页面上画音调的 `fillReading` 还在 JS 那边）。
//!
//! 卡片上可以带一个 accent 字段：「0」「3」，或者有几种读法时「3,0」（最常用的在前）。
//! 数字的意思：0 = 平板型（不下降），n = 读到第 n 拍之后下降。

use serde_json::Value;

const CIRCLED: [char; 11] = ['⓪', '①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨', '⑩'];

fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ー')
}

fn is_small(c: char) -> bool {
    "ゃゅょぁぃぅぇぉゎャュョァィゥェォヮ".contains(c)
}

/// 规整成「3」「3,0」这样的字符串；不合法的（包括没填）返回空字符串。数字和字符串都收。
pub fn clean_accent(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => clean_accent_str(s),
        Some(Value::Number(n)) => {
            clean_accent_str(&crate::js::num_value(n.as_f64().unwrap_or(f64::NAN)).to_string())
        }
        _ => String::new(),
    }
}

/// 同 [`clean_accent`]，给已经是字符串的值用。
pub fn clean_accent_str(value: &str) -> String {
    // 空白去掉，中文逗号、顿号换成英文逗号
    let mut text = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, text: &mut String| {
        if !run.is_empty() {
            if run.contains(['，', '、']) {
                text.push(',');
            }
            run.clear();
        }
    };
    for c in value.chars() {
        if crate::js::is_space(c) || c == '，' || c == '、' {
            run.push(c);
        } else {
            flush(&mut run, &mut text);
            text.push(c);
        }
    }
    flush(&mut run, &mut text);
    // ^\d{1,2}(,\d{1,2}){0,3}$
    let parts: Vec<&str> = text.split(',').collect();
    let ok = (1..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|p| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return String::new();
    }
    let mut seen: Vec<u32> = Vec::new();
    for p in parts {
        let n: u32 = p.parse().unwrap_or(0);
        if !seen.contains(&n) {
            seen.push(n);
        }
    }
    seen.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// 把假名读音拆成拍：拗音的小假名（きょ）和前一个假名算一拍，「っ」「ん」「ー」各算一拍。
pub fn morae(kana: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for ch in kana.chars() {
        match out.last_mut() {
            Some(last) if is_small(ch) => last.push(ch),
            _ => out.push(ch.to_string()),
        }
    }
    out
}

/// 圈码数字：「3,0」→「③⓪」；没有音调返回空字符串。
pub fn accent_label(accent: &str) -> String {
    let clean = clean_accent_str(accent);
    if clean.is_empty() {
        return String::new();
    }
    clean
        .split(',')
        .map(
            |n| match n.parse::<usize>().ok().and_then(|i| CIRCLED.get(i)) {
                Some(c) => c.to_string(),
                None => format!("[{n}]"),
            },
        )
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beat {
    pub text: String,
    pub high: bool,
    pub drop: bool,
}

/// 读音按拍拆开，标出每一拍的高低（画的是最常用的那种读法）。
/// 没有音调、读音不是纯假名、或者音调和拍数对不上时返回 None。
pub fn pitch_beats(reading: &str, accent: &str) -> Option<Vec<Beat>> {
    let clean = clean_accent_str(accent);
    let text = crate::js::trim(reading);
    if clean.is_empty() || text.is_empty() || !text.chars().all(is_kana) {
        return None;
    }
    let n: usize = clean.split(',').next()?.parse().ok()?;
    let beats = morae(text);
    if n > beats.len() {
        return None;
    }
    Some(
        beats
            .into_iter()
            .enumerate()
            .map(|(i, text)| Beat {
                text,
                high: if n == 0 {
                    i > 0
                } else if n == 1 {
                    i == 0
                } else {
                    i > 0 && i < n
                },
                drop: n > 0 && i == n - 1,
            })
            .collect(),
    )
}
