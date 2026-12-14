//! 查 macOS 自带的词典（「词典」应用里勾上的那几本，按用户排的顺序）。全在本机查，不联网。
//!
//! 公开接口 DCSCopyTextDefinition 只给「第一本查得到的」，排在前面的要是别的语言就答非所问
//! （journey 会查到日语词典里的「ジャーニー」），所以逐本查。列出勾上的词典用的是系统没公开的两个函数，
//! 运行时才找（dlsym）：以后系统拿掉了就当作查不到，应用照常能开。
//! 这几个调用会读盘，只在后台线程上调。

use std::ffi::{c_char, c_void};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSString};
use wr_core::dict::{entry, worth_looking, Entry};

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: isize,
    length: isize,
}

#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn DCSCopyTextDefinition(dictionary: *const c_void, text: *const NSString, range: CFRange) -> *mut NSString;
    fn DCSGetTermRangeInString(dictionary: *const c_void, text: *const NSString, offset: isize) -> CFRange;
}

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// dlsym 的 RTLD_DEFAULT
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

type ActiveFn = unsafe extern "C" fn() -> *const NSArray<AnyObject>;
type NameFn = unsafe extern "C" fn(*const c_void) -> *const NSString;

/// 词典服务没说能不能几个线程一起查
static BUSY: Mutex<()> = Mutex::new(());

/// 查点中的词。sentence 是它所在的那一句（有的话）：先让系统在句子里找出点中的位置上那个完整的词，
/// 找出来的比点中的长、而且包住了它（日语分词常把「読んでいる」切成「読」「んで」「いる」，系统能认出整个、查到「読む」），就查那个；
/// 找不到、或者没包住（「窗外」被认成「窗」）就查点中的。回 (实际查的词, 查到的)。
pub fn lookup_in(term: &str, sentence: &str) -> (String, Vec<Entry>) {
    let term = term.trim();
    if let Some(longer) = whole_term(term, sentence) {
        let found = lookup(&longer);
        if !found.is_empty() {
            return (longer, found);
        }
    }
    (term.to_string(), lookup(term))
}

/// 系统在句子里认出的、包住点中的词的那个完整的词（比点中的长才算）
fn whole_term(term: &str, sentence: &str) -> Option<String> {
    #[cfg(debug_assertions)]
    if std::env::var("WR_DICT_FAKE").is_ok() {
        return None;
    }
    if term.is_empty() || sentence.len() <= term.len() {
        return None;
    }
    let at = sentence.find(term)?;
    let units: Vec<u16> = sentence.encode_utf16().collect();
    let start = sentence[..at].encode_utf16().count();
    let end = start + term.encode_utf16().count();
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let range = objc2::rc::autoreleasepool(|_| {
        let text = NSString::from_str(sentence);
        // SAFETY：text 活到调用结束；不指定词典（NULL）就是按系统的分词
        unsafe { DCSGetTermRangeInString(std::ptr::null(), &*text, start as isize) }
    });
    let (from, len) = (usize::try_from(range.location).ok()?, usize::try_from(range.length).ok()?);
    if from > start || from + len < end || len <= end - start || from + len > units.len() {
        return None;
    }
    let whole = String::from_utf16(&units[from..from + len]).ok()?;
    worth_looking(&whole).then_some(whole)
}

pub fn lookup(term: &str) -> Vec<Entry> {
    let term = term.trim();
    if !worth_looking(term) {
        return Vec::new();
    }
    // 自检用：不看这台电脑上装了哪些词典（{"词": [["词典名", "内容"]]}）
    #[cfg(debug_assertions)]
    if let Ok(fake) = std::env::var("WR_DICT_FAKE") {
        let fake: std::collections::HashMap<String, Vec<(String, String)>> = serde_json::from_str(&fake).unwrap_or_default();
        return fake.get(term).into_iter().flatten().filter_map(|(name, text)| entry(name, term, text)).collect();
    }
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    objc2::rc::autoreleasepool(|_| system_lookup(term))
}

