// 设置的默认值与校验。主进程、渲染进程、单元测试共用，所以这里不能依赖 Electron 或 DOM。

export const REGIONS = ['top-quarter', 'top-half', 'full', 'bottom-half', 'bottom-quarter'];
export const STYLES = ['pill', 'outline'];
// 弹幕怎么动：scroll 从右往左飘；bounce 像老 DVD 待机画面那样在屏幕里弹来弹去，每碰一次边换一个词
export const MOTIONS = ['scroll', 'bounce'];
export const COLOR_MODES = ['deck', 'white', 'random'];
export const CONTENT_MODES = ['both', 'front', 'reveal'];
export const PICK_MODES = ['familiarize', 'random'];
export const DISPLAY_MODES = ['all', 'primary'];
// 弹幕往哪儿飘：屏幕、Touch Bar（只有带 Touch Bar 的 Mac 才有这一项），或者两边都飘
export const TARGETS = ['screen', 'touchbar', 'both'];
// 朗读用哪种语音：系统自带的，还是在线的（更自然，但要联网，文字会发给在线服务）
export const VOICE_ENGINES = ['system', 'online'];
// 读书时查词用哪个：ai = While Reader 自带的查词页面（查系统词典；名字是历史原因）；player = 课堂播放器的查词页面（要开着播放器）
export const LOOKUP_SOURCES = ['ai', 'player'];
/** 界面语言（见 shared/i18n.js）。没有这一项的旧设置按中文算 */
export const UI_LANGUAGES = ['zh', 'en'];
// 读书（Beta）：阅读带在屏幕的哪里、什么底色、什么字体
export const BOOK_POSITIONS = ['top', 'middle', 'bottom'];
export const BOOK_THEMES = ['dark', 'cream', 'clear'];
export const BOOK_FONTS = ['system', 'rounded', 'hand'];

// 「读之前先提示一句」的默认提示语：弹幕刚出现时随机说一句，提醒自己先回想，再听答案
export const DEFAULT_CUES = Object.freeze([
  '注意咯。',
  '听好咯。',
  '接下来这个词你会吗？',
  '这个还记得吗？',
  '先想一想，再听答案。',
  '来，看这个。',
  '考考你。',
  '这个怎么读？',
]);
const MAX_CUE_TEXT = 2000;

// 词库颜色，也是「彩色随机」模式的调色板
export const DECK_COLORS = [
  '#34d399', '#60a5fa', '#fbbf24', '#f472b6',
  '#a78bfa', '#fb923c', '#22d3ee', '#f87171',
];

