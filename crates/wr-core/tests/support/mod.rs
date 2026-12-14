//! 造测试用的 EPUB 电子书、Excel 表格（原 `scripts/make-epub.mjs`、`scripts/make-xlsx.mjs`）。不依赖别的库，只用 miniz_oxide 压缩。
#![allow(dead_code)]

use wr_core::parse_import::js_extra::number_to_string;
use wr_core::zipxml::decode_uri_component;

/// 包里的一个文件：名字 → 内容
pub type Files = Vec<(String, Vec<u8>)>;

/// `{ ...a, ...b }`：b 里有、a 里也有的，值换掉、位置不变；a 里没有的接在后面
pub fn merge(mut a: Files, b: Files) -> Files {
    for (name, data) in b {
        match a.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = data,
            None => a.push((name, data)),
        }
    }
    a
}

pub fn file(name: &str, content: impl AsRef<[u8]>) -> (String, Vec<u8>) {
    (name.to_string(), content.as_ref().to_vec())
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// 把几个文件打成一个 ZIP 包。
pub fn zip_files(files: &Files) -> Vec<u8> {
    let mut locals: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let mut count = 0u16;
    for (name, data) in files {
        // EPUB 规定 mimetype 这个文件不压缩；其余的都压一下，顺带检验解压
        let stored = name == "mimetype";
        let packed = if stored {
            data.clone()
        } else {
            miniz_oxide::deflate::compress_to_vec(data, 6)
        };
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let method: u16 = if stored { 0 } else { 8 };
        let offset = locals.len() as u32;

        locals.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        locals.extend_from_slice(&20u16.to_le_bytes());
        locals.extend_from_slice(&0x0800u16.to_le_bytes()); // 文件名是 UTF-8
        locals.extend_from_slice(&method.to_le_bytes());
        locals.extend_from_slice(&[0; 4]);
        locals.extend_from_slice(&crc.to_le_bytes());
        locals.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        locals.extend_from_slice(&(data.len() as u32).to_le_bytes());
        locals.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        locals.extend_from_slice(&[0; 2]);
        locals.extend_from_slice(name_bytes);
        locals.extend_from_slice(&packed);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&[0; 4]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
        count += 1;
    }
    let mut out = locals;
    let dir_offset = out.len() as u32;
    let dir_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&dir_size.to_le_bytes());
    out.extend_from_slice(&dir_offset.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

/// 一页正文。body 是 <body> 里面的 HTML。
pub fn xhtml(body: &str, title: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>{}</title><style>p {{ text-indent: 2em; }}</style></head>\n<body>\n{body}\n</body>\n</html>",
        esc(title)
    )
}

/// 书里的一页：file 是文件名（可以带 %20 这样的转义），title 给了就进目录，linear 为 false 的不算正文
#[derive(Clone, Debug)]
pub struct Page {
    pub file: String,
    pub body: String,
    pub title: Option<String>,
    pub linear: bool,
}

pub fn page(file: &str, title: Option<&str>, body: &str) -> Page {
    Page {
        file: file.to_string(),
        body: body.to_string(),
        title: title.map(str::to_string),
        linear: true,
    }
}

/// 造一本 EPUB 的参数（和 makeEpub 的一样：pages 按阅读顺序；toc 不给就按 pages 里的 title 来；
/// version 3 用 nav 文档做目录，2 用 NCX；extra 是另外塞进包里的文件）
#[derive(Clone, Debug)]
pub struct Epub {
    pub title: String,
    pub author: String,
    pub lang: String,
    pub version: u8,
    pub pages: Vec<Page>,
    pub toc: Option<Vec<(String, String)>>,
    pub extra: Files,
}

impl Default for Epub {
    fn default() -> Self {
        Epub {
            title: "测试之书".into(),
            author: "某人".into(),
            lang: "zh".into(),
            version: 3,
            pages: Vec::new(),
            toc: None,
            extra: Vec::new(),
        }
    }
}

pub fn epub(pages: Vec<Page>) -> Epub {
    Epub {
        pages,
        ..Epub::default()
    }
}

impl Epub {
    pub fn title(mut self, title: &str) -> Self {
        self.title = title.into();
        self
    }
    pub fn author(mut self, author: &str) -> Self {
        self.author = author.into();
        self
    }
    pub fn lang(mut self, lang: &str) -> Self {
        self.lang = lang.into();
        self
    }
    pub fn version(mut self, version: u8) -> Self {
        self.version = version;
        self
    }
    pub fn toc(mut self, toc: &[(&str, &str)]) -> Self {
        self.toc = Some(
            toc.iter()
                .map(|(t, h)| (t.to_string(), h.to_string()))
                .collect(),
        );
        self
    }
    pub fn extra(mut self, name: &str, content: impl AsRef<[u8]>) -> Self {
        self.extra.push(file(name, content));
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let entries: Vec<(String, String)> = self.toc.clone().unwrap_or_else(|| {
            self.pages
                .iter()
                .filter_map(|p| p.title.clone().map(|t| (t, p.file.clone())))
                .collect()
        });
        let mut files: Files = vec![
            file("mimetype", "application/epub+zip"),
            file(
                "META-INF/container.xml",
                "<?xml version=\"1.0\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>",
            ),
        ];
        let mut manifest: Vec<String> = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "<item id=\"p{i}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
                    p.file
                )
            })
            .collect();
        let spine: Vec<String> = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "<itemref idref=\"p{i}\"{}/>",
                    if p.linear { "" } else { " linear=\"no\"" }
                )
            })
            .collect();
        if self.version == 3 {
            manifest.push("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>".into());
            let links: String = entries
                .iter()
                .map(|(t, h)| format!("<li><a href=\"{h}\">{}</a></li>", esc(t)))
                .collect();
            files.push(file(
                "OEBPS/nav.xhtml",
                xhtml(
                    &format!("<nav epub:type=\"toc\"><h1>目录</h1><ol>{links}</ol></nav>"),
                    "目录",
                ),
            ));
        } else {
            manifest.push(
                "<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>"
                    .into(),
            );
            let points: String = entries
                .iter()
                .enumerate()
                .map(|(i, (t, h))| {
                    format!(
                        "<navPoint id=\"n{i}\" playOrder=\"{}\"><navLabel><text>{}</text></navLabel><content src=\"{h}\"/></navPoint>",
                        i + 1,
                        esc(t)
                    )
                })
                .collect();
            files.push(file(
                "OEBPS/toc.ncx",
                format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n  <docTitle><text>{}</text></docTitle>\n  <navMap>{points}</navMap>\n</ncx>",
                    esc(&self.title)
                ),
            ));
        }
        files.push(file(
            "OEBPS/content.opf",
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"{}.0\" unique-identifier=\"id\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:identifier id=\"id\">urn:uuid:while-reader-test</dc:identifier>\n    <dc:title>{}</dc:title>\n    <dc:creator>{}</dc:creator>\n    <dc:language>{}</dc:language>\n  </metadata>\n  <!-- 清单 -->\n  <manifest>{}</manifest>\n  <spine{}>{}</spine>\n</package>",
                self.version,
                esc(&self.title),
                esc(&self.author),
                esc(&self.lang),
                manifest.join(""),
                if self.version == 2 { " toc=\"ncx\"" } else { "" },
                spine.join("")
            ),
        ));
        for p in &self.pages {
            let name = decode_uri_component(&p.file).expect("文件名的转义");
            files = merge(
                files,
                vec![file(
                    &format!("OEBPS/{name}"),
                    xhtml(&p.body, p.title.as_deref().unwrap_or("")),
                )],
            );
        }
        zip_files(&merge(files, self.extra.clone()))
    }
}

