//! 控制器：显示 / 收回系统级 Touch Bar，排弹幕、算时间、回话，听 TouchBarCursor 的广播。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::rc::{Rc, Weak};

use objc2::exception::catch;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSButton, NSCustomTouchBarItem, NSTouchBar, NSTouchBarDelegate, NSTouchBarItem,
};
use objc2_core_foundation::{CFTimeInterval, CGFloat, CGPoint};
use objc2_foundation::{
    ns_string, NSArray, NSCopying, NSDictionary, NSDistributedNotificationCenter, NSException,
    NSKeyValueObservingOptions, NSNotification, NSNotificationSuspensionBehavior, NSNumber,
    NSObject, NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSPoint, NSString,
};
use objc2_quartz_core::{
    kCAMediaTimingFunctionLinear, CABasicAnimation, CACurrentMediaTime, CAKeyframeAnimation,
    CAMediaTiming, CAMediaTimingFunction, CATransaction,
};

use crate::after;
use crate::emit::{emit, J};
use crate::item::Item;
use crate::lane::LaneView;

// ───────────────────────── 常量 ─────────────────────────

const TRAY_IDENTIFIER: &str = "com.whilereader.touchbar.tray";
const LANE_IDENTIFIER: &str = "com.whilereader.touchbar.lane";

pub const LANE_HEIGHT: CGFloat = 30.0;
/// 两条弹幕之间至少隔这么远
const ITEM_GAP: CGFloat = 44.0;
/// 一条弹幕里「单词 + 读音」和「释义 + 例句」之间的空隙
pub const PART_GAP: CGFloat = 14.0;
/// 最后一条飘完后隔这么久把 Touch Bar 还给当前应用
const IDLE_DISMISS: CFTimeInterval = 0.35;
/// 请求显示之后这么久 Touch Bar 还没摆好，就放弃这一条
const PRESENT_TIMEOUT: CFTimeInterval = 2.0;
/// 轨道的尺寸这么久没再变，才算排好了
const SETTLE_DELAY: CFTimeInterval = 0.06;
pub const MIN_SPEED: CGFloat = 10.0;
pub const MAX_SPEED: CGFloat = 600.0;

// TouchBarCursor（用鼠标操作 Touch Bar 的小工具）在有人操作 Touch Bar 时广播 "1"、操作完广播 "0"；操作期间每隔几秒
// 重复一次 "1"。这么久没再收到 "1" 就当操作已经结束（免得它没来得及说 "0" 就退出了，弹幕从此不飘）。
const OPERATING_NOTIFICATION: &str = "local.touchbarcursor.operating";
const HOLD_EXPIRY: CFTimeInterval = 15.0;
// 它的光标在 Touch Bar 上时，还广播光标在哪："bar 上的横坐标 屏幕上正对着的横坐标"，离开 Touch Bar 时是 "-1"。
// 光标停到某一条弹幕上，这一条就停住、主进程在屏幕上显示它的详情卡片；这里回一声 "1"（不在弹幕上了回 "0"），
// TouchBarCursor 据此先不把 Touch Bar 换成别的东西。
const POINTER_NOTIFICATION: &str = "local.touchbarcursor.pointer";
const HOLD_NOTIFICATION: &str = "local.touchbarcursor.hold";
/// 光标离弹幕这么近也算停在上面
const HOVER_PAD: CGFloat = 12.0;
/// 停住的弹幕最多停这么久（主进程一直没说接着飘的话）
const PAUSED_MAX: CFTimeInterval = 60.0;

// ───────────────────────── 私有接口 ─────────────────────────
//
// + [NSTouchBarItem addSystemTrayItem:] / removeSystemTrayItem:
// + [NSTouchBar presentSystemModalTouchBar:systemTrayItemIdentifier:] / dismissSystemModalTouchBar:
// 头文件里没有，直接按选择子发消息。启动时已经确认过它们都在（见 main）。

