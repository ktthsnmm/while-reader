//! 对应 test/scheduler.test.js。
//!
//! 「状态只有两种」那一条里的 `STATE_LABELS`（给人看的状态名）只有页面那边的 JS 在用，defaults.rs 里没有，那一句没移植。

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use indexmap::IndexSet;
use serde_json::json;
use wr_core::defaults::{sanitize, state as STATE, Settings};
use wr_core::js;
use wr_core::library::{Card, Deck};
use wr_core::scheduler::{
    count_states, due_of, empty_progress, is_familiar, is_returning, migrate_entry, revive_delay,
    set_card_state, state_of, Counts, Entry, Progress, Scheduler, P, PROGRESS_VERSION, REVIVE_DAYS,
};

/// 可复现的伪随机数（和 JS 测试里的 seeded 一模一样）
fn seeded(seed: u32) -> impl FnMut() -> f64 + Send + 'static {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(s) / 4_294_967_296.0
    }
}

fn make_deck(id: &str, count: usize, enabled: bool) -> Deck {
    Deck {
        id: id.to_string(),
        enabled,
        cards: (0..count)
            .map(|i| Card {
                id: format!("{id}-{i}"),
                ..Card::default()
            })
            .collect(),
        ..Deck::default()
    }
}

/// 飘 times 次，返回依次飘了谁
fn run(
    scheduler: &mut Scheduler,
    decks: &[Deck],
    progress: &mut Progress,
    settings: &Settings,
    times: usize,
) -> Vec<String> {
    let mut shown = Vec::new();
    for _ in 0..times {
        let Some(picked) = scheduler.pick(decks, progress, settings) else {
            break;
        };
        let id = picked.card.id.clone();
        scheduler.mark_shown(progress, &id);
        shown.push(id);
    }
    shown
}

const DAY: f64 = 86_400_000.0;
const T0: i64 = 1_700_000_000_000;
const T0F: f64 = T0 as f64;

fn settings() -> Settings {
    Settings {
        pool_size: 5,
        ..Settings::default()
    }
}

/// `new Scheduler({ rng: seeded(seed) })`：真的时钟，记最近 12 条
fn plain(seed: u32) -> Scheduler {
    Scheduler::with(seeded(seed), js::now_ms, 12)
}

/// 一个可以拨动时钟的调度器
fn clocked(seed: u32) -> (Arc<AtomicI64>, Scheduler) {
    let clock = Arc::new(AtomicI64::new(T0));
    let c = clock.clone();
    let scheduler = Scheduler::with(seeded(seed), move || c.load(Ordering::SeqCst), 0);
    (clock, scheduler)
}

fn entry(values: [f64; 6]) -> Entry {
    Entry(values)
}

fn counts(
    total: usize,
    unfamiliar: usize,
    familiar: usize,
    rotating: usize,
    returning: usize,
) -> Counts {
    Counts {
        total,
        unfamiliar,
        familiar,
        rotating,
        returning,
    }
}

const NEW: f64 = STATE::NEW as f64;
const LEARNING: f64 = STATE::LEARNING as f64;
const FAMILIAR: f64 = STATE::FAMILIAR as f64;

/// 状态只有两种：未眼熟、已眼熟
#[test]
fn only_two_states() {
    assert_eq!([STATE::NEW, STATE::LEARNING, STATE::FAMILIAR], [0, 1, 2]);
    assert!(is_familiar(STATE::FAMILIAR));
    assert!(!is_familiar(STATE::LEARNING));
    assert!(!is_familiar(STATE::NEW));
    // 以前靠出现次数自动判眼熟的那两项设置没有了；老设置文件里留着的会被丢掉
    let defaults = Settings::default().to_map();
    assert!(!defaults.contains_key("graduateAfter"));
    assert!(!defaults.contains_key("reviewRatio"));
    let old = sanitize(&json!({ "graduateAfter": 15, "reviewRatio": 0.2, "poolSize": 30 }));
    assert!(!old.to_map().contains_key("graduateAfter"));
    assert!(!old.to_map().contains_key("reviewRatio"));
    assert_eq!(old.pool_size, 30);
    assert_eq!(empty_progress().version, PROGRESS_VERSION);
}

