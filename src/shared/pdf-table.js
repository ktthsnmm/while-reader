// 把 PDF 里带坐标的文字片段还原成文本。
//
// PDF 里没有「表格」「行」「列」的概念，只有一堆「在某个坐标画一段文字」的指令；直接按顺序把文字
// 拼起来，表格的各列会串在一起。这里根据坐标把它们重新归位：
//   - 能找到表头（一行里有好几格、而且是认识的列名，比如「发音 单词 释义 例句」）：按表头各列的横坐标分列，
//     按行与行之间的竖向空隙分行，输出 Tab 分隔的表格文本；
//   - 找不到表头：按阅读顺序一行一行输出，同一行里隔得很开的片段之间用 Tab 隔开。
//
// 纯函数：输入是 pdf.js 取出来的片段，这里不依赖 pdf.js，方便单元测试。

import { isHeaderRow } from './parse-import.js';

/**
 * @typedef {{ str: string, x: number, y: number, width: number, size: number }} TextItem
 *   x：左边缘；y：基线的纵坐标（PDF 坐标系，越大越靠上）；size：字号
 * @typedef {{ items: TextItem[] }} PdfPage
 */

// ───────────────────────── 部首 → 汉字 ─────────────────────────
//
// 有些 PDF（比如浏览器「打印成 PDF」出来的）里，「一」「音」「长」「门」这些恰好也是部首的字，取出来的
// 是 Unicode「部首」区的码位（⼀ ⾳ ⻓ ⻔），长得一模一样但不是同一个字符：搜不到、对不上列名、读不出来。
//   - 康熙部首（U+2F00–2FD5）：NFKC 规范化就能换回正常的汉字；
//   - 部首补充（U+2E80–2EF3）：大多没有规范化映射，按 Unicode 的 EquivalentUnifiedIdeograph 数据查表。
const RADICAL_SUPPLEMENT = new Map(
  (
    '2E81>5382 2E82>4E5B 2E83>4E5A 2E84>4E59 2E85>4EBB 2E86>5182 2E87>20628 2E88>5200 2E89>5202 2E8A>535C 2E8B>353E ' +
    '2E8C>5C0F 2E8D>5C0F 2E8E>5140 2E8F>5C23 2E90>5C22 2E91>21BC2 2E92>5DF3 2E93>5E7A 2E94>5F51 2E95>5F50 2E96>5FC4 ' +
    '2E97>5FC3 2E98>624C 2E99>6535 2E9B>65E1 2E9C>65E5 2E9D>6708 2E9E>6B7A 2EA0>6C11 2EA1>6C35 2EA2>6C3A 2EA3>706C ' +
    '2EA4>722B 2EA5>722B 2EA6>4E2C 2EA7>725B 2EA8>72AD 2EA9>738B 2EAA>24D14 2EAB>76EE 2EAC>793A 2EAD>793B 2EAE>25AD7 ' +
    '2EAF>7CF9 2EB0>7E9F 2EB1>7F53 2EB2>7F52 2EB3>34C1 2EB4>5197 2EB5>2626B 2EB6>7F8A 2EB7>2634C 2EB8>2634B 2EB9>8002 ' +
    '2EBA>8080 2EBB>807F 2EBC>8089 2EBD>26951 2EBE>8279 2EBF>8279 2EC0>8279 2EC1>864E 2EC2>8864 2EC3>8980 2EC4>897F ' +
    '2EC5>89C1 2EC6>89D2 2EC7>278B2 2EC8>8BA0 2EC9>8D1D 2ECA>27FB7 2ECB>8F66 2ECC>8FB6 2ECD>8FB6 2ECE>8FB6 2ECF>9091 ' +
    '2ED0>9485 2ED1>9577 2ED2>9578 2ED3>957F 2ED4>95E8 2ED5>28E0F 2ED6>961D 2ED7>96E8 2ED8>9752 2ED9>97E6 2EDA>9875 ' +
    '2EDB>98CE 2EDC>98DE 2EDD>98DF 2EDE>2967F 2EDF>98E0 2EE0>9963 2EE1>29810 2EE2>9A6C 2EE3>9AA8 2EE4>9B3C 2EE5>9C7C ' +
    '2EE6>9E1F 2EE7>5364 2EE8>9EA6 2EE9>9EC4 2EEA>9EFE 2EEB>6589 2EEC>9F50 2EED>6B6F 2EEE>9F7F 2EEF>7ADC 2EF0>9F99 ' +
    '2EF1>9F9C 2EF2>4E80'
  )
    .split(' ')
    .map((pair) => pair.split('>').map((hex) => String.fromCodePoint(Number.parseInt(hex, 16)))),
);
const RADICAL_RE = new RegExp('[\\u2E80-\\u2FDF]', 'g');