/// 私有接口抛出的 Objective-C 异常的说明（没有说明就是 None）。
fn exception_reason(exception: Option<Retained<objc2::exception::Exception>>) -> Option<String> {
    let exception = NSException::from_exception(exception?).ok()?;
    Some(exception.reason()?.to_string())
}

fn present_system_modal(bar: &NSTouchBar, identifier: &NSString) -> Result<(), Option<String>> {
    catch(AssertUnwindSafe(|| unsafe {
        let _: () = msg_send![NSTouchBar::class(), presentSystemModalTouchBar: bar, systemTrayItemIdentifier: identifier];
    }))
    .map_err(exception_reason)
}

fn dismiss_system_modal(bar: &NSTouchBar) -> Result<(), Option<String>> {
    catch(AssertUnwindSafe(|| unsafe {
        let _: () = msg_send![NSTouchBar::class(), dismissSystemModalTouchBar: bar];
    }))
    .map_err(exception_reason)
}

// ───────────────────────── 控制器 ─────────────────────────

pub struct ControllerIvars {
    debug: bool,
    bar: Retained<NSTouchBar>,
    tray_item: Retained<NSCustomTouchBarItem>,
    lane: Retained<LaneView>,
    /// 正在飘的，按进场先后
    items: RefCell<Vec<Rc<Item>>>,
    /// 已经请求显示、在等 Touch Bar 摆好的那一条
    waiting: RefCell<Option<Rc<Item>>>,
    /// 我们请求过显示、还没收回
    presented: Cell<bool>,
    /// 这次显示以来 Touch Bar 上确实出现过我们的内容
    was_visible: Cell<bool>,
    /// 每次清空就加一：之前排好的定时回调据此作废
    generation: Cell<usize>,
    /// 这次显示以来轨道的尺寸已经排好、不再变了
    lane_stable: Cell<bool>,
    /// 每次轨道尺寸变化就加一：等它稳定下来的定时回调据此判断自己是不是最新的
    settle_token: Cell<usize>,
    /// 有人正在操作 Touch Bar：这期间不飘，免得盖住要点的东西
    held_back: Cell<bool>,
    /// 每收到一次操作状态就加一：让位到期的定时回调据此判断自己是不是最新的
    hold_token: Cell<usize>,
    /// TouchBarCursor 的光标在 Touch Bar 上，以及它正停在哪一条上
    pointer_on_bar: Cell<bool>,
    hovered: RefCell<Weak<Item>>,
    /// 上次回给 TouchBarCursor 的是 "1" 还是 "0"
    posted_hold: Cell<Option<bool>>,
    last_tap: Cell<CFTimeInterval>,
}

define_class!(
    // SAFETY: NSObject 可以子类化；这个类没有实现 Drop。
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WRController"]
    #[ivars = ControllerIvars]
    pub struct Controller;

    impl Controller {
        // 观察 bar 的 visible（KVO）
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary>,
            _context: *mut c_void,
        ) {
            self.visibility_changed();
        }

        #[unsafe(method(operatingChanged:))]
        fn operating_changed_(&self, note: &NSNotification) {
            self.operating_changed(note);
        }

        #[unsafe(method(pointerMoved:))]
        fn pointer_moved_(&self, note: &NSNotification) {
            self.pointer_moved(note);
        }
    }

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSTouchBarDelegate for Controller {
        #[unsafe(method_id(touchBar:makeItemForIdentifier:))]
        fn touch_bar_make_item(&self, _touch_bar: &NSTouchBar, identifier: &NSString) -> Option<Retained<NSTouchBarItem>> {
            // （这个宏里不能提前 return：只按条件给出结果）
            identifier.isEqualToString(&NSString::from_str(LANE_IDENTIFIER)).then(|| {
                let item = NSCustomTouchBarItem::initWithIdentifier(NSCustomTouchBarItem::alloc(self.mtm()), identifier);
                item.setView(&self.ivars().lane);
                Retained::into_super(item)
            })
        }
    }
);