/// 没有可用条目时返回 null
#[test]
fn nothing_to_pick() {
    let mut s = plain(1);
    assert!(s.pick(&[], &mut empty_progress(), &settings()).is_none());
    assert!(s
        .pick(
            &[make_deck("a", 0, true)],
            &mut empty_progress(),
            &settings()
        )
        .is_none());
    assert!(s
        .pick(
            &[make_deck("a", 10, false)],
            &mut empty_progress(),
            &settings()
        )
        .is_none());
}

/// 脸熟轮换：未眼熟的里面同一时间只有一小批在轮换
#[test]
fn small_rotating_pool() {
    let decks = [make_deck("a", 200, true)];
    let mut progress = empty_progress();
    let shown = run(&mut plain(7), &decks, &mut progress, &settings(), 300);
    assert_eq!(
        shown.iter().collect::<HashSet<_>>().len(),
        5,
        "只应该出现池子里的那几条"
    );
    assert_eq!(
        count_states(&decks[0].cards, &progress),
        counts(200, 200, 0, 5, 0)
    );
}

/// 飘多少次都不会自动变成已眼熟：眼熟不眼熟由用户决定
#[test]
fn never_auto_familiar() {
    let decks = [make_deck("a", 200, true)];
    let mut progress = empty_progress();
    let shown = run(&mut plain(3), &decks, &mut progress, &settings(), 3000);
    assert_eq!(shown.len(), 3000);
    // 飘了三千次，还是最初进池的那 5 条，一条也没有自己「毕业」
    let unique: HashSet<&String> = shown.iter().collect();
    assert_eq!(unique.len(), 5);
    assert_eq!(count_states(&decks[0].cards, &progress).familiar, 0);
    for id in unique {
        assert_eq!(state_of(&progress, id), STATE::LEARNING);
        let seen = progress.cards[id.as_str()][P::SEEN];
        assert!(seen > 400.0, "每条都飘了几百次，实际 {seen}");
    }
}

/// 用户标成已眼熟：退出轮换、只偶尔露个面，腾出的位置由还没轮到的补上
#[test]
fn familiar_leaves_pool() {
    let decks = [make_deck("a", 20, true)];
    let mut progress = empty_progress();
    let (clock, mut scheduler) = clocked(5);
    let before: IndexSet<String> = run(&mut scheduler, &decks, &mut progress, &settings(), 60)
        .into_iter()
        .collect();
    assert_eq!(before.len(), 5);
    let known = before[0].clone();

    assert!(set_card_state(
        &mut progress,
        &known,
        STATE::FAMILIAR,
        clock.load(Ordering::SeqCst)
    ));
    assert_eq!(
        count_states(&decks[0].cards, &progress),
        counts(20, 19, 1, 4, 0)
    );

    let picks = run(&mut scheduler, &decks, &mut progress, &settings(), 400);
    let rare = picks.iter().filter(|id| **id == known).count();
    assert!(
        rare > 0 && (rare as f64) < 400.0 * 0.2,
        "已眼熟的只偶尔出现：400 次里 {rare} 次"
    );
    assert_eq!(
        state_of(&progress, &known),
        STATE::FAMILIAR,
        "露个面不改状态"
    );
    let after: HashSet<&String> = picks.iter().filter(|id| **id != known).collect();
    assert_eq!(after.len(), 5, "池子还是满的");
    assert_eq!(
        after
            .iter()
            .filter(|id| !before.contains(id.as_str()))
            .count(),
        1,
        "补进来一条新的"
    );
    assert_eq!(
        count_states(&decks[0].cards, &progress),
        counts(20, 19, 1, 5, 0)
    );
}

/// 不会连着出现同一条
#[test]
fn no_immediate_repeat() {
    let decks = [make_deck("a", 50, true)];
    let shown = run(
        &mut plain(11),
        &decks,
        &mut empty_progress(),
        &settings(),
        300,
    );
    for pair in shown.windows(2) {
        assert_ne!(pair[1], pair[0]);
    }
}

