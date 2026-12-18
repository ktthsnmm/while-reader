// 设置页共用体验组件：场景预设、吸顶工具栏（搜索 + 已改动筛选 + 分组导航）、
// 可展开详情的设置行、联动禁用提示、分组/单行/全局重置（带撤销）。

import { L, plural } from '../../shared/i18n.js';
import { button, h, icon, toast } from './dom.js';

/** 比较两个设置值是否相等（浮点容差，避免 0.8500000000000001 之类误判） */
export function settingEqual(a, b) {
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b) < 1e-6;
  return a === b;
}

/** 找出给定键集合里与默认值不同的键 */
export function modifiedKeys(current, defaults, keys) {
  return keys.filter((k) => !settingEqual(current[k], defaults[k]));
}

/** 批量改设置并弹带「撤销」的提示条 */
export function applyWithUndo({ current, patch, apply, message }) {
  const before = {};
  let changed = false;
  for (const [k, v] of Object.entries(patch)) {
    if (!settingEqual(current[k], v)) {
      before[k] = current[k];
      changed = true;
    }
  }
  if (!changed) return false;
  apply(patch);
  toast(message, {
    duration: 6000,
    action: {
      label: L('撤销', 'Undo'),
      onClick: () => apply(before),
    },
  });
  return true;
}

/**
 * 构建一行设置：
 * - 支持「简短说明 + 可点击展开的详细说明」（减轻长段文字负担）
 * - 支持「已改动」蓝绿圆点 + 单项恢复默认按钮
 * - 支持「联动不可用」原因标签 + 一键开启前置开关
 * - 开关类行：点文字区也能直接切换
 *
 * @param {{
 *   title: string | Node,
 *   desc?: string | Node | null,
 *   detail?: string | Node | null,
 *   control: HTMLElement,
 *   keys?: string[],
 *   keywords?: string,
 *   nested?: boolean,
 *   extra?: Node | null,
 *   onReset?: () => void,
 * }} opts
 */
export function settingRow({ title, desc, detail, control, keys = [], keywords = '', nested = false, extra = null, onReset }) {
  const modifiedDot = h('span', {
    class: 'set-mod-dot',
    hidden: true,
    title: L('已偏离默认设置', 'Changed from default'),
    'aria-hidden': 'true',
  });
  const depBadge = h('span', { class: 'set-dep-badge', hidden: true });
  const depAction = h('button', { class: 'link-btn set-dep-action', type: 'button', hidden: true });
  let depHandler = null;
  depAction.addEventListener('click', (e) => {
    e.stopPropagation();
    depHandler?.();
  });

  const resetBtn = onReset
    ? h(
        'button',
        {
          class: 'set-row-reset',
          type: 'button',
          hidden: true,
          title: L('恢复这项为默认', 'Reset this setting to default'),
          'aria-label': L('恢复默认', 'Reset to default'),
          onClick: (e) => {
            e.stopPropagation();
            onReset();
          },
        },
        icon('reset', 12),
      )
    : null;

  let detailBox = null;
  let detailToggle = null;
  if (detail) {
    detailBox = h('div', { class: 'set-detail', hidden: true }, detail);
    detailToggle = h(
      'button',
      {
        class: 'set-info-btn',
        type: 'button',
        'aria-expanded': 'false',
        title: L('展开详细说明', 'Show details'),
        onClick: (e) => {
          e.stopPropagation();
          const open = detailBox.hidden;
          detailBox.hidden = !open;
          detailToggle.setAttribute('aria-expanded', String(open));
          detailToggle.classList.toggle('on', open);
        },
      },
      icon('info', 13),
    );
  }

  const titleLine = h('div', { class: 'set-title-line' }, h('div', { class: 'set-title' }, title), modifiedDot, detailToggle, depBadge, depAction);
  const textCol = h('div', { class: 'set-text' }, titleLine, desc ? h('div', { class: 'set-desc' }, desc) : null, detailBox, extra);
  const controlCol = h('div', { class: 'set-control' }, resetBtn, control);
  const el = h('div', { class: `set-row${nested ? ' is-nested' : ''}` }, textCol, controlCol);

  // 如果是单个 switch 开关：点击行内文字区也能轻松切换，扩大点击热区
  const isSwitch = control instanceof HTMLInputElement && control.type === 'checkbox' && control.classList.contains('switch');
  if (isSwitch) {
    el.classList.add('is-toggle-row');
    textCol.addEventListener('click', (e) => {
      if (control.disabled || el.classList.contains('is-inactive')) return;
      if (e.target instanceof Element && e.target.closest('button, a, input, select, textarea, .set-detail')) return;
      if (window.getSelection()?.toString()) return;
      control.click();
    });
  }

  const searchBlob = () =>
    `${el.textContent || ''} ${detailBox?.textContent || ''} ${keywords}`.toLowerCase().replace(/\s+/g, ' ');

  return {
    el,
    keys,
    searchBlob,
    setModified(mod) {
      el.classList.toggle('is-modified', !!mod);
      modifiedDot.hidden = !mod;
      if (resetBtn) resetBtn.hidden = !mod;
    },
    setInactive(inactive, reason = '', action = null) {
      el.classList.toggle('is-inactive', !!inactive);
      depBadge.hidden = !inactive || !reason;
      depBadge.textContent = reason || '';
      if (inactive && action) {
        depAction.hidden = false;
        depAction.textContent = action.label;
        depHandler = action.onClick;
      } else {
        depAction.hidden = true;
        depHandler = null;
      }
      if (typeof control.setDisabled === 'function') control.setDisabled(!!inactive);
      else if (control instanceof HTMLInputElement || control instanceof HTMLSelectElement) control.disabled = !!inactive;
    },
    /** 只在标题旁挂一句说明，不变灰、不锁控件；行已经 setInactive 时不动 */
    setNote(note = '') {
      if (el.classList.contains('is-inactive')) return;
      depBadge.hidden = !note;
      depBadge.textContent = note || '';
    },
  };
}

