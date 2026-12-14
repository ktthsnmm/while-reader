//! wr-touchbar：While Reader 的 Touch Bar 弹幕小助手。由 `native/touchbar/wr-touchbar.m` 移植过来，行为完全照搬。
//!
//! Electron 自带的 TouchBar 接口只在自己的窗口是当前窗口时才显示，而弹幕要在用户用着别的应用时出现。
//! 所以这里用一个独立的小进程，通过「系统级 Touch Bar」接口把一条滚动的文字盖在 Touch Bar 的应用区上
//! （presentSystemModalTouchBar，AppKit 的私有接口，MTMR、Pock 这类 Touch Bar 工具用的都是它）；
//! 右边的控制条（亮度、音量）不动。没有弹幕在飘的时候就把 Touch Bar 还给当前应用。
//!
//! 放在独立进程里而不是做成应用的一部分：私有接口万一在某个系统版本上出问题，
//! 崩的只是这个小进程，主程序和屏幕上的弹幕不受影响。
//!
//! 和主进程之间用标准输入 / 输出传 JSON，一行一条。
//!   主进程 → 这里：
//!     {"cmd":"show","id":"…","speed":70,"reveal":false,
//!      "main":[{"text":"生じる","style":"front","color":"#6fd39a","lang":"ja"},{"text":"しょうじる","style":"reading","lang":"ja"}],
//!      "rest":[{"text":"产生","style":"back"},{"text":"カビが生じる。","style":"example","lang":"ja"}]}
//!     {"cmd":"clear"}   把正在飘的都拿掉，Touch Bar 还给当前应用
//!     {"cmd":"resume","id":"…"}   被光标停住的这一条接着飘（它的详情卡片收起来了）
//!     {"cmd":"quit"}    收拾干净后退出（标准输入被关掉时也一样，所以主进程崩了这里也不会留在 Touch Bar 上）
//!   这里 → 主进程：
//!     {"event":"ready"}
//!     {"event":"shown","id":"…","width":412,"lane":621,"enterMs":6514,"totalMs":14757}   开始飘了
//!     {"event":"part","id":"…","part":"word"}      单词完全滚进来了（自动朗读等的就是这个时刻）
//!     {"event":"part","id":"…","part":"back"}      释义完全滚进来了
//!     {"event":"part","id":"…","part":"example"}   例句完全滚进来了（太长的话：占满了轨道）
//!     {"event":"busy","id":"…"}     上一条还没完全进场（或者有人正在操作 Touch Bar），这条没飘
//!     {"event":"done","id":"…"}     飘完了
//!     {"event":"tap","id":"…"}      用户在 Touch Bar 上点了这一条
//!     {"event":"hover","id":"…","screenX":640}   TouchBarCursor 的光标停到了这一条上，它停住了（screenX：屏幕上正对着它的横坐标）
//!     {"event":"unhover","id":"…"}  光标离开了这一条（它还停着，等 resume）
//!     {"event":"resumed","id":"…","totalMs":5200}   接着飘了，再过这么久飘完
//!     {"event":"closed"}            用户点了左边的 ×（或者 Touch Bar 被别的东西占了、有人开始操作 Touch Bar）
//!     {"event":"error","message":"…"} / {"event":"unsupported","reason":"…"}
//!
//! 环境变量 `WR_TOUCHBAR_DEBUG` 有值时，轨道每次变化都多报一条 `{"event":"debug",…}`。

#[cfg(target_os = "macos")]
mod controller;
#[cfg(target_os = "macos")]
mod emit;
#[cfg(target_os = "macos")]
mod item;
#[cfg(target_os = "macos")]
mod lane;
#[cfg(target_os = "macos")]
mod text;

