//! 别的应用在放声音 / 麦克风在用（原 `src/main/audio-watch.js`）。
//!
//! 看着「别的应用在不在放声音」（音乐、视频）和「麦克风在不在用」（开会、听写、录音）。
//! 真正去问系统的是一个小助手程序（`crates/wr-audio`），它报来哪些进程正在往扬声器输出声音、哪些进程正在用麦克风；
//! 这里把自己的朗读、系统后台待命的进程、用户设成「不算」的应用去掉，再加上一点迟滞，免得一停一起就来回跳。
//!
//! 原来的事件改成直接调用：'change' 现状变了（有没有别的声音、麦克风在不在用、是哪些应用）→ `push_state`；
//! 'interrupt' 别的声音已经持续了一会儿，正在自动朗读的该停了 → `audio_on_interrupt`；
//! 'mic' 麦克风刚被打开，正在读的马上停 → `audio_on_mic`。
//!
//! 哪些进程算「自己」：Electron 版是 `app.getAppMetrics()` 里的那些（主进程、渲染进程、GPU 进程，都是它自己的子进程）。
//! 这里的网页由系统的 WebKit 显示：系统语音（speechSynthesis）是本进程自己出声，在线语音和垫底噪的 AudioContext
//! 是 WebKit 的 GPU 服务进程（com.apple.WebKit.GPU）出声——它由 launchd 替本应用开起来，不是子进程。
//! 小助手报来的 owner 是「对这个进程负责」的进程，替本应用开的服务进程、本应用的子进程都跟本应用算在同一个头上：
//!   - 从访达、程序坞、开机自启打开的应用对自己负责，自己的这些进程 owner 都是本进程，本进程的 pid 放进 own_pids 就够了；
//!   - 从终端里直接跑起来的（开发时），本进程和它的那些进程都算在终端头上，同一个终端里跑的别的程序也是。
//!     这时 owner 是那个终端的进程要查一下：是不是 launchd 替本进程开着的服务进程（`launchctl print pid/<本进程>`），
//!     或者本进程的子进程。查是在别的线程上做的；查完之前先不下结论，免得自己的朗读先被当成别的应用、把自己打断。

use std::collections::{HashMap, HashSet};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use wr_core::audio_filter::{audible_apps, ignored_audio_apps, is_speech_service, listening_apps, AudioOptions};
use wr_core::parse_import::js_extra::truthy;

use crate::core::Core;
use crate::helpers::{helper_path, Helper};
use crate::timers::Timer;

const HELPER_NAME: &str = "wr-audio";
/// 别的声音停了之后再等这么久才算安静（歌与歌之间、说话的停顿不算）
const QUIET_AFTER_MS: u64 = 1500;
/// 别的声音持续这么久，才把正在读的那一句打断（通知提示音这种一下就过的不算）
const INTERRUPT_AFTER_MS: u64 = 800;
/// 老系统上只能看「扬声器有没有人在用」，分不出是不是自己：自己读完之后这么久之内的不算
const OWN_ECHO_MS: i64 = 2000;
/// 麦克风关了之后再等这么久才算关了（听写、语音输入一句一句地说，中间会一关一开）
const MIC_OFF_AFTER_MS: u64 = 1500;
/// 声音停了之后，系统的语音服务还会接着「听」一会儿（实测 1 秒左右）；这么久之内都算「刚停」
const PLAYBACK_LINGER_MS: i64 = 2500;
/// 说不出是哪个应用时显示的名字
/// 查不出是哪个进程时显示的名字（中文界面「其他应用」，英文界面「Other apps」）
fn unknown_app() -> &'static str {
    wr_core::i18n::tr("其他应用", "Other apps")
}
const MAX_CRASHES: usize = 3;
const CRASH_WINDOW_MS: i64 = 60_000;
/// 关掉它的输入后（它读到输入结尾就会自己退出）过这么久还没退，就强行结束
const QUIT_GRACE_MS: u64 = 1500;
/// 意外退出后隔这么久重启
const RESTART_MS: u64 = 500;
/// 查哪些进程是自己的，最多等这么久（查不出来就当作都不是）
const LOOK_UP_TIMEOUT_MS: u64 = 3000;

