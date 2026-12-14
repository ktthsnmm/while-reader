//! 划词查词要向系统要的几样：别的应用里现在选中了什么（「辅助功能」接口，拿不到的退回模拟一次 ⌘C）、
//! 鼠标在别的应用里做了什么（全局监听）、光标是不是文字光标。
//!
//! 读别的应用里的内容、模拟按键都要用户在「系统设置 → 隐私与安全性 → 辅助功能」里给过权限。

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSCursor, NSEvent, NSEventMask, NSEventType, NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting, NSRunningApplication, NSApplicationActivationOptions, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber, NSString};

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    fn AXUIElementCreateSystemWide() -> *const c_void;
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: *const c_void, attribute: *const c_void, value: *mut *const c_void) -> i32;
    fn AXValueGetValue(value: *const c_void, kind: u32, out: *mut c_void) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceCreate(state: i32) -> *const c_void;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *const c_void;
    fn CGEventSetFlags(event: *const c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *const c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
}

/// 有没有「辅助功能」权限
pub fn trusted() -> bool {
    // 自检用：当作没给权限（只有开发版认）
    if cfg!(debug_assertions) && std::env::var_os("WR_AX_UNTRUSTED").is_some() {
        return false;
    }
    unsafe { AXIsProcessTrusted() != 0 }
}

/// 向系统要权限：没有的话弹系统自己的提示框（里面有「打开系统设置」），应用也会出现在那个列表里
pub fn prompt_trust() -> bool {
    let key = NSString::from_str("AXTrustedCheckOptionPrompt");
    let yes = NSNumber::new_bool(true);
    let options = NSDictionary::<NSString, NSNumber>::from_slices(&[&*key], &[&*yes]);
    unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&options).cast()) != 0 }
}

/// 一个 Copy 规则拿到的系统对象，用完释放
struct Cf(*const c_void);

impl Drop for Cf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

fn attribute(element: &Cf, name: &str) -> Option<Cf> {
    let name = NSString::from_str(name);
    let mut value: *const c_void = ptr::null();
    let error = unsafe { AXUIElementCopyAttributeValue(element.0, Retained::as_ptr(&name).cast(), &mut value) };
    (error == 0 && !value.is_null()).then(|| Cf(value))
}

fn string(element: &Cf, name: &str) -> Option<String> {
    let value = attribute(element, name)?;
    if unsafe { CFGetTypeID(value.0) != CFStringGetTypeID() } {
        return None;
    }
    // CFString 和 NSString 是同一个东西
    let value = unsafe { &*value.0.cast::<NSString>() };
    Some(value.to_string())
}

fn number(element: &Cf, name: &str) -> Option<i64> {
    let value = attribute(element, name)?;
    if unsafe { CFGetTypeID(value.0) != CFNumberGetTypeID() } {
        return None;
    }
    // CFNumber 和 NSNumber 是同一个东西
    Some(unsafe { &*value.0.cast::<NSNumber>() }.longLongValue())
}

#[repr(C)]
#[derive(Default)]
struct CfRange {
    location: isize,
    length: isize,
}

/// 现在有焦点的那个地方读到了什么
pub enum Probe {
    /// 选中的文字；前后文读得到的话带上（整段文字，选区按 UTF-16 的开头和长度）
    Text { selected: String, around: Option<(String, usize, usize)> },
    /// 密码框：什么都不读，也不去复制
    Secure,
    /// 读不到（这个应用不支持，或者没有选中东西）
    Nothing,
}

/// 整段文字太长（整个文档）就不要前后文了，免得每次选字都搬一大块过来
const AROUND_MAX: usize = 200_000;

/// 现在有焦点的那个控件。先问系统；问不到的（macOS 27 上这一问常常直接失败）直接问最前面的应用
fn focused_element() -> Option<Cf> {
    let ask = |element: Cf| {
        unsafe { AXUIElementSetMessagingTimeout(element.0, 0.5) };
        attribute(&element, "AXFocusedUIElement")
    };
    ask(Cf(unsafe { AXUIElementCreateSystemWide() })).or_else(|| {
        let pid = NSWorkspace::sharedWorkspace().frontmostApplication()?.processIdentifier();
        ask(Cf(unsafe { AXUIElementCreateApplication(pid) }))
    })
}