// ───────────────────────── Excel 表格 ─────────────────────────

/// 格子里的值：文字、数字，或者空着
#[derive(Clone, Debug)]
pub enum Cell {
    S(String),
    N(f64),
    Empty,
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Cell::S(s.to_string())
    }
}

impl From<i32> for Cell {
    fn from(n: i32) -> Self {
        Cell::N(f64::from(n))
    }
}

/// 一张工作表
#[derive(Clone, Debug)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
    pub hidden: bool,
}

pub fn sheet(name: &str, rows: Vec<Vec<Cell>>) -> Sheet {
    Sheet {
        name: name.to_string(),
        rows,
        hidden: false,
    }
}

fn esc_attr(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// 列号 → 列名：0 → A，25 → Z，26 → AA
fn column_name(index: usize) -> String {
    let mut name = String::new();
    let mut n = index + 1;
    while n > 0 {
        name.insert(0, char::from(b'A' + ((n - 1) % 26) as u8));
        n = (n - 1) / 26;
    }
    name
}

const XMLNS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// 造一个 Excel 表格。inline：文字直接写在格子里（openpyxl 这类库写出来的样子），默认像 Excel 那样集中放进 sharedStrings.xml；
/// files：额外的文件，或者用来顶替自动生成的某个文件
pub fn make_xlsx(sheets: &[Sheet], inline: bool, files: Files) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut index: Vec<(String, usize)> = Vec::new();
    let mut cell = |value: &Cell, r: &str| -> String {
        match value {
            Cell::Empty => String::new(),
            Cell::S(s) if s.is_empty() => String::new(),
            Cell::N(n) => format!("<c r=\"{r}\"><v>{}</v></c>", number_to_string(*n)),
            Cell::S(s) => {
                let text = format!("<t xml:space=\"preserve\">{}</t>", esc_attr(s));
                if inline {
                    return format!("<c r=\"{r}\" t=\"inlineStr\"><is>{text}</is></c>");
                }
                let i = match index.iter().find(|(v, _)| v == s) {
                    Some((_, i)) => *i,
                    None => {
                        index.push((s.clone(), strings.len()));
                        strings.push(format!("<si>{text}</si>"));
                        strings.len() - 1
                    }
                };
                format!("<c r=\"{r}\" t=\"s\"><v>{i}</v></c>")
            }
        }
    };

    let mut out: Files = Vec::new();
    for (i, sh) in sheets.iter().enumerate() {
        let rows: String = sh
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let cells: String = row
                    .iter()
                    .enumerate()
                    .map(|(c, v)| cell(v, &format!("{}{}", column_name(c), r + 1)))
                    .collect();
                format!("<row r=\"{}\">{cells}</row>", r + 1)
            })
            .collect();
        out.push(file(
            &format!("xl/worksheets/sheet{}.xml", i + 1),
            format!("{HEAD}<worksheet {XMLNS}><sheetData>{rows}</sheetData></worksheet>"),
        ));
    }
    out.push(file("[Content_Types].xml", format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/></Types>")));
    out.push(file(
        "_rels/.rels",
        format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"),
    ));
    let listed: String = sheets
        .iter()
        .enumerate()
        .map(|(i, sh)| {
            format!(
                "<sheet name=\"{}\" sheetId=\"{}\"{} r:id=\"rId{}\"/>",
                esc_attr(&sh.name),
                i + 1,
                if sh.hidden { " state=\"hidden\"" } else { "" },
                i + 1
            )
        })
        .collect();
    out.push(file(
        "xl/workbook.xml",
        format!("{HEAD}<workbook {XMLNS} xmlns:r=\"{REL}\"><sheets>{listed}</sheets></workbook>"),
    ));
    let rels: String = (0..sheets.len())
        .map(|i| format!("<Relationship Id=\"rId{}\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet{}.xml\"/>", i + 1, i + 1))
        .collect();
    out.push(file(
        "xl/_rels/workbook.xml.rels",
        format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}<Relationship Id=\"rIdS\" Type=\"{REL}/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>"),
    ));
    if !inline {
        out.push(file(
            "xl/sharedStrings.xml",
            format!(
                "{HEAD}<sst {XMLNS} count=\"{}\" uniqueCount=\"{}\">{}</sst>",
                strings.len(),
                strings.len(),
                strings.join("")
            ),
        ));
    }
    zip_files(&merge(out, files))
}
