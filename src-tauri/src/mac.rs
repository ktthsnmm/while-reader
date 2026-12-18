//! 直接调 macOS 的地方（Electron 替我们做了、Tauri 没有现成接口的）：
//! 弹幕窗口置顶 / 鼠标穿透 / 不抢焦点、屏幕和光标的位置、空闲时间、锁屏和睡眠的通知、不让屏幕睡着、开机自启。
//!
//! 坐标一律用「左上角为原点、单位是点」的屏幕坐标（和 Electron 的 screen 模块一样）；
//! AppKit 自己用的是左下角为原点，这里负责换算。
//! 带 `MainThreadMarker` 参数的只能在主线程上调；`on_main` 把一段代码送到主线程跑完再拿回结果。

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{mpsc, Mutex};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSPanel, NSResponder, NSScreen, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace, NSWorkspaceDidWakeNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSDictionary, NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNumber, NSObject,
    NSOperationQueue, NSPoint, NSRect, NSSize, NSString,
};
use serde::Serialize;
use tauri::{AppHandle, Runtime, WebviewWindow};

// ───────────────────────── 系统语言 ─────────────────────────

/// 系统设置里的首选语言，按顺序，例如 ["ja-JP", "zh-Hans-CN", "en-US"]
pub fn preferred_languages() -> Vec<String> {
    objc2_foundation::NSLocale::preferredLanguages().iter().map(|s| s.to_string()).collect()
}

// ───────────────────────── 主线程 ─────────────────────────

/// 在主线程上跑 `f`，等它跑完把结果拿回来。只能从别的线程调（主线程上调会自己等自己）。
pub fn on_main<R: Runtime, T: Send + 'static>(
    app: &AppHandle<R>,
    f: impl FnOnce(MainThreadMarker) -> T + Send + 'static,
) -> Option<T> {
    if let Some(mtm) = MainThreadMarker::new() {
        return guarded(mtm, f);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let mtm = MainThreadMarker::new().expect("main thread");
        if let Some(value) = guarded(mtm, f) {
            let _ = tx.send(value);
        }
    })
    .ok()?;
    rx.recv().ok()
}

/// 系统接口抛出的 Objective-C 异常：记下来、这一次的操作作罢，不让整个应用崩掉（Rust 接不住这种异常，会直接退出）
fn guarded<T>(mtm: MainThreadMarker, f: impl FnOnce(MainThreadMarker) -> T) -> Option<T> {
    let mut f = Some(f);
    let mut out = None;
    let result = objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
        if let Some(f) = f.take() {
            out = Some(f(mtm));
        }
    }));
    if let Err(exception) = result {
        match exception {
            Some(exception) => eprintln!("[mac] 系统接口出错：{exception:?}"),
            None => eprintln!("[mac] 系统接口出错"),
        }
    }
    out
}

// ───────────────────────── 屏幕 ─────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// CGDirectDisplayID（和 Electron 的 display.id 一样）
    pub id: u32,
    pub bounds: Rect,
    /// 去掉菜单栏和 Dock 的可用区域
    pub work_area: Rect,
    /// 内建屏幕（MacBook 自己的屏幕，Touch Bar 就在它下面）
    pub internal: bool,
    /// 主显示器（菜单栏所在的那块）
    pub primary: bool,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDisplayIsBuiltin(display: u32) -> u32;
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *const c_void) -> NSPoint;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
}

/// 主显示器的高度：AppKit 坐标（左下角原点）和屏幕坐标（左上角原点）换算要用
fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm)
        .firstObject()
        .map(|s| s.frame().size.height)
        .unwrap_or(0.0)
}

fn to_top_left(rect: NSRect, primary_height: f64) -> Rect {
    Rect {
        x: rect.origin.x,
        y: primary_height - (rect.origin.y + rect.size.height),
        width: rect.size.width,
        height: rect.size.height,
    }
}

fn to_cocoa(rect: Rect, primary_height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.x, primary_height - (rect.y + rect.height)),
        NSSize::new(rect.width, rect.height),
    )
}

