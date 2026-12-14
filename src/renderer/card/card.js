// 悬停详情卡片：鼠标停在某条弹幕上时，由主进程把这个小窗口摆到弹幕旁边。
// 它是整套弹幕界面里唯一能被点击的东西（全屏的弹幕层永远鼠标穿透）。

import { fillReading } from '../../shared/pitch.js';
import { L, plural } from '../../shared/i18n.js';

const api = window.cardApi;
const root = document.getElementById('card');

function node(tag, className, text) {
  const el = document.createElement(tag);
  el.className = className;
  if (text != null) el.textContent = text;
  return el;
}

const SVG_NS = 'http://www.w3.org/2000/svg';

/** 小喇叭图标（Lucide volume-2） */
function speakerIcon() {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', '16');
  svg.setAttribute('height', '16');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of [
    'M11 4.7a.7.7 0 0 0-1.2-.5L6.4 7.6A1.4 1.4 0 0 1 5.4 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.4a1.4 1.4 0 0 1 1 .4l3.4 3.4a.7.7 0 0 0 1.2-.5z',
    'M16 9a5 5 0 0 1 0 6',
    'M19.4 18.4a9 9 0 0 0 0-12.8',
  ]) {
    const path = document.createElementNS(SVG_NS, 'path');
    path.setAttribute('d', d);
    svg.append(path);
  }
  return svg;
}

api.onShow((data) => {
  const { token } = data;
  // 标上语言：日语里的汉字要用日文字形
  const lang = typeof data.lang === 'string' ? data.lang : '';

  const front = node('div', 'card-front', data.front);
  front.lang = lang;
  const speak = node('button', 'card-speak');
  speak.type = 'button';
  speak.title = L('朗读', 'Read aloud');
  speak.setAttribute('aria-label', L('朗读', 'Read aloud'));
  speak.append(speakerIcon());
  speak.addEventListener('click', () => api.speak(token));
  const head = node('div', 'card-head');
  head.append(front, speak);

  const dot = node('span', 'card-dot');
  dot.style.background = /^#[0-9a-f]{6}$/i.test(data.color) ? data.color : '#ffffff';
  const meta = node('div', 'card-meta');
  // 以前标过已眼熟、隔了一段时间返生回来的：注明一下，免得纳闷「不是已经眼熟了吗」
  const seenN = (Number(data.seen) || 0) + 1;
  const seenText = L(`第 ${seenN} 次出现${data.returning ? ' · 返生' : ''}`, `Seen ${seenN} ${plural(seenN, 'time')}${data.returning ? ' · Returning' : ''}`);
  meta.append(dot, node('span', 'card-meta-text', `${data.deck} · ${seenText}`));

  // 眼熟不眼熟由用户自己决定：觉得眼熟了点一下，它就先不再出现；不点就一直是未眼熟，接着飘
  const familiar = node('button', 'card-btn primary', L('已眼熟', 'Familiar'));
  familiar.type = 'button';
  familiar.title = data.returning
    ? L('还认识：再标一次已眼熟，下次隔得更久才返生', 'Still know it: mark Familiar again and it will come back after a longer gap')
    : L('眼熟了：先不再出现，过一阵子会返生回来再看看还认不认识', 'Know it: it stops appearing and comes back later for review');
  familiar.addEventListener('click', () => api.mark(token, 'familiar'));

  const foot = node('div', 'card-foot');
  foot.append(meta, familiar);

  root.replaceChildren(head);
  if (data.reading) {
    const reading = fillReading(node('div', 'card-reading'), data.reading, data.accent);
    reading.lang = lang;
    root.append(reading);
  }
  if (data.back) root.append(node('div', 'card-back', data.back));
  if (data.example) {
    const example = node('div', 'card-example', data.example);
    example.lang = lang;
    root.append(example);
  }
  if (data.note) root.append(node('div', 'card-note', data.note));
  root.append(foot);

  // 量一下内容的自然尺寸，让主进程把窗口调成刚好这么大再显示
  const rect = root.getBoundingClientRect();
  api.size(token, Math.ceil(rect.width), Math.ceil(rect.height));
});

api.ready();
