//! 把词库抄一份到 iCloud 云盘的「While Reader/library.json」（原 `src/main/cloud-export.js`），
//! 手机上的应用（比如眼镜上背词的那个）从那里读。
//!
//! 单向：只往外写，不从那里读回来。要往词库里加东西，走 inbox/。
//! 词库每次变化都会有变化标记（记一次曝光也算），所以这里攒一会儿再写，内容没变就不写——
//! 不然 iCloud 会跟着不停地上传同一个文件。
//!
//! 和 JS 版不同，这里不监听词库、不开定时器：应用每次从 `Library::take_changed` 取到变化时调 [`CloudExport::write_soon`]，
//! 看 [`CloudExport::due`]，到点了调 [`CloudExport::on_timer`]。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::library::Library;
use crate::store::write_atomic;

/// iCloud 云盘里放词库的文件夹；这台电脑没开 iCloud 云盘（或者不是 macOS）就返回 None。
pub fn cloud_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(std::env::home_dir)?;
    cloud_dir_in(&home)
}

/// 同 [`cloud_dir`]，家目录由调用者给（测试用）。
pub fn cloud_dir_in(home: &Path) -> Option<PathBuf> {
    let drive = home
        .join("Library")
        .join("Mobile Documents")
        .join("com~apple~CloudDocs");
    drive.exists().then(|| drive.join("While Reader"))
}

#[derive(Serialize)]
struct Snapshot<'a> {
    app: &'static str,
    version: i64,
    decks: Vec<SnapshotDeck<'a>>,
}

#[derive(Serialize)]
struct SnapshotDeck<'a> {
    id: &'a str,
    name: &'a str,
    lang: String,
    cards: Vec<SnapshotCard<'a>>,
}

#[derive(Serialize)]
struct SnapshotCard<'a> {
    id: &'a str,
    front: &'a str,
    reading: &'a str,
    back: &'a str,
    example: &'a str,
    note: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    accent: Option<&'a str>,
}

/// 给别的设备看的词库：所有词库的名字、朗读语言和卡片内容，不带学习进度。
/// 里面不放时间戳，内容没变时写出来的字符串一模一样，可以拿来判断要不要重写文件。
/// （和 JS 版的 `JSON.stringify` 一个字节都不差：手机那边、以及老版本写下的文件都拿它整串比较。）
pub fn cloud_snapshot(library: &Library) -> String {
    let snapshot = Snapshot {
        app: "while-reader",
        version: 1,
        decks: library
            .decks()
            .iter()
            .map(|deck| SnapshotDeck {
                id: &deck.id,
                name: &deck.name,
                // 「自动」的换成猜出来的语言，读的一方不用再猜一遍
                lang: library.speech_lang(deck),
                cards: deck
                    .cards
                    .iter()
                    .map(|c| SnapshotCard {
                        id: &c.id,
                        front: &c.front,
                        reading: &c.reading,
                        back: &c.back,
                        example: &c.example,
                        note: &c.note,
                        accent: c.accent.as_deref().filter(|a| !a.is_empty()),
                    })
                    .collect(),
            })
            .collect(),
    };
    serde_json::to_string(&snapshot).unwrap_or_default()
}

#[derive(Debug)]
pub struct CloudExport {
    dir: Option<PathBuf>,
    delay: Duration,
    /// 「稍后写」的到期时刻；第一次 write_soon 定下，之后的不往后推（和 JS 的 setTimeout 一样）
    due: Option<Instant>,
    /// 上次写下去（或者启动时文件里已经有）的内容
    written: Option<String>,
    /// start 过了、还没 dispose（JS 版在这段时间里监听着词库的 'change'）
    listening: bool,
}

impl CloudExport {
    /// dir：[`cloud_dir`] 的结果。词库变化之后攒 3 秒再写。
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self::with_delay(dir, 3000)
    }

    pub fn with_delay(dir: Option<PathBuf>, delay_ms: u64) -> Self {
        CloudExport {
            dir,
            delay: Duration::from_millis(delay_ms),
            due: None,
            written: None,
            listening: false,
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// 云盘里的那个文件
    pub fn file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("library.json"))
    }

    /// 读一下云盘里现在的内容（一样就不重写），然后写一份。没有 iCloud 云盘时什么都不做。
    pub fn start(&mut self, library: &Library) {
        let Some(file) = self.file() else { return };
        self.written = fs::read(&file)
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        self.listening = true;
        self.write(library);
    }

    /// 词库变了：攒一会儿再写。没 start（或者没有 iCloud 云盘）时不理。
    pub fn write_soon(&mut self, now: Instant) {
        if self.listening && self.due.is_none() {
            self.due = Some(now + self.delay);
        }
    }

    /// 什么时候该写了（没有要写的就是 None）
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// 到点了就写
    pub fn on_timer(&mut self, now: Instant, library: &Library) {
        if self.due.is_some_and(|due| due <= now) {
            self.write(library);
        }
    }

    /// 马上写（内容没变就不写）
    pub fn write(&mut self, library: &Library) {
        self.due = None;
        let Some(file) = self.file() else { return };
        let snapshot = cloud_snapshot(library);
        if self.written.as_deref() == Some(snapshot.as_str()) {
            return;
        }
        // 先写临时文件再改名：读的一方不会读到写了一半的
        match write_atomic(&file, snapshot.as_bytes()) {
            Ok(()) => self.written = Some(snapshot),
            Err(err) => eprintln!("[cloud] 写 iCloud 云盘里的词库失败：{err}"),
        }
    }

    /// 不再跟着词库写。退出前还有没写出去的修改：现在写
    pub fn dispose(&mut self, library: &Library) {
        self.listening = false;
        if self.due.is_some() {
            self.write(library);
        }
    }
}
