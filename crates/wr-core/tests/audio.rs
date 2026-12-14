//! 对应 test/audio.test.js

use std::collections::HashSet;

use serde_json::{json, Value};
use wr_core::audio_filter::{
    audible_apps, audio_app_name, ignored_audio_apps, is_speech_service, listening_apps,
    AudioOptions,
};
use wr_core::defaults::{sanitize, Settings};

fn chrome_helper() -> Value {
    json!({
        "pid": 501,
        "owner": 500,
        "path": "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/140/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper",
        "ownerPath": "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    })
}

fn safari_audio() -> Value {
    json!({
        "pid": 601,
        "owner": 600,
        "path": "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU",
        "ownerPath": "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari",
    })
}

fn siri() -> Value {
    json!({ "pid": 700, "owner": 700, "path": "/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd", "ownerPath": "/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd" })
}

fn afplay() -> Value {
    json!({ "pid": 800, "owner": 799, "path": "/usr/bin/afplay", "ownerPath": "/usr/local/bin/some-cli" })
}

fn ours() -> Value {
    json!({ "pid": 900, "owner": 899, "path": "/Applications/While Reader.app/Contents/Frameworks/While Reader Helper.app/Contents/MacOS/While Reader Helper", "ownerPath": "/Applications/While Reader.app/Contents/MacOS/While Reader" })
}

fn zoom() -> Value {
    json!({ "pid": 1000, "owner": 1000, "path": "/Applications/zoom.us.app/Contents/MacOS/zoom.us", "ownerPath": "/Applications/zoom.us.app/Contents/MacOS/zoom.us" })
}

/// `{ ...proc, ...patch }`
fn with(mut proc_: Value, patch: Value) -> Value {
    for (k, v) in patch.as_object().unwrap() {
        proc_[k] = v.clone();
    }
    proc_
}

fn pids(list: &[i64]) -> AudioOptions {
    AudioOptions {
        own_pids: list.iter().copied().collect::<HashSet<i64>>(),
        ..AudioOptions::default()
    }
}

fn ignore(text: &str) -> AudioOptions {
    AudioOptions {
        ignore: text.to_string(),
        ..AudioOptions::default()
    }
}

fn playback(recently: bool) -> AudioOptions {
    AudioOptions {
        playback_recently: recently,
        ..AudioOptions::default()
    }
}

fn audible(procs: Value, options: &AudioOptions) -> Value {
    serde_json::to_value(audible_apps(&procs, options)).unwrap()
}

fn listening(procs: Value, options: &AudioOptions) -> Value {
    serde_json::to_value(listening_apps(&procs, options)).unwrap()
}

/// 出声的进程算到哪个应用头上
#[test]
fn which_app_makes_the_sound() {
    // 应用自带的 Helper：最外层的那个 .app
    assert_eq!(audio_app_name(&chrome_helper()), "Google Chrome");
    // WebKit 的音频服务在系统目录里，算到对它负责的 Safari 头上
    assert_eq!(audio_app_name(&safari_audio()), "Safari");
    // 命令行工具：用它自己的名字
    assert_eq!(audio_app_name(&afplay()), "afplay");
    assert_eq!(audio_app_name(&json!({ "path": "", "ownerPath": "" })), "");
}

/// 自己在朗读、系统在后台待命的进程都不算；同一个应用的几个进程只算一次
#[test]
fn skips_own_and_system_processes() {
    let procs = json!([
        ours(),
        siri(),
        chrome_helper(),
        with(chrome_helper(), json!({ "pid": 502 })),
        safari_audio()
    ]);
    assert_eq!(
        audible(procs, &pids(&[899, 900])),
        json!({ "playing": ["Google Chrome", "Safari"], "ignored": [] })
    );
    // 对它负责的进程是我们自己（打包后的应用里，朗读的音频服务就是这样）
    assert_eq!(
        audible(json!([with(ours(), json!({ "pid": 950 }))]), &pids(&[899])),
        json!({ "playing": [], "ignored": [] })
    );
    assert_eq!(
        audible(json!([]), &AudioOptions::default()),
        json!({ "playing": [], "ignored": [] })
    );
    assert_eq!(
        audible(Value::Null, &AudioOptions::default()),
        json!({ "playing": [], "ignored": [] })
    );
}

/// 用户设成「不算」的应用单独列出来，不算在内
#[test]
fn ignored_apps_listed_separately() {
    let result = audible(
        json!([chrome_helper(), safari_audio(), afplay()]),
        &ignore("Safari\n  afplay \n\n"),
    );
    assert_eq!(
        result,
        json!({ "playing": ["Google Chrome"], "ignored": ["Safari", "afplay"] })
    );
    assert_eq!(
        ignored_audio_apps(" Claude \nClaude\n\nMusic"),
        ["Claude", "Music"]
    );
}

/// 「有别的声音时不朗读」这项设置：默认关着
#[test]
fn quiet_when_audio_setting() {
    assert!(!Settings::default().quiet_when_audio);
    assert_eq!(Settings::default().audio_ignore, "");
    assert!(sanitize(&json!({ "quietWhenAudio": true })).quiet_when_audio);
    assert_eq!(
        sanitize(&json!({ "audioIgnore": "Claude\nMusic" })).audio_ignore,
        "Claude\nMusic"
    );
    assert_eq!(sanitize(&json!({ "audioIgnore": 7 })).audio_ignore, "");
}

/// 麦克风在用：听写和 Siri 算数（它们往扬声器「输出」时不算），自己和设成不算的应用不算
#[test]
fn microphone_users() {
    // 听写时是系统的语音服务在用麦克风：显示成看得懂的名字
    let none = AudioOptions::default();
    assert_eq!(
        listening(json!([siri()]), &none),
        json!({ "listening": ["听写 / Siri"], "ignored": [] })
    );
    assert_eq!(
        audible(json!([siri()]), &none),
        json!({ "playing": [], "ignored": [] })
    );
    assert_eq!(
        listening(
            json!([
                zoom(),
                chrome_helper(),
                with(chrome_helper(), json!({ "pid": 502 }))
            ]),
            &none
        ),
        json!({ "listening": ["zoom.us", "Google Chrome"], "ignored": [] })
    );
    assert_eq!(
        listening(json!([ours(), zoom()]), &pids(&[899, 900])),
        json!({ "listening": ["zoom.us"], "ignored": [] })
    );
    assert_eq!(
        listening(json!([zoom(), siri()]), &ignore("zoom.us")),
        json!({ "listening": ["听写 / Siri"], "ignored": ["zoom.us"] })
    );
    assert_eq!(
        listening(json!([siri()]), &ignore("听写 / Siri")),
        json!({ "listening": [], "ignored": ["听写 / Siri"] })
    );
    assert_eq!(
        listening(Value::Null, &none),
        json!({ "listening": [], "ignored": [] })
    );
}

/// 出声的设备自己带麦克风（USB 耳机、声卡）：有声音在放时，系统语音服务去「听」它不算在用麦克风
#[test]
fn duplex_device_monitoring() {
    let monitoring = with(siri(), json!({ "duplex": true }));
    assert_eq!(
        listening(json!([monitoring]), &playback(true)),
        json!({ "listening": [], "ignored": [] })
    );
    // 周围没有声音可以解释：是真的在听写
    assert_eq!(
        listening(json!([monitoring]), &playback(false)),
        json!({ "listening": ["听写 / Siri"], "ignored": [] })
    );
    // 用的是单独的麦克风：不管有没有声音在放都算
    assert_eq!(
        listening(json!([siri()]), &playback(true)),
        json!({ "listening": ["听写 / Siri"], "ignored": [] })
    );
    // 普通应用不会去「听」扬声器：从耳机的麦克风输入就是在用麦克风
    assert_eq!(
        listening(
            json!([with(zoom(), json!({ "duplex": true }))]),
            &playback(true)
        ),
        json!({ "listening": ["zoom.us"], "ignored": [] })
    );
    assert!(is_speech_service(&siri()));
    assert!(!is_speech_service(&zoom()));
    assert!(!is_speech_service(&Value::Null));
}

/// 「麦克风在用时不朗读」这项设置：默认开着，不算在内的应用和放声音那一项分开记
#[test]
fn quiet_when_mic_setting() {
    assert!(Settings::default().quiet_when_mic);
    assert_eq!(Settings::default().mic_ignore, "");
    // 老的设置文件里没有这一项：按默认开着
    assert!(sanitize(&json!({ "quietWhenAudio": true })).quiet_when_mic);
    assert!(!sanitize(&json!({ "quietWhenMic": false })).quiet_when_mic);
    assert_eq!(
        sanitize(&json!({ "micIgnore": "zoom.us" })).mic_ignore,
        "zoom.us"
    );
    assert_eq!(sanitize(&json!({ "micIgnore": 7 })).mic_ignore, "");
    assert_eq!(sanitize(&json!({ "audioIgnore": "Music" })).mic_ignore, "");
}
