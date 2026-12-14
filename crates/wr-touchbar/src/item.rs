//! 一条弹幕。

use std::cell::Cell;

use objc2::rc::Retained;
use objc2_core_foundation::{CFTimeInterval, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{ns_string, NSCopying, NSDictionary, NSNumber, NSRange, NSString};
use objc2_quartz_core::{CALayer, CATextLayer};

use crate::controller::{LANE_HEIGHT, MAX_SPEED, MIN_SPEED, PART_GAP};
use crate::text::{
    attributed_text, no_actions, offset_in_line, shared_baseline, string_for, text_layer, Marks,
};

pub struct Item {
    pub identifier: Retained<NSString>,
    pub layer: Retained<CALayer>,
    /// 「先正面后揭晓」时稍后才露出来的那部分
    pub rest_layer: Option<Retained<CATextLayer>>,
    pub width: CGFloat,
    pub speed: CGFloat,
    pub reveal: bool,
    pub lane_width: Cell<CGFloat>,
    pub started_at: Cell<CFTimeInterval>,
    /// 正面（单词）的右边缘离这条弹幕的左边缘多远
    pub word_end: CGFloat,
    /// 释义、例句各从哪里开始、有多宽；没有的话宽度为 0
    pub back_start: CGFloat,
    pub back_width: CGFloat,
    pub example_start: CGFloat,
    pub example_width: CGFloat,
    /// 被光标停住了：停在 paused_left 处
    pub paused: Cell<bool>,
    pub paused_left: Cell<CGFloat>,
    /// 每次停住 / 接着飘就加一：飘完的定时回调据此判断自己还算不算数
    pub life_token: Cell<usize>,
}

fn end(range: NSRange) -> usize {
    range.location + range.length
}

impl Item {
    /// 按 show 命令做出一条弹幕；什么文字都没有就是 None。
    pub fn from_message(message: &NSDictionary) -> Option<Item> {
        let mut main_marks = Marks::default();
        let mut rest_marks = Marks::default();
        let main_text = attributed_text(message.objectForKey(ns_string!("main")), &mut main_marks);
        let rest_text = attributed_text(message.objectForKey(ns_string!("rest")), &mut rest_marks);
        if main_text.length() == 0 && rest_text.length() == 0 {
            return None;
        }

        let identifier =
            string_for(message, ns_string!("id")).unwrap_or_else(|| ns_string!("").copy());
        let speed = message
            .objectForKey(ns_string!("speed"))
            .and_then(|speed| speed.downcast::<NSNumber>().ok())
            .map_or(70.0, |speed| speed.doubleValue());
        let speed = MAX_SPEED.min(MIN_SPEED.max(speed));
        let reveal = message
            .objectForKey(ns_string!("reveal"))
            .and_then(|reveal| reveal.downcast::<NSNumber>().ok())
            .is_some_and(|reveal| reveal.boolValue());

        // 所有文字对齐到同一条基线：按正面那号字在轨道里垂直居中来定
        let baseline = shared_baseline();

        let container = CALayer::layer();
        container.setAnchorPoint(CGPoint::ZERO);
        container.setActions(Some(&no_actions(&[
            ns_string!("position"),
            ns_string!("bounds"),
            ns_string!("sublayers"),
        ])));
        let mut x = 0.0;
        let mut word_end = 0.0;
        if main_text.length() > 0 {
            let (layer, width) = text_layer(&main_text, x, baseline);
            container.addSublayer(&layer);
            word_end = match main_marks.front {
                Some(front) => offset_in_line(&main_text, end(front)),
                None => width,
            };
            x += width;
        }
        let mut rest_layer = None;
        let (mut back_start, mut back_width, mut example_start, mut example_width) =
            (0.0, 0.0, 0.0, 0.0);
        if rest_text.length() > 0 {
            if x > 0.0 {
                x += PART_GAP;
            }
            let (layer, width) = text_layer(&rest_text, x, baseline);
            container.addSublayer(&layer);
            if let Some(back) = rest_marks.back {
                let start = offset_in_line(&rest_text, back.location);
                back_start = x + start;
                back_width = (offset_in_line(&rest_text, end(back)) - start).max(1.0);
            }
            if let Some(example) = rest_marks.example {
                let offset = offset_in_line(&rest_text, example.location);
                example_start = x + offset;
                example_width = (width - offset).max(1.0);
            }
            rest_layer = Some(layer);
            x += width;
        }
        container.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(x, LANE_HEIGHT)));

        Some(Item {
            identifier,
            layer: container,
            rest_layer,
            width: x,
            speed,
            reveal,
            lane_width: Cell::new(0.0),
            started_at: Cell::new(0.0),
            word_end,
            back_start,
            back_width,
            example_start,
            example_width,
            paused: Cell::new(false),
            paused_left: Cell::new(0.0),
            life_token: Cell::new(0),
        })
    }

    /// 此刻左边缘在轨道里的横坐标。动画跑在渲染服务里，这里按时间算。
    pub fn left_at(&self, now: CFTimeInterval) -> CGFloat {
        if self.paused.get() {
            return self.paused_left.get();
        }
        self.lane_width.get() - self.speed * (now - self.started_at.get())
    }
}
