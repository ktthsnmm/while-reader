import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import { DEFAULT_SETTINGS } from '../src/shared/defaults.js';

// 设置页依赖浏览器环境，不能直接 import；把 PRESETS 那一段取出来单独求值
const src = readFileSync(new URL('../src/renderer/manager/settings-view.js', import.meta.url), 'utf8');
const block = src.match(/const PRESETS = (\[[\s\S]*?\n\]);/)[1];
const PRESETS = new Function('L', `return ${block};`)((zh) => zh);

test('「默认均衡」会撤回其他预设改过的所有项', () => {
  const balanced = PRESETS.find((p) => p.id === 'balanced').patch;
  const others = PRESETS.filter((p) => p.id !== 'balanced');
  for (const p of others) {
    for (const key of Object.keys(p.patch)) {
      assert.ok(key in balanced, `${p.id} 改了 ${key}，默认均衡没有管它`);
    }
  }
});

test('「默认均衡」里没写在默认值之外的开关（朗读、轮换）都回到默认', () => {
  const balanced = PRESETS.find((p) => p.id === 'balanced').patch;
  for (const key of ['mode', 'poolSize', 'speakExample', 'speakRepeat', 'speakRepeatTimes', 'speakOnAppear']) {
    assert.equal(balanced[key], DEFAULT_SETTINGS[key], key);
  }
});
