// 端到端自检：真的把应用（开发版）跑起来，像用户一样点界面、按快捷键、拖文件进来，再核对数据。
// 数据写在临时目录里，不碰真实数据。用 `npm run e2e` 运行；只跑其中几段：`npm run e2e -- import speech`。
//
// 怎么控制应用：开发版认环境变量 WR_DEV_EVAL（见 src-tauri/src/dev.rs）——往那个文件夹里放
//   `<窗口>__<编号>.js`  在那个窗口里执行，脚本把结果交回 out/<编号>.json
//   `core__<编号>.json`  让应用内部做一件事（读状态、点菜单、按快捷键、假装锁屏……）
// 默认隐身跑：窗口全透明、鼠标点击穿过去、不抢焦点，用户的屏幕上看不到（WR_VISIBLE=1 可以亲眼看着跑）。

import { execFileSync, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

import { makeEpub } from './make-epub.mjs';
import { makeXlsx } from './make-xlsx.mjs';

const root = path.join(import.meta.dirname, '..');
const exe = path.join(root, 'target', 'debug', 'while-reader');
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
/** 默认「隐身」跑（窗口全透明、不抢焦点，不占用户的屏幕）；想亲眼看着跑：WR_VISIBLE=1 npm run e2e */
const VISIBLE = process.env.WR_VISIBLE === '1';

// ───────────────────────── 结果 ─────────────────────────

let passed = 0;
const failures = [];
let section = '';

function check(ok, what, detail) {
  if (ok) {
    passed += 1;
    return true;
  }
  failures.push(`[${section}] ${what}${detail === undefined ? '' : `：${typeof detail === 'string' ? detail : JSON.stringify(detail)}`}`);
  console.log(`  ✗ ${what}`, detail === undefined ? '' : detail);
  return false;
}

// ───────────────────────── 应用 ─────────────────────────

class App {
  constructor(name) {
    this.dir = fs.mkdtempSync(path.join(os.tmpdir(), `wr-e2e-${name}-`));
    this.data = path.join(this.dir, 'data');
    this.dev = path.join(this.dir, 'dev');
    this.out = path.join(this.dev, 'out');
    this.log = path.join(this.dir, 'app.log');
    fs.mkdirSync(this.data, { recursive: true });
    fs.mkdirSync(this.out, { recursive: true });
    this.seq = 0;
  }

  /** 起应用。settings 先写进 settings.json（空闲多久算离开设成 0：跑测试时没人动鼠标，不然弹幕会被当成没人看收起来） */
  start({ settings = {}, args = [], env = {}, fresh = false } = {}) {
    // fresh：不写 settings.json，当成真正的第一次启动（界面语言跟系统走）
    if (!fresh) {
      const file = path.join(this.data, 'settings.json');
      const old = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : {};
      fs.writeFileSync(file, JSON.stringify({ idlePauseMin: 0, ...old, ...settings }));
    }
    const log = fs.openSync(this.log, 'a');
    this.proc = spawn(exe, args, {
      cwd: root,
      env: { ...process.env, WR_USER_DATA: this.data, WR_DEV_EVAL: this.dev, WR_TOUCHBAR: 'off', WR_DICT_FAKE: '{}', WR_INVISIBLE: VISIBLE ? '' : '1', ...env },
      stdio: ['ignore', log, log],
    });
    this.exited = new Promise((resolve) => this.proc.once('exit', (code, signal) => resolve({ code, signal })));
  }

  async request(file, id, timeout) {
    const out = path.join(this.out, `${id}.json`);
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      if (fs.existsSync(out)) {
        const text = fs.readFileSync(out, 'utf8');
        fs.rmSync(out);
        return JSON.parse(text);
      }
      await sleep(50);
    }
    fs.rmSync(file, { force: true });
    throw new Error(`等了 ${timeout} 毫秒没有回音：${path.basename(file)}`);
  }

  /** 让应用内部做一件事（见 dev.rs 的 dev_core） */
  async core(op, arg = null, timeout = 8000) {
    const id = `c${++this.seq}`;
    const file = path.join(this.dev, `core__${id}.json`);
    fs.writeFileSync(file, JSON.stringify({ op, arg }));
    const result = await this.request(file, id, timeout);
    if (!result.ok) throw new Error(`${op}: ${result.error}`);
    return result.value;
  }

  /** 在某个窗口里跑一段（async 函数体），返回它 return 的值。查词小窗里没有 __wr，直接用 Tauri 的 invoke 交回结果 */
  async eval(label, body, { timeout = 10000, args = {} } = {}) {
    const id = `e${++this.seq}`;
    const file = path.join(this.dev, `${label}__${id}.js`);
    fs.writeFileSync(
      file,
      `(async (ARGS) => { ${body}\n})(${JSON.stringify(args)}).then(
        (value) => (window.__wr?.invoke ?? window.__TAURI_INTERNALS__.invoke)('dev_result', { id: ${JSON.stringify(id)}, value: { ok: true, value: value === undefined ? null : value } }),
        (error) => (window.__wr?.invoke ?? window.__TAURI_INTERNALS__.invoke)('dev_result', { id: ${JSON.stringify(id)}, value: { ok: false, error: String((error && error.stack) || error) } }));`,
    );
    const result = await this.request(file, id, timeout);
    if (!result.ok) throw new Error(`${label}: ${result.error}`);
    return result.value;
  }

  state() {
    return this.core('state');
  }

  /** 等到 fn() 返回真值（fn 可以是 async），返回那个值；超时返回 null */
  async until(fn, timeout = 10000, interval = 200) {
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      try {
        const value = await fn();
        if (value) return value;
      } catch {
        // 窗口还没开好之类，接着等
      }
      await sleep(interval);
    }
    return null;
  }

  readJson(name) {
    return JSON.parse(fs.readFileSync(path.join(this.data, name), 'utf8'));
  }

  /** 正常退出（菜单里的「退出」），等进程结束 */
  async quit(timeout = 10000) {
    try {
      await this.core('menu', 'quit', 3000);
    } catch {
      // 退出途中可能来不及回话
    }
    const exited = await Promise.race([this.exited, sleep(timeout).then(() => null)]);
    if (!exited) this.proc.kill('SIGKILL');
    return exited;
  }

  kill() {
    if (this.proc && this.proc.exitCode === null) this.proc.kill('SIGKILL');
  }

  logText() {
    return fs.existsSync(this.log) ? fs.readFileSync(this.log, 'utf8') : '';
  }
}

// ───────────────────────── 页面上的小动作 ─────────────────────────

/** 管理窗口里：把一个文件拖进窗口，在导入对话框里点「导入」，返回对话框的预览文字和之后的提示 */
const DROP_AND_IMPORT = `
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const bytes = Uint8Array.from(atob(ARGS.b64), (c) => c.charCodeAt(0));
  const dt = new DataTransfer();
  dt.items.add(new File([bytes], ARGS.name));
  window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
  let modal = null;
  for (let i = 0; i < 60 && !modal; i++) { await sleep(100); modal = document.querySelector('.modal'); }
  if (!modal) return { error: '没有弹出导入对话框', toast: document.querySelector('.toast')?.innerText || '' };
  let button = null;
  for (let i = 0; i < 60 && !button; i++) {
    await sleep(100);
    button = [...modal.querySelectorAll('button')].find((b) => /^导入/.test(b.textContent.trim()) && !b.disabled);
  }
  const preview = modal.innerText.replace(/\\s+/g, ' ');
  if (!button) return { error: '导入按钮不可用', preview };
  button.click();
  for (let i = 0; i < 50 && document.querySelector('.modal'); i++) await sleep(100);
  return { preview, toast: document.querySelector('.toast')?.innerText || '', open: !!document.querySelector('.modal') };
`;

async function dropImport(app, name, bytes) {
  return app.eval('manager', DROP_AND_IMPORT, { args: { name, b64: Buffer.from(bytes).toString('base64') }, timeout: 20000 });
}

