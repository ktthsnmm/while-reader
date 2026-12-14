//! 自动更新（tauri-plugin-updater）：启动时和之后每天查一次 https://lettherebe.io/while-reader/latest.json，有新版本就在菜单栏菜单和管理窗口里提一下
//! （带更新说明）；用户点了才下载、安装、重新启动，绝不悄悄装。
//!
//! 自己用的那一版（编译时开了 `google-tts`）完全不查：公开版的更新不能把它换掉。开发版（不是打包好的）也不查。
//! 签名：下载下来的包用 tauri.conf.json 里的公钥验过才装；私钥在 `.secrets/`，只在发版时用（见 scripts/release-mac.sh）。
//! 查不到（网站上还没放 latest.json、没网）一律安静地算「没有更新」，不打扰用户。
//!
//! 这里没有页面能调的更新接口：页面只通过 ipc.rs 的 updateInstall / updateCheck 让 core 去办，所以不用给更新插件开页面权限。

use serde_json::{json, Value};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::core::{Core, Reply};
use wr_core::js::now_ms;
use crate::timers::Timer;

/// 开机后多久查第一次（等启动的忙乱过去）
const FIRST_CHECK_MS: u64 = 45_000;
/// 隔多久醒来看一眼「该不该查了」。用系统时钟比，不用一整天的定时器：电脑睡眠时定时器不走
const WAKE_MS: u64 = 30 * 60 * 1000;
const DAY_MS: i64 = 24 * 3_600_000;

/// 编译时开了 google-tts 的是自己用的版本：更新整个关掉
pub const DISABLED_BUILD: bool = cfg!(feature = "google-tts");

#[derive(Default)]
pub struct UpdateState {
    found: Option<Update>,
    /// 正在查
    checking: bool,
    /// 正在下载 / 安装（0 到 100，装的时候是 100）
    installing: Option<u8>,
    /// 上次查的时刻（毫秒，系统时钟）
    checked_at: i64,
    /// 上次安装失败的原因（给用户看）
    error: Option<String>,
}

/// 是从装好的 .app 里跑的（`*.app/Contents/MacOS/…`）。直接跑 target/release 里的可执行文件不算：更新插件会换掉它所在的整个文件夹
fn in_app_bundle() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        exe.parent().is_some_and(|dir| dir.ends_with("Contents/MacOS"))
            && exe.ancestors().any(|p| p.extension().is_some_and(|e| e == "app"))
    })
}

impl Core {
    /// 这一版会不会查更新
    pub fn update_enabled(&self) -> bool {
        !DISABLED_BUILD && self.packaged() && in_app_bundle()
    }

    /// 启动时调一次
    pub fn update_start(&mut self) {
        if self.update_enabled() {
            self.timers.set(Timer::UpdateCheck, FIRST_CHECK_MS);
        }
    }

    pub fn update_on_timer(&mut self) {
        if !self.update_enabled() || self.quitting {
            return;
        }
        self.timers.set(Timer::UpdateCheck, WAKE_MS);
        let due = now_ms() - self.update.checked_at >= DAY_MS;
        if due {
            self.update_check(None);
        }
    }

