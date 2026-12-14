//! Touch Bar 相关的纯逻辑（原 `src/shared/touchbar.js`）：哪些机型能用、一张卡片在 Touch Bar 上显示成什么样。
//! 真正往 Touch Bar 上画的是一个原生小程序（native/touchbar），由应用管着；这里不碰任何平台接口。

use serde::Serialize;
use serde_json::Value;

use crate::defaults::{Settings, DECK_COLORS};
use crate::js;
use crate::library::is_hex_color;
use crate::parse_import::js_extra::{js_string_or_empty, truthy};
use crate::pitch::{accent_label, clean_accent};

// 带 Touch Bar、而且 Esc 是实体键的机型：2019 款 16 寸、2020 款 13 寸（Intel / M1）、2022 款 13 寸（M2）
const PHYSICAL_ESC_MODELS: &[&str] = &[
    "MacBookPro16,1",
    "MacBookPro16,2",
    "MacBookPro16,3",
    "MacBookPro16,4",
    "MacBookPro17,1",
    "Mac14,7",
];
// 2016–2019 款：Esc 也画在 Touch Bar 上。弹幕经过时它会被系统换成一个关闭按钮，等于时不时按不到 Esc，所以不开放
const VIRTUAL_ESC_MODELS: &[&str] = &[
    "MacBookPro13,2",
    "MacBookPro13,3",
    "MacBookPro14,2",
    "MacBookPro14,3",
    "MacBookPro15,1",
    "MacBookPro15,2",
    "MacBookPro15,3",
    "MacBookPro15,4",
];

/// 这个型号（sysctl hw.model）的 Mac 能不能在 Touch Bar 上飘弹幕。
/// "ok" 能用；"esc" 有 Touch Bar 但 Esc 键在上面；"none" 没有 Touch Bar
pub fn touch_bar_support(model: &str) -> &'static str {
    let id = js::trim(model);
    if PHYSICAL_ESC_MODELS.contains(&id) {
        "ok"
    } else if VIRTUAL_ESC_MODELS.contains(&id) {
        "esc"
    } else {
        "none"
    }
}

const FRONT_MAX_CHARS: i64 = 80;
const READING_MAX_CHARS: i64 = 40;
// Touch Bar 只有一行，例句接在释义后面；太长的话一条弹幕要飘很久
const EXAMPLE_MAX_CHARS: i64 = 60;

/// 空白压成一个空格，最多 max 个字（按码点算），超出的用「…」收尾
/// 片假名当平假名、大写当小写比
fn fold_kana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn clip(text: Option<&Value>, max: i64) -> String {
    let s = js::collapse_spaces(&js_string_or_empty(text));
    let s = js::trim(&s);
    let count = js::char_count(s) as i64;
    if count > max {
        let keep = (max - 1).max(0) as usize;
        format!("{}…", js::char_slice(s, keep))
    } else {
        s.to_string()
    }
}

/// 朗读用的语言代码 → 排字用的语言标记（决定汉字用哪国的字形）。
fn script_lang(lang: Option<&Value>) -> &'static str {
    let code = js_string_or_empty(lang).to_lowercase();
    if code.starts_with("ja") {
        "ja"
    } else if code.starts_with("ko") {
        "ko"
    } else if code == "zh-tw" || code == "zh-hk" {
        "zh-Hant"
    } else if code.starts_with("zh") {
        "zh-Hans"
    } else {
        ""
    }
}

fn color_for(payload: &Value, settings: &Settings, random: &mut dyn FnMut() -> f64) -> String {
    if settings.color_mode == "random" {
        let index = (random() * DECK_COLORS.len() as f64).floor() as usize;
        return DECK_COLORS[index.min(DECK_COLORS.len() - 1)].to_string();
    }
    if settings.color_mode == "deck" {
        if let Some(Value::String(c)) = payload.get("color") {
            if is_hex_color(c) {
                return c.clone();
            }
        }
    }
    "#ffffff".to_string()
}

/// Touch Bar 上的一段字
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TouchBarRun {
    pub text: String,
    /// front / reading / back / example
    pub style: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// 排字用的语言标记（西文不标）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<&'static str>,
}

/// 发给 Touch Bar 小助手的一条弹幕。
/// main 是一出场就显示的（正面、读音）；rest 是「稍后揭晓」时晚一点才露出来的（背面、例句）
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TouchBarItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub speed: i64,
    pub reveal: bool,
    pub main: Vec<TouchBarRun>,
    pub rest: Vec<TouchBarRun>,
}

/// 把引擎交来的一张卡片（`{ id, front, reading?, accent?, back?, example?, color?, lang? }`）变成发给 Touch Bar 小助手的显示内容。
/// 显示哪些部分跟着设置走，和屏幕上的弹幕一致：读音、例句可以关；「只显示正面」「稍后揭晓」同样有效。
/// random：返回 [0,1) 的随机数（「彩色随机」时挑颜色用）。
pub fn touch_bar_item(
    payload: &Value,
    settings: &Settings,
    random: &mut dyn FnMut() -> f64,
) -> TouchBarItem {
    let lang = script_lang(payload.get("lang"));
    let lang = (!lang.is_empty()).then_some(lang);
    let run = |text: String, style: &'static str, with_lang: bool| TouchBarRun {
        text,
        style,
        color: None,
        lang: if with_lang { lang } else { None },
    };

    let mut main = vec![TouchBarRun {
        color: Some(color_for(payload, settings, random)),
        ..run(clip(payload.get("front"), FRONT_MAX_CHARS), "front", true)
    }];
    let has = |key: &str| payload.get(key).is_some_and(truthy);
    // Touch Bar 只有一行高，读音标不到词上面；和词一样的读音（カタカナ词配平假名）就省掉
    let same = fold_kana(&clip(payload.get("front"), FRONT_MAX_CHARS)) == fold_kana(&clip(payload.get("reading"), READING_MAX_CHARS))
        && accent_label(&clean_accent(payload.get("accent"))).is_empty();
    if settings.show_reading && has("reading") && !same {
        // Touch Bar 上画不了音调的线，只在读音后面跟圈码数字（⓪ = 平板，① = 第一拍之后下降…）
        let accent = accent_label(&clean_accent(payload.get("accent")));
        let reading = clip(payload.get("reading"), READING_MAX_CHARS);
        let text = if accent.is_empty() {
            reading
        } else {
            format!("{reading} {accent}")
        };
        main.push(run(text, "reading", true));
    }
    let mut rest = Vec::new();
    if settings.content != "front" && has("back") {
        rest.push(run(
            clip(payload.get("back"), settings.max_chars),
            "back",
            false,
        ));
    }
    if settings.show_example && has("example") {
        rest.push(run(
            clip(payload.get("example"), EXAMPLE_MAX_CHARS),
            "example",
            true,
        ));
    }
    TouchBarItem {
        id: payload.get("id").cloned(),
        speed: settings.speed,
        reveal: settings.content == "reveal" && !rest.is_empty(),
        main,
        rest,
    }
}
