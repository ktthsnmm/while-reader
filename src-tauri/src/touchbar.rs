//! Touch Bar 上的那一条弹幕轨道（原 `src/main/touchbar.js`）。
//!
//! 真正往 Touch Bar 上画的是一个小助手程序（`crates/wr-touchbar`）。这里负责把它启动起来、把卡片交给它、听它回话，
//! 不用的时候（关掉了、锁屏了、人走开了）把它结束掉——Touch Bar 随之还给当前应用。
//!
//! 原来的事件改成直接调用：'shown' → `engine_on_shown`；'part' → `engine_on_part`；'gone' → `engine_on_gone`
//! （None 是上面的都没了：被收掉了、小助手停了）；'tap' → `engine_on_touchbar_tap`；
//! 'hover'（用鼠标操作 Touch Bar 的工具 TouchBarCursor 的光标停到了它上面，它停住了）→ `engine_on_touchbar_hover`；
//! 'unhover'（光标离开了它，它还停着，等 resume）→ `overlay_release_touchbar_card`；
//! 'failed'（小助手起不来或显示不出来，已经放弃）→ `engine_on_touchbar_failed`。

use std::collections::HashMap;

use rand::Rng;
use serde_json::Value;
use wr_core::touchbar_item::{touch_bar_item, touch_bar_support};

use crate::core::Core;
use crate::helpers::{helper_path, Helper};
use crate::overlay::Surface;
use crate::timers::Timer;

const HELPER_NAME: &str = "wr-touchbar";
/// 一分钟里小助手意外退出这么多次，就不再重启（弹幕退回屏幕上显示）
const MAX_CRASHES: usize = 3;
const CRASH_WINDOW_MS: i64 = 60_000;
/// Touch Bar 没能把弹幕显示出来（多半是被系统的对话框之类占着）：过这么久再试
const ERROR_RETRY_MS: i64 = 5000;
/// 发出一条之后、小助手回话之前，先当轨道是占着的
const PENDING_MS: i64 = 1500;
/// 小助手说「上一条还没进完场」之后，隔这么久再试
const BUSY_RETRY_MS: i64 = 600;
/// 一条按说该飘完了、过了这么久小助手还没回报：当它已经没了（免得「飘完一条再飘下一条」一直等下去）
const DONE_SLACK_MS: i64 = 3000;
const REMEMBERED_CARDS: usize = 8;
/// 让它自己收拾（把 Touch Bar 还回去）再退出；过这么久还没退就强行结束
const QUIT_GRACE_MS: u64 = 1500;
/// 意外退出后隔这么久重启
const RESTART_MS: u64 = 500;

/// 这一部分自己的定时器
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TouchBarTimer {
    /// 意外退出后重启
    Restart,
    /// 叫它退出了、它还没退：强行结束（参数是那个小助手的 generation）
    Kill(u64),
}

pub struct TouchBarState {
    /// 'ok' 能用；'esc' 有 Touch Bar 但 Esc 键也在上面（不开放）；'none' 没有 Touch Bar；
    /// 'missing' 有 Touch Bar 但小助手程序不在；'failed' 这次运行里试过、不行
    availability: &'static str,
    active: bool,
    disposed: bool,
    child: Option<Helper>,
    /// 叫它退出了、还在等它退的旧小助手
    stopping: HashMap<u64, Helper>,
    generation: u64,
    ready: bool,
    /// 这个时刻之前轨道是占着的（上一条还没完全进场）
    busy_until: i64,
    crashes: Vec<i64>,
    /// 最近交出去的几张卡片（旧的在前）：用户在 Touch Bar 上点某一条时，要知道它是什么
    cards: Vec<(String, Value)>,
    /// Touch Bar 上现在飘着的：卡片 id → 最晚到什么时候该飘完（停住的是 i64::MAX）
    floating: HashMap<String, i64>,
}