/// 这一部分自己的定时器
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioTimer {
    /// 别的声音停了一会儿了：算安静
    Quiet,
    /// 别的声音已经持续了一会儿：正在自动朗读的该停了
    Interrupt,
    /// 麦克风关了一会儿了：算关了
    MicOff,
    /// 「刚停」过去了：再看一眼麦克风
    Recheck,
    /// 意外退出后重启
    Restart,
    /// 关掉了它的输入、它还没退：强行结束（参数是那个小助手的 generation）
    Kill(u64),
    /// 查哪些进程是自己的，查太久了
    LookUp,
}

pub struct AudioWatchState {
    /// 小助手程序在不在（不在就用不了）
    helper: bool,
    active: bool,
    disposed: bool,
    child: Option<Helper>,
    /// 关掉了输入、还在等它退的旧小助手
    stopping: HashMap<u64, Helper>,
    generation: u64,
    crashes: Vec<i64>,
    /// 小助手最近一次报来的情况：'device' | 'process'，还没报过是 None
    mode: Option<&'static str>,
    procs: Value,
    device_running: bool,
    /// 此刻算不算「有别的声音」（带迟滞）
    loud: bool,
    playing: Vec<String>,
    ignored: Vec<String>,
    /// 麦克风：小助手报来的进程、此刻算不算「在用」（带迟滞）、是哪些应用
    mic_procs: Value,
    mic_device_running: bool,
    mic_on: bool,
    listening: Vec<String>,
    mic_ignored: Vec<String>,
    /// 最近一次有声音在放（包括自己在朗读）的时刻
    last_playback_at: i64,
    was_playing: bool,
    /// 本进程
    me: i64,
    /// 对本进程负责的进程：从访达、程序坞、开机自启打开的就是自己；从终端里直接跑起来的是那个终端。
    /// None：系统没有这个函数，说不出来（这时小助手报来的 owner 也都是进程自己）
    responsible: Option<i64>,
    /// 说不准是不是自己的进程查过的结果：pid → 是不是自己的（只留小助手最近一次报来的那些）
    known: HashMap<i64, bool>,
    /// 正在别的线程上查的是第几次（None：没在查）；迟到的旧结果不算数
    looking_up: Option<u64>,
    look_ups: u64,
}

impl Default for AudioWatchState {
    fn default() -> Self {
        let me = std::process::id() as i64;
        AudioWatchState {
            helper: helper_path(HELPER_NAME).is_some(),
            active: false,
            disposed: false,
            child: None,
            stopping: HashMap::new(),
            generation: 0,
            crashes: Vec::new(),
            mode: None,
            procs: Value::Array(Vec::new()),
            device_running: false,
            loud: false,
            playing: Vec::new(),
            ignored: Vec::new(),
            mic_procs: Value::Array(Vec::new()),
            mic_device_running: false,
            mic_on: false,
            listening: Vec::new(),
            mic_ignored: Vec::new(),
            last_playback_at: 0,
            was_playing: false,
            me,
            responsible: responsible_pid(me),
            known: HashMap::new(),
            looking_up: None,
            look_ups: 0,
        }
    }
}

fn now() -> i64 {
    wr_core::js::now_ms()
}

/// JS 的 `list.join('\n') === other.join('\n')`
fn same(a: &[String], b: &[String]) -> bool {
    a.join("\n") == b.join("\n")
}

