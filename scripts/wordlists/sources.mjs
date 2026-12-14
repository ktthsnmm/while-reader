// 内置词表的原始数据：从 GitHub 上按固定的提交取，结果可重现。
//   英语：ECDICT（skywind3000/ECDICT，MIT 许可）——每个词带音标、中文释义，tag 列标着中考 / 高考 / 四级 / 六级 / 考研 / 托福 / 雅思 / GRE
//   日语：open-anki-jlpt-decks（jamsinclair，MIT 许可）整理的 JLPT N5–N1 词表，
//         原表是 Jonathan Waller 在 tanos.co.uk 上的 JLPT 词表（CC BY），只有英文释义

const ECDICT = 'https://raw.githubusercontent.com/skywind3000/ECDICT/39cfb9672c0906b63569e0453c2e6abfb9ab182a/ecdict.csv';
const JLPT = (n) => `https://raw.githubusercontent.com/jamsinclair/open-anki-jlpt-decks/1ad66734417aca9dbcca6b2d5ee440cb13ab3ba0/src/n${n}.csv`;

/** 一个能一块一块喂进去的 CSV 读取器（字段里可以有引号、逗号、换行）。每读完一行调一次 onRow。 */
function csvReader(onRow) {
  let row = [];
  let field = '';
  let quoted = false;
  let pendingQuote = false;
  return {
    push(s) {
      for (let i = 0; i < s.length; i++) {
        const c = s[i];
        if (pendingQuote) {
          pendingQuote = false;
          if (c === '"') {
            field += '"';
            continue;
          }
          quoted = false;
        }
        if (quoted) {
          if (c === '"') pendingQuote = true;
          else field += c;
        } else if (c === '"') quoted = true;
        else if (c === ',') {
          row.push(field);
          field = '';
        } else if (c === '\n') {
          row.push(field);
          onRow(row);
          row = [];
          field = '';
        } else if (c !== '\r') field += c;
      }
    },
    end() {
      if (pendingQuote) quoted = false;
      if (field || row.length) {
        row.push(field);
        onRow(row);
      }
    },
  };
}

async function fetchCsv(url, onRow) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  const decoder = new TextDecoder();
  const reader = csvReader(onRow);
  for await (const chunk of res.body) reader.push(decoder.decode(chunk, { stream: true }));
  reader.push(decoder.decode());
  reader.end();
}

/** ECDICT 的释义里没有一行正经的「词性. 释义」：全是 [计] [医] [网络] 这类标签行，或者只有 abbr.（缩写）。这些词的释义另外补 */
export const needsFix = (t) =>
  !t
    .split(/\\[rn]|\r?\n|\r/)
    .map((l) => l.trim())
    .some((l) => /^[a-z]+\.\s*\S/.test(l) && !l.startsWith('abbr.'));

/** ECDICT 里打了考试标签的词（约 1.5 万个）。整个文件 66 MB，边下边筛，不存到硬盘上。 */
export async function loadEcdict() {
  let header = null;
  const out = [];
  await fetchCsv(ECDICT, (row) => {
    if (!header) {
      header = row;
      return;
    }
    const o = Object.fromEntries(header.map((h, i) => [h, row[i] ?? '']));
    if (o.tag.trim()) out.push(o);
  });
  return out;
}

/**
 * JLPT 词表，N5 在前。同一个词在两个级别里都出现时（约 100 个，多半是 N3 和 N2）只留在简单的那一级。
 * @returns {Promise<Array<{ level: string, expr: string, reading: string, en: string, key: string }>>}
 */
export async function loadJlpt() {
  const out = [];
  const seen = new Set();
  for (const n of [5, 4, 3, 2, 1]) {
    let first = true;
    await fetchCsv(JLPT(n), (row) => {
      if (first) {
        first = false;
        return;
      }
      const [expr, reading, en] = row;
      if (!expr) return;
      const key = `${expr}|${reading}`;
      if (seen.has(key)) return;
      seen.add(key);
      out.push({ level: `N${n}`, expr, reading, en, key });
    });
  }
  return out;
}
