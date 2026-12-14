// 导入对话框：选文件或粘贴文本 → 实时预览解析结果 → 导入到新词库或已有词库。

import { DELIMITER_LABELS, MAX_CARDS_PER_IMPORT, decodeBytes, parseImport } from '../../shared/parse-import.js';
import { IS_EN, L, plural } from '../../shared/i18n.js';
import { pdfPagesToText } from '../../shared/pdf-table.js';
import { button, clear, formatNumber, h, icon, openModal, toast } from './dom.js';

const MAX_FILE_BYTES = 20 * 1024 * 1024;
const MAX_EDITABLE_CHARS = 300_000;
const PREVIEW_ROWS = 100;
const NEW_DECK = '__new__';
const ALL_SHEETS = 'all';
const DROP_PROMPT = L('把文件拖到这里，或点击选择', 'Drop a file here, or click to choose');

const FORMAT_EXAMPLES_ZH = [
  ['单词表，一行一条', 'abandon v. 放弃\ngive up 放弃'],
  ['用 Tab、" - "、冒号、等号分隔', '光速 - 约 3×10⁸ m/s\n机会成本：放弃的选择里价值最高的那个'],
  ['带表头的表格（CSV、Excel、Markdown 表格）：按列名对应', '单词,发音,释义,例句\n生じる,しょうじる,产生,カビが生じる。/发霉'],
  ['Excel', '直接把 .xlsx 拖进来。有好几张工作表时默认全部导入，也可以只选其中一张；每张表各用各的表头'],
  ['PDF', '词典 App 导出的词单表格（比如 MOJi辞書 的「发音 / 单词 / 释义 / 例句」），直接把 .pdf 拖进来'],
  ['Markdown 列表，或「标题 + 正文」', '- **TCP**：传输控制协议\n\n## 三次握手\nSYN → SYN+ACK → ACK'],
  ['问答', 'Q: 人体最大的器官？\nA: 皮肤'],
  ['JSON', '[{"front": "apple", "reading": "ˈæpl", "back": "苹果", "example": "an apple a day"}]'],
  ['Anki', '在 Anki 里选「导出 → 笔记（纯文本）」，把得到的 .txt 拖进来'],
];

const FORMAT_EXAMPLES_EN = [
  ['Word list, one per line', "頑張る to do one's best\n見透かす to see through"],
  ['Separated by Tab, " - ", a colon or an equals sign', "頑張る - to do one's best\n見透かす: to see through\n生じる = to arise"],
  ['Table with a header row (CSV, Excel, Markdown table): columns are matched by name', 'word,reading,meaning,example\n生じる,しょうじる,to arise,カビが生じる。/ Mold grows.'],
  ['Excel', 'Drag in an .xlsx file. If it has several sheets, all are imported by default, or you can pick just one. Each sheet uses its own header row'],
  ['PDF', 'A word list table exported from a dictionary app (for example the Reading / Word / Meaning / Example columns from MOJi Dictionary). Drag in the .pdf'],
  ['Markdown list, or "heading + text"', '- **TCP**: Transmission Control Protocol\n\n## Three-way handshake\nSYN → SYN+ACK → ACK'],
  ['Q&A', 'Q: What is the largest organ of the human body?\nA: The skin'],
  ['JSON', '[{"front": "頑張る", "reading": "がんばる", "back": "to do one\'s best", "example": "毎日頑張る。"}]'],
  ['Anki', 'In Anki choose "Export → Notes in Plain Text", then drag in the .txt file'],
];

const FORMAT_EXAMPLES = IS_EN ? FORMAT_EXAMPLES_EN : FORMAT_EXAMPLES_ZH;

// 分隔方式的英文名（parse-import.js 的 DELIMITER_LABELS 目前只有中文；只用于显示）
const DELIMITER_LABELS_EN = {
  auto: 'Auto-detect',
  tab: 'Tab',
  comma: 'Comma ,',
  semicolon: 'Semicolon ;',
  pipe: 'Pipe |',
  dash: 'Dash " - "',
  colon: 'Colon :',
  equals: 'Equals =',
  spaces: 'Two or more spaces',
  space: 'First space',
  smart: 'Latin + CJK (smart split)',
  none: 'No separator (whole line is the front)',
};
const delimiterLabel = (key) => (IS_EN ? DELIMITER_LABELS_EN[key] || DELIMITER_LABELS[key] : DELIMITER_LABELS[key]);

