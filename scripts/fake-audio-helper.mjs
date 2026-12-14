#!/usr/bin/env node
// 自检用：冒充声音检测小助手（crates/wr-audio）。WR_FAKE_AUDIO_FILE 指向的文件里写着一行 JSON（小助手会报的那种），
// 这里每 100 毫秒看一眼，内容变了就原样输出。这样自检时不用真的放声音。标准输入关掉就退出。
import fs from 'node:fs';

const file = process.env.WR_FAKE_AUDIO_FILE;
let last = null;
setInterval(() => {
  let text = '';
  try {
    text = fs.readFileSync(file, 'utf8').trim();
  } catch {
    return;
  }
  if (text && text !== last) {
    last = text;
    process.stdout.write(`${text}\n`);
  }
}, 100);
process.stdin.on('end', () => process.exit(0));
process.stdin.resume();
