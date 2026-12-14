//! 读书时查词（原 `src/shared/lookup.js`）：阅读带旁边的小窗、读书页的「正文」里装着一个查词页面，
//! 把一段文字交给它，它负责分词、点词圈词查词典、收藏生词。页面有两种（设置里的 lookupSource）：
//!   - ai（名字是历史原因，设置里存的就是它）：While Reader 自带的（`src/renderer/lookup/`），查 macOS 自带的词典，收藏进「书名 生词」词库。默认用它；
//!   - player：「课堂播放器」的查词页面（它的服务在本机 5177 端口，页面是 reader.html），要开着播放器。
//!
//! 两种页面说同一套消息（协议见播放器那边的 docs/查词页面.md；自带的页面多了 explain（查词典）/ save）。
//! 这里是两边共用的纯逻辑：地址、消息的校验、小窗摆在哪。（管理窗口那边用 JS 版的同名函数，两边要一致。）

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::js;

/// 播放器的服务默认在这里
pub const LOOKUP_ORIGIN: &str = "http://localhost:5177";

/// 打开播放器（把它的服务启动起来）用的链接，由「课堂播放器.app」接管
pub const LOOKUP_START_LINK: &str = "lecture-player://start";

/// 自带的查词页面：应用自己的页面都在这个地址下
pub const OWN_LOOKUP_ORIGIN: &str = "tauri://localhost";
/// 自带的查词页面在应用里的位置
pub const OWN_LOOKUP_PATH: &str = "/renderer/lookup/index.html";
/// 课堂播放器的查词页面
pub const PLAYER_LOOKUP_PATH: &str = "/reader.html";

static ORIGIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^http://localhost:[0-9]{2,5}$").expect("origin regex"));

/// 只认本机的地址：http://localhost:端口（管理窗口只许嵌这样的页面）。别的一律退回默认的。
/// value 一般是环境变量 WR_LOOKUP_ORIGIN（没设就是 None）。
pub fn clean_lookup_origin(value: Option<&str>) -> String {
    let text = value
        .map(|v| js::trim(v).trim_end_matches('/'))
        .unwrap_or("");
    if ORIGIN_RE.is_match(text) {
        text.to_string()
    } else {
        LOOKUP_ORIGIN.to_string()
    }
}

/// 这个地址是不是播放器的查词页面（origin 上的 /reader.html）。窗口、框架里只许装它。
pub fn is_lookup_page(origin: &str, url: &str) -> bool {
    is_lookup_page_at(origin, url, PLAYER_LOOKUP_PATH)
}

/// 这个地址是不是 origin 上的 path 那一页。
pub fn is_lookup_page_at(origin: &str, url: &str, path: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else { return false };
    // 不用 parsed.origin()：tauri:// 这种不是 http 的地址，按标准它的 origin 是 'null'
    let host = match (parsed.host_str(), parsed.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_string(),
        (None, _) => return false,
    };
    format!("{}://{host}", parsed.scheme()) == origin && parsed.path() == path
}

/// 查词页面的地址。mode：strip 是阅读带旁边的小窗，只有眼前这一两句；别的都按 page（一整章）。
/// theme：配色；bare：不画底色，透出外面的底（嵌在自己页面里时用）
pub fn lookup_page_url(origin: &str, mode: &str, theme: Option<&str>, bare: bool) -> String {
    lookup_page_url_at(origin, PLAYER_LOOKUP_PATH, mode, theme, bare)
}

/// 同 [`lookup_page_url`]，页面是 origin 上的 path 那一页。
pub fn lookup_page_url_at(origin: &str, path: &str, mode: &str, theme: Option<&str>, bare: bool) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("mode", if mode == "strip" { "strip" } else { "page" });
    if bare {
        query.append_pair("bg", "none");
    }
    if let Some(theme) = theme.filter(|t| !t.is_empty()) {
        query.append_pair("theme", theme);
    }
    format!("{origin}{path}?{}", query.finish())
}

/// 阅读带的底色对应查词页面的哪套配色：深色底配深色，米色底配护眼的暖色，不要底的跟系统。
pub fn strip_theme(book_theme: &str) -> &'static str {
    match book_theme {
        "dark" => "dark",
        "cream" => "eye",
        _ => "auto",
    }
}

/// 小窗里句子的字号：跟着阅读带的字号走——把带子调得很大的人，小窗里的字也要大一些才看得清、点得准。
/// 不照搬带子的字号：小窗里要放下整句话和解释卡片。
pub fn strip_font_size(book_font_size: &Value) -> f64 {
    match js::number(Some(book_font_size)) {
        Some(size) => js::round((size * 0.55).clamp(19.0, 30.0)),
        None => 19.0,
    }
}

