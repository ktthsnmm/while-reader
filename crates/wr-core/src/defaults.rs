//! 设置的默认值与校验（原 `src/shared/defaults.js`）。
//!
//! 设置文件可能被手改、可能是老版本写的，读进来一律过一遍 [`sanitize`]：缺的、不合法的字段回落到默认值。
//! 页面那边（`src/renderer`）还在用 JS 版的 `DEFAULT_SETTINGS`，两边的默认值要一致。

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::js;

pub const REGIONS: &[&str] = &[
    "top-quarter",
    "top-half",
    "full",
    "bottom-half",
    "bottom-quarter",
];
pub const STYLES: &[&str] = &["pill", "outline"];
/// 弹幕怎么动：scroll 从右往左飘；bounce 像老 DVD 待机画面那样在屏幕里弹来弹去，每碰一次边换一个词
pub const MOTIONS: &[&str] = &["scroll", "bounce"];
pub const COLOR_MODES: &[&str] = &["deck", "white", "random"];
pub const CONTENT_MODES: &[&str] = &["both", "front", "reveal"];
pub const PICK_MODES: &[&str] = &["familiarize", "random"];
pub const DISPLAY_MODES: &[&str] = &["all", "primary"];
/// 弹幕往哪儿飘：屏幕、Touch Bar（只有带 Touch Bar 的 Mac 才有这一项），或者两边都飘
pub const TARGETS: &[&str] = &["screen", "touchbar", "both"];
/// 朗读用哪种语音：系统自带的，还是在线的
pub const VOICE_ENGINES: &[&str] = &["system", "online"];
/// 读书时查词用哪个：ai = 自带的查词页面（查系统词典；名字是历史原因）；player = 课堂播放器的查词页面（要开着播放器）
pub const LOOKUP_SOURCES: &[&str] = &["ai", "player"];
/// 界面语言（见 i18n.rs）。没有这一项的旧设置文件按中文算，老用户升级后不会突然变成英文
pub const UI_LANGUAGES: &[&str] = &["zh", "en"];
pub const BOOK_POSITIONS: &[&str] = &["top", "middle", "bottom"];
pub const BOOK_THEMES: &[&str] = &["dark", "cream", "clear"];
pub const BOOK_FONTS: &[&str] = &["system", "rounded", "hand"];

/// 「读之前先提示一句」的默认提示语
pub const DEFAULT_CUES: &[&str] = &[
    "注意咯。",
    "听好咯。",
    "接下来这个词你会吗？",
    "这个还记得吗？",
    "先想一想，再听答案。",
    "来，看这个。",
    "考考你。",
    "这个怎么读？",
];
const MAX_CUE_TEXT: usize = 2000;

/// 词库颜色，也是「彩色随机」模式的调色板
pub const DECK_COLORS: &[&str] = &[
    "#34d399", "#60a5fa", "#fbbf24", "#f472b6", "#a78bfa", "#fb923c", "#22d3ee", "#f87171",
];

/// 条目的学习状态。给用户看的只有两种：未眼熟、已眼熟。
/// 未眼熟在内部分成「还没轮到」（NEW）和「正在轮换池里」（LEARNING）。
pub mod state {
    pub const NEW: i64 = 0;
    pub const LEARNING: i64 = 1;
    pub const FAMILIAR: i64 = 2;
}

/// 全局快捷键：名字 → 存在设置里的哪一项
pub const SHORTCUT_SETTINGS: &[(&str, &str)] = &[
    ("toggle", "shortcutToggle"),
    ("familiar", "shortcutFamiliar"),
    ("bookToggle", "shortcutBookToggle"),
    ("bookBack", "shortcutBookBack"),
    ("bookForward", "shortcutBookForward"),
    ("lookup", "shortcutLookup"),
];

/// 这些设置变了，屏幕上正在滚的书要按新的样子重新排
pub const BOOK_LAYOUT_SETTINGS: &[&str] = &[
    "bookFontSize",
    "bookRate",
    "bookChunk",
    "bookPosition",
    "bookFont",
    "bookSpacing",
    "bookWordGap",
    "bookEmphasis",
    "bookRuby",
];