fn items(list: &Value) -> &[Value] {
    list.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// 进程的 pid / owner（不是整数的不算）
fn pid_field(proc_: &Value, key: &str) -> Option<i64> {
    let n = proc_.get(key)?.as_f64()?;
    (n.fract() == 0.0).then_some(n as i64)
}

/// 小助手报来的一行
#[derive(Debug, PartialEq)]
struct Report {
    mode: &'static str,
    procs: Value,
    running: bool,
    mics: Value,
    mic: bool,
}

/// 不是 JSON、或者不是 'audio' 事件的返回 None
fn parse_report(line: &str) -> Option<Report> {
    let message: Value = serde_json::from_str(line).ok()?;
    if message.get("event").and_then(Value::as_str) != Some("audio") {
        return None;
    }
    let array = |key: &str| match message.get(key) {
        Some(list @ Value::Array(_)) => list.clone(),
        _ => Value::Array(Vec::new()),
    };
    let yes = |key: &str| message.get(key) == Some(&Value::Bool(true));
    Some(Report {
        mode: if message.get("mode").and_then(Value::as_str) == Some("device") { "device" } else { "process" },
        procs: array("procs"),
        running: yes("running"),
        mics: array("mics"),
        mic: yes("mic"),
    })
}

/// 报来的进程里还说不准是不是自己的，而且还没查过：不是本进程、负责它的也不是本进程，却和本进程归同一个进程负责
/// （本应用是从终端里直接跑起来的：自己、自己的 WebKit 服务进程、同一个终端里跑的别的程序都算在终端头上）。
/// 说不出谁对本进程负责的话，除了算在本进程头上的都要查。
fn unknown_pids(lists: &[&Value], me: i64, responsible: Option<i64>, known: &HashMap<i64, bool>) -> Vec<i64> {
    let mut out = Vec::new();
    if responsible == Some(me) {
        return out;
    }
    for proc_ in lists.iter().flat_map(|list| items(list)) {
        let (Some(pid), owner) = (pid_field(proc_, "pid"), pid_field(proc_, "owner")) else { continue };
        if pid == me || owner == Some(me) || responsible.is_some_and(|r| owner != Some(r)) {
            continue;
        }
        if !known.contains_key(&pid) && !out.contains(&pid) {
            out.push(pid);
        }
    }
    out
}

/// 对这个进程负责的进程（`responsibility_get_pid_responsible_for_pid`：系统私有的函数，和小助手一样运行时用 dlsym 找）
fn responsible_pid(pid: i64) -> Option<i64> {
    type ResponsibleFn = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
    if symbol.is_null() {
        return None;
    }
    let responsible_for = unsafe { std::mem::transmute::<*mut libc::c_void, ResponsibleFn>(symbol) };
    match unsafe { responsible_for(pid as libc::pid_t) } {
        // 和小助手一样：说不出来就当作是它自己
        owner if owner > 0 => Some(owner as i64),
        _ => Some(pid),
    }
}

/// launchd 替这个进程开着的服务进程（XPC 服务，比如 WebKit 的 GPU / WebContent / Networking）。
/// 查不了就当作没有。
fn launchd_services(pid: i64) -> HashSet<i64> {
    let output = Command::new("/bin/launchctl")
        .arg("print")
        .arg(format!("pid/{pid}"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(out) if out.status.success() => parse_services(&String::from_utf8_lossy(&out.stdout)),
        _ => HashSet::new(),
    }
}

/// `launchctl print pid/<pid>` 的输出里 `services = { … }` 那一段：每行「pid  上次退出的状态  名字」，没在跑的 pid 是 0
fn parse_services(text: &str) -> HashSet<i64> {
    let mut found = HashSet::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if !inside {
            inside = line == "services = {";
            continue;
        }
        if line == "}" {
            break;
        }
        if let Some(pid) = line.split_whitespace().next().and_then(|s| s.parse::<i64>().ok()).filter(|&pid| pid > 0) {
            found.insert(pid);
        }
    }
    found
}

/// 这个进程的父进程
fn parent_of(pid: i64) -> Option<i64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size)
    };
    (n == size).then_some(info.pbi_ppid as i64)
}

/// 这些进程是不是自己的：launchd 替本进程开的服务进程，或者本进程的子进程
fn classify(me: i64, pids: Vec<i64>) -> Vec<(i64, bool)> {
    let services = launchd_services(me);
    pids.into_iter().map(|pid| (pid, services.contains(&pid) || parent_of(pid) == Some(me))).collect()
}

impl Core {
    /// 这台机器上能不能用（小助手编译好了）
    fn audio_available(&self) -> bool {
        self.audio.helper
    }

    /// 给设置页看的现状
    pub fn audio_state(&self) -> Value {
        let a = &self.audio;
        json!({
            "available": self.audio_available(),
            "active": a.active,
            "loud": a.loud,
            "playing": a.playing,
            "ignored": a.ignored,
            "mode": a.mode,
            "mic": { "on": a.mic_on, "listening": a.listening, "ignored": a.mic_ignored },
        })
    }

    /// 此刻算不算「有别的声音」
    pub fn audio_loud(&self) -> bool {
        self.audio.loud
    }

    /// 此刻算不算「麦克风在用」
    pub fn audio_mic_on(&self) -> bool {
        self.audio.mic_on
    }

