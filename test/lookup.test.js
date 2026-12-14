import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  LOOKUP_ORIGIN,
  LOOKUP_START_LINK,
  OWN_LOOKUP_PATH,
  PLAYER_LOOKUP_PATH,
  cleanLookupOrigin,
  isLookupPage,
  lookupPageUrl,
  placeLookup,
  readerMessage,
  stripFontSize,
  stripTheme,
} from '../src/shared/lookup.js';

test('服务的地址：只认本机的 http://localhost:端口，别的一律退回默认的', () => {
  assert.equal(LOOKUP_ORIGIN, 'http://localhost:5177');
  assert.equal(cleanLookupOrigin('http://localhost:5199'), 'http://localhost:5199');
  assert.equal(cleanLookupOrigin(' http://localhost:5199/ '), 'http://localhost:5199');
  for (const bad of [
    undefined,
    null,
    5199,
    '',
    'localhost:5199',
    'https://localhost:5199',
    'http://127.0.0.1:5199',
    'http://example.com:5199',
    'http://localhost.example.com:5199',
    'http://localhost:5199/reader.html',
    'http://localhost:5199@example.com',
    'http://localhost:5',
    'file:///etc/passwd',
  ]) {
    assert.equal(cleanLookupOrigin(bad), LOOKUP_ORIGIN, String(bad));
  }
});

test('查词页面的地址：小窗、整章；嵌在自己页面里时不要底色、配色跟着自己', () => {
  assert.equal(lookupPageUrl(LOOKUP_ORIGIN, 'strip'), 'http://localhost:5177/reader.html?mode=strip');
  assert.equal(lookupPageUrl(LOOKUP_ORIGIN, 'strip', { theme: 'eye' }), 'http://localhost:5177/reader.html?mode=strip&theme=eye');
  assert.equal(
    lookupPageUrl('http://localhost:5199', 'page', { bare: true, theme: 'dark' }),
    'http://localhost:5199/reader.html?mode=page&bg=none&theme=dark',
  );
  // 不认得的样子按整章算
  assert.equal(lookupPageUrl(LOOKUP_ORIGIN, 'whatever'), 'http://localhost:5177/reader.html?mode=page');
});

test('窗口、框架里只许装查词页面：别的地址、别的页面、长得像的都不算', () => {
  assert.equal(isLookupPage(LOOKUP_ORIGIN, lookupPageUrl(LOOKUP_ORIGIN, 'strip', { theme: 'auto' })), true);
  assert.equal(isLookupPage(LOOKUP_ORIGIN, 'http://localhost:5177/reader.html'), true);
  for (const bad of [
    'http://localhost:5177/',
    'http://localhost:5177/index.html?next=/reader.html',
    'http://localhost:5177/reader.html.evil',
    'http://localhost:5177/x/reader.html',
    'http://localhost:51770/reader.html',
    'http://localhost:5177.example.com/reader.html',
    'http://example.com/reader.html',
    'https://localhost:5177/reader.html',
    'file:///reader.html',
    LOOKUP_START_LINK,
    'about:blank',
    '',
    null,
  ]) {
    assert.equal(isLookupPage(LOOKUP_ORIGIN, bad), false, String(bad));
  }
});

test('小窗的配色、字号跟着阅读带：深色底配深色，米色底配暖色；带子的字调大了，小窗里的字也大一些', () => {
  assert.equal(stripTheme('dark'), 'dark');
  assert.equal(stripTheme('cream'), 'eye');
  assert.equal(stripTheme('clear'), 'auto');
  assert.equal(stripTheme(undefined), 'auto');

  assert.equal(stripFontSize(18), 19);
  assert.equal(stripFontSize(34), 19);
  assert.equal(stripFontSize(40), 22);
  assert.equal(stripFontSize(50), 28);
  assert.equal(stripFontSize(80), 30);
  assert.equal(stripFontSize('abc'), 19);
});

test('查词页面发来的消息：认得的核对成固定的样子，不认得的、缺东西的一律不要', () => {
  assert.deepEqual(readerMessage({ from: 'reader', type: 'ready', mode: 'strip', version: 1, extra: 'x' }), { type: 'ready' });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'close' }), { type: 'close' });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'down' }), { type: 'down' });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'up' }), { type: 'up' });
  // 会员已经去掉了：旧页面发来的「开通会员」不认
  assert.equal(readerMessage({ from: 'reader', type: 'open-membership' }), null);
  assert.deepEqual(readerMessage({ from: 'reader', type: 'size', height: 123.2 }), { type: 'size', height: 124 });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'size', height: 0 }), { type: 'size', height: 0 });
  // 高得离谱的压到一个上限
  assert.deepEqual(readerMessage({ from: 'reader', type: 'size', height: 1e9 }), { type: 'size', height: 4000 });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'busy', busy: true }), { type: 'busy', busy: true });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'busy', busy: 'yes' }), { type: 'busy', busy: false });
  assert.deepEqual(readerMessage({ from: 'reader', type: 'read-from', para: 7 }), { type: 'read-from', para: 7 });

  for (const bad of [
    null,
    undefined,
    'ready',
    42,
    [],
    {},
    { type: 'ready' },
    { from: 'host', type: 'ready' },
    { from: 'reader' },
    { from: 'reader', type: 'eval', code: 'x' },
    { from: 'reader', type: 'size' },
    { from: 'reader', type: 'size', height: -1 },
    { from: 'reader', type: 'size', height: 'tall' },
    { from: 'reader', type: 'size', height: Infinity },
    { from: 'reader', type: 'read-from' },
    { from: 'reader', type: 'read-from', para: -1 },
    { from: 'reader', type: 'read-from', para: 1.5 },
    { from: 'reader', type: 'read-from', para: '3' },
  ]) {
    assert.equal(readerMessage(bad), null, JSON.stringify(bad));
  }
});

