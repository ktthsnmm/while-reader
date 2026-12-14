//! wr-audio：While Reader 的「别的应用在不在放声音、麦克风在不在用」小助手。
//! 由 `native/audio/wr-audio.c` 移植过来，输出格式、时机和它一模一样。
//!
//! 向 CoreAudio 查询：此刻哪些进程正在往扬声器输出声音、哪些进程正在用麦克风。有变化时往标准输出写一行 JSON：
//!   `{"event":"audio","mode":"process","procs":[…],"mics":[…],"mic":false}`
//! procs 是在输出声音的进程，mics 是在用麦克风的进程（有音频输入在跑，而且是从真的麦克风进来的），每一项都是
//!   `{"pid":123,"owner":456,"path":"/Applications/…","ownerPath":"/Applications/…"}`
//! mics 里的项可能多一个 `"duplex":true`：它输入用的设备都是又能进又能出的（USB 耳机、声卡），没有单独的麦克风。
//! owner 是「对这个进程负责」的那个进程：浏览器的渲染进程、WebKit 的音频服务、应用自带的各种 Helper，
//! 都算到它们所属的应用头上，这样主进程才能说出「是 Safari 在放声音」「是微信在用麦克风」。
//! mic 是另一条独立的线索：有没有哪个麦克风设备此刻正在被使用（万一查不出是哪个进程，主进程也知道麦克风开着）。
//!
//! 按进程区分的接口是 macOS 14.2 才有的。更老的系统上退回成只看设备「此刻有没有人在用」：
//!   `{"event":"audio","mode":"device","running":true,"mic":false}`
//! running 看默认的输出设备。
//! mic 看的是所有只有输入的设备（内置麦克风、蓝牙耳机上的麦克风）；又能进又能出的设备（多数 USB 耳机）
//! 光看设备分不清是哪一头在用，不算——新系统上按进程查的那条线索不受这个限制。
//!
//! 「有音频输入」不等于「在用麦克风」：系统的语音服务（corespeechd）在任何应用放声音时都会去「听」正在出声的设备
//! （它的输入设备是扬声器，不是麦克风），所以要看进程用来输入的设备是不是真的有输入流。
//! 出声的设备要是自己也带麦克风（又能进又能出），光看设备就分不清了，所以标上 duplex 交给主进程结合别的线索判断。
//!
//! 平时每半秒查一次。麦克风、扬声器一开一关，系统会马上通知（设备的「正在被使用」变了），这时立刻再查，
//! 所以麦克风一打开，主程序几乎同时就知道。
//!
//! 这里只看「有没有在用」，不录音、不听内容，所以不需要任何权限。
//! 标准输入被关掉（主程序退出或崩溃）时自己退出。

mod ffi;

use std::ffi::{c_int, c_void};
use std::io::Write;
use std::mem::{size_of, size_of_val};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use ffi::*;
use libc::pid_t;

const POLL_MS: i64 = 500;
/// 收到系统通知后马上查一次，再过这么一会儿补查一次（进程的状态可能比设备的晚一点点才变）
const SOON_MS: i64 = 80;
const MAX_PROCS: usize = 64;
const MAX_DEVICES: usize = 64;
const MAX_PROCESS_OBJECTS: usize = 512;

/// `responsibility_get_pid_responsible_for_pid`：系统私有的函数，运行时用 dlsym 找，找不到就把进程自己当 owner
type ResponsibleFn = unsafe extern "C" fn(pid_t) -> pid_t;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Proc {
    pid: pid_t,
    owner: pid_t,
    /// 用麦克风的进程：它输入用的设备全是又能进又能出的（见 [`uses_microphone`]）
    duplex: bool,
}

fn address(
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        selector,
        scope,
        element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
    }
}

fn global(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    address(selector, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL)
}

/// 一个属性的数据有多少字节（`AudioObjectGetPropertyDataSize`）；读不到是 `None`。
fn data_size(object: AudioObjectID, at: &AudioObjectPropertyAddress) -> Option<u32> {
    let mut size: u32 = 0;
    let status = unsafe { AudioObjectGetPropertyDataSize(object, at, 0, ptr::null(), &mut size) };
    (status == NO_ERR).then_some(size)
}

