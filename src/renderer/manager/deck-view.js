// 词库页面：词库信息、卡片列表（虚拟滚动）、搜索筛选、增删改与批量操作。

import { DECK_COLORS, STATE } from '../../shared/defaults.js';
import { L, plural } from '../../shared/i18n.js';
import { accentLabel } from '../../shared/pitch.js';
import { SPEECH_LANGS, speechLangLabel } from '../../shared/speech.js';
import {
  button,
  clear,
  closeMenu,
  confirmDialog,
  formatNumber,
  h,
  hasOpenModal,
  icon,
  iconButton,
  openMenu,
  openModal,
  openPopover,
  toast,
  toggle,
} from './dom.js';

const ROW_HEIGHT = 44;
const OVERSCAN = 6;

// 状态只有两种，眼熟不眼熟由用户自己标
const FILTERS = [
  { key: 'all', label: L('全部', 'All') },
  { key: 'unfamiliar', label: L('未眼熟', 'Not familiar yet') },
  { key: 'familiar', label: L('已眼熟', 'Familiar') },
];
const isFamiliar = (card) => card.state === STATE.FAMILIAR;

export function mountDeckView(root, ctx, deckId, { focusName = false } = {}) {
  let deck = ctx.getState().decks.find((d) => d.id === deckId);
  /** 这个词库的全部卡片（带学习进度） */
  let cards = [];
  /** 经过搜索和筛选后要显示的卡片 */
  let visible = [];
  let query = '';
  let filter = 'all';
  let loadedAt = 0;
  let loading = false;
  let destroyed = false;
  let lastChecked = -1;
  let frame = 0;
  const selected = new Set();

  // ───────── 头部 ─────────

  const colorBtn = h('button', { class: 'deck-color', type: 'button', title: L('更换颜色', 'Change color'), onClick: pickColor });
  const nameInput = h('input', { class: 'deck-name', type: 'text', maxLength: 80, spellcheck: false, 'aria-label': L('词库名称', 'Deck name') });
  nameInput.addEventListener('change', async () => {
    const name = nameInput.value.trim();
    if (!name) nameInput.value = deck.name;
    else if (name !== deck.name) await ctx.call('updateDeck', deckId, { name });
  });
  nameInput.addEventListener('keydown', (event) => {
    if (event.isComposing) return;
    if (event.key === 'Enter') nameInput.blur();
    if (event.key === 'Escape') {
      nameInput.value = deck.name;
      nameInput.blur();
      event.stopPropagation();
    }
  });

  const enabled = toggle(deck.enabled, (checked) => ctx.call('updateDeck', deckId, { enabled: checked }), L('出现在弹幕里', 'Show in floating words'));
  // 朗读语言：「自动」那一项后面带上实际识别出来的结果
  const langSelect = h(
    'select',
    { class: 'select select-small', 'aria-label': L('朗读语言', 'Reading language'), onChange: () => ctx.call('updateDeck', deckId, { lang: langSelect.value }) },
    SPEECH_LANGS.map(({ code, label }) => h('option', { value: code }, label)),
  );
  const exportBtn = button(L('导出', 'Export'), {
    iconName: 'export',
    onClick: () =>
      openMenu(exportBtn, [
        { label: L('导出为 JSON（可完整导回）', 'Export as JSON (can be fully re-imported)'), onClick: () => exportDeck('json') },
        { label: L('导出为 CSV（可用 Excel 打开）', 'Export as CSV (opens in Excel)'), onClick: () => exportDeck('csv') },
      ]),
  });
  const moreBtn = iconButton('more', L('更多操作', 'More actions'), () =>
    openMenu(moreBtn, [
      { label: L('重置学习进度', 'Reset progress'), iconName: 'reset', onClick: resetProgress },
      'separator',
      { label: L('删除词库', 'Delete deck'), iconName: 'trash', danger: true, onClick: deleteDeck },
    ]),
  );

  const meta = h('div', { class: 'deck-meta' });
  const bar = h('div', { class: 'deck-bar', role: 'img' });

  // ───────── 工具栏 ─────────

  let searchTimer = 0;
  const search = h('input', {
    class: 'search-input',
    type: 'search',
    placeholder: L('搜索单词、释义、例句…', 'Search words, meanings, examples…'),
    'aria-label': L('搜索卡片', 'Search cards'),
    onInput: () => {
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => {
        query = search.value.trim().toLowerCase();
        applyFilter();
      }, 120);
    },
  });
  const chips = h('div', { class: 'chips', role: 'tablist' });

  // ───────── 列表 ─────────

  const checkAll = h('input', { type: 'checkbox', class: 'check', 'aria-label': L('全选', 'Select all'), onChange: toggleAll });
  const listHead = h(
    'div',
    { class: 'row row-head' },
    h('div', { class: 'cell cell-check' }, checkAll),
    h('div', { class: 'cell' }, L('正面', 'Front')),
    h('div', { class: 'cell' }, L('背面', 'Back')),
    h('div', { class: 'cell' }, L('状态', 'Status')),
    h('div', { class: 'cell cell-seen' }, L('出现', 'Seen')),
    h('div', { class: 'cell' }),
  );
  const rows = h('div', { class: 'vlist-rows' });
  const spacer = h('div', { class: 'vlist-spacer' }, rows);
  const viewport = h('div', { class: 'vlist' }, spacer);
  const emptyHint = h('div', { class: 'list-empty' });
  const bulk = h('div', { class: 'bulk', hidden: true });

  viewport.addEventListener('scroll', scheduleRows, { passive: true });
  const resizeObserver = new ResizeObserver(scheduleRows);
  resizeObserver.observe(viewport);

  root.append(
    h(
      'header',
      { class: 'deck-head' },
      h(
        'div',
        { class: 'deck-title' },
        colorBtn,
        nameInput,
        h(
          'label',
          { class: 'deck-enabled', title: L('朗读这个词库时用哪种语言的语音。日语词库里的纯汉字词也会按日语来读。', 'Which language voice to use when reading this deck aloud. In a Japanese deck, words written only in kanji are read in Japanese.') },
          h('span', null, L('朗读语言', 'Reading language')),
          langSelect,
        ),
        h('label', { class: 'deck-enabled', title: L('关掉后，这个词库的内容不会出现在弹幕里', 'When off, this deck does not appear in the floating words') }, h('span', null, L('出现在弹幕里', 'Show in floating words')), enabled),
      ),
      h(
        'div',
        { class: 'deck-sub' },
        meta,
        h(
          'div',
          { class: 'deck-actions' },
          button(L('导入', 'Import'), { iconName: 'import', onClick: () => ctx.openImport({ deckId }) }),
          exportBtn,
          moreBtn,
        ),
      ),
      bar,
    ),
    h(
      'div',
      { class: 'toolbar' },
      h('label', { class: 'search' }, icon('search', 15), search),
      chips,
      button(L('添加', 'Add'), { kind: 'primary', iconName: 'plus', onClick: addCard }),
    ),
    h('div', { class: 'list' }, listHead, viewport, emptyHint, bulk),
  );

  const onKeydown = (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'f' && !hasOpenModal()) {
      event.preventDefault();
      search.focus();
      search.select();
    }
  };
  document.addEventListener('keydown', onKeydown);

  renderHeader();
  load();
  if (focusName) {
    nameInput.focus();
    nameInput.select();
  }

  // ───────── 数据 ─────────

  async function load() {
    if (loading) return;
    loading = true;
    try {
      const list = await ctx.call('getCards', deckId);
      if (destroyed) return;
      cards = list;
      loadedAt = Date.now();
      const alive = new Set(cards.map((c) => c.id));
      for (const id of selected) if (!alive.has(id)) selected.delete(id);
      applyFilter();
    } finally {
      loading = false;
    }
  }

  /** 本地这份列表里各有多少条。rotating：未眼熟的里面正在轮换的；returning：其中返生回来的 */
  function countByState() {
    const counts = { unfamiliar: 0, familiar: 0, rotating: 0, returning: 0 };
    for (const card of cards) {
      if (isFamiliar(card)) {
        counts.familiar++;
        continue;
      }
      counts.unfamiliar++;
      if (card.state === STATE.LEARNING) counts.rotating++;
      if (card.returning) counts.returning++;
    }
    return counts;
  }

  function applyFilter() {
    visible = cards.filter((card) => {
      if (filter !== 'all' && (filter === 'familiar') !== isFamiliar(card)) return false;
      if (!query) return true;
      return (
        // 老版本主进程给的卡片可能没有 reading / example
        [card.front, card.reading, card.back, card.example, card.note].some((field) => (field || '').toLowerCase().includes(query))
      );
    });
    lastChecked = -1;
    renderHeader();
    renderChips();
    renderRows();
    renderBulk();
  }

  // ───────── 渲染 ─────────

  function renderHeader() {
    colorBtn.style.background = deck.color;
    if (document.activeElement !== nameInput) nameInput.value = deck.name;
    enabled.set(deck.enabled);
    if (document.activeElement !== langSelect) {
      langSelect.value = deck.lang || 'auto';
      // 「英语（美式）」放进括号里太啰嗦，只留「英语」
      const detected = deck.speechLang ? speechLangLabel(deck.speechLang).replace(/\s*[（(].*[）)]$/, '') : '';
      langSelect.options[0].textContent = detected ? L(`自动（${detected}）`, `Auto (${detected})`) : L('自动识别', 'Auto-detect');
    }

    // 弹幕在飘的时候进度一直在变，而主进程只在内容变化时才推送统计。
    // 列表载入后就以本地这份（会定时刷新）为准，和下面的筛选标签保持一致。
    let { total, unfamiliar, familiar, rotating = 0, returning = 0 } = deck.counts;
    if (loadedAt) {
      total = cards.length;
      ({ unfamiliar, familiar, rotating, returning } = countByState());
    }
    clear(meta).append(
      h('span', null, L(`共 ${formatNumber(total)} 条`, `${formatNumber(total)} ${plural(total, 'card')}`)),
      // 未眼熟的里面有返生回来的，单独说一声
      h('span', { class: 'meta-item s1' }, L(`未眼熟 ${formatNumber(unfamiliar)}${returning ? `（返生 ${formatNumber(returning)}）` : ''}`, `Not familiar yet ${formatNumber(unfamiliar)}${returning ? ` (${formatNumber(returning)} returning)` : ''}`)),
      h('span', { class: 'meta-item s3' }, L(`已眼熟 ${formatNumber(familiar)}`, `Familiar ${formatNumber(familiar)}`)),
    );
    const pct = (n) => `${total ? (n / total) * 100 : 0}%`;
    bar.setAttribute('aria-label', L(`学习进度：已眼熟 ${familiar}，未眼熟 ${unfamiliar}（其中 ${rotating} 条正在轮换），共 ${total}`, `Progress: ${familiar} familiar, ${unfamiliar} not familiar yet (${rotating} in rotation), ${total} total`));
    clear(bar).append(
      h('span', { class: 'seg s3', style: { width: pct(familiar) } }),
      // 未眼熟的里面正在轮换的那一批
      h('span', { class: 'seg s1', style: { width: pct(rotating) } }),
    );
  }

  function renderChips() {
    const counts = countByState();
    clear(chips).append(
      ...FILTERS.map(({ key, label }) => {
        const count = key === 'all' ? cards.length : counts[key];
        return h(
          'button',
          {
            class: `chip ${filter === key ? 'on' : ''}`,
            type: 'button',
            role: 'tab',
            'aria-selected': String(filter === key),
            onClick: () => {
              filter = key;
              viewport.scrollTop = 0;
              applyFilter();
            },
          },
          label,
          h('span', { class: 'chip-count' }, formatNumber(count)),
        );
      }),
    );
  }

  function scheduleRows() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      renderRows();
    });
  }

  function renderRows() {
    if (destroyed) return;
    spacer.style.height = `${visible.length * ROW_HEIGHT}px`;
    const start = Math.max(0, Math.floor(viewport.scrollTop / ROW_HEIGHT) - OVERSCAN);
    const end = Math.min(visible.length, Math.ceil((viewport.scrollTop + viewport.clientHeight) / ROW_HEIGHT) + OVERSCAN);
    rows.style.transform = `translateY(${start * ROW_HEIGHT}px)`;
    rows.replaceChildren(...visible.slice(start, end).map((card, i) => renderRow(card, start + i)));

    const none = visible.length === 0;
    emptyHint.hidden = !none;
    listHead.hidden = cards.length === 0;
    if (none) {
      clear(emptyHint);
      if (cards.length === 0) {
        emptyHint.append(
          h('p', { class: 'list-empty-title' }, L('这个词库还是空的', 'This deck is empty')),
          h('p', null, L('导入一份单词表 / 笔记，或者一条一条手动添加。', 'Import a word list or notes, or add cards one by one.')),
          h(
            'div',
            { class: 'empty-actions' },
            button(L('导入内容', 'Import content'), { kind: 'primary', iconName: 'import', onClick: () => ctx.openImport({ deckId }) }),
            button(L('手动添加', 'Add manually'), { iconName: 'plus', onClick: addCard }),
          ),
        );
      } else {
        emptyHint.append(h('p', { class: 'list-empty-title' }, L('没有符合条件的卡片', 'No matching cards')), h('p', null, L('换个关键词或筛选条件试试。', 'Try a different keyword or filter.')));
      }
    }

    const selectedVisible = visible.reduce((n, card) => n + (selected.has(card.id) ? 1 : 0), 0);
    checkAll.checked = visible.length > 0 && selectedVisible === visible.length;
    checkAll.indeterminate = selectedVisible > 0 && selectedVisible < visible.length;
  }

  /** 还有多久（「3 天后」「今天」）。 */
  function untilText(time) {
    const hours = (time - Date.now()) / 3600_000;
    if (hours <= 0) return L('马上就', 'any moment now');
    if (hours < 24) {
      const n = Math.round(hours);
      return hours < 1 ? L('不到 1 小时后', 'in under 1 hour') : L(`大约 ${n} 小时后`, `in about ${n} ${plural(n, 'hour')}`);
    }
    const days = Math.round(hours / 24);
    return L(`大约 ${days} 天后`, `in about ${days} ${plural(days, 'day')}`);
  }

  /** 状态标签上的说明：已眼熟的什么时候返生；未眼熟的是正在轮换、还没轮到，还是返生回来的。 */
  function stateHint(card) {
    if (isFamiliar(card)) {
      if (ctx.getState().settings.revive === false || !card.due) return L('已眼熟：只偶尔出现', 'Familiar: only appears now and then');
      return L(
        `${card.stage > 1 ? `标过 ${card.stage} 次已眼熟，` : ''}${untilText(card.due)}返生（变回未眼熟，回到轮换里）`,
        `${card.stage > 1 ? `Marked familiar ${card.stage} times. ` : ''}Comes back for review ${untilText(card.due)} (returns to not familiar yet, back in rotation)`,
      );
    }
    if (card.returning) {
      return L(
        `返生：以前标过 ${card.stage} 次已眼熟，隔了一段时间又回来了。还认识就再标一次，下次隔得更久`,
        `Returning: you marked it familiar ${card.stage} ${plural(card.stage, 'time')} before, and it is back after a while. If you still know it, mark it again and it will wait longer next time`,
      );
    }
    return card.state === STATE.LEARNING
      ? L('未眼熟：正在轮换', 'Not familiar yet: in rotation')
      : L('未眼熟：还没轮到，轮换池有了空位就进来', 'Not familiar yet: waiting for a free spot in the rotation');
  }

  function renderRow(card, index) {
    const isSelected = selected.has(card.id);
    const familiar = isFamiliar(card);
    // 标签只有两种；未眼熟的用颜色区分正在轮换的和还没轮到的，返生回来的注明一下
    const badgeClass = familiar ? 's3' : card.state === STATE.LEARNING ? 's1' : 's0';
    const badgeText = familiar ? L('已眼熟', 'Familiar') : card.returning ? L('未眼熟 · 返生', 'Returning') : L('未眼熟', 'Learning');
    const check = h('input', { type: 'checkbox', class: 'check', checked: isSelected, 'aria-label': L(`选择 ${card.front}`, `Select ${card.front}`) });
    check.addEventListener('click', (event) => toggleOne(index, event.shiftKey));
    return h(
      'div',
      { class: `row ${isSelected ? 'selected' : ''}`, onDblclick: (event) => !event.target.closest('button, input') && editCard(card) },
      h('div', { class: 'cell cell-check' }, check),
      h(
        'div',
        { class: 'cell cell-front', title: [card.front, card.reading].filter(Boolean).join('\n') },
        h('span', { class: 'front' }, card.front),
        card.reading ? h('span', { class: 'note' }, [card.reading, accentLabel(card.accent)].filter(Boolean).join(' ')) : null,
      ),
      h(
        'div',
        { class: 'cell cell-back', title: [card.back, card.example, card.note].filter(Boolean).join('\n') },
        card.back || h('span', { class: 'muted' }, '—'),
        // 背面后面跟着例句（没有例句就跟备注），放不下的在悬停提示里看全
        card.example || card.note ? h('span', { class: 'note' }, card.example || card.note) : null,
      ),
      h('div', { class: 'cell' }, h('span', { class: `badge ${badgeClass}`, title: stateHint(card) }, badgeText)),
      h('div', { class: 'cell cell-seen' }, card.seen ? L(`${formatNumber(card.seen)} 次`, `${formatNumber(card.seen)}×`) : '—'),
      h(
        'div',
        { class: 'cell cell-actions' },
        iconButton('edit', L('编辑', 'Edit'), () => editCard(card)),
        iconButton(
          'checkCircle',
          familiar ? L('标回未眼熟，放回轮换', 'Mark as not familiar yet and put back in rotation') : L('标为已眼熟（先不再出现）', 'Mark as familiar (stop showing it for now)'),
          () => setState([card.id], familiar ? STATE.LEARNING : STATE.FAMILIAR),
          familiar ? 'on' : '',
        ),
        iconButton('trash', L('删除', 'Delete'), () => removeCards([card])),
      ),
    );
  }

  function renderBulk() {
    const count = selected.size;
    bulk.hidden = count === 0;
    if (!count) return;
    const ids = () => [...selected];
    clear(bulk).append(
      h('span', { class: 'bulk-count' }, L(`已选 ${formatNumber(count)} 条`, `${formatNumber(count)} selected`)),
      button(L('标为已眼熟', 'Mark as familiar'), { iconName: 'checkCircle', onClick: () => setState(ids(), STATE.FAMILIAR) }),
      button(L('标为未眼熟', 'Mark as not familiar yet'), { iconName: 'reset', onClick: () => setState(ids(), STATE.LEARNING) }),
      button(L('删除', 'Delete'), { iconName: 'trash', kind: 'danger-ghost', onClick: () => removeCards(cards.filter((c) => selected.has(c.id))) }),
      h('span', { class: 'bulk-space' }),
      button(L('取消选择', 'Clear selection'), {
        onClick: () => {
          selected.clear();
          renderRows();
          renderBulk();
        },
      }),
    );
  }

  // ───────── 选择 ─────────

  function toggleOne(index, range) {
    const card = visible[index];
    if (!card) return;
    const on = !selected.has(card.id);
    // 按住 Shift 点选：把上次点的那行到这行之间全部设成同样的状态
    const from = range && lastChecked >= 0 ? Math.min(lastChecked, index) : index;
    const to = range && lastChecked >= 0 ? Math.max(lastChecked, index) : index;
    for (let i = from; i <= to; i++) {
      if (on) selected.add(visible[i].id);
      else selected.delete(visible[i].id);
    }
    lastChecked = index;
    renderRows();
    renderBulk();
  }

  function toggleAll() {
    const on = checkAll.checked;
    for (const card of visible) {
      if (on) selected.add(card.id);
      else selected.delete(card.id);
    }
    renderRows();
    renderBulk();
  }

  // ───────── 操作 ─────────

  function pickColor() {
    openPopover(
      colorBtn,
      h(
        'div',
        { class: 'palette' },
        DECK_COLORS.map((color) =>
          h('button', {
            class: `swatch ${color === deck.color ? 'on' : ''}`,
            type: 'button',
            title: color,
            'aria-label': L(`颜色 ${color}`, `Color ${color}`),
            style: { background: color },
            onClick: () => {
              closeMenu();
              ctx.call('updateDeck', deckId, { color });
            },
          }),
        ),
      ),
    );
  }

  function addCard() {
    openCardEditor({
      title: L('添加卡片', 'Add card'),
      continuous: true,
      onSave: async (value) => {
        await ctx.call('addCard', deckId, value);
        await load();
        // 新卡片在末尾：滚过去让用户看到它确实加上了
        if (filter === 'all' && !query) viewport.scrollTop = viewport.scrollHeight;
      },
    });
  }

  function editCard(card) {
    openCardEditor({
      title: L('编辑卡片', 'Edit card'),
      card,
      onSave: async (value) => {
        await ctx.call('updateCard', deckId, card.id, value);
        await load();
      },
    });
  }

  async function setState(ids, state) {
    await ctx.call('setCardsState', deckId, ids, state);
    selected.clear();
    await load();
  }

  async function removeCards(list) {
    if (!list.length) return;
    if (list.length > 1) {
      const ok = await confirmDialog({
        title: L(`删除 ${formatNumber(list.length)} 张卡片？`, `Delete ${formatNumber(list.length)} cards?`),
        message: L('卡片内容和它们的学习进度都会被删除，无法恢复。', 'The cards and their progress will be deleted. This cannot be undone.'),
        confirmLabel: L('删除', 'Delete'),
        danger: true,
      });
      if (!ok) return;
    }
    await ctx.call(
      'deleteCards',
      deckId,
      list.map((c) => c.id),
    );
    for (const card of list) selected.delete(card.id);
    await load();
    if (list.length === 1) {
      const [{ front, reading, accent, back, example, note }] = list;
      toast(L(`已删除「${front.length > 16 ? `${front.slice(0, 16)}…` : front}」`, `Deleted “${front.length > 16 ? `${front.slice(0, 16)}…` : front}”`), {
        action: {
          label: L('撤销', 'Undo'),
          onClick: async () => {
            await ctx.call('addCard', deckId, { front, reading, accent, back, example, note });
            if (!destroyed) load();
          },
        },
      });
    }
  }

  async function exportDeck(format) {
    const result = await ctx.call('exportDeck', deckId, format);
    if (result.saved) {
      toast(L('已导出', 'Exported'), { action: { label: L('在文件夹中显示', 'Show in Finder'), onClick: () => ctx.api.revealFile(result.path) } });
    }
  }

  async function resetProgress() {
    const ok = await confirmDialog({
      title: L('重置学习进度？', 'Reset progress?'),
      message: L(`「${deck.name}」里所有卡片的出现次数和「已眼熟」标记都会清零，从头开始轮换。卡片内容不受影响。`, `The seen counts and “Familiar” marks of every card in “${deck.name}” will be cleared and rotation starts over. The cards themselves are not affected.`),
      confirmLabel: L('重置', 'Reset'),
      danger: true,
    });
    if (!ok) return;
    await ctx.call('resetDeck', deckId);
    await load();
  }

  async function deleteDeck() {
    const ok = await confirmDialog({
      title: L(`删除「${deck.name}」？`, `Delete “${deck.name}”?`),
      message: L(`词库里的 ${formatNumber(deck.counts.total)} 张卡片和学习进度都会被删除，无法恢复。需要的话可以先导出备份。`, `The ${formatNumber(deck.counts.total)} ${plural(deck.counts.total, 'card')} in this deck and their progress will be deleted. This cannot be undone. Export a backup first if you need one.`),
      confirmLabel: L('删除词库', 'Delete deck'),
      danger: true,
    });
    if (ok) await ctx.call('deleteDeck', deckId);
  }

  // ───────── 给外面用的接口 ─────────

  return {
    update(state) {
      const next = state.decks.find((d) => d.id === deckId);
      if (!next) return;
      deck = next;
      renderHeader();
      // 别处（导入、弹幕上的标记、托盘菜单）改了这个词库：本地列表对不上就重新拉
      const local = countByState();
      const { counts } = next;
      const inSync = counts.total === cards.length && counts.familiar === local.familiar && counts.rotating === local.rotating;
      if (!inSync) load();
    },
    /** 弹幕每飘一条主进程会通知一次：隔一阵刷新一下「出现次数」。鼠标在列表上时不刷，免得行在手底下变。 */
    tick() {
      if (Date.now() - loadedAt < 8000 || hasOpenModal() || viewport.matches(':hover')) return;
      load();
    },
    destroy() {
      destroyed = true;
      cancelAnimationFrame(frame);
      clearTimeout(searchTimer);
      resizeObserver.disconnect();
      document.removeEventListener('keydown', onKeydown);
    },
  };
}