/// 所有显示器。第一块是主显示器。
pub fn displays(mtm: MainThreadMarker) -> Vec<Display> {
    let screens = NSScreen::screens(mtm);
    let primary_height = primary_height(mtm);
    let key = NSString::from_str("NSScreenNumber");
    let mut out = Vec::new();
    for (i, screen) in screens.iter().enumerate() {
        let description = screen.deviceDescription();
        let id = description
            .objectForKey(&key)
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .map(|n| n.unsignedIntValue())
            .unwrap_or(0);
        out.push(Display {
            id,
            bounds: to_top_left(screen.frame(), primary_height),
            work_area: to_top_left(screen.visibleFrame(), primary_height),
            internal: unsafe { CGDisplayIsBuiltin(id) } != 0,
            primary: i == 0,
        });
    }
    out
}

/// 光标在哪（屏幕坐标）。哪个线程都能调。
pub fn cursor_point() -> (f64, f64) {
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return (0.0, 0.0);
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        // Electron 的 getCursorScreenPoint 给的是整数
        (point.x.floor(), point.y.floor())
    }
}

/// 多久没碰键盘鼠标了（秒），同 Electron 的 powerMonitor.getSystemIdleTime()。
pub fn idle_seconds() -> f64 {
    // kCGEventSourceStateCombinedSessionState = 0，kCGAnyInputEventType = ~0
    unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) }
}

/// 屏幕锁着没有（同 Electron 的 getSystemIdleState 里的 'locked'）
pub fn screen_locked() -> bool {
    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        // 按 Copy 规则这份字典归我们，Retained 负责释放；CFDictionary 和 NSDictionary 是同一个东西
        let Some(dict) = Retained::<NSDictionary<NSString, AnyObject>>::from_raw(dict.cast()) else { return false };
        dict.objectForKey(&NSString::from_str("CGSSessionScreenIsLocked"))
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .is_some_and(|n| n.boolValue())
    }
}

// ───────────────────────── 窗口 ─────────────────────────