/// 把一个属性的数据读进 `buffer`（`AudioObjectGetPropertyData`，最多读满它）；返回读到几个，读不到是 `None`。
fn read_into<T: Copy>(
    object: AudioObjectID,
    at: &AudioObjectPropertyAddress,
    buffer: &mut [T],
) -> Option<usize> {
    let mut size = size_of_val(buffer) as u32;
    let data = buffer.as_mut_ptr().cast();
    let status = unsafe { AudioObjectGetPropertyData(object, at, 0, ptr::null(), &mut size, data) };
    (status == NO_ERR).then(|| (size as usize / size_of::<T>()).min(buffer.len()))
}

fn read_u32(object: AudioObjectID, selector: AudioObjectPropertySelector) -> u32 {
    let mut value = [0u32];
    read_into(object, &global(selector), &mut value).map_or(0, |_| value[0])
}

/// 读一个「一串对象编号」的属性（进程对象列表、设备列表），最多 `max` 个。
fn read_objects(selector: AudioObjectPropertySelector, max: usize) -> Vec<AudioObjectID> {
    let at = global(selector);
    let size = match data_size(K_AUDIO_OBJECT_SYSTEM_OBJECT, &at) {
        Some(size) if size != 0 => size,
        _ => return Vec::new(),
    };
    let mut objects = vec![0; size as usize / size_of::<AudioObjectID>()];
    match read_into(K_AUDIO_OBJECT_SYSTEM_OBJECT, &at, &mut objects) {
        Some(count) => objects.truncate(count.min(max)),
        None => objects.clear(),
    }
    objects
}

/// 一个设备在某个方向（输入 / 输出）上有几路声音。
fn stream_count(device: AudioObjectID, scope: AudioObjectPropertyScope) -> u32 {
    let at = address(K_AUDIO_DEVICE_PROPERTY_STREAMS, scope);
    data_size(device, &at).map_or(0, |size| size / size_of::<AudioObjectID>() as u32)
}

fn is_running_somewhere(device: AudioObjectID) -> bool {
    read_u32(device, K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE) != 0
}

/// 默认输出设备此刻有没有人在用（老系统上的退路）。
fn output_device_running() -> bool {
    let at = global(K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE);
    let mut device = [0];
    match read_into(K_AUDIO_OBJECT_SYSTEM_OBJECT, &at, &mut device) {
        Some(_) if device[0] != 0 => is_running_somewhere(device[0]),
        _ => false,
    }
}

/// 有没有哪个麦克风此刻正在被使用（老系统上的退路）：只看只有输入的设备。
fn mic_device_running() -> bool {
    read_objects(K_AUDIO_HARDWARE_PROPERTY_DEVICES, MAX_DEVICES)
        .into_iter()
        .any(|device| {
            stream_count(device, K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT) != 0
                && stream_count(device, K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT) == 0
                && is_running_somewhere(device)
        })
}

/// 一个进程用来输入的设备里有没有麦克风（有输入流的设备）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MicUse {
    /// 没有（比如只是在「听」扬声器）
    None,
    /// 有单独的麦克风（只有输入的设备：内置麦克风、蓝牙耳机的麦克风）
    Microphone,
    /// 只有又能进又能出的设备（USB 耳机、声卡）
    DuplexOnly,
}

/// 这个进程用来输入的设备里有没有麦克风，见 [`MicUse`]。
/// 查不到它用了哪些设备时，退一步看有没有哪个麦克风正在被使用。
fn uses_microphone(process: AudioObjectID) -> MicUse {
    let at = address(
        K_AUDIO_PROCESS_PROPERTY_DEVICES,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
    );
    let mut devices = [0; MAX_DEVICES];
    let count = match data_size(process, &at) {
        Some(size) if size != 0 => {
            let fits = (size as usize / size_of::<AudioObjectID>()).min(MAX_DEVICES);
            read_into(process, &at, &mut devices[..fits])
        }
        _ => None,
    };
    let Some(count) = count else {
        return if mic_device_running() {
            MicUse::Microphone
        } else {
            MicUse::None
        };
    };
    let mut duplex = false;
    for &device in &devices[..count] {
        if device == 0 || stream_count(device, K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT) == 0 {
            continue;
        }
        if stream_count(device, K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT) == 0 {
            return MicUse::Microphone;
        }
        duplex = true;
    }
    if duplex {
        MicUse::DuplexOnly
    } else {
        MicUse::None
    }
}

