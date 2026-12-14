// 读书时查词：阅读带旁边的小窗（src-tauri/src/lookup.rs）、读书页的「正文」（renderer/manager/book-view.js）里装着一个查词页面，
// 把一段文字交给它，它负责分词、点词圈词查词、收藏生词。页面有两种（设置里的 lookupSource）：
//   - ai（名字是历史原因）：While Reader 自带的（renderer/lookup/），查 macOS 自带的词典，收藏进「书名 生词」词库。默认用它，什么都不用另开；
//   - player：「课堂播放器」的查词页面（它的服务在本机 5177 端口，页面是 reader.html），要开着播放器。
// 两种页面说的是同一套消息（协议见播放器那边的 docs/查词页面.md；自带的页面多了 explain（查词典）/ save，见下面的 readerMessage）。
// 这里是两边共用的纯逻辑：地址、消息的校验、小窗摆在哪。Rust 那边（wr_core::lookup）有同名的一份，两边要一致。

/** 自带的查词页面在应用里的位置（地址是 tauri://localhost 加上它） */
export const OWN_LOOKUP_PATH = '/renderer/lookup/index.html';
/** 课堂播放器的查词页面 */
export const PLAYER_LOOKUP_PATH = '/reader.html';

/** 播放器的服务默认在这里 */
export const LOOKUP_ORIGIN = 'http://localhost:5177';

/** 打开播放器（把它的服务启动起来）用的链接，由「课堂播放器.app」接管 */
export const LOOKUP_START_LINK = 'lecture-player://start';

/** 只认本机的地址：http://localhost:端口（管理窗口只许嵌这样的页面）。别的一律退回默认的。 */
export function cleanLookupOrigin(value) {
  const text = typeof value === 'string' ? value.trim().replace(/\/+$/, '') : '';
  return /^http:\/\/localhost:\d{2,5}$/.test(text) ? text : LOOKUP_ORIGIN;
}

/** 这个地址是不是查词页面（origin 上的 path，默认是播放器的 /reader.html）。窗口、框架里只许装它。 */
export function isLookupPage(origin, url, path = PLAYER_LOOKUP_PATH) {
  try {
    const parsed = new URL(url);
    // 不用 parsed.origin：tauri:// 这种不是 http 的地址，按标准它的 origin 是 'null'
    return `${parsed.protocol}//${parsed.host}` === origin && parsed.pathname === path;
  } catch {
    return false;
  }
}

/**
 * 查词页面的地址。
 * @param {string} origin
 * @param {'strip' | 'page'} mode strip：阅读带旁边的小窗，只有眼前这一两句；page：一整章
 * @param {{ theme?: string, bare?: boolean, path?: string }} [options] bare：不画底色，透出外面的底（嵌在自己页面里时用）；
 *   path：哪个页面，默认是播放器的
 */
export function lookupPageUrl(origin, mode, { theme, bare = false, path = PLAYER_LOOKUP_PATH } = {}) {
  const query = new URLSearchParams({ mode: mode === 'strip' ? 'strip' : 'page' });
  if (bare) query.set('bg', 'none');
  if (theme) query.set('theme', theme);
  return `${origin}${path}?${query}`;
}

/** 阅读带的底色对应查词页面的哪套配色：深色底配深色，米色底配护眼的暖色，不要底的跟系统。 */
export function stripTheme(bookTheme) {
  return bookTheme === 'dark' ? 'dark' : bookTheme === 'cream' ? 'eye' : 'auto';
}

/**
 * 小窗里句子的字号：跟着阅读带的字号走——把带子调得很大的人，小窗里的字也要大一些才看得清、点得准。
 * 不照搬带子的字号：小窗里要放下整句话和解释卡片。
 */
export function stripFontSize(bookFontSize) {
  const size = Number(bookFontSize);
  return Number.isFinite(size) ? Math.round(Math.min(30, Math.max(19, size * 0.55))) : 19;
}

/**
 * 查词页面发来的消息，核对成我们认得的样子；不认得的返回 null。
 * 页面可能是别的程序的，发来什么都不能直接用。
 * explain（查词典）、save（收藏）只有自带的页面会发：这里只核对编号，内容原样放在 data 里，交给 Rust 那边逐项核对（wr_core::save）。
 * @returns {{ type: 'ready' | 'close' | 'down' | 'up' } | { type: 'size', height: number } | { type: 'busy', busy: boolean } | { type: 'read-from', para: number }
 *   | { type: 'explain' | 'save', id: string, data: object } | null}
 */
export function readerMessage(data) {
  if (!data || typeof data !== 'object' || data.from !== 'reader') return null;
  const { type } = data;
  if (type === 'ready' || type === 'close' || type === 'down' || type === 'up') return { type };
  if (type === 'size') {
    const height = Number(data.height);
    return Number.isFinite(height) && height >= 0 ? { type, height: Math.min(4000, Math.ceil(height)) } : null;
  }
  if (type === 'busy') return { type, busy: data.busy === true };
  if (type === 'read-from') return Number.isInteger(data.para) && data.para >= 0 ? { type, para: data.para } : null;
  if (type === 'explain' || type === 'save') return typeof data.id === 'string' && /^[A-Za-z0-9_-]{1,40}$/.test(data.id) ? { type, id: data.id, data } : null;
  return null;
}

/** 小窗和阅读带之间、小窗和屏幕边缘之间留的空 */
const LOOKUP_GAP = 10;
const LOOKUP_MARGIN = 12;
const LOOKUP_MIN_HEIGHT = 64;

/**
 * 查词小窗摆在哪。阅读带在屏幕上方、中间时放在带子下面；在下方时放在上面（内容变高时窗口往上长）。
 * 水平方向跟着光标走——带子横贯整块屏幕，人看的是光标附近那一截。
 * @param {{
 *   area: { x: number, y: number, width: number, height: number },   这块屏幕的可用区域（屏幕坐标）
 *   band: { top: number, bottom: number },                           阅读带在这块区域里的上下边
 *   height: number,                                                  页面内容有多高
 *   cursorX: number,                                                 光标的横坐标（屏幕坐标）
 *   below?: boolean,                                                 放在带子下面还是上面；不给就哪边地方大放哪边
 * }} options
 * @returns {{ x: number, y: number, width: number, height: number, below: boolean }}
 */
export function placeLookup({ area, band, height, cursorX, below }) {
  const width = Math.round(Math.min(720, Math.max(360, area.width * 0.5), area.width - LOOKUP_MARGIN * 2));
  const spaceBelow = area.height - band.bottom - LOOKUP_GAP - LOOKUP_MARGIN;
  const spaceAbove = band.top - LOOKUP_GAP - LOOKUP_MARGIN;
  const under = below ?? spaceBelow >= spaceAbove;
  const room = Math.max(LOOKUP_MIN_HEIGHT, under ? spaceBelow : spaceAbove);
  const tall = Math.round(Math.min(room, Math.max(LOOKUP_MIN_HEIGHT, height)));
  const left = Math.min(area.x + area.width - width - LOOKUP_MARGIN, Math.max(area.x + LOOKUP_MARGIN, cursorX - width / 2));
  const top = under ? area.y + band.bottom + LOOKUP_GAP : area.y + band.top - LOOKUP_GAP - tall;
  return { x: Math.round(left), y: Math.round(Math.max(area.y + LOOKUP_MARGIN, top)), width, height: tall, below: under };
}
