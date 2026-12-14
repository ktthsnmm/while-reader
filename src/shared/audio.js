// 「别的应用在不在放声音、麦克风在不在用」：小助手（crates/wr-audio）报来此刻正在往扬声器输出声音的进程
// 和正在用麦克风的进程，这里决定哪些算数、各是哪个应用。纯函数，不依赖 Electron，方便单元测试。

import { L } from './i18n.js';

// 系统里会开着音频输出、但并不是在放声音给人听的进程（听写和 Siri 就是这样）。
// 只在「放声音」这一头不算；它们用麦克风的时候是真的在听（正在听写），要算。
const SYSTEM_PROCESSES = new Set(['corespeechd']);
// 不在任何 .app 里的系统进程，显示成看得懂的名字
const FRIENDLY_NAMES = { corespeechd: L('听写 / Siri', 'Dictation / Siri') };

// 同一个应用在两种界面语言下显示的名字（「不算」的名单存的是显示名，换了界面语言也要认）
const NAME_ALIASES = [['听写 / Siri', 'Dictation / Siri'], ['其他应用', 'Other apps']];
const withAliases = (names) => {
  const out = new Set(names);
  for (const [zh, en] of NAME_ALIASES) {
    if (out.has(zh)) out.add(en);
    if (out.has(en)) out.add(zh);
  }
  return [...out];
};

const basename = (file) => String(file || '').split('/').filter(Boolean).at(-1) ?? '';

/** 是不是系统的语音服务（听写、Siri 背后的那个进程）。 */
export const isSpeechService = (proc) => SYSTEM_PROCESSES.has(basename(proc?.path));

/** 路径里最外层的 xxx.app 的名字；不在任何 .app 里返回空字符串。 */
function outerApp(file) {
  const part = String(file || '')
    .split('/')
    .find((segment) => segment.endsWith('.app'));
  return part ? part.slice(0, -'.app'.length) : '';
}

/**
 * 一个正在出声的进程算哪个应用：
 *   - 进程本身在某个 .app 里（应用自带的各种 Helper）：就是那个应用；
 *   - 否则看对它负责的进程（WebKit 的音频服务算在 Safari 头上）；
 *   - 都不在 .app 里（命令行工具）：用进程自己的名字。
 */
export function audioAppName({ path, ownerPath }) {
  const name = outerApp(path) || outerApp(ownerPath) || basename(path) || basename(ownerPath);
  return FRIENDLY_NAMES[name] ?? name;
}

/** 设置里「不算在内的应用」（一行一个）→ 名字列表。 */
export function ignoredAudioApps(text) {
  return [
    ...new Set(
      String(text ?? '')
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean),
    ),
  ];
}

/**
 * 一批进程各是哪个应用：算数的、被用户设成「不算」的（都去重、按出现顺序）。
 * @param {Array<{ pid: number, owner?: number, path?: string, ownerPath?: string }>} procs
 * @param {{ ownPids?: Set<number>, ignore?: string, skipSystem?: boolean, playbackRecently?: boolean }} options
 */
function appsOf(procs, { ownPids = new Set(), ignore = '', skipSystem = false, playbackRecently = false } = {}) {
  const skip = new Set(withAliases(ignoredAudioApps(ignore)));
  const counted = [];
  const ignored = [];
  for (const proc of Array.isArray(procs) ? procs : []) {
    // 自己不算
    if (ownPids.has(proc.pid) || ownPids.has(proc.owner)) continue;
    if (skipSystem && isSpeechService(proc)) continue;
    // 别的应用一放声音，系统的语音服务就会去「听」正在出声的设备。那个设备要是自己带麦克风（duplex），
    // 看上去就跟在用麦克风一样；所以有声音在放（或刚停）的时候，它从这种设备输入不算在用麦克风。
    if (playbackRecently && proc.duplex && isSpeechService(proc)) continue;
    const name = audioAppName(proc);
    if (!name) continue;
    const list = skip.has(name) ? ignored : counted;
    if (!list.includes(name)) list.push(name);
  }
  return { counted, ignored };
}

/**
 * @param {Array<{ pid: number, owner?: number, path?: string, ownerPath?: string }>} procs 正在往扬声器输出声音的进程
 * @param {{ ownPids?: Set<number>, ignore?: string }} [options] ownPids：本应用自己的进程（自己在朗读不算）；ignore：用户设成「不算」的应用（一行一个）
 * @returns {{ playing: string[], ignored: string[] }} 算数的应用、以及在出声但被设成不算的应用
 */
export function audibleApps(procs, options) {
  const { counted, ignored } = appsOf(procs, { ...options, skipSystem: true });
  return { playing: counted, ignored };
}

/**
 * @param {Array<{ pid: number, owner?: number, path?: string, ownerPath?: string, duplex?: boolean }>} procs 正在用麦克风的进程；
 *   duplex：它输入用的设备都是又能进又能出的（USB 耳机、声卡），没有单独的麦克风
 * @param {{ ownPids?: Set<number>, ignore?: string, playbackRecently?: boolean }} [options] 前两项同 audibleApps；
 *   playbackRecently：此刻有声音在放（包括自己在朗读）、或者刚停
 * @returns {{ listening: string[], ignored: string[] }} 在用麦克风的应用、以及在用但被设成不算的应用
 */
export function listeningApps(procs, options) {
  const { counted, ignored } = appsOf(procs, options);
  return { listening: counted, ignored };
}
