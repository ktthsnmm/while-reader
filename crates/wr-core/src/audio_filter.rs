//! 「别的应用在不在放声音、麦克风在不在用」（原 `src/shared/audio.js`）：原生小助手（native/audio/wr-audio.c）报来此刻
//! 正在往扬声器输出声音的进程和正在用麦克风的进程，这里决定哪些算数、各是哪个应用。纯函数，方便单元测试。
//!
//! 进程是小助手交来的 JSON 对象：`{ pid, owner, path, ownerPath, duplex }`。

use crate::i18n::tr;
use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use crate::js;
use crate::parse_import::js_extra::{js_string_or_empty, truthy};

// 系统里会开着音频输出、但并不是在放声音给人听的进程（听写和 Siri 就是这样）。
// 只在「放声音」这一头不算；它们用麦克风的时候是真的在听（正在听写），要算。
const SYSTEM_PROCESSES: &[&str] = &["corespeechd"];

/// 不在任何 .app 里的系统进程，显示成看得懂的名字
fn friendly_name(name: &str) -> Option<&'static str> {
    match name {
        "corespeechd" => Some(tr("听写 / Siri", "Dictation / Siri")),
        _ => None,
    }
}

fn basename(file: &str) -> &str {
    file.split('/').rfind(|s| !s.is_empty()).unwrap_or("")
}

fn field(proc_: &Value, key: &str) -> String {
    js_string_or_empty(proc_.get(key))
}

/// 是不是系统的语音服务（听写、Siri 背后的那个进程）。
pub fn is_speech_service(proc_: &Value) -> bool {
    SYSTEM_PROCESSES.contains(&basename(&field(proc_, "path")))
}

/// 路径里最外层的 xxx.app 的名字；不在任何 .app 里返回空字符串。
fn outer_app(file: &str) -> &str {
    match file.split('/').find(|segment| segment.ends_with(".app")) {
        Some(part) => &part[..part.len() - ".app".len()],
        None => "",
    }
}

/// 一个正在出声的进程算哪个应用：
///   - 进程本身在某个 .app 里（应用自带的各种 Helper）：就是那个应用；
///   - 否则看对它负责的进程（WebKit 的音频服务算在 Safari 头上）；
///   - 都不在 .app 里（命令行工具）：用进程自己的名字。
pub fn audio_app_name(proc_: &Value) -> String {
    let path = field(proc_, "path");
    let owner_path = field(proc_, "ownerPath");
    let name = [
        outer_app(&path),
        outer_app(&owner_path),
        basename(&path),
        basename(&owner_path),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("");
    friendly_name(name).unwrap_or(name).to_string()
}

/// 设置里「不算在内的应用」（一行一个）→ 名字列表（去重，按出现顺序）。
/// 同一个应用在两种界面语言下显示的名字（设置里「不算」的名单存的是显示名，换了界面语言也要认）
pub const NAME_ALIASES: &[(&str, &str)] = &[("听写 / Siri", "Dictation / Siri"), ("其他应用", "Other apps")];

/// 名单里的名字，连同它另一种语言的叫法
pub fn with_aliases(names: Vec<String>) -> Vec<String> {
    let mut out = names.clone();
    for name in &names {
        for (zh, en) in NAME_ALIASES {
            let other = if name == zh { Some(*en) } else if name == en { Some(*zh) } else { None };
            if let Some(o) = other {
                if !out.iter().any(|n| n == o) {
                    out.push(o.to_string());
                }
            }
        }
    }
    out
}

pub fn ignored_audio_apps(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let name = js::trim(line);
        if !name.is_empty() && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// 过滤的选项。own_pids：本应用自己的进程（自己在朗读不算）；ignore：用户设成「不算」的应用（一行一个）；
/// playback_recently（只对麦克风那一头有用）：此刻有声音在放（包括自己在朗读）、或者刚停
#[derive(Clone, Debug, Default)]
pub struct AudioOptions {
    pub own_pids: HashSet<i64>,
    pub ignore: String,
    pub playback_recently: bool,
}

fn pid_of(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_f64()?;
    (n.fract() == 0.0).then_some(n as i64)
}

/// 一批进程各是哪个应用：算数的、被用户设成「不算」的（都去重、按出现顺序）。
fn apps_of(procs: &Value, options: &AudioOptions, skip_system: bool) -> (Vec<String>, Vec<String>) {
    let skip: HashSet<String> = with_aliases(ignored_audio_apps(&options.ignore)).into_iter().collect();
    let mut counted: Vec<String> = Vec::new();
    let mut ignored: Vec<String> = Vec::new();
    let empty = Vec::new();
    let procs = match procs {
        Value::Array(list) => list,
        _ => &empty,
    };
    for proc_ in procs {
        // 自己不算
        let own =
            |key: &str| pid_of(proc_.get(key)).is_some_and(|pid| options.own_pids.contains(&pid));
        if own("pid") || own("owner") {
            continue;
        }
        if skip_system && is_speech_service(proc_) {
            continue;
        }
        // 别的应用一放声音，系统的语音服务就会去「听」正在出声的设备。那个设备要是自己带麦克风（duplex），
        // 看上去就跟在用麦克风一样；所以有声音在放（或刚停）的时候，它从这种设备输入不算在用麦克风。
        if options.playback_recently
            && proc_.get("duplex").is_some_and(truthy)
            && is_speech_service(proc_)
        {
            continue;
        }
        let name = audio_app_name(proc_);
        if name.is_empty() {
            continue;
        }
        let list = if skip.contains(&name) {
            &mut ignored
        } else {
            &mut counted
        };
        if !list.contains(&name) {
            list.push(name);
        }
    }
    (counted, ignored)
}

/// 正在出声的应用：算数的、以及在出声但被设成不算的
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Audible {
    pub playing: Vec<String>,
    pub ignored: Vec<String>,
}

/// 在用麦克风的应用、以及在用但被设成不算的
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Listening {
    pub listening: Vec<String>,
    pub ignored: Vec<String>,
}

/// procs：正在往扬声器输出声音的进程（JSON 数组；别的东西当空的）。
/// 系统的语音服务在这一头不算（options.playback_recently 不用）。
pub fn audible_apps(procs: &Value, options: &AudioOptions) -> Audible {
    let (playing, ignored) = apps_of(procs, options, true);
    Audible { playing, ignored }
}

/// procs：正在用麦克风的进程；duplex：它输入用的设备都是又能进又能出的（USB 耳机、声卡），没有单独的麦克风。
pub fn listening_apps(procs: &Value, options: &AudioOptions) -> Listening {
    let (listening, ignored) = apps_of(procs, options, false);
    Listening { listening, ignored }
}
