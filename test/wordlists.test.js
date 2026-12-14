// 内置词表生成脚本里整理 ECDICT 释义、音标的两个函数
import assert from 'node:assert/strict';
import test from 'node:test';
import { tidyJapanese, tidyPhonetic, tidyTranslation } from '../scripts/gen-wordlists.mjs';

test('释义：每个词性最多四个义项，拼成一行', () => {
  assert.equal(
    tidyTranslation('vt. 放弃, 抛弃, 遗弃, 使屈从, 沉溺, 放纵\\nn. 放任, 无拘束, 狂热'),
    'vt. 放弃；抛弃；遗弃；使屈从 n. 放任；无拘束；狂热',
  );
  assert.equal(tidyTranslation('a. 关着的, 不再生效的\\nad. 走开'), 'adj. 关着的；不再生效的 adv. 走开');
});

test('释义：去掉人名、专业术语、变形说明', () => {
  assert.equal(
    tidyTranslation('n. 特权；额外津贴（perk的复数）；特别待遇\\nn. (Perks)人名；(英)珀克斯\\nv. 打扮（perk的第三人称单数）'),
    'n. 特权；额外津贴；特别待遇 v. 打扮',
  );
  assert.equal(tidyTranslation('n. 跑, 赛跑\\nrun的过去式和过去分词\\n[计] 运行'), 'n. 跑；赛跑');
  // 只有专业释义的词就用它
  assert.equal(tidyTranslation('[计] 加速'), '加速');
});

test('释义：括号里的逗号不切开', () => {
  assert.equal(tidyTranslation('n. (网球等)救球, 生殖'), 'n. (网球等)救球；生殖');
});

test('音标：换成国际音标的写法，两边加斜线', () => {
  assert.equal(tidyPhonetic("ә'bændәn"), '/əˈbændən/');
  assert.equal(tidyPhonetic('pɒ:z'), '/pɔːz/');
  assert.equal(tidyPhonetic('ri.spɒnsə\'biliti'), '/riˌspɒnsəˈbiliti/');
  assert.equal(tidyPhonetic('li:d. led'), '/liːd; led/');
  assert.equal(tidyPhonetic(''), '');
});

test('音标：ECDICT 的怪字符和两种读法', () => {
  assert.equal(tidyPhonetic(",æsti^'mætik"), '/ˌæstiɡˈmætik/');
  assert.equal(tidyPhonetic("'kɔnv\\\\:sli"), '/ˈkɔnvɜːsli/');
  assert.equal(tidyPhonetic("'єəriəl"), '/ˈɛəriəl/');
  assert.equal(tidyPhonetic("di'rektli, dai'rektli"), '/diˈrektli; daiˈrektli/');
  assert.equal(tidyPhonetic(", krɔnә'lɔdʒikәl"), '/ˌkrɔnəˈlɔdʒikəl/');
  assert.equal(tidyPhonetic("saiki'ætrik; (?@) si-"), '/saikiˈætrik; si-/');
});

test('释义：只有标签行时用 [网络] 那行，重复的义项只留一个', () => {
  assert.equal(tidyTranslation('[计] 卸载, 下栽\\n[网络] 下载'), '下载');
  assert.equal(tidyTranslation('[计] 简明性；简洁性；简洁性'), '简明性；简洁性');
});

test('日语写法：去掉原表里的说明，几种写法用／连起来', () => {
  assert.equal(tidyJapanese('しまった (かん)'), 'しまった');
  assert.equal(tidyJapanese('けっこん (する)'), 'けっこん');
  assert.equal(tidyJapanese('こす (みずを～)'), 'こす');
  assert.equal(tidyJapanese('(花を〜) 生ける, 活ける'), '生ける／活ける');
  assert.equal(tidyJapanese('スーパー (マーケット)'), 'スーパー(マーケット)');
  assert.equal(tidyJapanese('～(て) しまう'), '～(て)しまう');
  assert.equal(tidyJapanese('足; 脚'), '足／脚');
  assert.equal(tidyJapanese('〜 (まる) ごと'), '〜(まる)ごと');
});

test('音标：两种读法的各种分隔写法，j 当 ʊ', () => {
  assert.equal(tidyPhonetic("ә'bju:s.ә'bju:z"), '/əˈbjuːs; əˈbjuːz/');
  assert.equal(tidyPhonetic("'bai,pedəl,bai'pe-"), '/ˈbaiˌpedəl; baiˈpe-/');
  assert.equal(tidyPhonetic(".intәdi'pendәns.-dәnsi"), '/ˌintədiˈpendəns; -dənsi/');
  assert.equal(tidyPhonetic("'lɔŋ'windid;'lɔ:ŋ-"), '/ˈlɔŋˈwindid; ˈlɔːŋ-/');
  assert.equal(tidyPhonetic("''vækjuәm"), '/ˈvækjuəm/');
  assert.equal(tidyPhonetic("әj'kei"), '/əʊˈkei/');
  assert.equal(tidyPhonetic("pә'tikjjlәli"), '/pəˈtikjʊləli/');
  assert.equal(tidyPhonetic('jes'), '/jes/');
});

test('释义：变形说明、残缺的方括号', () => {
  assert.equal(tidyTranslation('adj. 更远的；far的比较级'), 'adj. 更远的');
  assert.equal(tidyTranslation('a. [对...厌倦的；充分满足的；生腻的[with]'), 'adj. 对...厌倦的；充分满足的；生腻的');
  assert.equal(tidyTranslation('n. (Mills)人名'), '');
});
