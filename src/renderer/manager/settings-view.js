// 设置页。所有改动立即生效（真实的弹幕也会跟着变），不需要「保存」按钮。

import { IS_EN, L, plural } from '../../shared/i18n.js';
import { ignoredAudioApps } from '../../shared/audio.js';
import { DECK_COLORS, DEFAULT_SETTINGS } from '../../shared/defaults.js';
import { fillWord } from '../../shared/pitch.js';
import { REVIVE_DAYS } from '../../shared/scheduler.js';
import { cueLines, defaultCues, speechLangLabel } from '../../shared/speech.js';
import { createVoiceList } from '../shared/voices.js';
import { button, clear, h, icon, openModal, segmented, select, slider, toast, toggle } from './dom.js';
import { shortcutRecorder } from './recorder.js';
import {
  applyWithUndo,
  createBgSwitcher,
  createPresetBar,
  createSearchNav,
  modifiedKeys,
  presetToastText,
  resetConfirmLabel,
  resetToastText,
  settingRow,
  settingSection,
} from './settings-ui.js';

// 「出现频率」滑块的档位：越往右越密
const INTERVALS = [180, 120, 90, 60, 45, 30, 20, 15, 12, 10, 8, 6, 5, 4, 3, 2, 1];

const PREVIEW_SAMPLES_ZH = [
  {
    front: '見透かす',
    reading: 'みすかす',
    back: '看透，看穿',
    example: '相手の考えを見透かす。／看穿对方的想法。',
    lang: 'ja-JP',
    color: DECK_COLORS[0],
    phase: 0.28,
  },
  {
    front: '机会成本',
    back: '为了得到某样东西而放弃的其他选择里，价值最高的那一个',
    lang: 'zh-CN',
    color: DECK_COLORS[1],
    phase: 0.66,
  },
];

// 英文界面：日语单词配英文释义，再来一条英文释义的例子
const PREVIEW_SAMPLES_EN = [
  {
    front: '見透かす',
    reading: 'みすかす',
    back: 'to see through',
    example: '相手の考えを見透かす。／To see through what the other person is thinking.',
    lang: 'ja-JP',
    color: DECK_COLORS[0],
    phase: 0.28,
  },
  {
    front: 'opportunity cost',
    back: 'the value of the best alternative you give up when you make a choice',
    lang: 'en-US',
    color: DECK_COLORS[1],
    phase: 0.66,
  },
];

const PREVIEW_SAMPLES = IS_EN ? PREVIEW_SAMPLES_EN : PREVIEW_SAMPLES_ZH;

const MODE_HINTS = {
  familiarize: L(
    '小批轮换，标已眼熟后换新词进来，适合大词库。',
    'Rotates a small batch of unfamiliar cards; marking one familiar brings in a new one.',
  ),
  random: L(
    '在所有未眼熟内容里均匀随机抽，适合小词库或随便看看。',
    'Picks uniformly at random from all unfamiliar cards. Good for small decks.',
  ),
};

const REGION_META = {
  'top-quarter': { top: '0%', height: '25%', label: L('顶部 ¼', 'Top ¼') },
  'top-half': { top: '0%', height: '50%', label: L('上半屏', 'Top half') },
  full: { top: '0%', height: '100%', label: L('全屏', 'Full screen') },
  'bottom-half': { top: '50%', height: '50%', label: L('下半屏', 'Bottom half') },
  'bottom-quarter': { top: '75%', height: '25%', label: L('底部 ¼', 'Bottom ¼') },
};

// 场景预设：一键切换到常见使用风格（带撤销）
const PRESETS = [
  {
    id: 'balanced',
    label: L('默认均衡', 'Balanced'),
    desc: L('胶囊 · 适中频率与速度', 'Pill · balanced pace'),
    patch: {
      style: 'pill',
      fontSize: 24,
      opacity: 0.85,
      colorMode: 'deck',
      content: 'both',
      showReading: true,
      showExample: true,
      motion: 'scroll',
      intervalSec: 6,
      oneAtATime: false,
      waitForSpeech: false,
      speed: 70,
      region: 'full',
      speakOnAppear: false,
      // 回想自测、沉浸磨耳朵会改的项，这里要撤回默认值
      mode: 'familiarize',
      poolSize: 20,
      speakExample: false,
      speakRepeat: false,
      speakRepeatTimes: 2,
    },
  },
  {
    id: 'subtle',
    label: L('专注轻打扰', 'Subtle'),
    desc: L('小号描边 · 顶部 ¼ · 一次一条', 'Small outline · top ¼ · one at a time'),
    patch: {
      style: 'outline',
      fontSize: 18,
      opacity: 0.65,
      content: 'both',
      showReading: true,
      showExample: false,
      motion: 'scroll',
      intervalSec: 15,
      oneAtATime: true,
      waitForSpeech: false,
      speed: 60,
      region: 'top-quarter',
      speakOnAppear: false,
    },
  },
  {
    id: 'recall',
    label: L('回想自测', 'Active recall'),
    desc: L('先正面后揭晓 · 15 条小池精轮', 'Reveal back later · 15-card rotation'),
    patch: {
      style: 'pill',
      fontSize: 26,
      opacity: 0.9,
      content: 'reveal',
      showReading: true,
      showExample: true,
      motion: 'scroll',
      intervalSec: 8,
      oneAtATime: true,
      speed: 65,
      region: 'top-half',
      mode: 'familiarize',
      poolSize: 15,
    },
  },
  {
    id: 'audio',
    label: L('沉浸磨耳朵', 'Audio immersion'),
    desc: L('自动朗读 · 读完再飘 · 复读 2 遍', 'Auto read-aloud · wait · repeat 2×'),
    patch: {
      style: 'pill',
      fontSize: 24,
      opacity: 0.85,
      content: 'both',
      showReading: true,
      showExample: true,
      motion: 'scroll',
      intervalSec: 6,
      oneAtATime: false,
      waitForSpeech: true,
      speed: 70,
      speakOnAppear: true,
      speakExample: true,
      speakRepeat: true,
      speakRepeatTimes: 2,
    },
  },
  {
    id: 'bounce',
    label: L('DVD 弹跳', 'DVD bounce'),
    desc: L('全屏单条斜向弹跳 · 碰边换词', 'Single card bouncing off screen edges'),
    patch: {
      style: 'pill',
      fontSize: 28,
      opacity: 0.9,
      content: 'both',
      showReading: true,
      showExample: false,
      motion: 'bounce',
      speed: 95,
    },
  },
];

// 各分组包含的设置键（用于计算「已改动」与安全重置——不碰 enabled / uiLanguage / book*）
const SECTION_KEYS = {
  appearance: ['style', 'fontSize', 'opacity', 'colorMode', 'content', 'maxChars', 'showReading', 'showExample'],
  pacing: ['motion', 'intervalSec', 'oneAtATime', 'waitForSpeech', 'speed', 'target', 'region', 'displays'],
  speech: [
    'voiceEngine',
    'speakOnAppear',
    'speakCue',
    'cueText',
    'quietWhenAudio',
    'quietWhenMic',
    'speakOnHover',
    'speakBack',
    'speakExample',
    'speakExampleTranslation',
    'speakRepeat',
    'speakRepeatTimes',
    'speakRate',
    'speakVolume',
  ],
  memory: ['mode', 'poolSize', 'revive'],
  system: ['hover', 'shortcutToggle', 'shortcutFamiliar', 'idlePauseMin', 'launchAtLogin', 'hideFromCapture'],
  select: ['selectButton', 'shortcutLookup'],
};

const ALL_RESET_KEYS = [
  ...SECTION_KEYS.appearance,
  ...SECTION_KEYS.pacing,
  ...SECTION_KEYS.speech,
  ...SECTION_KEYS.memory,
  ...SECTION_KEYS.system,
  ...SECTION_KEYS.select,
];

function clip(text, max) {
  const chars = [...text];
  return chars.length > max ? `${chars.slice(0, max - 1).join('')}…` : text;
}