/// 查词页面发来的消息，核对成我们认得的样子。页面可能是别的程序的，发来什么都不能直接用。
/// explain（查词典）、save（收藏）只有自带的页面会发：这里只核对编号，内容原样放在 data 里，用的时候再逐项核对（`crate::save`）。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ReaderMessage {
    Ready,
    Close,
    Down,
    Up,
    Size {
        #[serde(serialize_with = "js::ser_num")]
        height: f64,
    },
    Busy {
        busy: bool,
    },
    ReadFrom {
        #[serde(serialize_with = "js::ser_num")]
        para: f64,
    },
    Explain {
        id: String,
        data: Value,
    },
    Save {
        id: String,
        data: Value,
    },
}

/// 不认得的返回 None。
pub fn reader_message(data: &Value) -> Option<ReaderMessage> {
    if !(data.is_object() || data.is_array()) || data.get("from") != Some(&Value::from("reader")) {
        return None;
    }
    match data.get("type").and_then(Value::as_str) {
        Some("ready") => Some(ReaderMessage::Ready),
        Some("close") => Some(ReaderMessage::Close),
        Some("down") => Some(ReaderMessage::Down),
        Some("up") => Some(ReaderMessage::Up),
        Some("size") => match js::number(data.get("height")) {
            Some(height) if height >= 0.0 => Some(ReaderMessage::Size {
                height: height.ceil().min(4000.0),
            }),
            _ => None,
        },
        Some("busy") => Some(ReaderMessage::Busy {
            busy: data.get("busy") == Some(&Value::Bool(true)),
        }),
        Some("read-from") => match data.get("para").and_then(Value::as_f64) {
            Some(para) if para.fract() == 0.0 && para >= 0.0 => {
                Some(ReaderMessage::ReadFrom { para })
            }
            _ => None,
        },
        Some(kind @ ("explain" | "save")) => {
            let id = crate::save::clean_id(data.get("id"))?;
            let data = data.clone();
            Some(if kind == "explain" { ReaderMessage::Explain { id, data } } else { ReaderMessage::Save { id, data } })
        }
        _ => None,
    }
}

/// 小窗和阅读带之间、小窗和屏幕边缘之间留的空
const LOOKUP_GAP: f64 = 10.0;
const LOOKUP_MARGIN: f64 = 12.0;
const LOOKUP_MIN_HEIGHT: f64 = 64.0;

/// 一块屏幕的可用区域（屏幕坐标）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 阅读带在这块区域里的上下边
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Band {
    pub top: f64,
    pub bottom: f64,
}

/// 小窗的位置和大小（都取过整），below：放在带子下面
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Placement {
    #[serde(serialize_with = "js::ser_num")]
    pub x: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub y: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub width: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub height: f64,
    pub below: bool,
}

/// 查词小窗摆在哪。阅读带在屏幕上方、中间时放在带子下面；在下方时放在上面（内容变高时窗口往上长）。
/// 水平方向跟着光标走——带子横贯整块屏幕，人看的是光标附近那一截。
/// height：页面内容有多高；cursor_x：光标的横坐标（屏幕坐标）；below：放在带子下面还是上面，不给就哪边地方大放哪边
pub fn place_lookup(
    area: Area,
    band: Band,
    height: f64,
    cursor_x: f64,
    below: Option<bool>,
) -> Placement {
    let width = js::round(
        720f64
            .min((area.width * 0.5).max(360.0))
            .min(area.width - LOOKUP_MARGIN * 2.0),
    );
    let space_below = area.height - band.bottom - LOOKUP_GAP - LOOKUP_MARGIN;
    let space_above = band.top - LOOKUP_GAP - LOOKUP_MARGIN;
    let under = below.unwrap_or(space_below >= space_above);
    let room = LOOKUP_MIN_HEIGHT.max(if under { space_below } else { space_above });
    let tall = js::round(room.min(LOOKUP_MIN_HEIGHT.max(height)));
    let left = (area.x + area.width - width - LOOKUP_MARGIN)
        .min((area.x + LOOKUP_MARGIN).max(cursor_x - width / 2.0));
    let top = if under {
        area.y + band.bottom + LOOKUP_GAP
    } else {
        area.y + band.top - LOOKUP_GAP - tall
    };
    Placement {
        x: js::round(left),
        y: js::round((area.y + LOOKUP_MARGIN).max(top)),
        width,
        height: tall,
        below: under,
    }
}