/**
 * 带分组标题、改动计数、组内一键重置的设置区块。
 * @param {{
 *   id: string,
 *   title: string,
 *   badge?: string | null,
 *   keys?: string[],
 *   rows: Array<ReturnType<typeof settingRow> | HTMLElement | null>,
 *   onResetSection?: () => void,
 * }} opts
 */
export function settingSection({ id, title, badge = null, keys = [], rows, onResetSection }) {
  const validItems = rows.filter(Boolean);
  const rowHandles = validItems.filter((item) => item && typeof item === 'object' && 'el' in item && 'searchBlob' in item);
  const card = h(
    'div',
    { class: 'set-card' },
    validItems.map((item) => (item instanceof Node ? item : item.el)),
  );
  const modCount = h('span', { class: 'set-sec-mod', hidden: true });
  const resetBtn = onResetSection
    ? h(
        'button',
        {
          class: 'link-btn set-sec-reset',
          type: 'button',
          hidden: true,
          onClick: onResetSection,
        },
        L('恢复本组默认', 'Reset section'),
      )
    : null;
  const head = h(
    'div',
    { class: 'set-sec-head' },
    h('h3', null, title, badge ? h('span', { class: 'set-sec-badge' }, badge) : null, modCount),
    resetBtn,
  );
  const el = h('section', { class: 'set-section', id: `sec-${id}`, dataset: { sec: id } }, head, card);

  return {
    id,
    title,
    el,
    card,
    keys,
    rows: rowHandles,
    updateModified(current, defaults) {
      let count = 0;
      for (const r of rowHandles) {
        const mod = r.keys.length > 0 && r.keys.some((k) => !settingEqual(current[k], defaults[k]));
        r.setModified(mod);
        if (mod) count += 1;
      }
      const keyMods = keys.length ? modifiedKeys(current, defaults, keys).length : count;
      modCount.hidden = keyMods === 0;
      modCount.textContent = L(`${keyMods} 项已改`, `${keyMods} changed`);
      if (resetBtn) resetBtn.hidden = keyMods === 0;
      return keyMods;
    },
  };
}

/**
 * 场景预设条：一键套用组合配置，高亮当前匹配的预设，点击后带「撤销」提示。
 * @param {{
 *   title?: string,
 *   presets: Array<{ id: string, label: string, desc: string, patch: Record<string, any> }>,
 *   getCurrent: () => Record<string, any>,
 *   onApply: (preset: { id: string, label: string, patch: Record<string, any> }) => void,
 * }} opts
 */
export function createPresetBar({ title = L('场景预设', 'Presets'), presets, getCurrent, onApply }) {
  const chips = presets.map((preset) => {
    const btn = h(
      'button',
      {
        class: 'preset-chip',
        type: 'button',
        title: preset.desc,
        onClick: () => onApply(preset),
      },
      h('span', { class: 'preset-name' }, preset.label),
      h('span', { class: 'preset-desc' }, preset.desc),
    );
    return { preset, btn };
  });

  const el = h(
    'div',
    { class: 'preset-bar' },
    h('div', { class: 'preset-head' }, icon('sparkles', 14), h('span', null, title)),
    h('div', { class: 'preset-list' }, chips.map((c) => c.btn)),
  );

  function sync() {
    const current = getCurrent();
    for (const { preset, btn } of chips) {
      const match = Object.entries(preset.patch).every(([k, v]) => settingEqual(current[k], v));
      btn.classList.toggle('on', match);
      btn.setAttribute('aria-pressed', String(match));
    }
  }

  sync();
  return { el, sync };
}