define_class!(
    /// 不会让应用变成活动应用的面板（Electron 的 `type: 'panel'`）。
    /// 弹幕窗口和卡片窗口都是它：这样才能浮在别的应用的全屏空间上面，点卡片上的按钮也不会把焦点从用户正在用的应用那里抢走。
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WRPanel"]
    struct WrPanel;

    impl WrPanel {
        // 无边框的面板默认不能成为键盘窗口；查词小窗里要能打字、选字
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            // 划词的小按钮永远不拿键盘焦点：拿走了的话，接下来替用户按的 ⌘C 就到不了原来的应用
            self.level() != LEVEL_NO_KEY
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

fn ns_window<R: Runtime>(window: &WebviewWindow<R>) -> Option<&NSWindow> {
    let ptr = window.ns_window().ok()?;
    // SAFETY: Tauri 给的就是这个窗口的 NSWindow；窗口活着期间指针有效，只在主线程上用
    unsafe { (ptr as *const NSWindow).as_ref() }
}

/// 窗口叠放的层级（同 Electron 的 setAlwaysOnTop(true, 'screen-saver', relative)）
pub const LEVEL_SCREEN_SAVER: isize = 1000;
/// 这一层的面板点了也不拿键盘焦点（划词的小按钮）
pub const LEVEL_NO_KEY: isize = LEVEL_SCREEN_SAVER + 2;

pub struct FloatOptions {
    pub level: isize,
    /// 鼠标点击穿透（弹幕窗口）
    pub click_through: bool,
    pub shadow: bool,
}

/// 把一个 Tauri 窗口变成浮在最上面、所有桌面空间（包括别的应用的全屏空间）都看得见、不抢焦点的面板。
pub fn make_floating_panel<R: Runtime>(
    _mtm: MainThreadMarker,
    window: &WebviewWindow<R>,
    options: FloatOptions,
) {
    let Some(ns) = ns_window(window) else { return };
    // Tauri（tao）的窗口类是 NSWindow 的子类，比 NSPanel 多 8 个字节自己的状态。换成 NSPanel 子类后那几个字节没人用了，
    // 不会越界（新类比原来小或一样大才换）；objc2 的 set_class 要求两边一样大，所以直接用运行时的 object_setClass
    let old_size = AnyObject::class(ns.as_ref()).instance_size();
    if WrPanel::class().instance_size() > old_size {
        eprintln!("[window] 窗口类比预想的小，没法变成面板");
        return;
    }
    let original = AnyObject::class(ns.as_ref());
    if original == WrPanel::class() {
        return;
    }
    unsafe {
        objc2::ffi::object_setClass(ns as *const NSWindow as *mut AnyObject, WrPanel::class());
    }
    swapped().push((ns as *const NSWindow as usize, original as *const AnyClass as usize));
    ns.setStyleMask(ns.styleMask() | NSWindowStyleMask::NonactivatingPanel);
    // NSPanel 默认在应用失去焦点时藏起来；我们的应用平时就不是活动应用
    ns.setHidesOnDeactivate(false);
    if let Some(panel) = ns.downcast_ref::<NSPanel>() {
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
    }
    // 建好之后才加的 NonactivatingPanel 系统不认（点一下照样把本应用带到前台）：小按钮再直接说一遍。
    // 没公开的方法，先问有没有
    if options.level == LEVEL_NO_KEY && ns.respondsToSelector(objc2::sel!(_setPreventsActivation:)) {
        let _: () = unsafe { objc2::msg_send![ns, _setPreventsActivation: true] };
    }
    ns.setLevel(options.level);
    ns.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    ns.setHasShadow(options.shadow);
    ns.setIgnoresMouseEvents(options.click_through);
}

/// 换过类的窗口和它原来的类（窗口指针 → 类指针）
fn swapped() -> std::sync::MutexGuard<'static, Vec<(usize, usize)>> {
    static SWAPPED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
    SWAPPED.lock().unwrap_or_else(|e| e.into_inner())
}

/// 关掉面板窗口之前调用：把类换回原来的。窗口创建时系统已经在它身上登记了 KVO 观察（换类会把 KVO 的那个类换掉），
/// 不换回来的话窗口释放时系统注销观察会抛异常、整个应用崩掉。
pub fn release_panel<R: Runtime>(_mtm: MainThreadMarker, window: &WebviewWindow<R>) {
    let Some(ns) = ns_window(window) else { return };
    let ptr = ns as *const NSWindow as usize;
    let mut list = swapped();
    let Some(index) = list.iter().position(|(w, _)| *w == ptr) else { return };
    let (_, class) = list.remove(index);
    unsafe {
        objc2::ffi::object_setClass(ns as *const NSWindow as *mut AnyObject, class as *const AnyClass);
    }
}

/// 退出前：所有还开着的面板窗口都把类换回来（理由同上）
pub fn release_all_panels(_mtm: MainThreadMarker) {
    for (window, class) in swapped().drain(..) {
        unsafe {
            objc2::ffi::object_setClass(window as *mut AnyObject, class as *const AnyClass);
        }
    }
}

/// 摆窗口（屏幕坐标）。
pub fn set_frame<R: Runtime>(mtm: MainThreadMarker, window: &WebviewWindow<R>, rect: Rect) {
    if let Some(ns) = ns_window(window) {
        ns.setFrame_display(to_cocoa(rect, primary_height(mtm)), true);
    }
}

/// 窗口现在在哪（屏幕坐标）。
pub fn frame<R: Runtime>(mtm: MainThreadMarker, window: &WebviewWindow<R>) -> Option<Rect> {
    ns_window(window).map(|ns| to_top_left(ns.frame(), primary_height(mtm)))
}

/// 显示但不激活（同 Electron 的 showInactive）。
pub fn show_inactive<R: Runtime>(_mtm: MainThreadMarker, window: &WebviewWindow<R>) {
    if let Some(ns) = ns_window(window) {
        ns.orderFrontRegardless();
    }
}

/// 显示并拿键盘焦点。面板窗口拿焦点不会把整个应用带到前面来
pub fn show_key<R: Runtime>(_mtm: MainThreadMarker, window: &WebviewWindow<R>) {
    if let Some(ns) = ns_window(window) {
        ns.orderFrontRegardless();
        ns.makeKeyWindow();
    }
}

pub fn hide<R: Runtime>(_mtm: MainThreadMarker, window: &WebviewWindow<R>) {
    if let Some(ns) = ns_window(window) {
        ns.orderOut(None);
    }
}

pub fn is_visible<R: Runtime>(_mtm: MainThreadMarker, window: &WebviewWindow<R>) -> bool {
    ns_window(window).is_some_and(|ns| ns.isVisible())
}

// ───────────────────────── 系统通知 ─────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    Lock,
    Unlock,
    Suspend,
    Resume,
    /// 插拔显示器、改分辨率、Dock 位置变化
    Displays,
}