/// 停用的词库不出现；全都标成已眼熟的话照常飘已眼熟的，状态不变
#[test]
fn disabled_decks_and_all_familiar() {
    let decks = [make_deck("a", 3, true), make_deck("b", 50, false)];
    let mut progress = empty_progress();
    let (clock, mut scheduler) = clocked(13);
    let shown = run(&mut scheduler, &decks, &mut progress, &settings(), 100);
    assert!(shown.iter().all(|id| id.starts_with("a-")));
    for card in &decks[0].cards {
        set_card_state(
            &mut progress,
            &card.id,
            STATE::FAMILIAR,
            clock.load(Ordering::SeqCst),
        );
    }
    let again = run(&mut scheduler, &decks, &mut progress, &settings(), 60);
    assert_eq!(again.len(), 60, "每次都出得来");
    let mut unique: Vec<&String> = again.iter().collect::<IndexSet<_>>().into_iter().collect();
    unique.sort();
    assert_eq!(unique, ["a-0", "a-1", "a-2"]);
    assert_eq!(count_states(&decks[0].cards, &progress).familiar, 3);
    // 一张卡片都没有才是没有可飘的
    assert!(scheduler
        .pick(&[make_deck("b", 5, false)], &mut progress, &settings())
        .is_none());
}

/// 刚进池的头几次出现得密一些，之后和老面孔机会均等
#[test]
fn fresh_ones_come_more_often() {
    let decks = [make_deck("a", 2, true)];
    let mut progress = empty_progress();
    let s = Settings {
        pool_size: 2,
        ..settings()
    };
    let share = |progress: &mut Progress, seed: u32| {
        let rng = Arc::new(Mutex::new(seeded(seed)));
        let mut first = 0;
        // 每次用新的调度器，避开「最近出现过」的排除逻辑
        for _ in 0..4000 {
            let rng = rng.clone();
            let mut scheduler = Scheduler::with(move || (*rng.lock().unwrap())(), js::now_ms, 0);
            if scheduler.pick(&decks, progress, &s).unwrap().card.id == "a-0" {
                first += 1;
            }
        }
        f64::from(first) / 4000.0
    };
    // 一条刚进池，一条在池里飘了很久：刚进池的机会是三倍
    progress
        .cards
        .insert("a-0".into(), entry([LEARNING, 0.0, 0.0, 0.0, 0.0, 0.0]));
    progress
        .cards
        .insert("a-1".into(), entry([LEARNING, 400.0, 400.0, 0.0, 0.0, 0.0]));
    let first = share(&mut progress, 4);
    assert!(
        (first - 0.75).abs() < 0.03,
        "刚进池的应占四分之三左右，实际 {first}"
    );
    // 头几次过去之后就一样了：老是不眼熟的那一条不会因为飘得久而越来越少见
    progress
        .cards
        .insert("a-0".into(), entry([LEARNING, 8.0, 8.0, 0.0, 0.0, 0.0]));
    let later = share(&mut progress, 6);
    assert!(
        (later - 0.5).abs() < 0.03,
        "之后应各占一半左右，实际 {later}"
    );
}

/// 把池子调小后只轮换其中几条，不补新的
#[test]
fn smaller_pool_keeps_some() {
    let decks = [make_deck("a", 100, true)];
    let mut progress = empty_progress();
    let mut scheduler = plain(2);
    run(
        &mut scheduler,
        &decks,
        &mut progress,
        &Settings {
            pool_size: 10,
            ..settings()
        },
        30,
    );
    assert_eq!(count_states(&decks[0].cards, &progress).rotating, 10);
    let shown: HashSet<String> = run(
        &mut scheduler,
        &decks,
        &mut progress,
        &Settings {
            pool_size: 3,
            ..settings()
        },
        40,
    )
    .into_iter()
    .collect();
    assert!(shown.len() <= 3, "只应轮换 3 条，实际 {}", shown.len());
    assert_eq!(count_states(&decks[0].cards, &progress).rotating, 10);
}