fn add_proc(list: &mut Vec<Proc>, pid: pid_t, owner: pid_t, duplex: bool) {
    if list.len() < MAX_PROCS {
        list.push(Proc { pid, owner, duplex });
    }
}

/// 正在输出声音的进程、正在用麦克风的进程，各自按进程号排好。系统不支持按进程查询时返回 `None`。
fn running_processes(responsible: Option<ResponsibleFn>) -> Option<(Vec<Proc>, Vec<Proc>)> {
    let list = global(K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST);
    if unsafe { AudioObjectHasProperty(K_AUDIO_OBJECT_SYSTEM_OBJECT, &list) } == 0 {
        return None;
    }
    let mut outputs = Vec::new();
    let mut inputs = Vec::new();
    let objects = read_objects(list.selector, MAX_PROCESS_OBJECTS);
    for object in objects {
        let output = read_u32(object, K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_OUTPUT) != 0;
        let input = if read_u32(object, K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT) != 0 {
            uses_microphone(object)
        } else {
            MicUse::None
        };
        if !output && input == MicUse::None {
            continue;
        }
        let mut pid = [0 as pid_t];
        let at = global(K_AUDIO_PROCESS_PROPERTY_PID);
        if read_into(object, &at, &mut pid).is_none() || pid[0] <= 0 {
            continue;
        }
        let pid = pid[0];
        let mut owner = match responsible {
            Some(responsible_for) => unsafe { responsible_for(pid) },
            None => pid,
        };
        if owner <= 0 {
            owner = pid;
        }
        if output {
            add_proc(&mut outputs, pid, owner, false);
        }
        if input != MicUse::None {
            add_proc(&mut inputs, pid, owner, input == MicUse::DuplexOnly);
        }
    }
    outputs.sort_by_key(|proc| proc.pid);
    inputs.sort_by_key(|proc| proc.pid);
    Some((outputs, inputs))
}

// ───────────── 系统通知：设备一开一关就把主循环叫醒 ─────────────

/// 管道的写入端；还没建好（或者建不了）是 -1。通知在 dispatch 队列的线程上来，所以放成原子量。
static WAKE_WRITE: AtomicI32 = AtomicI32::new(-1);
/// 设备列表变了（插拔耳机、连上 AirPods）：主循环下一圈给新设备补登记通知。一开始算「变了」，好登记第一批。
static DEVICES_CHANGED: AtomicBool = AtomicBool::new(true);

fn wake() {
    let fd = WAKE_WRITE.load(Ordering::SeqCst);
    if fd >= 0 {
        let byte: u8 = 1;
        // 写不进去就是管道满了：主循环反正马上会醒
        unsafe { libc::write(fd, (&raw const byte).cast::<c_void>(), 1) };
    }
}

unsafe extern "C" fn on_running_changed(
    _block: *const ListenerBlock,
    _count: u32,
    _addresses: *const AudioObjectPropertyAddress,
) {
    wake();
}

unsafe extern "C" fn on_devices_changed(
    _block: *const ListenerBlock,
    _count: u32,
    _addresses: *const AudioObjectPropertyAddress,
) {
    DEVICES_CHANGED.store(true, Ordering::SeqCst);
    wake();
}

static ON_RUNNING_CHANGED: ListenerBlock = global_listener_block(on_running_changed);
static ON_DEVICES_CHANGED: ListenerBlock = global_listener_block(on_devices_changed);

/// 通知那一套：叫醒主循环用的管道、收通知的队列、已经登记过的设备。
struct Listening {
    wake_read: c_int,
    queue: DispatchQueue,
    watched: Vec<AudioObjectID>,
}

