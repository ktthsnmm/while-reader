// 内置词表：四六级、考研、雅思、托福、日语 N5–N1……点「添加」就整份加成一个新词库（数据在应用里，不用联网）。
// 已经有同名词库的显示「已添加」，点了直接打开那个词库，免得一不小心加两份。

import { L, plural } from '../../shared/i18n.js';
import { button, formatNumber, h, openModal, toast } from './dom.js';

let opening = false;

export async function openWordlistDialog(ctx) {
  // 连点两下别叠出两个对话框
  if (opening || document.querySelector('.modal .wordlists')) return;
  opening = true;
  let lists;
  try {
    lists = await ctx.call('wordlistCatalog');
  } catch {
    return;
  } finally {
    opening = false;
  }
  const body = h('div', { class: 'wordlists' });
  const modal = openModal({ title: L('内置词表', 'Built-in word lists'), body, width: 520 });
  let busy = false;

  const groups = [];
  for (const item of lists) {
    let group = groups.find((g) => g.name === item.group);
    if (!group) groups.push((group = { name: item.group, items: [] }));
    group.items.push(item);
  }

  body.append(
    h('p', { class: 'wordlists-intro muted' }, L('点「添加」，整份词表就成了一个新词库，马上开始飘。词多也不怕：每次只拿一小批出来轮换。', 'Click Add to turn a whole list into a new deck. Big lists are fine: only a small batch rotates at a time.')),
    ...groups.map((group) =>
      h(
        'section',
        { class: 'wordlists-group' },
        h('h3', null, group.name),
        ...group.items.map((item) => row(item)),
      ),
    ),
    h(
      'p',
      { class: 'wordlists-credit muted' },
      L(
        '英语词表来自开源词典 ECDICT（MIT 许可，© 2025 Linwei）。日语词表来自 Jonathan Waller 整理的 JLPT 词表（tanos.co.uk，CC BY 许可），经 open-anki-jlpt-decks（MIT 许可，© 2020 Jamie Sinclair）整理；中文释义由 AI 翻译，可能有不准的地方。',
        'Japanese lists: JLPT word lists by Jonathan Waller (tanos.co.uk, CC BY), as prepared by open-anki-jlpt-decks (MIT License, © 2020 Jamie Sinclair).',
      ),
    ),
  );

  function row(item) {
    const meta = [`${formatNumber(item.count)} ${L('个词', plural(item.count, 'word'))}`, item.desc].filter(Boolean).join(' · ');
    const action = item.deckId
      ? button(L('已添加', 'Added'), {
          title: L('打开这个词库', 'Open this deck'),
          onClick: () => {
            modal.close();
            ctx.navigate({ name: 'deck', deckId: item.deckId });
          },
        })
      : button(L('添加', 'Add'), { kind: 'primary', onClick: () => add(item, action) });
    return h('div', { class: 'wordlist-row' }, h('div', { class: 'wordlist-text' }, h('div', { class: 'wordlist-name' }, item.name), h('div', { class: 'wordlist-meta muted' }, meta)), action);
  }

  async function add(item, btn) {
    if (busy) return;
    busy = true;
    btn.disabled = true;
    btn.textContent = L('正在添加…', 'Adding…');
    let outcome;
    try {
      outcome = await ctx.call('addWordlist', item.id);
    } catch {
      // ctx.call 已经弹了提示
      busy = false;
      btn.disabled = false;
      btn.textContent = L('添加', 'Add');
      return;
    }
    modal.close();
    await ctx.refreshState().catch(() => {});
    ctx.navigate({ name: 'deck', deckId: outcome.deckId });
    if (outcome.added) toast(L(`已加入「${item.name}」，共 ${formatNumber(outcome.added)} 个词`, `Added “${item.name}” with ${formatNumber(outcome.added)} ${plural(outcome.added, 'word')}`));
  }
}