export const DEFAULT_SETTINGS = Object.freeze({
  enabled: true,
  target: 'screen',
  // 节奏
  intervalSec: 6, // 平均多少秒飘出一条
  oneAtATime: false, // 上一条完全飘出去了，下一条才出来（屏幕上一次只有一条）
  motion: 'scroll', // 见 MOTIONS；弹来弹去时屏幕上只有一条，「出现频率」不管用，碰到边就换词
  waitForSpeech: false, // 上一条读完了，下一条才出来（要开着「出现时自动朗读」）
  speed: 70, // 像素/秒
  region: 'full',
  displays: 'all',
  // 外观
  style: 'pill',
  fontSize: 24,
  opacity: 0.85,
  colorMode: 'deck',
  content: 'both',
  maxChars: 60, // 弹幕上「背面」最多显示多少字，完整内容悬停可见
  showReading: true, // 正面后面跟着显示读音（假名 / 音标）
  showExample: true, // 有例句的卡片在弹幕下面多显示一行例句
  // 朗读
  voiceEngine: 'system',
  speakOnAppear: false, // 弹幕出现时自动读
  speakCue: false, // 自动朗读之前先说一句提示语
  quietWhenAudio: false, // 别的应用在放声音（音乐、视频）时不自动朗读
  quietWhenMic: true, // 麦克风在用（开会、听写、录音）时不朗读：自动朗读和悬停朗读都停
  audioIgnore: '', // 放声音那一条里不算在内的应用，一行一个
  micIgnore: '', // 麦克风那一条里不算在内的应用，一行一个
  cueText: DEFAULT_CUES.join('\n'), // 提示语，一行一句
  speakOnHover: false, // 鼠标停到弹幕上时读
  speakBack: false, // 读完单词接着读释义（用释义自己的语言）
  speakExample: false, // 读完单词接着读例句
  speakExampleTranslation: false, // 读完例句原文接着读翻译（用翻译自己的语言）
  speakRepeat: false, // 释义、例句都读完之后，把单词再读几遍
  speakRepeatTimes: 2, // 再读几遍
  speakRate: 1, // 语速倍率
  speakVolume: 0.8,
  // 记忆策略
  mode: 'familiarize',
  poolSize: 20, // 未眼熟的里面同时有多少条在轮换
  revive: true, // 已眼熟的内容按艾宾浩斯遗忘曲线「返生」：隔 1、2、4、7、15、30 天……变回未眼熟、回到轮换池里
  // 交互与系统
  hover: true,
  idlePauseMin: 5, // 无操作多少分钟后暂停，0 表示不暂停
  shortcutToggle: 'Control+Alt+D',
  shortcutFamiliar: 'Control+Alt+F', // 把刚飘过的那条弹幕标成已眼熟（再按一次撤销）；空字符串 = 不设
  launchAtLogin: false,
  hideFromCapture: false,
  // 读书（Beta）：书的正文一句一句排成一条，从屏幕上滚过去。外观和节奏单独设，不跟着词库弹幕走
  bookFontSize: 34,
  bookRate: 220, // 每分钟滚过多少个字（全角字的宽度；英文大约三个字宽一个词）
  bookChunk: 30, // 一条大约最多多少字，太长的句子在逗号处拆开
  bookPosition: 'bottom',
  bookTheme: 'dark', // dark 深色底白字；cream 米色底深色字（不刺眼）；clear 没有底、只有描边的字
  bookFont: 'system',
  bookSpacing: 0.06, // 字和字之间多空出多少（单位是字宽）
  bookWordGap: false, // 中文、日文按词空开（西文本来就有空格）
  bookEmphasis: false, // 每个词开头加粗
  bookAlternate: true, // 相邻两句颜色略有不同，容易看出一句到哪儿结束
  bookRuby: true, // 显示注音（日语书里标在汉字上的假名）
  bookSpeak: false, // 跟读：滚到哪句读哪句，读完了下一句才出来
  bookIdleMin: 10, // 读书时这么久没有任何操作，先问一声「还在读吗」，没反应就暂停；0 表示不管
  bookLookup: true, // 鼠标在阅读带上停住时，在带子旁边开一个查词小窗（要开着「悬停时暂停」）
  lookupSource: 'ai', // 查词用哪个（见 LOOKUP_SOURCES）：默认自带的，不用另开课堂播放器
  shortcutBookToggle: 'Control+Alt+R', // 开始 / 暂停读书
  shortcutBookBack: 'Control+Alt+,', // 后退一句
  shortcutBookForward: 'Control+Alt+.', // 前进一句
  selectButton: true, // 划词查词：在别的应用里用鼠标选中文字后冒出小按钮
  shortcutLookup: 'Control+Alt+E', // 划词查词：查选中的内容
  uiLanguage: 'zh', // 界面语言：zh 简体中文，en 英文；第一次启动时按系统语言定，改了要重启才生效
});

// 全局快捷键：名字 → 存在设置里的哪一项
export const SHORTCUT_SETTINGS = Object.freeze({
  toggle: 'shortcutToggle',
  familiar: 'shortcutFamiliar',
  bookToggle: 'shortcutBookToggle',
  bookBack: 'shortcutBookBack',
  bookForward: 'shortcutBookForward',
  lookup: 'shortcutLookup',
});

