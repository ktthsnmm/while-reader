// 系统自带的语音（Web Speech API）有哪些、某种语言该用哪一个。
// 朗读窗口用它来挑语音；设置页用它来提示「系统里没有这种语言的语音」。

import { pickVoice } from '../../shared/speech.js';

export function createVoiceList() {
  const synth = window.speechSynthesis;
  let voices = synth.getVoices();
  // 语音列表是异步加载的，第一次取常常是空的
  synth.addEventListener('voiceschanged', () => {
    voices = synth.getVoices();
  });
  const ready = new Promise((resolve) => {
    if (voices.length) resolve();
    else {
      synth.addEventListener('voiceschanged', () => resolve(), { once: true });
      setTimeout(resolve, 3000);
    }
  });

  return {
    /** 语音列表加载完成 */
    ready,
    /** 给某种语言挑一个语音；系统里没有这种语言的语音就返回 null */
    pick(lang) {
      if (!voices.length) voices = synth.getVoices();
      return pickVoice(voices, lang);
    },
  };
}
