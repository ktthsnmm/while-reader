import assert from 'node:assert/strict';
import { test } from 'node:test';

import { DEFAULT_SETTINGS, sanitizeSettings } from '../src/shared/defaults.js';
import { audibleApps, audioAppName, ignoredAudioApps, isSpeechService, listeningApps } from '../src/shared/audio.js';

const chromeHelper = {
  pid: 501,
  owner: 500,
  path: '/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/140/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper',
  ownerPath: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
};
const safariAudio = {
  pid: 601,
  owner: 600,
  path: '/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU',
  ownerPath: '/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari',
};
const siri = { pid: 700, owner: 700, path: '/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd', ownerPath: '/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd' };
const afplay = { pid: 800, owner: 799, path: '/usr/bin/afplay', ownerPath: '/usr/local/bin/some-cli' };
const ours = { pid: 900, owner: 899, path: '/Applications/While Reader.app/Contents/Frameworks/While Reader Helper.app/Contents/MacOS/While Reader Helper', ownerPath: '/Applications/While Reader.app/Contents/MacOS/While Reader' };

test('出声的进程算到哪个应用头上', () => {
  // 应用自带的 Helper：最外层的那个 .app
  assert.equal(audioAppName(chromeHelper), 'Google Chrome');
  // WebKit 的音频服务在系统目录里，算到对它负责的 Safari 头上
  assert.equal(audioAppName(safariAudio), 'Safari');
  // 命令行工具：用它自己的名字
  assert.equal(audioAppName(afplay), 'afplay');
  assert.equal(audioAppName({ path: '', ownerPath: '' }), '');
});

test('自己在朗读、系统在后台待命的进程都不算；同一个应用的几个进程只算一次', () => {
  const procs = [ours, siri, chromeHelper, { ...chromeHelper, pid: 502 }, safariAudio];
  assert.deepEqual(audibleApps(procs, { ownPids: new Set([899, 900]) }), { playing: ['Google Chrome', 'Safari'], ignored: [] });
  // 对它负责的进程是我们自己（打包后的应用里，朗读的音频服务就是这样）
  assert.deepEqual(audibleApps([{ ...ours, pid: 950 }], { ownPids: new Set([899]) }), { playing: [], ignored: [] });
  assert.deepEqual(audibleApps([]), { playing: [], ignored: [] });
  assert.deepEqual(audibleApps(null), { playing: [], ignored: [] });
});

test('用户设成「不算」的应用单独列出来，不算在内', () => {
  const result = audibleApps([chromeHelper, safariAudio, afplay], { ignore: 'Safari\n  afplay \n\n' });
  assert.deepEqual(result, { playing: ['Google Chrome'], ignored: ['Safari', 'afplay'] });
  assert.deepEqual(ignoredAudioApps(' Claude \nClaude\n\nMusic'), ['Claude', 'Music']);
});

test('「有别的声音时不朗读」这项设置：默认关着', () => {
  assert.equal(DEFAULT_SETTINGS.quietWhenAudio, false);
  assert.equal(DEFAULT_SETTINGS.audioIgnore, '');
  assert.equal(sanitizeSettings({ quietWhenAudio: true }).quietWhenAudio, true);
  assert.equal(sanitizeSettings({ audioIgnore: 'Claude\nMusic' }).audioIgnore, 'Claude\nMusic');
  assert.equal(sanitizeSettings({ audioIgnore: 7 }).audioIgnore, '');
});

test('麦克风在用：听写和 Siri 算数（它们往扬声器「输出」时不算），自己和设成不算的应用不算', () => {
  const zoom = { pid: 1000, owner: 1000, path: '/Applications/zoom.us.app/Contents/MacOS/zoom.us', ownerPath: '/Applications/zoom.us.app/Contents/MacOS/zoom.us' };
  // 听写时是系统的语音服务在用麦克风：显示成看得懂的名字
  assert.deepEqual(listeningApps([siri]), { listening: ['听写 / Siri'], ignored: [] });
  assert.deepEqual(audibleApps([siri]), { playing: [], ignored: [] });
  assert.deepEqual(listeningApps([zoom, chromeHelper, { ...chromeHelper, pid: 502 }]), { listening: ['zoom.us', 'Google Chrome'], ignored: [] });
  assert.deepEqual(listeningApps([ours, zoom], { ownPids: new Set([899, 900]) }), { listening: ['zoom.us'], ignored: [] });
  assert.deepEqual(listeningApps([zoom, siri], { ignore: 'zoom.us' }), { listening: ['听写 / Siri'], ignored: ['zoom.us'] });
  assert.deepEqual(listeningApps([siri], { ignore: '听写 / Siri' }), { listening: [], ignored: ['听写 / Siri'] });
  assert.deepEqual(listeningApps(undefined), { listening: [], ignored: [] });
});

test('出声的设备自己带麦克风（USB 耳机、声卡）：有声音在放时，系统语音服务去「听」它不算在用麦克风', () => {
  const zoom = { pid: 1000, owner: 1000, path: '/Applications/zoom.us.app/Contents/MacOS/zoom.us', ownerPath: '/Applications/zoom.us.app/Contents/MacOS/zoom.us' };
  const monitoring = { ...siri, duplex: true };
  assert.deepEqual(listeningApps([monitoring], { playbackRecently: true }), { listening: [], ignored: [] });
  // 周围没有声音可以解释：是真的在听写
  assert.deepEqual(listeningApps([monitoring], { playbackRecently: false }), { listening: ['听写 / Siri'], ignored: [] });
  // 用的是单独的麦克风：不管有没有声音在放都算
  assert.deepEqual(listeningApps([siri], { playbackRecently: true }), { listening: ['听写 / Siri'], ignored: [] });
  // 普通应用不会去「听」扬声器：从耳机的麦克风输入就是在用麦克风
  assert.deepEqual(listeningApps([{ ...zoom, duplex: true }], { playbackRecently: true }), { listening: ['zoom.us'], ignored: [] });
  assert.equal(isSpeechService(siri), true);
  assert.equal(isSpeechService(zoom), false);
  assert.equal(isSpeechService(undefined), false);
});

test('「麦克风在用时不朗读」这项设置：默认开着，不算在内的应用和放声音那一项分开记', () => {
  assert.equal(DEFAULT_SETTINGS.quietWhenMic, true);
  assert.equal(DEFAULT_SETTINGS.micIgnore, '');
  // 老的设置文件里没有这一项：按默认开着
  assert.equal(sanitizeSettings({ quietWhenAudio: true }).quietWhenMic, true);
  assert.equal(sanitizeSettings({ quietWhenMic: false }).quietWhenMic, false);
  assert.equal(sanitizeSettings({ micIgnore: 'zoom.us' }).micIgnore, 'zoom.us');
  assert.equal(sanitizeSettings({ micIgnore: 7 }).micIgnore, '');
  assert.equal(sanitizeSettings({ audioIgnore: 'Music' }).micIgnore, '');
});
