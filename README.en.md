<div align="center">

<img src="build/icon.png" width="112" alt="While Reader icon">

# While Reader

**Words you want to remember drift across your Mac’s screen, like live comments.**<br>
No study sessions. Glance at them between tasks, and they slowly become familiar.

<a href="https://github.com/KTTHSNMM/while-reader/releases/latest/download/WhileReader.dmg"><img src="docs/images/download-en.svg" alt="Download for macOS" height="60"></a>

Free · Works offline · No account<br>
<sub>macOS 11 or later · Apple silicon (M1 and newer) · Notarized by Apple</sub>

[中文](README.md) · [Website](https://lettherebe.io/en/while-reader/) · [Release notes](https://github.com/KTTHSNMM/while-reader/releases) · [Support ☕](#support-while-reader)

<br>

<img src="docs/images/en/hero.gif" width="880" alt="Japanese words with their readings drifting across a desktop">

</div>

<br>

## What it does

<table>
<tr>
<td width="50%" valign="top">

### 🫥 Always there, never in the way

The words float above every window, but clicks pass straight through them. Frequency, speed, size and screen area are all adjustable. Pause from the menu bar, or press `⌃⌥D` to toggle.

</td>
<td width="50%" valign="top">

### 👀 Hover to take a closer look

Move the mouse onto a word and it stops, showing the reading, meaning, example and notes, with a speaker button to hear it. Mark it “Familiar” when you know it, or press `⌃⌥F` without touching the mouse.

<img src="docs/images/en/card.png" width="360" alt="Detail card on hover">

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 📚 Ready-made lists, or your own

Japanese JLPT N5–N1 vocabulary, each level added in one click. Bring your own word lists, Excel sheets, PDF word lists, notes or flashcards: drop a file on the window or paste the text.

</td>
<td width="50%" valign="top">

### 🔎 Look up words in any app

Select a word in your browser, a document or a chat, then click the small button or press `⌃⌥E`. It looks the word up in your Mac’s built-in dictionaries, and one click saves it to “My words” so it starts floating by too.

<img src="docs/images/en/lookup.png" width="380" alt="Look-up popup">

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 🧠 Built to make things stick

Instead of drawing at random from a whole deck, a small batch keeps coming back until you mark it familiar; then new words rotate in. Familiar words return after 1, 2, 4, 7, 15, 30 days and longer for a quick check, and a quiz mode lets you test yourself.

</td>
<td width="50%" valign="top">

### 📖 Read books one line at a time (Beta)

Import an EPUB and its text scrolls across the screen as a single line, for anyone who loses their place in long passages. Click a word to look it up; for a conjugated Japanese verb it looks up the whole word, so a Japanese dictionary can show its dictionary form.

</td>
</tr>
</table>

Also: words can be read aloud with the system voices (offline), they can scroll along the Touch Bar on MacBook Pros that have one, and your decks are copied to iCloud Drive for other devices to read.

<p align="center"><img src="docs/images/en/manager.png" width="820" alt="The main window: decks, import, settings"></p>

## Install

1. [Download WhileReader.dmg](https://github.com/KTTHSNMM/while-reader/releases/latest/download/WhileReader.dmg)
2. Open it and drag While Reader into Applications
3. Open While Reader. Two sample decks are added and the words start floating right away

Closing the window doesn’t quit the app; it stays in the menu bar, where you can pause, open the main window or quit. The app tells you when an update is available.

> To look up words in other apps, turn on While Reader in System Settings → Privacy & Security → Accessibility the first time (Settings has a “Grant access” button).<br>
> Lookups use the dictionaries enabled in the Dictionary app. Turn on and reorder dictionaries in Dictionary → Settings to choose which ones come first.

## FAQ

<details>
<summary><b>Does it cost anything? Does it need the internet?</b></summary>

It’s free, with no membership. Floating words, lookups and read-aloud all run on your Mac without a connection; it only goes online to check for updates.

</details>

<details>
<summary><b>Where is my data?</b></summary>

On your Mac, in `~/Library/Application Support/While Reader`. There’s no account. The only copy that leaves your Mac is the one in your own iCloud Drive (used so your other devices can read your decks). You can export any deck as CSV or JSON.

</details>

<details>
<summary><b>Intel Macs? Windows?</b></summary>

The current build is for Apple silicon Macs running macOS 11 or later. There’s no Intel or Windows version yet.

</details>

<details>
<summary><b>What can I import?</b></summary>

One-per-line word lists, CSV/TSV, Excel (.xlsx), PDFs with selectable text, Markdown, Q&A text, JSON and Anki plain-text exports, or just paste. Details are in the [full guide](docs/GUIDE.md#导入格式) (Chinese).

</details>

## Support While Reader

While Reader is free, offline and ad-free. If it helps you, you can buy the author a coffee ☕

<a href="https://ko-fi.com/lettherebe"><img src="https://img.shields.io/badge/Ko--fi-Buy%20me%20a%20coffee-ff5e5b?style=for-the-badge&logo=ko-fi&logoColor=white" alt="Support on Ko-fi"></a>

You’ll also find it in the app’s menu bar and in Settings → Data & about.

## Run from source

Install [Rust](https://rustup.rs) and Node.js, then:

```bash
npm install
npm start
```

The app is written in Rust (Tauri 2) with an HTML/CSS/JS interface. Architecture, tests and packaging are described in the [full guide](docs/GUIDE.md#开发) (Chinese).

## License

[MIT](LICENSE). The built-in word lists come from other sources under their own licenses; see [assets/wordlists/NOTICE.md](assets/wordlists/NOTICE.md).