    pub fn audio_set_active(&mut self, active: bool) {
        let want = active && self.audio_available() && !self.audio.disposed;
        if want == self.audio.active {
            return;
        }
        self.audio.active = want;
        if want {
            self.audio_start();
        } else {
            self.audio_stop();
            self.audio_forget();
            self.audio_evaluate();
        }
    }

    /// 「不算在内的应用」改了：马上按新的名单重新算一遍。
    pub fn audio_refresh(&mut self) {
        self.audio_evaluate();
    }

    pub fn audio_dispose(&mut self) {
        self.audio.disposed = true;
        self.audio.active = false;
        self.audio.looking_up = None;
        self.audio_stop();
        for timer in [AudioTimer::Quiet, AudioTimer::Interrupt, AudioTimer::MicOff, AudioTimer::Recheck, AudioTimer::LookUp] {
            self.timers.clear(&Timer::Audio(timer));
        }
    }

    // ───────────────────────── 事件 ─────────────────────────

    /// 现状变了：让设置页知道
    fn audio_on_change(&mut self) {
        self.push_state();
    }

    /// 别的声音已经响了一会儿：正在自动朗读的那一句停下
    fn audio_on_interrupt(&mut self) {
        if self.settings.value.quiet_when_audio {
            self.speech_cancel_auto();
        }
    }

    /// 麦克风刚被打开：正在读的马上停下，免得被收进去
    fn audio_on_mic(&mut self) {
        if self.settings.value.quiet_when_mic {
            self.speech_cancel();
        }
    }

    // ───────────────────────── 判断 ─────────────────────────

    /// 小助手不在了：它报过的情况都作废。
    fn audio_forget(&mut self) {
        let a = &mut self.audio;
        a.procs = Value::Array(Vec::new());
        a.device_running = false;
        a.mic_procs = Value::Array(Vec::new());
        a.mic_device_running = false;
    }

    /// 本应用自己的所有进程
    fn audio_own_pids(&self) -> HashSet<i64> {
        let a = &self.audio;
        let mut own: HashSet<i64> = a.known.iter().filter(|(_, &ours)| ours).map(|(&pid, _)| pid).collect();
        own.insert(a.me);
        own
    }

    fn audio_unknown_pids(&self) -> Vec<i64> {
        let a = &self.audio;
        unknown_pids(&[&a.procs, &a.mic_procs], a.me, a.responsible, &a.known)
    }

    /// 报来的进程里有说不准是不是自己的：放到别的线程上去查，查完再判断。返回 true 表示这次先不判断。
    fn audio_look_up_unknown(&mut self) -> bool {
        if self.audio.looking_up.is_some() {
            return true;
        }
        let unknown = self.audio_unknown_pids();
        if unknown.is_empty() {
            return false;
        }
        self.audio.look_ups += 1;
        let seq = self.audio.look_ups;
        let me = self.audio.me;
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new().name("audio-own-pids".into()).spawn(move || {
            let found = classify(me, unknown);
            tx.call(move |core| core.audio_on_classified(seq, found));
        });
        if spawned.is_err() {
            // 开不了线程：查不了，当作都不是自己的
            self.audio_give_up_look_up();
            return false;
        }
        self.audio.looking_up = Some(seq);
        self.timers.set(Timer::Audio(AudioTimer::LookUp), LOOK_UP_TIMEOUT_MS);
        true
    }

    fn audio_on_classified(&mut self, seq: u64, found: Vec<(i64, bool)>) {
        if self.audio.looking_up != Some(seq) {
            return;
        }
        self.audio.looking_up = None;
        self.timers.clear(&Timer::Audio(AudioTimer::LookUp));
        self.audio.known.extend(found);
        self.audio_evaluate();
    }

    /// 查不出来：还没查过的都当作不是自己的
    fn audio_give_up_look_up(&mut self) {
        self.audio.looking_up = None;
        for pid in self.audio_unknown_pids() {
            self.audio.known.insert(pid, false);
        }
    }

    fn audio_evaluate(&mut self) {
        // 还说不准哪些进程是自己的：查完再算（不然自己的朗读会先被当成别的应用在放声音）
        if self.audio_look_up_unknown() {
            return;
        }
        let sound = self.audio_evaluate_sound();
        let mic = self.audio_evaluate_mic();
        if sound || mic {
            self.audio_on_change();
        }
    }