/// 登记锁屏 / 解锁、睡眠 / 唤醒、屏幕变化的通知。观察者一直留着，应用退出才没。
pub fn watch_system(_mtm: MainThreadMarker, send: impl Fn(SystemEvent) + Send + Sync + 'static) {
    let send = std::sync::Arc::new(send);
    let queue = NSOperationQueue::mainQueue();
    let observe = |center: &NSNotificationCenter, name: &NSString, event: SystemEvent| {
        let send = send.clone();
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| send(event));
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, Some(&queue), &block)
        };
        std::mem::forget(observer);
    };

    // 锁屏 / 解锁：Electron 的 powerMonitor 也是听这两个
    let distributed = NSDistributedNotificationCenter::defaultCenter();
    observe(&distributed, &NSString::from_str("com.apple.screenIsLocked"), SystemEvent::Lock);
    observe(&distributed, &NSString::from_str("com.apple.screenIsUnlocked"), SystemEvent::Unlock);

    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    unsafe {
        observe(&workspace, NSWorkspaceWillSleepNotification, SystemEvent::Suspend);
        observe(&workspace, NSWorkspaceDidWakeNotification, SystemEvent::Resume);
        observe(
            &NSNotificationCenter::defaultCenter(),
            NSApplicationDidChangeScreenParametersNotification,
            SystemEvent::Displays,
        );
    }
}

// ───────────────────────── 不让屏幕睡着 ─────────────────────────

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: *const c_void,
        level: u32,
        name: *const c_void,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// 同 Electron 的 powerSaveBlocker.start('prevent-display-sleep')。返回的号交给 `allow_sleep`。
pub fn prevent_display_sleep(reason: &str) -> Option<u32> {
    let kind = NSString::from_str("PreventUserIdleDisplaySleep");
    let name = NSString::from_str(reason);
    let mut id = 0u32;
    // NSString 和 CFString 是同一个东西（toll-free bridged）；kIOPMAssertionLevelOn = 255
    let status = unsafe {
        IOPMAssertionCreateWithName(
            Retained::as_ptr(&kind) as *const c_void,
            255,
            Retained::as_ptr(&name) as *const c_void,
            &mut id,
        )
    };
    (status == 0).then_some(id)
}

pub fn allow_sleep(id: u32) {
    unsafe {
        IOPMAssertionRelease(id);
    }
}

// ───────────────────────── 开机自启 ─────────────────────────

/// 登录时自动打开（macOS 13 起的 SMAppService；更老的系统做不到，返回 false）。
pub fn set_login_item(enabled: bool) -> Result<(), String> {
    if !objc2::available!(macos = 13.0) {
        return Err("需要 macOS 13 或更新的系统".into());
    }
    use objc2_service_management::SMAppService;
    unsafe {
        let service = SMAppService::mainAppService();
        let result = if enabled {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        };
        result.map_err(|err| err.localizedDescription().to_string())
    }
}

pub fn login_item_enabled() -> bool {
    if !objc2::available!(macos = 13.0) {
        return false;
    }
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

// ───────────────────────── 调试 ─────────────────────────

/// 开发版：Objective-C 异常一抛出就把原因和调用栈打出来（Rust 接不住这种异常，应用会直接退出，不打出来就不知道是谁抛的）
#[cfg(debug_assertions)]
pub fn log_objc_exceptions() {
    type Preprocessor = extern "C" fn(*mut AnyObject) -> *mut AnyObject;
    extern "C" {
        fn objc_setExceptionPreprocessor(f: Preprocessor) -> Option<Preprocessor>;
    }
    static PREVIOUS: std::sync::OnceLock<Option<Preprocessor>> = std::sync::OnceLock::new();
    extern "C" fn log(exception: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            if let Some(e) = exception.as_ref() {
                let description: Retained<NSString> = objc2::msg_send![e, description];
                let stack: Retained<objc2_foundation::NSArray<NSString>> =
                    objc2::msg_send![objc2::class!(NSThread), callStackSymbols];
                eprintln!("[objc 异常] {description}");
                for line in stack.iter().take(30) {
                    eprintln!("    {line}");
                }
            }
        }
        match PREVIOUS.get().copied().flatten() {
            Some(previous) => previous(exception),
            None => exception,
        }
    }
    let previous = unsafe { objc_setExceptionPreprocessor(log) };
    let _ = PREVIOUS.set(previous);
}

/// 自检隐身用（见 dev::invisible）：本应用的所有窗口全透明、鼠标穿透
pub fn make_windows_invisible(mtm: MainThreadMarker) {
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    for win in app.windows().iter() {
        if win.alphaValue() > 0.0 {
            win.setAlphaValue(0.0);
        }
        if !win.ignoresMouseEvents() {
            win.setIgnoresMouseEvents(true);
        }
    }
}