/** 一份只有一页的 PDF：每行几格文字（只用 ASCII，标准字体 Helvetica），行距拉开，像一张没有框线的词表 */
function makePdf(rows, { colX = [60, 220, 380], top = 760, lineGap = 36 } = {}) {
  const esc = (t) => t.replace(/[\\()]/g, (c) => `\\${c}`);
  const text = rows
    .flatMap((row, r) => row.map((cell, c) => `BT /F1 12 Tf ${colX[c]} ${top - r * lineGap} Td (${esc(cell)}) Tj ET`))
    .join('\n');
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    `<< /Length ${Buffer.byteLength(text)} >>\nstream\n${text}\nendstream`,
  ];
  let pdf = '%PDF-1.4\n';
  const offsets = objects.map((body, i) => {
    const at = Buffer.byteLength(pdf);
    pdf += `${i + 1} 0 obj\n${body}\nendobj\n`;
    return at;
  });
  const xref = Buffer.byteLength(pdf);
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`;
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(pdf, 'latin1');
}

const deckByName = (state, name) => state.state.decks.find((d) => d.name === name);

// ───────────────────────── 各段检查 ─────────────────────────

const sections = {};

/** 第一次启动：放示例词库、管理窗口、弹幕窗口、菜单、快捷键、锁屏、退出时落盘 */
sections.basics = async () => {
  const app = new App('basics');
  try {
    app.start({ settings: { intervalSec: 2 } });
    const first = await app.until(() => app.state(), 15000);
    check(first, '应用起来了，dev 接口能回话');
    if (!first) return;
    check(first.state.decks.length === 2, '第一次启动放进两个示例词库', first.state.decks.map((d) => d.name));
    check(first.state.decks.every((d) => d.counts.total > 0), '示例词库里有卡片');
    check(fs.existsSync(path.join(app.data, 'library.json')), 'library.json 写出来了');

    // 弹幕窗口：开着开关就有
    const overlay = await app.until(async () => (await app.state()).windows.find((w) => w.startsWith('overlay-')), 10000);
    check(overlay, '弹幕窗口建起来了');
    const shown = await app.until(async () => {
      const s = await app.state();
      return s.state.today.shown > 0 && s;
    }, 15000);
    check(shown, '弹幕飘出来了（今天的曝光数在涨）');

    // 菜单栏菜单：打开管理窗口
    await app.core('menu', 'tray:decks');
    check(await app.until(async () => (await app.state()).windows.includes('manager')), '菜单「词库…」打开管理窗口');
    const title = await app.until(() => app.eval('manager', 'return document.title'));
    check(title, '管理窗口的页面能跑脚本', title);
    const pageState = await app.eval('manager', 'const s = await window.api.getState(); return s.decks.length;');
    check(pageState === 2, '管理窗口拿得到状态（api.getState）', pageState);

    // 全局快捷键：向系统登记上了（和正在用的那份 While Reader 撞了的话登记不上，这两项会失败）
    const st = (await app.state()).state;
    check(st.shortcutOk === true && st.shortcutFamiliarOk === true, '全局快捷键 ⌃⌥D、⌃⌥F 登记上了', { toggle: st.shortcutOk, familiar: st.shortcutFamiliarOk });
    // 按下快捷键之后的动作（这里直接触发，不真的按键盘）：开关弹幕
    await app.core('shortcut', 'toggle');
    let s = await app.state();
    check(s.state.settings.enabled === false, '快捷键 ⌃⌥D 关掉弹幕');
    check(await app.until(async () => !(await app.state()).windows.some((w) => w.startsWith('overlay-'))), '关掉之后弹幕窗口拆掉了');
    await app.core('shortcut', 'toggle');
    check((await app.state()).state.settings.enabled === true, '再按一次打开');
    check(await app.until(async () => (await app.state()).windows.some((w) => w.startsWith('overlay-'))), '弹幕窗口又建起来了');

    // 暂停一会儿 / 恢复
    await app.core('menu', 'tray:snooze:30');
    s = await app.state();
    check(s.state.status.state === 'snoozed' && s.state.status.until > Date.now() + 29 * 60000, '菜单「暂停 30 分钟」', s.state.status);
    check(await app.until(async () => !(await app.state()).windows.some((w) => w.startsWith('overlay-'))), '暂停时没有弹幕窗口');
    await app.core('menu', 'tray:resume');
    check((await app.state()).state.status.state === 'running', '菜单「恢复」');

    // 锁屏：窗口拆掉，解锁后回来
    await app.until(async () => (await app.state()).windows.some((w) => w.startsWith('overlay-')));
    await app.core('system', 'lock');
    check(await app.until(async () => !(await app.state()).windows.some((w) => w.startsWith('overlay-'))), '锁屏时拆掉弹幕窗口');
    await app.core('system', 'unlock');
    check(await app.until(async () => (await app.state()).windows.some((w) => w.startsWith('overlay-'))), '解锁后弹幕窗口回来');

    // 快捷键 ⌃⌥F：把刚飘过的那条标成已眼熟，再按一次撤销
    await app.until(async () => (await app.state()).state.today.shown > shown.state.today.shown, 15000);
    await app.core('shortcut', 'familiar');
    s = await app.state();
    check(s.state.today.familiar === 1, '快捷键 ⌃⌥F 标了一条已眼熟', s.state.today);
    await app.core('shortcut', 'familiar');
    s = await app.state();
    check(s.state.today.familiar === 0, '再按一次撤销', s.state.today);

    // 设置：改了存下来
    await app.core('settings', { intervalSec: 7 });
    await app.core('flush');
    check(app.readJson('settings.json').intervalSec === 7, '设置写进 settings.json');

    // 退出：进程结束，进度落盘
    const exited = await app.quit();
    check(exited && exited.code === 0, '菜单「退出」后进程正常结束', exited);
    const progress = app.readJson('progress.json');
    check(progress.version === 2 && Object.keys(progress.cards).length > 0, 'progress.json 落盘（版本 2，有卡片进度）');
  } finally {
    app.kill();
  }
};

/** 各种格式的导入：拖进管理窗口、点导入，核对词库 */
sections.import = async () => {
  const app = new App('import');
  try {
    app.start({ settings: { enabled: false } });
    await app.until(() => app.state(), 15000);
    await app.core('menu', 'tray:decks');
    await app.until(() => app.eval('manager', 'return !!window.api'));

    const fixtures = [
      { name: 'words.csv', bytes: 'front,back,example\napple,苹果,An apple a day.\nbanana,香蕉,Bananas are yellow.\ncherry,樱桃,\n', deck: 'words', count: 3 },
      // GBK 编码的 CSV（「苹果,香蕉,词,释义」）
      { name: 'gbk.csv', bytes: Buffer.from('b4ca2ccacdd2e50a706561722cc6bbb9fb0a62616e616e612ccfe3bdb60a', 'hex'), deck: 'gbk', count: 2, has: '苹果' },
      { name: 'words.tsv', bytes: '犬\tいぬ\tdog\n猫\tねこ\tcat\n', deck: 'words', count: 2 },
      { name: 'notes.md', bytes: '| 词 | 意思 |\n| --- | --- |\n| ephemeral | 短暂的 |\n| ubiquitous | 无处不在的 |\n', deck: 'notes', count: 2 },
      { name: 'anki.txt', bytes: '#separator:tab\n#html:true\n#columns:Front\tBack\n<b>serendipity</b>\t意外发现\nresilience\t韧性<br>恢复力\n', deck: 'anki', count: 2 },
      { name: 'deck.json', bytes: JSON.stringify({ name: 'JSON 词库', cards: [{ front: 'θ', back: 'theta' }, { front: 'λ', back: 'lambda' }] }), deck: 'JSON 词库', count: 2 },
      {
        name: 'table.pdf',
        bytes: makePdf([['Word', 'Meaning', 'Example'], ['alpha', 'first letter', 'alpha male'], ['beta', 'second letter', 'beta test'], ['gamma', 'third letter', 'gamma ray']]),
        deck: 'table',
        count: 3,
        has: 'second letter',
      },
      {
        name: 'sheet.xlsx',
        bytes: makeXlsx([{ name: '单词', rows: [['词', '释义'], ['quokka', '短尾矮袋鼠'], ['axolotl', '美西螈']] }]),
        deck: 'sheet',
        count: 2,
      },
    ];
    for (const f of fixtures) {
      const before = await app.state();
      const result = await dropImport(app, f.name, typeof f.bytes === 'string' ? Buffer.from(f.bytes) : f.bytes);
      if (!check(!result.error, `${f.name}：弹出导入对话框并能导入`, result)) continue;
      const after = await app.state();
      const added = after.state.decks.reduce((n, d) => n + d.counts.total, 0) - before.state.decks.reduce((n, d) => n + d.counts.total, 0);
      check(added === f.count, `${f.name}：新增 ${f.count} 张卡片`, { added, toast: result.toast, preview: result.preview.slice(0, 400) });
      if (f.has) check(result.preview.includes(f.has), `${f.name}：预览里认出了中文`, result.preview.slice(0, 120));
    }
    const lib = app.readJson('library.json');
    check(lib.decks.some((d) => d.cards.some((c) => c.front === 'serendipity')), 'Anki 的 HTML 标签去掉了');
  } finally {
    await app.quit();
    app.kill();
  }
};

/** 别的应用在放声音、麦克风在用：换成假的检测小助手，由这里决定「谁在放声音、谁在用麦克风」 */
sections.audio = async () => {
  const app = new App('audio');
  const fakeFile = path.join(app.dir, 'fake-audio.json');
  const report = (procs, mics = [], mic = false) => fs.writeFileSync(fakeFile, JSON.stringify({ event: 'audio', mode: 'process', procs, mics, mic }));
  const appProc = (pid, file) => ({ pid, owner: pid, path: file, ownerPath: file });
  const music = appProc(424242, '/Applications/Music.app/Contents/MacOS/Music');
  const dictation = appProc(454545, '/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd');
  const audio = async () => (await app.state()).state.audio;
  report([]);
  try {
    app.start({
      settings: { enabled: true, intervalSec: 60, quietWhenAudio: true, quietWhenMic: false, speakOnAppear: false, speakOnHover: false },
      env: { WR_FAKE_WR_AUDIO: path.join(root, 'scripts', 'fake-audio-helper.mjs'), WR_FAKE_AUDIO_FILE: fakeFile },
    });
    await app.until(() => app.state(), 15000);
    await sleep(300);
    check(!(await audio()).active, '朗读一样都没开时不检测', await audio());
    await app.core('settings', { speakOnAppear: true });
    check(await app.until(async () => (await audio()).active, 8000), '打开自动朗读后开始检测', await audio());

    report([music]);
    check(await app.until(async () => (await audio()).playing?.includes('Music'), 3000), '别的应用在放声音：马上察觉', await audio());
    check((await audio()).loud === true, '算作有声音（loud）');
    // 应用自己的进程（朗读的声音）不算
    report([music, appProc(app.proc.pid, exe)]);
    await sleep(400);
    check(JSON.stringify((await audio()).playing) === JSON.stringify(['Music']), '自己的声音不算', (await audio()).playing);
    report([]);
    await sleep(500);
    check((await audio()).loud === true, '声音停了一会儿才算安静（不是一停就算）');
    check(await app.until(async () => !(await audio()).loud, 4000), '安静下来了');

    // 设置页：显示是谁在放声音，可以设成「不算它」
    report([music]);
    await app.until(async () => (await audio()).loud, 3000);
    await app.core('menu', 'settings');
    const statusText = (cls) => app.eval('manager', `return document.querySelector('.${cls}')?.innerText || ''`);
    check(await app.until(async () => (await statusText('sound-status')).includes('现在在放声音：Music'), 6000), '设置页显示是哪个应用在放声音', await statusText('sound-status').catch(String));
    await app.eval('manager', `[...document.querySelectorAll('.sound-status .link-btn')].find((b) => b.textContent === '不算它').click();`);
    check(await app.until(async () => !(await audio()).loud && (await app.state()).state.settings.audioIgnore === 'Music', 4000), '点「不算它」之后，这个应用不再算');
    check(await app.until(async () => (await statusText('sound-status')).includes('不算在内：Music'), 4000), '设置页列出不算在内的应用', await statusText('sound-status'));
    await app.eval('manager', `[...document.querySelectorAll('.sound-status .link-btn')].find((b) => b.textContent === '恢复').click();`);
    check(await app.until(async () => (await audio()).loud, 3000), '点「恢复」之后又算了');
    report([]);
    await app.until(async () => !(await audio()).loud, 4000);

    // 麦克风
    await app.core('settings', { quietWhenAudio: false, quietWhenMic: true });
    check(await app.until(async () => (await audio()).active, 3000), '只开「麦克风在用时不朗读」也在检测');
    report([dictation]);
    await sleep(500);
    const a = await audio();
    check(!a.mic.on && !a.loud, '系统语音服务只是开着输出：不算麦克风在用', a);
    check(await app.until(async () => (await statusText('mic-status')).includes('现在没有应用在用麦克风'), 4000), '设置页显示现在没有应用在用麦克风', await statusText('mic-status'));
    report([music, dictation], [{ ...dictation, duplex: true }]);
    await sleep(500);
    check(!(await audio()).mic.on, '有声音在放时，系统语音服务「听」带麦克风的出声设备不算', await audio());
    report([], [{ ...dictation, duplex: true }]);
    await sleep(900);
    check(!(await audio()).mic.on, '声音刚停的那一会儿也不算');
    check(
      await app.until(async () => {
        const m = (await audio()).mic;
        return m.on && m.listening.join() === '听写 / Siri';
      }, 4000),
      '声音停了很久它还在听：算在用麦克风',
      await audio(),
    );
    report([]);
    await app.until(async () => !(await audio()).mic.on, 4000);
    report([], [], true);
    check(
      await app.until(async () => {
        const m = (await audio()).mic;
        return m.on && m.listening.join() === '其他应用';
      }, 3000),
      '查不出是哪个应用在用麦克风时也算',
      await audio(),
    );
    report([]);
    check(await app.until(async () => !(await audio()).mic.on, 4000), '麦克风关掉后不算了');
  } finally {
    await app.quit();
    app.kill();
  }
};

/** 一小段静音的 MP3（若干个全零的帧）：冒充在线语音返回的音频。帧头 FF FB 90 C0 = MPEG-1 Layer III、128 kbps、44.1 kHz */
function silentMp3(frames = 12) {
  const frame = Buffer.alloc(417);
  frame.set([0xff, 0xfb, 0x90, 0xc0]);
  return Buffer.concat(Array.from({ length: frames }, () => frame));
}

/** 冒充 Google 翻译的朗读接口：记下要了什么；fail 为真时一律回 500 */
async function startFakeTts() {
  const fake = { requests: [], fail: false };
  fake.server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://localhost');
    fake.requests.push({ text: url.searchParams.get('q'), lang: url.searchParams.get('tl') });
    if (fake.fail) {
      res.writeHead(500).end();
      return;
    }
    res.writeHead(200, { 'content-type': 'audio/mpeg' }).end(silentMp3());
  });
  await new Promise((resolve) => fake.server.listen(0, '127.0.0.1', resolve));
  fake.endpoint = `http://127.0.0.1:${fake.server.address().port}/translate_tts`;
  return fake;
}

