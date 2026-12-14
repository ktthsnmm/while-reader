// 给 GitHub 首页做截图：用临时数据起一个开发版，只截应用自己的窗口（screencapture -l），不截屏幕上别的东西。
//
//   node scripts/readme/capture.mjs zh|en   → scripts/readme/raw/<语言>/*.png（原始截图，compose.py 再拼成首页用的图）
//
// 要先 `cargo build -p while-reader`，并编好窗口列表小工具：swiftc -O scripts/readme/wins.swift -o scripts/readme/raw/wins
// 运行时弹幕、小窗会在屏幕上出现几十秒（别动鼠标）。第一次截图时系统可能要「屏幕录制」权限。

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const lang = process.argv[2] === 'en' ? 'en' : 'zh';
const here = import.meta.dirname;
const root = path.join(here, '..', '..');
const exe = path.join(root, 'target', 'debug', 'while-reader');
const wins = path.join(here, 'raw', 'wins');
const outDir = path.join(here, 'raw', lang);
fs.mkdirSync(outDir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// 查词截图用的「词典」：内容是自己写的，不是哪本真词典的原文
const DICT = {
  serendipity: [
    [
      lang === 'en' ? 'Dictionary' : '英汉词典',
      lang === 'en'
        ? 'ser·en·dip·i·ty | ˌserənˈdɪpəti | noun the luck of finding something good without looking for it ▸ It was pure serendipity that we met.'
        : 'ser·en·dip·i·ty | ˌserənˈdɪpəti | 名词 意外发现好东西的运气；机缘巧合 ▸ 我们的相遇纯属机缘巧合。',
    ],
  ],
};

class App {
  constructor() {
    this.dir = fs.mkdtempSync(path.join(os.tmpdir(), 'wr-readme-'));
    this.data = path.join(this.dir, 'data');
    this.dev = path.join(this.dir, 'dev');
    this.out = path.join(this.dev, 'out');
    fs.mkdirSync(this.out, { recursive: true });
    fs.mkdirSync(this.data, { recursive: true });
    this.seq = 0;
  }
  start(settings) {
    fs.writeFileSync(path.join(this.data, 'settings.json'), JSON.stringify({ idlePauseMin: 0, ...settings }));
    this.proc = spawn(exe, [], {
      cwd: root,
      env: { ...process.env, WR_USER_DATA: this.data, WR_DEV_EVAL: this.dev, WR_TOUCHBAR: 'off', WR_DICT_FAKE: JSON.stringify(DICT) },
      stdio: 'ignore',
    });
  }
  async wait(id, timeout) {
    const file = path.join(this.out, `${id}.json`);
    for (const end = Date.now() + timeout; Date.now() < end; await sleep(50)) {
      if (fs.existsSync(file)) {
        const r = JSON.parse(fs.readFileSync(file, 'utf8'));
        fs.rmSync(file);
        if (!r.ok) throw new Error(r.error);
        return r.value;
      }
    }
    throw new Error(`没有回音：${id}`);
  }
  core(op, arg = null, timeout = 8000) {
    const id = `c${++this.seq}`;
    fs.writeFileSync(path.join(this.dev, `core__${id}.json`), JSON.stringify({ op, arg }));
    return this.wait(id, timeout);
  }
  eval(label, body, timeout = 10000) {
    const id = `e${++this.seq}`;
    const ret = (v) => `(window.__wr?.invoke ?? window.__TAURI_INTERNALS__.invoke)('dev_result', { id: ${JSON.stringify(id)}, value: ${v} })`;
    fs.writeFileSync(
      path.join(this.dev, `${label}__${id}.js`),
      `(async () => { ${body}\n})().then((value) => ${ret('{ ok: true, value: value ?? null }')}, (e) => ${ret('{ ok: false, error: String(e && e.stack || e) }')});`,
    );
    return this.wait(id, timeout);
  }
  async until(fn, timeout = 15000) {
    for (const end = Date.now() + timeout; Date.now() < end; await sleep(200)) {
      try {
        const v = await fn();
        if (v) return v;
      } catch {
        // 还没好
      }
    }
    return null;
  }
  /** 这个进程的窗口：[{ id, layer, x, y, w, h }] */
  windows() {
    return execFileSync(wins, [String(this.proc.pid)])
      .toString()
      .trim()
      .split('\n')
      .filter(Boolean)
      .map((l) => {
        const [id, layer, x, y, w, h] = l.split(' ').map(Number);
        return { id, layer, x, y, w, h };
      });
  }
  shot(win, name) {
    execFileSync('screencapture', ['-x', '-o', '-l', String(win.id), path.join(outDir, `${name}.png`)]);
  }
  async quit() {
    try {
      await this.core('menu', 'quit', 3000);
    } catch {
      // 退出途中来不及回话
    }
    await sleep(1500);
    if (this.proc.exitCode === null) this.proc.kill('SIGKILL');
  }
}

const app = new App();
try {
  app.start({ uiLanguage: lang, intervalSec: 1, speed: 90, fontSize: 26, hover: true });
  await app.until(() => app.core('state'), 20000);
  // 示例词库再加一份内置的日语 N5，弹幕里有带假名的
  await app.core('menu', 'tray:decks');
  await app.until(() => app.eval('manager', 'return !!window.api;'));
  await app.eval('manager', `await window.api.addWordlist('jlpt-n5'); return true;`, 20000);

  const overlayLabel = (await app.core('state')).windows.find((l) => l.startsWith('overlay-'));
  // 1. 弹幕：飘一阵子，全部停住，记下每条的位置，截弹幕窗口。来几轮，攒够不同的几条
  const pills = [];
  for (let round = 0; round < 5; round++) {
    await sleep(6000);
    const rects = await app.eval(
      overlayLabel,
      `document.getAnimations().forEach((a) => a.pause());
       return [...document.querySelectorAll('.dm')].map((el) => { const r = el.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height, text: el.textContent }; })
         .filter((r) => r.x > 4 && r.x + r.w < innerWidth - 4);`,
    );
    const overlay = app.windows().find((w) => w.layer > 0 && w.w > 400);
    app.shot(overlay, `overlay-${round}`);
    pills.push({ shot: `overlay-${round}.png`, win: overlay, rects });
    await app.eval(overlayLabel, `document.getAnimations().forEach((a) => a.play()); return true;`);
  }
  fs.writeFileSync(path.join(outDir, 'pills.json'), JSON.stringify(pills, null, 1));

  // 2. 管理窗口：词库页（先把「弹幕已经开始飘了」的提示收掉）
  await app.eval('manager', `[...document.querySelectorAll('button')].find((b) => /^(知道了|Got it)$/.test(b.textContent.trim()))?.click(); return true;`);
  await app.eval('manager', `document.querySelector('.side-item, .deck-item')?.click(); return true;`);
  await sleep(1200);
  const manager = () => app.windows().find((w) => w.layer === 0 && w.w > 600);
  app.shot(manager(), 'manager');

  // 3. 悬停：停住弹幕，冒充鼠标停在一条上，截详情卡片
  await app.eval(overlayLabel, `document.getAnimations().forEach((a) => a.pause()); return true;`);
  const decks = (await app.core('state')).state.decks;
  const deck = decks.find((d) => /N5/.test(d.name)) ?? decks[0];
  const cards = await app.eval('manager', `return await window.api.getCards(${JSON.stringify(deck.id)});`);
  // 挑一个带汉字、有读音的词，卡片上读音标在词上面
  const pick = cards.find((c) => /^\p{Script=Han}{2}$/u.test(c.front) && c.reading && c.back.length < 20) ?? cards.find((c) => c.reading) ?? cards[0];
  const card = { ...pick, deck: deck.name, color: deck.color, seen: 3, lang: 'ja-JP' };
  const before = new Set(app.windows().map((w) => w.id));
  await app.core('overlay', { name: 'hover-start', arg: { card, anchor: { left: 300, top: 300, right: 520, bottom: 350 }, x: 400 } });
  const cardWin = await app.until(() => app.windows().find((w) => !before.has(w.id) && w.w > 100));
  await sleep(800);
  if (cardWin) app.shot(cardWin, 'card');
  await app.core('overlay', { name: 'hover-end', arg: null }).catch(() => {});
  await app.eval(overlayLabel, `document.getAnimations().forEach((a) => a.play()); return true;`);

  // 4. 划词查词：当作在别的应用里选中了 serendipity
  await app.core('settings', { enabled: false });
  await sleep(800);
  const before2 = new Set(app.windows().map((w) => w.id));
  await app.core('fakeSelection', 'serendipity');
  await app.core('shortcut', 'lookup');
  const popup = await app.until(() => app.windows().find((w) => !before2.has(w.id) && w.w > 200 && w.h > 100));
  await sleep(1500);
  if (popup) app.shot(popup, 'lookup');
  console.log(JSON.stringify({ pills: pills.map((p) => p.rects.length), card: !!cardWin, popup: !!popup, cardFront: card?.front }));
} finally {
  await app.quit();
}