/// 纯随机模式：所有未眼熟的机会均等，已眼熟的只偶尔出现
#[test]
fn random_mode() {
    let decks = [make_deck("a", 30, true)];
    let mut progress = empty_progress();
    let (clock, mut scheduler) = clocked(8);
    let known: Vec<String> = decks[0].cards[..5].iter().map(|c| c.id.clone()).collect();
    for id in &known {
        set_card_state(
            &mut progress,
            id,
            STATE::FAMILIAR,
            clock.load(Ordering::SeqCst),
        );
    }
    let picks = run(
        &mut scheduler,
        &decks,
        &mut progress,
        &Settings {
            mode: "random".into(),
            ..settings()
        },
        1000,
    );
    let unfamiliar: HashSet<&String> = picks.iter().filter(|id| !known.contains(id)).collect();
    assert_eq!(unfamiliar.len(), 25, "25 条未眼熟的都飘到了");
    // 5 条已眼熟的加起来占一成左右；一条未眼熟的平均占 3.6%
    let rare = picks.iter().filter(|id| known.contains(id)).count() as f64 / picks.len() as f64;
    assert!(rare > 0.05 && rare < 0.16, "已眼熟的占 {rare}");
    assert_eq!(count_states(&decks[0].cards, &progress).familiar, 5);
}

/// 标成已眼熟、标回未眼熟、重置
#[test]
fn mark_unmark_reset() {
    let mut progress = empty_progress();
    // 还没出现过的也可以直接标成已眼熟：算第一次，隔 1 天返生
    assert!(set_card_state(&mut progress, "x", STATE::FAMILIAR, T0));
    assert_eq!(
        progress.cards["x"],
        entry([FAMILIAR, 0.0, 0.0, 0.0, 1.0, T0F + DAY])
    );
    // 已经是已眼熟的再标一次：不算数，返生的日子不往后推
    assert!(!set_card_state(
        &mut progress,
        "x",
        STATE::FAMILIAR,
        T0 + 5000
    ));
    assert_eq!(
        progress.cards["x"],
        entry([FAMILIAR, 0.0, 0.0, 0.0, 1.0, T0F + DAY])
    );

    // 标回未眼熟：放回轮换池，遗忘曲线从头来
    progress.cards.insert(
        "y".into(),
        entry([FAMILIAR, 20.0, 0.0, 123.0, 3.0, T0F + 4.0 * DAY]),
    );
    assert!(set_card_state(
        &mut progress,
        "y",
        STATE::LEARNING,
        js::now_ms()
    ));
    assert_eq!(
        progress.cards["y"],
        entry([LEARNING, 20.0, 0.0, 123.0, 0.0, 0.0])
    );
    // 正在轮换的再标一次未眼熟：池里的次数清零，重新密集出现几次
    progress
        .cards
        .insert("z".into(), entry([LEARNING, 30.0, 30.0, 123.0, 0.0, 0.0]));
    assert!(set_card_state(
        &mut progress,
        "z",
        STATE::LEARNING,
        js::now_ms()
    ));
    assert_eq!(
        progress.cards["z"],
        entry([LEARNING, 30.0, 0.0, 123.0, 0.0, 0.0])
    );
    assert!(!set_card_state(
        &mut progress,
        "z",
        STATE::LEARNING,
        js::now_ms()
    ));
    // 还没轮到的本来就是未眼熟：不用动，也不会因此挤进轮换池
    assert!(!set_card_state(
        &mut progress,
        "never",
        STATE::LEARNING,
        js::now_ms()
    ));
    assert!(!progress.cards.contains_key("never"));

    // 重置：清掉记录
    assert!(set_card_state(&mut progress, "x", STATE::NEW, js::now_ms()));
    assert!(!progress.cards.contains_key("x"));
    assert_eq!(state_of(&progress, "x"), STATE::NEW);
    assert!(!set_card_state(
        &mut progress,
        "x",
        STATE::NEW,
        js::now_ms()
    ));
}