/** 朗读：系统语音、在线语音（冒充的接口）、提示语、谁先谁后 */
sections.speech = async () => {
  const app = new App('speech');
  const tts = await startFakeTts();
  try {
    app.start({
      settings: { enabled: true, intervalSec: 180, speakOnAppear: false, speakOnHover: false, quietWhenAudio: false, quietWhenMic: false },
      env: { WR_TTS_ENDPOINT: tts.endpoint },
    });
    await app.until(() => app.state(), 15000);
    // 词库：停掉两个示例，导入一个日语的
    await app.core('menu', 'tray:decks');
    await app.until(() => app.eval('manager', 'return !!window.api'));
    for (const deck of (await app.state()).state.decks) await app.core('menu', `tray:deck:${deck.id}`);
    const jp = {
      name: '自检日语',
      cards: [
        { front: '失調', reading: 'しっちょう', back: '失调', example: '栄養失調。/营养不良' },
        { front: '猫', reading: 'ねこ', back: '猫', example: '猫が好き。/喜欢猫' },
        { front: '犬', reading: 'いぬ', back: '狗', example: '犬が走る。/狗在跑' },
      ],
    };
    const imported = await dropImport(app, 'jp.json', Buffer.from(JSON.stringify(jp)));
    check(!imported.error, '导入日语词库', imported);
    await app.core('flush');
    const deck = app.readJson('library.json').decks.find((d) => d.name === '自检日语');
    const [cardA, cardB, cardC] = deck.cards;

    // 「读一条试试」：会把朗读窗口建起来
    const sample = await app.eval('manager', 'return await window.api.speakSample();', { timeout: 20000 });
    check(sample && sample.ok && sample.engine === 'system', '「读一条试试」用系统语音读了', sample);
    let s = await app.state();
    check(s.windows.includes('speech') && !s.visible.includes('speech'), '朗读窗口建起来了、从不显示', { windows: s.windows, visible: s.visible });

    // 把朗读窗口里发声的函数包一层：记下读了什么，音量压到 0
    await app.eval(
      'speech',
      `window.__spoken = []; window.__started = 0; window.__audio = [];
      const synth = window.speechSynthesis;
      const speak = synth.speak.bind(synth);
      synth.speak = (u) => {
        window.__spoken.push({ text: u.text, lang: u.lang, voice: u.voice ? u.voice.name : null, rate: u.rate });
        u.volume = 0;
        u.addEventListener('start', () => { window.__started++; });
        speak(u);
      };
      const play = HTMLMediaElement.prototype.play;
      HTMLMediaElement.prototype.play = function () {
        this.volume = 0;
        const entry = { ended: false };
        window.__audio.push(entry);
        this.addEventListener('ended', () => { entry.ended = true; });
        return play.call(this);
      };`,
    );
    const spoken = () => app.eval('speech', 'return window.__spoken;');
    const played = () => app.eval('speech', 'return window.__audio;');
    const idle = () => app.until(async () => !(await app.state()).speechBusy, 10000);
    const reset = async () => {
      await idle();
      await app.eval('speech', 'window.__spoken = []; window.__started = 0; window.__audio = [];');
    };
    const part = (card, which) => app.core('overlay', { name: 'part', arg: { id: card.id, part: which } });
    const shown = (card) => app.core('overlay', { name: 'shown', arg: card.id });
    const voices = (lang) => app.eval('speech', `return speechSynthesis.getVoices().filter((v) => v.lang.toLowerCase().startsWith(${JSON.stringify(lang)})).length;`);
    const hasVoices = (await app.until(() => voices('ja'), 4000)) && (await voices('zh')) > 0;
    if (!hasVoices) {
      console.log('  （这台机器没有日语或中文的系统语音，跳过朗读检查）');
      return;
    }

    await app.core('settings', { speakOnAppear: true, speakExample: true, speakRate: 1.2 });
    await reset();
    await part(cardA, 'word');
    await part(cardA, 'example');
    let said = await app.until(async () => {
      const list = await spoken();
      return list.length >= 2 && list;
    }, 10000);
    check(said && said[0].text === 'しっちょう' && said[0].lang.startsWith('ja'), '自动朗读：有汉字的日语词读假名', said);
    check(said && said[1].text === '栄養失調。' && said[1].lang.startsWith('ja'), '例句读的是原文，不读翻译', said);
    check(
      said && Math.abs(said[0].rate - 1.2) < 0.001 && !/^(Eddy|Flo|Grandma|Grandpa|Reed|Rocko|Sandy|Shelley)/.test(said[0].voice || ''),
      '语速设置生效，没挑到搞怪音色',
      said && said[0],
    );
    check(await app.until(() => app.eval('speech', 'return window.__started > 0;'), 6000), '系统的语音引擎真的开始读了');

    // 谁先谁后
    await reset();
    await part(cardA, 'word');
    await part(cardB, 'word');
    await part(cardB, 'example');
    await part(cardA, 'example');
    await app.until(async () => (await spoken()).length >= 2, 8000);
    await idle();
    said = await spoken();
    check(
      said.map((x) => x.text).join('|') === 'しっちょう|栄養失調。',
      '上一条还在读时，新出现的那条整条不读；同一条的例句排在单词后面读',
      said.map((x) => x.text),
    );

    // 提示语
    await app.core('settings', { speakCue: true, cueText: '注意咯。' });
    await reset();
    await shown(cardA);
    await part(cardA, 'word');
    await part(cardA, 'example');
    await app.until(async () => (await spoken()).length >= 3, 10000);
    said = await spoken();
    check(
      said.map((x) => x.text).join('|') === '注意咯。|しっちょう|栄養失調。' && said[0].lang.startsWith('zh'),
      '开了提示语：先说提示语（用中文），再读单词、例句',
      said.map((x) => [x.text, x.lang]),
    );
    await app.core('settings', { speakCue: false });

    // 在线语音（冒充的接口）
    await app.core('settings', { voiceEngine: 'online' });
    await reset();
    tts.requests.length = 0;
    await part(cardC, 'word');
    await part(cardC, 'example');
    const audio = await app.until(async () => {
      const list = await played();
      return list.length >= 2 && list;
    }, 10000);
    check(audio, '在线语音：单词和例句各放了一段音频', await played());
    check(
      JSON.stringify(tts.requests) === JSON.stringify([{ text: 'いぬ', lang: 'ja' }, { text: '犬が走る。', lang: 'ja' }]),
      '在线语音：单词和例句各去要一段音频（语言 ja）',
      tts.requests,
    );
    check((await spoken()).length === 0, '在线语音读的时候不用系统语音', await spoken());
    const cacheName = (text, lang) => crypto.createHash('sha1').update(`${lang}\n${text}`).digest('hex') + '.mp3';
    check(fs.existsSync(path.join(app.data, 'voice-cache', cacheName('いぬ', 'ja'))), '读过的存进 voice-cache（文件名和老版本一样）');
    await idle();
    // 再读一遍：从缓存里拿，不再联网
    tts.requests.length = 0;
    await reset();
    await part(cardC, 'word');
    await app.until(async () => (await played()).length >= 1, 8000);
    check(tts.requests.length === 0, '读过的再读，不再联网', tts.requests);
    // 连不上：这一句换回系统语音
    await idle();
    tts.fail = true;
    await reset();
    // C 只露了单词，还占着位置等例句：让它飘走。B 在上面「谁先谁后」里被跳过了：也让它飘走、再重新出来一次
    await app.core('overlay', { name: 'gone', arg: cardC.id });
    await app.core('overlay', { name: 'gone', arg: cardB.id });
    await shown(cardB);
    await part(cardB, 'word');
    said = await app.until(async () => {
      const list = await spoken();
      return list.length >= 1 && list;
    }, 15000);
    check(said && said[0].text === 'ねこ' && (await played()).length === 0, '在线语音连不上时，这一句换回系统语音', { said, requests: tts.requests });
    await app.core('settings', { voiceEngine: 'system' });
  } finally {
    tts.server.close();
    await app.quit();
    app.kill();
  }
};