// 这些设置变了，屏幕上正在滚的书要按新的样子重新排
export const BOOK_LAYOUT_SETTINGS = Object.freeze([
  'bookFontSize',
  'bookRate',
  'bookChunk',
  'bookPosition',
  'bookFont',
  'bookSpacing',
  'bookWordGap',
  'bookEmphasis',
  'bookRuby',
]);

// Electron accelerator 的形状："Control+Alt+D"、"Command+Shift+F5" 之类。
// 设置文件可能被手改，写错的快捷键不能原样交给 Electron（菜单和全局快捷键都会用到它）。
const ACCELERATOR_RE =
  /^(?:(?:Command|Cmd|Control|Ctrl|CommandOrControl|CmdOrCtrl|Alt|Option|AltGr|Shift|Super|Meta)\+)*(?:[A-Z0-9]|F\d{1,2}|Space|Tab|Enter|Backspace|Delete|Up|Down|Left|Right|Home|End|PageUp|PageDown|[-=[\]\\;',./`])$/;

function num(value, min, max, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, n));
}

function oneOf(value, allowed, fallback) {
  return allowed.includes(value) ? value : fallback;
}

function bool(value, fallback) {
  return typeof value === 'boolean' ? value : fallback;
}

// 空字符串 = 用户清除了快捷键
function shortcut(value, fallback) {
  return value === '' || ACCELERATOR_RE.test(value) ? value : fallback;
}