    /// 查一次。done：查完告诉调用的页面（自动查的没有）
    pub fn update_check(&mut self, done: Option<Reply>) {
        if !self.update_enabled() {
            if let Some(done) = done {
                done.ok(json!({ "ok": false, "disabled": true }));
            }
            return;
        }
        if self.update.checking || self.update.installing.is_some() {
            if let Some(done) = done {
                done.ok(self.update_status(None));
            }
            return;
        }
        self.update.checking = true;
        let app = self.app.clone();
        let tx = self.tx.clone();
        tauri::async_runtime::spawn(async move {
            let result = match app.updater() {
                Ok(updater) => updater.check().await.map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            tx.call(move |core| {
                core.update.checking = false;
                let failed = result.as_ref().err().cloned();
                match result {
                    Ok(found) => {
                        core.update.checked_at = now_ms();
                        core.update.found = found;
                    }
                    // 查不到（没放 latest.json、没网）：不打扰，明天再说
                    Err(err) => {
                        core.update.checked_at = now_ms();
                        eprintln!("[update] 没查成：{err}");
                    }
                }
                core.update_changed();
                if let Some(done) = done {
                    done.ok(core.update_status(failed));
                }
            });
        });
    }

    /// 查到了新的、或者状态变了：菜单栏菜单和管理窗口跟着变
    fn update_changed(&mut self) {
        self.tray_update_soon();
        self.push_state();
    }

    /// 给页面的回话：{ ok, found, version }；failed：这次没查成的原因
    fn update_status(&self, failed: Option<String>) -> Value {
        json!({
            "ok": failed.is_none(),
            "found": self.update.found.is_some(),
            "version": self.update.found.as_ref().map(|u| u.version.clone()),
        })
    }

    /// 有新版本的话：{ version, notes, installing（0 到 100 或 null）, error }；没有是 null
    pub fn update_view(&self) -> Value {
        match &self.update.found {
            Some(update) if self.update_enabled() => json!({
                "version": update.version,
                "notes": update_notes(update),
                "installing": self.update.installing,
                "error": self.update.error,
            }),
            _ => Value::Null,
        }
    }

    /// 菜单栏菜单里「有新版本」那一项的字
    pub fn update_menu_label(&self) -> Option<String> {
        let update = self.update.found.as_ref().filter(|_| self.update_enabled())?;
        Some(match self.update.installing {
            Some(percent) if percent < 100 => wr_core::trf!("正在下载 {} … {percent}%", "Downloading {} … {percent}%", update.version),
            Some(_) => wr_core::trf!("正在安装 {} …", "Installing {} …", update.version),
            None => wr_core::trf!("有新版本 {}，点这里更新…", "Version {} is available, click to update…", update.version),
        })
    }

    /// 菜单栏上点了「有新版本」：弹一个带更新说明的确认框，点「更新并重新启动」才开始
    pub fn update_prompt(&mut self) {
        let Some(update) = self.update.found.as_ref().filter(|_| self.update.installing.is_none()) else { return };
        let notes = update_notes(update);
        let notes = notes.trim();
        let notes = if notes.chars().count() > 700 { format!("{}…", notes.chars().take(700).collect::<String>()) } else { notes.to_string() };
        let message = if notes.is_empty() {
            wr_core::trf!(
                "While Reader {} 可以更新了。\n\n更新会下载新版本、装好之后自动重新启动。",
                "While Reader {} is ready to update.\n\nThe update downloads the new version, installs it and restarts the app.",
                update.version
            )
        } else {
            wr_core::trf!(
                "While Reader {} 可以更新了。\n\n{notes}\n\n更新会下载新版本、装好之后自动重新启动。",
                "While Reader {} is ready to update.\n\n{notes}\n\nThe update downloads the new version, installs it and restarts the app.",
                update.version
            )
        };
        let tx = self.tx.clone();
        self.app
            .dialog()
            .message(message)
            .title(wr_core::i18n::tr("有新版本", "Update available"))
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCancelCustom(wr_core::i18n::tr("更新并重新启动", "Update and restart").into(), wr_core::i18n::tr("以后再说", "Not now").into()))
            .show(move |yes| {
                if yes {
                    tx.call(|core| {
                        core.update_install();
                    });
                }
            });
    }

    /// 用户点了「更新」：下载、验签、安装，装好重新启动（走 restart：先把数据存好）
    pub fn update_install(&mut self) -> Value {
        let Some(update) = self.update.found.clone().filter(|_| self.update_enabled()) else {
            return json!({ "ok": false });
        };
        if self.update.installing.is_some() {
            return json!({ "ok": true });
        }
        self.update.installing = Some(0);
        self.update.error = None;
        self.update_changed();
        let tx = self.tx.clone();
        tauri::async_runtime::spawn(async move {
            let mut downloaded: u64 = 0;
            let mut last = 0u8;
            let progress_tx = tx.clone();
            let result = update
                .download_and_install(
                    move |chunk, total| {
                        downloaded += chunk as u64;
                        let percent = total.filter(|t| *t > 0).map(|t| (downloaded * 99 / t).min(99) as u8).unwrap_or(0);
                        // 百分比变了才告诉 core，不然每一小块都发一次
                        if percent != last {
                            last = percent;
                            progress_tx.call(move |core| {
                                if core.update.installing.is_some() {
                                    core.update.installing = Some(percent);
                                    core.update_changed();
                                }
                            });
                        }
                    },
                    || {},
                )
                .await;
            tx.call(move |core| match result {
                Ok(()) => {
                    core.update.installing = Some(100);
                    core.update_changed();
                    core.restart(None);
                }
                Err(err) => {
                    eprintln!("[update] 没装成：{err}");
                    core.update.installing = None;
                    core.update.error = Some(wr_core::i18n::tr("没能更新，检查一下网络再试一次。", "Couldn't update. Check your connection and try again.").into());
                    core.update_changed();
                }
            });
        });
        json!({ "ok": true })
    }
}

/// 更新说明：英文界面用 latest.json 里的 notes_en（发布脚本从 RELEASE_NOTES.en.txt 填进去），没有的话还是用中文的 notes
fn update_notes(update: &tauri_plugin_updater::Update) -> String {
    if wr_core::i18n::is_en() {
        if let Some(en) = update.raw_json.get("notes_en").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            return en.to_string();
        }
    }
    update.body.clone().unwrap_or_default()
}