/// sanitizeSettings：非法值回落默认值，数值夹到合法范围
#[test]
fn sanitize_falls_back_and_clamps() {
    let d = Settings::default();
    assert_eq!(sanitize(&json!(null)), d);
    assert_eq!(sanitize(&json!({})), d);
    let s = sanitize(&json!({
        "speed": 99999, "fontSize": "abc", "opacity": -1, "region": "nope", "enabled": "yes", "poolSize": 0, "extra": 1
    }));
    assert_eq!(s.speed, 400);
    assert_eq!(s.font_size, d.font_size);
    assert_eq!(s.opacity, 0.1);
    assert_eq!(s.region, d.region);
    assert_eq!(s.enabled, d.enabled);
    assert_eq!(s.pool_size, 3);
    assert!(!s.to_map().contains_key("extra"));
    // 出现频率：最稀可以到 180 秒一条
    assert_eq!(sanitize(&json!({ "intervalSec": 180 })).interval_sec, 180.0);
    assert_eq!(sanitize(&json!({ "intervalSec": 600 })).interval_sec, 180.0);
    assert_eq!(sanitize(&json!({ "intervalSec": 0 })).interval_sec, 1.0);
}

/// sanitizeSettings：快捷键只接受合法写法，空字符串表示不设
#[test]
fn sanitize_shortcuts() {
    for ok in [
        "Control+Alt+D",
        "Command+Shift+F5",
        "Alt+Space",
        "Control+Alt+Shift+F12",
        "Command+/",
        "F9",
        "",
    ] {
        assert_eq!(
            sanitize(&json!({ "shortcutToggle": ok })).shortcut_toggle,
            ok
        );
    }
    for bad in [
        json!("Control+"),
        json!("Hyper+D"),
        json!("Control+Alt+dd"),
        json!("Control Alt D"),
        json!(42),
        json!(null),
        json!("+"),
    ] {
        assert_eq!(
            sanitize(&json!({ "shortcutToggle": bad })).shortcut_toggle,
            Settings::default().shortcut_toggle
        );
    }
}

// ───────────── 返生：已眼熟的按艾宾浩斯遗忘曲线变回未眼熟 ─────────────

/// 返生的时间表：标一次已眼熟隔 1 天，之后 2、4、7、15、30 天……越来越久
#[test]
fn revive_schedule() {
    assert_eq!(REVIVE_DAYS[..6], [1.0, 2.0, 4.0, 7.0, 15.0, 30.0]);
    assert_eq!(revive_delay(1.0), DAY);
    assert_eq!(revive_delay(2.0), 2.0 * DAY);
    assert_eq!(revive_delay(5.0), 15.0 * DAY);
    // 表用完了就一直按最后一个来；乱七八糟的输入当第一次
    assert_eq!(
        revive_delay(999.0),
        REVIVE_DAYS[REVIVE_DAYS.len() - 1] * DAY
    );
    assert_eq!(revive_delay(0.0), DAY);
    assert_eq!(revive_delay(f64::NAN), DAY);
}

