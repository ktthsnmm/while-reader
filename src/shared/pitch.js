// 日语音调（アクセント）。卡片上可以带一个 accent 字段：「0」「3」，或者有几种读法时「3,0」（最常用的在前）。
// 数字的意思：0 = 平板型（不下降），n = 读到第 n 拍之后下降。
// 显示时在读音上画出来：高的拍上面一条线，下降的地方一个向下的小钩，后面跟圈着的数字。

const KANA_ONLY = /^[ぁ-ゖァ-ヺー]+$/;
const SMALL = /[ゃゅょぁぃぅぇぉゎャュョァィゥェォヮ]/;
const CIRCLED = '⓪①②③④⑤⑥⑦⑧⑨⑩';

/** 规整成「3」「3,0」这样的字符串；不合法的（包括没填）返回空字符串。数字和字符串都收 */
export function cleanAccent(value) {
  const text = (typeof value === 'number' ? String(value) : typeof value === 'string' ? value : '').replace(/[\s，、]+/g, (m) => (/[，、]/.test(m) ? ',' : ''));
  if (!/^\d{1,2}(,\d{1,2}){0,3}$/.test(text)) return '';
  return [...new Set(text.split(',').map(Number))].join(',');
}

/** 把假名读音拆成拍：拗音的小假名（きょ）和前一个假名算一拍，「っ」「ん」「ー」各算一拍 */
export function morae(kana) {
  const out = [];
  for (const ch of String(kana ?? '')) {
    if (SMALL.test(ch) && out.length) out[out.length - 1] += ch;
    else out.push(ch);
  }
  return out;
}

/** 圈码数字：「3,0」→「③⓪」；没有音调返回空字符串 */
export function accentLabel(accent) {
  const clean = cleanAccent(accent);
  return clean ? clean.split(',').map((n) => CIRCLED[n] || `[${n}]`).join('') : '';
}

/**
 * 读音按拍拆开，标出每一拍的高低（画的是最常用的那种读法）。
 * 没有音调、读音不是纯假名、或者音调和拍数对不上时返回 null：那就照常只显示读音。
 * @returns {Array<{ text: string, high: boolean, drop: boolean }> | null}
 */
export function pitchBeats(reading, accent) {
  const clean = cleanAccent(accent);
  const text = String(reading ?? '').trim();
  if (!clean || !KANA_ONLY.test(text)) return null;
  const n = Number(clean.split(',')[0]);
  const beats = morae(text);
  if (n > beats.length) return null;
  // 平板型：第一拍低，后面都高。其余：第一拍到下降处为高（頭高型只有第一拍高），之后都低
  return beats.map((beat, i) => ({ text: beat, high: n === 0 ? i > 0 : n === 1 ? i === 0 : i > 0 && i < n, drop: i === n - 1 }));
}

/**
 * 给页面用：往 el 里填读音。有音调就一拍一个 <span>（高的带 hi，下降处带 drop），最后跟一个圈码数字；没有就只是文字。
 * @param {HTMLElement} el
 */
export function fillReading(el, reading, accent) {
  const beats = pitchBeats(reading, accent);
  if (!beats) {
    el.textContent = reading;
    return el;
  }
  el.classList.add('pitch');
  el.replaceChildren(
    ...beats.map((beat) => {
      const span = document.createElement('span');
      span.className = `${beat.high ? 'hi' : 'lo'}${beat.drop ? ' drop' : ''}`;
      span.textContent = beat.text;
      return span;
    }),
  );
  const num = document.createElement('span');
  num.className = 'pitch-num';
  num.textContent = accentLabel(accent);
  el.append(num);
  return el;
}

// ---------- 读音标在词的上面（振假名、音标） ----------

const MARKS = /[〜～…・\s]/g;
const STEPS_MAX = 5000;
const HAN_RUN = /([\p{Script=Han}々〆ヶ]+)/u;
/** 片假名当平假名比（长度不变） */
const hira = (text) => text.replace(/[ァ-ヶ]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0x60));
const fold = (text) => hira(text.toLowerCase());

