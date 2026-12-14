//! 原 `src/shared/speech.js`（`pickVoice` 和给语音排名的那部分除外，那些还留在页面的 JS 里）。
//!
//! 朗读相关的纯逻辑：一个词库是什么语言、一张卡片该读哪些文字、在线语音怎么请求、读之前的提示语。
//! 真正发声在一个不显示的朗读窗口里，由应用调度；这里不碰任何平台接口。

use std::sync::OnceLock;

use serde::Serialize;
use serde_json::Value;

use crate::defaults::DEFAULT_CUES;
use crate::han_sets::{is_ja_only, is_zh_only};
use crate::js;

/// 朗读语言：代码和给人看的名字。'auto' 是「按内容猜」。
pub const SPEECH_LANGS: &[(&str, &str)] = &[
    ("auto", "自动识别"),
    ("en-US", "英语（美式）"),
    ("en-GB", "英语（英式）"),
    ("ja-JP", "日语"),
    ("zh-CN", "中文（普通话）"),
    ("zh-TW", "中文（台湾）"),
    ("zh-HK", "中文（粤语）"),
    ("ko-KR", "韩语"),
    ("fr-FR", "法语"),
    ("de-DE", "德语"),
    ("es-ES", "西班牙语"),
    ("it-IT", "意大利语"),
    ("pt-BR", "葡萄牙语"),
    ("ru-RU", "俄语"),
];

pub fn is_speech_lang(code: &str) -> bool {
    SPEECH_LANGS.iter().any(|(c, _)| *c == code)
}

/// 语言代码 → 给人看的名字；不认识的原样返回。
pub fn speech_lang_label(code: &str) -> String {
    if crate::i18n::is_en() {
        let en = match code {
            "auto" => "Auto-detect",
            "en-US" => "English (US)",
            "en-GB" => "English (UK)",
            "ja-JP" => "Japanese",
            "zh-CN" => "Chinese (Mandarin)",
            "zh-TW" => "Chinese (Taiwan)",
            "zh-HK" => "Chinese (Cantonese)",
            "ko-KR" => "Korean",
            "fr-FR" => "French",
            "de-DE" => "German",
            "es-ES" => "Spanish",
            "it-IT" => "Italian",
            "pt-BR" => "Portuguese",
            "ru-RU" => "Russian",
            _ => "",
        };
        if !en.is_empty() {
            return en.to_string();
        }
    }
    SPEECH_LANGS
        .iter()
        .find(|(c, _)| *c == code)
        .map_or_else(|| code.to_string(), |(_, label)| (*label).to_string())
}

// ───────────── 字符类别（原来是正则，码位区间照抄） ─────────────

/// 假名：`぀-ヿㇰ-ㇿｦ-ﾟ`
fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}')
}

/// 汉字：`㐀-鿿豈-﫿`
fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

/// 谚文：`가-힯ᄀ-ᇿ`
fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}')
}

/// 西里尔字母：`Ѐ-ӿ`
fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}')
}

fn is_cjk(c: char) -> bool {
    is_kana(c) || is_han(c) || is_hangul(c)
}

fn has(s: &str, f: fn(char) -> bool) -> bool {
    s.chars().any(f)
}

/// `/^[KANA\s]+$/`
fn kana_only(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| is_kana(c) || js::is_space(c))
}

const MAX_WORD_CHARS: usize = 120;
const MAX_EXAMPLE_CHARS: usize = 300;
const MAX_BACK_CHARS: usize = 300;

/// 用拉丁字母书写的语言：释义、翻译里夹着的西文词按词库的语言读，其它词库按英语读
fn is_latin_lang(lang: &str) -> bool {
    ["en", "fr", "de", "es", "it", "pt"]
        .iter()
        .any(|p| lang.starts_with(p))
}

/// 释义里的词性标记（v. n. adj. …）不读
fn pos_re() -> &'static fancy_regex::Regex {
    static RE: OnceLock<fancy_regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        fancy_regex::Regex::new(&format!(
            r"(?<![A-Za-z])(?:n|v|vt|vi|adj|adv|prep|conj|pron|num|art|int|interj|aux|abbr|pl|det)\.[{}]*",
            JS_SPACE
        ))
        .expect("POS_RE")
    })
}