/// 标成已眼熟之后到了时间就返生：变回未眼熟，要用户再标才算已眼熟，下一次隔得更久
#[test]
fn familiar_revives_on_schedule() {
    let decks = [make_deck("a", 1, true)];
    let mut progress = empty_progress();
    let (clock, mut scheduler) = clocked(9);
    let now = || clock.load(Ordering::SeqCst);
    run(&mut scheduler, &decks, &mut progress, &settings(), 6);
    set_card_state(&mut progress, "a-0", STATE::FAMILIAR, now());
    assert_eq!(
        progress.cards["a-0"],
        entry([FAMILIAR, 6.0, 0.0, T0F, 1.0, T0F + DAY])
    );
    assert_eq!(due_of(progress.cards.get("a-0")), T0F + DAY);

    // 还没到时间：只剩它一条，照常飘，但还是已眼熟
    clock.store(T0 + DAY as i64 - 1, Ordering::SeqCst);
    assert_eq!(
        scheduler
            .pick(&decks, &mut progress, &settings())
            .unwrap()
            .card
            .id,
        "a-0"
    );
    assert_eq!(state_of(&progress, "a-0"), STATE::FAMILIAR);

    // 到时间了：返生，变回未眼熟、回到轮换池
    clock.store(T0 + DAY as i64, Ordering::SeqCst);
    assert_eq!(
        scheduler
            .pick(&decks, &mut progress, &settings())
            .unwrap()
            .card
            .id,
        "a-0"
    );
    assert_eq!(
        progress.cards["a-0"],
        entry([LEARNING, 6.0, 0.0, T0F, 1.0, 0.0])
    );
    assert!(is_returning(progress.cards.get("a-0")));
    assert_eq!(
        count_states(&decks[0].cards, &progress),
        counts(1, 1, 0, 1, 1)
    );
    assert_eq!(due_of(progress.cards.get("a-0")), 0.0);

    // 返生回来的飘多少次也不会自己变回已眼熟
    run(&mut scheduler, &decks, &mut progress, &settings(), 100);
    assert_eq!(state_of(&progress, "a-0"), STATE::LEARNING);
    assert_eq!(progress.cards["a-0"][P::SEEN], 106.0);

    // 用户看了觉得还认识，再标一次：第二次，隔 2 天
    set_card_state(&mut progress, "a-0", STATE::FAMILIAR, now());
    assert_eq!(progress.cards["a-0"][4..], [2.0, T0F + DAY + 2.0 * DAY]);

    // 一轮一轮下去：隔 4、7、15 天
    for days in [4.0, 7.0, 15.0] {
        clock.store(due_of(progress.cards.get("a-0")) as i64, Ordering::SeqCst);
        assert_eq!(
            scheduler
                .pick(&decks, &mut progress, &settings())
                .unwrap()
                .card
                .id,
            "a-0"
        );
        assert_eq!(state_of(&progress, "a-0"), STATE::LEARNING);
        set_card_state(&mut progress, "a-0", STATE::FAMILIAR, now());
        assert_eq!(due_of(progress.cards.get("a-0")) - now() as f64, days * DAY);
    }
}

/// 返生的优先进轮换池：先复习，池子装不下时别的等一等
#[test]
fn revived_go_first() {
    let decks = [make_deck("a", 10, true)];
    let mut progress = empty_progress();
    let s = Settings {
        pool_size: 3,
        ..settings()
    };
    let (clock, mut scheduler) = clocked(31);
    progress
        .cards
        .insert("a-0".into(), entry([LEARNING, 1.0, 1.0, T0F, 0.0, 0.0]));
    progress
        .cards
        .insert("a-1".into(), entry([LEARNING, 2.0, 2.0, T0F, 0.0, 0.0]));
    progress
        .cards
        .insert("a-2".into(), entry([LEARNING, 3.0, 3.0, T0F, 0.0, 0.0]));
    progress.cards.insert(
        "a-3".into(),
        entry([FAMILIAR, 9.0, 0.0, T0F - 2.0 * DAY, 1.0, T0F - DAY]),
    );

    let shown = run(&mut scheduler, &decks, &mut progress, &s, 200);
    assert!(shown.iter().any(|id| id == "a-3"), "返生的那条回到轮换里了");
    assert!(
        !shown.iter().any(|id| id == "a-0"),
        "池子满了：在池里待得最短的那条先让位"
    );
    let mut unique: Vec<&String> = shown.iter().collect::<HashSet<_>>().into_iter().collect();
    unique.sort();
    assert_eq!(unique, ["a-1", "a-2", "a-3"], "没有新的挤进来");
    assert_eq!(
        count_states(&decks[0].cards, &progress),
        counts(10, 10, 0, 4, 1)
    );

    // 用户确认还认识：它离开池子，让位的那条接着飘，下一次返生隔 2 天
    set_card_state(
        &mut progress,
        "a-3",
        STATE::FAMILIAR,
        clock.load(Ordering::SeqCst),
    );
    assert_eq!(progress.cards["a-3"][P::STAGE], 2.0);
    let mut later: Vec<String> = run(&mut scheduler, &decks, &mut progress, &s, 100)
        .into_iter()
        .filter(|id| id != "a-3")
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    later.sort();
    assert_eq!(later, ["a-0", "a-1", "a-2"]);
}

