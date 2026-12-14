//! 「支持作者」的入口：Ko-fi 和爱发电的页面（2026-12-15 用户注册的）。菜单栏、设置页、GitHub 首页都用这里的地址。
//! 中文界面先给爱发电（能用支付宝、微信），英文界面给 Ko-fi。地址空着的那个不显示。

/// 爱发电的页面
pub const AFDIAN: &str = "https://afdian.com/a/abac12333";
/// Ko-fi 的页面
pub const KOFI: &str = "https://ko-fi.com/lettherebe";

/// 只认 https 的地址，别的一律当没有
fn url(value: &'static str) -> Option<&'static str> {
    value.starts_with("https://").then_some(value)
}

/// 按界面语言挑一个：中文先爱发电再 Ko-fi，英文先 Ko-fi 再爱发电
pub fn preferred(en: bool) -> Option<&'static str> {
    let (first, second) = if en { (KOFI, AFDIAN) } else { (AFDIAN, KOFI) };
    url(first).or_else(|| url(second))
}

/// 名字 → 地址（设置页的按钮用）。不认得的名字、没填的地址都是 None
pub fn by_name(name: &str) -> Option<&'static str> {
    match name {
        "afdian" => url(AFDIAN),
        "kofi" => url(KOFI),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_and_known_names() {
        assert_eq!(url("http://x"), None);
        assert_eq!(url(""), None);
        assert_eq!(url("https://ko-fi.com/a"), Some("https://ko-fi.com/a"));
        assert_eq!(by_name("paypal"), None);
        // 两个都没填的时候什么都不给；填了的话至少给出一个
        assert_eq!(preferred(true).is_some(), url(KOFI).is_some() || url(AFDIAN).is_some());
    }
}
