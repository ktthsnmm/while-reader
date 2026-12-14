// 造一个小小的 Excel 表格（.xlsx），给单元测试和端到端自检用。不依赖任何第三方库。

import { zipFiles } from './make-epub.mjs';

const esc = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');

/** 列号 → 列名：0 → A，25 → Z，26 → AA */
function columnName(index) {
  let name = '';
  for (let n = index + 1; n > 0; n = Math.floor((n - 1) / 26)) name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  return name;
}

const XMLNS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';

/**
 * @param {Array<{ name: string, rows: Array<Array<string | number | null>>, hidden?: boolean }>} sheets
 *   格子里给字符串就是文字，给数字就是数字，null / '' 是空格子
 * @param {{ inline?: boolean, files?: Record<string, string | Buffer> }} [options]
 *   inline：文字直接写在格子里（openpyxl 这类库写出来的样子）；默认像 Excel 那样集中放进 sharedStrings.xml。
 *   files：额外的文件，或者用来顶替自动生成的某个文件
 * @returns {Buffer}
 */
export function makeXlsx(sheets, { inline = false, files = {} } = {}) {
  const strings = [];
  const stringIndex = new Map();
  const cell = (value, ref) => {
    if (value == null || value === '') return '';
    if (typeof value === 'number') return `<c r="${ref}"><v>${value}</v></c>`;
    const text = `<t xml:space="preserve">${esc(value)}</t>`;
    if (inline) return `<c r="${ref}" t="inlineStr"><is>${text}</is></c>`;
    if (!stringIndex.has(value)) {
      stringIndex.set(value, strings.length);
      strings.push(`<si>${text}</si>`);
    }
    return `<c r="${ref}" t="s"><v>${stringIndex.get(value)}</v></c>`;
  };

  const out = {};
  sheets.forEach((sheet, i) => {
    const rows = sheet.rows.map((row, r) => `<row r="${r + 1}">${row.map((value, c) => cell(value, `${columnName(c)}${r + 1}`)).join('')}</row>`);
    out[`xl/worksheets/sheet${i + 1}.xml`] = `${HEAD}<worksheet ${XMLNS}><sheetData>${rows.join('')}</sheetData></worksheet>`;
  });
  out['[Content_Types].xml'] = `${HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>`;
  out['_rels/.rels'] = `${HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`;
  out['xl/workbook.xml'] = `${HEAD}<workbook ${XMLNS} xmlns:r="${REL}"><sheets>${sheets
    .map((sheet, i) => `<sheet name="${esc(sheet.name)}" sheetId="${i + 1}"${sheet.hidden ? ' state="hidden"' : ''} r:id="rId${i + 1}"/>`)
    .join('')}</sheets></workbook>`;
  out['xl/_rels/workbook.xml.rels'] = `${HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${sheets
    .map((_, i) => `<Relationship Id="rId${i + 1}" Type="${REL}/worksheet" Target="worksheets/sheet${i + 1}.xml"/>`)
    .join('')}<Relationship Id="rIdS" Type="${REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>`;
  if (!inline) out['xl/sharedStrings.xml'] = `${HEAD}<sst ${XMLNS} count="${strings.length}" uniqueCount="${strings.length}">${strings.join('')}</sst>`;
  return zipFiles({ ...out, ...files });
}