/** 把任意来源（磁盘、IPC）的设置对象规整成合法设置，缺失或非法的字段回落到默认值。 */
export function sanitizeSettings(raw) {
  const d = DEFAULT_SETTINGS;
  const s = raw && typeof raw === 'object' ? raw : {};
  return {
    enabled: typeof s.enabled === 'boolean' ? s.enabled : d.enabled,
    target: oneOf(s.target, TARGETS, d.target),
    intervalSec: num(s.intervalSec, 1, 180, d.intervalSec),
    oneAtATime: bool(s.oneAtATime, d.oneAtATime),
    motion: oneOf(s.motion, MOTIONS, d.motion),
    waitForSpeech: bool(s.waitForSpeech, d.waitForSpeech),
    speed: Math.round(num(s.speed, 20, 400, d.speed)),
    region: oneOf(s.region, REGIONS, d.region),
    displays: oneOf(s.displays, DISPLAY_MODES, d.displays),
    style: oneOf(s.style, STYLES, d.style),
    fontSize: Math.round(num(s.fontSize, 12, 72, d.fontSize)),
    opacity: num(s.opacity, 0.1, 1, d.opacity),
    colorMode: oneOf(s.colorMode, COLOR_MODES, d.colorMode),
    content: oneOf(s.content, CONTENT_MODES, d.content),
    maxChars: Math.round(num(s.maxChars, 10, 300, d.maxChars)),
    showReading: bool(s.showReading, d.showReading),
    showExample: bool(s.showExample, d.showExample),
    voiceEngine: oneOf(s.voiceEngine, VOICE_ENGINES, d.voiceEngine),
    speakOnAppear: bool(s.speakOnAppear, d.speakOnAppear),
    speakCue: bool(s.speakCue, d.speakCue),
    quietWhenAudio: bool(s.quietWhenAudio, d.quietWhenAudio),
    quietWhenMic: bool(s.quietWhenMic, d.quietWhenMic),
    audioIgnore: typeof s.audioIgnore === 'string' ? s.audioIgnore.slice(0, 2000) : d.audioIgnore,
    micIgnore: typeof s.micIgnore === 'string' ? s.micIgnore.slice(0, 2000) : d.micIgnore,
    cueText: typeof s.cueText === 'string' ? s.cueText.slice(0, MAX_CUE_TEXT) : d.cueText,
    speakOnHover: bool(s.speakOnHover, d.speakOnHover),
    speakBack: bool(s.speakBack, d.speakBack),
    speakExample: bool(s.speakExample, d.speakExample),
    speakExampleTranslation: bool(s.speakExampleTranslation, d.speakExampleTranslation),
    speakRepeat: bool(s.speakRepeat, d.speakRepeat),
    speakRepeatTimes: Math.round(num(s.speakRepeatTimes, 1, 5, d.speakRepeatTimes)),
    speakRate: Math.round(num(s.speakRate, 0.5, 1.5, d.speakRate) * 20) / 20,
    speakVolume: Math.round(num(s.speakVolume, 0, 1, d.speakVolume) * 20) / 20,
    mode: oneOf(s.mode, PICK_MODES, d.mode),
    poolSize: Math.round(num(s.poolSize, 3, 200, d.poolSize)),
    revive: bool(s.revive, d.revive),
    hover: typeof s.hover === 'boolean' ? s.hover : d.hover,
    idlePauseMin: Math.round(num(s.idlePauseMin, 0, 240, d.idlePauseMin)),
    shortcutToggle: shortcut(s.shortcutToggle, d.shortcutToggle),
    shortcutFamiliar: shortcut(s.shortcutFamiliar, d.shortcutFamiliar),
    launchAtLogin: typeof s.launchAtLogin === 'boolean' ? s.launchAtLogin : d.launchAtLogin,
    hideFromCapture: typeof s.hideFromCapture === 'boolean' ? s.hideFromCapture : d.hideFromCapture,
    bookFontSize: Math.round(num(s.bookFontSize, 16, 96, d.bookFontSize)),
    bookRate: Math.round(num(s.bookRate, 40, 900, d.bookRate)),
    bookChunk: Math.round(num(s.bookChunk, 10, 80, d.bookChunk)),
    bookPosition: oneOf(s.bookPosition, BOOK_POSITIONS, d.bookPosition),
    bookTheme: oneOf(s.bookTheme, BOOK_THEMES, d.bookTheme),
    bookFont: oneOf(s.bookFont, BOOK_FONTS, d.bookFont),
    bookSpacing: Math.round(num(s.bookSpacing, 0, 0.4, d.bookSpacing) * 100) / 100,
    bookWordGap: bool(s.bookWordGap, d.bookWordGap),
    bookEmphasis: bool(s.bookEmphasis, d.bookEmphasis),
    bookAlternate: bool(s.bookAlternate, d.bookAlternate),
    bookRuby: bool(s.bookRuby, d.bookRuby),
    bookSpeak: bool(s.bookSpeak, d.bookSpeak),
    bookIdleMin: Math.round(num(s.bookIdleMin, 0, 240, d.bookIdleMin)),
    bookLookup: bool(s.bookLookup, d.bookLookup),
    lookupSource: oneOf(s.lookupSource, LOOKUP_SOURCES, d.lookupSource),
    shortcutBookToggle: shortcut(s.shortcutBookToggle, d.shortcutBookToggle),
    shortcutBookBack: shortcut(s.shortcutBookBack, d.shortcutBookBack),
    shortcutBookForward: shortcut(s.shortcutBookForward, d.shortcutBookForward),
    selectButton: bool(s.selectButton, d.selectButton),
    shortcutLookup: shortcut(s.shortcutLookup, d.shortcutLookup),
    uiLanguage: oneOf(s.uiLanguage, UI_LANGUAGES, d.uiLanguage),
  };
}

// 条目的学习状态。给用户看的只有两种：未眼熟、已眼熟，由用户自己标。
// 未眼熟在内部分成「还没轮到」（NEW）和「正在轮换池里」（LEARNING），只是为了记住轮换池里有谁。
export const STATE = Object.freeze({ NEW: 0, LEARNING: 1, FAMILIAR: 2 });
export const STATE_LABELS = ['未眼熟', '未眼熟', '已眼熟'];