/** 读书（Beta）：导入 EPUB、开始读、阅读带上的正文、暂停 / 继续、后退、收起、进度落盘、重开后接着读 */
sections.books = async () => {
  const app = new App('books');
  const book = makeEpub({
    title: '弹幕之书',
    author: '自检',
    lang: 'en', // 故意写错：正文是中文
    pages: [
      {
        file: 'c1.xhtml',
        title: '第一章 出发',
        // 后面垫上几十段，免得检查的工夫里书自己滚完了
        body: `<h1>第一章 出发</h1><p>这是第一章的第一句话。这是紧跟着的第二句话。</p><p>第二段只有这一句话。</p>${Array.from({ length: 60 }, (_, i) => `<p>垫在后面的第 ${i + 1} 段，让这一章足够长。</p>`).join('')}`,
      },
      { file: 'c2.xhtml', title: '第二章 抵达', body: '<h1>第二章 抵达</h1><p>第二章的正文从这里开始。</p><p>这是全书的最后一句话。</p>' },
    ],
  });
  const comic = makeEpub({ title: '漫画', pages: [{ file: 'p1.xhtml', body: '<img src="1.jpg" alt=""/>' }], toc: [] });
  const drop = (name, bytes) =>
    app.eval(
      'manager',
      `const bytes = Uint8Array.from(atob(ARGS.b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], ARGS.name));
      window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));`,
      { args: { name, b64: Buffer.from(bytes).toString('base64') } },
    );
  const page = (code) => app.eval('manager', code);
  const text = (selector) => page(`return document.querySelector(${JSON.stringify(selector)})?.textContent ?? null;`);
  const count = (selector) => page(`return document.querySelectorAll(${JSON.stringify(selector)}).length;`);
  const bookButton = async (label) => {
    const find = `[...document.querySelectorAll('.book-actions .btn')].find((el) => el.textContent === ${JSON.stringify(label)})`;
    await app.until(() => page(`return !!${find};`));
    await page(`${find}.click();`);
  };
  const host = async () => (await app.state()).bookHost;
  const lane = async (code) => app.eval(await host(), code);
  const laneTexts = () => lane(`return [...document.querySelectorAll('.book-item')].map((el) => el.textContent);`);
  const lanePaused = () =>
    lane(`const anims = [...document.querySelectorAll('.book-item')].flatMap((el) => el.getAnimations()); return anims.length > 0 && anims.every((a) => a.playState === 'paused');`);
  const reading = async () => (await app.state()).state.reading;
  try {
    // 读书另有一个「多久没操作就暂停」：跑测试时没人动鼠标，关掉
    app.start({ settings: { enabled: false, bookRate: 900, bookIdleMin: 0 } });
    await app.until(() => app.state(), 15000);
    await app.core('menu', 'tray:decks');
    await app.until(() => page('return !!window.api'));
    check((await app.state()).state.books.length === 0, '书架一开始是空的');

    await drop('漫画.epub', comic);
    check(await app.until(() => count('.toast.error')), '没有文字的书导入不了，提示一句', await text('.toast'));
    check((await app.state()).state.books.length === 0 && (await count('.modal')) === 0, '没放上书架，也没当成词单打开导入框');

    await drop('弹幕之书.epub', book);
    const books = await app.until(async () => {
      const list = (await app.state()).state.books;
      return list.length === 1 && list;
    }, 10000);
    check(books, '导入 EPUB', (await app.state()).state.books);
    if (!books) return;
    const bookId = books[0].id;
    check(books[0].speechLang === 'zh-CN', '书里写错的语言被纠正过来', books[0].speechLang);
    await drop('弹幕之书.epub', book);
    await sleep(1500);
    check((await app.state()).state.books.length === 1, '同一本书不放两遍');

    await app.until(() => count('.book-list .book-item-side'));
    await page(`document.querySelector('.book-list .book-item-side').click();`);
    await app.until(() => count('.book-title'));
    check((await text('.book-title')) === '弹幕之书' && (await count('.toc-item')) === 2, '读书页：书名、目录', { title: await text('.book-title'), toc: await count('.toc-item') });
    check(await app.until(async () => (await count('.para')) === 63), '读书页：正文 63 段', await count('.para'));

    // 开始读：弹幕开关临时打开，阅读带出现，正文从头按顺序滚
    await bookButton('开始读');
    check(await app.until(async () => (await reading()).state === 'playing'), '开始读', await reading());
    check((await app.state()).state.settings.enabled === true, '为了读书临时打开弹幕开关');
    check(await app.until(host, 10000), '阅读带放在一个弹幕窗口里');
    const first = await app.until(async () => {
      const list = await laneTexts();
      return list.length && list;
    }, 10000);
    check(first && first[0] === '第一章 出发', '正文从头开始滚', first);
    const seen = await app.until(async () => {
      const list = await laneTexts();
      return list.includes('这是紧跟着的第二句话。') && list;
    }, 15000);
    check(seen && seen.indexOf('这是第一章的第一句话。') < seen.indexOf('这是紧跟着的第二句话。'), '一句一条，按顺序来', seen);
    check(await app.until(() => text('.status-line').then((t) => t && t.includes('正在读《弹幕之书》'))), '侧边栏说明正在读书', await text('.status-line'));

    // 快捷键：暂停 / 继续
    await app.core('shortcut', 'bookToggle');
    check(await app.until(async () => (await reading()).state === 'paused'), '快捷键暂停');
    check(await app.until(lanePaused), '暂停后正文停在原地');
    await app.core('shortcut', 'bookToggle');
    check(await app.until(async () => (await reading()).state === 'playing'), '快捷键继续');
    check(await app.until(async () => !(await lanePaused())), '继续后接着滚');

    // 读到哪了：落盘
    await app.until(async () => {
      await app.core('flush');
      return app.readJson('books.json').books.find((b) => b.id === bookId)?.pos?.para >= 1;
    }, 20000);
    const pos = app.readJson('books.json').books.find((b) => b.id === bookId).pos;
    check(pos.para >= 1, '读到哪了记在 books.json 里', pos);

    // 后退一句
    const before = await laneTexts();
    await app.core('shortcut', 'bookBack');
    check(await app.until(async () => JSON.stringify(await laneTexts()) !== JSON.stringify(before), 5000), '快捷键后退：带子从前一句重新滚');

    // 收起：阅读带没了，开关关回去
    await bookButton('收起');
    check(await app.until(async () => (await reading()).state === 'off'), '收起');
    check(await app.until(async () => (await app.state()).state.settings.enabled === false), '收起之后弹幕开关关回去');
    check(await app.until(async () => !(await app.state()).windows.some((w) => w.startsWith('overlay-'))), '弹幕窗口也拆掉了');
    await app.core('flush');
    const saved = app.readJson('books.json').books.find((b) => b.id === bookId);
    await app.quit();

    // 重开：书还在，读到哪了还在
    app.start();
    await app.until(() => app.state(), 15000);
    const again = (await app.state()).state.books.find((b) => b.id === bookId);
    check(again && again.progress === saved.progress && again.progress > 0, '重开之后书和进度都在', { again, saved: saved.progress });
  } finally {
    await app.quit();
    app.kill();
  }
};

// ───────────────────────── 查词（自带的页面 + 冒充的系统词典） ─────────────────────────

/** 冒充系统词典（WR_DICT_FAKE）：给的每个词一本「假词典」查得到，写法照真词典的「词 | 读音 | 释义」；extra 是另外写好的 */
function fakeDict(terms, extra = {}) {
  return JSON.stringify({ ...Object.fromEntries(terms.map((t) => [t, [['假词典', `${t} | jiǎ | 名词 「${t}」的假释义`]]])), ...extra });
}

/** 查词卡片上词典的内容（还没有就是 null） */
const DICT_TEXT = `return document.querySelector('.card .dict-text')?.textContent ?? null;`;

