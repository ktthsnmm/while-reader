//! 照着 JavaScript 的行为写的几个小工具。
//!
//! 这个 crate 是从 Electron 版（`src/main`、`src/shared` 里的 JS）移植过来的。老版本存下来的数据（词库、进度、设置、书架）
//! 要原样读进来，有些地方就得和 JS 一模一样：字符串长度按 UTF-16 算（`"😀".length === 2`）、`trim()` 去掉哪些空白、
//! `Number(x)` 怎么把字符串变成数字……都集中在这里，别处不要各写各的。

use rand::RngCore;
use serde::Serializer;
use serde_json::Value;

/// JS 正则里的 `\s`、`String.prototype.trim()` 认的空白：WhiteSpace + LineTerminator。
/// 比 Rust 的 `char::is_whitespace` 多一个 U+FEFF（BOM），少几个控制字符（U+0085 等 JS 不认）。
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `s.trim()`
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.length`：UTF-16 码元的个数。
pub fn len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, max)`：最多留 `max` 个 UTF-16 码元。JS 会把一个 emoji 从中间切开，这里切在它前面（Rust 的字符串不能存半个字）。
pub fn slice(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// `[...s].length`：按码点数的长度。
pub fn char_count(s: &str) -> usize {
    s.chars().count()
}

/// `[...s].slice(0, max).join('')`：最多留 `max` 个码点。
pub fn char_slice(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `s.replace(/\s+/g, ' ')`：连续的空白并成一个空格。
pub fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// 很多地方的写法：`typeof value === 'string' ? value.trim().slice(0, max) : ''`
pub fn text(value: Option<&Value>, max: usize) -> String {
    match value {
        Some(Value::String(s)) => slice(trim(s), max).to_string(),
        _ => String::new(),
    }
}

/// `Number(value)`：不是有限数时返回 None（`Number.isFinite` 为 false）。
/// 注意 JS 里 `Number(null) === 0`、`Number('') === 0`、`Number(true) === 1`；键不存在（undefined）是 NaN，这里用 None 表示。
pub fn number(value: Option<&Value>) -> Option<f64> {
    let n = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => parse_number(s)?,
        Value::Array(a) => match a.as_slice() {
            // Number([]) === 0、Number([5]) === 5、Number(['7']) === 7
            [] => 0.0,
            [one] => number(Some(one))?,
            _ => return None,
        },
        Value::Object(_) => return None,
    };
    n.is_finite().then_some(n)
}

/// `Number(string)`：两头的空白去掉，空串是 0，十六进制 / 二进制 / 八进制前缀也认，别的按十进制。
pub fn parse_number(s: &str) -> Option<f64> {
    let t = trim(s);
    if t.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix).ok().map(|n| n as f64);
        }
    }
    match t {
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    // Rust 认 "inf"、"nan"、"1e5" 这些；JS 不认前两个
    if t.chars()
        .any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
    {
        return None;
    }
    t.parse::<f64>().ok()
}

/// `value | 0`：转成 32 位整数（NaN、无穷是 0，小数截掉，超出范围的按 JS 那样绕回去）。
pub fn to_int32(value: Option<&Value>) -> i32 {
    let n = match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(other) => number(Some(other)).unwrap_or(0.0),
        None => 0.0,
    };
    if !n.is_finite() {
        return 0;
    }
    let n = n.trunc();
    let m = n.rem_euclid(4_294_967_296.0);
    (if m >= 2_147_483_648.0 {
        m - 4_294_967_296.0
    } else {
        m
    }) as i32
}

/// `Math.round(x)`：.5 往正无穷那边入（-2.5 → -2），和 Rust 的 `f64::round`（-2.5 → -3）不一样。
pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `Date.now()`
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `randomBytes(8).toString('base64url')`：词库、卡片、书的 id。
pub fn new_id() -> String {
    use base64::Engine;
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// 序列化 f64 时，整数就写成整数（`6` 而不是 `6.0`），和 JS 写出来的 JSON 一样。
pub fn ser_num<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.007_199_254_740_992e15 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// 把 JSON 里的数写成 JS 的样子：整数不带小数点。用在要原样交给页面、或者写进文件的值上。
pub fn num_value(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lengths_are_utf16() {
        assert_eq!(len("abc"), 3);
        assert_eq!(len("日本"), 2);
        assert_eq!(len("😀"), 2);
        assert_eq!(slice("a😀b", 2), "a");
        assert_eq!(slice("a😀b", 3), "a😀");
        assert_eq!(char_slice("a😀b", 2), "a😀");
    }

    #[test]
    fn trim_like_js() {
        assert_eq!(trim("\u{3000} 你好\u{FEFF}\n"), "你好");
        assert_eq!(collapse_spaces("a \u{3000}\tb"), "a b");
    }

    #[test]
    fn number_like_js() {
        assert_eq!(number(Some(&json!("12"))), Some(12.0));
        assert_eq!(number(Some(&json!(" 0x10 "))), Some(16.0));
        assert_eq!(number(Some(&json!(""))), Some(0.0));
        assert_eq!(number(Some(&json!(null))), Some(0.0));
        assert_eq!(number(Some(&json!(true))), Some(1.0));
        assert_eq!(number(Some(&json!("abc"))), None);
        assert_eq!(number(Some(&json!("inf"))), None);
        assert_eq!(number(Some(&json!({}))), None);
        assert_eq!(number(None), None);
        assert_eq!(to_int32(Some(&json!(3.9))), 3);
        assert_eq!(to_int32(Some(&json!(-3.9))), -3);
        assert_eq!(to_int32(Some(&json!("7"))), 7);
        assert_eq!(to_int32(None), 0);
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
    }

    #[test]
    fn ids_look_like_node() {
        let id = new_id();
        assert_eq!(id.len(), 11);
        assert!(id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }
}