/**
 * @param {{ title: string, card?: { front: string, reading: string, back: string, example: string, note: string }, continuous?: boolean, onSave: (value: object) => Promise<void> }} options
 * continuous：保存后清空表单接着填下一张（连续添加）
 */
function openCardEditor({ title, card, continuous = false, onSave }) {
  const front = h('input', { class: 'input', type: 'text', maxLength: 200, placeholder: L('单词、术语或问题', 'Word, term or question'), value: card?.front || '' });
  const reading = h('input', { class: 'input', type: 'text', maxLength: 200, placeholder: L('假名、音标、拼音（可留空）', 'Kana, pronunciation, pinyin (optional)'), value: card?.reading || '' });
  const accent = h('input', { class: 'input', type: 'text', maxLength: 12, placeholder: L('日语音调：0、1、2…（可留空）', 'Japanese pitch accent: 0, 1, 2… (optional)'), title: L('0 = 平板型，n = 读到第 n 拍之后下降；有几种读法用逗号隔开，例如 3,0', '0 = flat, n = pitch drops after the nth mora. Separate multiple readings with commas, e.g. 3,0'), value: card?.accent || '' });
  const back = h('textarea', { class: 'input', rows: 3, maxLength: 2000, placeholder: L('释义、答案或解释（可留空）', 'Meaning, answer or explanation (optional)') });
  const example = h('textarea', { class: 'input', rows: 2, maxLength: 1000, placeholder: L('例句（可留空）', 'Example sentence (optional)') });
  const note = h('textarea', { class: 'input', rows: 2, maxLength: 2000, placeholder: L('助记、补充…只在鼠标悬停弹幕时显示（可留空）', 'Mnemonic, extra notes… shown only when hovering a floating word (optional)') });
  back.value = card?.back || '';
  example.value = card?.example || '';
  note.value = card?.note || '';
  const inputs = { front, reading, accent, back, example, note };
  const hint = h('span', { class: 'modal-hint' }, continuous ? L('⌘/Ctrl + Enter 添加下一张', '⌘/Ctrl + Enter to add the next card') : '');

  let saving = false;
  const save = async () => {
    if (saving) return;
    const value = Object.fromEntries(Object.entries(inputs).map(([field, input]) => [field, input.value.trim()]));
    if (!value.front) {
      front.classList.add('invalid');
      front.focus();
      return;
    }
    saving = true;
    try {
      await onSave(value);
    } finally {
      saving = false;
    }
    if (continuous) {
      for (const input of Object.values(inputs)) input.value = '';
      const shown = value.front.length > 14 ? `${value.front.slice(0, 14)}…` : value.front;
      hint.textContent = L(`已添加「${shown}」，可以接着填下一张`, `Added “${shown}”. You can fill in the next card`);
      front.focus();
    } else {
      modal.close();
    }
  };

  front.addEventListener('input', () => front.classList.remove('invalid'));
  // 在单行输入框里按回车是想接着填下一项，不是提交
  const enterMovesTo = (input, next) =>
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !event.isComposing && !event.metaKey && !event.ctrlKey) {
        event.preventDefault();
        next.focus();
      }
    });
  enterMovesTo(front, reading);
  enterMovesTo(reading, back);
  const body = h(
    'form',
    {
      class: 'form',
      onSubmit: (event) => {
        event.preventDefault();
        save();
      },
      onKeydown: (event) => {
        if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
          event.preventDefault();
          save();
        }
      },
    },
    h(
      'div',
      { class: 'field-row' },
      h('label', { class: 'field' }, h('span', null, L('正面', 'Front')), front),
      h('label', { class: 'field' }, h('span', null, L('读音', 'Reading')), reading),
    ),
    h('label', { class: 'field' }, h('span', null, L('音调', 'Pitch accent')), accent),
    h('label', { class: 'field' }, h('span', null, L('背面', 'Back')), back),
    h('label', { class: 'field' }, h('span', null, L('例句', 'Example')), example),
    h('label', { class: 'field' }, h('span', null, L('备注', 'Note')), note),
  );
  const modal = openModal({
    title,
    width: 520,
    body,
    footer: [
      hint,
      button(continuous ? L('关闭', 'Close') : L('取消', 'Cancel'), { onClick: () => modal.close() }),
      button(continuous ? L('添加', 'Add') : L('保存', 'Save'), { kind: 'primary', onClick: save }),
    ],
  });
}
