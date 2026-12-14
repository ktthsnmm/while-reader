//! 在线语音（原 `src/main/online-voice.js`）：文字 → 一段 MP3。带本机缓存。
//!
//! 缓存和 Electron 版通用：同一个目录（数据目录下的 voice-cache，由 speech.rs 给），文件名是
//! sha1(「在线接口的语言代码 + 换行 + 文字」) 的十六进制再加 `.mp3`，老用户已经存下的音频接着用。
//!
//! 这里的方法会等磁盘、等网络：只在后台线程上调，别在 core 线程上调。几条线程同时调同一个 `OnlineVoice` 没问题。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use sha1::{Digest, Sha1};
use wr_core::speech_text::online_lang;

// ───────────────────────── 音频从哪儿来（可以整个换掉） ─────────────────────────

/// 在线语音的来源：给一段文字（不超过 ONLINE_MAX_CHARS 个字）和朗读语言（'ja-JP' 这种），回一段 MP3 的数据；
/// 拿不到就回 Err（里面写原因，只用来记日志）。在后台线程上调，可以慢慢等网络，但别 panic。
///
/// 换成别的来源（得是允许放进给别人用的应用里的正式服务；自己的网关 https://ai.lettherebe.io 现在还没有语音）：
///   1. 照着下面的 `google_translate_tts` 写一个同样签名的函数（超时、出错都在里面处理好；网络请求可以用 `http_agent`，
///      它会走系统里配的代理）；
///   2. 把 `OnlineVoice::new` 里的 `google_translate_tts` 换成它，再让 `available()` 在有这个来源时回 true
///      （设置里的「在线语音」一项、朗读时用不用它都看 `available()`）。别的地方都不用动。
///
/// 注意两点：
///   - 回来的必须是 MP3：页面按 audio/mpeg 播放，缓存文件也叫 .mp3。拿到的先用 `looks_like_mp3` 看一眼，
///     不像就回 Err（别让一个出错页面当成音频存进缓存）；
///   - 缓存只按「语言 + 文字」起名，不管是谁读的：换了声音，旧缓存里还是原来的声音。想让大家都听到新声音，
///     就在 speech.rs 里把缓存目录（VOICE_CACHE_DIR）换个名字。
pub type Source = Box<dyn Fn(&str, &str) -> Result<Vec<u8>, String> + Send + Sync>;

// Google 翻译页面上那个「朗读」按钮背后的接口：给一段文字和语言，回一段 MP3。不需要密钥。
// 这不是 Google 正式对外提供的服务（开源社区里的 gTTS 等项目用的都是它），随时可能变；
// 所以这里凡是出错都只是「这一句拿不到」，由调用方换回系统语音来读。
// 也正因为它不是正式服务，不能拿它做给别人用的版本：只有编译时开了 `google-tts` 才带上它（自己用的版本）。
#[cfg(feature = "google-tts")]
const GOOGLE_ENDPOINT: &str = "https://translate.google.com/translate_tts";
const REQUEST_TIMEOUT_MS: u64 = 6000;

/// 在线语音从哪儿拿。给别人的版本里没有（None）：设置里就没有「在线语音」这一项，选过的也按系统语音读。
///   - 编译时开了 `google-tts`：Google 翻译的朗读接口；
///   - 开发版：环境变量 WR_TTS_ENDPOINT 指向一个冒充的服务（端到端自检用，不用真的联网）。
fn endpoint() -> Option<String> {
    if cfg!(debug_assertions) {
        if let Ok(endpoint) = std::env::var("WR_TTS_ENDPOINT") {
            if !endpoint.is_empty() {
                return Some(endpoint);
            }
        }
    }
    #[cfg(feature = "google-tts")]
    return Some(GOOGLE_ENDPOINT.to_string());
    #[cfg(not(feature = "google-tts"))]
    None
}

/// 这个版本有没有在线语音
pub fn available() -> bool {
    endpoint().is_some()
}