/// 读焦点处选中的文字。会等对方应用回话（最多半秒），别在主线程、core 线程上调
pub fn probe() -> Probe {
    autoreleasepool(|_| {
        let Some(focused) = focused_element() else { return Probe::Nothing };
        unsafe { AXUIElementSetMessagingTimeout(focused.0, 0.5) };
        if string(&focused, "AXSubrole").as_deref() == Some("AXSecureTextField") {
            return Probe::Secure;
        }
        let Some(selected) = string(&focused, "AXSelectedText").filter(|s| !s.trim().is_empty()) else { return Probe::Nothing };
        let around = attribute(&focused, "AXSelectedTextRange").and_then(|value| {
            let mut range = CfRange::default();
            // kAXValueTypeCFRange = 4
            let ok = unsafe { AXValueGetValue(value.0, 4, (&mut range as *mut CfRange).cast()) };
            // 先问有多长：很大的文档不要整个搬过来
            if number(&focused, "AXNumberOfCharacters").is_some_and(|n| n > AROUND_MAX as i64) {
                return None;
            }
            let full = string(&focused, "AXValue")?;
            (ok != 0 && range.location >= 0 && range.length > 0 && full.len() <= AROUND_MAX)
                .then(|| (full, range.location as usize, range.length as usize))
        });
        Probe::Text { selected, around }
    })
}

pub fn frontmost_pid() -> Option<i32> {
    Some(NSWorkspace::sharedWorkspace().frontmostApplication()?.processIdentifier())
}

/// 点小按钮可能把本应用带到了前台，那样 ⌘C 就按给了自己：先切回选字时的那个应用。会等它切过去，只在后台线程上调
pub fn give_back_front(pid: i32) {
    autoreleasepool(|_| {
        let own = std::process::id() as i32;
        if frontmost_pid() != Some(own) || pid == own {
            return;
        }
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
        app.activateWithOptions(NSApplicationActivationOptions::empty());
        let end = Instant::now() + Duration::from_millis(600);
        while frontmost_pid() != Some(pid) && Instant::now() < end {
            thread::sleep(Duration::from_millis(15));
        }
        // 键盘焦点比前台晚一点到
        thread::sleep(Duration::from_millis(60));
    })
}

// ───────────────────────── 模拟 ⌘C ─────────────────────────

const KEY_C: u16 = 8;
const FLAG_COMMAND: u64 = 1 << 20;
/// ⇧ ⌃ ⌥ ⌘
const MODIFIERS: u64 = (1 << 17) | (1 << 18) | (1 << 19) | FLAG_COMMAND;

/// 剪贴板上原来的东西：每一项的每一种格式
type Saved = Vec<Vec<(Retained<NSString>, Retained<NSData>)>>;

fn save(board: &NSPasteboard) -> Saved {
    let Some(items) = board.pasteboardItems() else { return Vec::new() };
    items
        .iter()
        .map(|item| item.types().iter().filter_map(|kind| item.dataForType(&kind).map(|data| (kind.clone(), data))).collect())
        .collect()
}