#[cfg(not(target_os = "macos"))]
fn main() {
    // 别的系统上没有 Touch Bar：和老系统上缺私有接口时一样回话
    println!(r#"{{"event":"unsupported","reason":"Touch Bar is only available on macOS"}}"#);
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
fn main() {
    macos::main()
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::OnceCell;
    use std::ffi::c_void;
    use std::io::BufRead;

    use dispatch2::{DispatchObject, DispatchQueue, DispatchSource, DispatchTime, MainThreadBound};
    use objc2::rc::Retained;
    use objc2::runtime::Sel;
    use objc2::{msg_send, sel, ClassType, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSTouchBar, NSTouchBarItem};
    use objc2_foundation::{NSData, NSDictionary, NSJSONReadingOptions, NSJSONSerialization};

    use crate::controller::Controller;
    use crate::emit::{emit, J};

    thread_local! {
        /// 唯一的那个控制器。只在主线程上用：主队列上的回调（读到的命令、信号）从这里拿。
        static CONTROLLER: OnceCell<Retained<Controller>> = const { OnceCell::new() };
    }

    /// 在主线程上拿到控制器来用（还没建好的话什么也不做）。
    fn with_controller(f: impl FnOnce(&Controller)) {
        CONTROLLER.with(|cell| {
            if let Some(controller) = cell.get() {
                f(controller)
            }
        })
    }

    /// 过 `delay` 秒在主队列上执行（`dispatch_after(…, dispatch_get_main_queue(), …)`）。
    /// 回调里可以随便捕获只能在主线程用的东西：排的是主队列，执行时一定在主线程上。
    pub(crate) fn after(delay: f64, work: impl FnOnce() + 'static) {
        let mtm = MainThreadMarker::new().expect("timers are scheduled from the main thread");
        let work = MainThreadBound::new(work, mtm);
        let when = DispatchTime::NOW.time((delay * 1e9) as i64);
        let _ = DispatchQueue::main().after(when, move || {
            let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
            (work.into_inner(mtm))()
        });
    }

    /// 类方法 `+[cls respondsToSelector:]`：私有接口在这个系统版本上还在不在。
    fn class_responds(cls: &objc2::runtime::AnyClass, selector: Sel) -> bool {
        unsafe { msg_send![cls, respondsToSelector: selector] }
    }

    /// 主进程要求退出、或者被系统结束时（SIGTERM / SIGINT / SIGHUP），先把 Touch Bar 还回去。
    extern "C" fn on_signal(_context: *mut c_void) {
        with_controller(|controller| controller.quit());
    }

    /// 一行命令（已经去掉换行）：解析成 JSON 对象后交给控制器。坏的、不是对象的直接丢掉。
    fn handle_line(line: &[u8]) {
        if line.is_empty() {
            return;
        }
        let data = NSData::with_bytes(line);
        let Ok(message) =
            NSJSONSerialization::JSONObjectWithData_options_error(&data, NSJSONReadingOptions(0))
        else {
            return;
        };
        let Ok(message) = message.downcast::<NSDictionary>() else {
            return;
        };
        with_controller(|controller| controller.handle(&message));
    }

    pub fn main() {
        let available = class_responds(
            NSTouchBar::class(),
            sel!(presentSystemModalTouchBar:systemTrayItemIdentifier:),
        ) && class_responds(NSTouchBar::class(), sel!(dismissSystemModalTouchBar:))
            && class_responds(NSTouchBarItem::class(), sel!(addSystemTrayItem:))
            && class_responds(NSTouchBarItem::class(), sel!(removeSystemTrayItem:));
        if !available {
            emit(&[
                ("event", J::Str("unsupported")),
                (
                    "reason",
                    J::Str("system modal Touch Bar API is not available on this macOS version"),
                ),
            ]);
            std::process::exit(2);
        }

        let mtm = MainThreadMarker::new().expect("must start on the main thread");
        let debug = std::env::var_os("WR_TOUCHBAR_DEBUG").is_some();
        let app = NSApplication::sharedApplication(mtm);
        // 不出现在程序坞和切换器里，也永远不抢焦点
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let controller = Controller::new(mtm, debug);
        CONTROLLER.with(|cell| {
            let _ = cell.set(controller);
        });

        // 主进程要求退出、或者被系统结束时，先把 Touch Bar 还回去
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe {
                libc::signal(signal, libc::SIG_IGN);
                let source = DispatchSource::new(
                    &raw const dispatch2::_dispatch_source_type_signal as *mut _,
                    signal as usize,
                    0,
                    Some(DispatchQueue::main()),
                );
                source.set_event_handler_f(on_signal);
                source.resume();
                // 这几个信号源要一直活着
                std::mem::forget(source);
            }
        }

        // 标准输入：一行一条 JSON。读到结尾（主进程没了）就退出。
        // 在另一个线程上读，每读到一整行就交给主队列；读到结尾时没有换行的半行不算。
        std::thread::spawn(|| {
            let mut input = std::io::stdin().lock();
            let mut line = Vec::new();
            loop {
                line.clear();
                match input.read_until(b'\n', &mut line) {
                    Ok(_) if line.last() == Some(&b'\n') => {
                        line.pop();
                        let message = std::mem::take(&mut line);
                        DispatchQueue::main().exec_async(move || handle_line(&message));
                    }
                    // 读到结尾，或者读出错（等于主进程没了）
                    _ => break,
                }
            }
            DispatchQueue::main().exec_async(|| with_controller(|controller| controller.quit()));
        });

        DispatchQueue::main().exec_async(|| emit(&[("event", J::Str("ready"))]));
        app.run();
    }
}

#[cfg(target_os = "macos")]
pub(crate) use macos::after;
