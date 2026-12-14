// 给 JLPT 词表配中文释义：原表（tanos.co.uk 的 JLPT 词表）只有英文释义，这里通过 AI 网关（ai.lettherebe.io）
// 一批一批翻成简体中文，存进 scripts/wordlists/jlpt-zh.json（键是「词|读音」），供 gen-wordlists.mjs 用。
// 已经翻好的不会再翻，中途断了重跑接着来。
//
// 用法：WR_GATEWAY_KEY=gw_... node scripts/wordlists/translate-jlpt.mjs
//   （用网关的测试密钥，别用应用自己那个：应用的每日额度是给用户留的）
// 网关在 Cloudflare 免费版上，一直快速地发长回答会把所有程序拖垮，所以一次只发一个、不开流式。

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadJlpt } from './sources.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(here, 'jlpt-zh.json');
const BATCH = 80;
const key = process.env.WR_GATEWAY_KEY;
if (!key) throw new Error('要设 WR_GATEWAY_KEY');

const done = fs.existsSync(OUT) ? JSON.parse(fs.readFileSync(OUT, 'utf8')) : {};
const words = (await loadJlpt()).filter((w) => !done[w.key]);
console.log(`还要翻 ${words.length} 个`);

const SYSTEM = [
  '你在给日语学习者做 JLPT 单词表。下面每行是「序号. 日语词（读音）: 英文释义」。',
  '给每个词写简体中文释义：',
  '- 以这个日语词本身的意思为准，英文只是参考；英文列了几个意思时挑常用的，最多三个义项，用「；」隔开；',
  '- 要短，像词典里的释义那样，不写解释、不写读音、不写词性、不加引号；',
  '- 日语词本身是汉字词、中文里同样意思的词也这么写时，照样写出来（比如「学生」写「学生」）；',
  '- 语法词（助词、接尾词、句型）写出它的作用，比如「～ごろ」写「……左右（时间）」。',
  '每行只输出「序号<TAB>中文释义」，一个词一行，不要输出别的。',
].join('\n');

async function ask(batch) {
  const lines = batch.map((w, i) => `${i + 1}. ${w.expr}（${w.reading}）: ${w.en}`).join('\n');
  const res = await fetch('https://ai.lettherebe.io/v1/chat', {
    method: 'POST',
    headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' },
    body: JSON.stringify({ system: SYSTEM, messages: [{ role: 'user', content: lines }], max_tokens: 8000, effort: 'low' }),
  });
  const body = await res.json();
  if (!res.ok) throw new Error(`${res.status} ${JSON.stringify(body.error)}`);
  const got = new Map();
  for (const line of body.text.split('\n')) {
    const m = line.match(/^\s*(\d+)[.\s]*\t\s*(.+?)\s*$/) || line.match(/^\s*(\d+)[.、:：]\s*(.+?)\s*$/);
    // 有时会多回一列：「序号<TAB>日语词<TAB>释义」，只要最后一列
    if (m) got.set(Number(m[1]), m[2].split('\t').pop().trim());
  }
  return { got, cost: body.cost_usd, provider: body.provider };
}

let cost = 0;
for (let i = 0; i < words.length; i += BATCH) {
  const batch = words.slice(i, i + BATCH);
  let tries = 0;
  for (;;) {
    try {
      const { got, cost: c, provider } = await ask(batch);
      cost += c || 0;
      let n = 0;
      batch.forEach((w, j) => {
        const zh = got.get(j + 1);
        if (zh) {
          done[w.key] = zh;
          n++;
        }
      });
      fs.writeFileSync(OUT, `${JSON.stringify(done, null, 0).replace(/","/g, '",\n"')}\n`);
      console.log(`${i + batch.length}/${words.length}  这批 ${n}/${batch.length}  ${provider}  累计 $${cost.toFixed(4)}`);
      break;
    } catch (err) {
      if (++tries >= 3) throw err;
      console.log('出错，等一会儿再试：', err.message);
      await new Promise((r) => setTimeout(r, 15000));
    }
  }
  await new Promise((r) => setTimeout(r, 3000));
}
