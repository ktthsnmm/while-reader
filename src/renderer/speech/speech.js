// 朗读窗口：从不显示，只负责出声。
//
// 主进程（main/speech.js）交来一组要依次读的东西，每一项要么是一段文字（用系统自带的语音读），
// 要么是一段现成的音频（在线语音）。新的一组到来时，正在读的那一组立刻停下。

import { createVoiceList } from '../shared/voices.js';

const api = window.speechApi;
const synth = window.speechSynthesis;
const voices = createVoiceList();

/** 正在读的那一组；0 表示没有在读 */
let current = 0;
/** 让正在读的那一句立刻停下 */
let stopCurrent = null;
/**
 * 系统语音上一句读完、或者被取消的时刻。紧接着再让它读，新的这句有时会被吞掉
 * （既不开始、也不结束、也不报错），所以两句之间要隔一拍。
 */
let synthQuietSince = 0;
/** 两句系统语音之间至少隔这么久 */
const SYNTH_GAP_MS = 60;
/** 交给系统语音之后这么久还没开始读，就当这一句被吞了 */
const SYNTH_START_TIMEOUT_MS = 3000;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// ───────────────────────── 先把出声的设备叫醒 ─────────────────────────
//
// 蓝牙耳机（有些音箱、显示器也是）一阵子没有声音就会打盹，再来声音时要过零点几秒到一两秒才真的响，
// 这段时间里的声音就丢了——弹幕隔几十秒才读一次的话，每次开头的单词都正好落在这一段里，听起来就是「前面漏读」。
// 所以要读之前，先放一小会儿听不见的底噪把设备叫醒；读的过程中、读完之后的一小会儿也一直垫着，
// 免得同一条弹幕的单词和例句之间它又睡过去。
/** 设备从打盹到真的出声，留这么久 */
const WAKE_MS = 2000;
/** 读完之后再垫这么久（下一部分、下一条多半就在这段时间里来） */
const KEEP_AWAKE_MS = 15_000;
/** 底噪的音量：大约 -66 dB，听不见，但不是全零（有的设备收到全零的数据照样打盹） */
const WAKE_GAIN = 0.0005;
let wakeContext = null;
let awakeSince = 0;
let dozeTimer = null;
/** 有人打过招呼「这段时间里随时可能要读」：到这个时刻之前都醒着 */
let awakeUntil = 0;

/** 让出声的设备醒着；它刚被叫醒的话，等它醒透了再回来。 */
async function wakeOutput() {
  clearTimeout(dozeTimer);
  try {
    if (!wakeContext) {
      wakeContext = new AudioContext();
      const buffer = wakeContext.createBuffer(1, wakeContext.sampleRate, wakeContext.sampleRate);
      const samples = buffer.getChannelData(0);
      for (let i = 0; i < samples.length; i++) samples[i] = Math.random() * 2 - 1;
      const noise = wakeContext.createBufferSource();
      noise.buffer = buffer;
      noise.loop = true;
      const gain = wakeContext.createGain();
      gain.gain.value = WAKE_GAIN;
      noise.connect(gain).connect(wakeContext.destination);
      noise.start();
      awakeSince = performance.now();
    }
    if (wakeContext.state !== 'running') {
      await wakeContext.resume();
      awakeSince = performance.now();
    }
  } catch {
    // 垫不了底噪就算了，照常读
    return;
  }
  const wait = WAKE_MS - (performance.now() - awakeSince);
  if (wait > 0) await sleep(wait);
}

/** 读完了：再垫一会儿，没有新的要读就停掉底噪，让设备休息。 */
function letOutputDoze() {
  clearTimeout(dozeTimer);
  dozeTimer = setTimeout(() => wakeContext?.suspend().catch(() => {}), Math.max(KEEP_AWAKE_MS, awakeUntil - Date.now()));
}

function stop() {
  const stopNow = stopCurrent;
  stopCurrent = null;
  stopNow?.();
  if (synth.speaking || synth.pending) {
    synth.cancel();
    synthQuietSince = performance.now();
  }
}

/** 一句话最多读多久：按字数估一个宽松的上限，免得系统语音读完了却不报「结束」时一直等下去。 */
function speakingLimit(text, rate) {
  return Math.min(90_000, 8000 + ([...text].length * 600) / Math.max(0.5, rate));
}

