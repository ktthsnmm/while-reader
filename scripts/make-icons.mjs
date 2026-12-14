// 生成应用图标和菜单栏图标：npm run icons
// 下面的 SVG 是图标的原稿，用 resvg 画成 PNG；应用图标再交给 `tauri icon` 生成打包要用的那几种尺寸（含 .icns）。

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { Resvg } from '@resvg/resvg-js';

const root = path.join(import.meta.dirname, '..');

const appIcon = (viewBox) => `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#2d303b"/>
      <stop offset="1" stop-color="#15161b"/>
    </linearGradient>
    <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%">
      <feDropShadow dx="0" dy="10" stdDeviation="16" flood-color="#000" flood-opacity="0.28"/>
    </filter>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#bg)" filter="url(#shadow)"/>
  <rect x="101.5" y="101.5" width="821" height="821" rx="184.5" fill="none" stroke="#fff" stroke-opacity="0.09" stroke-width="3"/>
  <rect x="214" y="292" width="356" height="104" rx="52" fill="#ffffff"/>
  <rect x="606" y="326" width="140" height="36" rx="18" fill="#ffffff" opacity="0.24"/>
  <rect x="778" y="326" width="56" height="36" rx="18" fill="#ffffff" opacity="0.12"/>
  <rect x="350" y="460" width="472" height="104" rx="52" fill="#34d399"/>
  <rect x="262" y="628" width="300" height="104" rx="52" fill="#fbbf24"/>
  <rect x="598" y="662" width="124" height="36" rx="18" fill="#fbbf24" opacity="0.3"/>
  <rect x="754" y="662" width="52" height="36" rx="18" fill="#fbbf24" opacity="0.15"/>
</svg>`;

const trayIcon = (opacity) => `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18">
  <g fill="#000" opacity="${opacity}">
    <rect x="1" y="3" width="9" height="3" rx="1.5"/>
    <rect x="6.5" y="7.5" width="10.5" height="3" rx="1.5"/>
    <rect x="3" y="12" width="8" height="3" rx="1.5"/>
  </g>
</svg>`;

const outputs = [
  // 应用图标的原图：`tauri icon` 从它生成 src-tauri/icons/ 下面的几种尺寸
  { file: 'build/icon.png', svg: appIcon('0 0 1024 1024'), size: 1024 },
  // macOS 菜单栏：模板图（纯黑 + 透明度），系统按明暗自动着色
  { file: 'assets/tray/trayTemplate.png', svg: trayIcon(1), size: 18 },
  { file: 'assets/tray/trayTemplate@2x.png', svg: trayIcon(1), size: 36 },
  { file: 'assets/tray/trayOffTemplate.png', svg: trayIcon(0.38), size: 18 },
  { file: 'assets/tray/trayOffTemplate@2x.png', svg: trayIcon(0.38), size: 36 },
];

for (const { file, svg, size } of outputs) {
  const png = new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().asPng();
  const target = path.join(root, file);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, png);
  console.log(`${file}  ${size}×${size}`);
}

// 打包要的应用图标：只取 tauri.conf.json 里列着的那几个，`tauri icon` 生成的别的平台的图标不要
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wr-icons-'));
execFileSync('npx', ['tauri', 'icon', path.join(root, 'build', 'icon.png'), '-o', tmp], { cwd: root, stdio: 'ignore' });
for (const name of ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.icns', 'icon.png']) {
  fs.copyFileSync(path.join(tmp, name), path.join(root, 'src-tauri', 'icons', name));
  console.log(`src-tauri/icons/${name}`);
}
fs.rmSync(tmp, { recursive: true, force: true });