impl Listening {
    /// 建不了管道就算了（返回 `None`）：那样只按平常的间隔查。
    fn start() -> Option<Listening> {
        let mut fds: [c_int; 2] = [-1, -1];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return None;
        }
        unsafe {
            libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK);
            libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
        }
        WAKE_WRITE.store(fds[1], Ordering::SeqCst);
        let queue =
            unsafe { dispatch_queue_create(c"wr-audio.listeners".as_ptr(), ptr::null_mut()) };
        let devices = global(K_AUDIO_HARDWARE_PROPERTY_DEVICES);
        let system = K_AUDIO_OBJECT_SYSTEM_OBJECT;
        unsafe {
            AudioObjectAddPropertyListenerBlock(system, &devices, queue, &ON_DEVICES_CHANGED)
        };
        Some(Listening {
            wake_read: fds[0],
            queue,
            watched: Vec::new(),
        })
    }

    /// 给现有的每个设备登记「正在被使用」的通知；插拔耳机、连上 AirPods 之后再调一次，把新设备补上。只在主线程里调。
    fn watch_devices(&mut self) {
        let running = global(K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE);
        let listen = |device| unsafe {
            AudioObjectAddPropertyListenerBlock(device, &running, self.queue, &ON_RUNNING_CHANGED)
        };
        let mut next = Vec::new();
        for device in read_objects(K_AUDIO_HARDWARE_PROPERTY_DEVICES, MAX_DEVICES) {
            if self.watched.contains(&device) || listen(device) == NO_ERR {
                next.push(device);
            }
        }
        self.watched = next;
    }
}

// ───────────── 输出 ─────────────

/// 写一个 JSON 字符串（带引号、做好转义）。按字节照搬，不管是不是合法的 UTF-8（和 C 版一样）。
fn push_json_string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    for &byte in text {
        match byte {
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', byte]),
            0..=0x1f => out.extend_from_slice(format!("\\u{byte:04x}").as_bytes()),
            _ => out.push(byte),
        }
    }
    out.push(b'"');
}

/// 进程的可执行文件路径；查不到（进程已经没了、没权限）是空的。
fn pid_path(pid: pid_t) -> Vec<u8> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    if length <= 0 {
        return Vec::new();
    }
    let end = path
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(path.len());
    path[..end].to_vec()
}

fn push_procs(
    out: &mut Vec<u8>,
    key: &str,
    list: &[Proc],
    path_of: &mut impl FnMut(pid_t) -> Vec<u8>,
) {
    out.extend_from_slice(format!("\"{key}\":[").as_bytes());
    for (i, proc) in list.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let head = format!(
            "{comma}{{\"pid\":{},\"owner\":{},\"path\":",
            proc.pid, proc.owner
        );
        out.extend_from_slice(head.as_bytes());
        push_json_string(out, &path_of(proc.pid));
        out.extend_from_slice(b",\"ownerPath\":");
        push_json_string(out, &path_of(proc.owner));
        out.extend_from_slice(if proc.duplex {
            b",\"duplex\":true}"
        } else {
            b"}"
        });
    }
    out.push(b']');
}

/// 按进程查到的结果，一整行（带换行）。`path_of` 查进程的可执行文件路径。
fn process_line(
    outputs: &[Proc],
    inputs: &[Proc],
    mic: bool,
    mut path_of: impl FnMut(pid_t) -> Vec<u8>,
) -> Vec<u8> {
    let mut out = b"{\"event\":\"audio\",\"mode\":\"process\",".to_vec();
    push_procs(&mut out, "procs", outputs, &mut path_of);
    out.push(b',');
    push_procs(&mut out, "mics", inputs, &mut path_of);
    out.extend_from_slice(format!(",\"mic\":{mic}}}\n").as_bytes());
    out
}

/// 老系统上只看设备的结果，一整行（带换行）。
fn device_line(running: bool, mic: bool) -> Vec<u8> {
    format!("{{\"event\":\"audio\",\"mode\":\"device\",\"running\":{running},\"mic\":{mic}}}\n")
        .into_bytes()
}

/// 上一次报出去的情况；还没报过的是 `None`，所以第一次一定会报。
#[derive(Default)]
struct Reported {
    outputs: Option<Vec<Proc>>,
    inputs: Option<Vec<Proc>>,
    running: Option<bool>,
    mic: Option<bool>,
}