impl Default for TouchBarState {
    fn default() -> Self {
        let support = detect_support();
        let availability = if support == "ok" && helper_path(HELPER_NAME).is_none() { "missing" } else { support };
        TouchBarState {
            availability,
            active: false,
            disposed: false,
            child: None,
            stopping: HashMap::new(),
            generation: 0,
            ready: false,
            busy_until: 0,
            crashes: Vec::new(),
            cards: Vec::new(),
            floating: HashMap::new(),
        }
    }
}

fn detect_support() -> &'static str {
    // 开发 / 测试用：WR_TOUCHBAR=off 当作没有 Touch Bar，force 当作有
    match std::env::var("WR_TOUCHBAR").as_deref() {
        Ok("off") => return "none",
        Ok("force") => return "ok",
        _ => {}
    }
    match std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.model"]).output() {
        Ok(out) if out.status.success() => touch_bar_support(&String::from_utf8_lossy(&out.stdout)),
        _ => "none",
    }
}

fn now() -> i64 {
    wr_core::js::now_ms()
}

/// JS 的 `Number(x) || 0` 再取不小于 0
fn ms(value: Option<&Value>) -> i64 {
    let n = match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        Some(Value::Bool(true)) => 1.0,
        _ => 0.0,
    };
    if n.is_finite() && n > 0.0 {
        n as i64
    } else {
        0
    }
}