/// JS 正则里 `\s` 认的那些空白，写成字符类的内容（Rust 正则的 `\s` 和它不一样）
pub(crate) const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// 猜一个词库的正面是什么语言。每张卡片给 (正面, 读音)，没有读音就给空串。返回 BCP 47 语言代码。
pub fn detect_language(cards: &[(&str, &str)]) -> String {
    // 顺序就是 JS 里 counts 的键的顺序：并列第一时取前面的
    let mut counts = [
        ("ja", 0usize),
        ("ko", 0),
        ("zh", 0),
        ("ru", 0),
        ("latin", 0),
    ];
    let step = (cards.len() / 300).max(1);
    let mut total = 0usize;
    for &(front, reading) in cards.iter().step_by(step) {
        total += 1;
        let slot = if has(front, is_kana) || has(reading, is_kana) {
            0
        } else if has(front, is_hangul) {
            1
        } else if has(front, is_han) {
            2
        } else if has(front, is_cyrillic) {
            3
        } else if front.chars().any(|c| c.is_ascii_alphabetic()) {
            4
        } else {
            continue;
        };
        counts[slot].1 += 1;
    }
    if total == 0 {
        return "en-US".into();
    }
    // 日语里纯汉字的词很常见（失調、接続），所以只要有一部分词带假名，整个词库就按日语读
    if counts[0].1 as f64 / total as f64 >= 0.15 {
        return "ja-JP".into();
    }
    let (mut top, mut hits) = counts[0];
    for &(name, n) in &counts[1..] {
        if n > hits {
            top = name;
            hits = n;
        }
    }
    if hits == 0 {
        return "en-US".into();
    }
    match top {
        "ja" => "ja-JP",
        "ko" => "ko-KR",
        "zh" => "zh-CN",
        "ru" => "ru-RU",
        _ => "en-US",
    }
    .into()
}

/// 这张卡片的正面用什么语言读。大多数时候就是词库的语言，个别夹杂的词条单独判断。
pub fn card_language(front: &str, deck_lang: &str) -> String {
    let has_latin = front.chars().any(|c| c.is_ascii_alphabetic());
    // 中日韩词库里夹着的纯西文词条（混合词库、或者 "OK" 这类外来词）：用英语读比用日语语音硬读自然
    if !has(front, is_cjk) {
        let cjk_deck = ["ja", "zh", "ko"].iter().any(|p| deck_lang.starts_with(p));
        return if has_latin && cjk_deck {
            "en-US".into()
        } else {
            deck_lang.into()
        };
    }
    // 日语词库：汉字词也按日语读，这正是需要词库级语言的原因
    if deck_lang.starts_with("ja") {
        return deck_lang.into();
    }
    if has(front, is_kana) {
        return "ja-JP".into();
    }
    if has(front, is_hangul) {
        return if deck_lang.starts_with("ko") {
            deck_lang.into()
        } else {
            "ko-KR".into()
        };
    }
    // 英语词库里夹着的纯中文词条
    if !has_latin && !deck_lang.starts_with("zh") {
        return "zh-CN".into();
    }
    deck_lang.into()
}

/// `String(text || '').replace(/\s+/g, ' ').trim()`，再截到 `max` 个 UTF-16 码元。
fn tidy(text: &str, max: usize) -> String {
    let s = js::collapse_spaces(text);
    js::slice(js::trim(&s), max).to_string()
}

/// 一张要朗读的卡片。没有的栏目留空串（和 JS 里 undefined、'' 一样当没有）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeechCard<'a> {
    pub front: &'a str,
    pub reading: &'a str,
    pub back: &'a str,
    pub example: &'a str,
}

impl<'a> SpeechCard<'a> {
    /// 从卡片的 JSON 里取：不是字符串的栏目当没有。
    pub fn from_json(card: &'a Value) -> Self {
        let field = |key: &str| card.get(key).and_then(Value::as_str).unwrap_or("");
        SpeechCard {
            front: field("front"),
            reading: field("reading"),
            back: field("back"),
            example: field("example"),
        }
    }
}

fn spoken_word(card: &SpeechCard, lang: &str) -> String {
    // 日语：词里有汉字、又给了假名读音时读假名，免得多音的汉字被读错（厨子＝ずし）
    if lang.starts_with("ja")
        && has(card.front, is_han)
        && !card.reading.is_empty()
        && kana_only(card.reading)
    {
        return tidy(card.reading, MAX_WORD_CHARS);
    }
    tidy(card.front, MAX_WORD_CHARS)
}

