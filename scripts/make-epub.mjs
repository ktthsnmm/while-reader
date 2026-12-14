// 造一本小小的 EPUB 电子书，给单元测试和端到端自检用（读书 Beta）。不依赖任何第三方库。

import zlib from 'node:zlib';

/**
 * 把几个文件打成一个 ZIP 包。
 * @param {Record<string, string | Buffer>} files 文件名 → 内容
 * @returns {Buffer}
 */
export function zipFiles(files) {
  const locals = [];
  const central = [];
  let offset = 0;
  let count = 0;
  for (const [name, content] of Object.entries(files)) {
    const data = Buffer.isBuffer(content) ? content : Buffer.from(content, 'utf8');
    // EPUB 规定 mimetype 这个文件不压缩；其余的都压一下，顺带检验解压
    const stored = name === 'mimetype';
    const packed = stored ? data : zlib.deflateRawSync(data);
    const nameBytes = Buffer.from(name, 'utf8');

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6); // 文件名是 UTF-8
    local.writeUInt16LE(stored ? 0 : 8, 8);
    local.writeUInt32LE(zlib.crc32(data), 14);
    local.writeUInt32LE(packed.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    locals.push(local, nameBytes, packed);

    const entry = Buffer.alloc(46);
    entry.writeUInt32LE(0x02014b50, 0);
    entry.writeUInt16LE(20, 4);
    entry.writeUInt16LE(20, 6);
    entry.writeUInt16LE(0x0800, 8);
    entry.writeUInt16LE(stored ? 0 : 8, 10);
    entry.writeUInt32LE(zlib.crc32(data), 16);
    entry.writeUInt32LE(packed.length, 20);
    entry.writeUInt32LE(data.length, 24);
    entry.writeUInt16LE(nameBytes.length, 28);
    entry.writeUInt32LE(offset, 42);
    central.push(entry, nameBytes);

    offset += local.length + nameBytes.length + packed.length;
    count++;
  }
  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(count, 8);
  end.writeUInt16LE(count, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, directory, end]);
}

const esc = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;');

/** 一页正文。body 是 <body> 里面的 HTML。 */
export function xhtml(body, title = '') {
  return `<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>${esc(title)}</title><style>p { text-indent: 2em; }</style></head>
<body>
${body}
</body>
</html>`;
}

/**
 * 造一本 EPUB。
 * @param {{
 *   title?: string, author?: string, lang?: string,
 *   version?: 2 | 3,
 *   pages: Array<{ file: string, body: string, title?: string, linear?: boolean }>,
 *   toc?: Array<{ title: string, href: string }>,
 *   extra?: Record<string, string | Buffer>,
 * }} book pages：按阅读顺序排的每一页（title 给了就进目录）；toc：自己指定目录（比如指到页面中间的 #锚点），不给就按 pages 里的 title 来；
 *   version：3 用 nav 文档做目录，2 用 NCX；extra：另外塞进包里的文件
 * @returns {Buffer}
 */
export function makeEpub({ title = '测试之书', author = '某人', lang = 'zh', version = 3, pages, toc, extra = {} }) {
  const entries = toc ?? pages.filter((page) => page.title).map((page) => ({ title: page.title, href: page.file }));
  const files = {
    mimetype: 'application/epub+zip',
    'META-INF/container.xml': `<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>`,
  };
  const manifest = pages.map((page, i) => `<item id="p${i}" href="${page.file}" media-type="application/xhtml+xml"/>`);
  const spine = pages.map((page, i) => `<itemref idref="p${i}"${page.linear === false ? ' linear="no"' : ''}/>`);
  if (version === 3) {
    manifest.push('<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>');
    files['OEBPS/nav.xhtml'] = xhtml(
      `<nav epub:type="toc"><h1>目录</h1><ol>${entries.map((e) => `<li><a href="${e.href}">${esc(e.title)}</a></li>`).join('')}</ol></nav>`,
      '目录',
    );
  } else {
    manifest.push('<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>');
    files['OEBPS/toc.ncx'] = `<?xml version="1.0" encoding="utf-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <docTitle><text>${esc(title)}</text></docTitle>
  <navMap>${entries
    .map((e, i) => `<navPoint id="n${i}" playOrder="${i + 1}"><navLabel><text>${esc(e.title)}</text></navLabel><content src="${e.href}"/></navPoint>`)
    .join('')}</navMap>
</ncx>`;
  }
  files['OEBPS/content.opf'] = `<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="${version}.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:uuid:while-reader-test</dc:identifier>
    <dc:title>${esc(title)}</dc:title>
    <dc:creator>${esc(author)}</dc:creator>
    <dc:language>${esc(lang)}</dc:language>
  </metadata>
  <!-- 清单 -->
  <manifest>${manifest.join('')}</manifest>
  <spine${version === 2 ? ' toc="ncx"' : ''}>${spine.join('')}</spine>
</package>`;
  for (const page of pages) files[`OEBPS/${decodeURIComponent(page.file)}`] = xhtml(page.body, page.title);
  return zipFiles({ ...files, ...extra });
}