export function fixRadicals(text) {
  return text.replace(RADICAL_RE, (ch) => RADICAL_SUPPLEMENT.get(ch) ?? ch.normalize('NFKC'));
}

// ───────────────────────── 行与单元格 ─────────────────────────

const median = (values) => {
  if (!values.length) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
};

/** 把基线相同的片段归成一行；行按从上到下、行内按从左到右排好。 */
function groupLines(items) {
  const sorted = [...items].sort((a, b) => b.y - a.y || a.x - b.x);
  const lines = [];
  for (const item of sorted) {
    const line = lines.at(-1);
    if (line && Math.abs(line.y - item.y) <= Math.max(1, item.size * 0.3)) line.items.push(item);
    else lines.push({ y: item.y, items: [item] });
  }
  for (const line of lines) line.items.sort((a, b) => a.x - b.x);
  return lines;
}

/** 两段文字接起来时要不要补一个空格：两边都是西文才补，中日文之间不补。 */
function joinText(left, right) {
  if (!left) return right;
  if (!right) return left;
  const needSpace = /[A-Za-z0-9,.;:!?)\]]$/.test(left) && /^[A-Za-z0-9([]/.test(right);
  return left + (needSpace ? ' ' : '') + right;
}

/**
 * 把一行里的片段并成一段一段：挨着的（换了字体、换了字符集都会让一句话碎成好几个片段）并到一起，
 * 中间空得比 gapLimit 还大的算作不同的段。
 * @returns {Array<{ x: number, text: string }>}
 */
function segments(items, gapLimit) {
  const out = [];
  let right = 0;
  let spaceSeen = false;
  for (const item of items) {
    const piece = item.str.trim();
    if (!piece) {
      // 只含空格的片段：可能是词与词之间真正的空格，也可能是单元格之间的填充，看后面隔了多远再说
      spaceSeen = true;
      continue;
    }
    const last = out.at(-1);
    const gap = item.x - right;
    if (!last || gap > gapLimit) out.push({ x: item.x, text: piece });
    // 原文这里有空格（明确给了空格片段，或者两段之间留了一点空隙）
    else if (spaceSeen || gap > item.size * 0.25) last.text = `${last.text} ${piece}`.replace(/ {2,}/g, ' ');
    else last.text += piece;
    right = item.x + item.width;
    spaceSeen = false;
  }
  return out;
}

/** 一个单元格里的若干片段（可能折成了好几行）拼成一段文字。 */
function cellText(items) {
  return groupLines(items)
    .map((line) => segments(line.items, Infinity)[0]?.text ?? '')
    .reduce(joinText, '');
}

/**
 * 表头行：这一行至少有两格，而且是认识的列名。「是不是表头」的规则和导入解析用的是同一套
 * （parse-import.js 的 isHeaderRow），免得这边当成了表格、那边却不认表头。
 */
function findHeader(lines) {
  for (let i = 0; i < lines.length; i++) {
    const size = median(lines[i].items.map((it) => it.size)) || 10;
    // 列与列之间至少隔着单元格的留白，比字与字的间距大得多
    const cells = segments(lines[i].items, size * 0.8);
    if (cells.length >= 2 && isHeaderRow(cells.map((cell) => cell.text))) {
      return { index: i, y: lines[i].y, columns: cells.map((cell) => ({ x: cell.x, name: cell.text })) };
    }
  }
  return null;
}

/**
 * 把表格正文的片段切成一行一行。
 * 一个单元格里的文字折行时，行距是固定的（大约 1.2–1.6 倍字号）；而表格的两行之间还隔着单元格的
 * 上下留白，空隙明显更大。所以从上往下扫，遇到比 2 倍字号还大的空隙就认为换行了。
 */
function tableRows(items, columns) {
  const size = median(items.map((it) => it.size)) || 10;
  const sorted = [...items].sort((a, b) => b.y - a.y);
  const bands = [];
  for (const item of sorted) {
    const band = bands.at(-1);
    if (band && band.bottom - item.y <= size * 2) {
      band.items.push(item);
      band.bottom = Math.min(band.bottom, item.y);
    } else {
      bands.push({ bottom: item.y, items: [item] });
    }
  }

  // 片段属于它左边最近的那一列（表格里的文字是左对齐的，起点就是列的左边缘）
  const columnOf = (x) => {
    let index = 0;
    for (let i = 0; i < columns.length; i++) if (columns[i].x <= x + size * 0.5) index = i;
    return index;
  };
  return bands.map((band) => {
    const cells = columns.map(() => []);
    for (const item of band.items) cells[columnOf(item.x)].push(item);
    return cells.map(cellText);
  });
}

/** 表头上方紧挨着的那一行，多半是标题。「词单：我的收藏」这种带前缀的只留冒号后面。 */
function titleAbove(lines, headerIndex) {
  if (headerIndex <= 0) return '';
  const text = segments(lines[headerIndex - 1].items, Infinity)[0]?.text ?? '';
  const m = /^[^:：]{1,8}[:：]\s*(\S.*)$/.exec(text);
  return (m ? m[1] : text).trim();
}

const tsvCell = (cell) => (/^"|[\t\n]/.test(cell) ? `"${cell.replace(/"/g, '""')}"` : cell);

/**
 * @param {PdfPage[]} pages
 * @returns {{ text: string, kind: 'table' | 'lines' | 'empty', rows: number }}
 *   text 可以直接交给 parseImport：表格是 Tab 分隔、第一行为表头，标题写成开头的 "# 标题" 行
 */
export function pdfPagesToText(pages) {
  const table = [];
  const plain = [];
  let columns = null;
  let title = '';

  for (const page of pages) {
    // 只含空格的片段也留着：它们标出了哪里有空格
    const items = page.items.filter((it) => it.str).map((it) => ({ ...it, str: fixRadicals(it.str) }));
    if (!items.some((it) => it.str.trim())) continue;
    const lines = groupLines(items);
    const header = findHeader(lines);

    if (header) {
      if (!columns) {
        table.push(header.columns.map((c) => c.name));
        title = titleAbove(lines, header.index);
      }
      // 每页都重新量一次列的位置（页边距可能不一样）
      columns = header.columns;
    }
    if (!columns) {
      const size = median(items.map((it) => it.size)) || 10;
      // 同一行里隔得很开的片段多半是不同的列：用 Tab 隔开，交给导入解析当表格处理
      plain.push(...lines.map((line) => segments(line.items, size * 2.5).map((s) => s.text).join('\t')).filter(Boolean));
      continue;
    }

    // 表头以下才是表格内容；没有表头的后续页整页都算
    const body = header ? items.filter((it) => it.y < header.y - it.size * 0.5) : items;
    const rows = tableRows(body, columns).filter((row) => row.some(Boolean));
    // 页面底部孤零零的页码不是表格的一行
    const last = rows.at(-1);
    if (last && last.filter(Boolean).length === 1 && /^\d{1,4}$/.test(last.find(Boolean))) rows.pop();
    table.push(...rows);
  }

  if (columns && table.length > 1) {
    const lines = table.map((row) => row.map(tsvCell).join('\t'));
    if (title) lines.unshift(`# ${title}`);
    return { text: `${lines.join('\n')}\n`, kind: 'table', rows: table.length - 1 };
  }
  if (plain.length) return { text: `${plain.join('\n')}\n`, kind: 'lines', rows: plain.length };
  return { text: '', kind: 'empty', rows: 0 };
}
