<div align="center">

<img src="build/icon.png" width="112" alt="While Reader 图标">

# While Reader · 弹幕背词

**让要背的单词和知识点，像弹幕一样从桌面上飘过。**<br>
不用专门抽时间背，干活间隙瞟一眼，慢慢就混了个脸熟。

<a href="https://github.com/KTTHSNMM/while-reader/releases/latest/download/WhileReader.dmg"><img src="docs/images/download-zh.svg" alt="下载 macOS 版" height="60"></a>

免费 · 背词查词都不联网 · 不用注册<br>
<sub>macOS 11 及以上 · Apple 芯片（M1 及更新） · 苹果公证过，双击就能打开</sub>

[English](README.en.md) · [官网](https://lettherebe.io/zh-cn/while-reader/) · [完整说明](docs/GUIDE.md) · [更新记录](https://github.com/KTTHSNMM/while-reader/releases) · [支持作者 ☕](#支持作者)

<br>

<img src="docs/images/zh/hero.gif" width="880" alt="单词和知识点像弹幕一样从桌面上飘过">

</div>

<br>

## 它能做什么

<table>
<tr>
<td width="50%" valign="top">

### 🫥 飘着，但不挡事

弹幕浮在所有窗口上面，鼠标点击会直接穿过去，该干嘛干嘛。频率、速度、字号、显示区域都能调；嫌吵就点菜单栏图标暂停一会儿，或者按 `⌃⌥D` 一键开关。

</td>
<td width="50%" valign="top">

### 👀 想细看就停下来

鼠标移到一条弹幕上，它就停住，展开读音、释义、例句、备注，还能点小喇叭听发音。觉得眼熟了点「已眼熟」，懒得挪鼠标就按 `⌃⌥F`。

<img src="docs/images/zh/card.png" width="360" alt="悬停时的详情卡片">

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 📚 词库现成，也能导入自己的

四级、六级、考研、雅思、托福、GRE、中考、高考，日语 N5–N1，点一下就加成一个词库。自己的单词表、Excel、PDF 词单、课堂笔记、面试题……拖进窗口或者直接粘贴就能导入。

</td>
<td width="50%" valign="top">

### 🔎 在任何应用里划词查词

在浏览器、文档、聊天软件里选中一个词，点旁边的「查」或按 `⌃⌥E`，就用 Mac 自带的词典查出释义，点星号收进「生词本」，以后也会飘成弹幕。

<img src="docs/images/zh/lookup.png" width="380" alt="划词查词的小窗">

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 🧠 真的能混熟

不是在整本词库里瞎随机，而是一小批内容反复出现；眼熟了就换新的进来。已眼熟的按遗忘曲线隔 1、2、4、7、15、30 天……回来再见一面。还有「自测」可以考考自己。

</td>
<td width="50%" valign="top">

### 📖 还能读书（Beta）

导入 EPUB，正文一句一句排成一条从屏幕上滚过去，一次只看一行，适合看大段文字容易串行、走神的人。读外文书时点一个词就查词典，日语动词变了形，会认出整个词再查，勾了日语词典就能看到原形。

</td>
</tr>
</table>

另外：能朗读（系统语音，不联网），带 Touch Bar 的 MacBook Pro 上弹幕可以飘在 Touch Bar 里，词库会自动抄一份到 iCloud 云盘给别的设备读。

<p align="center"><img src="docs/images/zh/manager.png" width="820" alt="管理窗口：词库、导入、设置"></p>

## 安装

1. [下载 WhileReader.dmg](https://github.com/KTTHSNMM/while-reader/releases/latest/download/WhileReader.dmg)
2. 打开它，把 While Reader 拖进「应用程序」
3. 打开 While Reader：会自动放进两个示例词库，弹幕马上开始飘

关掉窗口不会退出，它待在菜单栏里；点菜单栏图标可以暂停、打开管理窗口、退出。新版本出来时应用会提醒你更新。

> 划词查词第一次用时，要在「系统设置 → 隐私与安全性 → 辅助功能」里打开 While Reader（设置页里有「去授权」按钮）。<br>
> 查词查的是「词典」应用里勾上的那几本。想看中文释义，在「词典 → 设置」里勾上英汉、日汉词典，拖到最前面。

## 常见问题

<details>
<summary><b>要钱吗？要联网吗？</b></summary>

不要钱，也没有会员。背词、查词、朗读都在本机完成，不联网；只有检查新版本时会连一下网。

</details>

<details>
<summary><b>我的数据存在哪？</b></summary>

都在本机的 `~/Library/Application Support/While Reader` 里，没有账号。唯一放到别处的是你自己 iCloud 云盘里的那份副本（给你别的设备读词库用）。词库可以随时导出成 CSV / JSON。

</details>

<details>
<summary><b>Intel 芯片的 Mac 能用吗？Windows 呢？</b></summary>

现在的安装包只支持 Apple 芯片的 Mac（macOS 11 及以上）。Intel Mac 和 Windows 暂时没有。

</details>

<details>
<summary><b>导入文件支持什么格式？</b></summary>

一行一条的单词表、CSV / TSV、Excel（.xlsx）、能选中文字的 PDF、Markdown、问答格式、JSON、Anki 导出的纯文本，也可以直接粘贴。格式说明见 [完整说明](docs/GUIDE.md#导入格式)。

</details>

## 支持作者

While Reader 免费、不联网、没有广告。觉得有用的话，可以请作者喝杯咖啡 ☕

<a href="https://afdian.com/a/abac12333"><img src="https://img.shields.io/badge/%E7%88%B1%E5%8F%91%E7%94%B5-%E6%94%AF%E6%8C%81%E4%BD%9C%E8%80%85-946ce6?style=for-the-badge" alt="在爱发电支持作者"></a>
<a href="https://ko-fi.com/lettherebe"><img src="https://img.shields.io/badge/Ko--fi-Buy%20me%20a%20coffee-ff5e5b?style=for-the-badge&logo=ko-fi&logoColor=white" alt="在 Ko-fi 支持作者"></a>

爱发电可以用支付宝、微信；Ko-fi 可以用银行卡、PayPal。应用菜单栏和「设置 → 数据与关于」里也有入口。

## 从源码运行

要先装 [Rust](https://rustup.rs) 和 Node.js：

```bash
npm install
npm start
```

应用本体用 Rust 写（Tauri 2），界面是 HTML / CSS / JS。代码结构、测试、打包见 [完整说明](docs/GUIDE.md#开发)。

## 许可

[MIT](LICENSE)。内置词表的数据另有来源和许可，见 [assets/wordlists/NOTICE.md](assets/wordlists/NOTICE.md)。