fn id_of(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

impl Core {
    /// 这台机器能不能在 Touch Bar 上飘弹幕：'ok' | 'esc' | 'none' | 'missing' | 'failed'
    pub fn touchbar_availability(&self) -> &'static str {
        self.touchbar.availability
    }

    pub fn touchbar_usable(&self) -> bool {
        self.touchbar.availability == "ok"
    }

    pub fn touchbar_ready(&self) -> bool {
        self.touchbar.ready
    }

    /// Touch Bar 上现在飘着几条
    pub fn touchbar_afloat(&self) -> usize {
        let now = now();
        self.touchbar.floating.values().filter(|&&deadline| now <= deadline).count()
    }

    /// 这张卡片现在是不是正飘在 Touch Bar 上（1 或 0，和屏幕那边的写法一致）
    pub fn touchbar_afloat_of(&self, card_id: &str) -> usize {
        let now = now();
        usize::from(self.touchbar.floating.get(card_id).is_some_and(|&deadline| now <= deadline))
    }

    fn touchbar_clear_floating(&mut self) {
        if self.touchbar.floating.is_empty() {
            return;
        }
        self.touchbar.floating.clear();
        self.engine_on_gone(None, Surface::TouchBar);
    }

    /// 开 / 关。关的时候小助手直接结束，Touch Bar 上不留任何东西。
    pub fn touchbar_set_active(&mut self, active: bool) {
        let want = active && self.touchbar_usable() && !self.touchbar.disposed;
        if want == self.touchbar.active {
            return;
        }
        self.touchbar.active = want;
        if want {
            self.touchbar_start();
        } else {
            self.touchbar_stop();
        }
    }

    /// 现在交一条过去的话飘得出来吗
    pub fn touchbar_can_spawn(&self) -> bool {
        self.touchbar.ready && now() >= self.touchbar.busy_until
    }

    /// 交一条弹幕给 Touch Bar。轨道占着（或者小助手还没好）就返回 false，这一条不飘。
    pub fn touchbar_spawn(&mut self, payload: &Value) -> bool {
        if !self.touchbar_can_spawn() {
            return false;
        }
        self.touchbar.busy_until = now() + PENDING_MS;
        if let Some(id) = id_of(payload.get("id")) {
            let cards = &mut self.touchbar.cards;
            cards.retain(|(known, _)| *known != id);
            cards.push((id, payload.clone()));
            if cards.len() > REMEMBERED_CARDS {
                let extra = cards.len() - REMEMBERED_CARDS;
                cards.drain(..extra);
            }
        }
        let mut rng = rand::thread_rng();
        let item = touch_bar_item(payload, &self.settings.value, &mut || rng.gen::<f64>());
        let mut message = serde_json::Map::new();
        message.insert("cmd".into(), "show".into());
        if let Ok(Value::Object(fields)) = serde_json::to_value(&item) {
            message.extend(fields);
        }
        self.touchbar_send(&Value::Object(message))
    }

    pub fn touchbar_card_of(&self, card_id: &str) -> Option<Value> {
        self.touchbar.cards.iter().find(|(id, _)| id == card_id).map(|(_, card)| card.clone())
    }

    /// 被光标停住的这一条接着飘（它的详情卡片收起来了）
    pub fn touchbar_resume(&mut self, card_id: &str) {
        if self.touchbar.ready {
            self.touchbar_send(&serde_json::json!({ "cmd": "resume", "id": card_id }));
        }
    }

    /// 这张卡片不用再飘了（刚用快捷键标成了已眼熟）：最近交过去的要是它，就把 Touch Bar 上的收掉
    pub fn touchbar_dismiss(&mut self, card_id: &str) {
        if !self.touchbar.ready || self.touchbar.cards.last().map(|(id, _)| id.as_str()) != Some(card_id) {
            return;
        }
        self.touchbar_send(&serde_json::json!({ "cmd": "clear" }));
        self.touchbar.busy_until = 0;
        self.touchbar_clear_floating();
    }

    /// 应用退出时调用：结束小助手，并且此后不再启动
    pub fn touchbar_dispose(&mut self) {
        self.touchbar.disposed = true;
        self.touchbar.active = false;
        self.touchbar_stop();
    }

    // ───────────────────────── 小助手进程 ─────────────────────────

    fn touchbar_start(&mut self) {
        if self.touchbar.child.is_some() {
            return;
        }
        self.touchbar.generation += 1;
        let generation = self.touchbar.generation;
        match Helper::spawn(HELPER_NAME, &[], &[], generation, &self.tx, Core::touchbar_on_line, Core::touchbar_on_exit) {
            Ok(child) => {
                self.touchbar.child = Some(child);
                self.touchbar.ready = false;
                self.touchbar.busy_until = 0;
            }
            Err(err) => self.touchbar_give_up(&format!("启动失败：{err}")),
        }
    }

    fn touchbar_stop(&mut self) {
        let child = self.touchbar.child.take();
        self.touchbar.ready = false;
        self.touchbar.busy_until = 0;
        self.touchbar.cards.clear();
        self.touchbar_clear_floating();
        let Some(mut child) = child else { return };
        // 让它自己收拾（把 Touch Bar 还回去）再退出；万一没反应，过一会儿强行结束
        child.send(r#"{"cmd":"quit"}"#);
        child.close_stdin();
        let generation = child.generation;
        self.touchbar.stopping.insert(generation, child);
        self.timers.set(Timer::TouchBar(TouchBarTimer::Kill(generation)), QUIT_GRACE_MS);
    }

    fn touchbar_send(&mut self, message: &Value) -> bool {
        match self.touchbar.child.as_mut() {
            Some(child) => child.send(&message.to_string()),
            None => false,
        }
    }

    fn touchbar_on_line(&mut self, generation: u64, line: String) {
        if self.touchbar.child.as_ref().map(|c| c.generation) != Some(generation) {
            return;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else { return };
        let id = id_of(message.get("id"));
        let now = now();
        match message.get("event").and_then(Value::as_str).unwrap_or("") {
            "ready" => self.touchbar.ready = true,
            "shown" => {
                // 这一条完全进场并留出空隙之前，下一条飘不出来
                self.touchbar.busy_until = now + ms(message.get("enterMs"));
                let Some(id) = id else { return };
                self.touchbar.floating.insert(id.clone(), now + ms(message.get("totalMs")) + DONE_SLACK_MS);
                self.engine_on_shown(&id, Surface::TouchBar);
            }
            "done" => {
                // 这一条飘完了
                let Some(id) = id else { return };
                if self.touchbar.floating.remove(&id).is_some() {
                    self.engine_on_gone(Some(&id), Surface::TouchBar);
                }
            }
            "part" => {
                // 这一条的单词 / 例句完全滚进 Touch Bar 了
                let part = message.get("part").and_then(Value::as_str).unwrap_or("");
                if let Some(id) = id {
                    self.engine_on_part(Surface::TouchBar, &id, part);
                }
            }
            "busy" => self.touchbar.busy_until = self.touchbar.busy_until.max(now + BUSY_RETRY_MS),
            "tap" => {
                if let Some(id) = id {
                    self.engine_on_touchbar_tap(&id);
                }
            }
            "hover" => {
                // 停住了：什么时候飘完说不准了，等它接着飘时再定
                let Some(id) = id else { return };
                if let Some(deadline) = self.touchbar.floating.get_mut(&id) {
                    *deadline = i64::MAX;
                }
                let screen_x = message.get("screenX").and_then(Value::as_f64).unwrap_or(f64::NAN);
                self.engine_on_touchbar_hover(&id, screen_x);
            }
            "unhover" => {
                if let Some(id) = id {
                    self.overlay_release_touchbar_card(&id);
                }
            }
            "resumed" => {
                let Some(id) = id else { return };
                let total = ms(message.get("totalMs"));
                if let Some(deadline) = self.touchbar.floating.get_mut(&id) {
                    *deadline = now + total + DONE_SLACK_MS;
                }
            }
            "closed" => {
                // 用户点了 Touch Bar 左边的 ×：这一条到此为止，轨道空出来了
                self.touchbar.busy_until = 0;
                self.touchbar_clear_floating();
            }
            "error" => {
                // 这一条没飘出来。不算致命：Touch Bar 可能只是暂时被别的东西占着，过一会儿再试
                eprintln!("[touchbar] {}", message.get("message").and_then(Value::as_str).unwrap_or(""));
                self.touchbar.busy_until = now + ERROR_RETRY_MS;
            }
            "unsupported" => {
                let reason = message.get("reason").and_then(Value::as_str).filter(|r| !r.is_empty()).unwrap_or("这个系统版本不支持");
                let reason = reason.to_string();
                self.touchbar_give_up(&reason);
            }
            _ => {}
        }
    }

    fn touchbar_on_exit(&mut self, generation: u64) {
        if self.touchbar.stopping.remove(&generation).is_some() {
            self.timers.clear(&Timer::TouchBar(TouchBarTimer::Kill(generation)));
        }
        if self.touchbar.child.as_ref().map(|c| c.generation) != Some(generation) {
            return;
        }
        self.touchbar.child = None;
        self.touchbar.ready = false;
        self.touchbar_clear_floating();
        if !self.touchbar.active || self.touchbar.disposed {
            return;
        }

        // 没让它退它自己退了：重启，但别没完没了
        let now = now();
        self.touchbar.crashes.retain(|&at| now - at < CRASH_WINDOW_MS);
        self.touchbar.crashes.push(now);
        if self.touchbar.crashes.len() >= MAX_CRASHES {
            self.touchbar_give_up("小助手反复意外退出");
            return;
        }
        self.timers.set(Timer::TouchBar(TouchBarTimer::Restart), RESTART_MS);
    }

    fn touchbar_give_up(&mut self, reason: &str) {
        eprintln!("[touchbar] 放弃在 Touch Bar 上显示：{reason}");
        self.touchbar.availability = "failed";
        self.touchbar.active = false;
        self.touchbar_stop();
        self.engine_on_touchbar_failed();
    }

    pub fn touchbar_on_timer(&mut self, timer: &Timer) {
        match timer {
            Timer::TouchBar(TouchBarTimer::Restart) => {
                if self.touchbar.active && self.touchbar.child.is_none() {
                    self.touchbar_start();
                }
            }
            Timer::TouchBar(TouchBarTimer::Kill(generation)) => {
                if let Some(child) = self.touchbar.stopping.remove(generation) {
                    child.kill();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ms_reads_like_js_number_or_zero() {
        assert_eq!(ms(Some(&serde_json::json!(1200))), 1200);
        assert_eq!(ms(Some(&serde_json::json!("300"))), 300);
        assert_eq!(ms(Some(&serde_json::json!(-5))), 0);
        assert_eq!(ms(Some(&serde_json::json!("x"))), 0);
        assert_eq!(ms(None), 0);
    }
}
