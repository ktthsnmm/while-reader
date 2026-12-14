// ECDICT 里有一百多个考试词只有专业释义（「download：[计] 卸载」「laptop：[计] 膝上型的」）或者只有缩写的意思。
// 这些词通过 AI 网关重新要一个日常的中文释义，存进 scripts/wordlists/english-fix.json，gen-wordlists.mjs 拿它覆盖。
// 用法：WR_GATEWAY_KEY=gw_... node scripts/wordlists/fix-english.mjs（用网关的测试密钥）

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadEcdict, needsFix } from './sources.mjs';

const OUT = path.join(path.dirname(fileURLToPath(import.meta.url)), 'english-fix.json');
const key = process.env.WR_GATEWAY_KEY;
if (!key) throw new Error('要设 WR_GATEWAY_KEY');

const rows = (await loadEcdict()).filter((r) => needsFix(r.translation));
const done = fs.existsSync(OUT) ? JSON.parse(fs.readFileSync(OUT, 'utf8')) : {};
const todo = rows.filter((r) => !done[r.word]);
console.log(`要补 ${todo.length} 个`);

const SYSTEM = [
  '你在给中国学生做英语考试词表（四六级、考研、雅思、托福、GRE）。下面每行是「序号. 英文词」。',
  '给每个词写它在日常和考试里最常用的中文释义，格式像词典：「词性. 义项；义项」，可以有两个词性，用空格隔开，比如「n. 笔记本电脑」「v. 下载 n. 下载」。',
  '义项最多三个，不写解释。专有名词（地名、人名）写「n. 」加中文名。',
  '每行只输出「序号<TAB>释义」，不要输出别的。',
].join('\n');

for (let i = 0; i < todo.length; i += 80) {
  const batch = todo.slice(i, i + 80);
  const res = await fetch('https://ai.lettherebe.io/v1/chat', {
    method: 'POST',
    headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      system: SYSTEM,
      messages: [{ role: 'user', content: batch.map((r, j) => `${j + 1}. ${r.word}`).join('\n') }],
      max_tokens: 8000,
    }),
  });
  const body = await res.json();
  if (!res.ok) throw new Error(`${res.status} ${JSON.stringify(body.error)}`);
  for (const line of body.text.split('\n')) {
    const m = line.match(/^\s*(\d+)[.\s]*\t\s*(.+?)\s*$/);
    const row = m && batch[Number(m[1]) - 1];
    if (row) done[row.word] = m[2].split('\t').pop().trim();
  }
  fs.writeFileSync(OUT, `${JSON.stringify(done, null, 1)}\n`);
  console.log(`${Math.min(i + 80, todo.length)}/${todo.length}，$${body.cost_usd}`);
  await new Promise((r) => setTimeout(r, 3000));
}
