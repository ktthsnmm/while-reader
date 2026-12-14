//! 收件箱（别的程序把词库文件放进数据目录的 inbox/，自动收进同名词库）的文件监听，
//! 和把词库抄一份到 iCloud 云盘（原 `src/main/inbox.js`、`src/main/cloud-export.js` 里开定时器、监听文件的那一层）。
//! 收文件、抄文件的逻辑本身在 wr_core::inbox / wr_core::cloud_export。

use std::time::Instant;

use notify::{RecursiveMode, Watcher};
use wr_core::cloud_export::{cloud_dir, CloudExport};
use wr_core::inbox::{Inbox, RESCAN_MS, SETTLE_MS};

use crate::core::Core;
use crate::timers::Timer;

#[derive(Default)]
pub struct InboxState {
    inbox: Option<Inbox>,
    watcher: Option<notify::RecommendedWatcher>,
    cloud: Option<CloudExport>,
}

impl Core {
    /// 应用没开时攒下的文件先一次收完，然后盯着这个文件夹
    pub fn inbox_start(&mut self) {
        let dir = self.data_dir.join("inbox");
        let mut inbox = Inbox::new(&dir);
        let results = inbox.start(&mut self.library);
        inbox_log(&results);
        self.inbox.inbox = Some(inbox);
        // 一次写入会触发好几个事件，攒一下再收
        let tx = self.tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
            Ok(_) => tx.call(|core| core.timers.set(Timer::InboxDrain, SETTLE_MS)),
            Err(err) => eprintln!("[inbox] {err}"),
        });
        match watcher {
            Ok(mut watcher) => match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => self.inbox.watcher = Some(watcher),
                Err(err) => eprintln!("[inbox] {err}"),
            },
            Err(err) => eprintln!("[inbox] {err}"),
        }
        // 兜底：系统的文件监听偶尔会漏事件，隔一阵自己再看一眼。只是列一次目录，没有文件时几乎不花时间
        self.timers.set(Timer::InboxRescan, RESCAN_MS);
        self.after_library_change();
    }

    fn inbox_drain(&mut self) {
        let Some(inbox) = self.inbox.inbox.as_mut() else { return };
        let results = inbox.drain(&mut self.library);
        inbox_log(&results);
        self.after_library_change();
    }

    pub fn inbox_dispose(&mut self) {
        self.inbox.watcher = None;
        self.inbox.inbox = None;
        self.timers.clear(&Timer::InboxDrain);
        self.timers.clear(&Timer::InboxRescan);
        if let Some(cloud) = self.inbox.cloud.as_mut() {
            cloud.dispose(&self.library);
        }
        self.timers.clear(&Timer::CloudWrite);
    }

    /// 词库抄一份到 iCloud 云盘，给手机上的应用读（没开 iCloud 云盘就不抄）。
    /// 用 WR_USER_DATA 把数据指到别处的（开发、测试用的副本）不抄：那个文件只有一份，别让测试数据把真的词库盖掉
    pub fn cloud_start(&mut self) {
        if std::env::var_os("WR_USER_DATA").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let mut cloud = CloudExport::new(cloud_dir());
        cloud.start(&self.library);
        self.inbox.cloud = Some(cloud);
    }

    /// 词库变了：攒一会儿再抄
    pub fn cloud_library_changed(&mut self) {
        let Some(cloud) = self.inbox.cloud.as_mut() else { return };
        let now = Instant::now();
        cloud.write_soon(now);
        if let Some(due) = cloud.due() {
            if !self.timers.is_set(&Timer::CloudWrite) {
                self.timers.set(Timer::CloudWrite, due.saturating_duration_since(now).as_millis() as u64);
            }
        }
    }

    pub fn inbox_on_timer(&mut self, timer: &Timer) {
        match timer {
            Timer::InboxDrain => self.inbox_drain(),
            Timer::InboxRescan => {
                self.inbox_drain();
                if self.inbox.inbox.is_some() && !self.quitting {
                    self.timers.set(Timer::InboxRescan, RESCAN_MS);
                }
            }
            Timer::CloudWrite => {
                if let Some(cloud) = self.inbox.cloud.as_mut() {
                    cloud.on_timer(Instant::now(), &self.library);
                }
            }
            _ => {}
        }
    }
}

fn inbox_log(results: &[wr_core::inbox::DrainResult]) {
    for r in results {
        eprintln!("[inbox] {} → 「{}」 新增 {}，跳过 {}，删除 {}", r.file, r.deck, r.added, r.skipped, r.removed);
    }
}