/// 全部设置。字段名和 settings.json 里的一样（驼峰）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub target: String,
    // 节奏
    #[serde(serialize_with = "js::ser_num")]
    pub interval_sec: f64,
    pub one_at_a_time: bool,
    pub motion: String,
    pub wait_for_speech: bool,
    pub speed: i64,
    pub region: String,
    pub displays: String,
    // 外观
    pub style: String,
    pub font_size: i64,
    #[serde(serialize_with = "js::ser_num")]
    pub opacity: f64,
    pub color_mode: String,
    pub content: String,
    pub max_chars: i64,
    pub show_reading: bool,
    pub show_example: bool,
    // 朗读
    pub voice_engine: String,
    pub speak_on_appear: bool,
    pub speak_cue: bool,
    pub quiet_when_audio: bool,
    pub quiet_when_mic: bool,
    pub audio_ignore: String,
    pub mic_ignore: String,
    pub cue_text: String,
    pub speak_on_hover: bool,
    pub speak_back: bool,
    pub speak_example: bool,
    pub speak_example_translation: bool,
    pub speak_repeat: bool,
    pub speak_repeat_times: i64,
    #[serde(serialize_with = "js::ser_num")]
    pub speak_rate: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub speak_volume: f64,
    // 记忆策略
    pub mode: String,
    pub pool_size: i64,
    pub revive: bool,
    // 交互与系统
    pub hover: bool,
    pub idle_pause_min: i64,
    pub shortcut_toggle: String,
    pub shortcut_familiar: String,
    pub launch_at_login: bool,
    pub hide_from_capture: bool,
    // 读书（Beta）
    pub book_font_size: i64,
    pub book_rate: i64,
    pub book_chunk: i64,
    pub book_position: String,
    pub book_theme: String,
    pub book_font: String,
    #[serde(serialize_with = "js::ser_num")]
    pub book_spacing: f64,
    pub book_word_gap: bool,
    pub book_emphasis: bool,
    pub book_alternate: bool,
    pub book_ruby: bool,
    pub book_speak: bool,
    pub book_idle_min: i64,
    pub book_lookup: bool,
    pub lookup_source: String,
    /// 划词查词：在别的应用里用鼠标选中文字后冒出小按钮
    pub select_button: bool,
    pub shortcut_lookup: String,
    pub shortcut_book_toggle: String,
    pub shortcut_book_back: String,
    pub shortcut_book_forward: String,
    pub ui_language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            target: "screen".into(),
            interval_sec: 6.0,
            one_at_a_time: false,
            motion: "scroll".into(),
            wait_for_speech: false,
            speed: 70,
            region: "full".into(),
            displays: "all".into(),
            style: "pill".into(),
            font_size: 24,
            opacity: 0.85,
            color_mode: "deck".into(),
            content: "both".into(),
            max_chars: 60,
            show_reading: true,
            show_example: true,
            voice_engine: "system".into(),
            speak_on_appear: false,
            speak_cue: false,
            quiet_when_audio: false,
            quiet_when_mic: true,
            audio_ignore: String::new(),
            mic_ignore: String::new(),
            cue_text: DEFAULT_CUES.join("\n"),
            speak_on_hover: false,
            speak_back: false,
            speak_example: false,
            speak_example_translation: false,
            speak_repeat: false,
            speak_repeat_times: 2,
            speak_rate: 1.0,
            speak_volume: 0.8,
            mode: "familiarize".into(),
            pool_size: 20,
            revive: true,
            hover: true,
            idle_pause_min: 5,
            shortcut_toggle: "Control+Alt+D".into(),
            shortcut_familiar: "Control+Alt+F".into(),
            launch_at_login: false,
            hide_from_capture: false,
            book_font_size: 34,
            book_rate: 220,
            book_chunk: 30,
            book_position: "bottom".into(),
            book_theme: "dark".into(),
            book_font: "system".into(),
            book_spacing: 0.06,
            book_word_gap: false,
            book_emphasis: false,
            book_alternate: true,
            book_ruby: true,
            book_speak: false,
            book_idle_min: 10,
            book_lookup: true,
            lookup_source: "ai".into(),
            select_button: true,
            shortcut_lookup: "Control+Alt+E".into(),
            shortcut_book_toggle: "Control+Alt+R".into(),
            shortcut_book_back: "Control+Alt+,".into(),
            shortcut_book_forward: "Control+Alt+.".into(),
            ui_language: "zh".into(),
        }
    }
}