// 划词查词：当作在别的应用里选中了字（真的读别的应用要「辅助功能」权限，自检里不碰），看小按钮、小窗、收藏
sections.select = async () => {
  const app = new App('select');
  const windows = async (prefix) => (await app.state()).visible.filter((label) => label.startsWith(prefix));
  const open = async (prefix) => app.until(async () => (await windows(prefix))[0], 10000);
  const gone = async (prefix) => app.until(async () => !(await app.state()).windows.some((l) => l.startsWith(prefix)), 5000);
  try {
    const dict = fakeDict(['学生', '安静'], { embarked: [['假词典甲', 'エンバーク 1embarked反查到的一条'], ['假词典乙', 'em･bark | ɪmbɑ́ːrk | 动词 乘船 ▸ embark for Kobe.']] });
    app.start({ settings: { enabled: false }, env: { WR_DICT_FAKE: dict } });
    await app.until(() => app.state(), 15000);
    const { state } = await app.state();
    check(state.settings.selectButton === true && state.settings.shortcutLookup === 'Control+Alt+E', '默认开着小按钮、快捷键 ⌃⌥E', state.settings);

    // 快捷键：直接出释义
    await app.core('fakeSelection', '学生');
    await app.core('shortcut', 'lookup');
    let popup = await open('popup-');
    check(popup, '按快捷键弹出查词小窗', await app.state());
    if (!popup) return;
    const look = (code) => app.eval(popup, code);
    const meaning = await app.until(() => look(DICT_TEXT), 10000);
    check(meaning?.includes('「学生」的假释义'), '不用再点，直接查选中的词', meaning);
    check(!(await look(`return !!document.querySelector('.card-ai, .card-member');`)), '卡片上没有「问 AI」「开通会员」');
    await look(`document.querySelector('.card .star').click();`);
    const note = await app.until(() => look(`const n = document.querySelector('.card-note:not([hidden])'); return n?.textContent || null;`), 5000);
    check(note === '已放进「生词本」词库', '收藏进生词本', note);
    await app.core('flush');
    const deck = app.readJson('library.json').decks.find((d) => d.name === '生词本');
    check(deck?.cards.some((c) => c.front === '学生' && c.back.includes('「学生」的假释义')), '生词本里有这张卡片', deck);
    check(deck?.lang === 'auto', '生词本的朗读语言按内容识别', deck?.lang);
    await look(`setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    check(await gone('popup-'), 'Esc 一下就关掉', await app.state());

    // 几本词典都有的：按词典的顺序一本本列出来
    await app.core('fakeSelection', 'embarked');
    await app.core('shortcut', 'lookup');
    popup = await open('popup-');
    const names = await app.until(() => app.eval(popup, `const n = [...document.querySelectorAll('.dict-name')].map((e) => e.textContent); return n.length ? n.join() : null;`), 10000);
    check(names === '假词典甲,假词典乙', '按词典的顺序一本本列出来', names);
    await app.eval(popup, `document.querySelector('.card .star').click();`);
    check(await app.until(() => app.eval(popup, `return document.querySelector('.card-note:not([hidden])')?.textContent || null;`), 5000), '词典结果也能收藏');
    await app.core('flush');
    const word = app.readJson('library.json').decks.find((d) => d.name === '生词本')?.cards.find((c) => c.front === 'embarked');
    check(word?.back === '动词 乘船' && word.reading === 'ɪmbɑ́ːrk', '卡片背面是短释义，用的是正着查到的那本', word);
    await app.eval(popup, `setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    await gone('popup-');

    // 词典里没有的：说一声，没有「再试一次」
    await app.core('fakeSelection', 'zzqx');
    await app.core('shortcut', 'lookup');
    popup = await open('popup-');
    const missing = await app.until(() => app.eval(popup, `return document.querySelector('.card-error')?.textContent ?? null;`), 10000);
    check(missing?.startsWith('词典里没查到「zzqx」') && !(await app.eval(popup, `return !!document.querySelector('.card-retry');`)), '词典里没有的词：说查不到', missing);
    await app.eval(popup, `setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    await gone('popup-');

    // 用鼠标选字：先冒小按钮，点了才查
    await app.core('fakeSelection', '安静');
    await app.core('selectGesture');
    const pick = await open('pick-');
    check(pick, '选中后冒出小按钮', await app.state());
    if (!pick) return;
    await app.eval(pick, `setTimeout(() => document.getElementById('pick').click(), 300);`);
    popup = await open('popup-');
    check(popup && (await gone('pick-')), '点按钮：按钮收掉、弹出查词小窗', await app.state());
    check(await app.until(async () => (await app.eval(popup, `return document.querySelector('.card-term')?.textContent ?? null;`)) === '安静', 10000), '查的是选中的词');
    // 卡片上的 × 直接关掉小窗
    await app.eval(popup, `setTimeout(() => document.querySelector('.card .icon-btn[aria-label="关闭"]').click(), 100);`);
    check(await gone('popup-'), '点 × 关掉小窗', await app.state());

    // 选得太长：说一声
    await app.core('fakeSelection', '长'.repeat(300));
    await app.core('shortcut', 'lookup');
    popup = await open('popup-');
    const long = await app.until(() => app.eval(popup, `return document.querySelector('.text .card-note')?.textContent ?? null;`), 5000);
    check(long === '选得太长了，最多 200 个字。', '选得太长的提示', long);

    // 设置里关掉小按钮
    await app.core('settings', { selectButton: false });
    await app.core('fakeSelection', '学生');
    await app.core('selectGesture');
    await sleep(800);
    check(!(await app.state()).windows.some((l) => l.startsWith('pick-')), '关掉之后选字不冒按钮');

    // 设置页里有这一栏
    await app.core('menu', 'settings');
    const section = await app.until(() => app.eval('manager', `return document.getElementById('sec-select')?.textContent ?? null;`), 10000);
    check(section?.includes('划词查词') && section.includes('辅助功能权限') && section.includes('生词本'), '设置里有「划词查词」', section);
    await app.quit();

    // 没给「辅助功能」权限时按快捷键：打开设置、落在划词查词那一栏，不弹查词小窗
    app.start({ settings: { selectButton: true }, env: { WR_AX_UNTRUSTED: '1' } });
    await app.until(() => app.state(), 15000);
    await app.core('shortcut', 'lookup');
    const landed = await app.until(
      () => app.eval('manager', `const el = document.getElementById('sec-select'); if (!el) return null; const r = el.getBoundingClientRect(); return r.top >= 0 && r.top < innerHeight * 0.7 ? el.textContent : null;`),
      10000,
    );
    check(landed?.includes('还没授权') && landed.includes('去授权'), '没权限时落在设置的「划词查词」', landed);
    check(!(await app.state()).windows.some((l) => l.startsWith('popup-')), '没权限时不弹查词小窗');
    await app.core('selectGesture');
    await sleep(600);
    check(!(await app.state()).windows.some((l) => l.startsWith('pick-')), '没权限时选字不冒按钮');
    await app.quit();
  } finally {
    app.kill();
  }
};

sections.lookup = async () => {
  const app = new App('lookup');
  const book = makeEpub({
    title: '查词之书',
    author: '自检',
    lang: 'zh',
    pages: [
      {
        file: 'c1.xhtml',
        title: '第一章',
        body: `<h1>第一章</h1><p>图书馆里的学生正在安静地读书。窗外下着小雨。</p>${Array.from({ length: 40 }, (_, i) => `<p>后面垫着的第 ${i + 1} 段文字。</p>`).join('')}`,
      },
    ],
  });
  const page = (code) => app.eval('manager', code);
  const look = (code) => app.eval('lookup', code);
  const host = async () => (await app.state()).bookHost;
  const lane = async (code) => app.eval(await host(), code);
  const lanePaused = () =>
    lane(`const anims = [...document.querySelectorAll('.book-item')].flatMap((el) => el.getAnimations()); return anims.length > 0 && anims.every((a) => a.playState === 'paused');`);
  const lookupVisible = async () => (await app.state()).visible.includes('lookup');
  try {
    // 课堂播放器指到一个没人用的端口：保证「播放器没开」（这台机器上可能真开着一个）
    app.start({
      settings: { enabled: false, bookRate: 120, bookIdleMin: 0 },
      env: { WR_DICT_FAKE: fakeDict(['学生', '读书', '图书馆', '图书']), WR_LOOKUP_ORIGIN: 'http://localhost:5999' },
    });
    await app.until(() => app.state(), 15000);
    const env = (await app.state()).state.env;
    check(env.onlineVoice === false, '没设冒充的在线语音：这一版没有在线语音', env);
    check((await app.state()).state.settings.lookupSource === 'ai', '查词默认用自带的页面');

    // 设置页：没有在线语音的版本不出现「系统语音 / 在线语音」的选择
    await app.core('menu', 'settings');
    const voicePicker = await app.until(
      () => page(`const el = [...document.querySelectorAll('.segmented')].find((e) => e.textContent.includes('在线语音')); return el ? { hidden: el.hidden || el.offsetParent === null } : null;`),
    );
    check(voicePicker?.hidden === true, '设置里看不到「在线语音」', voicePicker);
    // 支持作者：中文界面爱发电在前、也有 Ko-fi
    const support = await app.until(() => page(`const row = [...document.querySelectorAll('.set-row')].find((r) => r.textContent.includes('支持作者')); return row ? [...row.querySelectorAll('button')].map((b) => b.textContent.trim()).filter(Boolean) : null;`));
    check(support?.join() === '爱发电,Ko-fi', '设置里有「支持作者」：爱发电、Ko-fi', support);

    await app.core('menu', 'tray:decks');
    await app.until(() => page('return !!window.api'));
    await app.eval(
      'manager',
      `const bytes = Uint8Array.from(atob(ARGS.b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], ARGS.name));
      window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));`,
      { args: { name: '查词之书.epub', b64: Buffer.from(book).toString('base64') } },
    );
    const books = await app.until(async () => {
      const list = (await app.state()).state.books;
      return list.length === 1 && list;
    }, 10000);
    check(books, '导入书', (await app.state()).state.books);
    if (!books) return;
    await app.until(() => page(`return document.querySelectorAll('.book-list .book-item-side').length;`));
    await page(`document.querySelector('.book-list .book-item-side').click();`);
    const startButton = `[...document.querySelectorAll('.book-actions .btn')].find((el) => el.textContent === '开始读')`;
    await app.until(() => page(`return !!${startButton};`));
    await page(`${startButton}.click();`);
    check(await app.until(host, 10000), '开始读');

    // 鼠标在阅读带上停住（冒充）：带子旁边开查词小窗，里面是自带的页面
    const band = await app.until(
      () =>
        lane(`const items = [...document.querySelectorAll('.book-item[data-seq]')].filter((el) => el.textContent.includes('图书馆'));
        if (!items.length) return null;
        const rect = items[0].getBoundingClientRect();
        return { top: rect.top, bottom: rect.bottom, seqs: items.map((el) => Number(el.dataset.seq)) };`),
      15000,
    );
    check(band, '带子上滚到了那一句', band);
    if (!band) return;
    await app.core('bookHold', band);
    check(await app.until(lookupVisible, 10000), '查词小窗显示出来了', await app.state());
    const url = await look('return location.href;');
    check(url.startsWith('tauri://localhost/renderer/lookup/index.html?mode=strip'), '小窗里是自带的查词页面', url);
    const shown = await app.until(() => look(`const words = [...document.querySelectorAll('.text .w')]; return words.length ? { title: document.querySelector('.head-title').textContent, text: document.querySelector('.text').textContent, words: words.map((w) => w.textContent) } : null;`));
    check(shown?.title === '查词之书' && shown.text.includes('图书馆里的学生正在安静地读书。'), '小窗里：书名、带子上的那一句', shown);
    check(shown && shown.words.includes('学生'), '分好了词', shown?.words);

    // 点一个词：查词典（冒充的）
    await look(`[...document.querySelectorAll('.text .w')].find((w) => w.textContent === '学生').click();`);
    const card = await app.until(() => look(DICT_TEXT), 10000);
    check(card?.includes('「学生」的假释义'), '点词出词典卡片', card);
    check(await app.until(lanePaused, 5000), '卡片开着的时候带子停着');

    // 收藏：进「书名 生词」词库
    await look(`document.querySelector('.card .star').click();`);
    const note = await app.until(() => look(`const n = document.querySelector('.card-note'); return n && !n.hidden ? n.textContent : null;`), 5000);
    check(note === '已放进「查词之书 生词」词库', '收藏', note);
    await app.core('flush');
    const deck = app.readJson('library.json').decks.find((d) => d.name === '查词之书 生词');
    const saved = deck?.cards.find((c) => c.front === '学生');
    check(saved && saved.back.includes('「学生」的假释义') && saved.example === '图书馆里的学生正在安静地读书。', '词库里有这张卡片', saved);
    check(deck?.lang === 'zh-CN', '生词词库的朗读语言跟着书', deck?.lang);
    check((await look(`return [...document.querySelectorAll('.text .w.saved')].map((w) => w.textContent);`)).includes('学生'), '收藏过的词带底色');

    // 词典里没有的词：说查不到
    await look(`[...document.querySelectorAll('.text .w')].find((w) => w.textContent === '安静').click();`);
    const error = await app.until(() => look(`return document.querySelector('.card-error')?.textContent ?? null;`), 10000);
    check(error?.startsWith('词典里没查到「安静」'), '查不到的提示', error);
    // 「图书馆」系统可能分成「图书」「馆」（看系统版本），点开头那个：换一个词，卡片跟着换
    await look(`[...document.querySelectorAll('.text .w')].find((w) => w.textContent.startsWith('图书')).click();`);
    check((await app.until(() => look(DICT_TEXT), 10000))?.includes('假释义'), '换一个词，卡片跟着换');

    // Esc：先收卡片，再收小窗
    await look(`setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    check(await app.until(async () => !(await look(`return !!document.querySelector('.card');`))), 'Esc 收起卡片');
    await look(`setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    check(await app.until(async () => !(await lookupVisible()), 5000), '再按 Esc 收起小窗');
    await app.core('bookHold', null);

    // 读书页「正文」：嵌着同一个页面，点词、收藏也一样
    const textTab = `[...document.querySelectorAll('.segmented button')].find((b) => b.textContent === '正文')`;
    await app.until(() => page(`return !!${textTab};`));
    await page(`${textTab}.click();`);
    const frameSrc = await app.until(() => page(`const f = document.querySelector('.book-lookup-frame'); return f && f.contentDocument?.querySelector('.para .w') ? f.src : null;`), 10000);
    check(frameSrc?.startsWith('tauri://localhost/renderer/lookup/index.html?mode=page'), '正文换成了自带的查词页面', frameSrc);
    await page(`const doc = document.querySelector('.book-lookup-frame').contentDocument;
      [...doc.querySelectorAll('.para .w')].find((w) => w.textContent === '读书').click();`);
    const pageCard = await app.until(() => page(`return document.querySelector('.book-lookup-frame').contentDocument.querySelector('.card .dict-text')?.textContent ?? null;`), 10000);
    check(pageCard?.includes('「读书」的假释义'), '正文里点词出词典卡片', pageCard);
    await page(`document.querySelector('.book-lookup-frame').contentDocument.querySelector('.card .star').click();`);
    check(
      await app.until(async () => {
        await app.core('flush');
        return app.readJson('library.json').decks.find((d) => d.name === '查词之书 生词')?.cards.some((c) => c.front === '读书');
      }, 5000),
      '正文里收藏',
    );
    check(
      await app.until(() => page(`return [...document.querySelector('.book-lookup-frame').contentDocument.querySelectorAll('.w.saved')].some((w) => w.textContent === '学生');`)),
      '正文里：小窗里收藏过的词也带底色',
    );

    // 换成课堂播放器（没开）：正文退回纯文字，给一个打开它的入口；换回来又能查
    await app.core('settings', { lookupSource: 'player' });
    const offline = await app.until(() => page(`const bar = document.querySelector('.book-offline'); return bar && !bar.hidden && !document.querySelector('.book-lookup-frame') ? bar.textContent : null;`), 10000);
    check(offline?.includes('课堂播放器没开'), '选了课堂播放器、它没开：提示一句', offline);
    await app.core('settings', { lookupSource: 'ai' });
    check(await app.until(() => page(`return !!document.querySelector('.book-lookup-frame')?.contentDocument?.querySelector('.para .w');`), 10000), '换回自带的又能查');
    check(!app.logText().includes('panicked'), '没有崩溃');
  } finally {
    await app.quit();
    app.kill();
  }
};

/** 英文界面：第一次启动跟系统语言走、老用户不变、各个窗口都是英文 */
sections.english = async () => {
  // 系统首选语言用 -AppleLanguages 冒充（只影响这个进程）
  const asEnglish = ['-AppleLanguages', '(en-US)'];
  const asChinese = ['-AppleLanguages', '(zh-Hans-CN, en-US)'];
  // 一行里有汉字、却没有假名：多半是漏翻的中文（日语示例里有假名；语言那一行本来就中英都写）
  const leftovers = (text) =>
    text.split('\n').map((l) => l.trim()).filter((l) => /\p{Script=Han}/u.test(l) && !/[぀-ヿ]/.test(l) && !/Language|中文|日本語/.test(l));

  // 1. 全新安装、系统是英文：英文界面、日语示例词库
  let app = new App('english-fresh');
  let shared = null;
  try {
    app.start({ fresh: true, args: asEnglish });
    const first = await app.until(() => app.state(), 15000);
    check(first?.state.settings.uiLanguage === 'en', '全新安装 + 英文系统 → 英文界面', first?.state.settings.uiLanguage);
    const names = first?.state.decks.map((d) => d.name) ?? [];
    check(names.length === 2 && names.every((n) => /^Sample · /.test(n)), '英文用户拿到英文的示例词库', names);
    await app.core('flush');
    check(app.readJson('settings.json').uiLanguage === 'en', '英文存进了 settings.json');
    await app.core('menu', 'settings');
    const settingsText = await app.until(() => app.eval('manager', `const t = document.body.innerText; return t.includes('Floating words') || t.includes('Language') ? t : null;`));
    check(settingsText && (await app.eval('manager', 'return document.documentElement.lang;')) === 'en', '设置页是英文', settingsText?.slice(0, 200));
    check(settingsText && leftovers(settingsText).length === 0, '设置页没有漏翻的中文', settingsText && leftovers(settingsText));
    await app.core('menu', 'tray:decks');
    const decksText = await app.until(() => app.eval('manager', `const t = document.body.innerText; return t.includes('Sample') ? t : null;`));
    check(decksText && leftovers(decksText).length === 0, '词库页没有漏翻的中文', decksText && leftovers(decksText));
    await app.quit();
    // 再开一次（这回不暂停：跑测试时没人动鼠标）：弹幕窗口也是英文
    app.start({ settings: { intervalSec: 2 } });
    const overlayLang = await app.until(async () => {
      const overlay = (await app.state()).windows.find((w) => w.startsWith('overlay-'));
      return overlay ? app.eval(overlay, 'return window.__WR_LANG;', { timeout: 3000 }) : null;
    }, 20000);
    check(overlayLang === 'en', '重开后还是英文，弹幕窗口也是英文', overlayLang);
    await app.quit();
    shared = app.data;
  } finally {
    app.kill();
  }

  // 2. 全新安装、系统是中文：中文界面、中文示例词库
  app = new App('english-zh');
  try {
    app.start({ fresh: true, args: asChinese });
    const first = await app.until(() => app.state(), 15000);
    check(first?.state.settings.uiLanguage === 'zh', '全新安装 + 中文系统 → 中文界面', first?.state.settings.uiLanguage);
    check(first && first.state.decks.every((d) => !/^Sample/.test(d.name)), '中文用户拿到中文的示例词库', first?.state.decks.map((d) => d.name));
    await app.quit();
  } finally {
    app.kill();
  }

  // 3. 老用户升级：有词库、设置文件里没有 uiLanguage（或者设置文件丢了），系统是英文 → 还是中文，词库不动
  for (const [what, keepSettings] of [['设置里没有这一项', true], ['设置文件丢了', false]]) {
    app = new App('english-old');
    try {
      fs.cpSync(shared, app.data, { recursive: true });
      const file = path.join(app.data, 'settings.json');
      if (keepSettings) {
        const old = JSON.parse(fs.readFileSync(file, 'utf8'));
        delete old.uiLanguage;
        fs.writeFileSync(file, JSON.stringify(old));
      } else fs.rmSync(file);
      const before = fs.readFileSync(path.join(app.data, 'library.json'), 'utf8');
      app.start({ fresh: true, args: asEnglish });
      const first = await app.until(() => app.state(), 15000);
      check(first?.state.settings.uiLanguage === 'zh', `老用户升级（${what}）+ 英文系统 → 仍是中文`, first?.state.settings.uiLanguage);
      await app.quit();
      const after = JSON.parse(fs.readFileSync(path.join(app.data, 'library.json'), 'utf8'));
      check(after.decks.length === JSON.parse(before).decks.length, `老用户升级（${what}）：词库没多没少`);
    } finally {
      app.kill();
    }
  }

  // 4. 英文界面读日语书：查词小窗、正文页都是英文，收藏进英文名字的词库
  app = new App('english-book');
  const book = makeEpub({
    title: '日本語の本',
    author: 'test',
    lang: 'ja',
    pages: [{ file: 'c1.xhtml', title: '第一章', body: `<h1>第一章</h1><p>図書館で学生が静かに本を読んでいる。</p>${Array.from({ length: 40 }, (_, i) => `<p>うしろの文 ${i + 1}。</p>`).join('')}` }],
  });
  const page = (code) => app.eval('manager', code);
  const look = (code) => app.eval('lookup', code);
  const host = async () => (await app.state()).bookHost;
  const lane = async (code) => app.eval(await host(), code);
  try {
    app.start({ settings: { uiLanguage: 'en', enabled: false, bookRate: 120, bookIdleMin: 0 }, env: { WR_DICT_FAKE: fakeDict(['学生']), WR_LOOKUP_ORIGIN: 'http://localhost:5999' } });
    await app.until(() => app.state(), 15000);
    await app.core('menu', 'tray:decks');
    await app.until(() => page('return document.title'));
    await page(`document.querySelector('.tabs [data-tab="books"], [data-view="books"]')?.click();`);
    await dropImport(app, 'nihongo.epub', book);
    const books = await app.until(async () => {
      const list = (await app.state()).state.books;
      return list.length === 1 && list;
    }, 10000);
    check(books, '英文界面导入日语书');
    if (!books) return;
    await app.until(() => page(`return document.querySelectorAll('.book-list .book-item-side').length;`));
    await page(`document.querySelector('.book-list .book-item-side').click();`);
    const startButton = `[...document.querySelectorAll('.book-actions .btn')].find((el) => /^(Start|Resume|Continue)/.test(el.textContent))`;
    const startLabel = await app.until(() => page(`return ${startButton}?.textContent ?? null;`));
    check(startLabel, '读书页按钮是英文', startLabel);
    await page(`${startButton}.click();`);
    check(await app.until(host, 10000), '开始读');
    const band = await app.until(
      () =>
        lane(`const items = [...document.querySelectorAll('.book-item[data-seq]')].filter((el) => el.textContent.includes('図書館'));
        if (!items.length) return null;
        const rect = items[0].getBoundingClientRect();
        return { top: rect.top, bottom: rect.bottom, seqs: items.map((el) => Number(el.dataset.seq)) };`),
      15000,
    );
    check(band, '带子上滚到了那一句');
    if (!band) return;
    await app.core('bookHold', band);
    check(await app.until(async () => (await app.state()).visible.includes('lookup'), 10000), '查词小窗显示出来了');
    check((await app.until(() => look('return window.__WR_LANG;'))) === 'en', '查词小窗是英文');
    const words = await app.until(() => look(`const w = [...document.querySelectorAll('.text .w')].map((x) => x.textContent); return w.length ? w : null;`));
    const target = words?.find((w) => w.includes('学生')) ?? words?.find((w) => /\p{Script=Han}/u.test(w));
    check(target, '日语句子分好了词', words);
    await look(`[...document.querySelectorAll('.text .w')].find((w) => w.textContent === ${JSON.stringify(target)}).click();`);
    check(await app.until(() => look(DICT_TEXT), 10000), '点词出词典卡片');
    await look(`document.querySelector('.card .star').click();`);
    const note = await app.until(() => look(`const n = document.querySelector('.card-note'); return n && !n.hidden ? n.textContent : null;`), 5000);
    check(note && /^Added to deck/.test(note), '收藏的提示是英文', note);
    const other = words.find((w) => w !== target && /\p{Script=Han}/u.test(w) && w !== '学生');
    if (other) {
      await look(`[...document.querySelectorAll('.text .w')].find((w) => w.textContent === ${JSON.stringify(other)}).click();`);
      const missing = await app.until(() => look(`return document.querySelector('.card-error')?.textContent ?? null;`), 10000);
      check(missing?.includes('isn’t in your dictionaries'), '查不到的提示是英文', missing);
    }
    await look(`setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    await look(`setTimeout(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), 100);`);
    await app.core('bookHold', null);
    // 读书页「Text」：嵌着的查词页也是英文
    const textTab = `[...document.querySelectorAll('.segmented button')].find((b) => b.textContent === 'Text')`;
    const hasTab = await app.until(() => page(`return !!${textTab};`));
    check(hasTab, '读书页有「Text」');
    if (hasTab) {
      await page(`${textTab}.click();`);
      const frameLang = await app.until(() => page(`const f = document.querySelector('.book-lookup-frame'); return f && f.contentDocument?.querySelector('.para .w') ? f.contentWindow.__WR_LANG : null;`), 10000);
      check(frameLang === 'en', '读书页里嵌着的查词页也是英文', frameLang);
    }
    // 会员已经去掉了：设置里没有这一栏
    await app.core('menu', 'settings');
    const settingsText = await app.until(() => page(`const t = document.body.innerText; return t.includes('Floating words') ? t : null;`));
    check(settingsText && !/Membership/.test(settingsText), '设置里没有 Membership', settingsText?.slice(0, 120));
    const support = await app.until(() => page(`const row = [...document.querySelectorAll('.set-row')].find((r) => r.textContent.includes('Support While Reader')); return row ? [...row.querySelectorAll('button')].map((b) => b.textContent.trim()).filter(Boolean) : null;`));
    check(support?.join() === 'Ko-fi', '英文界面的「Support While Reader」只给 Ko-fi', support);
    await app.quit();
  } finally {
    app.kill();
  }
};