/**
 * 读音分给一段段：假名段要原样对上，汉字段每个字至少分到一个假名。返回每段在读音里的 [开始, 结束]。
 * 有几种分法时（手に汗握る 里有两个「に」）取各个汉字分得最匀的那种；一样匀（物の怪：も|のけ、もの|け）就别猜，返回 null。
 */
function splitReading(runs, sound) {
  const found = [];
  let steps = 0;
  const walk = (i, at, cuts, uneven) => {
    // 长词配上对不上的读音，分法多到试不完：试这么多次还没完就算了
    if (++steps > STEPS_MAX) return;
    if (i === runs.length) {
      if (at === sound.length) found.push({ cuts, uneven });
      return;
    }
    const run = runs[i];
    if (!HAN_RUN.test(run)) {
      // 〜 这类占位记号读音里没有
      const kana = fold(run.replace(MARKS, ''));
      if (sound.startsWith(kana, at)) walk(i + 1, at + kana.length, [...cuts, [at, at + kana.length]], uneven);
      return;
    }
    const chars = [...run].length;
    // 汉字多半读两个假名左右：偏得越多越不像
    for (let to = at + chars; to <= sound.length; to++) walk(i + 1, to, [...cuts, [at, to]], uneven + (to - at - 2 * chars) ** 2 / chars);
  };
  walk(0, 0, [], 0);
  found.sort((a, b) => a.uneven - b.uneven);
  if (steps > STEPS_MAX || !found.length || (found[1] && found[1].uneven === found[0].uneven)) return null;
  return found[0].cuts;
}

/**
 * 读音怎么标在词上：返回一段段 { base, rt }（rt 为空的那段不用标）。
 * 读音和词一样（カタカナ词配平假名读音之类）返回 null：不用标。
 * 有汉字、而且假名部分对得上时只标在汉字头上（食べる → 食「た」）；对不上、不是日语的（英文音标、拼音）整个词标一个。
 * @returns {Array<{ base: string, rt: string }> | null}
 */
export function furigana(front, reading) {
  const word = String(front ?? '');
  const sound = String(reading ?? '').trim();
  if (!sound || !word || fold(sound) === fold(word.trim())) return null;
  const whole = [{ base: word, rt: sound }];
  const runs = word.split(HAN_RUN).filter(Boolean);
  // 没有汉字，或者读音不是假名（拼音）：整个词标一个
  if (!runs.some((run) => HAN_RUN.test(run)) || !/[ぁ-ヿ]/.test(sound)) return whole;
  // 〜 这类占位记号有的读音里也写着
  const said = sound.replace(/[〜～…]/g, '');
  let cuts = splitReading(runs, fold(said));
  // サ变动词的读音常常不带「する」（植栽する｜しょくさい）
  if (!cuts && runs.at(-1) === 'する') cuts = splitReading(runs.slice(0, -1), fold(said));
  if (!cuts) return whole;
  return runs.map((base, i) => ({ base, rt: HAN_RUN.test(base) ? said.slice(...cuts[i]) : '' }));
}

/**
 * 给页面用：往 el 里填一个词，读音标在它上面。带音调的整个词标一个（高低线画在整串读音上）。
 * @param {HTMLElement} el
 */
export function fillWord(el, front, reading, accent, lang = '') {
  const pitched = pitchBeats(reading, accent);
  const parts = pitched ? [{ base: front, rt: reading }] : furigana(front, reading);
  if (!parts) {
    el.textContent = front;
    return el;
  }
  el.replaceChildren(
    ...parts.map(({ base, rt }) => {
      if (!rt) return document.createTextNode(base);
      const ruby = document.createElement('ruby');
      const top = document.createElement('rt');
      top.className = 'dm-reading';
      if (lang) top.lang = lang;
      // 音调只画在整串读音上；分开标的几段各自画会标错地方
      fillReading(top, rt, pitched ? accent : '');
      ruby.append(document.createTextNode(base), top);
      return ruby;
    }),
  );
  return el;
}
