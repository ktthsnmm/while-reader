//! 文字：每段文字的字体颜色、拼成一行、量位置、做成图层。

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::AnyThread;
use objc2_app_kit::{NSColor, NSFont, NSFontWeightSemibold};
use objc2_core_foundation::{CFString, CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_text::{
    kCTFontAttributeName, kCTForegroundColorAttributeName, kCTLanguageAttributeName, CTLine,
};
use objc2_foundation::{
    ns_string, NSArray, NSAttributedString, NSCopying, NSDictionary, NSMutableAttributedString,
    NSMutableDictionary, NSNull, NSRange, NSScanner, NSString,
};
use objc2_quartz_core::{CAAction, CATextLayer};

use crate::controller::LANE_HEIGHT;

/// 字典里 `key` 对应的值，是字符串的话。
pub fn string_for(dictionary: &NSDictionary, key: &NSString) -> Option<Retained<NSString>> {
    dictionary.objectForKey(key)?.downcast::<NSString>().ok()
}

/// `#rrggbb` → 颜色；格式不对就是 None。和原来一样用 NSScanner 读十六进制。
fn color_from_hex(value: Option<&NSString>) -> Option<Retained<NSColor>> {
    let hex = value?;
    if hex.length() != 7 || !hex.hasPrefix(ns_string!("#")) {
        return None;
    }
    let mut rgb: u32 = 0;
    let scanner = NSScanner::scannerWithString(&hex.substringFromIndex(1));
    if !unsafe { scanner.scanHexInt(&mut rgb) } || !scanner.isAtEnd() {
        return None;
    }
    Some(NSColor::colorWithSRGBRed_green_blue_alpha(
        ((rgb >> 16) & 0xff) as CGFloat / 255.0,
        ((rgb >> 8) & 0xff) as CGFloat / 255.0,
        (rgb & 0xff) as CGFloat / 255.0,
        1.0,
    ))
}

/// 一段文字的样式名；没写（或者不是字符串）当作释义。
fn style_of(run: &NSDictionary) -> Retained<NSString> {
    string_for(run, ns_string!("style")).unwrap_or_else(|| ns_string!("back").copy())
}

/// 正面那号字：16 号半粗。基线也按它来定。
pub fn front_font() -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(16.0, unsafe { NSFontWeightSemibold })
}

/// 一段文字的字体和颜色。Touch Bar 是黑底，正文用白色，次要的内容调暗。
fn attributes_for_run(run: &NSDictionary) -> Retained<NSDictionary<NSString, AnyObject>> {
    let style = style_of(run);
    let (font, color) = if style.isEqualToString(ns_string!("front")) {
        let color = color_from_hex(string_for(run, ns_string!("color")).as_deref())
            .unwrap_or_else(NSColor::whiteColor);
        (front_font(), color)
    } else if style.isEqualToString(ns_string!("reading")) {
        (
            NSFont::systemFontOfSize(12.0),
            NSColor::colorWithWhite_alpha(1.0, 0.62),
        )
    } else if style.isEqualToString(ns_string!("example")) {
        (
            NSFont::systemFontOfSize(13.0),
            NSColor::colorWithWhite_alpha(1.0, 0.6),
        )
    } else {
        (
            NSFont::systemFontOfSize(15.0),
            NSColor::colorWithWhite_alpha(1.0, 0.92),
        )
    };
    let attributes = NSMutableDictionary::<NSString, AnyObject>::new();
    let cg_color = color.CGColor();
    let cg_color: &CFType = cg_color.as_ref();
    unsafe {
        attributes.insert(ct_key(kCTFontAttributeName), font.as_ref());
        attributes.insert(ct_key(kCTForegroundColorAttributeName), cg_color.as_ref());
    }
    // 标上语言：日语里的汉字要用日文字形，而不是中文字形
    if let Some(lang) = string_for(run, ns_string!("lang")).filter(|lang| lang.length() > 0) {
        unsafe { attributes.insert(ct_key(kCTLanguageAttributeName), lang.as_ref()) };
    }
    Retained::into_super(attributes)
}

/// CoreText 的属性名（CFString）当 NSString 用（两者是同一种对象）。
fn ct_key(key: &CFString) -> &NSString {
    key.as_ref()
}

/// 拼好的一行里，正面、释义、例句各自（第一段）在哪里。
#[derive(Default)]
pub struct Marks {
    pub front: Option<NSRange>,
    pub back: Option<NSRange>,
    pub example: Option<NSRange>,
}