/// 现在用的来源：Google 翻译的朗读接口（没有的话每一句都拿不到）。
pub fn google_translate_tts(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    let endpoint = endpoint().ok_or(wr_core::i18n::tr("这个版本没有在线语音", "This version has no online voice"))?;
    let url = format!(
        "{endpoint}?ie=UTF-8&client=tw-ob&tl={}&q={}",
        encode_uri_component(&online_lang(lang)),
        encode_uri_component(text)
    );
    // 不带 cookie、不用缓存（JS 版的 credentials: 'omit'、cache: 'no-store'）：ureq 本来就都没有
    let response = match http_agent(Duration::from_millis(REQUEST_TIMEOUT_MS)).get(&url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => return Err(format!("HTTP {status}")),
        Err(err) => return Err(err.to_string()),
    };
    if !(200..300).contains(&response.status()) {
        return Err(format!("HTTP {}", response.status()));
    }
    let mut data = Vec::new();
    response.into_reader().read_to_end(&mut data).map_err(|err| err.to_string())?;
    if !looks_like_mp3(&data) {
        return Err("not audio".into());
    }
    Ok(data)
}

// ───────────────────────── 缓存 ─────────────────────────

/// 连着失败这么多次，先歇一会儿再试：没网的时候不要让每一句都白等一次超时
const MAX_FAILURES: u32 = 3;
const BACKOFF_MS: u64 = 60_000;
/// 读过的句子存在本机，下次不用再联网。超过这个总大小就从最久没用的删起
const CACHE_MAX_BYTES: u64 = 80 * 1024 * 1024;
const MEMORY_ITEMS: usize = 60;
/// 每新存这么多条，检查一次缓存有没有超出上限
const PRUNE_EVERY: u32 = 40;

/// 一段音频
#[derive(Clone, Debug)]
pub struct Clip {
    pub data: Arc<Vec<u8>>,
    /// 'audio/mpeg'
    pub mime: &'static str,
}

impl Clip {
    fn mp3(data: Vec<u8>) -> Self {
        Clip { data: Arc::new(data), mime: "audio/mpeg" }
    }
}

/// 拿到的东西看上去是不是一段 MP3（而不是一个出错页面）。
pub fn looks_like_mp3(bytes: &[u8]) -> bool {
    if bytes.len() < 256 {
        return false;
    }
    let id3 = bytes[0] == 0x49 && bytes[1] == 0x44 && bytes[2] == 0x33;
    let frame = bytes[0] == 0xff && (bytes[1] & 0xe0) == 0xe0;
    id3 || frame
}

/// 缓存文件名（不带 .mp3）：和 JS 版 `createHash('sha1').update(`${onlineLang(lang)}\n${text}`).digest('hex')` 一样
pub fn cache_key(text: &str, lang: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(online_lang(lang).as_bytes());
    hash.update(b"\n");
    hash.update(text.as_bytes());
    hex::encode(hash.finalize())
}

struct VoiceState {
    /// 最近用过的几段（旧的在前）
    memory: Vec<(String, Clip)>,
    failures: u32,
    paused_until: Option<Instant>,
    stored_since_prune: u32,
}

/// 在线语音：文字 → 一段 MP3。带本机缓存。
pub struct OnlineVoice {
    cache_dir: PathBuf,
    state: Mutex<VoiceState>,
    pruning: AtomicBool,
    /// 真正去请求的函数；单独放成字段是为了自检时能换成不联网的（换来源也是换它，见 `Source`）
    request: Source,
}