/// 返生可以关掉：关掉后已眼熟的不会变回未眼熟；停用词库里的先不动
#[test]
fn revive_can_be_turned_off() {
    let overdue = || entry([FAMILIAR, 9.0, 0.0, T0F - 9.0 * DAY, 1.0, T0F - 8.0 * DAY]);
    let (_clock, mut scheduler) = clocked(9);

    // 关掉：过了时间也还是已眼熟。只剩已眼熟的了，照常飘它，状态不变
    let mut off = empty_progress();
    off.cards.insert("a-0".into(), overdue());
    let no_revive = Settings {
        revive: false,
        ..settings()
    };
    assert_eq!(
        scheduler
            .pick(&[make_deck("a", 1, true)], &mut off, &no_revive)
            .unwrap()
            .card
            .id,
        "a-0"
    );
    assert_eq!(state_of(&off, "a-0"), STATE::FAMILIAR);

    // 停用的词库不动；重新启用后才返生
    let mut disabled = empty_progress();
    disabled.cards.insert("b-0".into(), overdue());
    let mut deck_b = make_deck("b", 1, false);
    scheduler.pick(
        &[make_deck("a", 1, true), deck_b.clone()],
        &mut disabled,
        &settings(),
    );
    assert_eq!(state_of(&disabled, "b-0"), STATE::FAMILIAR);
    deck_b.enabled = true;
    scheduler.pick(&[deck_b], &mut disabled, &settings());
    assert_eq!(state_of(&disabled, "b-0"), STATE::LEARNING);

    // 纯随机模式不用轮换池，但一样按时返生
    let mut random = empty_progress();
    random.cards.insert("a-0".into(), overdue());
    let random_mode = Settings {
        mode: "random".into(),
        ..settings()
    };
    assert_eq!(
        scheduler
            .pick(&[make_deck("a", 1, true)], &mut random, &random_mode)
            .unwrap()
            .card
            .id,
        "a-0"
    );
    assert_eq!(state_of(&random, "a-0"), STATE::LEARNING);

    assert!(Settings::default().revive);
    assert!(!sanitize(&json!({ "revive": false })).revive);
    assert!(sanitize(&json!({ "revive": "no" })).revive);
}

/// 老版本的进度换算成两种状态：「已掌握」算已眼熟，自动判的「已眼熟」退回未眼熟
#[test]
fn migrate_old_progress() {
    let longest = REVIVE_DAYS.len() as f64;
    // 用户亲手标的「已掌握」（3）→ 已眼熟；原意是不再出现，所以排到最长的间隔之后才返生
    assert_eq!(
        migrate_entry(&[3.0, 20.0, 5.0, 1000.0, 0.0, 0.0], T0),
        entry([
            FAMILIAR,
            20.0,
            0.0,
            1000.0,
            longest,
            T0F + REVIVE_DAYS[REVIVE_DAYS.len() - 1] * DAY
        ])
    );
    // 飘够次数自动判的「已眼熟」（2）→ 未眼熟，留在轮换池里；以前自动攒下的返生次数不算数
    assert_eq!(
        migrate_entry(&[2.0, 15.0, 15.0, 5000.0, 1.0, 99_999.0], T0),
        entry([LEARNING, 15.0, 0.0, 5000.0, 0.0, 0.0])
    );
    assert_eq!(
        migrate_entry(&[2.0, 15.0, 15.0, 5000.0], T0),
        entry([LEARNING, 15.0, 0.0, 5000.0, 0.0, 0.0])
    );
    // 正在轮换的、还没轮到的照旧
    assert_eq!(
        migrate_entry(&[1.0, 9.0, 4.0, 3000.0, 2.0, 0.0], T0),
        entry([LEARNING, 9.0, 4.0, 3000.0, 0.0, 0.0])
    );
    assert_eq!(
        migrate_entry(&[0.0, 0.0, 0.0, 0.0], T0),
        entry([NEW, 0.0, 0.0, 0.0, 0.0, 0.0])
    );
    // 认不得的状态一律当未眼熟
    let mut progress = empty_progress();
    progress
        .cards
        .insert("odd".into(), entry([7.0, 1.0, 1.0, 1.0, 0.0, 0.0]));
    assert_eq!(state_of(&progress, "odd"), STATE::NEW);
}