impl Settings {
    /// 整份设置变成 JSON 对象（交给页面、算哪些字段变了）。
    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }

    /// 和另一份比，哪些字段不一样（字段名是驼峰的）。
    pub fn changed_keys(&self, other: &Settings) -> Vec<String> {
        let a = self.to_map();
        let b = other.to_map();
        a.iter()
            .filter(|(k, v)| b.get(*k) != Some(v))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// 按设置项的名字（驼峰）取快捷键。
    pub fn shortcut(&self, key: &str) -> &str {
        match key {
            "shortcutToggle" => &self.shortcut_toggle,
            "shortcutFamiliar" => &self.shortcut_familiar,
            "shortcutBookToggle" => &self.shortcut_book_toggle,
            "shortcutBookBack" => &self.shortcut_book_back,
            "shortcutBookForward" => &self.shortcut_book_forward,
            "shortcutLookup" => &self.shortcut_lookup,
            _ => "",
        }
    }
}

// Electron accelerator 的形状："Control+Alt+D"、"Command+Shift+F5" 之类。
// 设置文件可能被手改，写错的快捷键不能原样拿去注册。
static ACCELERATOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:(?:Command|Cmd|Control|Ctrl|CommandOrControl|CmdOrCtrl|Alt|Option|AltGr|Shift|Super|Meta)\+)*(?:[A-Z0-9]|F\d{1,2}|Space|Tab|Enter|Backspace|Delete|Up|Down|Left|Right|Home|End|PageUp|PageDown|[-=\[\]\\;',./`])$"#,
    )
    .expect("accelerator regex")
});

/// 是不是写得对的组合键（空字符串 = 不设，也算对）。
pub fn valid_accelerator(value: &str) -> bool {
    value.is_empty() || ACCELERATOR_RE.is_match(value)
}

fn num(raw: &Map<String, Value>, key: &str, min: f64, max: f64, fallback: f64) -> f64 {
    match js::number(raw.get(key)) {
        Some(n) => n.max(min).min(max),
        None => fallback,
    }
}

fn int(raw: &Map<String, Value>, key: &str, min: f64, max: f64, fallback: i64) -> i64 {
    js::round(num(raw, key, min, max, fallback as f64)) as i64
}

/// 保留到 1/steps：`Math.round(x * steps) / steps`
fn step(raw: &Map<String, Value>, key: &str, min: f64, max: f64, fallback: f64, steps: f64) -> f64 {
    js::round(num(raw, key, min, max, fallback) * steps) / steps
}

fn one_of(raw: &Map<String, Value>, key: &str, allowed: &[&str], fallback: &str) -> String {
    match raw.get(key) {
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => s.clone(),
        _ => fallback.to_string(),
    }
}

fn boolean(raw: &Map<String, Value>, key: &str, fallback: bool) -> bool {
    match raw.get(key) {
        Some(Value::Bool(b)) => *b,
        _ => fallback,
    }
}

fn string(raw: &Map<String, Value>, key: &str, max: usize, fallback: &str) -> String {
    match raw.get(key) {
        Some(Value::String(s)) => js::slice(s, max).to_string(),
        _ => fallback.to_string(),
    }
}

/// 空字符串 = 用户清除了快捷键
fn shortcut(raw: &Map<String, Value>, key: &str, fallback: &str) -> String {
    match raw.get(key) {
        Some(Value::String(s)) if valid_accelerator(s) => s.clone(),
        _ => fallback.to_string(),
    }
}