/// 例句拆开后的原文和翻译
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ExampleParts {
    pub original: String,
    pub translation: String,
}

fn parts(original: &str, translation: &str) -> ExampleParts {
    ExampleParts {
        original: original.to_string(),
        translation: translation.to_string(),
    }
}

/// 例句拆成原文和翻译。词典导出的例句常是「原文/译文」或「原文 译文」。
pub fn split_example(example: &str, lang: &str) -> ExampleParts {
    let text = tidy(example, MAX_EXAMPLE_CHARS);
    if text.is_empty() {
        return ExampleParts::default();
    }

    if lang.starts_with("ja") || lang.starts_with("ko") {
        // 斜杠右边没有假名（谚文）的话，右边就是翻译
        let script: fn(char) -> bool = if lang.starts_with("ja") {
            is_kana
        } else {
            is_hangul
        };
        if let Some(at) = text.find(['/', '／']).filter(|&at| at > 0) {
            let slash = text[at..].chars().next().map_or(1, char::len_utf8);
            let right = &text[at + slash..];
            if !has(right, script) {
                return parts(js::trim(&text[..at]), js::trim(right));
            }
        }
        return parts(&text, "");
    }
    if lang.starts_with("zh") {
        return parts(&text, "");
    }

    // 西文：例句后面常直接跟着中文翻译，从第一个汉字处分开
    let Some(first_cjk) = text.find(is_cjk) else {
        return parts(&text, "");
    };
    let head = text[..first_cjk]
        .trim_end_matches(|c: char| js::is_space(c) || "/／—–-:：(（[【「『\"“".contains(c));
    let tail = js::trim(
        text[first_cjk..]
            .trim_end_matches(|c: char| js::is_space(c) || ")）]】」』\"”".contains(c)),
    );
    // 前面没几个字母：整句其实是中文（没有原文）
    let letters = head
        .chars()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|w| w[0].is_ascii_alphabetic() && w[1].is_ascii_alphabetic());
    if letters {
        parts(head, tail)
    } else {
        parts("", &text)
    }
}

/// 西文字母（含带重音的），不含乘号 × 和除号 ÷
fn is_latin_letter(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, '\u{00C0}'..='\u{00D6}' | '\u{00D8}'..='\u{00F6}' | '\u{00F8}'..='\u{024F}')
}

// ───────────── 中文和日文分开读 ─────────────
// 中文释义里常夹着日语词（「动词する的尊敬语」「“タメ口”一词」），日文的解释又是汉字和假名混排，
// 只看「有没有假名」会把整句中文交给日语语音。所以先按句子定底色，再按词来分。

/// 一个字是什么。不是中日文的字是 `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CjkClass {
    /// 平假名
    Hira,
    /// 片假名
    Kata,
    /// 日文专用的汉字（和 々 〆）
    Ja,
    /// 简体专用的汉字
    Zh,
    /// 中日通用的汉字
    Han,
}

/// 假名字母：平假名、片假名（不含「・」「゠」这样的标点）、长音、半角片假名
fn is_kana_letter(c: char) -> bool {
    matches!(
        c,
        '\u{3041}'..='\u{309F}'
            | '\u{30A1}'..='\u{30FA}'
            | '\u{30FC}'..='\u{30FF}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{FF66}'..='\u{FF9F}'
    )
}

fn cjk_class(c: char) -> Option<CjkClass> {
    if is_kana_letter(c) {
        return Some(if matches!(c, '\u{3041}'..='\u{309F}') {
            CjkClass::Hira
        } else {
            CjkClass::Kata
        });
    }
    // 只有日文用的符号：々 〆
    if matches!(c, '\u{3005}' | '\u{3006}') || is_ja_only(c) {
        return Some(CjkClass::Ja);
    }
    if is_zh_only(c) {
        return Some(CjkClass::Zh);
    }
    if is_han(c) {
        return Some(CjkClass::Han);
    }
    None
}

fn is_kana_class(cls: Option<CjkClass>) -> bool {
    matches!(cls, Some(CjkClass::Hira | CjkClass::Kata))
}

const SENTENCE_ENDS: &str = "。．！？!?；;";
const CLOSING_QUOTES: &str = "」』”’）)】〕］]〉》";
const BRACKET_PAIRS: &[(char, char)] = &[
    ('「', '」'),
    ('『', '』'),
    ('“', '”'),
    ('‘', '’'),
    ('（', '）'),
    ('(', ')'),
    ('【', '】'),
    ('〔', '〕'),
    ('［', '］'),
    ('[', ']'),
    ('〈', '〉'),
    ('《', '》'),
];