/** 弹来弹去（像 DVD 待机画面）：屏幕上一直只有一条，碰到边就换一个词，不出界 */
sections.bounce = async () => {
  const app = new App('bounce');
  try {
    // 最快速度、大字号；「显示区域」设成顶部 ¼ 也不管用，照样在整块屏幕里弹
    app.start({ settings: { intervalSec: 1, motion: 'bounce', speed: 400, fontSize: 60, region: 'top-quarter' } });
    const overlay = await app.until(async () => (await app.state()).windows.find((w) => w.startsWith('overlay-')), 15000);
    check(overlay, '弹幕窗口建起来了');
    if (!overlay) return;
    // 在弹幕窗口里每 100 毫秒看一眼：几条、写的什么、在哪
    const samples = await app.eval(
      overlay,
      `const out = [];
       for (let i = 0; i < 150; i++) {
         const els = [...document.querySelectorAll('#stage .dm')];
         const r = els[0]?.getBoundingClientRect();
         out.push({ n: els.length, text: els[0]?.querySelector('.dm-front')?.textContent ?? null,
           box: r && { l: r.left, t: r.top, r: r.right, b: r.bottom }, w: innerWidth, h: innerHeight });
         await new Promise((r) => setTimeout(r, 100));
       }
       return out;`,
      { timeout: 20000 },
    );
    const withWord = samples.filter((x) => x.n > 0);
    check(withWord.length > 100, '弹来弹去的那条一直在屏幕上', withWord.length);
    check(samples.every((x) => x.n <= 1), '屏幕上一次只有一条', samples.map((x) => x.n).join(''));
    const texts = withWord.map((x) => x.text).filter((t, i, all) => i === 0 || t !== all[i - 1]);
    check(texts.length >= 3, '碰边换了好几次词', texts);
    const pad = 2;
    const outside = withWord.filter((x) => x.box.l < -pad || x.box.r > x.w + pad || x.box.t < -pad || x.box.b > x.h + pad);
    check(outside.length === 0, '没跑出屏幕', outside.slice(0, 3));
    check(withWord.some((x) => x.box.t > x.h * 0.4), '不受「显示区域」限制，下半屏也去', Math.max(...withWord.map((x) => x.box.t)));
    const st = (await app.state()).state;
    check(st.today.shown >= texts.length, '每换一个词记一次曝光', { shown: st.today.shown, texts: texts.length });

    // 换回横着飘：弹着的那条淡出，之后照常从右边飘进来
    await app.core('menu', 'settings');
    await app.until(() => app.eval('manager', 'return !!window.api'));
    // 设置页：弹来弹去时「显示区域」显示成全屏、点不了
    const regionUi = await app.until(() =>
      app.eval('manager', `const b = [...document.querySelectorAll('.segmented button')].find((x) => x.textContent === '顶部 ¼'); const f = [...document.querySelectorAll('.segmented button')].find((x) => x.textContent === '全屏'); return b && { disabled: b.disabled, fullOn: f.classList.contains('on'), quarterOn: b.classList.contains('on') };`),
    );
    check(regionUi?.disabled && regionUi.fullOn && !regionUi.quarterOn, '设置页里「显示区域」锁在全屏', regionUi);
    await app.eval('manager', "await window.api.updateSettings({ motion: 'scroll' }); return true;");
    const scrolled = await app.until(
      () =>
        app.eval(
          overlay,
          `return [...document.querySelectorAll('#stage .dm')].some((el) => el.getAnimations().some((a) => /^translate3d\\([\\d.-]+px, 0(px)?, 0(px)?\\)$/.test(a.effect?.getKeyframes?.()[0]?.transform || '')));`,
        ),
      15000,
    );
    check(scrolled, '换回「横着飘」以后弹幕又横着飘了');
    await app.quit();
  } finally {
    app.kill();
  }
};