    /// 麦克风在不在用。返回现状变了没有。
    fn audio_evaluate_mic(&mut self) -> bool {
        let mut listening: Vec<String> = Vec::new();
        let mut ignored: Vec<String> = Vec::new();
        if self.audio.mode == Some("device") {
            // 老系统上分不出是哪个应用
            if self.audio.mic_device_running {
                listening = vec![unknown_app().to_string()];
            }
        } else {
            // 有声音在放（包括自己在朗读）、或者刚停：系统的语音服务这时会去「听」出声的设备，见 wr_core::audio_filter
            let now = now();
            let playing = items(&self.audio.procs).iter().any(|proc_| !is_speech_service(proc_));
            // 上一次看还在放、这一次不放了：是刚刚才停的
            if playing || self.audio.was_playing {
                self.audio.last_playback_at = now;
            }
            self.audio.was_playing = playing;
            let lingering = self.audio.last_playback_at + PLAYBACK_LINGER_MS - now;
            let options = AudioOptions {
                own_pids: self.audio_own_pids(),
                ignore: self.settings.value.mic_ignore.clone(),
                playback_recently: lingering > 0,
            };
            let result = listening_apps(&self.audio.mic_procs, &options);
            listening = result.listening;
            ignored = result.ignored;
            // 「刚停」过去之后它要是还在听，那就真的是在用麦克风了：到时候再看一眼
            self.timers.clear(&Timer::Audio(AudioTimer::Recheck));
            let duplex_speech =
                items(&self.audio.mic_procs).iter().any(|proc_| proc_.get("duplex").is_some_and(truthy) && is_speech_service(proc_));
            if lingering > 0 && duplex_speech {
                self.timers.set(Timer::Audio(AudioTimer::Recheck), (lingering + 50) as u64);
            }
            // 麦克风设备明明在被使用，却查不出是哪个进程：也算在用，只是说不出名字
            if items(&self.audio.mic_procs).is_empty() && self.audio.mic_device_running {
                if wr_core::audio_filter::with_aliases(ignored_audio_apps(&self.settings.value.mic_ignore)).iter().any(|name| name == unknown_app()) {
                    ignored = vec![unknown_app().to_string()];
                } else {
                    listening = vec![unknown_app().to_string()];
                }
            }
        }
        let mut changed = !same(&listening, &self.audio.listening) || !same(&ignored, &self.audio.mic_ignored);
        let any = !listening.is_empty();
        self.audio.listening = listening;
        self.audio.mic_ignored = ignored;

        if any {
            self.timers.clear(&Timer::Audio(AudioTimer::MicOff));
            if !self.audio.mic_on {
                self.audio.mic_on = true;
                changed = true;
                self.audio_on_mic();
            }
        } else if self.audio.mic_on && !self.timers.is_set(&Timer::Audio(AudioTimer::MicOff)) {
            self.timers.set(Timer::Audio(AudioTimer::MicOff), MIC_OFF_AFTER_MS);
        }
        changed
    }

    /// 别的应用在不在放声音。返回现状变了没有。
    fn audio_evaluate_sound(&mut self) -> bool {
        let mut playing: Vec<String> = Vec::new();
        let mut ignored: Vec<String> = Vec::new();
        if self.audio.mode == Some("device") {
            // 分不出是谁在用扬声器：自己正在读或刚读完的时候不算
            if self.audio.device_running && now() - self.speech_last_active_at() > OWN_ECHO_MS {
                playing = vec![unknown_app().to_string()];
            }
        } else {
            let options = AudioOptions {
                own_pids: self.audio_own_pids(),
                ignore: self.settings.value.audio_ignore.clone(),
                playback_recently: false,
            };
            let result = audible_apps(&self.audio.procs, &options);
            playing = result.playing;
            ignored = result.ignored;
        }
        let lists_changed = !same(&playing, &self.audio.playing) || !same(&ignored, &self.audio.ignored);
        let any = !playing.is_empty();
        self.audio.playing = playing;
        self.audio.ignored = ignored;

        if any {
            self.timers.clear(&Timer::Audio(AudioTimer::Quiet));
            if !self.audio.loud {
                self.audio.loud = true;
                self.timers.set(Timer::Audio(AudioTimer::Interrupt), INTERRUPT_AFTER_MS);
                return true;
            }
        } else if self.audio.loud && !self.timers.is_set(&Timer::Audio(AudioTimer::Quiet)) {
            self.timers.set(Timer::Audio(AudioTimer::Quiet), QUIET_AFTER_MS);
        }
        lists_changed
    }