/// 第 i 个字紧跟在假名后面（中间隔着引号、括号也算）。
fn follows_kana(chars: &[char], classes: &[Option<CjkClass>], i: usize) -> bool {
    let mut k = i;
    while k > 0 && CLOSING_QUOTES.contains(chars[k - 1]) {
        k -= 1;
    }
    k > 0 && is_kana_class(classes[k - 1])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Zh,
    Ja,
}

/// 一句话的底色：中文（里面可能夹着日语词）、日文，`None` 是拿不准。
/// 简体专用的字是中文最可靠的证据；平假名多、或者有日文专用的汉字，是日文。
fn base_language(
    chars: &[char],
    classes: &[Option<CjkClass>],
    from: usize,
    to: usize,
) -> Option<Base> {
    let (mut cjk, mut kana, mut hira, mut ja, mut zh) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for i in from..to {
        let Some(cls) = classes[i] else { continue };
        cjk += 1;
        match cls {
            CjkClass::Hira | CjkClass::Kata => {
                kana += 1;
                if cls == CjkClass::Hira {
                    hira += 1;
                }
            }
            CjkClass::Ja => ja += 1,
            CjkClass::Zh => zh += 1,
            // 「する的」「“タメ口”的」：假名后面直接跟「的」，日文里不会这样写
            CjkClass::Han if chars[i] == '的' && follows_kana(chars, classes, i) => zh += 1,
            CjkClass::Han => {}
        }
    }
    let cjk = cjk as f64;
    if kana == 0 {
        return (zh > 0).then_some(Base::Zh);
    }
    if zh > ja && (hira as f64) < cjk * 0.6 {
        return Some(Base::Zh);
    }
    if ja > 0 || hira as f64 >= cjk * 0.2 {
        return Some(Base::Ja);
    }
    (zh > 0).then_some(Base::Zh)
}