/// 把任意来源（磁盘、页面）的设置对象规整成合法设置，缺失或非法的字段回落到默认值。
pub fn sanitize(raw: &Value) -> Settings {
    let empty = Map::new();
    let s = raw.as_object().unwrap_or(&empty);
    let d = Settings::default();
    Settings {
        enabled: boolean(s, "enabled", d.enabled),
        target: one_of(s, "target", TARGETS, &d.target),
        interval_sec: num(s, "intervalSec", 1.0, 180.0, d.interval_sec),
        one_at_a_time: boolean(s, "oneAtATime", d.one_at_a_time),
        motion: one_of(s, "motion", MOTIONS, &d.motion),
        wait_for_speech: boolean(s, "waitForSpeech", d.wait_for_speech),
        speed: int(s, "speed", 20.0, 400.0, d.speed),
        region: one_of(s, "region", REGIONS, &d.region),
        displays: one_of(s, "displays", DISPLAY_MODES, &d.displays),
        style: one_of(s, "style", STYLES, &d.style),
        font_size: int(s, "fontSize", 12.0, 72.0, d.font_size),
        opacity: num(s, "opacity", 0.1, 1.0, d.opacity),
        color_mode: one_of(s, "colorMode", COLOR_MODES, &d.color_mode),
        content: one_of(s, "content", CONTENT_MODES, &d.content),
        max_chars: int(s, "maxChars", 10.0, 300.0, d.max_chars),
        show_reading: boolean(s, "showReading", d.show_reading),
        show_example: boolean(s, "showExample", d.show_example),
        voice_engine: one_of(s, "voiceEngine", VOICE_ENGINES, &d.voice_engine),
        speak_on_appear: boolean(s, "speakOnAppear", d.speak_on_appear),
        speak_cue: boolean(s, "speakCue", d.speak_cue),
        quiet_when_audio: boolean(s, "quietWhenAudio", d.quiet_when_audio),
        quiet_when_mic: boolean(s, "quietWhenMic", d.quiet_when_mic),
        audio_ignore: string(s, "audioIgnore", 2000, &d.audio_ignore),
        mic_ignore: string(s, "micIgnore", 2000, &d.mic_ignore),
        cue_text: string(s, "cueText", MAX_CUE_TEXT, &d.cue_text),
        speak_on_hover: boolean(s, "speakOnHover", d.speak_on_hover),
        speak_back: boolean(s, "speakBack", d.speak_back),
        speak_example: boolean(s, "speakExample", d.speak_example),
        speak_example_translation: boolean(
            s,
            "speakExampleTranslation",
            d.speak_example_translation,
        ),
        speak_repeat: boolean(s, "speakRepeat", d.speak_repeat),
        speak_repeat_times: int(s, "speakRepeatTimes", 1.0, 5.0, d.speak_repeat_times),
        speak_rate: step(s, "speakRate", 0.5, 1.5, d.speak_rate, 20.0),
        speak_volume: step(s, "speakVolume", 0.0, 1.0, d.speak_volume, 20.0),
        mode: one_of(s, "mode", PICK_MODES, &d.mode),
        pool_size: int(s, "poolSize", 3.0, 200.0, d.pool_size),
        revive: boolean(s, "revive", d.revive),
        hover: boolean(s, "hover", d.hover),
        idle_pause_min: int(s, "idlePauseMin", 0.0, 240.0, d.idle_pause_min),
        shortcut_toggle: shortcut(s, "shortcutToggle", &d.shortcut_toggle),
        shortcut_familiar: shortcut(s, "shortcutFamiliar", &d.shortcut_familiar),
        launch_at_login: boolean(s, "launchAtLogin", d.launch_at_login),
        hide_from_capture: boolean(s, "hideFromCapture", d.hide_from_capture),
        book_font_size: int(s, "bookFontSize", 16.0, 96.0, d.book_font_size),
        book_rate: int(s, "bookRate", 40.0, 900.0, d.book_rate),
        book_chunk: int(s, "bookChunk", 10.0, 80.0, d.book_chunk),
        book_position: one_of(s, "bookPosition", BOOK_POSITIONS, &d.book_position),
        book_theme: one_of(s, "bookTheme", BOOK_THEMES, &d.book_theme),
        book_font: one_of(s, "bookFont", BOOK_FONTS, &d.book_font),
        book_spacing: step(s, "bookSpacing", 0.0, 0.4, d.book_spacing, 100.0),
        book_word_gap: boolean(s, "bookWordGap", d.book_word_gap),
        book_emphasis: boolean(s, "bookEmphasis", d.book_emphasis),
        book_alternate: boolean(s, "bookAlternate", d.book_alternate),
        book_ruby: boolean(s, "bookRuby", d.book_ruby),
        book_speak: boolean(s, "bookSpeak", d.book_speak),
        book_idle_min: int(s, "bookIdleMin", 0.0, 240.0, d.book_idle_min),
        book_lookup: boolean(s, "bookLookup", d.book_lookup),
        lookup_source: one_of(s, "lookupSource", LOOKUP_SOURCES, &d.lookup_source),
        shortcut_book_toggle: shortcut(s, "shortcutBookToggle", &d.shortcut_book_toggle),
        shortcut_book_back: shortcut(s, "shortcutBookBack", &d.shortcut_book_back),
        shortcut_book_forward: shortcut(s, "shortcutBookForward", &d.shortcut_book_forward),
        select_button: boolean(s, "selectButton", d.select_button),
        shortcut_lookup: shortcut(s, "shortcutLookup", &d.shortcut_lookup),
        ui_language: one_of(s, "uiLanguage", UI_LANGUAGES, &d.ui_language),
    }
}

