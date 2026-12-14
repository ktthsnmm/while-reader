//! 往标准输出写一行 JSON（给主进程的回话）。
//!
//! 和原来一样用 NSJSONSerialization 来写：数字、转义（比如 `/` 写成 `\/`）的写法和 Objective-C 版一字不差。

use std::io::Write;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSCopying, NSJSONSerialization, NSJSONWritingOptions, NSMutableDictionary, NSNull, NSNumber,
    NSString,
};

/// 回话里的一个值。
pub enum J<'a> {
    Str(&'a str),
    NsStr(&'a NSString),
    /// 数字一律按 double 写（原来是 `@(round(x))`），整数值写出来不带小数点
    Num(f64),
    Bool(bool),
    Null,
}

impl J<'_> {
    fn object(&self) -> Retained<AnyObject> {
        match self {
            J::Str(text) => NSString::from_str(text).into(),
            J::NsStr(text) => Retained::into_super(Retained::into_super(text.copy())),
            J::Num(value) => NSNumber::new_f64(*value).into(),
            J::Bool(value) => NSNumber::new_bool(*value).into(),
            J::Null => NSNull::null().into(),
        }
    }
}

/// 写一行。写不出去（主进程已经不读了）就算了：标准输入随之结束，这里会照常收拾、退出。
pub fn emit(fields: &[(&str, J)]) {
    let message = NSMutableDictionary::<NSString, AnyObject>::new();
    for (key, value) in fields {
        message.insert(&*NSString::from_str(key), &*value.object());
    }
    let Ok(data) = (unsafe {
        NSJSONSerialization::dataWithJSONObject_options_error(&message, NSJSONWritingOptions(0))
    }) else {
        return;
    };
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&data.to_vec());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}