/// 按词切开（ICU 的分词，中日文混排也分得开：动词｜する｜的｜尊敬｜语），返回每个词的码点区间。
fn segment_words(text: &str) -> Vec<(usize, usize)> {
    let bounds = crate::book_text::word_bounds(text);
    let mut out = Vec::with_capacity(bounds.len());
    let mut at = 0;
    for w in bounds.windows(2) {
        let n = text[w[0]..w[1]].chars().count();
        out.push((at, at + n));
        at += n;
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordLang {
    Ja,
    Zh,
    Mixed,
    /// 可能是日语（带日文专用的汉字）
    MaybeJa,
    /// 待定
    Unknown,
}

struct Word {
    from: usize,
    to: usize,
    lang: Option<WordLang>,
}

/// 分词没把假名和简体字分开的词（很少见）：逐字定，通用的汉字跟着后面的字。
fn mixed_word_lang(classes: &[Option<CjkClass>], word: &Word, i: usize, fallback: Base) -> Base {
    for cls in &classes[i..word.to] {
        match cls {
            Some(CjkClass::Hira | CjkClass::Kata | CjkClass::Ja) => return Base::Ja,
            Some(CjkClass::Zh) => return Base::Zh,
            _ => {}
        }
    }
    fallback
}

/// 每个字（码点）用哪种语音读：日语或中文，不是中日文的字是 `None`。
/// 每句话先定底色（拿不准的跟着整段，整段也拿不准就当中文）。再按词定：带假名的词是日语，带简体专用字的词是中文，
/// 其余的词跟着句子的底色。中文句子里，紧挨着日语词的日文专用汉字词（カエルの｜王様）、夹在两个日语词中间的词算日语；
/// 括号、引号里带假名又没有简体字的一整段（「カエルの王子」）都算日语。
fn cjk_languages(text: &str) -> Vec<Option<Base>> {
    let chars: Vec<char> = text.chars().collect();
    let classes: Vec<Option<CjkClass>> = chars.iter().map(|&c| cjk_class(c)).collect();
    let mut result = vec![None; chars.len()];
    if !classes.iter().any(Option::is_some) {
        return result;
    }

    let overall = base_language(&chars, &classes, 0, chars.len()).unwrap_or(Base::Zh);
    let mut base = vec![overall; chars.len()];
    let mut from = 0;
    for i in 0..=chars.len() {
        if i < chars.len() && !SENTENCE_ENDS.contains(chars[i]) {
            continue;
        }
        let b = base_language(&chars, &classes, from, i).unwrap_or(overall);
        base[from..i].fill(b);
        from = i + 1;
    }

    let mut words: Vec<Word> = Vec::new();
    for (from, to) in segment_words(text) {
        let mut word = Word {
            from,
            to,
            lang: None,
        };
        let kinds: Vec<CjkClass> = classes[from..to].iter().flatten().copied().collect();
        if !kinds.is_empty() {
            let has_kana = kinds.iter().any(|&k| is_kana_class(Some(k)));
            let has_zh = kinds.contains(&CjkClass::Zh);
            let has_ja = kinds.contains(&CjkClass::Ja);
            word.lang = Some(if has_kana && has_zh {
                WordLang::Mixed
            } else if has_kana {
                WordLang::Ja
            } else if has_zh && !has_ja {
                WordLang::Zh
            } else if base[from] == Base::Ja {
                WordLang::Ja
            } else if has_ja && !has_zh {
                WordLang::MaybeJa
            } else {
                WordLang::Unknown
            });
        }
        words.push(word);
    }

    // 中文句子里待定的词看紧挨着的词（中间隔着标点、空格的不算）
    let neighbors = |words: &[Word], k: usize| -> [Option<WordLang>; 2] {
        [
            k.checked_sub(1).and_then(|p| words[p].lang),
            words.get(k + 1).and_then(|w| w.lang),
        ]
    };
    for k in 0..words.len() {
        if words[k].lang == Some(WordLang::MaybeJa) {
            let ja = neighbors(&words, k).contains(&Some(WordLang::Ja));
            words[k].lang = Some(if ja { WordLang::Ja } else { WordLang::Zh });
        }
    }
    for k in 0..words.len() {
        if words[k].lang == Some(WordLang::Unknown) {
            let ja = neighbors(&words, k)
                .iter()
                .all(|&l| l == Some(WordLang::Ja));
            words[k].lang = Some(if ja { WordLang::Ja } else { WordLang::Zh });
        }
    }

    for word in &words {
        let Some(lang) = word.lang else { continue };
        for i in word.from..word.to {
            if classes[i].is_some() {
                result[i] = Some(match lang {
                    WordLang::Mixed => mixed_word_lang(&classes, word, i, base[i]),
                    WordLang::Ja => Base::Ja,
                    // 两轮之后不会再有待定的词
                    _ => Base::Zh,
                });
            }
        }
    }

    // 括号、引号里带假名、又没有简体字：整段是一个日语词，里面的汉字也用日语读
    for (i, &ch) in chars.iter().enumerate() {
        let Some(&(_, close)) = BRACKET_PAIRS.iter().find(|(open, _)| *open == ch) else {
            continue;
        };
        let Some(end) = chars[i + 1..]
            .iter()
            .position(|&c| c == close)
            .map(|p| p + i + 1)
        else {
            continue;
        };
        let inner = &classes[i + 1..end];
        if !inner.iter().any(|&c| is_kana_class(c)) || inner.contains(&Some(CjkClass::Zh)) {
            continue;
        }
        for k in i + 1..end {
            if classes[k].is_some() {
                result[k] = Some(Base::Ja);
            }
        }
    }
    result
}

/// 一段按语言切出来的文字
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LangRun {
    pub text: String,
    pub lang: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Ja,
    Zh,
    Hangul,
    Cyrillic,
    Latin,
}

/// 一段文字按语言切开，各用各的语音读：日文用日语、中文用中文（中文里夹着的日语词单独用日语）、
/// 连续的字母是西文、谚文是韩语。
/// 太短的西文片段（比如「m/s」「OK」）不单独切出来，跟着前后的文字一起读。
/// `latin_lang`：西文片段用什么语言读（JS 里默认 'en-US'）。
pub fn language_runs(text: &str, latin_lang: &str) -> Vec<LangRun> {
    let cjk = cjk_languages(text);
    let classify = |ch: char, i: usize| -> Option<RunKind> {
        match cjk[i] {
            Some(Base::Ja) => Some(RunKind::Ja),
            Some(Base::Zh) => Some(RunKind::Zh),
            None if is_hangul(ch) => Some(RunKind::Hangul),
            None if is_cyrillic(ch) => Some(RunKind::Cyrillic),
            None if is_latin_letter(ch) => Some(RunKind::Latin),
            None => None,
        }
    };

    // 先按语言分段；标点、数字、空格跟着前一段（开头的跟着后一段）
    let mut runs: Vec<(RunKind, String)> = Vec::new();
    let mut leading = String::new();
    for (i, ch) in text.chars().enumerate() {
        match (classify(ch, i), runs.last_mut()) {
            (None, Some(last)) => last.1.push(ch),
            (None, None) => leading.push(ch),
            (Some(kind), Some(last)) if last.0 == kind => last.1.push(ch),
            (Some(kind), _) => {
                let mut t = std::mem::take(&mut leading);
                t.push(ch);
                runs.push((kind, t));
            }
        }
    }

    // 太短的西文片段并进前一段；它要是打头的，就并进后一段
    let mut merged: Vec<(RunKind, String)> = Vec::new();
    let mut carry = String::new();
    let many = runs.len() > 1;
    for (kind, run_text) in runs {
        let letters = run_text.chars().filter(|&c| is_latin_letter(c)).count();
        let weak = kind == RunKind::Latin && letters < 3 && many;
        if weak {
            match merged.last_mut() {
                Some(last) => last.1.push_str(&run_text),
                None => carry.push_str(&run_text),
            }
            continue;
        }
        merged.push((kind, std::mem::take(&mut carry) + &run_text));
    }
    if !carry.is_empty() {
        merged.push((RunKind::Latin, carry));
    }

    let mut out: Vec<LangRun> = Vec::new();
    for (kind, run_text) in merged {
        let lang = match kind {
            RunKind::Ja => "ja-JP",
            RunKind::Zh => "zh-CN",
            RunKind::Hangul => "ko-KR",
            RunKind::Cyrillic => "ru-RU",
            RunKind::Latin => latin_lang,
        };
        let piece = js::trim(&js::collapse_spaces(&run_text)).to_string();
        if piece.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.lang == lang => {
                last.text.push(' ');
                last.text.push_str(&piece);
            }
            _ => out.push(LangRun {
                text: piece,
                lang: lang.to_string(),
            }),
        }
    }
    out
}

/// 释义里读出来的部分：去掉词性标记，只读弹幕上显示得下的那么长（尽量在分隔处截断）。
fn spoken_back(back: &str, max_chars: usize) -> String {
    let text = tidy(&pos_re().replace_all(back, ""), MAX_BACK_CHARS);
    if js::char_count(&text) <= max_chars {
        return text;
    }
    let head = js::char_slice(&text, max_chars);
    // lastIndexOf 按 UTF-16 下标比；这里记下字节位置，比的时候换成 UTF-16
    let cut = ['；', ';', '，', ',', '。', '、']
        .iter()
        .filter_map(|&mark| head.rfind(mark))
        .max();
    match cut {
        Some(at) if js::len(&head[..at]) as f64 >= js::len(head) as f64 * 0.4 => {
            js::trim(&head[..at]).to_string()
        }
        _ => js::trim(head).to_string(),
    }
}

/// 一段要读的文字是什么
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechRole {
    Word,
    Back,
    Example,
    Translation,
    Repeat,
}

impl SpeechRole {
    pub fn as_str(self) -> &'static str {
        match self {
            SpeechRole::Word => "word",
            SpeechRole::Back => "back",
            SpeechRole::Example => "example",
            SpeechRole::Translation => "translation",
            SpeechRole::Repeat => "repeat",
        }
    }
}

