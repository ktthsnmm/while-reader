//! 轨道：Touch Bar 应用区上的那一条视图，弹幕的图层都挂在它的图层下面。

use std::cell::RefCell;

use objc2::rc::{Retained, Weak};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibilityGroupRole, NSEvent, NSTouchPhase, NSTouchTypeMask, NSView,
    NSViewNoIntrinsicMetric,
};
use objc2_foundation::{NSCopying, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;

use crate::controller::{Controller, LANE_HEIGHT};

#[derive(Default)]
pub struct LaneIvars {
    controller: RefCell<Weak<Controller>>,
}

define_class!(
    // SAFETY: NSView 可以子类化；这个类没有实现 Drop。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "WRLaneView"]
    #[ivars = LaneIvars]
    pub struct LaneView;

    impl LaneView {
        // 不给固有宽度：让它占满应用区
        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> NSSize {
            NSSize::new(unsafe { NSViewNoIntrinsicMetric }, LANE_HEIGHT)
        }

        // 在辅助功能里露个面：读屏软件、TouchBarCursor 这类工具由此看得出 Touch Bar 上现在是我们的弹幕
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            Some(unsafe { NSAccessibilityGroupRole }.copy())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("While Reader 弹幕"))
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            if let Some(controller) = self.controller() {
                controller.lane_changed();
            }
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            if let Some(controller) = self.controller() {
                controller.lane_changed();
            }
        }

        #[unsafe(method(touchesBeganWithEvent:))]
        fn touches_began(&self, event: &NSEvent) {
            let touch = event.touchesMatchingPhase_inView(NSTouchPhase::Began, Some(self)).anyObject();
            if let (Some(touch), Some(controller)) = (touch, self.controller()) {
                controller.tap_at(touch.locationInView(Some(self)).x);
            }
        }

        // 别的程序替用户点的（比如 TouchBarCursor 用鼠标点 Touch Bar）是以鼠标事件送到的
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(controller) = self.controller() {
                controller.tap_at(self.convertPoint_fromView(event.locationInWindow(), None).x);
            }
        }
    }
);

impl LaneView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(600.0, LANE_HEIGHT));
        let this = Self::alloc(mtm).set_ivars(LaneIvars::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // 先给图层再打开 wantsLayer：这个视图的图层树由我们自己管理
        let root = CALayer::layer();
        root.setMasksToBounds(true);
        this.setLayer(Some(&root));
        this.setWantsLayer(true);
        this.setAllowedTouchTypes(NSTouchTypeMask::Direct);
        this
    }

    pub fn set_controller(&self, controller: &Controller) {
        *self.ivars().controller.borrow_mut() = Weak::from(controller);
    }

    fn controller(&self) -> Option<Retained<Controller>> {
        self.ivars().controller.borrow().load()
    }
}
