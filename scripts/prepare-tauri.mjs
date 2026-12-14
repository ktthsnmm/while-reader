// 打包 / 开发前的准备（tauri.conf.json 里的 beforeBuildCommand / beforeDevCommand 会跑它）：
//   1. 把页面要用的 pdf.js（导入 PDF 时才加载）抄到 src/vendor/pdfjs/：页面只能读打进应用里的文件，读不到 node_modules
//   2. 编译两个小助手（Touch Bar、声音检测），放到 src-tauri/binaries/<名字>-<目标平台>，打包时会放进 .app 里
//
//   node scripts/prepare-tauri.mjs          打包用（小助手用 release 编译）
//   node scripts/prepare-tauri.mjs --dev    开发用（debug 编译，快）

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const root = path.join(import.meta.dirname, '..');
const dev = process.argv.includes('--dev');
const log = (message) => console.log(`[prepare] ${message}`);

// ───── pdf.js ─────
const pdfjs = path.join(root, 'node_modules', 'pdfjs-dist');
const vendor = path.join(root, 'src', 'vendor', 'pdfjs');
if (!fs.existsSync(pdfjs)) {
  console.error('[prepare] 没找到 node_modules/pdfjs-dist，先跑一次 npm install');
  process.exit(1);
}
fs.rmSync(vendor, { recursive: true, force: true });
fs.mkdirSync(path.join(vendor, 'build'), { recursive: true });
for (const file of ['pdf.min.mjs', 'pdf.worker.min.mjs']) fs.copyFileSync(path.join(pdfjs, 'build', file), path.join(vendor, 'build', file));
for (const dir of ['cmaps', 'standard_fonts', 'wasm']) {
  if (fs.existsSync(path.join(pdfjs, dir))) fs.cpSync(path.join(pdfjs, dir), path.join(vendor, dir), { recursive: true });
}
log('pdf.js 已抄到 src/vendor/pdfjs');

// ───── 小助手 ─────
const triple = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (\S+)$/m)[1];
const bins = path.join(root, 'src-tauri', 'binaries');
fs.mkdirSync(bins, { recursive: true });
const profile = dev ? 'debug' : 'release';
const helpers = ['wr-audio', 'wr-touchbar'].filter((name) => fs.existsSync(path.join(root, 'crates', name, 'Cargo.toml')));
if (helpers.length) {
  execFileSync('cargo', ['build', ...(dev ? [] : ['--release']), ...helpers.flatMap((name) => ['-p', name])], { cwd: root, stdio: 'inherit' });
}
for (const name of ['wr-audio', 'wr-touchbar']) {
  const built = helpers.includes(name) ? path.join(root, 'target', profile, name) : path.join(root, 'native', 'bin', name);
  if (!helpers.includes(name)) {
    // 还没有 Rust 版的：用原来的 C / Objective-C 版
    execFileSync('node', [path.join(root, 'scripts', 'build-native.mjs')], { cwd: root, stdio: 'inherit' });
  }
  if (!fs.existsSync(built)) {
    console.error(`[prepare] 没编译出 ${name}`);
    process.exit(1);
  }
  fs.copyFileSync(built, path.join(bins, `${name}-${triple}`));
  fs.chmodSync(path.join(bins, `${name}-${triple}`), 0o755);
  log(`${name} → src-tauri/binaries/${name}-${triple}${helpers.includes(name) ? '' : '（原来的版本）'}`);
}