/**
 * 用系统语音读一段文字。
 * 系统语音偶尔会把一句吞掉：交给它了，却既不开始也不报错，后面排着的就全堵住了。
 * 所以等一会儿没动静就取消、重来一次；还不行就跳过这一句，接着读后面的。
 * @returns {Promise<boolean>} 有没有真的读出来（系统里没有这种语言的语音就读不了）
 */
async function speakText(item, options) {
  await voices.ready;
  const voice = voices.pick(item.lang);
  if (!voice) return false;
  for (let attempt = 0; attempt < 2; attempt++) {
    const wait = SYNTH_GAP_MS - (performance.now() - synthQuietSince);
    if (wait > 0) await sleep(wait);
    // 等的这一会儿里可能已经被新的一组打断了
    if (!options.alive()) return false;
    const result = await speakOnce(item, voice, options);
    if (result !== 'swallowed') return result === 'spoken';
  }
  return false;
}

/** @returns {Promise<'spoken' | 'failed' | 'swallowed'>} swallowed：系统语音没理这一句 */
function speakOnce({ text }, voice, { rate, volume, onStart }) {
  return new Promise((resolve) => {
    const utterance = new SpeechSynthesisUtterance(text);
    utterance.voice = voice;
    utterance.lang = voice.lang;
    utterance.rate = rate;
    utterance.volume = volume;
    let started = false;
    let settled = false;
    let timer = null;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      synthQuietSince = performance.now();
      if (stopCurrent === halt) stopCurrent = null;
      resolve(result);
    };
    const halt = () => finish(started ? 'spoken' : 'failed');
    /** 等不到系统语音的回音：把它那边清掉，免得之后突然冒出声来 */
    const giveUp = (result) => {
      if (settled) return;
      finish(result);
      synth.cancel();
      synthQuietSince = performance.now();
    };
    utterance.addEventListener('start', () => {
      started = true;
      clearTimeout(timer);
      timer = setTimeout(() => giveUp('spoken'), speakingLimit(text, rate));
      onStart();
    });
    utterance.addEventListener('end', () => finish('spoken'));
    utterance.addEventListener('error', () => finish(started ? 'spoken' : 'failed'));
    stopCurrent = halt;
    timer = setTimeout(() => giveUp('swallowed'), SYNTH_START_TIMEOUT_MS);
    synth.speak(utterance);
  });
}

/**
 * 播放一段现成的音频。语速靠改播放速度实现（保持音调不变）。
 * @returns {Promise<boolean>} 有没有真的播出来
 */
function playAudio({ data, type }, { rate, volume, onStart }) {
  return new Promise((resolve) => {
    const url = URL.createObjectURL(new Blob([data], { type: type || 'audio/mpeg' }));
    const audio = new Audio();
    let started = false;
    let settled = false;
    const finish = (played) => {
      if (settled) return;
      settled = true;
      if (stopCurrent === halt) stopCurrent = null;
      audio.pause();
      audio.removeAttribute('src');
      URL.revokeObjectURL(url);
      resolve(played);
    };
    const halt = () => finish(started);
    audio.preservesPitch = true;
    audio.volume = Math.min(1, Math.max(0, volume));
    audio.addEventListener('playing', () => {
      started = true;
      onStart();
    });
    audio.addEventListener('ended', () => finish(true));
    audio.addEventListener('error', () => finish(false));
    stopCurrent = halt;
    audio.src = url;
    // playbackRate 要在设了 src 之后再设，否则会被重置回 1
    audio.playbackRate = rate;
    audio.play().catch(() => finish(false));
  });
}

api.onPlay(async ({ token, items, rate, volume }) => {
  stop();
  current = token;
  let spoke = false;
  let announced = false;
  const options = {
    rate,
    volume,
    alive: () => current === token,
    onStart: () => {
      if (announced) return;
      announced = true;
      api.started(token);
    },
  };
  await wakeOutput();
  for (const item of items) {
    if (current !== token) break;
    const ok = item.kind === 'audio' ? await playAudio(item, options) : await speakText(item, options);
    spoke ||= ok;
  }
  if (current === token) {
    current = 0;
    letOutputDoze();
  }
  api.done(token, spoke);
});

// 马上要读了（比如自测开考了）：先把设备叫醒等着，到时候不用再等那两秒
api.onWake(async ({ ms }) => {
  awakeUntil = Math.max(awakeUntil, Date.now() + Math.min(600_000, Math.max(0, Number(ms) || 0)));
  await wakeOutput();
  if (!current) letOutputDoze();
});

api.onCancel(() => {
  current = 0;
  stop();
  letOutputDoze();
});

api.ready();