/// 一张卡片要读的一段
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpeechPart {
    pub role: SpeechRole,
    pub text: String,
    pub lang: String,
}

/// `speech_parts` 的选项。`back_chars`：释义最多读多长（跟弹幕上「背面最多显示」一致）；
/// `repeat_word`：全部读完之后把单词再读几遍。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechOptions {
    pub with_back: bool,
    pub with_example: bool,
    pub with_translation: bool,
    pub back_chars: usize,
    pub repeat_word: usize,
}

impl Default for SpeechOptions {
    fn default() -> Self {
        SpeechOptions {
            with_back: false,
            with_example: false,
            with_translation: false,
            back_chars: 60,
            repeat_word: 0,
        }
    }
}

/// 一张卡片要读的内容，按顺序读：单词，（开了的话）释义、例句原文、例句翻译，最后（开了的话）把单词再读几遍。
/// 每一段都用它自己的语言读：日语词库里，单词和例句原文用日语，中文释义和翻译用中文，夹着的英文单词用英语。
/// `deck_lang`：词库的语言（BCP 47），空串当 'en-US'。
pub fn speech_parts(
    card: &SpeechCard,
    deck_lang: &str,
    options: &SpeechOptions,
) -> Vec<SpeechPart> {
    let deck_lang = if deck_lang.is_empty() {
        "en-US"
    } else {
        deck_lang
    };
    let lang = card_language(card.front, deck_lang);
    let latin_lang = if is_latin_lang(&lang) {
        lang.as_str()
    } else {
        "en-US"
    };
    let part = |role, text: String, lang: &str| SpeechPart {
        role,
        text,
        lang: lang.to_string(),
    };
    let mut out = Vec::new();
    let word = spoken_word(card, &lang);
    if !word.is_empty() {
        out.push(part(SpeechRole::Word, word.clone(), &lang));
    }
    if options.with_back && !card.back.is_empty() {
        for run in language_runs(&spoken_back(card.back, options.back_chars), latin_lang) {
            out.push(part(SpeechRole::Back, run.text, &run.lang));
        }
    }
    if options.with_example && !card.example.is_empty() {
        let ExampleParts {
            original,
            translation,
        } = split_example(card.example, &lang);
        if !original.is_empty() {
            out.push(part(SpeechRole::Example, original, &lang));
        }
        if options.with_translation && !translation.is_empty() {
            for run in language_runs(&translation, latin_lang) {
                out.push(part(SpeechRole::Translation, run.text, &run.lang));
            }
        }
    }
    // 都读完了，把单词再读几遍：听完释义和例句，回头再听一下这个词
    if !word.is_empty() {
        for _ in 0..options.repeat_word {
            out.push(part(SpeechRole::Repeat, word.clone(), &lang));
        }
    }
    out
}