impl OnlineVoice {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self::with_source(cache_dir, Box::new(google_translate_tts))
    }

    pub fn with_source(cache_dir: PathBuf, request: Source) -> Self {
        OnlineVoice {
            cache_dir,
            state: Mutex::new(VoiceState {
                memory: Vec::new(),
                failures: 0,
                paused_until: None,
                // 启动后存的第一条就检查一次
                stored_since_prune: PRUNE_EVERY,
            }),
            pruning: AtomicBool::new(false),
            request,
        }
    }

    fn lock(&self) -> MutexGuard<'_, VoiceState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 这会儿在线语音是不是暂时不可用（刚连着失败过）。
    pub fn paused(&self) -> bool {
        self.lock().paused_until.is_some_and(|until| Instant::now() < until)
    }

    /// `text` 不超过 ONLINE_MAX_CHARS 个字；`lang` 是朗读语言（'ja-JP' 这种）。
    /// 拿不到（没网、接口出错）返回 None。
    pub fn get(self: &Arc<Self>, text: &str, lang: &str) -> Option<Clip> {
        let key = cache_key(text, lang);
        {
            let mut state = self.lock();
            if let Some(index) = state.memory.iter().position(|(k, _)| *k == key) {
                // 挪到最后：最近用过
                let hit = state.memory.remove(index);
                let clip = hit.1.clone();
                state.memory.push(hit);
                return Some(clip);
            }
        }

        let file = self.cache_dir.join(format!("{key}.mp3"));
        // 读不到就是没缓存过
        if let Ok(data) = fs::read(&file) {
            if looks_like_mp3(&data) {
                // 碰一下修改时间，清理缓存时它就排在后面
                touch(&file);
                return Some(self.remember(&key, Clip::mp3(data)));
            }
        }

        if self.paused() {
            return None;
        }
        let audio = (self.request)(text, lang).and_then(|data| if data.is_empty() { Err("empty audio".into()) } else { Ok(data) });
        match audio {
            Ok(data) => {
                self.lock().failures = 0;
                let clip = Clip::mp3(data);
                self.store(file, clip.data.clone());
                Some(self.remember(&key, clip))
            }
            Err(err) => {
                let mut state = self.lock();
                state.failures += 1;
                if state.failures >= MAX_FAILURES {
                    state.failures = 0;
                    state.paused_until = Some(Instant::now() + Duration::from_millis(BACKOFF_MS));
                    eprintln!("[voice] 在线语音连续失败，{} 秒内先用系统语音：{err}", BACKOFF_MS / 1000);
                }
                None
            }
        }
    }

    fn remember(&self, key: &str, audio: Clip) -> Clip {
        let mut state = self.lock();
        // 和 JS 的 Map.set 一样：已经有的话原地换掉，不挪位置
        match state.memory.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = audio.clone(),
            None => state.memory.push((key.to_string(), audio.clone())),
        }
        if state.memory.len() > MEMORY_ITEMS {
            state.memory.remove(0);
        }
        audio
    }

    /// 存进缓存。不等它存完（JS 版也没等）：放到另一条线程上写
    fn store(self: &Arc<Self>, file: PathBuf, data: Arc<Vec<u8>>) {
        let voice = Arc::clone(self);
        std::thread::spawn(move || {
            let written = fs::create_dir_all(&voice.cache_dir).and_then(|()| fs::write(&file, data.as_slice()));
            if let Err(err) = written {
                eprintln!("[voice] 缓存写入失败：{err}");
                return;
            }
            {
                let mut state = voice.lock();
                state.stored_since_prune += 1;
                if state.stored_since_prune < PRUNE_EVERY {
                    return;
                }
                state.stored_since_prune = 0;
            }
            voice.prune();
        });
    }

    /// 缓存太大时，从最久没用的删起。同一时间只清理一次。
    fn prune(&self) {
        if self.pruning.swap(true, Ordering::SeqCst) {
            return;
        }
        // 清理不成不要紧，下次再说
        let _ = prune_dir(&self.cache_dir, CACHE_MAX_BYTES);
        self.pruning.store(false, Ordering::SeqCst);
    }
}

/// 把修改时间（和访问时间）改成现在，像 `fs.utimes(file, new Date(), new Date())`。不成就算了
fn touch(file: &Path) {
    let now = SystemTime::now();
    if let Ok(handle) = fs::File::options().write(true).open(file) {
        let _ = handle.set_times(fs::FileTimes::new().set_accessed(now).set_modified(now));
    }
}

/// 目录里的 .mp3 总共超过 `max_bytes` 的话，按修改时间从旧到新删，直到不超过。
/// 哪一步出错就整个作罢（和 JS 版一样：哪个文件 stat 不了，这次就不清理了）
fn prune_dir(dir: &Path, max_bytes: u64) -> std::io::Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().ends_with(".mp3") {
            continue;
        }
        let path = entry.path();
        let stat = fs::metadata(&path)?;
        entries.push((path, stat.len(), stat.modified()?));
    }
    let mut total: u64 = entries.iter().map(|(_, size, _)| size).sum();
    entries.sort_by_key(|(_, _, used)| *used);
    for (path, size, _) in entries {
        if total <= max_bytes {
            break;
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        total = total.saturating_sub(size);
    }
    Ok(())
}