/**
 * 顶部交互工具栏：实时搜索（支持 ⌘F / `/`）、仅看已改动、分类跳转导航（带滚动高亮）。
 *
 * @param {{
 *   scrollContainer: HTMLElement,
 *   sections: Array<{ id: string, title: string, el: HTMLElement, rows?: Array<any>, searchableText?: () => string }>,
 *   onFilterChange?: (info: { query: string, onlyModified: boolean, matchedCount: number }) => void,
 *   placeholder?: string,
 * }} opts
 */
export function createSearchNav({ scrollContainer, sections, onFilterChange, placeholder }) {
  let query = '';
  let onlyModified = false;
  let activeId = sections[0]?.id ?? '';

  const searchInput = h('input', {
    class: 'set-search-input',
    type: 'search',
    placeholder: placeholder || L('搜索设置（字号、朗读、快捷键、语言…）', 'Search settings (font, speech, shortcut, language…)'),
    'aria-label': L('搜索设置', 'Search settings'),
    onInput: () => {
      query = searchInput.value.trim();
      clearBtn.hidden = !query;
      applyFilter();
    },
    onKeydown: (e) => {
      if (e.key === 'Escape' && query) {
        e.stopPropagation();
        clearSearch();
      }
    },
  });

  const clearBtn = h(
    'button',
    {
      class: 'set-search-clear',
      type: 'button',
      hidden: true,
      title: L('清除搜索', 'Clear search'),
      'aria-label': L('清除搜索', 'Clear search'),
      onClick: () => clearSearch(),
    },
    icon('x', 13),
  );

  const kbdHint = h('span', { class: 'set-search-kbd', 'aria-hidden': 'true' }, '/');

  const modFilterBtn = h(
    'button',
    {
      class: 'set-filter-pill',
      type: 'button',
      'aria-pressed': 'false',
      title: L('只显示偏离默认值的设置', 'Show only settings changed from defaults'),
      onClick: () => {
        onlyModified = !onlyModified;
        modFilterBtn.classList.toggle('on', onlyModified);
        modFilterBtn.setAttribute('aria-pressed', String(onlyModified));
        applyFilter();
      },
    },
    L('已改动', 'Modified'),
  );
  const modCountBadge = h('span', { class: 'set-filter-count' }, '0');
  modFilterBtn.append(modCountBadge);
  modFilterBtn.hidden = true;

  const navButtons = new Map();
  const navBar = h(
    'nav',
    { class: 'set-nav', 'aria-label': L('设置分类', 'Settings sections') },
    sections.map((sec) => {
      const btn = h(
        'button',
        {
          class: `set-nav-pill${sec.id === activeId ? ' on' : ''}`,
          type: 'button',
          onClick: () => {
            if (query || onlyModified) {
              query = '';
              onlyModified = false;
              searchInput.value = '';
              clearBtn.hidden = true;
              modFilterBtn.classList.remove('on');
              modFilterBtn.setAttribute('aria-pressed', 'false');
              applyFilter();
            }
            setActive(sec.id);
            sec.el.scrollIntoView({ behavior: 'smooth', block: 'start' });
          },
        },
        sec.title,
      );
      navButtons.set(sec.id, btn);
      return btn;
    }),
  );

  const emptyState = h(
    'div',
    { class: 'set-empty', hidden: true },
    h('p', null, L('没有找到匹配的设置项。', 'No matching settings found.')),
    button(L('清除筛选', 'Clear filter'), { onClick: () => clearAllFilters() }),
  );

  const el = h(
    'div',
    { class: 'set-toolbar' },
    h(
      'div',
      { class: 'set-toolbar-top' },
      h('div', { class: 'set-search-box' }, icon('search', 14), searchInput, kbdHint, clearBtn),
      modFilterBtn,
    ),
    navBar,
  );

  function setActive(id) {
    activeId = id;
    for (const [secId, btn] of navButtons) btn.classList.toggle('on', secId === id);
  }

  function clearSearch() {
    query = '';
    searchInput.value = '';
    clearBtn.hidden = true;
    applyFilter();
    searchInput.focus();
  }

  function clearAllFilters() {
    query = '';
    onlyModified = false;
    searchInput.value = '';
    clearBtn.hidden = true;
    modFilterBtn.classList.remove('on');
    modFilterBtn.setAttribute('aria-pressed', 'false');
    applyFilter();
  }

  function applyFilter() {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    const filtering = terms.length > 0 || onlyModified;
    let totalVisible = 0;

    for (const sec of sections) {
      const secTitle = sec.title.toLowerCase();
      const secMatchesQuery = terms.length > 0 && terms.every((t) => secTitle.includes(t));

      if (sec.rows && sec.rows.length) {
        let visibleInSec = 0;
        for (const r of sec.rows) {
          const blob = r.searchBlob();
          const matchQ = terms.length === 0 || secMatchesQuery || terms.every((t) => blob.includes(t));
          const matchM = !onlyModified || r.el.classList.contains('is-modified');
          const show = matchQ && matchM;
          r.el.classList.toggle('is-filtered-out', !show);
          if (show) visibleInSec += 1;
        }
        sec.el.classList.toggle('is-filtered-out', visibleInSec === 0);
        totalVisible += visibleInSec;
      } else {
        // 外部挂载的区块
        const text = (sec.searchableText ? sec.searchableText() : sec.el.textContent || '').toLowerCase();
        const matchQ = terms.length === 0 || secMatchesQuery || terms.every((t) => text.includes(t));
        const show = matchQ && !onlyModified;
        sec.el.classList.toggle('is-filtered-out', !show);
        if (show) totalVisible += 1;
      }
    }

    scrollContainer.classList.toggle('is-filtering', filtering);
    navBar.classList.toggle('is-dimmed', filtering);
    emptyState.hidden = !filtering || totalVisible > 0;
    onFilterChange?.({ query, onlyModified, matchedCount: totalVisible });
  }

  // 滚动联动当前分类高亮
  let scrollRaf = 0;
  function onScroll() {
    if (scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      const top = scrollContainer.getBoundingClientRect().top + 140;
      let current = sections[0]?.id ?? '';
      for (const sec of sections) {
        if (sec.el.classList.contains('is-filtered-out')) continue;
        if (sec.el.getBoundingClientRect().top <= top) current = sec.id;
      }
      if (current && current !== activeId) setActive(current);
    });
  }
  scrollContainer.addEventListener('scroll', onScroll, { passive: true });

  // ⌘F / `/` 快速聚焦搜索框（隐藏在后台标签页时不抢快捷键）
  function onKeydown(e) {
    if (scrollContainer.hidden || !scrollContainer.isConnected || scrollContainer.offsetParent === null) return;
    const target = e.target;
    const typing = target instanceof HTMLElement && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable);
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      searchInput.focus();
      searchInput.select();
    } else if (!typing && !e.metaKey && !e.ctrlKey && !e.altKey && e.key === '/') {
      e.preventDefault();
      searchInput.focus();
    }
  }
  document.addEventListener('keydown', onKeydown);

  return {
    el,
    emptyState,
    updateModifiedCount(n) {
      modCountBadge.textContent = String(n);
      modFilterBtn.hidden = n === 0 && !onlyModified;
      if (n === 0 && onlyModified) clearAllFilters();
    },
    isFiltering: () => Boolean(query || onlyModified),
    reapply: applyFilter,
    destroy() {
      cancelAnimationFrame(scrollRaf);
      scrollContainer.removeEventListener('scroll', onScroll);
      document.removeEventListener('keydown', onKeydown);
    },
  };
}

