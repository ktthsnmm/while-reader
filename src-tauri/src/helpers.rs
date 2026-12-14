//! 两个小助手程序（Touch Bar 弹幕 `wr-touchbar`、声音检测 `wr-audio`）的启动和收发。
//!
//! 它们和应用之间一行一个 JSON：应用往小助手的标准输入写命令，小助手往标准输出写事件。
//! 读输出、等退出各用一条小线程，读到的每一行、退出这件事都转回 core 线程处理。
//! `generation` 用来分辨新旧：小助手重启过的话，旧的那个迟到的输出和退出不算数。

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::core::{Core, Tx};

/// 小助手在哪：打包后的应用里和主程序放在一起（Contents/MacOS），开发时 Tauri 也把它们抄到主程序旁边。找不到返回 None。
pub fn helper_path(name: &str) -> Option<PathBuf> {
    // 开发版：端到端自检可以换成一个假的小助手（WR_FAKE_WR_AUDIO、WR_FAKE_WR_TOUCHBAR 指向它），不用真的出声、不碰麦克风
    if cfg!(debug_assertions) {
        let key = format!("WR_FAKE_{}", name.to_uppercase().replace('-', "_"));
        if let Some(path) = std::env::var_os(key).filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(path));
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let path = dir.join(name);
    path.is_file().then_some(path)
}

pub struct Helper {
    pub generation: u64,
    stdin: Option<ChildStdin>,
    child: Arc<Mutex<Child>>,
    pub pid: u32,
}

impl Helper {
    /// 启动小助手。`on_line(core, generation, line)`：读到一行；`on_exit(core, generation)`：它退出了。
    pub fn spawn(
        name: &str,
        args: &[&str],
        envs: &[(&str, &str)],
        generation: u64,
        tx: &Tx,
        on_line: fn(&mut Core, u64, String),
        on_exit: fn(&mut Core, u64),
    ) -> std::io::Result<Helper> {
        let path = helper_path(name).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("没找到 {name}")))?;
        let mut command = Command::new(path);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in envs {
            command.env(k, v);
        }
        let mut child = command.spawn()?;
        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let child = Arc::new(Mutex::new(child));

        if let Some(stdout) = stdout {
            let tx = tx.clone();
            let waiter = child.clone();
            let label = name.to_string();
            std::thread::Builder::new().name(format!("{label}-out")).spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    tx.call(move |core| on_line(core, generation, line));
                }
                // 输出关了：等它真的退出
                let _ = waiter.lock().map(|mut c| c.wait());
                tx.call(move |core| on_exit(core, generation));
            })?;
        }
        if let Some(stderr) = stderr {
            let label = name.to_string();
            std::thread::Builder::new().name(format!("{label}-err")).spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    let Ok(line) = line else { break };
                    let line = line.trim();
                    if !line.is_empty() {
                        eprintln!("[{label}] {line}");
                    }
                }
            })?;
        }
        Ok(Helper { generation, stdin, child, pid })
    }

    /// 写一行命令过去。写不进去（它已经退出了）就算了，退出由读输出的那条线程报告。
    pub fn send(&mut self, line: &str) -> bool {
        let Some(stdin) = self.stdin.as_mut() else { return false };
        let ok = stdin.write_all(line.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush()).is_ok();
        if !ok {
            self.stdin = None;
        }
        ok
    }

    /// 关掉它的标准输入（小助手读到输入结束就自己退出）
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// 发 SIGKILL
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.try_lock() {
            let _ = child.kill();
        } else {
            unsafe {
                libc::kill(self.pid as i32, libc::SIGKILL);
            }
        }
    }
}

/// 给每个窗口的页面先告诉一声界面语言（页面里 shared/i18n.js 读它）
pub fn lang_script() -> String {
    format!("window.__WR_LANG = {:?};", wr_core::i18n::lang())
}
