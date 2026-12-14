//! 弹幕引擎（原 `src/main/engine.js`）：按设定的节奏挑词、交给屏幕上的覆盖层和（或）Touch Bar 去飘，
//! 并在弹幕真的飘出来之后记一次曝光。
//!
//! 读书（Beta）的时候书的正文由阅读器交给屏幕上的弹幕层去滚，词库弹幕先不飘；
//! 弹幕窗口开不开、人在不在电脑前，仍然由这里统一管。

use wr_core::i18n::tr;
use rand::Rng;
use serde_json::{json, Value};
use wr_core::defaults::state;
use wr_core::pace::{awaited_parts, clear_for_next, LastSpawn};
use wr_core::scheduler::{is_returning, Entry, Scheduler, P};

use crate::core::Core;
use crate::mac;
use crate::overlay::Surface;
use crate::speech::{SpeakCard, SpeakOptions, SpeakPart};
use crate::timers::Timer;

/// 人不在的时候，隔多久看一眼他回来没有
const IDLE_RECHECK_MS: u64 = 2000;
/// 键鼠这么久没动，Touch Bar 就自己变暗了（再过一会儿熄灭）：这时候往上面飘等于没人看
const TOUCH_BAR_DIM_SEC: f64 = 60.0;
/// 「两边都显示」时屏幕和 Touch Bar 各回报一次「飘出来了」，这么短时间内的同一张卡片只算一次曝光
const SAME_SHOW_MS: i64 = 3000;
/// 用快捷键标已眼熟时，「刚飘过的那一条」最多算到多久之前出来的
const RECENT_MARK_MS: i64 = 60_000;
/// 读书的时候隔多久看一眼人还在不在
const READING_CHECK_MS: u64 = 5000;
/// 「一条一条来」：上一条完了之后隔这么一小会儿再出下一条（几件事接连发生时也只出一条）
const NEXT_GAP_MS: u64 = 300;
/// 等上一条的时候，隔这么久自己再看一眼（万一「飘完了」「读完了」的通知没到）
const WAIT_RECHECK_MS: u64 = 2000;

#[derive(Default)]
pub struct EngineState {
    pub scheduler: Scheduler,
    pub snooze_until: i64,
    pub hover_hold: bool,
    /// 锁屏或睡眠中：这期间不留任何弹幕窗口在屏幕上
    pub away: bool,
    /// 应用正在退出：此后任何定时器、任何调用都不能再把弹幕窗口建回来
    pub stopped: bool,
    /// 显示弹幕的地方（屏幕上的窗口、Touch Bar）现在是不是开着。人走开时会先收起来，回来再打开
    pub surfaces_on: bool,
    last_shown: (Option<String>, i64),
    /// 刚用快捷键标成已眼熟的那一条和它标之前的进度：还是这一条的时候再按一次就撤销
    last_mark: Option<(String, Option<Entry>)>,
    /// 上一条交出去的弹幕（见 wr_core::pace）
    last: Option<LastSpawn>,
    /// 该出下一条了、但上一条还没完：先欠着，它一完就补上
    owed: bool,
    /// 上一次给管理窗口发「今天飘了几条」、更新菜单栏数字的时刻
    last_tick: i64,
    last_tray_count: i64,
}

fn now() -> i64 {
    wr_core::js::now_ms()
}

/// 系统空闲状态（同 Electron 的 powerMonitor.getSystemIdleState）：'locked' | 'idle' | 'active'
fn idle_state(threshold_sec: f64) -> &'static str {
    if mac::screen_locked() {
        "locked"
    } else if mac::idle_seconds() >= threshold_sec {
        "idle"
    } else {
        "active"
    }
}

impl Core {
    /// 用户想不想要弹幕（开关开着且不在暂停中）。
    pub fn engine_active(&self) -> bool {
        self.settings.value.enabled && now() >= self.engine.snooze_until
    }

    /// 此刻该不该有弹幕（屏幕上的窗口也好，Touch Bar 也好）。
    fn engine_showing(&self) -> bool {
        !self.engine.stopped && self.engine_active() && !self.engine.away
    }

