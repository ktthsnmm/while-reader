// 读书（Beta）：阅读带上的一小段正文长什么样。覆盖层和读书页里的预览共用（样式在 book.css）。

import { layoutPieces, plainText } from '../../shared/book-text.js';

const THEMES = ['dark', 'cream', 'clear'];
const FONTS = ['system', 'rounded', 'hand'];
const POSITIONS = ['top', 'middle', 'bottom'];

/** 按设置给阅读带换外观：底色、字体、位置、字号、字间距，以及「分词留空」「词首加粗」这两个开关。 */
export function applyBookStyle(root, settings) {
  for (const name of THEMES) root.classList.toggle(`theme-${name}`, settings.bookTheme === name);
  for (const name of FONTS) root.classList.toggle(`font-${name}`, settings.bookFont === name);
  for (const name of POSITIONS) root.classList.toggle(`pos-${name}`, settings.bookPosition === name);
  root.classList.toggle('gap', settings.bookWordGap === true);
  root.classList.toggle('emph', settings.bookEmphasis === true);
  root.style.setProperty('--book-size', `${settings.bookFontSize}px`);
  root.style.setProperty('--book-spacing', `${settings.bookSpacing}em`);
}

/** 正文滚得多快（像素 / 秒）：设置里定的是「每分钟滚过多少个字」，字大了、字间距宽了，就跟着滚得快一些。 */
export function bookSpeed(settings) {
  return (settings.bookRate / 60) * settings.bookFontSize * (1 + settings.bookSpacing);
}

/**
 * 把一小段正文填进一个元素。
 * 用不着分词（没开留空和加粗）、也没有注音的时候就是一段纯文字；否则一个词一个词地排。
 */
export function fillBookText(el, text, lang, settings) {
  const ruby = settings.bookRuby !== false;
  const pieces = layoutPieces(text, lang, { emphasis: settings.bookEmphasis === true });
  const plain = !settings.bookWordGap && !settings.bookEmphasis && !(ruby && pieces.some((piece) => piece.parts.some((part) => part.r)));
  if (plain) {
    el.textContent = plainText(text);
    return;
  }
  for (const piece of pieces) {
    let target = el;
    // 中日文的词包一层：留空就空在它前面
    if (piece.cjk) {
      target = document.createElement('span');
      target.className = piece.gap ? 'bw bw-gap' : 'bw';
      el.append(target);
    }
    for (const part of piece.parts) {
      let node;
      if (part.r && ruby) {
        node = document.createElement('ruby');
        const rt = document.createElement('rt');
        rt.textContent = part.r;
        node.append(part.t, rt);
      } else {
        node = document.createTextNode(part.t);
      }
      if (part.b) {
        const strong = document.createElement('b');
        strong.append(node);
        node = strong;
      }
      target.append(node);
    }
  }
}

/**
 * 阅读带上的一条。
 * @param {{ text: string, lang?: string, head?: boolean }} segment
 * @param {object} settings
 * @param {{ alt?: boolean }} [options] alt：和上一句换一种颜色
 */
export function buildBookItem(segment, settings, { alt = false } = {}) {
  const el = document.createElement('div');
  el.className = `book-item${segment.head ? ' head' : alt ? ' alt' : ''}`;
  if (segment.lang) el.lang = segment.lang;
  fillBookText(el, segment.text, segment.lang, settings);
  return el;
}