impl Reported {
    /// 按进程查的结果和上一次报的不一样：记下来，返回 `true`（该报了）。
    fn process_changed(&mut self, outputs: &[Proc], inputs: &[Proc], mic: bool) -> bool {
        if self.outputs.as_deref() == Some(outputs)
            && self.inputs.as_deref() == Some(inputs)
            && self.mic == Some(mic)
        {
            return false;
        }
        self.outputs = Some(outputs.to_vec());
        self.inputs = Some(inputs.to_vec());
        self.mic = Some(mic);
        true
    }

    /// 只看设备的结果和上一次报的不一样：记下来，返回 `true`（该报了）。
    fn device_changed(&mut self, running: bool, mic: bool) -> bool {
        if self.running == Some(running) && self.mic == Some(mic) {
            return false;
        }
        self.running = Some(running);
        self.mic = Some(mic);
        true
    }
}

/// 一整行一次写出去。主程序那头把管道关了的话会收到 SIGPIPE 直接结束（`main` 里恢复成了默认处理，和 C 版一样）；
/// 别的写错误和 C 版一样不管。
fn emit(line: &[u8]) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(line);
    let _ = stdout.flush();
}

/// 等到下一次该查的时候：到时间了返回 `false`，被系统通知叫醒返回 `true`。
/// 标准输入读到结尾就退出；其它输入一概不管。
fn wait_or_exit(milliseconds: i64, wake_read: Option<c_int>) -> bool {
    unsafe {
        let mut fds: libc::fd_set = std::mem::zeroed();
        libc::FD_ZERO(&mut fds);
        libc::FD_SET(libc::STDIN_FILENO, &mut fds);
        let mut top = libc::STDIN_FILENO;
        if let Some(fd) = wake_read {
            libc::FD_SET(fd, &mut fds);
            top = top.max(fd);
        }
        let mut timeout = libc::timeval {
            tv_sec: milliseconds / 1000,
            tv_usec: ((milliseconds % 1000) * 1000) as libc::suseconds_t,
        };
        if libc::select(
            top + 1,
            &mut fds,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut timeout,
        ) <= 0
        {
            return false;
        }
        let mut buffer = [0u8; 256];
        if libc::FD_ISSET(libc::STDIN_FILENO, &fds)
            && libc::read(libc::STDIN_FILENO, buffer.as_mut_ptr().cast(), buffer.len()) <= 0
        {
            std::process::exit(0);
        }
        if let Some(fd) = wake_read {
            if libc::FD_ISSET(fd, &fds) {
                while libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) > 0 {}
                return true;
            }
        }
        false
    }
}

fn responsible_fn() -> Option<ResponsibleFn> {
    let symbol = unsafe {
        libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_get_pid_responsible_for_pid".as_ptr(),
        )
    };
    if symbol.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute::<*mut c_void, ResponsibleFn>(symbol) })
}