    // ───────────────────────── 小助手进程 ─────────────────────────

    fn audio_start(&mut self) {
        if self.audio.child.is_some() || !self.audio_available() {
            return;
        }
        self.audio.generation += 1;
        let generation = self.audio.generation;
        match Helper::spawn(HELPER_NAME, &[], &[], generation, &self.tx, Core::audio_on_line, Core::audio_on_exit) {
            Ok(child) => self.audio.child = Some(child),
            Err(err) => {
                // Node 里起不来（找不到、没权限）是随后的 'error' 事件，和意外退出一样处理：过一会儿再试，反复不行就放弃
                eprintln!("[audio] 启动失败：{err}");
                self.audio_on_crash();
            }
        }
    }

    fn audio_stop(&mut self) {
        let Some(mut child) = self.audio.child.take() else { return };
        // 小助手读到输入结尾就会自己退出；万一没有，过一会儿强行结束
        child.close_stdin();
        let generation = child.generation;
        self.audio.stopping.insert(generation, child);
        self.timers.set(Timer::Audio(AudioTimer::Kill(generation)), QUIT_GRACE_MS);
    }

    fn audio_on_line(&mut self, generation: u64, line: String) {
        if self.audio.child.as_ref().map(|c| c.generation) != Some(generation) {
            return;
        }
        let Some(report) = parse_report(&line) else { return };
        let a = &mut self.audio;
        a.mode = Some(report.mode);
        a.procs = report.procs;
        a.device_running = report.running;
        a.mic_procs = report.mics;
        a.mic_device_running = report.mic;
        // 查过的进程只留这一次还报来的（pid 会被重复使用）
        let current: HashSet<i64> = items(&a.procs).iter().chain(items(&a.mic_procs)).filter_map(|p| pid_field(p, "pid")).collect();
        a.known.retain(|pid, _| current.contains(pid));
        self.audio_evaluate();
    }

    fn audio_on_exit(&mut self, generation: u64) {
        if self.audio.stopping.remove(&generation).is_some() {
            self.timers.clear(&Timer::Audio(AudioTimer::Kill(generation)));
        }
        if self.audio.child.as_ref().map(|c| c.generation) != Some(generation) {
            return;
        }
        self.audio.child = None;
        self.audio_on_crash();
    }

    /// 没让它退它自己退了（或者根本没起来）：重启，但别没完没了
    fn audio_on_crash(&mut self) {
        if !self.audio.active || self.audio.disposed {
            return;
        }
        let now = now();
        self.audio.crashes.retain(|&at| now - at < CRASH_WINDOW_MS);
        self.audio.crashes.push(now);
        if self.audio.crashes.len() >= MAX_CRASHES {
            eprintln!("[audio] 小助手反复意外退出，不再检测别的声音和麦克风");
            self.audio.active = false;
            self.audio_forget();
            self.audio_evaluate();
            return;
        }
        self.timers.set(Timer::Audio(AudioTimer::Restart), RESTART_MS);
    }