// ───────────────────────── 网络 ─────────────────────────

/// 系统代理多久重新读一次
const PROXY_RECHECK: Duration = Duration::from_secs(30);

/// 发请求用的客户端，带总超时。走系统里配的代理（原来走 Chromium 的网络栈：系统里配的代理在那里同样生效；
/// 这里自己去读系统设置）。只认「安全网页代理（HTTPS）」那一项：自动代理配置（PAC）、SOCKS 代理不支持，那样就直连。
pub fn http_agent(timeout: Duration) -> ureq::Agent {
    http_agent_with(timeout, 5)
}

/// 同上，redirects：最多跟着跳转几次（带密钥的请求用 0）
pub fn http_agent_with(timeout: Duration, redirects: u32) -> ureq::Agent {
    static PROXY: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let proxy = {
        let mut cached = PROXY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*cached {
            Some((at, proxy)) if at.elapsed() < PROXY_RECHECK => proxy.clone(),
            _ => {
                let proxy = system_https_proxy();
                *cached = Some((Instant::now(), proxy.clone()));
                proxy
            }
        }
    };
    let mut builder = ureq::AgentBuilder::new().timeout(timeout).redirects(redirects);
    if let Some(proxy) = proxy.and_then(|p| ureq::Proxy::new(p).ok()) {
        builder = builder.proxy(proxy);
    }
    builder.build()
}

/// 系统设置里开着的 HTTPS 代理（`scutil --proxy` 的 HTTPSEnable / HTTPSProxy / HTTPSPort），写成 `http://主机:端口`
fn system_https_proxy() -> Option<String> {
    let output = std::process::Command::new("/usr/sbin/scutil").arg("--proxy").output().ok()?;
    parse_scutil_proxy(&String::from_utf8_lossy(&output.stdout))
}

fn parse_scutil_proxy(text: &str) -> Option<String> {
    // 只看最外层的那几项（缩进两格）；里面嵌着的（例外列表、按网卡分的设置）不管
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let line = line.strip_prefix("  ").filter(|l| !l.starts_with(' '))?;
            let (k, v) = line.split_once(" : ")?;
            (k == key).then(|| v.trim().to_string())
        })
    };
    if value("HTTPSEnable").as_deref() != Some("1") {
        return None;
    }
    let host = value("HTTPSProxy").filter(|h| !h.is_empty())?;
    let port = value("HTTPSPort").filter(|p| p.parse::<u16>().is_ok_and(|p| p > 0))?;
    Some(format!("http://{host}:{port}"))
}

