//! 应用里所有的定时器。JS 版到处是 setTimeout / setInterval；这里每种定时器有个名字，
//! 同名的再设一次就是「clearTimeout 再 setTimeout」。事件循环每次醒来取走到点的，交给 Core 处理。

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 各部分自己的定时器在各自的文件里定义（`SpeechTimer` 等），这里只把它们串起来
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Timer {
    // 管理窗口 / 菜单栏 / 退出
    PushState,
    TrayUpdate,
    DockHide,
    // 自动更新：隔一阵醒来看一眼该不该查
    UpdateCheck,
    ForceExit,
    // 弹幕引擎
    EngineTick,
    EngineSnooze,
    // 弹幕窗口和卡片
    OverlaySync,
    CursorPoll,
    CardHide,
    CardDestroy,
    TouchBarCardWatch,
    // 划词查词的小按钮过一会儿自己收掉
    PickHide,
    // 收件箱、抄到 iCloud
    InboxDrain,
    InboxRescan,
    CloudWrite,
    Speech(crate::speech::SpeechTimer),
    TouchBar(crate::touchbar::TouchBarTimer),
    Audio(crate::audio_watch::AudioTimer),
    Reader(crate::reader_host::ReaderTimer),
    Lookup(crate::lookup::LookupTimer),
    // 开发 / 测试用（见 dev.rs）
    DevEval,
}

#[derive(Default)]
pub struct Timers {
    due: HashMap<Timer, Instant>,
}

impl Timers {
    /// setTimeout：同名的旧定时器作废。
    pub fn set(&mut self, timer: Timer, delay_ms: u64) {
        self.due.insert(timer, Instant::now() + Duration::from_millis(delay_ms));
    }

    /// 没设过才设（JS 里 `if (!this.timer) this.timer = setTimeout(...)` 的写法）。
    pub fn set_if_unset(&mut self, timer: Timer, delay_ms: u64) {
        if !self.due.contains_key(&timer) {
            self.set(timer, delay_ms);
        }
    }

    pub fn clear(&mut self, timer: &Timer) {
        self.due.remove(timer);
    }

    pub fn is_set(&self, timer: &Timer) -> bool {
        self.due.contains_key(timer)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.due.values().min().copied()
    }

    /// 取走所有到点的（按到点的先后）。
    pub fn take_due(&mut self, now: Instant) -> Vec<Timer> {
        let mut due: Vec<(Instant, Timer)> = self.due.iter().filter(|(_, at)| **at <= now).map(|(t, at)| (*at, t.clone())).collect();
        due.sort_by_key(|(at, _)| *at);
        for (_, t) in &due {
            self.due.remove(t);
        }
        due.into_iter().map(|(_, t)| t).collect()
    }
}