    pub fn audio_on_timer(&mut self, timer: &Timer) {
        let Timer::Audio(timer) = timer else { return };
        match timer {
            AudioTimer::Quiet => {
                if !self.audio.playing.is_empty() {
                    return;
                }
                self.audio.loud = false;
                self.timers.clear(&Timer::Audio(AudioTimer::Interrupt));
                self.audio_on_change();
            }
            AudioTimer::Interrupt => {
                if self.audio.loud {
                    self.audio_on_interrupt();
                }
            }
            AudioTimer::MicOff => {
                if !self.audio.listening.is_empty() {
                    return;
                }
                self.audio.mic_on = false;
                self.audio_on_change();
            }
            AudioTimer::Recheck => self.audio_evaluate(),
            AudioTimer::Restart => {
                if self.audio.active && self.audio.child.is_none() {
                    self.audio_start();
                }
            }
            AudioTimer::Kill(generation) => {
                if let Some(child) = self.audio.stopping.remove(generation) {
                    child.kill();
                }
            }
            AudioTimer::LookUp => {
                if self.audio.looking_up.is_some() {
                    eprintln!("[audio] 查不出哪些进程是自己的");
                    self.audio_give_up_look_up();
                    self.audio_evaluate();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_helper_lines_like_the_js_version() {
        let line = r#"{"event":"audio","mode":"process","procs":[{"pid":120,"owner":99,"path":"/a","ownerPath":"/b"}],"mics":[],"mic":false}"#;
        let report = parse_report(line).unwrap();
        assert_eq!(report.mode, "process");
        assert_eq!(items(&report.procs).len(), 1);
        assert!(!report.running && !report.mic);

        let report = parse_report(r#"{"event":"audio","mode":"device","running":true,"mic":true}"#).unwrap();
        assert_eq!(report, Report { mode: "device", procs: json!([]), running: true, mics: json!([]), mic: true });

        // 不认识的 mode 当 'process'；不是数组的当空的；不是 true 的都是 false
        let report = parse_report(r#"{"event":"audio","mode":"x","procs":5,"mics":{"a":1},"running":1,"mic":"true"}"#).unwrap();
        assert_eq!(report, Report { mode: "process", procs: json!([]), running: false, mics: json!([]), mic: false });

        assert_eq!(parse_report(r#"{"event":"ready"}"#), None);
        assert_eq!(parse_report("[1,2]"), None);
        assert_eq!(parse_report("not json"), None);
    }

    #[test]
    fn lists_compare_like_js_join() {
        let v = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(same(&v(&["a", "b"]), &v(&["a", "b"])));
        assert!(!same(&v(&["a"]), &v(&["a", "b"])));
        assert!(same(&v(&[]), &v(&[])));
    }

    #[test]
    fn only_processes_under_the_same_responsible_process_need_a_look_up() {
        let procs = json!([
            { "pid": 10, "owner": 10 },   // 本进程
            { "pid": 11, "owner": 10 },   // 算在本进程头上
            { "pid": 12, "owner": 99 },   // 和本进程一样算在终端头上：要查
            { "pid": 13, "owner": 50 },   // 别的应用
            { "pid": 12, "owner": 99 },   // 重复的
            { "pid": 14.5, "owner": 99 }, // 不是整数
            { "owner": 99 },              // 没有 pid
        ]);
        let mics = json!([{ "pid": 15, "owner": 99 }, { "pid": 16, "owner": 99 }]);
        let mut known = HashMap::new();
        known.insert(16, false);
        assert_eq!(unknown_pids(&[&procs, &mics], 10, Some(99), &known), vec![12, 15]);
        // 本应用就是自己负责（从访达打开的）：算在自己头上的已经认得出，不用查
        assert!(unknown_pids(&[&procs, &mics], 10, Some(10), &known).is_empty());
        // 说不出谁对本进程负责：除了算在本进程头上的都要查
        assert_eq!(unknown_pids(&[&procs, &mics], 10, None, &known), vec![12, 13, 15]);
    }

    #[test]
    fn reads_launchd_services() {
        let text = "pid/9298 = {\n\ttype = pid\n\tservices = {\n\t\t    9313      - \tcom.apple.WebKit.WebContent.8BD4F36A\n\
                    \t\t       0      - \tcom.apple.WebKit.WebContent\n\t\t    9310      - \tcom.apple.WebKit.GPU.19FA6A29\n\t}\n\
                    \tservice stubs = {\n\t\tcom.apple.SafariServices\n\t}\n\tother = {\n\t\t  77  - \tx\n\t}\n}\n";
        assert_eq!(parse_services(text), HashSet::from([9313, 9310]));
        assert!(parse_services("").is_empty());
    }

    #[test]
    fn finds_own_children() {
        let me = std::process::id() as i64;
        let mut child = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let child_pid = child.id() as i64;
        assert_eq!(parent_of(child_pid), Some(me));
        // launchd（1）不是本进程开的
        let found = classify(me, vec![child_pid, 1]);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found, vec![(child_pid, true), (1, false)]);
        assert!(responsible_pid(me).is_some_and(|pid| pid > 0));
    }
}