/// JS 的 encodeURIComponent：除了字母数字和 `-_.!~*'()`，按 UTF-8 逐字节写成 %XX
fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// 一段看上去像 MP3 的数据
    fn fake_mp3(fill: u8) -> Vec<u8> {
        let mut data = vec![fill; 400];
        data[0] = 0xff;
        data[1] = 0xf3;
        data
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wr-voice-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn cache_names_match_the_js_version() {
        // 用 node 照着 online-voice.js 算出来的
        let cases = [
            ("hello world", "en-US", "2af1cbc6ed778b4af8e9461f6fb0a29013e85544"),
            ("食べる", "ja-JP", "121413d6673e861e900dc76758b2c594c54f4732"),
            ("今日は雨が降っています。", "ja-JP", "9792df072f088e03186b2a3ba31e62c8451a0c6d"),
            ("再见", "zh-HK", "a51d6de30b9883f50539146839ec1b49558bf8eb"),
            ("你好", "zh-CN", "dc5be4bb332140edadd84016bd5122385db1a6f7"),
            ("Bonjour", "fr-FR", "ff052af16f32a1d3f23091ed464fafdae2573249"),
            ("olá", "pt_BR", "46f0c924df328cca4a59eaa84a7116bc811f097e"),
            ("안녕하세요", "ko-KR", "e712bd10bde1c21c08d6f9e1957cff69eafba2e9"),
            ("emoji 😀 test", "de-DE", "16d271c008aec964ff304168abe25591888ce5bc"),
            ("x", "", "3edcb4110a905f709814b4d42597122af4957546"),
        ];
        for (text, lang, key) in cases {
            assert_eq!(cache_key(text, lang), key, "{text} {lang}");
        }
    }

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(
            encode_uri_component("a b'()!*~-_.ü😀/?&=+#"),
            "a%20b'()!*~-_.%C3%BC%F0%9F%98%80%2F%3F%26%3D%2B%23"
        );
        assert_eq!(encode_uri_component("今日は"), "%E4%BB%8A%E6%97%A5%E3%81%AF");
    }

    #[test]
    fn mp3_sniffing() {
        assert!(looks_like_mp3(&fake_mp3(0)));
        let mut id3 = vec![0u8; 300];
        id3[..3].copy_from_slice(b"ID3");
        assert!(looks_like_mp3(&id3));
        assert!(!looks_like_mp3(&fake_mp3(0)[..255]));
        assert!(!looks_like_mp3(b"<html>".repeat(100).as_slice()));
    }

    #[test]
    fn reads_the_proxy_from_scutil() {
        let on = "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n  }\n  HTTPSEnable : 1\n  HTTPSPort : 7890\n  HTTPSProxy : 127.0.0.1\n  __SCOPED__ : <dictionary> {\n    en0 : <dictionary> {\n      HTTPSEnable : 0\n    }\n  }\n}\n";
        assert_eq!(parse_scutil_proxy(on).as_deref(), Some("http://127.0.0.1:7890"));
        let off = "<dictionary> {\n  HTTPEnable : 0\n  HTTPSEnable : 0\n  ProxyAutoConfigEnable : 0\n  SOCKSEnable : 0\n}\n";
        assert_eq!(parse_scutil_proxy(off), None);
    }

    #[test]
    fn caches_on_disk_with_the_old_names_and_backs_off() {
        let dir = temp_dir("cache");
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let voice = Arc::new(OnlineVoice::with_source(
            dir.clone(),
            Box::new(move |text, _lang| {
                counter.fetch_add(1, Ordering::SeqCst);
                if text == "bad" {
                    Err("offline".into())
                } else {
                    Ok(fake_mp3(1))
                }
            }),
        ));
        let clip = voice.get("hello world", "en-US").expect("clip");
        assert_eq!(clip.mime, "audio/mpeg");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // 存盘在另一条线程上：等它写完
        let file = dir.join("2af1cbc6ed778b4af8e9461f6fb0a29013e85544.mp3");
        for _ in 0..100 {
            if fs::metadata(&file).is_ok_and(|m| m.len() == 400) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(&file).unwrap(), fake_mp3(1));
        // 第二次从内存里拿，不再请求
        assert!(voice.get("hello world", "en-US").is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 别的实例（下次启动）从磁盘上拿；Electron 版存下的文件一样认
        fs::write(dir.join(format!("{}.mp3", cache_key("食べる", "ja-JP"))), fake_mp3(2)).unwrap();
        let fresh = Arc::new(OnlineVoice::with_source(dir.clone(), Box::new(|_, _| Err("no network".into()))));
        assert_eq!(*fresh.get("hello world", "en-US").unwrap().data, fake_mp3(1));
        assert_eq!(*fresh.get("食べる", "ja-JP").unwrap().data, fake_mp3(2));

        // 连着失败三次：歇一会儿，这期间不再去请求
        for _ in 0..3 {
            assert!(voice.get("bad", "en-US").is_none());
        }
        assert!(voice.paused());
        let before = calls.load(Ordering::SeqCst);
        assert!(voice.get("bad", "en-US").is_none());
        assert_eq!(calls.load(Ordering::SeqCst), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prunes_the_oldest_first() {
        let dir = temp_dir("prune");
        fs::create_dir_all(&dir).unwrap();
        let base = SystemTime::now() - Duration::from_secs(1000);
        for (i, name) in ["c.mp3", "a.mp3", "b.mp3"].iter().enumerate() {
            let path = dir.join(name);
            fs::write(&path, vec![0u8; 100]).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(base + Duration::from_secs(i as u64 * 10)).unwrap();
        }
        fs::write(dir.join("keep.txt"), vec![0u8; 1000]).unwrap();
        prune_dir(&dir, 150).unwrap();
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["b.mp3", "keep.txt"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