impl Controller {
    pub fn new(mtm: MainThreadMarker, debug: bool) -> Retained<Self> {
        let lane = LaneView::new(mtm);

        // 系统级 Touch Bar 必须挂在一个「控制条项」名下。这个项我们并不显示在控制条里。
        let tray_identifier = NSString::from_str(TRAY_IDENTIFIER);
        let tray_item = NSCustomTouchBarItem::initWithIdentifier(
            NSCustomTouchBarItem::alloc(mtm),
            &tray_identifier,
        );
        let button =
            unsafe { NSButton::buttonWithTitle_target_action(ns_string!("词"), None, None, mtm) };
        tray_item.setView(&button);
        let _: () = unsafe { msg_send![NSTouchBarItem::class(), addSystemTrayItem: &*tray_item] };

        let bar = NSTouchBar::new(mtm);
        bar.setDefaultItemIdentifiers(&NSArray::from_retained_slice(&[NSString::from_str(
            LANE_IDENTIFIER,
        )]));

        let this = Self::alloc(mtm).set_ivars(ControllerIvars {
            debug,
            bar,
            tray_item,
            lane,
            items: RefCell::new(Vec::new()),
            waiting: RefCell::new(None),
            presented: Cell::new(false),
            was_visible: Cell::new(false),
            generation: Cell::new(0),
            lane_stable: Cell::new(false),
            settle_token: Cell::new(0),
            held_back: Cell::new(false),
            hold_token: Cell::new(0),
            pointer_on_bar: Cell::new(false),
            hovered: RefCell::new(Weak::new()),
            posted_hold: Cell::new(None),
            last_tap: Cell::new(0.0),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let ivars = this.ivars();
        ivars.lane.set_controller(&this);
        ivars
            .bar
            .setDelegate(Some(ProtocolObject::from_ref(&*this)));
        unsafe {
            ivars.bar.addObserver_forKeyPath_options_context(
                &this,
                ns_string!("visible"),
                NSKeyValueObservingOptions(0),
                std::ptr::null_mut(),
            );
        }

        // 这个进程从来不是当前应用，默认情况下系统会把广播攒着不送：要求立刻送到
        let center = NSDistributedNotificationCenter::defaultCenter();
        unsafe {
            center.addObserver_selector_name_object_suspensionBehavior(
                &this,
                sel!(operatingChanged:),
                Some(&NSString::from_str(OPERATING_NOTIFICATION)),
                None,
                NSNotificationSuspensionBehavior::DeliverImmediately,
            );
            center.addObserver_selector_name_object_suspensionBehavior(
                &this,
                sel!(pointerMoved:),
                Some(&NSString::from_str(POINTER_NOTIFICATION)),
                None,
                NSNotificationSuspensionBehavior::DeliverImmediately,
            );
        }
        this
    }

    // ───── 小工具 ─────

    fn retained(&self) -> Retained<Self> {
        Message::retain(self)
    }

    fn items(&self) -> Vec<Rc<Item>> {
        self.ivars().items.borrow().clone()
    }

    fn has_items(&self) -> bool {
        !self.ivars().items.borrow().is_empty()
    }

    fn contains(&self, item: &Rc<Item>) -> bool {
        self.ivars()
            .items
            .borrow()
            .iter()
            .any(|other| Rc::ptr_eq(other, item))
    }

    fn remove(&self, item: &Rc<Item>) {
        self.ivars()
            .items
            .borrow_mut()
            .retain(|other| !Rc::ptr_eq(other, item));
    }

    fn is_waiting(&self) -> bool {
        self.ivars().waiting.borrow().is_some()
    }

    fn hovered(&self) -> Option<Rc<Item>> {
        self.ivars().hovered.borrow().upgrade()
    }

    fn is_hovered(&self, item: &Rc<Item>) -> bool {
        self.hovered()
            .is_some_and(|hovered| Rc::ptr_eq(&hovered, item))
    }

    fn set_hovered(&self, item: Option<&Rc<Item>>) {
        *self.ivars().hovered.borrow_mut() = item.map_or_else(Weak::new, Rc::downgrade);
    }

    fn lane_width(&self) -> CGFloat {
        self.ivars().lane.bounds().size.width
    }

    // ───── 显示 / 收回 ─────

    /// Touch Bar 上已经是我们的内容，轨道也排好了尺寸。
    fn lane_is_usable(&self) -> bool {
        let ivars = self.ivars();
        ivars.presented.get()
            && ivars.bar.isVisible()
            && ivars.lane.window().is_some()
            && self.lane_width() > 1.0
    }

    fn present(&self) {
        let ivars = self.ivars();
        if ivars.presented.get() {
            return;
        }
        ivars.presented.set(true);
        ivars.was_visible.set(false);
        ivars.lane_stable.set(false);
        if let Err(reason) = present_system_modal(&ivars.bar, &NSString::from_str(TRAY_IDENTIFIER))
        {
            ivars.presented.set(false);
            let message = reason.unwrap_or_else(|| "present failed".into());
            emit(&[("event", J::Str("error")), ("message", J::Str(&message))]);
        }
    }

    fn dismiss(&self) {
        let ivars = self.ivars();
        if !ivars.presented.get() {
            return;
        }
        ivars.presented.set(false);
        ivars.was_visible.set(false);
        ivars.lane_stable.set(false);
        if let Err(reason) = dismiss_system_modal(&ivars.bar) {
            let message = reason.unwrap_or_else(|| "dismiss failed".into());
            emit(&[("event", J::Str("error")), ("message", J::Str(&message))]);
        }
    }

    /// bar 的 visible 变了。
    fn visibility_changed(&self) {
        let ivars = self.ivars();
        if ivars.bar.isVisible() {
            ivars.was_visible.set(true);
            self.lane_changed();
            return;
        }
        // 我们没收回、它却不见了：用户点了左边的 ×，或者 Touch Bar 被别的东西占了
        if ivars.presented.get() && ivars.was_visible.get() {
            self.remove_all_items();
            ivars.presented.set(false);
            ivars.was_visible.set(false);
            ivars.lane_stable.set(false);
            // 被别的东西盖住时它其实还在 Touch Bar 上（只是在下面）：真正收回，免得上面的东西走了以后露出一条空的
            let _ = dismiss_system_modal(&ivars.bar);
            emit(&[("event", J::Str("closed"))]);
        }
    }

    // ───── 弹幕 ─────

    fn show(&self, message: &NSDictionary) {
        let Some(item) = Item::from_message(message) else {
            return;
        };
        let item = Rc::new(item);
        let ivars = self.ivars();

        // 有人在操作 Touch Bar，或者有一条被光标停住了（新来的会从它身上穿过去）：这一条先不飘，主进程过一会儿再试
        if ivars.held_back.get() || self.items().iter().any(|item| item.paused.get()) {
            emit(&[
                ("event", J::Str("busy")),
                ("id", J::NsStr(&item.identifier)),
            ]);
            return;
        }

        // 只有一条轨道：上一条完全进场、并且留出空隙之后，下一条才能出发
        let last = self.items().last().cloned();
        let tail_still_entering = last.is_some_and(|last| {
            last.left_at(CACurrentMediaTime()) + last.width + ITEM_GAP > last.lane_width.get()
        });
        if self.is_waiting() || tail_still_entering {
            emit(&[
                ("event", J::Str("busy")),
                ("id", J::NsStr(&item.identifier)),
            ]);
            return;
        }

        if self.lane_is_usable() && ivars.lane_stable.get() {
            self.start(item);
            return;
        }
        // Touch Bar 还没摆好：先请求显示，摆好了（lane_changed）再出发
        *ivars.waiting.borrow_mut() = Some(item.clone());
        self.present();
        self.lane_changed();
        let generation = ivars.generation.get();
        let this = self.retained();
        after(PRESENT_TIMEOUT, move || {
            let ivars = this.ivars();
            let still_waiting = ivars
                .waiting
                .borrow()
                .as_ref()
                .is_some_and(|waiting| Rc::ptr_eq(waiting, &item));
            if generation != ivars.generation.get() || !still_waiting {
                return;
            }
            *ivars.waiting.borrow_mut() = None;
            emit(&[
                ("event", J::Str("error")),
                ("message", J::Str("Touch Bar did not come up")),
                ("id", J::NsStr(&item.identifier)),
            ]);
            this.dismiss_if_idle();
        });
    }

    /// 轨道的状态变了：进了 Touch Bar、换了尺寸、Touch Bar 上开始显示我们的内容。
    ///
    /// 轨道刚被放进 Touch Bar 时还是旧尺寸，要再过一两轮布局才是最终宽度（占满应用区）。没等排好就出发的话，
    /// 弹幕会从轨道中间冒出来，而不是从右边缘进场。所以等尺寸有一小会儿没再变了才出发。
    pub fn lane_changed(&self) {
        let ivars = self.ivars();
        if ivars.debug {
            emit(&[
                ("event", J::Str("debug")),
                ("visible", J::Bool(ivars.bar.isVisible())),
                // 原来写的是 @(window != nil)，那是个 int：写出来是 0 / 1，不是 true / false
                (
                    "hasWindow",
                    J::Num(if ivars.lane.window().is_some() {
                        1.0
                    } else {
                        0.0
                    }),
                ),
                ("laneWidth", J::Num(self.lane_width())),
                ("stable", J::Bool(ivars.lane_stable.get())),
            ]);
        }
        if !self.lane_is_usable() {
            return;
        }
        if ivars.lane_stable.get() {
            self.start_waiting();
            return;
        }
        let token = ivars.settle_token.get() + 1;
        ivars.settle_token.set(token);
        let this = self.retained();
        after(SETTLE_DELAY, move || {
            if token != this.ivars().settle_token.get() || !this.lane_is_usable() {
                return;
            }
            this.ivars().lane_stable.set(true);
            this.start_waiting();
        });
    }

    fn start_waiting(&self) {
        let item = self.ivars().waiting.borrow_mut().take();
        if let Some(item) = item {
            self.start(item);
        }
    }

    fn start(&self, item: Rc<Item>) {
        let lane_width = self.lane_width();
        let total = (lane_width + item.width) / item.speed;
        item.lane_width.set(lane_width);
        item.started_at.set(CACurrentMediaTime());

        // 图层的最终位置是左边界之外；动画负责把它从右边界匀速送过去
        item.layer.setPosition(CGPoint::new(-item.width, 0.0));
        if let Some(root) = self.ivars().lane.layer() {
            root.addSublayer(&item.layer);
        }
        item.layer.addAnimation_forKey(
            &slide(lane_width, -item.width, total),
            Some(ns_string!("move")),
        );

        if let (true, Some(rest_layer)) = (item.reveal, &item.rest_layer) {
            // 先只露正面，飘到大约三分之一处再把背面和例句淡入：给自己一点回想的时间
            let fade = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
            let values = [0.0, 0.0, 1.0, 1.0].map(NSNumber::new_f64);
            let values: Vec<&AnyObject> = values.iter().map(|value| value.as_ref()).collect();
            unsafe {
                fade.setValues(Some(&NSArray::from_slice(&values)));
            }
            fade.setKeyTimes(Some(&numbers(&[0.0, 0.34, 0.42, 1.0])));
            fade.setDuration(total);
            rest_layer.addAnimation_forKey(&fade, Some(ns_string!("reveal")));
        }

        self.ivars().items.borrow_mut().push(item.clone());
        emit(&[
            ("event", J::Str("shown")),
            ("id", J::NsStr(&item.identifier)),
            ("width", J::Num(item.width.round())),
            ("lane", J::Num(lane_width.round())),
            // 过这么久这一条才完全进场并留出空隙，下一条才飘得出来
            (
                "enterMs",
                J::Num(((item.width + ITEM_GAP) / item.speed * 1000.0).round()),
            ),
            ("totalMs", J::Num((total * 1000.0).round())),
        ]);

        // 自动朗读要等看得见了再读：单词、释义、例句各自完全滚进来时（太长的话，占满轨道时）各报一次
        let visible_cap = lane_width * 0.9;
        self.announce("word", &item, item.word_end.min(visible_cap) / item.speed);
        // 「稍后揭晓」时释义和例句要等露出来之后才算出现
        let reveal_at = if item.reveal { total * 0.42 } else { 0.0 };
        if item.back_width > 0.0 {
            let delay =
                reveal_at.max((item.back_start + item.back_width.min(visible_cap)) / item.speed);
            self.announce("back", &item, delay);
        }
        if item.example_width > 0.0 {
            let delay = reveal_at
                .max((item.example_start + item.example_width.min(visible_cap)) / item.speed);
            self.announce("example", &item, delay);
        }

        self.finish(item, total);
    }

    /// 过这么久这一条就飘完了（中途被停住的话这次不算，接着飘时重新排）。
    fn finish(&self, item: Rc<Item>, delay: CFTimeInterval) {
        let generation = self.ivars().generation.get();
        let token = item.life_token.get();
        let this = self.retained();
        after(delay, move || {
            if generation != this.ivars().generation.get() || token != item.life_token.get() {
                return;
            }
            item.layer.removeFromSuperlayer();
            this.remove(&item);
            emit(&[
                ("event", J::Str("done")),
                ("id", J::NsStr(&item.identifier)),
            ]);
            this.dismiss_if_idle();
        });
    }

    /// 停在原地。还没揭晓的背面和例句也一并露出来：都停下来看了。
    fn pause(&self, item: &Rc<Item>) {
        if item.paused.get() {
            return;
        }
        let left = item.left_at(CACurrentMediaTime());
        item.paused.set(true);
        item.paused_left.set(left);
        item.life_token.set(item.life_token.get() + 1);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        item.layer.setPosition(CGPoint::new(left, 0.0));
        item.layer.removeAnimationForKey(ns_string!("move"));
        if let Some(rest_layer) = &item.rest_layer {
            rest_layer.removeAnimationForKey(ns_string!("reveal"));
            rest_layer.setOpacity(1.0);
        }
        CATransaction::commit();
        let token = item.life_token.get();
        let this = self.retained();
        let item = item.clone();
        after(PAUSED_MAX, move || {
            if token == item.life_token.get() && !this.is_hovered(&item) {
                this.resume(&item);
            }
        });
    }

    /// 从停住的地方接着飘完。
    fn resume(&self, item: &Rc<Item>) {
        if !item.paused.get() || !self.contains(item) {
            return;
        }
        let left = item.paused_left.get();
        let remaining = (left + item.width) / item.speed;
        item.paused.set(false);
        item.life_token.set(item.life_token.get() + 1);
        item.started_at
            .set(CACurrentMediaTime() - (item.lane_width.get() - left) / item.speed);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        item.layer.setPosition(CGPoint::new(-item.width, 0.0));
        item.layer.addAnimation_forKey(
            &slide(left, -item.width, remaining),
            Some(ns_string!("move")),
        );
        CATransaction::commit();
        self.finish(item.clone(), remaining);
        emit(&[
            ("event", J::Str("resumed")),
            ("id", J::NsStr(&item.identifier)),
            ("totalMs", J::Num((remaining * 1000.0).round())),
        ]);
    }

    fn announce(&self, part: &'static str, item: &Rc<Item>, delay: CFTimeInterval) {
        let generation = self.ivars().generation.get();
        let this = self.retained();
        let item = item.clone();
        after(delay.max(0.0), move || {
            if generation != this.ivars().generation.get() || !this.contains(&item) {
                return;
            }
            emit(&[
                ("event", J::Str("part")),
                ("id", J::NsStr(&item.identifier)),
                ("part", J::Str(part)),
            ]);
        });
    }

    /// 轨道空了就把 Touch Bar 还给当前应用。稍等一下再还：下一条可能马上就来。
    fn dismiss_if_idle(&self) {
        if self.has_items() || self.is_waiting() {
            return;
        }
        let generation = self.ivars().generation.get();
        let this = self.retained();
        after(IDLE_DISMISS, move || {
            if generation != this.ivars().generation.get() || this.has_items() || this.is_waiting()
            {
                return;
            }
            this.dismiss();
        });
    }

    fn remove_all_items(&self) {
        let ivars = self.ivars();
        if let Some(hovered) = self.hovered() {
            emit(&[
                ("event", J::Str("unhover")),
                ("id", J::NsStr(&hovered.identifier)),
            ]);
            self.set_hovered(None);
        }
        ivars.generation.set(ivars.generation.get() + 1);
        let items = std::mem::take(&mut *ivars.items.borrow_mut());
        for item in &items {
            item.layer.removeFromSuperlayer();
        }
        *ivars.waiting.borrow_mut() = None;
    }

    fn clear(&self) {
        self.remove_all_items();
        self.dismiss();
    }

    // ───── 让位给操作 ─────

    /// 有人开始 / 结束操作 Touch Bar（见 OPERATING_NOTIFICATION）。开始时把正在飘的收掉，Touch Bar 让给要操作的东西。
    fn operating_changed(&self, note: &NSNotification) {
        let ivars = self.ivars();
        let operating = note
            .object()
            .and_then(|object| object.downcast::<NSString>().ok())
            .is_some_and(|object| object.isEqualToString(ns_string!("1")));
        let token = ivars.hold_token.get() + 1;
        ivars.hold_token.set(token);
        if !operating {
            ivars.held_back.set(false);
            return;
        }
        if !ivars.held_back.get() {
            let had_items = self.has_items() || self.is_waiting();
            self.clear();
            // 和用户点了 × 一样：这一条到此为止
            if had_items {
                emit(&[("event", J::Str("closed"))]);
            }
        }
        ivars.held_back.set(true);
        let this = self.retained();
        after(HOLD_EXPIRY, move || {
            if token == this.ivars().hold_token.get() {
                this.ivars().held_back.set(false);
            }
        });
    }

    // ───── TouchBarCursor 的光标 ─────

    /// 光标在 Touch Bar 上动了（见 POINTER_NOTIFICATION）：停到哪条弹幕上就让它停住，离开了就告诉主进程。
    fn pointer_moved(&self, note: &NSNotification) {
        let Some(object) = note
            .object()
            .and_then(|object| object.downcast::<NSString>().ok())
        else {
            return;
        };
        let ivars = self.ivars();
        let parts = object.componentsSeparatedByString(ns_string!(" "));
        let x = parts.firstObject().map_or(0.0, |first| first.doubleValue());
        let screen_x = if parts.count() > 1 {
            parts.objectAtIndex(1).doubleValue()
        } else {
            f64::NAN
        };
        let entering = !ivars.pointer_on_bar.get();
        ivars.pointer_on_bar.set(x >= 0.0);

        let mut under = None;
        if let (true, true, Some(window)) = (
            ivars.pointer_on_bar.get(),
            ivars.bar.isVisible(),
            ivars.lane.window(),
        ) {
            // 光标的横坐标是整条 Touch Bar 上的；轨道从应用区的左边开始
            let lane_x = x
                - ivars
                    .lane
                    .convertPoint_toView(NSPoint::new(0.0, 0.0), None)
                    .x
                - window.frame().origin.x;
            let now = CACurrentMediaTime();
            for item in self.items() {
                let left = item.left_at(now);
                if lane_x >= left - HOVER_PAD && lane_x <= left + item.width + HOVER_PAD {
                    under = Some(item);
                }
            }
        }
        let previous = self.hovered();
        let changed = match (&under, &previous) {
            (Some(under), Some(previous)) => !Rc::ptr_eq(under, previous),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.set_hovered(under.as_ref());
            if let Some(previous) = previous {
                emit(&[
                    ("event", J::Str("unhover")),
                    ("id", J::NsStr(&previous.identifier)),
                ]);
                // 主进程收起卡片时会让它接着飘；万一没说，过一会儿自己接着飘
                let token = previous.life_token.get();
                let this = self.retained();
                after(PAUSED_MAX, move || {
                    if token == previous.life_token.get() && !this.is_hovered(&previous) {
                        this.resume(&previous);
                    }
                });
            }
            if let Some(under) = &under {
                self.pause(under);
                let screen_x = if screen_x.is_nan() {
                    J::Null
                } else {
                    J::Num(screen_x.round())
                };
                emit(&[
                    ("event", J::Str("hover")),
                    ("id", J::NsStr(&under.identifier)),
                    ("screenX", screen_x),
                ]);
            }
        }
        // 光标刚进 Touch Bar 时 TouchBarCursor 在等这一句才决定换不换，所以无论如何都回
        let hold = self.hovered().is_some();
        if entering || ivars.posted_hold.get() != Some(hold) {
            ivars.posted_hold.set(Some(hold));
            unsafe {
                NSDistributedNotificationCenter::defaultCenter()
                    .postNotificationName_object_userInfo_deliverImmediately(
                        &NSString::from_str(HOLD_NOTIFICATION),
                        Some(if hold {
                            ns_string!("1")
                        } else {
                            ns_string!("0")
                        }),
                        None,
                        true,
                    );
            }
        }
    }

    /// 主进程的卡片收起来了：停住的那一条接着飘。
    fn resume_item(&self, identifier: &NSString) {
        for item in self.items() {
            if item.identifier.isEqualToString(identifier) && !self.is_hovered(&item) {
                self.resume(&item);
            }
        }
    }

    pub fn tap_at(&self, x: CGFloat) {
        let ivars = self.ivars();
        let now = CACurrentMediaTime();
        // 同一下点击可能既以触摸、又以鼠标事件送到
        if now - ivars.last_tap.get() < 0.15 {
            return;
        }
        ivars.last_tap.set(now);
        let items = self.items();
        let mut hit = None;
        for item in &items {
            let left = item.left_at(now);
            if x >= left - 8.0 && x <= left + item.width + 8.0 {
                hit = Some(item);
            }
        }
        // 没点准也算：屏幕上通常只有一两条，取最后进场的那条
        if let Some(hit) = hit.or(items.last()) {
            emit(&[("event", J::Str("tap")), ("id", J::NsStr(&hit.identifier))]);
        }
    }

    pub fn quit(&self) {
        self.clear();
        let tray_item: &NSTouchBarItem = &self.ivars().tray_item;
        let _ = catch(AssertUnwindSafe(|| unsafe {
            let _: () = msg_send![NSTouchBarItem::class(), removeSystemTrayItem: tray_item];
        }));
        // 给系统一点时间把 Touch Bar 换回去
        after(0.08, || std::process::exit(0));
    }

    pub fn handle(&self, message: &NSDictionary) {
        let command = message
            .objectForKey(ns_string!("cmd"))
            .and_then(|command| command.downcast::<NSString>().ok())
            .unwrap_or_else(|| ns_string!("").copy());
        if command.isEqualToString(ns_string!("show")) {
            self.show(message);
        } else if command.isEqualToString(ns_string!("clear")) {
            self.clear();
        } else if command.isEqualToString(ns_string!("resume")) {
            if let Some(identifier) = message
                .objectForKey(ns_string!("id"))
                .and_then(|id| id.downcast::<NSString>().ok())
            {
                self.resume_item(&identifier);
            }
        } else if command.isEqualToString(ns_string!("quit")) {
            self.quit();
        }
    }
}

/// 匀速横移的动画（position.x 从 from 到 to）。
fn slide(from: CGFloat, to: CGFloat, duration: CFTimeInterval) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(ns_string!("position.x")));
    unsafe {
        animation.setFromValue(Some(&NSNumber::new_f64(from)));
        animation.setToValue(Some(&NSNumber::new_f64(to)));
    }
    animation.setDuration(duration);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
        kCAMediaTimingFunctionLinear
    })));
    animation
}

fn numbers(values: &[f64]) -> Retained<NSArray<NSNumber>> {
    let numbers: Vec<_> = values
        .iter()
        .map(|value| NSNumber::new_f64(*value))
        .collect();
    NSArray::from_retained_slice(&numbers)
}