/**
 * 预览底色切换按钮组（对比双色 / 浅色桌面 / 深色桌面）。
 * @param {(bg: 'split' | 'light' | 'dark') => void} onChange
 */
export function createBgSwitcher(onChange) {
  let value = 'split';
  const options = [
    { value: 'split', iconName: 'contrast', label: L('双色对比', 'Split') },
    { value: 'light', iconName: 'sun', label: L('浅色底', 'Light') },
    { value: 'dark', iconName: 'moon', label: L('深色底', 'Dark') },
  ];
  const buttons = options.map((opt) =>
    h(
      'button',
      {
        class: `preview-tool-btn${opt.value === value ? ' on' : ''}`,
        type: 'button',
        title: opt.label,
        'aria-label': opt.label,
        'aria-pressed': String(opt.value === value),
        onClick: () => {
          value = opt.value;
          buttons.forEach((b, i) => {
            const on = options[i].value === value;
            b.classList.toggle('on', on);
            b.setAttribute('aria-pressed', String(on));
          });
          onChange(value);
        },
      },
      icon(opt.iconName, 13),
    ),
  );
  return h('div', { class: 'preview-bg-switch', role: 'group', 'aria-label': L('预览背景', 'Preview background') }, buttons);
}

/** 格式化「改动了 N 项」的提示 */
export function resetConfirmLabel(count) {
  return L(`恢复默认 (${count})`, `Reset (${count})`);
}

export function presetToastText(label) {
  return L(`已切换为「${label}」预设`, `Applied “${label}” preset`);
}

export function resetToastText(scopeLabel, count) {
  return L(`已将${scopeLabel}的 ${count} 项设置恢复为默认`, `Reset ${count} ${plural(count, 'setting')} in ${scopeLabel} to defaults`);
}
