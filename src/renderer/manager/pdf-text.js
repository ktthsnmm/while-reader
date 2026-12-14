// 用 pdf.js 把 PDF 里的文字连同坐标取出来，交给 shared/pdf-table.js 去还原表格。
// pdf.js 有一两兆大，只有真的导入 PDF 时才加载（导入对话框里用动态 import 引这个文件）。

import { L } from '../../shared/i18n.js';

const PDFJS_DIR = '../../vendor/pdfjs/';
const MAX_PAGES = 500;

let loading = null;

function loadPdfjs() {
  loading ||= import(`${PDFJS_DIR}build/pdf.min.mjs`).then((pdfjs) => {
    // 解析在 Web Worker 里做，不卡界面
    pdfjs.GlobalWorkerOptions.workerSrc = new URL(`${PDFJS_DIR}build/pdf.worker.min.mjs`, import.meta.url).href;
    return pdfjs;
  });
  return loading;
}

/**
 * pdf.js 偶尔需要一些数据文件（主要是中日韩文字的字符映射表）。这个页面的安全策略不允许它自己去读文件，
 * 所以改由主进程从 应用里带的那一份里读出来交给它。
 */
function assetFactory(api) {
  return class {
    fetch({ kind, filename }) {
      return api.pdfAsset(kind, filename);
    }
  };
}

/**
 * @param {Uint8Array} bytes PDF 文件内容
 * @param {{ pdfAsset: (kind: string, filename: string) => Promise<Uint8Array> }} api
 * @returns {Promise<{ pages: Array<{ items: Array<{ str: string, x: number, y: number, width: number, size: number }> }>, pageCount: number }>}
 */
export async function extractPdfPages(bytes, api) {
  const pdfjs = await loadPdfjs();
  const task = pdfjs.getDocument({
    data: bytes,
    BinaryDataFactory: assetFactory(api),
    cMapUrl: 'cmaps/',
    cMapPacked: true,
    standardFontDataUrl: 'standard_fonts/',
    wasmUrl: 'wasm/',
    useWorkerFetch: false,
    // 只取文字，不渲染页面：不需要字体，也不让它用 eval
    disableFontFace: true,
    useSystemFonts: false,
    isEvalSupported: false,
    verbosity: 0,
  });
  try {
    const doc = await task.promise;
    const pages = [];
    const count = Math.min(doc.numPages, MAX_PAGES);
    for (let n = 1; n <= count; n++) {
      const page = await doc.getPage(n);
      const content = await page.getTextContent();
      pages.push({
        items: content.items
          .filter((item) => typeof item.str === 'string')
          .map((item) => ({
            str: item.str,
            // transform 是 [a, b, c, d, e, f]：(e, f) 是这段文字基线左端的坐标，a/b 的模长就是字号
            x: item.transform[4],
            y: item.transform[5],
            width: item.width,
            size: Math.hypot(item.transform[0], item.transform[1]) || item.height || 10,
          })),
      });
      page.cleanup();
    }
    return { pages, pageCount: doc.numPages };
  } finally {
    await task.destroy();
  }
}

/** 把 pdf.js 的报错翻译成用户看得懂的话。 */
export function pdfErrorMessage(err) {
  const name = err?.name || '';
  if (name === 'PasswordException') return L('这个 PDF 有密码保护，没法读取。请先去掉密码再导入。', 'This PDF is password-protected and cannot be read. Remove the password and import it again.');
  if (name === 'InvalidPDFException' || name === 'FormatError') return L('这个 PDF 文件已损坏或格式不对，没法读取。', 'This PDF is damaged or in an unsupported format and cannot be read.');
  return L(`读取 PDF 失败：${err?.message || err}`, `Could not read the PDF: ${err?.message || err}`);
}