/// （额外）progress.json 的写法和 JS 的 JSON.stringify 一样：整数不带小数点，像数组下标的键排前面
#[test]
fn progress_json_like_js() {
    let mut progress = empty_progress();
    progress
        .cards
        .insert("b".into(), entry([FAMILIAR, 3.0, 0.0, 1.5, 1.0, T0F]));
    progress
        .cards
        .insert("12".into(), entry([LEARNING, 1.0, 1.0, 0.0, 0.0, 0.0]));
    progress
        .cards
        .insert("3".into(), entry([NEW, 0.0, 0.0, 0.0, 0.0, 0.0]));
    progress.daily.insert(
        "2026-11-06".into(),
        wr_core::scheduler::Daily {
            shown: 4,
            familiar: 1,
        },
    );
    assert_eq!(
        serde_json::to_string(&progress).unwrap(),
        r#"{"version":2,"cards":{"3":[0,0,0,0,0,0],"12":[1,1,1,0,0,0],"b":[2,3,0,1.5,1,1700000000000]},"daily":{"2026-11-06":{"shown":4,"familiar":1}}}"#
    );
}

/// （额外）同样的随机数和时钟，Rust 版连着挑几百次的顺序、最后存下的学习进度（一个字节都不差）和 JS 版一样。
/// 标准答案是 tests/fixtures/gen_scheduler_picks.mjs 拿 JS 版跑出来的
#[test]
fn matches_js_pick_sequence() {
    use serde_json::Value;
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scheduler_picks.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let t0 = fixture["t0"].as_i64().unwrap();
    let step = fixture["step"].as_i64().unwrap();
    let decks: Vec<Deck> = fixture["decks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| Deck {
            id: d["id"].as_str().unwrap().to_string(),
            enabled: d["enabled"].as_bool().unwrap(),
            cards: d["cards"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| Card {
                    id: c["id"].as_str().unwrap().to_string(),
                    ..Card::default()
                })
                .collect(),
            ..Deck::default()
        })
        .collect();
    let initial = || {
        let mut progress = empty_progress();
        for (id, entry) in fixture["initial"]["cards"].as_object().unwrap() {
            let values: Vec<f64> = entry
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            progress
                .cards
                .insert(id.clone(), Entry(values.try_into().unwrap()));
        }
        progress
    };

    for run in fixture["runs"].as_array().unwrap() {
        let name = run["name"].as_str().unwrap();
        let settings = wr_core::defaults::merge(&Settings::default(), &run["settings"]);
        let now = Arc::new(AtomicI64::new(t0));
        let clock = Arc::clone(&now);
        let mut scheduler = Scheduler::with(
            seeded(u32::try_from(run["seed"].as_u64().unwrap()).unwrap()),
            move || clock.load(Ordering::SeqCst),
            12,
        );
        let mut progress = initial();
        let mut picks: Vec<Option<String>> = Vec::new();
        for i in 0..300_i64 {
            let at = t0 + i * step;
            now.store(at, Ordering::SeqCst);
            let picked = scheduler
                .pick(&decks, &mut progress, &settings)
                .map(|p| (p.deck.id.clone(), p.card.id.clone()));
            let Some((deck_id, card_id)) = picked else {
                picks.push(None);
                continue;
            };
            picks.push(Some(format!("{deck_id}/{card_id}")));
            scheduler.mark_shown(&mut progress, &card_id);
            if i % 9 == 4 {
                set_card_state(&mut progress, &card_id, STATE::FAMILIAR, at);
            }
            if i % 31 == 30 {
                set_card_state(&mut progress, &card_id, STATE::LEARNING, at);
            }
            if i % 47 == 46 {
                set_card_state(&mut progress, &card_id, STATE::NEW, at);
            }
        }
        let expected: Vec<Option<String>> = run["picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().map(String::from))
            .collect();
        assert_eq!(picks, expected, "{name}");
        assert_eq!(
            serde_json::to_string(&progress).unwrap(),
            run["progress"].as_str().unwrap(),
            "{name}"
        );
    }
}