// 预览表格里除了正面、背面之外的列：有内容才显示
const EXTRA_COLUMNS = [
  ['reading', L('读音', 'Reading')],
  ['example', L('例句', 'Example')],
  ['note', L('备注', 'Note')],
];

function describeFormat(result) {
  if (result.format === 'json') return 'JSON';
  if (result.format === 'qa') return L('问答（Q / A）', 'Q&A (Q / A)');
  const label = delimiterLabel(result.delimiter) || '';
  if (result.format === 'table') return L(`表格，${label}分隔`, `Table, separated by ${label}`);
  if (result.delimiter === 'none') return L('一行一条，只有正面', 'One per line, front only');
  return L(`一行一条，按「${label}」切分`, `One per line, split by “${label}”`);
}

const startsWith = (bytes, ...signature) => signature.every((b, i) => bytes[i] === b);

/** 以 "%PDF" 开头的是 PDF */
const isPdf = (bytes) => startsWith(bytes, 0x25, 0x50, 0x44, 0x46);

/** 以 "PK" 开头的是压缩包：可能是 Excel 表格（.xlsx），也可能是 Word 文档、Anki 牌组这些读不了的 */
const isZip = (bytes) => startsWith(bytes, 0x50, 0x4b, 0x03, 0x04);
const ZIP_HINT = L(
  '这是 Word / Anki 牌组这类打包格式，没法直接读。Anki 请「导出 → 笔记（纯文本）」后再导入；别的表格请另存为 .xlsx 或 CSV。',
  'This is a packaged format such as a Word file or an Anki deck, which cannot be read directly. For Anki, choose “Export → Notes in Plain Text” first and import that; for other spreadsheets, save as .xlsx or CSV.',
);

/** 不是文本的文件直接解码只会得到乱码。 */
function binaryHint(bytes, name) {
  // 旧版 Office 的文件格式；加了密码的 .xlsx 外面套的也是这一层
  if (startsWith(bytes, 0xd0, 0xcf, 0x11, 0xe0) && /\.xl\w+$/i.test(name)) {
    return L('这是旧版 Excel 的 .xls，或者加了密码的表格，没法直接读。请在 Excel 里另存为不带密码的 .xlsx 再导入。', 'This is an old Excel .xls file or a password-protected spreadsheet, which cannot be read directly. In Excel, save it as an .xlsx without a password and import that.');
  }
  const hasBom = startsWith(bytes, 0xff, 0xfe) || startsWith(bytes, 0xfe, 0xff);
  if (!hasBom && bytes.subarray(0, 4096).includes(0)) return L('这个文件不是文本格式，无法导入。', 'This file is not in a text format and cannot be imported.');
  return null;
}

/**
 * @param {object} ctx
 * @param {{ deckId?: string, file?: File }} [options] deckId：默认导入到哪个词库；file：打开时直接载入的文件
 */