    /// 弹幕往哪儿飘：'screen' | 'touchbar' | 'both'。这台机器的 Touch Bar 用不了的话，一律按屏幕来。
    fn engine_target(&self) -> &'static str {
        match self.settings.value.target.as_str() {
            "touchbar" if self.touchbar_usable() => "touchbar",
            "both" if self.touchbar_usable() => "both",
            _ => "screen",
        }
    }

    /// 应用退出时调用：停掉所有计时器，之后引擎不再做任何事。
    pub fn engine_stop(&mut self) {
        self.engine.stopped = true;
        self.speech_cancel();
        self.timers.clear(&Timer::EngineTick);
        self.timers.clear(&Timer::EngineSnooze);
    }

    pub fn engine_status(&self) -> Value {
        if !self.settings.value.enabled {
            return json!({ "state": "off", "until": 0 });
        }
        if now() < self.engine.snooze_until {
            return json!({ "state": "snoozed", "until": self.engine.snooze_until });
        }
        json!({ "state": "running", "until": 0 })
    }

    /// 开关、暂停、锁屏状态变化后调用：让显示弹幕的地方和计时器跟上。
    pub fn engine_refresh(&mut self) {
        if self.engine.stopped {
            return;
        }
        let showing = self.engine_showing();
        self.engine_set_surfaces(showing);
        self.timers.clear(&Timer::EngineTick);
        // 刚打开时很快飘出第一条，让用户立刻看到效果
        if showing {
            self.engine_arm(700);
        }
        self.on_engine_status();
    }

    /// 「弹幕显示在哪」变了：换地方，并且很快飘一条过去让用户看到。
    pub fn engine_retarget(&mut self) {
        if self.engine.stopped || !self.engine.surfaces_on {
            return;
        }
        self.engine_set_surfaces(true);
        self.engine_arm(700);
    }

    /// 按现在的显示位置，打开 / 收起屏幕上的弹幕窗口和 Touch Bar。
    fn engine_set_surfaces(&mut self, on: bool) {
        let target = self.engine_target();
        self.engine.surfaces_on = on;
        // 书只在屏幕上滚：读书的时候就算词库弹幕只显示在 Touch Bar 上，屏幕上的弹幕窗口也要开着
        let reading = self.reader_active();
        self.overlay_set_active(on && (target != "touchbar" || reading));
        self.touchbar_set_active(on && target != "screen");
        // 弹幕都收起来了，读到一半的也别读了
        if !on {
            self.speech_cancel();
            self.engine.last = None;
        }
    }

    /// 自动朗读跟着哪边的弹幕走（两边都显示时跟着屏幕），「上一条完了没有」也看这一边。
    fn engine_lead(&self) -> Surface {
        if self.engine_target() == "touchbar" {
            Surface::TouchBar
        } else {
            Surface::Screen
        }
    }

    /// 上一条飘完了 / 读完了（或者又近了一步）：欠着一条的话，隔一小会儿就去出。
    pub fn engine_settled(&mut self) {
        if self.engine.owed && !self.engine.stopped {
            self.engine_arm(NEXT_GAP_MS);
        }
    }

    /// 一条弹幕从屏幕上（或 Touch Bar 上）消失了。card_id 是 None：那里的都没了。
    pub fn engine_on_gone(&mut self, card_id: Option<&str>, surface: Surface) {
        let lead = surface == self.engine_lead();
        if let Some(last) = self.engine.last.as_mut() {
            if lead && card_id.is_none_or(|id| id == last.id) {
                // 先消失的是早先飘着的同一张卡片
                if card_id.is_some() && last.older > 0 {
                    last.older -= 1;
                } else {
                    last.gone = true;
                }
            }
        }
        // 它后面不会再有哪一部分露出来了：朗读那边不用再给它占着位置
        if lead {
            self.speech_release(card_id);
        }
        self.engine_settled();
    }

    /// 自动朗读：弹幕刚出现（cue）、单词 / 释义 / 例句完全露出来（word / back / example）。开着「出现时自动朗读」的话，
    /// 哪一部分露出来了读哪一部分——先看见、再听见，而不是字还没飘进来声音就先到了。
    pub fn engine_on_part(&mut self, surface: Surface, card_id: &str, part: &str) {
        // 两边都显示时，同一张卡片在屏幕和 Touch Bar 上各飘一遍：跟着屏幕上的读，不读两遍
        if surface != self.engine_lead() {
            return;
        }
        self.engine_speak_part(card_id, part);
        // 「读完一条再飘下一条」等的就是这个：这一部分露全了，该读的也交去读了
        let removed = match self.engine.last.as_mut() {
            Some(last) if last.id == card_id => last.parts.remove(part),
            _ => false,
        };
        if removed {
            self.engine_settled();
        }
    }

    fn engine_speak_part(&mut self, card_id: &str, part: &str) {
        let s = self.settings.value.clone();
        if !s.speak_on_appear {
            return;
        }
        // 这一条读不读，由它最先到的那部分决定：开了提示语就是提示语，否则是单词
        let cue = s.speak_cue;
        let back_roles: Vec<String> = if s.speak_back { vec!["back".into()] } else { vec![] };
        let mut example_roles: Vec<String> = Vec::new();
        if s.speak_example {
            example_roles.push("example".into());
            if s.speak_example_translation {
                example_roles.push("translation".into());
            }
        }
        // 这一条开头那部分读了的话，它就占着位置直到后面几部分都读完，别的弹幕不插进来
        let awaits = |core: &Core, start: bool| start.then(|| core.engine_awaited(card_id));
        match part {
            "cue" => {
                if cue {
                    let own = (None, awaits(self, true));
                    self.engine_speak(card_id, false, Some(SpeakPart::Cue), true, false, Some(own));
                }
            }
            "word" => {
                // 弹幕上不显示的部分（只显示正面时的释义、关掉了显示的例句）没有「出现」的时刻：跟在单词后面读
                let back_shown = s.content != "front";
                let example_shown = s.show_example;
                let mut roles = vec!["word".to_string()];
                if !back_shown {
                    roles.extend(back_roles);
                }
                if !example_shown {
                    roles.extend(example_roles);
                }
                let own = (Some("word".to_string()), awaits(self, !cue));
                self.engine_speak(card_id, false, Some(SpeakPart::Roles(roles)), !cue, false, Some(own));
            }
            "back" if !back_roles.is_empty() => {
                let own = (Some("back".to_string()), None);
                self.engine_speak(card_id, false, Some(SpeakPart::Roles(back_roles)), false, false, Some(own));
            }
            "example" if !example_roles.is_empty() => {
                let own = (Some("example".to_string()), None);
                self.engine_speak(card_id, false, Some(SpeakPart::Roles(example_roles)), false, false, Some(own));
            }
            _ => {}
        }
    }

    /// 这张卡片的弹幕有哪几部分要等露全了才读。
    fn engine_awaited(&self, card_id: &str) -> Vec<String> {
        match self.library.find_card(card_id) {
            Some((_, card)) => awaited_parts(&card.back, &card.example, &self.settings.value)
                .into_iter()
                .map(str::to_string)
                .collect(),
            None => Vec::new(),
        }
    }

    /// 读一张卡片。
    /// interrupt：打断正在读的（用户主动要听的时候）；part：只读其中几部分，不给就是整张（读哪些按设置）；
    /// start：这是自动朗读这一条的第一部分；hover：是鼠标停上去触发的（麦克风在用时不读）；
    /// own：自动朗读时，这是弹幕的哪一部分、这一条总共要等哪几部分
    pub fn engine_speak(
        &mut self,
        card_id: &str,
        interrupt: bool,
        part: Option<SpeakPart>,
        start: bool,
        hover: bool,
        own: Option<(Option<String>, Option<Vec<String>>)>,
    ) {
        let Some(card) = self.speak_card(card_id) else { return };
        let (piece, awaits) = own.unwrap_or((None, None));
        self.speech_speak(card, SpeakOptions { interrupt, hover, part, start, piece, awaits, rate: None }, None);
    }

    /// 一张卡片要读的内容（找不到这张卡片就是 None）
    pub fn speak_card(&self, card_id: &str) -> Option<SpeakCard> {
        let (deck, card) = self.library.find_card(card_id)?;
        Some(SpeakCard {
            id: Some(card_id.to_string()),
            front: card.front.clone(),
            reading: card.reading.clone(),
            back: card.back.clone(),
            example: card.example.clone(),
            lang: self.library.speech_lang(deck),
        })
    }

    /// 把一张卡片标成已眼熟；正在读它的话就别读了。
    fn engine_mark_familiar(&mut self, card_id: &str) -> bool {
        let changed = self.library.mark_card(card_id, state::FAMILIAR);
        if changed && self.speech_current_card().as_deref() == Some(card_id) {
            self.speech_cancel();
        }
        self.after_library_change();
        changed
    }

    /// 快捷键：把刚飘过的那条弹幕标成已眼熟，不用挪鼠标。屏幕上同时有好几条时，指的是最后出来的那一条。
    /// 还是这一条的时候再按一次就是撤销，进度恢复成标之前的样子。每次都在屏幕下方闪一句话说明做了什么。
    pub fn engine_toggle_recent_familiar(&mut self) {
        let (id, at) = self.engine.last_shown.clone();
        let found = id
            .filter(|_| now() - at < RECENT_MARK_MS)
            .and_then(|id| self.library.find_card(&id).map(|(_, card)| (id, card.front.clone())));
        let Some((id, front)) = found else {
            self.overlay_notice(tr("刚才没有弹幕飘过，没什么可标的", "No floating word just passed, nothing to mark"));
            return;
        };
        let name = if wr_core::js::len(&front) > 24 {
            format!("{}…", wr_core::js::slice(&front, 24))
        } else {
            front.clone()
        };
        if let Some((mark_id, before)) = self.engine.last_mark.clone() {
            if mark_id == id && self.library.unmark_familiar(&id, before.as_ref()) {
                self.engine.last_mark = None;
                self.after_library_change();
                self.overlay_notice(&wr_core::trf!("已撤销：{name} 还是未眼熟", "Undone: {name} is not familiar yet"));
                return;
            }
        }
        let before = self.library.snapshot(&id);
        if !self.engine_mark_familiar(&id) {
            self.overlay_notice(&wr_core::trf!("{name} 已经是已眼熟了", "{name} is already familiar"));
            return;
        }
        self.engine.last_mark = Some((id.clone(), before));
        self.overlay_dismiss(&id);
        self.touchbar_dismiss(&id);
        self.overlay_notice(&wr_core::trf!("已眼熟：{name}　再按一次撤销", "Familiar: {name}  Press again to undo"));
    }

    /// 锁屏 / 睡眠时收起弹幕窗口，回来后再恢复。正在读的书先停下，回来了由用户自己接着读。
    pub fn engine_set_away(&mut self, away: bool) {
        if self.engine.away == away {
            return;
        }
        self.engine.away = away;
        if away {
            self.reader_auto_pause("away");
        }
        self.engine_refresh();
    }

    /// 出现频率变了：按新的间隔重新计时。
    pub fn engine_rearm(&mut self) {
        if self.timers.is_set(&Timer::EngineTick) {
            let delay = self.engine_next_delay();
            self.engine_arm(delay);
        }
    }

    pub fn engine_snooze(&mut self, minutes: &Value) {
        if self.engine.stopped {
            return;
        }
        let minutes = wr_core::js::number(Some(minutes)).unwrap_or(0.0).clamp(1.0, 24.0 * 60.0);
        let ms = (minutes * 60_000.0) as i64;
        self.engine.snooze_until = now() + ms;
        self.timers.set(Timer::EngineSnooze, ms as u64 + 50);
        self.engine_refresh();
    }

    pub fn engine_clear_snooze(&mut self) {
        self.engine.snooze_until = 0;
        self.timers.clear(&Timer::EngineSnooze);
    }

    pub fn engine_resume(&mut self) {
        self.engine_clear_snooze();
        self.engine_refresh();
    }

    /// 设置页的「试飘一条」：不管空闲检测，立刻来一条。
    pub fn engine_preview_now(&mut self) -> Value {
        if !self.engine_showing() {
            return json!({ "ok": false, "reason": "off" });
        }
        if self.reader_active() {
            return json!({ "ok": false, "reason": "reading" });
        }
        // 之前因为没人在而收起了：有人点按钮说明人回来了
        if !self.engine.surfaces_on {
            self.engine_set_surfaces(true);
        }
        let ready = if self.engine_target() == "touchbar" { self.touchbar_ready() } else { self.overlay_has_ready_window() };
        if !ready {
            return json!({ "ok": false, "reason": "starting" });
        }
        match self.engine_spawn_one() {
            "ok" => json!({ "ok": true }),
            reason => json!({ "ok": false, "reason": reason }),
        }
    }

    fn engine_arm(&mut self, delay_ms: u64) {
        self.timers.set(Timer::EngineTick, delay_ms);
    }

    /// 间隔在设定值的 0.5–1.5 倍之间随机，平均下来就是设定值。
    fn engine_next_delay(&self) -> u64 {
        (self.settings.value.interval_sec * 1000.0 * (0.5 + rand::thread_rng().gen::<f64>())) as u64
    }

    pub fn engine_on_timer(&mut self, timer: &Timer) {
        match timer {
            Timer::EngineTick => self.engine_tick(),
            Timer::EngineSnooze => self.engine_resume(),
            _ => {}
        }
    }

    fn engine_tick(&mut self) {
        self.engine.owed = false;
        if !self.engine_showing() {
            return;
        }
        if self.engine_user_is_gone() {
            // 人不在：不光不飘，连弹幕窗口也收起来，息屏、唤醒这些过程里屏幕上没有我们的东西。
            // 之后每隔一小会儿看一眼人回来没有。正在读的书先停下，不然它会自己一直往后滚。
            self.reader_auto_pause("idle");
            self.engine_set_surfaces(false);
            self.engine_arm(IDLE_RECHECK_MS);
            return;
        }
        if !self.engine.surfaces_on {
            // 人回来了
            self.engine_set_surfaces(true);
            self.engine_arm(700);
            return;
        }
        if self.reader_active() {
            // 读书的时候词库弹幕不飘，只隔一会儿看看人还在不在
            self.reader_heartbeat(mac::idle_seconds());
            self.engine_arm(READING_CHECK_MS);
            return;
        }
        if !self.engine.hover_hold {
            if !self.engine_clear_for_next() {
                // 「一条一条来」：上一条还没飘完 / 没读完。这一条先欠着，它一完就补上（见 engine_settled）
                self.engine.owed = true;
                self.engine_arm(WAIT_RECHECK_MS);
                return;
            }
            self.engine_spawn_one();
        }
        let delay = self.engine_next_delay();
        self.engine_arm(delay);
    }

    /// 屏幕上的弹幕是不是弹来弹去的那种（只显示在 Touch Bar 上时，Touch Bar 照样横着飘）
    fn engine_bouncing(&self) -> bool {
        self.settings.value.motion == "bounce" && self.engine_target() != "touchbar"
    }

    /// 弹来弹去的那条碰到了边：挑下一个词交给这个窗口，弹幕层把它换上去。
    /// 和定时出词一样，没在显示、在读书、鼠标停在弹幕上的时候都不换。
    pub fn engine_on_bounce(&mut self, label: &str) {
        if !self.engine_bouncing()
            || !self.engine_showing()
            || !self.engine.surfaces_on
            || self.engine.hover_hold
            || self.reader_active()
        {
            return;
        }
        self.overlay.prefer = Some(label.to_string());
        self.engine_spawn_one();
        self.overlay.prefer = None;
    }

    /// 现在能不能出下一条（「飘完一条再飘下一条」「读完一条再飘下一条」，都没开就随时能出）。
    fn engine_clear_for_next(&self) -> bool {
        if self.engine_bouncing() {
            // 弹来弹去：屏幕上只有一条，换词靠它碰边。定时器只在屏幕上一条都没有时放出第一条
            let mut s = self.settings.value.clone();
            s.one_at_a_time = true;
            s.wait_for_speech = false;
            return clear_for_next(&s, now(), self.overlay_afloat(), true, self.engine.last.as_ref());
        }
        clear_for_next(
            &self.settings.value,
            now(),
            self.overlay_afloat() + self.touchbar_afloat(),
            self.speech_idle(),
            self.engine.last.as_ref(),
        )
    }

    /// 人不在电脑前：锁屏，或长时间没有任何键鼠输入。这时候继续飘的话，
    /// 开着机过一夜整个词库都会被错误地记成「已眼熟」。
    fn engine_user_is_gone(&self) -> bool {
        let s = &self.settings.value;
        // 书正在滚的时候，人多半就是不碰键盘鼠标在看：用读书自己的那个（更长的）时限
        let minutes = if self.reader_playing() { s.book_idle_min } else { s.idle_pause_min };
        let threshold = if minutes > 0 { minutes as f64 * 60.0 } else { 24.0 * 3600.0 };
        matches!(idle_state(threshold), "idle" | "locked")
    }

    /// 挑一张卡片飘出去。返回 'ok' | 'empty'（没有可飘的内容）| 'busy'（现在飘不出来）
    fn engine_spawn_one(&mut self) -> &'static str {
        let target = self.engine_target();
        // 只在 Touch Bar 上显示时，飘不出来就先不挑词：免得白白占掉这一次出场机会
        if target == "touchbar" && !self.engine_touchbar_is_free() {
            return "busy";
        }
        let settings = self.settings.value.clone();
        let (decks, progress) = self.library.decks_and_progress_mut();
        let Some(picked) = self.engine.scheduler.pick(decks, progress, &settings) else { return "empty" };
        let (deck, card) = (picked.deck, picked.card);
        let entry = progress.cards.get(&card.id).copied();
        let payload = json!({
            "id": card.id,
            "front": card.front,
            "reading": card.reading,
            "accent": card.accent,
            "back": card.back,
            "example": card.example,
            "note": card.note,
            "deck": deck.name,
            "color": deck.color,
            "lang": Value::Null,
            "seen": entry.map(|e| wr_core::js::num_value(e[P::SEEN])).unwrap_or(json!(0)),
            // 以前标过已眼熟、这次是返生回来的（悬停卡片上会注明）
            "returning": is_returning(entry.as_ref()),
        });
        let (card_id, back, example) = (card.id.clone(), card.back.clone(), card.example.clone());
        let deck_id = deck.id.clone();
        let mut payload = payload;
        if payload["accent"].is_null() {
            // JS 版里没有音调的卡片 accent 是 undefined，发过去就没有这个键
            payload.as_object_mut().map(|o| o.remove("accent"));
        }
        // 朗读时用什么语言（跟着词库走）
        payload["lang"] = json!(self.library.deck(&deck_id).map(|d| self.library.speech_lang(d)).unwrap_or_default());

        let lead_is_touchbar = target == "touchbar";
        let older = if lead_is_touchbar { self.touchbar_afloat_of(&card_id) } else { self.overlay_afloat_of(&card_id) };
        let spawned = if lead_is_touchbar { self.touchbar_spawn(&payload) } else { self.overlay_spawn(&payload) };
        if !spawned {
            return "busy";
        }
        // 两边都显示：以屏幕为主，Touch Bar 上有空就跟着飘一遍，没空就算了
        if target == "both" && self.engine_touchbar_is_free() {
            self.touchbar_spawn(&payload);
        }
        self.engine.last = Some(LastSpawn {
            id: card_id,
            at: now(),
            shown: false,
            gone: false,
            older,
            parts: awaited_parts(&back, &example, &self.settings.value).into_iter().collect(),
        });
        "ok"
    }

    fn engine_touchbar_is_free(&self) -> bool {
        self.touchbar_can_spawn() && mac::idle_seconds() < TOUCH_BAR_DIM_SEC
    }

    pub fn engine_on_shown(&mut self, card_id: &str, surface: Surface) {
        let lead = surface == self.engine_lead();
        if let Some(last) = self.engine.last.as_mut() {
            if last.id == card_id && lead {
                last.shown = true;
            }
        }
        // 弹幕在路上的这段时间里卡片可能已经被删了
        if self.library.find_card(card_id).is_none() {
            return;
        }
        // 弹幕刚出现：开了提示语的话，先说一句「注意咯」之类的，单词等它完全露出来再读
        self.engine_on_part(surface, card_id, "cue");
        // 「两边都显示」时屏幕和 Touch Bar 都会来报到：同一张卡片只算一次
        let now = now();
        let repeat = self.engine.last_shown.0.as_deref() == Some(card_id) && now - self.engine.last_shown.1 < SAME_SHOW_MS;
        self.engine.last_shown = (Some(card_id.to_string()), now);
        // 又飘出来一条新的：快捷键指的就是它了，上一条不能再用快捷键撤销
        if self.engine.last_mark.as_ref().is_some_and(|(id, _)| id != card_id) {
            self.engine.last_mark = None;
        }
        if repeat && self.engine_target() == "both" {
            return;
        }
        let progress = self.library.progress_mut();
        self.engine.scheduler.mark_shown(progress, card_id);
        self.library.record_shown();
        self.after_library_change();
        self.on_engine_shown();
    }

    // ───────────────────────── 别处来的通知（原 Engine 构造函数里的监听） ─────────────────────────

    pub fn engine_on_hover(&mut self, active: bool) {
        self.engine.hover_hold = active;
    }

    /// 鼠标停到弹幕上（开了「悬停时朗读」才读）
    pub fn engine_on_hover_card(&mut self, card_id: &str) {
        if self.settings.value.speak_on_hover {
            self.engine_speak(card_id, true, None, true, true, None);
        }
    }

    /// 悬停卡片上的「已眼熟」：眼熟不眼熟由用户自己说了算
    pub fn engine_on_mark(&mut self, card_id: &str, source: Surface) {
        self.engine_mark_familiar(card_id);
        // Touch Bar 上停着的那一条的卡片：那一条也收掉
        if source == Surface::TouchBar {
            self.touchbar_dismiss(card_id);
        }
    }

    /// Touch Bar 上的一条被鼠标停住了（用 TouchBarCursor 在 Touch Bar 上移动鼠标时）：在屏幕上显示它的详情卡片，
    /// 卡片收起来之后它接着飘
    pub fn engine_on_touchbar_hover(&mut self, card_id: &str, screen_x: f64) {
        let shown = match self.touchbar_card_of(card_id) {
            Some(card) => self.overlay_show_touchbar_card(&card, screen_x),
            None => false,
        };
        if !shown {
            self.touchbar_resume(card_id);
        }
    }

    /// 在 Touch Bar 上点了一下（开了「悬停时朗读」才读）
    pub fn engine_on_touchbar_tap(&mut self, card_id: &str) {
        if self.settings.value.speak_on_hover {
            self.engine_speak(card_id, true, None, true, false, None);
        }
    }

    /// Touch Bar 用不了了（小助手起不来）：退回屏幕上显示，并告诉设置页
    pub fn engine_on_touchbar_failed(&mut self) {
        self.engine_refresh();
        self.push_state();
    }

    /// 引擎状态变了（原 'status' 事件）
    fn on_engine_status(&mut self) {
        self.tray_update_soon();
        self.push_state();
    }

    /// 记了一次曝光（原 'shown' 事件）
    fn on_engine_shown(&mut self) {
        let now = now();
        if now - self.engine.last_tick > 1500 {
            self.engine.last_tick = now;
            let today = serde_json::to_value(self.library.today()).unwrap_or(Value::Null);
            self.manager_send(json!({ "type": "tick", "today": today }));
        }
        if now - self.engine.last_tray_count > 20_000 {
            self.engine.last_tray_count = now;
            self.tray_update_soon();
        }
    }
}