fn system_lookup(term: &str) -> Vec<Entry> {
    // SAFETY：符号名是 C 字符串；找到了才按探过的签名转成函数
    let (active, name_of) = unsafe {
        let active = dlsym(RTLD_DEFAULT, c"DCSGetActiveDictionaries".as_ptr());
        let name = dlsym(RTLD_DEFAULT, c"DCSDictionaryGetName".as_ptr());
        if active.is_null() || name.is_null() {
            return Vec::new();
        }
        (std::mem::transmute::<*mut c_void, ActiveFn>(active), std::mem::transmute::<*mut c_void, NameFn>(name))
    };
    // SAFETY：Get 规则的返回值，retain 一下再用
    let Some(list) = (unsafe { Retained::retain(active().cast_mut()) }) else { return Vec::new() };
    let text = NSString::from_str(term);
    let range = CFRange { location: 0, length: text.length() as isize };
    let mut found = Vec::new();
    for dictionary in list.iter() {
        let dictionary: *const c_void = (&*dictionary as *const AnyObject).cast();
        // SAFETY：dictionary 来自上面那个数组，活得比这次调用长；Copy 规则的返回值由 from_raw 接手
        let (definition, name) = unsafe { (Retained::from_raw(DCSCopyTextDefinition(dictionary, &*text, range)), Retained::retain(name_of(dictionary).cast_mut())) };
        let (Some(definition), Some(name)) = (definition, name) else { continue };
        if let Some(e) = entry(&name.to_string(), term, &definition.to_string()) {
            found.push(e);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 点中切开的一截时查到的是不是整个词：cargo test -p while-reader lookup_in_real -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lookup_in_real() {
        let ja = "図書館で学生が静かに本を読んでいる。昨日は雨が降ったので、出かけられなかった。";
        let zh = "图书馆里的学生正在安静地读书。窗外下着小雨。";
        for (term, sentence) in [("読", ja), ("んで", ja), ("降", ja), ("っ", ja), ("出", ja), ("かけ", ja), ("静か", ja), ("窗外", zh), ("图书", zh), ("went", "She went home."), ("学生", ja)] {
            let (looked, found) = lookup_in(term, sentence);
            println!("{term} → {looked} ({} 本) {}", found.len(), found.first().map(|e| e.gloss.chars().take(30).collect::<String>()).unwrap_or_default());
        }
    }

    /// 探一下：给整句和点的位置，让系统自己找出那个词（读んでいる → 読む？）
    /// WR_DICT_SENT="句子" cargo test -p while-reader term_range_probe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn term_range_probe() {
        let sentence = std::env::var("WR_DICT_SENT").unwrap_or_else(|_| "図書館で学生が静かに本を読んでいる。".into());
        let text = NSString::from_str(&sentence);
        let units: Vec<u16> = sentence.encode_utf16().collect();
        let mut at = 0usize;
        while at < units.len() {
            let range = unsafe { DCSGetTermRangeInString(std::ptr::null(), &*text, at as isize) };
            if range.location < 0 || range.length <= 0 {
                at += 1;
                continue;
            }
            let (from, len) = (range.location as usize, range.length as usize);
            let term = String::from_utf16_lossy(&units[from..from + len]);
            let found = lookup(&term);
            println!("@{at} [{term}]");
            for e in found.iter().take(3) {
                println!("    [{}] direct={} | {} | {}", e.name, e.direct, e.reading, e.gloss.chars().take(50).collect::<String>());
            }
            at = (from + len).max(at + 1);
        }
    }

    /// 要看真的词典能查出什么：cargo test -p while-reader real_dictionaries -- --ignored --nocapture
    /// 想换一批词：WR_DICT_TERMS="词1 词2 …"
    #[test]
    #[ignore]
    fn real_dictionaries() {
        let terms = std::env::var("WR_DICT_TERMS").unwrap_or_else(|_| "journey evolved frontier serendipity".into());
        for term in terms.split_whitespace() {
            let started = std::time::Instant::now();
            let found = super::lookup(term);
            println!("{term}: {:?}", started.elapsed());
            for e in found {
                println!("  [{}] {} | {} | {}", e.name, e.direct, e.reading, e.gloss);
            }
        }
    }
}