// ───────────────────────── 在线语音 ─────────────────────────

/// 朗读语言 → 在线接口的语言参数。没列出来的直接用语种部分（'fr-FR' → 'fr'）
const ONLINE_LANGS: &[(&str, &str)] = &[
    ("en-US", "en-US"),
    ("en-GB", "en-GB"),
    ("zh-CN", "zh-CN"),
    ("zh-TW", "zh-TW"),
    ("zh-HK", "yue"),
    ("pt-BR", "pt-BR"),
];

pub fn online_lang(lang: &str) -> String {
    // replace('_', '-') 只换第一个
    let code = lang.replacen('_', "-", 1);
    if let Some((_, online)) = ONLINE_LANGS.iter().find(|(k, _)| *k == code) {
        return (*online).to_string();
    }
    let family = code.split('-').next().unwrap_or("").to_lowercase();
    if family.is_empty() {
        "en".into()
    } else {
        family
    }
}

/// 在线接口一次最多收这么多字，再长会被拒绝
pub const ONLINE_MAX_CHARS: usize = 180;

/// 太长的文字切成几段分别请求（每段最多 `max` 个码点）。尽量在句子之间切，其次在逗号、空格处切，实在不行才硬切。
pub fn chunk_speech_text(text: &str, max: usize) -> Vec<String> {
    let source = js::trim(&js::collapse_spaces(text)).to_string();
    if source.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut rest: Vec<char> = source.chars().collect();
    // JS 版传 0 会死循环（每次切下 0 个字）；这里至少切 1 个字
    let max = max.max(1);
    while rest.len() > max {
        let head = &rest[..max];
        // 从后往前找最靠后的断句处：先找句末标点，再找逗号顿号，最后找空格
        let mut cut: Option<usize> = None;
        for breaks in [".!?。！？；;", ",，、:：", " "] {
            cut = head
                .iter()
                .rposition(|&c| breaks.contains(c))
                .map(|k| k + 1)
                .filter(|&k| k as f64 >= max as f64 * 0.4);
            if cut.is_some() {
                break;
            }
        }
        let cut = cut.unwrap_or(max);
        let piece: String = rest[..cut].iter().collect();
        chunks.push(js::trim(&piece).to_string());
        rest.drain(..cut);
    }
    let tail: String = rest.iter().collect();
    let tail = js::trim(&tail);
    if !tail.is_empty() {
        chunks.push(tail.to_string());
    }
    chunks.retain(|c| !c.is_empty());
    chunks
}

// ───────────────────────── 提示语 ─────────────────────────

