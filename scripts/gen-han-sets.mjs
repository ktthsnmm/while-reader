// 生成 src/shared/han-sets.js（页面用）和 crates/wr-core/src/han_sets.rs 里的两张字表（应用本体用）：哪些汉字只在简体中文里用、哪些只在日文里用。
// 朗读时靠它分辨「动词」（中文）和「動詞」（日文）：中文释义里夹着日语词时，只把日语的那几个字交给日语语音。
//
// 来源是两个国家标准字集里的汉字，用 Node 自带的解码器逐个解出来再比较：
//   只在简体：GB2312 里有、JIS X 0208 里没有（简化字，以及日文不用的字）
//   只在日文：JIS X 0208 里有、GB2312 里没有（日文的新字体、繁体写法、和制汉字）
//
// 用法：node scripts/gen-han-sets.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HAN = /^\p{Script=Han}$/u;
const range = (from, to) => Array.from({ length: to - from + 1 }, (_, i) => from + i);

/** 把双字节编码里一片区域的字逐个解出来，只留汉字。 */
function charset(encoding, leads) {
  const decoder = new TextDecoder(encoding);
  const out = new Set();
  for (const lead of leads) {
    for (const trail of range(0xa1, 0xfe)) {
      const ch = decoder.decode(Uint8Array.of(lead, trail));
      if (HAN.test(ch)) out.add(ch);
    }
  }
  return out;
}

// GB2312 的汉字在 16–87 区，JIS X 0208 的汉字在 16–84 区（EUC 编码里首字节 0xB0 起）
const gb2312 = charset('gbk', range(0xb0, 0xf7));
const jis0208 = charset('euc-jp', range(0xb0, 0xf4));

const zhOnly = [...gb2312].filter((ch) => !jis0208.has(ch)).sort();
const jaOnly = [...jis0208].filter((ch) => !gb2312.has(ch)).sort();

const lines = (chars) => {
  const out = [];
  for (let i = 0; i < chars.length; i += 64) out.push(`  '${chars.slice(i, i + 64).join('')}',`);
  return out.join('\n');
};

const file = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src', 'shared', 'han-sets.js');
fs.writeFileSync(
  file,
  `// 由 scripts/gen-han-sets.mjs 生成，别手改。
// 朗读时用来分辨中文和日文：GB2312 有、JIS X 0208 没有的是简体中文专用的字，反过来是日文专用的字。

/** 只在简体中文里用的汉字，共 ${zhOnly.length} 个 */
export const ZH_ONLY = [
${lines(zhOnly)}
].join('');

/** 只在日文里用的汉字（新字体、繁体写法、和制汉字），共 ${jaOnly.length} 个 */
export const JA_ONLY = [
${lines(jaOnly)}
].join('');
`,
);
console.log(`[han-sets] 只在简体 ${zhOnly.length} 个，只在日文 ${jaOnly.length} 个 → ${path.relative(process.cwd(), file)}`);

// Rust 那份：只换掉两张表，文件里别的（查字的函数）不动
const rsFile = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'crates', 'wr-core', 'src', 'han_sets.rs');
const rsLines = (chars) => {
  const out = [];
  for (let i = 0; i < chars.length; i += 64) out.push(`    "${chars.slice(i, i + 64).join('')}",`);
  return out.join('\n');
};
let rs = fs.readFileSync(rsFile, 'utf8');
const table = (name, comment, chars) => {
  const pattern = new RegExp(`/// [^\\n]*\\npub const ${name}: &str = concat!\\(\\n[\\s\\S]*?\\n\\);`);
  if (!pattern.test(rs)) throw new Error(`han_sets.rs 里找不到 ${name}`);
  rs = rs.replace(pattern, () => `/// ${comment}，共 ${chars.length} 个\npub const ${name}: &str = concat!(\n${rsLines(chars)}\n);`);
};
table('ZH_ONLY', '只在简体中文里用的汉字', zhOnly);
table('JA_ONLY', '只在日文里用的汉字（新字体、繁体写法、和制汉字）', jaOnly);
fs.writeFileSync(rsFile, rs);
console.log(`[han-sets] → ${path.relative(process.cwd(), rsFile)}`);