impl Marks {
    /// 每种样式只记第一段。别的样式（读音……）用不着记。
    fn note(&mut self, style: &NSString, range: NSRange) {
        let slot = if style.isEqualToString(ns_string!("front")) {
            &mut self.front
        } else if style.isEqualToString(ns_string!("back")) {
            &mut self.back
        } else if style.isEqualToString(ns_string!("example")) {
            &mut self.example
        } else {
            return;
        };
        slot.get_or_insert(range);
    }
}

/// 把若干段文字拼成一行。
/// marks：顺带记下每种样式（正面、释义、例句…）的那一段在拼好的文字里的位置（每种只记第一段）。
pub fn attributed_text(
    runs: Option<Retained<AnyObject>>,
    marks: &mut Marks,
) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let Some(runs) = runs.and_then(|runs| runs.downcast::<NSArray>().ok()) else {
        return out;
    };
    for run in runs.iter() {
        let Ok(run) = run.downcast::<NSDictionary>() else {
            continue;
        };
        let Some(text) = string_for(&run, ns_string!("text")) else {
            continue;
        };
        let text =
            text.stringByReplacingOccurrencesOfString_withString(ns_string!("\n"), ns_string!(" "));
        if text.length() == 0 {
            continue;
        }
        let attributes = attributes_for_run(&run);
        if out.length() > 0 {
            out.appendAttributedString(&attributed(ns_string!("  "), &attributes));
        }
        marks.note(&style_of(&run), NSRange::new(out.length(), text.length()));
        out.appendAttributedString(&attributed(&text, &attributes));
    }
    out
}

fn attributed(
    text: &NSString,
    attributes: &NSDictionary<NSString, AnyObject>,
) -> Retained<NSAttributedString> {
    unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            text,
            Some(attributes),
        )
    }
}

/// 一行文字里第 index 个字符的左边缘离行首多远。
pub fn offset_in_line(text: &NSAttributedString, index: usize) -> CGFloat {
    unsafe {
        let line = CTLine::with_attributed_string(text.as_ref());
        line.offset_for_string_index(index as isize, std::ptr::null_mut())
    }
}

/// 图层的隐式动画全关掉：位置、尺寸这些由我们自己的动画管。
pub fn no_actions(
    keys: &[&NSString],
) -> Retained<NSDictionary<NSString, ProtocolObject<dyn CAAction>>> {
    let null = NSNull::null();
    let action: &ProtocolObject<dyn CAAction> = ProtocolObject::from_ref(&*null);
    let actions = vec![action; keys.len()];
    NSDictionary::from_slices(keys, &actions)
}

/// 一行文字做成一个图层，放在 x 处，基线落在 baseline（从轨道底边往上量）。
/// 不同字号的几段文字各是一个图层，靠这个对齐到同一条基线上。返回图层和文字的宽度。
pub fn text_layer(
    text: &NSAttributedString,
    x: CGFloat,
    baseline: CGFloat,
) -> (Retained<CATextLayer>, CGFloat) {
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    let line_width = unsafe {
        let line = CTLine::with_attributed_string(text.as_ref());
        line.typographic_bounds(&mut ascent, &mut descent, &mut leading)
    };

    let height = (ascent + descent + leading).ceil();
    let layer = CATextLayer::layer();
    unsafe { layer.setString(Some(text.as_ref())) };
    layer.setContentsScale(2.0);
    layer.setAnchorPoint(CGPoint::ZERO);
    // 宽度留一点余量，免得最后一个字被裁掉
    layer.setBounds(CGRect::new(
        CGPoint::ZERO,
        CGSize::new(line_width.ceil() + 2.0, height),
    ));
    // CATextLayer 从上边缘开始排字：第一行的基线在上边缘往下 ascent 处
    layer.setPosition(CGPoint::new(
        x,
        ((baseline - (height - ascent)) * 2.0).round() / 2.0,
    ));
    layer.setActions(Some(&no_actions(&[
        ns_string!("position"),
        ns_string!("bounds"),
        ns_string!("opacity"),
        ns_string!("contents"),
    ])));
    (layer, line_width.ceil())
}

/// 所有文字对齐到同一条基线：按正面那号字在轨道里垂直居中来定。
pub fn shared_baseline() -> CGFloat {
    let font = front_font();
    (LANE_HEIGHT - (font.ascender() - font.descender())) / 2.0 - font.descender()
}