/// 在现有设置上改几项（页面、菜单栏交来的 patch），再规整一遍。
pub fn merge(current: &Settings, patch: &Value) -> Settings {
    let mut map = current.to_map();
    if let Some(patch) = patch.as_object() {
        for (k, v) in patch {
            map.insert(k.clone(), v.clone());
        }
    }
    sanitize(&Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_input_gives_defaults() {
        assert_eq!(sanitize(&json!({})), Settings::default());
        assert_eq!(sanitize(&json!(null)), Settings::default());
        assert_eq!(sanitize(&json!("garbage")), Settings::default());
    }

    #[test]
    fn values_are_clamped_and_rounded() {
        let s = sanitize(&json!({
            "intervalSec": 0.2, "speed": "123.6", "fontSize": 500, "opacity": "x", "speakRate": 1.234,
            "bookSpacing": 0.123, "target": "moon", "enabled": "yes", "cueText": "a".repeat(3000),
        }));
        assert_eq!(s.interval_sec, 1.0);
        assert_eq!(s.speed, 124);
        assert_eq!(s.font_size, 72);
        assert_eq!(s.opacity, 0.85);
        assert_eq!(s.speak_rate, 1.25);
        assert_eq!(s.book_spacing, 0.12);
        assert_eq!(s.target, "screen");
        assert!(s.enabled);
        assert_eq!(s.cue_text.len(), 2000);
    }

    #[test]
    fn shortcuts_are_checked() {
        let s = sanitize(
            &json!({ "shortcutToggle": "", "shortcutFamiliar": "Ctrl+Bogus+", "shortcutBookBack": "Command+Shift+F5" }),
        );
        assert_eq!(s.shortcut_toggle, "");
        assert_eq!(s.shortcut_familiar, "Control+Alt+F");
        assert_eq!(s.shortcut_book_back, "Command+Shift+F5");
    }

    #[test]
    fn json_round_trip_keeps_integers_plain() {
        let text = serde_json::to_string(&Settings::default()).unwrap();
        assert!(text.contains("\"intervalSec\":6,"));
        assert!(text.contains("\"opacity\":0.85"));
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(sanitize(&back), Settings::default());
    }

    #[test]
    fn changed_keys_and_merge() {
        let a = Settings::default();
        let b = merge(
            &a,
            &json!({ "fontSize": 30, "enabled": false, "nonsense": 1 }),
        );
        let mut changed = b.changed_keys(&a);
        changed.sort();
        assert_eq!(changed, vec!["enabled", "fontSize"]);
    }
}