/** 内置词表：从侧边栏打开、整份加成词库、同名的显示「已添加」；顺便量一下几千个词的词库存起来多慢、多大 */
sections.wordlists = async () => {
  const app = new App('wordlists');
  try {
    app.start({ settings: { enabled: false } });
    await app.until(() => app.state(), 15000);
    await app.core('menu', 'tray:decks');
    await app.until(() => app.eval('manager', 'return !!window.api'));

    const OPEN = `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      document.querySelector('.modal-head button')?.click();
      const entry = [...document.querySelectorAll('.side-foot .side-item')].find((b) => b.textContent.includes('内置词表'));
      if (!entry) return { error: '侧边栏没有「内置词表…」' };
      entry.click();
      let modal = null;
      for (let i = 0; i < 50 && !modal; i++) { await sleep(100); modal = document.querySelector('.modal .wordlists'); }
      if (!modal) return { error: '没有弹出内置词表' };
      const rows = [...modal.querySelectorAll('.wordlist-row')].map((r) => ({
        name: r.querySelector('.wordlist-name').textContent,
        meta: r.querySelector('.wordlist-meta').textContent,
        button: r.querySelector('button').textContent.trim(),
      }));
      return { rows, overflow: modal.scrollWidth > modal.clientWidth + 1 };
    `;
    const ADD = `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const row = [...document.querySelectorAll('.wordlist-row')].find((r) => r.querySelector('.wordlist-name').textContent === ARGS.name);
      if (!row) return { error: '找不到这一行' };
      const t0 = performance.now();
      row.querySelector('button').click();
      for (let i = 0; i < 200 && document.querySelector('.modal'); i++) await sleep(50);
      return { ms: Math.round(performance.now() - t0), open: !!document.querySelector('.modal'), toast: document.querySelector('.toast')?.innerText || '', title: document.querySelector('.main')?.innerText.slice(0, 200) || '' };
    `;

    // 第一次打开时的欢迎条上多了一个按钮：别挤出去
    const welcome = await app.eval(
      'manager',
      `const w = document.querySelector('.welcome'); if (!w) return null;
       const a = w.querySelector('.welcome-actions');
       return { text: a.innerText, overflow: w.scrollWidth > w.clientWidth + 1 || [...a.children].some((b) => b.getBoundingClientRect().right > w.getBoundingClientRect().right + 1), width: w.clientWidth };`,
    );
    if (welcome) check(!welcome.overflow && /四六级/.test(welcome.text), '欢迎条上有内置词表的按钮，没挤出去', welcome);
    else console.log('   （没看到欢迎条，跳过）');

    const first = await app.eval('manager', OPEN);
    if (!check(!first.error, '打开内置词表', first)) return;
    const names = first.rows.map((r) => r.name);
    for (const want of ['四级词汇（CET-4）', '六级词汇（CET-6）', '考研英语词汇', '雅思词汇（IELTS）', '托福词汇（TOEFL）', '日语 N5 词汇', '日语 N1 词汇']) {
      check(names.includes(want), `列表里有「${want}」`, names);
    }
    check(!first.overflow, '列表没有横向溢出');
    check(first.rows.every((r) => r.button === '添加'), '一开始都是「添加」', first.rows);
    check(/3,849 个词/.test(first.rows.find((r) => r.name === '四级词汇（CET-4）')?.meta || ''), '四级显示 3,849 个词', first.rows[0]);

    const cet4 = await app.eval('manager', ADD, { args: { name: '四级词汇（CET-4）' }, timeout: 20000 });
    check(!cet4.open && /3,849/.test(cet4.toast), '加四级：对话框关了、提示加了多少', cet4);
    const deck = deckByName(await app.state(), '四级词汇（CET-4）');
    check(deck?.counts.total === 3849, '四级词库里有 3849 个词', deck?.counts);
    console.log(`   加四级 ${cet4.ms} 毫秒`);

    const again = await app.eval('manager', OPEN);
    check(again.rows.find((r) => r.name === '四级词汇（CET-4）')?.button === '已添加', '再打开时四级显示「已添加」', again.rows[0]);

    // 最大的一份：GRE 7504 个词
    const gre = await app.eval('manager', ADD, { args: { name: 'GRE 词汇' }, timeout: 30000 });
    check(!gre.open, '加 GRE', gre);
    console.log(`   加 GRE ${gre.ms} 毫秒`);

    // N5：中文释义当背面，英文放备注，朗读语言是日语
    await app.eval('manager', OPEN);
    await app.eval('manager', ADD, { args: { name: '日语 N5 词汇' } });
    const save = await app.until(() => {
      const lib = app.readJson('library.json');
      return lib.decks.some((d) => d.name === '日语 N5 词汇') && lib;
    }, 10000);
    const n5 = save?.decks.find((d) => d.name === '日语 N5 词汇');
    const student = n5?.cards.find((c) => c.front === '学生');
    check(student?.reading === 'がくせい' && /学生/.test(student.back) && /student/i.test(student.note), 'N5 的「学生」：读音、中文释义、英文备注', student);
    check(n5?.lang === 'ja-JP', 'N5 词库的朗读语言是日语', n5?.lang);
    check(save?.decks.find((d) => d.name === '四级词汇（CET-4）')?.lang === 'en-US', '四级词库的朗读语言是英语');
    const size = fs.statSync(path.join(app.data, 'library.json')).size;
    console.log(`   library.json ${(size / 1024 / 1024).toFixed(1)} MB`);

    // 管理窗口读一个几千张卡片的词库要多久
    const t0 = Date.now();
    const cards = await app.eval('manager', `return (await window.api.getCards(ARGS.id)).length`, { args: { id: deck.id } });
    console.log(`   读 ${cards} 张卡片 ${Date.now() - t0} 毫秒`);
    const quitStart = Date.now();
    const exited = await app.quit();
    check(exited && exited.code === 0, '正常退出', exited);
    console.log(`   退出 ${Date.now() - quitStart} 毫秒`);
  } finally {
    app.kill();
  }

  // 英文界面：只列日语的几份，背面是英文释义
  const en = new App('wordlists-en');
  try {
    en.start({ settings: { enabled: false, uiLanguage: 'en' } });
    await en.until(() => en.state(), 15000);
    await en.core('menu', 'tray:decks');
    await en.until(() => en.eval('manager', 'return !!window.api'));
    // 换到英文界面之前在中文界面加过 N4（词库叫中文名）：这里也要认出来
    await en.eval('manager', `return window.api.createDeck({ name: '日语 N4 词汇' })`);
    const lists = await en.eval('manager', 'return window.api.wordlistCatalog()');
    check(!!lists.find((l) => l.id === 'jlpt-n4')?.deckId, '英文界面认得中文名的 N4 词库（显示已添加）', lists.find((l) => l.id === 'jlpt-n4'));
    check(lists.length === 5 && lists.every((l) => /^JLPT N\d vocabulary$/.test(l.name)), '英文界面只有 JLPT 五份', lists.map((l) => l.name));
    const added = await en.eval('manager', `return window.api.addWordlist('jlpt-n5')`);
    const lib = await en.until(() => en.readJson('library.json').decks.find((d) => d.name === 'JLPT N5 vocabulary'), 10000);
    const student = lib?.cards.find((c) => c.front === '学生');
    check(added.added > 0 && /student/i.test(student?.back || '') && !student?.note, '英文界面：背面是英文释义', student);
    await en.quit();
  } finally {
    en.kill();
  }
};

// ───────────────────────── 跑 ─────────────────────────

const wanted = process.argv.slice(2);
const names = wanted.length ? wanted : Object.keys(sections);
for (const name of names) if (!sections[name]) throw new Error(`没有这一段：${name}（有 ${Object.keys(sections).join(' ')}）`);

if (!process.env.WR_E2E_NO_BUILD) {
  console.log('编译开发版……');
  execFileSync('node', ['scripts/prepare-tauri.mjs', '--dev'], { cwd: root, stdio: 'inherit' });
  execFileSync('cargo', ['build', '-p', 'while-reader'], { cwd: root, stdio: 'inherit' });
}

for (const name of names) {
  section = name;
  const start = Date.now();
  console.log(`── ${name}`);
  try {
    await sections[name]();
  } catch (error) {
    check(false, '这一段跑崩了', error.stack || String(error));
  }
  console.log(`   ${((Date.now() - start) / 1000).toFixed(1)} 秒`);
}

console.log(`\n通过 ${passed} 项${failures.length ? `，失败 ${failures.length} 项：\n${failures.map((f) => `  - ${f}`).join('\n')}` : '，全部通过'}`);
process.exit(failures.length ? 1 : 0);