/// 提示语用什么语言读（界面是中文，提示语也是中文）
pub const CUE_LANG: &str = "zh-CN";
const MAX_CUES: usize = 50;
const MAX_CUE_CHARS: usize = 40;

/// 设置里的提示语（一行一句）→ 能用的那些句子。一句都没有的话用默认的。
pub fn cue_lines(text: &str) -> Vec<String> {
    let lines: Vec<String> = text
        .split('\n')
        .map(js::trim)
        .filter(|line| !line.is_empty())
        .map(|line| js::char_slice(line, MAX_CUE_CHARS).to_string())
        .take(MAX_CUES)
        .collect();
    if lines.is_empty() {
        DEFAULT_CUES.iter().map(|s| (*s).to_string()).collect()
    } else {
        lines
    }
}

/// 英文界面下的默认提示语（读英文提示，用 en-US 读）
pub const DEFAULT_CUES_EN: &[&str] = &[
    "Heads up.",
    "Listen up.",
    "Do you know this next word?",
    "Remember this one?",
    "Think first, then listen.",
    "Okay, look at this.",
    "Quiz time.",
    "How do you say this?",
];
pub const CUE_LANG_EN: &str = "en-US";

/// 挑一句提示语和读它用的语言。英文界面下，设置里的提示语是空的或还是中文默认的，就用英文默认的；
/// 用户自己写的照旧（用 `CUE_LANG`）。
pub fn pick_cue_with_lang(text: &str, last: Option<&str>, random: impl FnMut() -> f64) -> (String, &'static str) {
    pick_cue_for(crate::i18n::is_en(), text, last, random)
}

/// 同上，界面语言由参数给（好测试）。英文界面下：提示语没改过就用英文默认的；
/// 挑出来的那句里没有中文、日文字的话用英文读（用户自己写了英文提示语、或者存下了英文默认的）。中文界面一切照旧。
pub fn pick_cue_for(en: bool, text: &str, last: Option<&str>, random: impl FnMut() -> f64) -> (String, &'static str) {
    if !en {
        return (pick_cue(text, last, random), CUE_LANG);
    }
    let untouched = {
        let t = js::trim(text);
        t.is_empty() || t == DEFAULT_CUES.join("\n")
    };
    let cue = if untouched { pick_cue(&DEFAULT_CUES_EN.join("\n"), last, random) } else { pick_cue(text, last, random) };
    let cjk = cue.chars().any(|c| matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff));
    let lang = if cjk { CUE_LANG } else { CUE_LANG_EN };
    (cue, lang)
}

#[cfg(test)]
mod cue_lang_tests {
    use super::*;

    #[test]
    fn english_mode_reads_english_cues_in_english() {
        let r = || 0.0;
        assert_eq!(pick_cue_for(true, "", None, r).1, CUE_LANG_EN);
        assert_eq!(pick_cue_for(true, &DEFAULT_CUES.join("\n"), None, r), (DEFAULT_CUES_EN[0].to_string(), CUE_LANG_EN));
        assert_eq!(pick_cue_for(true, &DEFAULT_CUES_EN.join("\n"), None, r).1, CUE_LANG_EN);
        assert_eq!(pick_cue_for(true, "Ready?", None, r), ("Ready?".to_string(), CUE_LANG_EN));
        assert_eq!(pick_cue_for(true, "准备好了吗", None, r).1, CUE_LANG);
    }

    #[test]
    fn chinese_mode_is_unchanged() {
        let r = || 0.0;
        assert_eq!(pick_cue_for(false, "Ready?", None, r), ("Ready?".to_string(), CUE_LANG));
        assert_eq!(pick_cue_for(false, "", None, r), (pick_cue("", None, r), CUE_LANG));
    }
}

/// 随机挑一句提示语；有两句以上时不和上一次重复。
/// `last`：上一次说的那句；`random`：返回 [0, 1) 的随机数（JS 里是 `Math.random`）。
pub fn pick_cue(text: &str, last: Option<&str>, mut random: impl FnMut() -> f64) -> String {
    let lines = cue_lines(text);
    let choices: Vec<&String> = if lines.len() > 1 {
        lines
            .iter()
            .filter(|line| Some(line.as_str()) != last)
            .collect()
    } else {
        lines.iter().collect()
    };
    let at = (random() * choices.len() as f64).floor();
    choices
        .get(at as usize)
        .filter(|_| at >= 0.0)
        .map_or_else(|| lines[0].clone(), |s| (*s).clone())
}