export function openImportDialog(ctx, { deckId, file } = {}) {
  const decks = ctx.getState().decks;
  let text = '';
  let fileName = '';
  /** 文件太大时文本框只显示开头，此时不让编辑（否则会用残缺的文本覆盖完整内容） */
  let truncatedView = false;
  let result = parseImport('');
  /** 载入的是 Excel 文件时，这里是它的各张工作表；别的来源是 null */
  let workbook = null;
  let nameEdited = false;
  let parseTimer = 0;
  let importing = false;

  // ───────── 左栏：来源 ─────────

  const fileInput = h('input', {
    type: 'file',
    class: 'visually-hidden',
    accept: '.txt,.csv,.tsv,.xlsx,.xlsm,.json,.md,.markdown,.pdf,text/*,application/json,application/pdf,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    onChange: () => {
      if (fileInput.files[0]) loadFile(fileInput.files[0]);
      fileInput.value = '';
    },
  });
  const dropTitle = h('div', { class: 'drop-title' }, DROP_PROMPT);
  const dropzone = h(
    'label',
    { class: 'dropzone' },
    fileInput,
    icon('file', 22),
    h('div', null, dropTitle, h('div', { class: 'drop-sub' }, L('TXT · CSV · Excel · JSON · Markdown · PDF · Anki 文本', 'TXT · CSV · Excel · JSON · Markdown · PDF · Anki text'))),
  );
  const textarea = h('textarea', {
    class: 'input import-text',
    spellcheck: false,
    placeholder: L(
      '或者直接把内容粘贴到这里，一行一条：\n\nabandon v. 放弃\nability n. 能力\n光速 - 约 3×10⁸ m/s',
      "Or paste your content here, one per line:\n\n頑張る to do one's best\n見透かす to see through\n生じる - to arise",
    ),
    onInput: () => {
      if (truncatedView) return;
      text = textarea.value;
      scheduleParse();
    },
  });

  // ───────── 左栏：选项 ─────────

  // Excel 文件里有好几张工作表时才出现
  const sheet = h('select', { class: 'select', 'aria-label': L('工作表', 'Sheet'), onChange: showSheet });
  const sheetRow = h('label', { class: 'option-row', hidden: true }, h('span', null, L('工作表', 'Sheet')), sheet);
  const delimiter = h(
    'select',
    { class: 'select', 'aria-label': L('分隔方式', 'Separator'), onChange: parse },
    Object.keys(DELIMITER_LABELS).map((value) => h('option', { value }, delimiterLabel(value))),
  );
  const header = h('input', { type: 'checkbox', class: 'check', onChange: parse });
  const swap = h('input', { type: 'checkbox', class: 'check', onChange: parse });

  const target = h(
    'select',
    { class: 'select', 'aria-label': L('导入到', 'Import to'), onChange: syncTarget },
    h('option', { value: NEW_DECK }, L('新建词库', 'New deck')),
    decks.map((d) => h('option', { value: d.id }, d.name)),
  );
  target.value = decks.some((d) => d.id === deckId) ? deckId : NEW_DECK;
  const deckName = h('input', {
    class: 'input',
    type: 'text',
    maxLength: 80,
    placeholder: L('新词库的名字', 'Name of the new deck'),
    'aria-label': L('新词库的名字', 'Name of the new deck'),
    onInput: () => {
      nameEdited = true;
    },
  });
  const skipExisting = h('input', { type: 'checkbox', class: 'check', checked: true });
  const skipRow = h('label', { class: 'option' }, skipExisting, h('span', null, L('跳过词库里已有的条目（按正面判断）', 'Skip cards already in the deck (matched by front)')));
  const headerRow = h('label', { class: 'option' }, header, h('span', null, L('第一行是表头，跳过它', 'First row is a header, skip it')));

  // ───────── 右栏：预览 ─────────

  const summary = h('div', { class: 'preview-summary' });
  const previewBody = h('div', { class: 'preview-body' });
  const helpPanel = h(
    'div',
    { class: 'help-panel', hidden: true },
    FORMAT_EXAMPLES.map(([title, example]) => h('div', { class: 'help-item' }, h('div', { class: 'help-title' }, title), h('pre', null, example))),
  );
  const helpBtn = h(
    'button',
    {
      class: 'link-btn',
      type: 'button',
      onClick: () => {
        helpPanel.hidden = !helpPanel.hidden;
        previewBody.hidden = !helpPanel.hidden;
        helpBtn.textContent = helpPanel.hidden ? L('支持哪些格式？', 'Supported formats') : L('返回预览', 'Back to preview');
      },
    },
    L('支持哪些格式？', 'Supported formats'),
  );

  const importBtn = button(L('导入', 'Import'), { kind: 'primary', onClick: doImport });
  const body = h(
    'div',
    { class: 'import' },
    h(
      'div',
      { class: 'import-left' },
      dropzone,
      textarea,
      h(
        'div',
        { class: 'options' },
        sheetRow,
        h('label', { class: 'option-row' }, h('span', null, L('分隔方式', 'Separator')), delimiter),
        headerRow,
        h('label', { class: 'option' }, swap, h('span', null, L('交换正面和背面', 'Swap front and back'))),
        h('div', { class: 'option-sep' }),
        h('label', { class: 'option-row' }, h('span', null, L('导入到', 'Import to')), target),
        deckName,
        skipRow,
      ),
    ),
    h('div', { class: 'import-right' }, h('div', { class: 'preview-head' }, summary, helpBtn), previewBody, helpPanel),
  );

  const modal = openModal({
    title: L('导入内容', 'Import content'),
    width: 920,
    body,
    footer: [button(L('取消', 'Cancel'), { onClick: () => modal.close() }), importBtn],
    onClose: () => clearTimeout(parseTimer),
  });
  modal.el.classList.add('modal-wide');

  // 拖到对话框上的文件由这里接手
  modal.el.addEventListener('dragover', (event) => {
    if (event.dataTransfer?.types.includes('Files')) {
      event.preventDefault();
      dropzone.classList.add('over');
    }
  });
  modal.el.addEventListener('dragleave', () => dropzone.classList.remove('over'));
  modal.el.addEventListener('drop', (event) => {
    dropzone.classList.remove('over');
    const dropped = event.dataTransfer?.files?.[0];
    if (dropped) {
      event.preventDefault();
      loadFile(dropped);
    }
  });

  syncTarget();
  render();
  if (file) loadFile(file);
  else textarea.focus();

  // ───────── 逻辑 ─────────

  async function loadFile(f) {
    // 电子书不是词单：交给「读书」去导入
    if (/\.epub$/i.test(f.name)) {
      modal.close();
      ctx.importBook(f);
      return;
    }
    if (f.size > MAX_FILE_BYTES) {
      toast(L('文件太大了（上限 20 MB）', 'File is too large (limit 20 MB)'), { kind: 'error' });
      return;
    }
    let bytes;
    try {
      bytes = new Uint8Array(await f.arrayBuffer());
    } catch (err) {
      toast(L(`读取文件失败：${err?.message || err}`, `Could not read the file: ${err?.message || err}`), { kind: 'error' });
      return;
    }
    if (isPdf(bytes)) {
      await loadPdf(f, bytes);
      return;
    }
    if (isZip(bytes)) {
      await loadXlsx(f, bytes);
      return;
    }
    const problem = binaryHint(bytes, f.name);
    if (problem) {
      toast(problem, { kind: 'error', duration: 8000 });
      return;
    }
    setWorkbook(null);
    setSource(decodeBytes(bytes), f.name, L(`已载入 ${f.name}`, `Loaded ${f.name}`));
  }

  /** Excel 表格：主进程把每张工作表还原成 Tab 分隔的文本，之后和普通文本文件走同一条路。 */
  async function loadXlsx(f, bytes) {
    dropTitle.textContent = L(`正在读取 ${f.name}…`, `Reading ${f.name}…`);
    let book;
    try {
      book = await ctx.api.readXlsx(bytes);
    } catch (err) {
      console.error(err);
      book = { ok: false, message: L(`读取文件失败：${err?.message || err}`, `Could not read the file: ${err?.message || err}`) };
    }
    if (!book.ok) {
      dropTitle.textContent = fileName ? L(`已载入 ${fileName}`, `Loaded ${fileName}`) : DROP_PROMPT;
      toast(book.code === 'not-xlsx' ? ZIP_HINT : book.message, { kind: 'error', duration: 8000 });
      return;
    }
    setWorkbook(book);
    const count = book.sheets.length;
    setSource(book.text, f.name, L(`已载入 ${f.name}${count > 1 ? `（${count} 张工作表）` : ''}`, `Loaded ${f.name}${count > 1 ? ` (${count} sheets)` : ''}`));
  }

  function setWorkbook(book) {
    workbook = book;
    const many = !!book && book.sheets.length > 1;
    sheetRow.hidden = !many;
    clear(sheet);
    if (!many) return;
    sheet.append(
      h('option', { value: ALL_SHEETS }, L(`全部 ${book.sheets.length} 张`, `All ${book.sheets.length} sheets`)),
      ...book.sheets.map((s, i) => h('option', { value: String(i) }, L(`${s.name}（${formatNumber(s.rows)} 行）`, `${s.name} (${formatNumber(s.rows)} ${plural(s.rows, 'row')})`))),
    );
    sheet.value = ALL_SHEETS;
  }

  /** 换一张工作表看：文本框里换成那张表的内容，重新解析。 */
  function showSheet() {
    if (!workbook) return;
    const chosen = workbook.sheets[Number(sheet.value)];
    setSource(chosen ? chosen.text : workbook.text, fileName, dropTitle.textContent);
  }

  /** PDF：先把里面的表格还原成 Tab 分隔的文本，之后和普通文本文件走同一条路。 */
  async function loadPdf(f, bytes) {
    dropTitle.textContent = L(`正在读取 ${f.name}…`, `Reading ${f.name}…`);
    let extracted;
    try {
      const { extractPdfPages } = await import('./pdf-text.js');
      extracted = await extractPdfPages(bytes, ctx.api);
    } catch (err) {
      console.error(err);
      const { pdfErrorMessage } = await import('./pdf-text.js');
      dropTitle.textContent = fileName ? L(`已载入 ${fileName}`, `Loaded ${fileName}`) : DROP_PROMPT;
      toast(pdfErrorMessage(err), { kind: 'error', duration: 8000 });
      return;
    }
    const converted = pdfPagesToText(extracted.pages);
    if (converted.kind === 'empty') {
      dropTitle.textContent = fileName ? L(`已载入 ${fileName}`, `Loaded ${fileName}`) : DROP_PROMPT;
      toast(L('这个 PDF 里没有能提取的文字，可能是扫描件或图片。', 'No text could be extracted from this PDF. It may be a scan or an image.'), { kind: 'error', duration: 8000 });
      return;
    }
    setWorkbook(null);
    setSource(converted.text, f.name, L(`已载入 ${f.name}（${extracted.pageCount} 页）`, `Loaded ${f.name} (${extracted.pageCount} ${plural(extracted.pageCount, 'page')})`));
  }

  function setSource(sourceText, name, title) {
    text = sourceText;
    fileName = name;
    truncatedView = text.length > MAX_EDITABLE_CHARS;
    textarea.readOnly = truncatedView;
    textarea.value = truncatedView ? `${text.slice(0, 5000)}\n\n${L('…（文件较大，这里只显示开头，导入时会用完整内容）', '… (large file: only the beginning is shown here; the full content is used when importing)')}` : text;
    dropTitle.textContent = title;
    delimiter.value = 'auto';
    header.checked = false;
    parse();
  }

  function scheduleParse() {
    clearTimeout(parseTimer);
    parseTimer = setTimeout(parse, 180);
  }

  function parse() {
    clearTimeout(parseTimer);
    result = parseImport(text, {
      delimiter: delimiter.value,
      header: header.checked ? true : 'auto',
      swap: swap.checked,
      fileName,
    });
    if (!nameEdited) deckName.value = result.deckName || '';
    render();
  }

  function syncTarget() {
    const isNew = target.value === NEW_DECK;
    deckName.hidden = !isNew;
    skipRow.hidden = isNew;
  }

  function render() {
    const count = result.cards.length;
    headerRow.hidden = result.format !== 'table';
    importBtn.disabled = count === 0 || importing;
    importBtn.querySelector('span').textContent = count ? L(`导入 ${formatNumber(count)} 条`, `Import ${formatNumber(count)} ${plural(count, 'card')}`) : L('导入', 'Import');

    clear(summary);
    if (!text.trim()) {
      summary.append(h('span', { class: 'muted' }, L('预览', 'Preview')));
    } else if (!count) {
      summary.append(h('span', null, L('没有识别出内容', 'Nothing recognized')));
    } else {
      summary.append(h('strong', null, L(`${formatNumber(count)} 条`, `${formatNumber(count)} ${plural(count, 'card')}`)), h('span', { class: 'muted' }, ` · ${describeFormat(result)}`));
      if (result.duplicates) summary.append(h('span', { class: 'muted' }, L(` · 已去掉 ${formatNumber(result.duplicates)} 条重复`, ` · ${formatNumber(result.duplicates)} ${plural(result.duplicates, 'duplicate')} removed`)));
      if (result.truncated) summary.append(h('span', { class: 'warn' }, L(` · 超过 ${formatNumber(MAX_CARDS_PER_IMPORT)} 条的部分被截掉了`, ` · cards beyond ${formatNumber(MAX_CARDS_PER_IMPORT)} were cut off`)));
    }

    clear(previewBody);
    if (!count) {
      previewBody.append(
        h(
          'div',
          { class: 'preview-empty' },
          text.trim()
            ? L('换一种「分隔方式」试试，或者点右上角看看支持的格式。', 'Try a different separator, or click the link at the top right to see the supported formats.')
            : L('选一个文件或粘贴一些内容，这里会显示识别出来的卡片。', 'Choose a file or paste some content, and the recognized cards will show up here.'),
        ),
      );
      return;
    }
    const extras = EXTRA_COLUMNS.filter(([field]) => result.cards.some((c) => c[field]));
    const hasReading = extras.some(([field]) => field === 'reading');
    const table = h(
      'table',
      { class: `preview-table ${extras.length >= 2 ? 'dense' : ''}` },
      h(
        'thead',
        null,
        h(
          'tr',
          null,
          h('th', null, L('正面', 'Front')),
          hasReading ? h('th', null, L('读音', 'Reading')) : null,
          h('th', null, L('背面', 'Back')),
          extras.filter(([field]) => field !== 'reading').map(([, label]) => h('th', null, label)),
        ),
      ),
      h(
        'tbody',
        null,
        result.cards.slice(0, PREVIEW_ROWS).map((c) =>
          h(
            'tr',
            null,
            h('td', { class: 'p-front' }, c.front),
            hasReading ? h('td', { class: 'p-reading' }, c.reading) : null,
            h('td', null, c.back || h('span', { class: 'muted' }, '—')),
            extras.filter(([field]) => field !== 'reading').map(([field]) => h('td', { class: `p-${field}` }, c[field])),
          ),
        ),
      ),
    );
    previewBody.append(table);
    if (count > PREVIEW_ROWS) {
      previewBody.append(h('div', { class: 'preview-more' }, L(`只预览前 ${PREVIEW_ROWS} 条，还有 ${formatNumber(count - PREVIEW_ROWS)} 条`, `Previewing the first ${PREVIEW_ROWS} cards, ${formatNumber(count - PREVIEW_ROWS)} more`)));
    }
  }

  async function doImport() {
    if (importing || !result.cards.length) return;
    importing = true;
    importBtn.disabled = true;
    const isNew = target.value === NEW_DECK;
    try {
      const outcome = await ctx.call('importCards', {
        cards: result.cards,
        deckId: isNew ? undefined : target.value,
        newDeckName: deckName.value.trim() || result.deckName || L('导入的词库', 'Imported deck'),
        skipExisting: !isNew && skipExisting.checked,
      });
      modal.close();
      await ctx.refreshState();
      if (outcome.deckId) ctx.navigate({ name: 'deck', deckId: outcome.deckId });
      if (outcome.added) {
        toast(
          L(
            `已导入 ${formatNumber(outcome.added)} 条${outcome.skipped ? `，跳过 ${formatNumber(outcome.skipped)} 条已存在的` : ''}`,
            `Imported ${formatNumber(outcome.added)} ${plural(outcome.added, 'card')}${outcome.skipped ? `, skipped ${formatNumber(outcome.skipped)} already in the deck` : ''}`,
          ),
        );
      } else {
        toast(L('这些条目词库里都已经有了，没有新增', 'The deck already has all of these cards, so nothing was added'));
      }
    } catch {
      importing = false;
      importBtn.disabled = false;
    }
  }
}