export function mountSettingsView(root, ctx) {
  let state = ctx.getState();
  // 用默认值垫底：主进程和这个页面的版本不一致时（开发中常见），缺的设置项也有值可用
  let s = { ...DEFAULT_SETTINGS, ...state.settings };
  const { env } = state;

  // ───────── 提交改动 ─────────
  // 拖滑块时会连续触发：攒一下再发给主进程，本地预览则立即更新

  let pending = {};
  let sendTimer = 0;
  function change(patch) {
    s = { ...s, ...patch };
    Object.assign(pending, patch);
    onLocalChange(Object.keys(patch));
    if (!sendTimer) sendTimer = setTimeout(flush, 60);
  }
  function flush() {
    sendTimer = 0;
    const patch = pending;
    pending = {};
    if (Object.keys(patch).length) ctx.call('updateSettings', patch).catch(() => {});
  }

  /** 应用一组设置改动并同步控件外观（用于预设、重置、一键启用前置项） */
  function applyPatchAndSync(patch) {
    change(patch);
    syncAllControls();
  }

  function resetKeys(keys, scopeLabel) {
    const dirty = modifiedKeys(s, DEFAULT_SETTINGS, keys);
    if (!dirty.length) return;
    const patch = {};
    for (const k of dirty) patch[k] = DEFAULT_SETTINGS[k];
    applyWithUndo({
      current: s,
      patch,
      apply: applyPatchAndSync,
      message: resetToastText(scopeLabel, dirty.length),
    });
  }

  // ───────── 吸顶交互预览台 ─────────

  let previewPaused = false;
  let previewCollapsed = false;
  let previewBg = 'split';
  let previewAnims = [];
  let previewTimer = 0;
  let bounceRaf = 0;

  // 只显示在 Touch Bar 上时总是横着飘，「弹来弹去」不生效（和 Rust 的 engine_bouncing 一致）
  const touchBarOnly = () => s.target === 'touchbar' && (state.env?.touchBar ?? env.touchBar) === 'ok';
  // 实际的飘法：预览和摘要按这个画
  const effectiveMotion = () => (s.motion === 'bounce' && !touchBarOnly() ? 'bounce' : 'scroll');

  const zoneOverlay = h('div', { class: 'preview-zone', hidden: true });
  const stage = h('div', { class: 'preview-stage' });
  const previewBox = h('div', { class: 'preview-box bg-split' }, zoneOverlay, stage);
  const previewSummary = h('span', { class: 'preview-summary-text' });

  const pausePreviewBtn = h(
    'button',
    {
      class: 'preview-tool-btn',
      type: 'button',
      title: L('暂停预览动画', 'Pause preview'),
      'aria-label': L('暂停预览动画', 'Pause preview'),
      onClick: () => {
        previewPaused = !previewPaused;
        updatePreviewPauseUi();
        if (effectiveMotion() === 'scroll') {
          for (const anim of previewAnims) {
            if (previewPaused) anim.pause();
            else anim.play();
          }
        }
      },
    },
    icon('pause', 13),
  );

  const collapsePreviewBtn = h(
    'button',
    {
      class: 'preview-tool-btn preview-collapse-btn',
      type: 'button',
      title: L('收起预览区', 'Collapse preview'),
      'aria-label': L('收起预览区', 'Collapse preview'),
      onClick: () => {
        previewCollapsed = !previewCollapsed;
        previewBox.hidden = previewCollapsed;
        collapsePreviewBtn.classList.toggle('on', previewCollapsed);
        collapsePreviewBtn.title = previewCollapsed ? L('展开预览区', 'Expand preview') : L('收起预览区', 'Collapse preview');
        collapsePreviewBtn.setAttribute('aria-label', collapsePreviewBtn.title);
        if (!previewCollapsed) renderPreview();
        else stopPreviewAnims();
      },
    },
    icon('chevron', 13),
  );

  function updatePreviewPauseUi() {
    clear(pausePreviewBtn).append(icon(previewPaused ? 'play' : 'pause', 13));
    pausePreviewBtn.classList.toggle('on', previewPaused);
    pausePreviewBtn.title = previewPaused ? L('继续预览动画', 'Resume preview') : L('暂停预览动画', 'Pause preview');
    pausePreviewBtn.setAttribute('aria-label', pausePreviewBtn.title);
  }

  const previewDock = h(
    'div',
    { class: 'preview-dock' },
    h(
      'div',
      { class: 'preview-bar' },
      h('span', { class: 'preview-label' }, L('实时预览', 'Live preview')),
      previewSummary,
      h(
        'div',
        { class: 'preview-tools' },
        createBgSwitcher((bg) => {
          previewBg = bg;
          previewBox.className = `preview-box bg-${previewBg}`;
        }),
        pausePreviewBtn,
        h(
          'button',
          {
            class: 'preview-tool-btn',
            type: 'button',
            title: L('读一条试试', 'Read one'),
            'aria-label': L('读一条试试', 'Read one'),
            onClick: speakSample,
          },
          icon('volume', 13),
        ),
        collapsePreviewBtn,
      ),
    ),
    previewBox,
  );

  function stopPreviewAnims() {
    for (const anim of previewAnims) anim.cancel();
    previewAnims = [];
    cancelAnimationFrame(bounceRaf);
    bounceRaf = 0;
  }

  function buildSampleNode(sample, i) {
    const color =
      s.colorMode === 'white' ? '#ffffff' : s.colorMode === 'random' ? DECK_COLORS[(i * 3 + 4) % DECK_COLORS.length] : sample.color;
    const hidden = [];
    const backEl = s.content === 'front' ? null : h('span', { class: 'dm-back' }, clip(sample.back, s.maxChars));
    if (backEl) hidden.push(backEl);
    const exampleEl = s.showExample && sample.example ? h('div', { class: 'dm-example', lang: sample.lang }, sample.example) : null;
    if (exampleEl) hidden.push(exampleEl);
    const el = h(
      'div',
      {
        class: `dm ${s.style} ${s.colorMode === 'white' ? 'no-dot' : ''} ${exampleEl ? 'has-example' : ''}`,
        style: { '--c': color },
      },
      h(
        'div',
        { class: 'dm-main' },
        h('span', { class: 'dm-dot' }),
        fillWord(h('span', { class: 'dm-front', lang: sample.lang }), sample.front, s.showReading ? sample.reading : '', sample.accent, sample.lang),
        backEl,
      ),
      exampleEl,
    );
    return { el, hidden };
  }

  function renderZoneOverlay() {
    if (effectiveMotion() === 'bounce' || s.region === 'full') {
      zoneOverlay.hidden = true;
      return;
    }
    const meta = REGION_META[s.region] || REGION_META.full;
    zoneOverlay.hidden = false;
    zoneOverlay.style.top = meta.top;
    zoneOverlay.style.height = meta.height;
    zoneOverlay.textContent = meta.label;
  }

  function renderPreviewSummary() {
    if (effectiveMotion() === 'bounce') {
      previewSummary.textContent = L(`弹来弹去 · ${s.speed} 像素/秒 · 碰边换词`, `Bounce · ${s.speed} px/s · changes on edge`);
      return;
    }
    const parts = [L(`约 ${s.intervalSec} 秒/条`, `1 / ${s.intervalSec}s`)];
    if (s.oneAtATime) parts.push(L('一次一条', 'One at a time'));
    const areaLabel = REGION_META[s.region]?.label ?? L('全屏', 'Full screen');
    parts.push(areaLabel);
    if (s.speakOnAppear) parts.push(L('自动朗读', 'Auto speech'));
    previewSummary.textContent = parts.join(' · ');
  }

  function renderPreview() {
    stopPreviewAnims();
    renderZoneOverlay();
    renderPreviewSummary();
    if (previewCollapsed) return;
    clear(stage);
    stage.style.setProperty('--dm-size', `${s.fontSize}px`);
    stage.style.setProperty('--dm-opacity', String(s.opacity));
    const width = stage.clientWidth;
    if (!width) return;

    if (effectiveMotion() === 'bounce') {
      const stageHeight = Math.min(200, Math.max(126, Math.round(s.fontSize * 3.6 + (s.showExample ? 44 : 18))));
      stage.style.height = `${stageHeight}px`;
      let idx = 0;
      // 比预览框还宽的样例整条缩小：放不下的话两边同时算「碰边」，会每一帧换一次词
      const fit = (el) => {
        const ratio = (stage.clientWidth - 24) / el.offsetWidth;
        if (ratio < 1) el.style.setProperty('--dm-size', `${s.fontSize * ratio}px`);
      };
      let node = buildSampleNode(PREVIEW_SAMPLES[idx], idx).el;
      stage.append(node);
      fit(node);
      let swappedAt = performance.now();
      let x = Math.max(12, Math.min(width - node.offsetWidth - 12, width * 0.24));
      let y = Math.max(10, Math.min(stageHeight - node.offsetHeight - 10, stageHeight * 0.3));
      let vx = s.speed * 0.78;
      let vy = s.speed * 0.48;
      let last = performance.now();
      node.style.transform = `translate3d(${x}px, ${y}px, 0)`;

      const step = (now) => {
        const dt = Math.min(0.05, (now - last) / 1000);
        last = now;
        if (!previewPaused) {
          const maxX = Math.max(4, stage.clientWidth - node.offsetWidth - 4);
          const maxY = Math.max(4, stageHeight - node.offsetHeight - 4);
          x += vx * dt;
          y += vy * dt;
          let hit = false;
          if (x <= 4) {
            x = 4;
            vx = Math.abs(vx);
            hit = true;
          } else if (x >= maxX) {
            x = maxX;
            vx = -Math.abs(vx);
            hit = true;
          }
          if (y <= 4) {
            y = 4;
            vy = Math.abs(vy);
            hit = true;
          } else if (y >= maxY) {
            y = maxY;
            vy = -Math.abs(vy);
            hit = true;
          }
          if (hit && now - swappedAt >= 1500) {
            swappedAt = now;
            idx = (idx + 1) % PREVIEW_SAMPLES.length;
            const nextNode = buildSampleNode(PREVIEW_SAMPLES[idx], idx).el;
            node.replaceWith(nextNode);
            node = nextNode;
            fit(node);
            x = Math.min(x, Math.max(4, stage.clientWidth - node.offsetWidth - 4));
            y = Math.min(y, Math.max(4, stageHeight - node.offsetHeight - 4));
          }
          node.style.transform = `translate3d(${x}px, ${y}px, 0)`;
        }
        bounceRaf = requestAnimationFrame(step);
      };
      bounceRaf = requestAnimationFrame(step);
      return;
    }

    const gap = Math.round(s.fontSize * 0.42);
    let top = 12;

    PREVIEW_SAMPLES.forEach((sample, i) => {
      const { el, hidden } = buildSampleNode(sample, i);
      stage.append(el);
      const w = el.offsetWidth;
      el.style.top = `${top}px`;
      top += el.offsetHeight + gap;
      const duration = ((width + w) / s.speed) * 1000;
      // 负的 delay：一打开就已经飘到半路，预览区不会是空的
      const timing = { duration, iterations: Infinity, delay: -duration * sample.phase };
      const moveAnim = el.animate([{ transform: `translateX(${width}px)` }, { transform: `translateX(${-w}px)` }], timing);
      if (previewPaused) moveAnim.pause();
      previewAnims.push(moveAnim);
      if (s.content === 'reveal') {
        for (const part of hidden) {
          const revAnim = part.animate(
            [
              { opacity: 0, offset: 0 },
              { opacity: 0, offset: 0.34 },
              { opacity: 1, offset: 0.42 },
              { opacity: 1, offset: 1 },
            ],
            timing,
          );
          if (previewPaused) revAnim.pause();
          previewAnims.push(revAnim);
        }
      }
    });
    stage.style.height = `${Math.min(220, Math.max(108, top - gap + 12))}px`;
  }

  // ───────── 控件 ─────────

  const nearestIntervalIndex = (sec) =>
    INTERVALS.reduce((best, value, i) => (Math.abs(value - sec) < Math.abs(INTERVALS[best] - sec) ? i : best), 0);

  const controls = {
    style: segmented(
      [
        { value: 'pill', label: L('胶囊', 'Pill') },
        { value: 'outline', label: L('描边文字', 'Outline') },
      ],
      s.style,
      (style) => change({ style }),
    ),
    fontSize: slider({
      min: 14,
      max: 56,
      value: s.fontSize,
      defaultValue: DEFAULT_SETTINGS.fontSize,
      label: L('字号', 'Font size'),
      format: (v) => `${v} px`,
      onInput: (fontSize) => change({ fontSize }),
    }),
    opacity: slider({
      min: 20,
      max: 100,
      step: 5,
      value: Math.round(s.opacity * 100),
      defaultValue: Math.round(DEFAULT_SETTINGS.opacity * 100),
      label: L('不透明度', 'Opacity'),
      format: (v) => `${v}%`,
      onInput: (v) => change({ opacity: v / 100 }),
    }),
    colorMode: segmented(
      [
        { value: 'deck', label: L('跟随词库', 'Deck color') },
        { value: 'white', label: L('白色', 'White') },
        { value: 'random', label: L('彩色随机', 'Random colors') },
      ],
      s.colorMode,
      (colorMode) => change({ colorMode }),
    ),
    content: select(
      [
        { value: 'both', label: L('正面 + 背面', 'Front + back') },
        { value: 'reveal', label: L('先正面，稍后揭晓背面', 'Front first, back revealed later') },
        { value: 'front', label: L('只显示正面', 'Front only') },
      ],
      s.content,
      (content) => change({ content }),
      L('显示内容', 'Content'),
    ),
    maxChars: slider({
      min: 10,
      max: 150,
      step: 5,
      value: s.maxChars,
      defaultValue: DEFAULT_SETTINGS.maxChars,
      label: L('背面最多显示', 'Max back length'),
      format: (v) => L(`${v} 字`, `${v} chars`),
      onInput: (maxChars) => change({ maxChars }),
    }),
    intervalSec: slider({
      min: 0,
      max: INTERVALS.length - 1,
      value: nearestIntervalIndex(s.intervalSec),
      defaultValue: nearestIntervalIndex(DEFAULT_SETTINGS.intervalSec),
      label: L('出现频率', 'Frequency'),
      format: (i) => L(`约 ${INTERVALS[i]} 秒一条`, `About 1 every ${INTERVALS[i]} s`),
      onInput: (i) => change({ intervalSec: INTERVALS[i] }),
    }),
    motion: segmented(
      [
        { value: 'scroll', label: L('横着飘', 'Scroll') },
        { value: 'bounce', label: L('弹来弹去', 'Bounce') },
      ],
      s.motion,
      (motion) => change({ motion }),
    ),
    oneAtATime: toggle(s.oneAtATime, (oneAtATime) => change({ oneAtATime }), L('飘完一条再飘下一条', 'One at a time')),
    waitForSpeech: toggle(s.waitForSpeech, (waitForSpeech) => change({ waitForSpeech }), L('读完一条再飘下一条', 'Wait for speech to finish')),
    speed: slider({
      min: 20,
      max: 250,
      step: 5,
      value: s.speed,
      defaultValue: DEFAULT_SETTINGS.speed,
      label: L('滚动速度', 'Scroll speed'),
      format: (v) => L(`${v} 像素/秒`, `${v} px/s`),
      onInput: (speed) => change({ speed }),
    }),
    region: segmented(
      [
        { value: 'top-quarter', label: L('顶部 ¼', 'Top ¼') },
        { value: 'top-half', label: L('上半屏', 'Top half') },
        { value: 'full', label: L('全屏', 'Full screen') },
        { value: 'bottom-half', label: L('下半屏', 'Bottom half') },
        { value: 'bottom-quarter', label: L('底部 ¼', 'Bottom ¼') },
      ],
      s.region,
      (region) => change({ region }),
    ),
    displays: segmented(
      [
        { value: 'all', label: L('所有显示器', 'All displays') },
        { value: 'primary', label: L('仅主显示器', 'Main display only') },
      ],
      s.displays,
      (displays) => change({ displays }),
    ),
    target: segmented(
      [
        { value: 'screen', label: L('屏幕', 'Screen') },
        { value: 'touchbar', label: 'Touch Bar' },
        { value: 'both', label: L('都显示', 'Both') },
      ],
      s.target,
      (target) => change({ target }),
    ),
    mode: segmented(
      [
        { value: 'familiarize', label: L('脸熟轮换', 'Rotation') },
        { value: 'random', label: L('纯随机', 'Random') },
      ],
      s.mode,
      (mode) => change({ mode }),
    ),
    poolSize: slider({
      min: 5,
      max: 100,
      value: s.poolSize,
      defaultValue: DEFAULT_SETTINGS.poolSize,
      label: L('轮换池大小', 'Rotation size'),
      format: (v) => L(`${v} 条`, `${v} ${plural(v, 'card')}`),
      onInput: (poolSize) => change({ poolSize }),
    }),
    revive: toggle(s.revive, (revive) => change({ revive }), L('眼熟之后会返生', 'Familiar cards come back')),
    hover: toggle(s.hover, (hover) => change({ hover }), L('悬停暂停', 'Pause on hover')),
    selectButton: toggle(s.selectButton, (selectButton) => change({ selectButton }), L('选中文字后冒出小按钮', 'Show a button after selecting text')),
    idlePauseMin: select(
      [
        { value: 0, label: L('不暂停', 'Never') },
        { value: 5, label: L('5 分钟', '5 minutes') },
        { value: 10, label: L('10 分钟', '10 minutes') },
        { value: 20, label: L('20 分钟', '20 minutes') },
        { value: 30, label: L('30 分钟', '30 minutes') },
        { value: 60, label: L('1 小时', '1 hour') },
      ],
      s.idlePauseMin,
      (v) => change({ idlePauseMin: Number(v) }),
      L('离开电脑自动暂停', 'Pause when away'),
    ),
    uiLanguage: select(
      [
        { value: 'zh', label: '简体中文' },
        { value: 'en', label: 'English' },
      ],
      s.uiLanguage,
      (uiLanguage) => change({ uiLanguage }),
      '界面语言 · Language',
    ),
    launchAtLogin: toggle(s.launchAtLogin, (launchAtLogin) => change({ launchAtLogin }), L('开机自动启动', 'Open at login')),
    hideFromCapture: toggle(s.hideFromCapture, (hideFromCapture) => change({ hideFromCapture }), L('截图和共享屏幕时隐藏', 'Hide in screenshots and screen sharing')),
    showReading: toggle(s.showReading, (showReading) => change({ showReading }), L('显示读音', 'Show reading')),
    showExample: toggle(s.showExample, (showExample) => change({ showExample }), L('显示例句', 'Show example')),
    voiceEngine: segmented(
      [
        { value: 'system', label: L('系统语音', 'System voice') },
        { value: 'online', label: L('在线语音', 'Online voice') },
      ],
      s.voiceEngine,
      (voiceEngine) => change({ voiceEngine }),
    ),
    speakOnAppear: toggle(s.speakOnAppear, (speakOnAppear) => change({ speakOnAppear }), L('出现时自动朗读', 'Read aloud on appear')),
    speakCue: toggle(s.speakCue, (speakCue) => change({ speakCue }), L('读之前先提示一句', 'Say a cue first')),
    quietWhenAudio: toggle(s.quietWhenAudio, (quietWhenAudio) => change({ quietWhenAudio }), L('别的应用在放声音时不自动朗读', 'No auto read-aloud while other apps play sound')),
    quietWhenMic: toggle(s.quietWhenMic, (quietWhenMic) => change({ quietWhenMic }), L('麦克风在用时不朗读', 'No read-aloud while the microphone is in use')),
    speakOnHover: toggle(s.speakOnHover, (speakOnHover) => change({ speakOnHover }), L('鼠标悬停时朗读', 'Read aloud on hover')),
    speakBack: toggle(s.speakBack, (speakBack) => change({ speakBack }), L('连释义一起读', 'Read the meaning too')),
    speakExample: toggle(s.speakExample, (speakExample) => change({ speakExample }), L('连例句一起读', 'Read the example too')),
    speakExampleTranslation: toggle(
      s.speakExampleTranslation,
      (speakExampleTranslation) => change({ speakExampleTranslation }),
      L('连例句翻译一起读', 'Read the example translation too'),
    ),
    speakRepeat: toggle(s.speakRepeat, (speakRepeat) => change({ speakRepeat }), L('读完再把单词读几遍', 'Repeat the word at the end')),
    speakRepeatTimes: slider({
      min: 1,
      max: 5,
      value: s.speakRepeatTimes,
      defaultValue: DEFAULT_SETTINGS.speakRepeatTimes,
      label: L('再读几遍', 'Repeat count'),
      format: (v) => L(`${v} 遍`, `${v}×`),
      onInput: (speakRepeatTimes) => change({ speakRepeatTimes }),
    }),
    speakRate: slider({
      min: 50,
      max: 150,
      step: 5,
      value: Math.round(s.speakRate * 100),
      defaultValue: Math.round(DEFAULT_SETTINGS.speakRate * 100),
      label: L('语速', 'Speech rate'),
      format: (v) => (v === 100 ? L('正常', 'Normal') : `${v}%`),
      onInput: (v) => change({ speakRate: v / 100 }),
    }),
    speakVolume: slider({
      min: 0,
      max: 100,
      step: 5,
      value: Math.round(s.speakVolume * 100),
      defaultValue: Math.round(DEFAULT_SETTINGS.speakVolume * 100),
      label: L('朗读音量', 'Read-aloud volume'),
      format: (v) => `${v}%`,
      onInput: (v) => change({ speakVolume: v / 100 }),
    }),
  };
  controls.launchAtLogin.disabled = !env.packaged;
  // 没有在线语音的版本：只剩系统语音，不用选（保留在 DOM 里隐藏）
  controls.voiceEngine.hidden = !env.onlineVoice;

  // 迷你屏幕区域示意：直观看到弹幕出现在屏幕的哪一块
  const miniZoneFill = h('span', { class: 'mini-screen-fill' });
  const miniScreen = h('div', { class: 'mini-screen', 'aria-hidden': 'true' }, miniZoneFill);
  const regionControlWrap = h('div', { class: 'region-control-wrap' }, miniScreen, controls.region);

  // 界面语言改了要重启才生效：改过之后显示提示和「重新启动」按钮
  const langHint = h('span', { class: 'set-warn', hidden: true }, L('重启 While Reader 后生效', 'Takes effect after restarting While Reader'));
  const langRestart = button(L('重新启动', 'Restart'), {
    iconName: 'reset',
    onClick: async () => {
      clearTimeout(sendTimer);
      sendTimer = 0;
      const patch = pending;
      pending = {};
      try {
        if (Object.keys(patch).length) await ctx.call('updateSettings', patch);
        await ctx.call('restart', 'settings');
      } catch {
        // ctx.call 已经提示过了
      }
    },
  });
  langRestart.hidden = true;
  function renderLangHint() {
    const changed = s.uiLanguage !== (IS_EN ? 'en' : 'zh');
    langHint.hidden = !changed;
    langRestart.hidden = !changed;
  }

  // 开关开着，但系统里并没有登记上（没签名的应用有时会被系统拒绝）
  const loginWarn = h(
    'div',
    { class: 'set-warn', hidden: true },
    L(
      '系统没有接受这项设置。可以到「系统设置 → 通用 → 登录项」里手动添加 While Reader。',
      'macOS did not accept this setting. You can add While Reader manually in System Settings → General → Login Items.',
    ),
  );
  function renderLoginWarn() {
    loginWarn.hidden = !(env.packaged && s.launchAtLogin && state.loginItem === false);
  }

  // 「显示位置」只在带 Touch Bar 的 Mac 上才有
  function targetRow() {
    if (env.touchBar === 'ok' || env.touchBar === 'failed') {
      const failed = h(
        'div',
        { class: 'set-warn', hidden: env.touchBar !== 'failed' },
        L('Touch Bar 这次没能启动，弹幕先显示在屏幕上。重启应用后会再试。', 'The Touch Bar could not start this time, so floating words show on the screen. It will try again after you restart the app.'),
      );
      return settingRow({
        title: L('显示位置', 'Display'),
        desc: L('选择弹幕在屏幕、Touch Bar 或两边同时出现。', 'Choose whether floating words appear on screen, the Touch Bar, or both.'),
        detail: L(
          'Touch Bar 上一次飘一条，经过的时候会暂时盖住当前应用在 Touch Bar 上的按钮，飘完就还回去；右边的亮度、音量不受影响。想马上收起来，点 Touch Bar 最左边的 ×。',
          'On the Touch Bar, one floating word passes at a time. It temporarily covers the current app’s Touch Bar buttons and gives them back when it is done. Brightness and volume on the right are not affected. To dismiss it right away, tap the × at the far left of the Touch Bar.',
        ),
        extra: failed,
        control: controls.target,
        keys: ['target'],
        keywords: 'touchbar touch bar display screen 位置',
        onReset: () => resetKeys(['target'], L('显示位置', 'Display')),
      });
    }
    if (env.touchBar === 'esc') {
      return settingRow({
        title: L('显示位置', 'Display'),
        desc: L('这台 Mac 的 Esc 键在 Touch Bar 上，为避免遮挡未开放 Touch Bar 显示。', 'Esc is on the Touch Bar on this Mac, so Touch Bar display is unavailable.'),
        control: h('span', { class: 'muted' }, L('屏幕', 'Screen')),
        keywords: 'touchbar display',
      });
    }
    if (env.touchBar === 'missing') {
      return settingRow({
        title: L('显示位置', 'Display'),
        desc: L('没找到 Touch Bar 小助手程序。开发环境下运行 npm run build:native 编译一下。', 'The Touch Bar helper was not found. In development, run npm run build:native to build it.'),
        control: h('span', { class: 'muted' }, L('屏幕', 'Screen')),
        keywords: 'touchbar display',
      });
    }
    return null;
  }

  // 弹来弹去只在整块屏幕里弹：「显示区域」显示成全屏、点不了；换回横着飘再恢复原来选的
  function renderRegion(motion) {
    const bounce = motion === 'bounce';
    controls.region.set(bounce ? 'full' : s.region);
    for (const btn of controls.region.querySelectorAll('button')) btn.disabled = bounce;
    controls.region.title = bounce ? L('弹来弹去时总是全屏', 'Bounce always uses the whole screen') : '';
    const meta = REGION_META[bounce ? 'full' : s.region] || REGION_META.full;
    miniZoneFill.style.top = meta.top;
    miniZoneFill.style.height = meta.height;
    miniScreen.classList.toggle('is-bounce', bounce);
  }

  const speedHint = h('span');
  function renderSpeedHint() {
    const sec = Math.round(window.screen.width / s.speed);
    speedHint.textContent = L(`一条弹幕横穿这块屏幕大约 ${sec} 秒。`, `A floating word takes about ${sec} s to cross this screen.`);
  }
  const modeHint = h('span', null, MODE_HINTS[s.mode]);

  const pace = h('div', { class: 'set-note' });
  function renderPace() {
    const familiarize = s.mode === 'familiarize';
    if (!familiarize) {
      pace.textContent = L(
        '纯随机模式下不使用轮换池：所有未眼熟的内容机会均等。眼熟不眼熟一样由你自己标。',
        'Random mode does not use the rotation: every card that is not familiar yet has an equal chance. You still decide what is familiar.',
      );
      return;
    }
    const minutes = (s.poolSize * s.intervalSec) / 60;
    const time =
      minutes >= 90
        ? L(`${(minutes / 60).toFixed(1)} 小时`, `${(minutes / 60).toFixed(1)} hours`)
        : L(`${Math.max(1, Math.round(minutes))} 分钟`, `${Math.max(1, Math.round(minutes))} min`);
    pace.textContent = L(
      `按现在的设置，轮换池里的 ${s.poolSize} 条大约每 ${time}各出现一次。悬停点「已眼熟」或按快捷键标完后，会换新词进来。`,
      `With current settings, each of the ${s.poolSize} cards in the rotation appears about once every ${time}. Hover or press the shortcut to mark familiar and bring in new cards.`,
    );
  }

  // 朗读：语音来源说明、试听，以及「系统里没有这种语言的语音」提示
  const VOICE_HINTS = {
    system:
      env.platform === 'darwin'
        ? L('使用系统自带语音，完全离线。', 'Uses built-in system voices and works offline.')
        : L('使用系统自带语音，完全离线。', 'Uses built-in system voices and works offline.'),
    online: L('使用在线语音，更自然，播过的会缓存在本机。', 'Uses online speech for a more natural sound; played audio is cached locally.'),
  };
  const VOICE_DETAILS = {
    system:
      env.platform === 'darwin'
        ? L(
            '觉得音色不够自然，可以到「系统设置 → 辅助功能 → 朗读内容 → 系统语音 → 管理语音」里下载带「优化音质」「高音质」的语音，应用会自动优先用它们。',
            'If voices sound robotic, download Enhanced or Premium voices in System Settings → Accessibility → Spoken Content → System Voice → Manage Voices. The app prefers them automatically.',
          )
        : null,
    online: L(
      '用的是 Google 翻译的朗读接口：要读的单词和例句会发到 Google 服务器；读过的存在本机，下次不用再联网；连不上时自动换回系统语音。',
      'Uses Google Translate speech: words and examples are sent to Google’s servers and cached locally for offline playback next time. Falls back to system voice when offline.',
    ),
  };

  const voiceEngine = () => (env.onlineVoice ? s.voiceEngine : 'system');
  const voiceHint = h('span', null, VOICE_HINTS[voiceEngine()] ?? VOICE_HINTS.system);
  const voiceDetailText = h('span', null, VOICE_DETAILS[voiceEngine()] ?? '');
  const voices = createVoiceList();
  const voiceNote = h('div', { class: 'set-note set-note-warn', hidden: true });
  async function renderVoiceNote() {
    await voices.ready;
    const langs = [...new Set(state.decks.filter((d) => d.enabled && d.counts.total > 0).map((d) => d.speechLang))].filter(Boolean);
    const missing = langs.filter((lang) => !voices.pick(lang)).map((lang) => L(`「${speechLangLabel(lang)}」`, `“${speechLangLabel(lang)}”`));
    const where =
      env.platform === 'darwin'
        ? L('系统设置 → 辅助功能 → 朗读内容 → 系统语音 → 管理语音', 'System Settings → Accessibility → Spoken Content → System Voice → Manage Voices')
        : L('设置 → 时间和语言 → 语音 → 添加语音', 'Settings → Time & language → Speech → Add voices');
    const consequence =
      voiceEngine() === 'online'
        ? L('连不上网的时候这些内容读不出来', 'these cannot be read aloud when you are offline')
        : L('这些内容读不出来', 'these cannot be read aloud');
    voiceNote.hidden = missing.length === 0;
    voiceNote.textContent = missing.length
      ? L(
          `系统里没有${missing.join('、')}的语音，${consequence}。可以到「${where}」里下载。`,
          `No system voice for ${missing.join(', ')}: ${consequence}. You can download one in ${where}.`,
        )
      : '';
  }

  // 提示语：一行一句，在弹窗里改
  const cueSummary = h('span');
  function renderCueSummary() {
    const lines = cueLines(s.cueText);
    const examples = lines.slice(0, 2).map((line) => line.replace(/[。！？!?.，,]+$/, ''));
    cueSummary.textContent = L(
      `先随机说一句「${examples.join('」「')}」等提醒回想（共 ${lines.length} 句）。`,
      `Says a random phrase like “${examples.join('” “')}” first (${lines.length} ${plural(lines.length, 'phrase')}).`,
    );
  }
  function editCues() {
    const input = h('textarea', {
      class: 'input cue-input',
      rows: 10,
      maxLength: 2000,
      spellcheck: false,
      placeholder: defaultCues().join('\n'),
      value: cueLines(s.cueText).join('\n'),
    });
    const modal = openModal({
      title: L('提示语', 'Cues'),
      width: 440,
      body: h(
        'div',
        { class: 'form' },
        h(
          'div',
          { class: 'set-desc' },
          L(
            '一行一句。弹幕刚出现时从里面随机挑一句来说（不会连着两次说同一句），然后等单词完全露出来再读单词。',
            'One phrase per line. When a floating word appears, one of them is picked at random and spoken (never the same one twice in a row), then the word is read once it is fully revealed.',
          ),
        ),
        input,
      ),
      footer: [
        button(L('恢复默认', 'Restore defaults'), {
          onClick: () => {
            input.value = defaultCues().join('\n');
            input.focus();
          },
        }),
        h('div', { class: 'spacer' }),
        button(L('取消', 'Cancel'), { onClick: () => modal.close() }),
        button(L('保存', 'Save'), {
          kind: 'primary',
          onClick: () => {
            const lines = input.value.split('\n').map((line) => line.trim()).filter(Boolean);
            const text = lines.join('\n');
            // 原样保存默认提示语（英文界面显示的是英文版）不算改过
            change({ cueText: !lines.length || text === defaultCues().join('\n') ? DEFAULT_SETTINGS.cueText : text });
            modal.close();
          },
        }),
      ],
    });
  }

  // 「别的应用在放声音时不自动朗读」「麦克风在用时不朗读」实时状态条
  function quietStatus({ className, enabled, apps, ignoreKey, lead, tail, idle }) {
    const el = h('div', { class: `set-note audio-status ${className}` });
    const link = (label, onClick) => h('button', { class: 'link-btn', type: 'button', onClick }, label);
    const setIgnore = (names) => {
      change({ [ignoreKey]: names.join('\n') });
      render();
    };
    function render() {
      clear(el);
      const audio = state.audio;
      el.hidden = true;
      if (!enabled() || !audio?.available) return;
      const skip = ignoredAudioApps(s[ignoreKey]);
      const now = apps(audio).filter((name) => !skip.includes(name));
      if (now.length) {
        el.append(lead);
        now.forEach((name, i) => {
          if (i) el.append(L('、', ', '));
          el.append(
            h('strong', null, name),
            audio.mode === 'device' ? '' : h('span', null, L('（', ' ('), link(L('不算它', 'ignore'), () => setIgnore([...skip, name])), L('）', ')')),
          );
        });
        el.append(tail);
      } else if (audio.active) {
        el.append(idle);
      }
      if (skip.length) {
        el.append(
          h(
            'div',
            null,
            L('不算在内：', 'Ignored: '),
            ...skip.flatMap((name, i) => [
              i ? L('、', ', ') : '',
              name,
              L('（', ' ('),
              link(L('恢复', 'restore'), () => setIgnore(skip.filter((n) => n !== name))),
              L('）', ')'),
            ]),
          ),
        );
      }
      el.hidden = !el.hasChildNodes();
    }
    return { el, render };
  }
  const audioStatus = quietStatus({
    className: 'sound-status',
    enabled: () => s.quietWhenAudio,
    apps: (audio) => audio.playing ?? [],
    ignoreKey: 'audioIgnore',
    lead: L('现在在放声音：', 'Playing sound now: '),
    tail: L('。自动朗读先停着，安静了再接着读。', '. Automatic read-aloud is on hold and resumes when it is quiet.'),
    idle: L('现在没有别的应用在放声音。', 'No other app is playing sound right now.'),
  });
  const micStatus = quietStatus({
    className: 'mic-status',
    enabled: () => s.quietWhenMic,
    apps: (audio) => audio.mic?.listening ?? [],
    ignoreKey: 'micIgnore',
    lead: L('现在在用麦克风：', 'Using the microphone now: '),
    tail: L('。朗读先停着，麦克风关了再接着读。', '. Read-aloud is on hold and resumes when the microphone is off.'),
    idle: L('现在没有应用在用麦克风。', 'No app is using the microphone right now.'),
  });
  function renderAudioStatus() {
    audioStatus.render();
    micStatus.render();
  }

  async function speakSample() {
    const result = await ctx.call('speakSample');
    if (result.ok) {
      if (voiceEngine() === 'online' && result.engine === 'system')
        toast(L('在线语音这会儿连不上，这一句是用系统语音读的。', 'Online voice is unavailable right now, so this one was read with the system voice.'));
      return;
    }
    const reasons = {
      empty: L('没有可读的内容：先启用或导入一个词库。', 'Nothing to read. Enable or import a deck first.'),
      novoice: L(
        `系统里没有「${speechLangLabel(result.lang)}」的语音，读不了「${result.front}」。`,
        `There is no system voice for “${speechLangLabel(result.lang)}”, so “${result.front}” cannot be read.`,
      ),
    };
    toast(reasons[result.reason] || L('现在读不了，稍后再试。', 'Cannot read aloud right now. Try again later.'));
  }

  // 快捷键录制
  const recorderFor = (key, okKey) =>
    shortcutRecorder({
      api: ctx.api,
      platform: env.platform,
      get: () => s[key],
      ok: () => state[okKey] !== false,
      onChange: (accelerator) => change({ [key]: accelerator }),
    });
  const toggleShortcut = recorderFor('shortcutToggle', 'shortcutOk');
  const familiarShortcut = recorderFor('shortcutFamiliar', 'shortcutFamiliarOk');
  const lookupShortcut = recorderFor('shortcutLookup', 'shortcutLookupOk');
  function renderRecorder() {
    toggleShortcut.render();
    familiarShortcut.render();
    lookupShortcut.render();
  }
  function stopRecording() {
    toggleShortcut.stop();
    familiarShortcut.stop();
    lookupShortcut.stop();
  }

  // ───────── 设置行与分组 ─────────

  const subhead = (label) => h('div', { class: 'set-subhead' }, label);

  // 外观行
  const maxCharsRow = settingRow({
    title: L('背面最多显示', 'Max back length'),
    desc: L('超出后截断，悬停弹幕可看全文。', 'Longer backs are truncated; hover to see full text.'),
    control: controls.maxChars,
    keys: ['maxChars'],
    keywords: 'truncate length chars 长度 截断 释义',
    nested: true,
    onReset: () => resetKeys(['maxChars'], L('背面最多显示', 'Max back length')),
  });

  const appearanceSec = settingSection({
    id: 'appearance',
    title: L('外观', 'Appearance'),
    keys: SECTION_KEYS.appearance,
    onResetSection: () => resetKeys(SECTION_KEYS.appearance, L('外观', 'Appearance')),
    rows: [
      settingRow({
        title: L('样式', 'Style'),
        desc: L('胶囊在任何背景上都清晰；描边文字遮挡最少。', 'Pill stays readable on any background. Outline covers the least.'),
        control: controls.style,
        keys: ['style'],
        keywords: 'pill outline style 外观 样式 胶囊 描边',
        onReset: () => resetKeys(['style'], L('样式', 'Style')),
      }),
      settingRow({
        title: L('字号', 'Font size'),
        control: controls.fontSize,
        keys: ['fontSize'],
        keywords: 'font size text 字体 大小',
        onReset: () => resetKeys(['fontSize'], L('字号', 'Font size')),
      }),
      settingRow({
        title: L('不透明度', 'Opacity'),
        control: controls.opacity,
        keys: ['opacity'],
        keywords: 'opacity alpha transparent 透明',
        onReset: () => resetKeys(['opacity'], L('不透明度', 'Opacity')),
      }),
      settingRow({
        title: L('颜色', 'Color'),
        control: controls.colorMode,
        keys: ['colorMode'],
        keywords: 'color deck white random 配色 彩色',
        onReset: () => resetKeys(['colorMode'], L('颜色', 'Color')),
      }),
      settingRow({
        title: L('显示内容', 'Content'),
        desc: L('选「稍后揭晓」会先只露正面，留几秒回想再显示背面。', '“Revealed later” shows the front first so you can recall the back.'),
        control: controls.content,
        keys: ['content'],
        keywords: 'front back reveal recall 正面 背面 揭晓 回想',
        onReset: () => resetKeys(['content'], L('显示内容', 'Content')),
      }),
      maxCharsRow,
      settingRow({
        title: L('显示读音', 'Show reading'),
        desc: L('在单词后显示假名、音标或拼音（卡片有读音时生效）。', 'Shows kana, pronunciation, or pinyin after the word when present.'),
        control: controls.showReading,
        keys: ['showReading'],
        keywords: 'reading kana pinyin pronunciation 假名 音标 拼音',
        onReset: () => resetKeys(['showReading'], L('显示读音', 'Show reading')),
      }),
      settingRow({
        title: L('显示例句', 'Show example'),
        desc: L('有例句的卡片在弹幕下方多显示一行。', 'Shows the card example on a second line when present.'),
        control: controls.showExample,
        keys: ['showExample'],
        keywords: 'example sentence 例句 句子',
        onReset: () => resetKeys(['showExample'], L('显示例句', 'Show example')),
      }),
    ],
  });

  // 节奏行
  const intervalRow = settingRow({
    title: L('出现频率', 'Frequency'),
    control: controls.intervalSec,
    keys: ['intervalSec'],
    keywords: 'frequency interval seconds 频率 间隔 密度',
    onReset: () => resetKeys(['intervalSec'], L('出现频率', 'Frequency')),
  });
  const oneAtATimeRow = settingRow({
    title: L('飘完一条再飘下一条', 'One at a time'),
    desc: L('屏幕上一次只保留一条；此时「出现频率」代表两条间的最短间隔。', 'Only one floating word on screen at once; Frequency becomes the minimum gap.'),
    control: controls.oneAtATime,
    keys: ['oneAtATime'],
    keywords: 'one at a time single queue 单条 排队',
    onReset: () => resetKeys(['oneAtATime'], L('飘完一条再飘下一条', 'One at a time')),
  });
  const waitForSpeechRow = settingRow({
    title: L('读完一条再飘下一条', 'Wait for speech to finish'),
    desc: L('上一条读完再出下一条，确保每条都听得到。', 'Waits until the current card finishes speaking before showing the next.'),
    control: controls.waitForSpeech,
    keys: ['waitForSpeech'],
    keywords: 'wait speech audio queue 朗读 排队',
    onReset: () => resetKeys(['waitForSpeech'], L('读完一条再飘下一条', 'Wait for speech to finish')),
  });
  const regionRow = settingRow({
    title: L('显示区域', 'Area'),
    desc: L('限制弹幕只出现在屏幕的选定带状区域。', 'Limits floating words to this part of the screen.'),
    control: regionControlWrap,
    keys: ['region'],
    keywords: 'area region top bottom full screen 区域 屏幕 位置',
    onReset: () => resetKeys(['region'], L('显示区域', 'Area')),
  });

  const motionRow = settingRow({
    title: L('飘法', 'Motion'),
    desc: L('「横着飘」从右往左；「弹来弹去」像 DVD 屏保，碰边换词。', 'Scroll drifts right-to-left; Bounce moves diagonally and changes word on each edge.'),
    detail: L(
      '选择「弹来弹去」时，屏幕上始终只有一条且固定全屏，因此「显示区域」「出现频率」「飘完一条再飘下一条」不生效，换词快慢由「滚动速度」决定。',
      'In Bounce mode, a single card bounces across the full screen, so Area, Frequency, and One at a time do not apply; Scroll speed controls how fast words change.',
    ),
    control: controls.motion,
    keys: ['motion'],
    keywords: 'motion scroll bounce dvd 飘法 弹跳 屏保',
    onReset: () => resetKeys(['motion'], L('飘法', 'Motion')),
  });

  const pacingSec = settingSection({
    id: 'pacing',
    title: L('节奏与位置', 'Pacing & position'),
    keys: SECTION_KEYS.pacing,
    onResetSection: () => resetKeys(SECTION_KEYS.pacing, L('节奏与位置', 'Pacing & position')),
    rows: [
      motionRow,
      intervalRow,
      oneAtATimeRow,
      waitForSpeechRow,
      settingRow({
        title: L('滚动速度', 'Scroll speed'),
        desc: speedHint,
        control: controls.speed,
        keys: ['speed'],
        keywords: 'speed fast slow px 速度 快慢',
        onReset: () => resetKeys(['speed'], L('滚动速度', 'Scroll speed')),
      }),
      targetRow(),
      regionRow,
      settingRow({
        title: L('显示器', 'Displays'),
        control: controls.displays,
        keys: ['displays'],
        keywords: 'monitor display screen multi 多屏 显示器',
        onReset: () => resetKeys(['displays'], L('显示器', 'Displays')),
      }),
    ],
  });

  // 朗读行
  const speakCueRow = settingRow({
    title: L('读之前先提示一句', 'Say a cue first'),
    desc: h('span', null, cueSummary, ' ', h('button', { class: 'link-btn', type: 'button', onClick: editCues }, L('编辑提示语', 'Edit cues'))),
    detail: L(
      '弹幕刚出现时先随机说一句简短提示（不会连着重复），给自己留出回想时间，等单词完全露出来再读答案。只在自动朗读时触发。',
      'Speaks a short random phrase as the word enters (never twice in a row) to prompt recall before reading the word. Only during automatic read-aloud.',
    ),
    control: controls.speakCue,
    keys: ['speakCue', 'cueText'],
    keywords: 'cue prompt hint 提示语 提醒 回想',
    nested: true,
    // 开关改过时只恢复开关，自己写的提示语留着；开关没改、只改过提示语时才恢复提示语
    onReset: () =>
      resetKeys([s.speakCue !== DEFAULT_SETTINGS.speakCue ? 'speakCue' : 'cueText'], L('读之前先提示一句', 'Say a cue first')),
  });

  const speakExampleTransRow = settingRow({
    title: L('连例句翻译一起读', 'Read the example translation too'),
    desc: L('读完例句原文后接着用对应语言读翻译。', 'Reads the translation after the example in its own language.'),
    control: controls.speakExampleTranslation,
    keys: ['speakExampleTranslation'],
    keywords: 'example translation speech 翻译 例句',
    nested: true,
    onReset: () => resetKeys(['speakExampleTranslation'], L('连例句翻译一起读', 'Read the example translation too')),
  });

  const speakRepeatTimesRow = settingRow({
    title: L('再读几遍', 'Repeat count'),
    control: controls.speakRepeatTimes,
    keys: ['speakRepeatTimes'],
    keywords: 'repeat times count 重复 几遍',
    nested: true,
    onReset: () => resetKeys(['speakRepeatTimes'], L('再读几遍', 'Repeat count')),
  });

  const quietAudioRow = state.audio?.available
    ? settingRow({
        title: L('别的应用在放声音时不自动朗读', 'No auto read-aloud while other apps play sound'),
        desc: L('听音乐、看视频时自动暂停朗读，安静后恢复；主动悬停或点喇叭仍会读。', 'Holds auto read-aloud during music or videos; hover and speaker button still work.'),
        detail: L(
          '如果某些聊天软件一直占着扬声器但没出声，可以在下方状态栏点「不算它」将其忽略。',
          'If an app holds the speaker without making sound (such as some chat apps), click ignore in the status line below.',
        ),
        extra: audioStatus.el,
        control: controls.quietWhenAudio,
        keys: ['quietWhenAudio'],
        keywords: 'audio music video quiet mute 声音 音乐 视频 避让',
        onReset: () => resetKeys(['quietWhenAudio'], L('别的应用在放声音时不自动朗读', 'No auto read-aloud while other apps play sound')),
      })
    : null;

  const quietMicRow = state.audio?.available
    ? settingRow({
        title: L('麦克风在用时不朗读', 'No read-aloud while the microphone is in use'),
        desc: L('开会、听写或录音时自动静音，避免被麦克风收录（不录音、无需权限）。', 'Mutes auto and hover speech during meetings or dictation (never records).'),
        detail: L(
          '麦克风启用时正在读的会立刻停下，关掉后自动恢复。手动点小喇叭或「读一条试试」仍照常朗读。',
          'Stops active speech right away while the mic is in use and resumes once it turns off. Clicking the speaker button or Read one still works.',
        ),
        extra: micStatus.el,
        control: controls.quietWhenMic,
        keys: ['quietWhenMic'],
        keywords: 'microphone meeting dictation call 麦克风 开会 听写 录音',
        onReset: () => resetKeys(['quietWhenMic'], L('麦克风在用时不朗读', 'No read-aloud while the microphone is in use')),
      })
    : null;

  // 朗读页未开启任何朗读触发器时的精简提示条
  const speechOffNote = h(
    'div',
    { class: 'set-banner', hidden: true },
    icon('volume', 14),
    h('span', null, L('目前自动朗读和悬停朗读均已关闭。打开任意一项后，下方「朗读内容」和「语速音量」将自动生效。', 'Auto and hover read-aloud are both off. Turn either one on to use the speech options below.')),
  );

  const speechSec = settingSection({
    id: 'speech',
    title: L('朗读', 'Speech'),
    keys: SECTION_KEYS.speech,
    onResetSection: () => resetKeys(SECTION_KEYS.speech, L('朗读', 'Speech')),
    rows: [
      settingRow({
        title: L('出现时自动朗读', 'Read aloud on appear'),
        desc: L('单词完全飘进来后读一遍，先看见再听见。', 'Speaks the word once it fully enters: see first, then hear.'),
        detail: L(
          '上一条还没读完时新出现的这条会跳过，避免堆积；想每条都读到，可开启「节奏与位置 → 读完一条再飘下一条」。',
          'If the previous card is still speaking, the new one is skipped. Turn on “Wait for speech to finish” in Pacing to read every card.',
        ),
        control: controls.speakOnAppear,
        keys: ['speakOnAppear'],
        keywords: 'auto speak tts voice read aloud 自动 朗读 发音 语音',
        onReset: () => resetKeys(['speakOnAppear'], L('出现时自动朗读', 'Read aloud on appear')),
      }),
      speakCueRow,
      settingRow({
        title: L('鼠标悬停时朗读', 'Read aloud on hover'),
        desc: L('鼠标移到弹幕上时朗读该词，与「悬停暂停」互不影响。', 'Reads a card when you hover over it. Independent of Pause on hover.'),
        control: controls.speakOnHover,
        keys: ['speakOnHover'],
        keywords: 'hover speak mouse 悬停 朗读',
        onReset: () => resetKeys(['speakOnHover'], L('鼠标悬停时朗读', 'Read aloud on hover')),
      }),
      speechOffNote,
      subhead(L('朗读内容', 'What to read')),
      settingRow({
        title: L('连释义一起读', 'Read the meaning too'),
        desc: L('读完单词后按释义语言接着读（跳过词性标记，上限见「背面最多显示」）。', 'Reads the meaning in its own language after the word (skips POS labels).'),
        control: controls.speakBack,
        keys: ['speakBack'],
        keywords: 'meaning back speak 释义 背面 朗读',
        onReset: () => resetKeys(['speakBack'], L('连释义一起读', 'Read the meaning too')),
      }),
      settingRow({
        title: L('连例句一起读', 'Read the example too'),
        desc: L('用词库语言朗读例句原文（自动朗读时等例句飘入后再读）。', 'Reads the example sentence in the deck’s language.'),
        control: controls.speakExample,
        keys: ['speakExample'],
        keywords: 'example sentence speak 例句 朗读',
        onReset: () => resetKeys(['speakExample'], L('连例句一起读', 'Read the example too')),
      }),
      speakExampleTransRow,
      settingRow({
        title: L('读完再把单词读几遍', 'Repeat the word at the end'),
        desc: L('释义与例句读完后回头重读单词，加深记忆印象。', 'Repeats the word after meaning and example to reinforce recall.'),
        control: controls.speakRepeat,
        keys: ['speakRepeat'],
        keywords: 'repeat word again 重复 复读',
        onReset: () => resetKeys(['speakRepeat'], L('读完再把单词读几遍', 'Repeat the word at the end')),
      }),
      speakRepeatTimesRow,
      quietAudioRow || quietMicRow ? subhead(L('智能避让', 'Smart quiet')) : null,
      quietAudioRow,
      quietMicRow,
      subhead(L('声音与试听', 'Voice & playback')),
      settingRow({
        title: L('语音', 'Voice'),
        desc: voiceHint,
        detail: voiceDetailText,
        control: controls.voiceEngine,
        keys: env.onlineVoice ? ['voiceEngine'] : [],
        keywords: 'voice engine system online google tts 语音 音色 系统 在线',
        onReset: env.onlineVoice ? () => resetKeys(['voiceEngine'], L('语音', 'Voice')) : undefined,
      }),
      settingRow({
        title: L('语速', 'Speech rate'),
        control: controls.speakRate,
        keys: ['speakRate'],
        keywords: 'rate speed voice 语速 快慢',
        onReset: () => resetKeys(['speakRate'], L('语速', 'Speech rate')),
      }),
      settingRow({
        title: L('音量', 'Volume'),
        desc: L('相对于系统音量。', 'Relative to system volume.'),
        control: controls.speakVolume,
        keys: ['speakVolume'],
        keywords: 'volume loud quiet 音量 大小',
        onReset: () => resetKeys(['speakVolume'], L('音量', 'Volume')),
      }),
      settingRow({
        title: L('试听', 'Try it'),
        desc: L('朗读语言跟随词库，可在词库页右上角调整。', 'Language follows the deck (adjustable at the top right of each deck).'),
        control: button(L('读一条试试', 'Read one'), { iconName: 'volume', onClick: speakSample }),
        keywords: 'test sample try preview 试听 朗读',
      }),
      voiceNote,
    ],
  });

  // 记忆方式
  const poolSizeRow = settingRow({
    title: L('轮换池大小', 'Rotation size'),
    desc: L('同时参与轮换的未眼熟条数，越小单条重复越密。', 'Number of unfamiliar cards rotating together. Smaller means tighter repetition.'),
    control: controls.poolSize,
    keys: ['poolSize'],
    keywords: 'pool rotation size batch 轮换 池 大小 重复',
    nested: true,
    onReset: () => resetKeys(['poolSize'], L('轮换池大小', 'Rotation size')),
  });

  const memorySec = settingSection({
    id: 'memory',
    title: L('记忆方式', 'Memory'),
    keys: SECTION_KEYS.memory,
    onResetSection: () => resetKeys(SECTION_KEYS.memory, L('记忆方式', 'Memory')),
    rows: [
      settingRow({
        title: L('抽词方式', 'Selection'),
        desc: modeHint,
        control: controls.mode,
        keys: ['mode'],
        keywords: 'mode familiarize rotation random 抽词 轮换 随机',
        onReset: () => resetKeys(['mode'], L('抽词方式', 'Selection')),
      }),
      poolSizeRow,
      settingRow({
        title: L('眼熟之后会返生', 'Familiar cards come back'),
        desc: L(`按遗忘曲线在 ${REVIVE_DAYS.slice(0, 6).join('、')} 天后依次返生复习。`, `Returns for review after ${REVIVE_DAYS.slice(0, 6).join(', ')} days (Ebbinghaus curve).`),
        detail: L(
          '标成已眼熟不等于永久记住。到期后卡片会变回未眼熟并优先回到轮换池；还认识就再标一次，间隔越来越久；关闭后已眼熟的将不再出现。',
          'When due, a familiar card returns to the rotation ahead of unseen cards. Mark it familiar again for a longer interval, or let it keep floating. Turn off so familiar cards never return.',
        ),
        control: controls.revive,
        keys: ['revive'],
        keywords: 'ebbinghaus forgetting curve review revive 遗忘曲线 复习 返生',
        onReset: () => resetKeys(['revive'], L('眼熟之后会返生', 'Familiar cards come back')),
      }),
      pace,
    ],
  });

  // 交互与系统
  const systemSec = settingSection({
    id: 'system',
    title: L('交互与系统', 'Interaction & system'),
    keys: SECTION_KEYS.system,
    onResetSection: () => resetKeys(SECTION_KEYS.system, L('交互与系统', 'Interaction & system')),
    rows: [
      settingRow({
        title: '界面语言 · Language',
        desc: h('span', null, langHint),
        control: h('span', { class: 'member-control' }, controls.uiLanguage, langRestart),
        keywords: 'language english chinese 中文 英文 语言 i18n',
      }),
      settingRow({
        title: L('鼠标悬停时暂停', 'Pause on hover'),
        desc: L('移到弹幕上停住并展开全文，可直接标「已眼熟」。', 'Hovering pauses a floating word, expands details, and lets you mark Familiar.'),
        control: controls.hover,
        keys: ['hover'],
        keywords: 'hover pause card expand 悬停 暂停 展开',
        onReset: () => resetKeys(['hover'], L('鼠标悬停时暂停', 'Pause on hover')),
      }),
      settingRow({
        title: L('开关弹幕的快捷键', 'Shortcut to toggle floating words'),
        desc: L('全局生效；点击右侧录制新组合键，Delete 清除。', 'Works in any app. Click to record a shortcut, press Delete to clear.'),
        extra: toggleShortcut.warn,
        control: toggleShortcut.button,
        keys: ['shortcutToggle'],
        keywords: 'shortcut hotkey keybind toggle 快捷键 热键 开关',
        onReset: () => resetKeys(['shortcutToggle'], L('开关弹幕的快捷键', 'Shortcut to toggle floating words')),
      }),
      settingRow({
        title: L('标成已眼熟的快捷键', 'Shortcut to mark as familiar'),
        desc: L('不挪鼠标把刚飘过的标成已眼熟，再按一次撤销。', 'Marks the latest floating word familiar without moving the mouse; press again to undo.'),
        extra: familiarShortcut.warn,
        control: familiarShortcut.button,
        keys: ['shortcutFamiliar'],
        keywords: 'shortcut hotkey familiar undo 快捷键 眼熟 标记',
        onReset: () => resetKeys(['shortcutFamiliar'], L('标成已眼熟的快捷键', 'Shortcut to mark as familiar')),
      }),
      settingRow({
        title: L('离开电脑后自动暂停', 'Pause when away'),
        desc: L('这段时间无键鼠操作时暂停弹幕，避免无人观看空飘。', 'Pauses floating words after this much keyboard and mouse inactivity.'),
        control: controls.idlePauseMin,
        keys: ['idlePauseMin'],
        keywords: 'idle away auto pause sleep 离开 空闲 自动暂停',
        onReset: () => resetKeys(['idlePauseMin'], L('离开电脑后自动暂停', 'Pause when away')),
      }),
      settingRow({
        title: L('开机自动启动', 'Open at login'),
        desc: env.packaged
          ? L('登录后在后台运行，只显示菜单栏图标。', 'Runs in the background after login with only the menu bar icon.')
          : L('打包安装后才能使用（当前是开发模式）。', 'Available after installing the app (development build).'),
        extra: env.packaged ? loginWarn : null,
        control: controls.launchAtLogin,
        keys: env.packaged ? ['launchAtLogin'] : [],
        keywords: 'login startup boot 开机 自启 启动',
        onReset: env.packaged ? () => resetKeys(['launchAtLogin'], L('开机自动启动', 'Open at login')) : undefined,
      }),
      settingRow({
        title: L('截图和共享屏幕时隐藏', 'Hide in screenshots and screen sharing'),
        desc: L('开会共享屏幕时隐藏弹幕，保护隐私。', 'Hides floating words during screen sharing and screenshots.'),
        detail: L('个别第三方录屏软件可能仍会录到。', 'Some third-party screen recorders may still capture them.'),
        control: controls.hideFromCapture,
        keys: ['hideFromCapture'],
        keywords: 'privacy screenshot capture share screen hide 隐私 截图 录屏 共享屏幕',
        onReset: () => resetKeys(['hideFromCapture'], L('截图和共享屏幕时隐藏', 'Hide in screenshots and screen sharing')),
      }),
    ],
  });

  // 划词查词：要「辅助功能」权限。用户去系统设置里打开之后回到这个窗口，再看一眼
  const accessState = h('span', { class: 'muted' });
  const accessButton = button(L('去授权', 'Grant access'), { onClick: () => ctx.call('selectAccess', true) });
  let axTrusted = state.axTrusted === true;
  const renderAccess = () => {
    accessState.textContent = axTrusted ? L('已授权', 'Granted') : L('还没授权', 'Not granted');
    accessButton.hidden = axTrusted;
  };
  const checkAccess = async () => {
    const result = await ctx.call('selectAccess', false);
    axTrusted = result?.trusted === true;
    renderAccess();
  };
  window.addEventListener('focus', checkAccess);
  renderAccess();

  const selectSec = settingSection({
    id: 'select',
    title: L('划词查词', 'Look up selected words'),
    keys: SECTION_KEYS.select,
    onResetSection: () => resetKeys(SECTION_KEYS.select, L('划词查词', 'Look up selected words')),
    rows: [
      settingRow({
        title: L('辅助功能权限', 'Accessibility access'),
        desc: L(
          '在别的应用里读选中的文字要这个权限。点「去授权」，在系统设置里把 While Reader 打开。',
          'Needed to read the text you select in other apps. Click Grant access and turn on While Reader in System Settings.',
        ),
        control: h('span', { class: 'member-control' }, accessState, accessButton),
        keywords: 'accessibility permission 权限 辅助功能 划词 查词',
      }),
      settingRow({
        title: L('选中文字后冒出小按钮', 'Show a button after selecting text'),
        desc: L('用鼠标拖选或双击选中后，旁边出现「查」按钮，点它才查词典。', 'After you drag or double-click to select, a button appears next to it. Click it to look the word up.'),
        control: controls.selectButton,
        keys: ['selectButton'],
        keywords: 'select word button popup 划词 取词 查词 按钮',
        onReset: () => resetKeys(['selectButton'], L('选中文字后冒出小按钮', 'Show a button after selecting text')),
      }),
      settingRow({
        title: L('查选中内容的快捷键', 'Shortcut to look up the selection'),
        desc: L('在任何应用里选中后按它，直接出释义。收藏的词进「生词本」。', 'Select text in any app and press it. Starred words go to the “My words” deck.'),
        extra: lookupShortcut.warn,
        control: lookupShortcut.button,
        keys: ['shortcutLookup'],
        keywords: 'shortcut hotkey look up dictionary 快捷键 查词 生词本',
        onReset: () => resetKeys(['shortcutLookup'], L('查选中内容的快捷键', 'Shortcut to look up the selection')),
      }),
    ],
  });

  // 数据
  const checkUpdate = async (btn) => {
    btn.disabled = true;
    try {
      const result = await ctx.call('updateCheck');
      if (!result?.ok) toast(L('没查成，检查一下网络再试', 'Could not check. Check your network and try again'), { kind: 'error' });
      else if (result.found) toast(L(`有新版本 ${result.version}，在左下角点「更新并重新启动」`, `Version ${result.version} is available. Click Update and restart at the bottom left`));
      else toast(L('已经是最新版本', 'You’re up to date'));
    } catch {
      // ctx.call 已经提示过了
    }
    btn.disabled = false;
  };

  const dataSec = settingSection({
    id: 'data',
    title: L('数据与关于', 'Data & about'),
    rows: [
      settingRow({
        title: L('数据位置', 'Data location'),
        desc: h('span', { class: 'path' }, env.dataDir),
        control: button(L('打开文件夹', 'Open folder'), { iconName: 'folder', onClick: () => ctx.api.openDataDir() }),
        keywords: 'data folder path directory backup 数据 目录 文件夹 路径 备份',
      }),
      settingRow({
        title: L('版本', 'Version'),
        desc: env.updates ? L('有新版本时会在左下角和菜单栏提示，手动点击才会更新。', 'New versions are shown at bottom left and in the menu bar; updates only on click.') : null,
        control: h(
          'span',
          { class: 'member-control' },
          h('span', { class: 'muted' }, `While Reader ${env.version}`),
          env.updates ? button(L('检查更新', 'Check for updates'), { onClick: (e) => checkUpdate(e.currentTarget) }) : null,
        ),
        keywords: 'version update about check 版本 更新 关于',
      }),
      // 支持作者：只显示填了地址的（中文界面爱发电在前，英文界面只给 Ko-fi，爱发电对英文用户没用）
      ...(env.support?.afdian || env.support?.kofi
        ? [
            settingRow({
              title: L('支持作者', 'Support While Reader'),
              desc: L('While Reader 免费、不联网、没有广告。觉得有用的话，可以请作者喝杯咖啡 ☕', 'While Reader is free, offline and ad-free. If it helps you, you can buy the author a coffee ☕'),
              control: h(
                'span',
                { class: 'member-control' },
                (!IS_EN || !env.support.kofi) && env.support.afdian ? button(L('爱发电', 'Afdian'), { kind: 'primary', onClick: () => ctx.api.openSupport('afdian') }) : null,
                env.support.kofi ? button('Ko-fi', { kind: IS_EN || !env.support.afdian ? 'primary' : undefined, onClick: () => ctx.api.openSupport('kofi') }) : null,
              ),
              keywords: 'support donate sponsor tip coffee kofi afdian 支持 捐助 赞助 打赏 爱发电 咖啡',
            }),
          ]
        : []),
    ],
  });

  // ───────── 联动状态 & 修改计数 ─────────

  const managedSections = [appearanceSec, pacingSec, speechSec, memorySec, systemSec, selectSec];

  const resetAllBtn = button(resetConfirmLabel(0), {
    iconName: 'reset',
    onClick: () => resetKeys(ALL_RESET_KEYS, L('弹幕设置', 'Floating words')),
  });
  resetAllBtn.hidden = true;

  const presetBar = createPresetBar({
    presets: PRESETS,
    getCurrent: () => s,
    onApply: (preset) => {
      applyWithUndo({
        current: s,
        patch: preset.patch,
        apply: applyPatchAndSync,
        message: presetToastText(preset.label),
      });
    },
  });

  const scrollBox = h('div', { class: 'settings' });
  const nav = createSearchNav({
    scrollContainer: scrollBox,
    sections: [
      ...managedSections,
      dataSec,
    ],
    onFilterChange: ({ query, onlyModified }) => {
      presetBar.el.hidden = Boolean(query || onlyModified);
      // 筛选/搜索时临时展开依赖子行，防止搜到被折叠项却看不见
      renderDependencies();
    },
  });

  function renderDependencies() {
    const bounce = effectiveMotion() === 'bounce';
    const filtering = nav.isFiltering();

    // 外观：只显示正面时「背面最多显示」不生效
    maxCharsRow.setInactive(s.content === 'front', L('只显示正面时不生效', 'Inactive in Front only mode'));

    // 节奏：弹来弹去时区域 / 频率 / 单条不生效
    renderRegion(bounce ? 'bounce' : 'scroll');
    motionRow.setInactive(touchBarOnly(), L('Touch Bar 上总是横着飘', 'Always scrolls on the Touch Bar'));
    regionRow.setInactive(bounce, L('弹来弹去固定全屏', 'Full screen in Bounce mode'));
    // 只在 Touch Bar 显示时区域照样能改，但只管屏幕上的弹幕
    regionRow.setNote(touchBarOnly() ? L('只对屏幕显示有效', 'Applies to on-screen display only') : '');
    intervalRow.setInactive(bounce, L('弹来弹去不按间隔出词', 'Not used in Bounce mode'));
    oneAtATimeRow.setInactive(bounce, L('弹来弹去本身一次一条', 'Always one in Bounce mode'));

    // 节奏 ↔ 朗读跨组联动：没开自动朗读时，直接给一个「开启」快捷动作
    waitForSpeechRow.setInactive(
      !s.speakOnAppear,
      L('需开启自动朗读', 'Needs auto read-aloud'),
      { label: L('立即开启', 'Turn on'), onClick: () => applyPatchAndSync({ speakOnAppear: true }) },
    );

    // 朗读子项联动
    speakCueRow.setInactive(
      !s.speakOnAppear,
      L('仅自动朗读时生效', 'Auto read-aloud only'),
      { label: L('立即开启', 'Turn on'), onClick: () => applyPatchAndSync({ speakOnAppear: true }) },
    );
    speakExampleTransRow.setInactive(!s.speakExample, L('需先开启「连例句一起读」', 'Needs Read example'));
    speakExampleTransRow.el.hidden = !s.speakExample && !filtering;

    speakRepeatTimesRow.setInactive(!s.speakRepeat, L('需先开启「读完再读几遍」', 'Needs Repeat word'));
    speakRepeatTimesRow.el.hidden = !s.speakRepeat && !filtering;

    speechOffNote.hidden = s.speakOnAppear || s.speakOnHover || filtering;

    // 记忆：纯随机模式不用轮换池
    poolSizeRow.setInactive(s.mode === 'random', L('纯随机模式不使用', 'Not used in Random mode'));
  }

  function renderModifiedState() {
    let total = 0;
    for (const sec of managedSections) total += sec.updateModified(s, DEFAULT_SETTINGS);
    resetAllBtn.hidden = total === 0;
    const span = resetAllBtn.querySelector('span');
    if (span) span.textContent = resetConfirmLabel(total);
    nav.updateModifiedCount(total);
    presetBar.sync();
  }

  function onLocalChange(keys) {
    if (keys.includes('opacity')) stage.style.setProperty('--dm-opacity', String(s.opacity));
    if (keys.includes('fontSize')) stage.style.setProperty('--dm-size', `${s.fontSize}px`);
    if (
      keys.some((k) =>
        ['style', 'fontSize', 'colorMode', 'content', 'maxChars', 'speed', 'showReading', 'showExample', 'motion', 'target', 'region', 'intervalSec', 'oneAtATime', 'speakOnAppear'].includes(k),
      )
    ) {
      // target：只显示在 Touch Bar 上时总是横着飘，换显示位置可能换掉预览的飘法
      const visualRebuild = keys.some((k) => ['style', 'fontSize', 'colorMode', 'content', 'maxChars', 'speed', 'showReading', 'showExample', 'motion', 'target'].includes(k));
      renderZoneOverlay();
      renderPreviewSummary();
      if (visualRebuild) {
        const dragging = keys.some((k) => ['fontSize', 'maxChars', 'speed'].includes(k));
        clearTimeout(previewTimer);
        previewTimer = setTimeout(renderPreview, dragging ? 220 : 0);
      }
    }
    if (keys.includes('cueText') || keys.includes('speakOnAppear')) renderCueSummary();
    if (['quietWhenAudio', 'audioIgnore', 'quietWhenMic', 'micIgnore'].some((key) => keys.includes(key))) renderAudioStatus();
    if (keys.includes('voiceEngine')) {
      voiceHint.textContent = VOICE_HINTS[voiceEngine()] ?? VOICE_HINTS.system;
      voiceDetailText.textContent = VOICE_DETAILS[voiceEngine()] ?? '';
      renderVoiceNote();
    }
    if (keys.includes('uiLanguage')) renderLangHint();
    if (keys.includes('speed')) renderSpeedHint();
    if (keys.includes('mode')) modeHint.textContent = MODE_HINTS[s.mode];
    if (keys.some((k) => ['mode', 'poolSize', 'intervalSec'].includes(k))) renderPace();
    renderDependencies();
    renderModifiedState();
    if (nav.isFiltering()) nav.reapply();
  }

  function syncAllControls() {
    controls.style.set(s.style);
    controls.fontSize.set(s.fontSize);
    controls.opacity.set(Math.round(s.opacity * 100));
    controls.colorMode.set(s.colorMode);
    controls.content.set(s.content);
    controls.maxChars.set(s.maxChars);
    controls.intervalSec.set(nearestIntervalIndex(s.intervalSec));
    controls.motion.set(s.motion);
    controls.oneAtATime.set(s.oneAtATime);
    controls.waitForSpeech.set(s.waitForSpeech);
    controls.speed.set(s.speed);
    controls.region.set(s.region);
    controls.displays.set(s.displays);
    controls.target.set(s.target);
    controls.mode.set(s.mode);
    controls.poolSize.set(s.poolSize);
    controls.revive.set(s.revive);
    controls.hover.set(s.hover);
    controls.selectButton.set(s.selectButton);
    controls.idlePauseMin.set(s.idlePauseMin);
    controls.uiLanguage.set(s.uiLanguage);
    controls.launchAtLogin.set(s.launchAtLogin);
    controls.hideFromCapture.set(s.hideFromCapture);
    controls.showReading.set(s.showReading);
    controls.showExample.set(s.showExample);
    controls.voiceEngine.set(s.voiceEngine);
    controls.speakOnAppear.set(s.speakOnAppear);
    controls.speakCue.set(s.speakCue);
    controls.quietWhenAudio.set(s.quietWhenAudio);
    controls.quietWhenMic.set(s.quietWhenMic);
    controls.speakOnHover.set(s.speakOnHover);
    controls.speakBack.set(s.speakBack);
    controls.speakExample.set(s.speakExample);
    controls.speakExampleTranslation.set(s.speakExampleTranslation);
    controls.speakRepeat.set(s.speakRepeat);
    controls.speakRepeatTimes.set(s.speakRepeatTimes);
    controls.speakRate.set(Math.round(s.speakRate * 100));
    controls.speakVolume.set(Math.round(s.speakVolume * 100));
    renderRecorder();
  }

  // ───────── 组装页面 ─────────

  scrollBox.append(
    nav.el,
    presetBar.el,
    nav.emptyState,
    appearanceSec.el,
    pacingSec.el,
    speechSec.el,
    memorySec.el,
    systemSec.el,
    selectSec.el,
    dataSec.el,
  );

  root.append(
    h(
      'header',
      { class: 'page-head' },
      h('h1', null, L('弹幕设置', 'Floating words')),
      h(
        'div',
        { class: 'page-head-actions' },
        resetAllBtn,
        button(L('试飘一条', 'Preview one'), { kind: 'primary', iconName: 'play', onClick: previewNow }),
      ),
    ),
    previewDock,
    scrollBox,
  );

  // 按了划词查词的快捷键但还没给权限：落在那一栏
  if (ctx.getRoute?.().section === 'select') requestAnimationFrame(() => selectSec.el.scrollIntoView({ block: 'start' }));
  renderSpeedHint();
  renderPace();
  renderLangHint();
  renderRecorder();
  renderLoginWarn();
  renderVoiceNote();
  renderCueSummary();
  renderAudioStatus();
  renderDependencies();
  renderModifiedState();
  renderPreview();

  const resizeObserver = new ResizeObserver(() => {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(renderPreview, 150);
  });
  resizeObserver.observe(stage);

  async function previewNow() {
    const result = await ctx.call('preview');
    if (result.ok) return;
    const reasons = {
      off: L('弹幕现在是关着的（或在暂停中），先打开左上角的开关。', 'Floating words are off (or paused). Turn on the switch at the top left first.'),
      starting: L('弹幕窗口还在启动，稍等一下再试。', 'The floating words window is still starting. Try again in a moment.'),
      empty: L('没有可飘的内容：先启用或导入一个词库。', 'Nothing to show. Enable or import a deck first.'),
      busy: L('上一条还没飘完，稍等一下再试。', 'The previous one has not finished. Try again in a moment.'),
      reading: L('正在读书，词库弹幕先停着。把书收起来（读书页右上角）再试。', 'A book is being read, so deck floating words are on hold. Put the book away (top right of the Reading page) and try again.'),
    };
    toast(reasons[result.reason] || L('现在飘不了', 'Cannot show one right now'));
  }

  return {
    update(next) {
      state = next;
      axTrusted = next.axTrusted === true;
      renderAccess();
      const incoming = { ...DEFAULT_SETTINGS, ...next.settings, ...pending };
      const changedKeys = Object.keys(incoming).filter((key) => incoming[key] !== s[key]);
      s = incoming;
      syncAllControls();
      renderLoginWarn();
      renderAudioStatus();
      renderVoiceNote();
      renderDependencies();
      renderModifiedState();
      if (changedKeys.length) onLocalChange(changedKeys);
    },
    destroy() {
      window.removeEventListener('focus', checkAccess);
      nav.destroy();
      clearTimeout(previewTimer);
      resizeObserver.disconnect();
      stopPreviewAnims();
      stopRecording();
      if (sendTimer) {
        clearTimeout(sendTimer);
        flush();
      }
    },
  };
}