fn main() {
    // Rust 启动时把 SIGPIPE 设成了忽略；改回默认，主程序那头关掉管道时和 C 版一样直接结束
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let responsible = responsible_fn();
    let mut listening = Listening::start();

    let mut reported = Reported::default();
    let mut soon = false;
    loop {
        if let Some(listening) = listening.as_mut() {
            if !listening.queue.is_null() && DEVICES_CHANGED.swap(false, Ordering::SeqCst) {
                listening.watch_devices();
            }
        }

        let mic = mic_device_running();
        if let Some((outputs, inputs)) = running_processes(responsible) {
            if reported.process_changed(&outputs, &inputs, mic) {
                emit(&process_line(&outputs, &inputs, mic, pid_path));
            }
        } else {
            let running = output_device_running();
            if reported.device_changed(running, mic) {
                emit(&device_line(running, mic));
            }
        }

        // 被通知叫醒的：马上查一次（回到循环开头），然后过一小会儿再补查一次；否则按平常的间隔
        let wake_read = listening.as_ref().map(|listening| listening.wake_read);
        soon = wait_or_exit(if soon { SOON_MS } else { POLL_MS }, wake_read);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn json_string_escapes_like_the_c_version() {
        let mut out = Vec::new();
        push_json_string(&mut out, "/A \"b\"\\c\n\t\x01\x1f\x7f/微信.app".as_bytes());
        assert_eq!(
            text(&out),
            "\"/A \\\"b\\\"\\\\c\\u000a\\u0009\\u0001\\u001f\x7f/微信.app\""
        );

        // 不是合法 UTF-8 的字节原样写出去
        let mut out = Vec::new();
        push_json_string(&mut out, &[b'a', 0xff, b'b']);
        assert_eq!(out, b"\"a\xffb\"");

        let mut out = Vec::new();
        push_json_string(&mut out, b"");
        assert_eq!(out, b"\"\"");
    }

    #[test]
    fn process_line_matches_the_protocol() {
        let outputs = [
            Proc {
                pid: 120,
                owner: 99,
                duplex: false,
            },
            Proc {
                pid: 300,
                owner: 300,
                duplex: false,
            },
        ];
        let inputs = [Proc {
            pid: 77,
            owner: 99,
            duplex: true,
        }];
        let path_of = |pid: pid_t| match pid {
            99 => b"/Applications/Safari.app/Contents/MacOS/Safari".to_vec(),
            120 => b"/System/Library/Frameworks/WebKit.framework/Helper \"x\"".to_vec(),
            _ => Vec::new(),
        };
        let line = process_line(&outputs, &inputs, true, path_of);
        assert_eq!(
            text(&line),
            concat!(
                r#"{"event":"audio","mode":"process","procs":["#,
                r#"{"pid":120,"owner":99,"path":"/System/Library/Frameworks/WebKit.framework/Helper \"x\"","#,
                r#""ownerPath":"/Applications/Safari.app/Contents/MacOS/Safari"},"#,
                r#"{"pid":300,"owner":300,"path":"","ownerPath":""}],"#,
                r#""mics":[{"pid":77,"owner":99,"path":"","#,
                r#""ownerPath":"/Applications/Safari.app/Contents/MacOS/Safari","duplex":true}],"#,
                r#""mic":true}"#,
                "\n"
            )
        );

        let idle = process_line(&[], &[], false, |_| Vec::new());
        assert_eq!(
            text(&idle),
            "{\"event\":\"audio\",\"mode\":\"process\",\"procs\":[],\"mics\":[],\"mic\":false}\n"
        );
    }

    #[test]
    fn device_line_matches_the_protocol() {
        assert_eq!(
            text(&device_line(true, false)),
            "{\"event\":\"audio\",\"mode\":\"device\",\"running\":true,\"mic\":false}\n"
        );
        assert_eq!(
            text(&device_line(false, true)),
            "{\"event\":\"audio\",\"mode\":\"device\",\"running\":false,\"mic\":true}\n"
        );
    }

    #[test]
    fn reports_only_on_change() {
        let a = Proc {
            pid: 10,
            owner: 1,
            duplex: false,
        };
        let b = Proc {
            pid: 20,
            owner: 1,
            duplex: false,
        };
        let mut reported = Reported::default();

        // 第一次一定报，哪怕什么都没有
        assert!(reported.process_changed(&[], &[], false));
        assert!(!reported.process_changed(&[], &[], false));

        assert!(reported.process_changed(&[a], &[], false));
        assert!(!reported.process_changed(&[a], &[], false));
        assert!(reported.process_changed(&[a, b], &[], false));
        // owner 变了也算变
        assert!(reported.process_changed(&[a, Proc { owner: 2, ..b }], &[], false));
        // 输出、输入分开比
        assert!(reported.process_changed(&[], &[a], false));
        assert!(!reported.process_changed(&[], &[a], false));
        // duplex 变了也算变
        assert!(reported.process_changed(&[], &[Proc { duplex: true, ..a }], false));
        // 麦克风设备那条线索单独也会触发
        assert!(reported.process_changed(&[], &[Proc { duplex: true, ..a }], true));
        assert!(!reported.process_changed(&[], &[Proc { duplex: true, ..a }], true));

        let mut device = Reported::default();
        assert!(device.device_changed(false, false));
        assert!(!device.device_changed(false, false));
        assert!(device.device_changed(true, false));
        assert!(device.device_changed(true, true));
        assert!(!device.device_changed(true, true));
    }

    #[test]
    fn four_char_codes_match_the_sdk() {
        assert_eq!(K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL, 0x676c_6f62);
        assert_eq!(K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST, 0x7072_7323);
        assert_eq!(size_of::<ListenerBlock>(), 32);
    }
}