// 一块 1440×900 的屏幕，可用区域从菜单栏下面开始
const AREA = { x: 0, y: 25, width: 1440, height: 875 };

test('小窗摆在哪：带子在上面、中间时放下面，跟着光标左右走，不出屏幕', () => {
  const band = { top: 40, bottom: 110 };
  const at = placeLookup({ area: AREA, band, height: 180, cursorX: 700, below: true });
  assert.deepEqual(at, { x: 340, y: 25 + 110 + 10, width: 720, height: 180, below: true });

  // 光标在屏幕最左、最右：靠边留一点空，不出去
  assert.equal(placeLookup({ area: AREA, band, height: 180, cursorX: 5, below: true }).x, 12);
  assert.equal(placeLookup({ area: AREA, band, height: 180, cursorX: 1439, below: true }).x, 1440 - 720 - 12);

  // 内容比带子下面的地方还高：只占到屏幕底，剩下的在小窗里滚
  const tall = placeLookup({ area: AREA, band, height: 3000, cursorX: 700, below: true });
  assert.equal(tall.y, 145);
  assert.equal(tall.y + tall.height, 25 + 875 - 12);
  // 内容还没排出来（高度是 0）：先给一个最小的高度
  assert.equal(placeLookup({ area: AREA, band, height: 0, cursorX: 700, below: true }).height, 64);
});

test('小窗摆在哪：带子在屏幕下方时放上面，内容变高时底边不动、往上长', () => {
  const band = { top: 760, bottom: 830 };
  const short = placeLookup({ area: AREA, band, height: 120, cursorX: 700, below: false });
  const long = placeLookup({ area: AREA, band, height: 420, cursorX: 700, below: false });
  assert.equal(short.below, false);
  assert.equal(short.y + short.height, 25 + 760 - 10);
  assert.equal(long.y + long.height, 25 + 760 - 10);
  assert.equal(long.height, 420);
  assert.ok(long.y < short.y);
  // 再高也不顶出屏幕上边
  const huge = placeLookup({ area: AREA, band, height: 3000, cursorX: 700, below: false });
  assert.equal(huge.y, 25 + 12);
  assert.equal(huge.y + huge.height, 25 + 760 - 10);
});

test('小窗摆在哪：第二块屏幕（坐标不从零开始）、很窄的屏幕、没说放哪边', () => {
  // 第二块屏幕在右边
  const second = { x: 1440, y: 0, width: 1920, height: 1080 };
  const at = placeLookup({ area: second, band: { top: 500, bottom: 580 }, height: 200, cursorX: 1440 + 960, below: true });
  assert.deepEqual(at, { x: 1440 + 960 - 360, y: 590, width: 720, height: 200, below: true });

  // 很窄的屏幕：宽度至少 360，但不超过屏幕
  assert.equal(placeLookup({ area: { x: 0, y: 0, width: 600, height: 800 }, band: { top: 10, bottom: 80 }, height: 100, cursorX: 300 }).width, 360);
  assert.equal(placeLookup({ area: { x: 0, y: 0, width: 300, height: 800 }, band: { top: 10, bottom: 80 }, height: 100, cursorX: 150 }).width, 276);

  // 没说放哪边：哪边地方大放哪边
  assert.equal(placeLookup({ area: AREA, band: { top: 40, bottom: 110 }, height: 100, cursorX: 700 }).below, true);
  assert.equal(placeLookup({ area: AREA, band: { top: 760, bottom: 830 }, height: 100, cursorX: 700 }).below, false);
});

test('自带的查词页面：地址、只认它自己的那一页', () => {
  const origin = 'tauri://localhost';
  assert.equal(OWN_LOOKUP_PATH, '/renderer/lookup/index.html');
  assert.equal(
    lookupPageUrl(origin, 'strip', { theme: 'eye', path: OWN_LOOKUP_PATH }),
    'tauri://localhost/renderer/lookup/index.html?mode=strip&theme=eye',
  );
  assert.equal(lookupPageUrl(origin, 'page', { bare: true, path: OWN_LOOKUP_PATH }), 'tauri://localhost/renderer/lookup/index.html?mode=page&bg=none');
  assert.equal(isLookupPage(origin, 'tauri://localhost/renderer/lookup/index.html?mode=strip', OWN_LOOKUP_PATH), true);
  assert.equal(isLookupPage(origin, 'tauri://localhost/renderer/manager/index.html', OWN_LOOKUP_PATH), false);
  assert.equal(isLookupPage(origin, 'tauri://localhost/reader.html', OWN_LOOKUP_PATH), false);
  // 不给 path 还是播放器的那一页
  assert.equal(isLookupPage(origin, 'tauri://localhost/renderer/lookup/index.html'), false);
  assert.equal(PLAYER_LOOKUP_PATH, '/reader.html');
});

test('解释、收藏：只核对编号，内容交给 Rust 那边', () => {
  const explain = { from: 'reader', type: 'explain', id: 'e-1', term: '猫', sentence: '猫がいる。' };
  assert.deepEqual(readerMessage(explain), { type: 'explain', id: 'e-1', data: explain });
  const save = { from: 'reader', type: 'save', id: 's_2', term: '猫' };
  assert.deepEqual(readerMessage(save), { type: 'save', id: 's_2', data: save });
  for (const id of [undefined, 3, '', 'a b', 'x'.repeat(41), '<x>']) {
    assert.equal(readerMessage({ from: 'reader', type: 'explain', id }), null, String(id));
  }
  assert.equal(readerMessage({ from: 'host', type: 'explain', id: 'e' }), null);
});