fn restore(board: &NSPasteboard, saved: Saved) {
    board.clearContents();
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = saved
        .into_iter()
        .map(|kinds| {
            let item = NSPasteboardItem::new();
            for (kind, data) in kinds {
                item.setData_forType(&data, &kind);
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    if !items.is_empty() {
        board.writeObjects(&NSArray::from_retained_slice(&items));
    }
}

fn press_copy() {
    // kCGEventSourceStatePrivate = -1：不带上用户还按着的键；kCGHIDEventTap = 0
    unsafe {
        let source = CGEventSourceCreate(-1);
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(source, KEY_C, down);
            if !event.is_null() {
                CGEventSetFlags(event, FLAG_COMMAND);
                CGEventPost(0, event);
                CFRelease(event);
            }
        }
        if !source.is_null() {
            CFRelease(source);
        }
    }
}

/// 读不到选中文字的应用（不少浏览器、Electron 应用）：替用户按一次 ⌘C，取走文字后把剪贴板原样放回去。
/// 什么都没选中时剪贴板不会变，返回 None。会等一会儿，别在主线程、core 线程上调
pub fn copy_selection() -> Option<String> {
    // 一次只能有一个：连按两下快捷键时，第二个要是把第一个复制出来的字当成「原来的剪贴板」存下，用户的剪贴板就丢了
    static BUSY: Mutex<()> = Mutex::new(());
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    autoreleasepool(|_| {
        // 用快捷键叫起来的时候，手可能还按着 ⌃⌥：等松开再按 ⌘C
        let end = Instant::now() + Duration::from_millis(600);
        while unsafe { CGEventSourceFlagsState(0) } & MODIFIERS != 0 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let board = NSPasteboard::generalPasteboard();
        let saved = save(&board);
        let before = board.changeCount();
        press_copy();
        // 等得宽一些：忙着的应用过一会儿才写剪贴板，放弃得早了它写进去的字就没人放回原样
        let end = Instant::now() + Duration::from_millis(1500);
        while board.changeCount() == before {
            if Instant::now() >= end {
                return None;
            }
            thread::sleep(Duration::from_millis(15));
        }
        // 有的应用分两步写剪贴板
        thread::sleep(Duration::from_millis(30));
        let text = board.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string());
        restore(&board, saved);
        text
    })
}

// ───────────────────────── 鼠标和键盘 ─────────────────────────

/// 别的应用里发生的事
pub enum Input {
    /// 按下了鼠标
    Down,
    /// 像是选了字：拖了一段，或者双击、三击。ibeam：松手时光标是文字光标
    /// browser：最前面是浏览器，而且这一下像是在选字（双击，或者横着拖）——
    /// 谷歌浏览器这类默认不告诉别的应用选中了什么，光标形状也认不准，只能照样冒按钮，点了再复制
    Selected { point: (f64, f64), ibeam: bool, browser: bool },
    /// 滚动、打字
    Moved,
}

/// 现在有没有开着小按钮或查词小窗：没有的话滚动和打字不用往外报
pub static PANELS_OPEN: AtomicBool = AtomicBool::new(false);

/// 拖了这么远才算「拖着选字」
const DRAG_MIN: f64 = 5.0;

fn ibeam_cursor() -> bool {
    #[allow(deprecated)]
    let Some(current) = NSCursor::currentSystemCursor() else { return false };
    let ibeam = NSCursor::IBeamCursor();
    let (a, b) = (current.hotSpot(), ibeam.hotSpot());
    let (x, y) = (current.image().size(), ibeam.image().size());
    a == b && x == y
}

/// 这些浏览器（开头对上就算：Beta、Canary 版的后面还有一截）
const BROWSERS: [&str; 9] = [
    "com.google.Chrome",
    "org.chromium.Chromium",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "company.thebrowser.Browser",
    "org.mozilla.firefox",
    "com.operasoftware.Opera",
    "com.vivaldi.Vivaldi",
    "com.apple.Safari",
];

fn is_browser(bundle: &str) -> bool {
    BROWSERS.iter().any(|b| bundle.starts_with(b))
}

fn browser_frontmost() -> bool {
    NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|app| app.bundleIdentifier()).is_some_and(|id| is_browser(&id.to_string()))
}

/// 开始监听别的应用里的鼠标和键盘（只看不拦；本应用自己窗口里的事件收不到）。整个进程只装一次
pub fn watch(_mtm: MainThreadMarker, send: impl Fn(Input) + 'static) {
    let down = Cell::new((0.0, 0.0));
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
        let event = unsafe { event.as_ref() };
        let kind = event.r#type();
        if kind == NSEventType::LeftMouseDown {
            down.set(crate::mac::cursor_point());
            send(Input::Down);
        } else if kind == NSEventType::LeftMouseUp {
            let point = crate::mac::cursor_point();
            let (from_x, from_y) = down.get();
            let (dx, dy) = (point.0 - from_x, point.1 - from_y);
            let double = event.clickCount() >= 2;
            if dx.hypot(dy) >= DRAG_MIN || double {
                // 竖着拖多半是在拉滚动条
                let browser = (double || dx.abs() >= dy.abs()) && browser_frontmost();
                send(Input::Selected { point, ibeam: ibeam_cursor(), browser });
            }
        } else if PANELS_OPEN.load(Ordering::Relaxed) {
            send(Input::Moved);
        }
    });
    let mask = NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp | NSEventMask::ScrollWheel | NSEventMask::KeyDown;
    let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &handler);
    // 应用活着就一直听着
    std::mem::forget(monitor);
}

#[cfg(test)]
mod tests {
    #[test]
    fn browsers_are_recognized() {
        assert!(super::is_browser("com.google.Chrome.canary"));
        assert!(super::is_browser("com.apple.Safari"));
        assert!(!super::is_browser("com.apple.TextEdit"));
    }
}
