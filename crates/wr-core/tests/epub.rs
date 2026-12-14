//! 对应 test/epub.test.js

mod support;

use std::fs;

use support::{epub, file, page, xhtml, zip_files};
use wr_core::book_text::{plain_text, spoken_text};
use wr_core::epub::{parse_epub_bytes, parse_epub_file, Error, ParsedBook};
use wr_core::zipxml::{Pack, Zip};

fn brief(book: &ParsedBook) -> Vec<(String, Vec<String>)> {
    book.chapters
        .iter()
        .map(|c| {
            (
                c.title.clone(),
                c.paras.iter().map(|p| plain_text(p)).collect(),
            )
        })
        .collect()
}

fn expect(rows: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    rows.iter()
        .map(|(t, paras)| (t.to_string(), paras.iter().map(|p| p.to_string()).collect()))
        .collect()
}

fn fails_with(result: Result<ParsedBook, Error>, code: &str) {
    match result {
        Err(Error::Epub(err)) => assert_eq!(err.code, code, "{}", err.message),
        Err(Error::Io(err)) => panic!("读文件出错：{err}"),
        Ok(_) => panic!("应该读不了（{code}）"),
    }
}

/// ZIP：读目录，压缩的和不压缩的文件都能取出来
#[test]
fn zip_reads_stored_and_deflated_entries() {
    let big = "一二三四五六七八九十".repeat(2000);
    let bytes = zip_files(&vec![
        file("mimetype", "application/epub+zip"),
        file("a/长文.txt", &big),
        file("b.txt", ""),
    ]);
    let zip = Zip::from_bytes(&bytes).unwrap();
    assert_eq!(zip.names(), vec!["mimetype", "a/长文.txt", "b.txt"]);
    assert_eq!(
        zip.read("mimetype").unwrap().unwrap(),
        b"application/epub+zip"
    );
    assert_eq!(
        String::from_utf8(zip.read("a/长文.txt").unwrap().unwrap()).unwrap(),
        big
    );
    // 大小写对不上也找得到；没有的文件是 null
    assert_eq!(
        String::from_utf8(zip.read("A/长文.TXT").unwrap().unwrap()).unwrap(),
        big
    );
    assert!(zip.read("nope").unwrap().is_none());
}

/// 不是 ZIP、不是 EPUB、文件被截断
#[test]
fn not_zip_not_epub_truncated() {
    fails_with(
        parse_epub_bytes("这只是一段文字，不是压缩包".as_bytes()),
        "not-epub",
    );
    fails_with(
        parse_epub_bytes(&zip_files(&vec![file("readme.txt", "压缩包，但不是书")])),
        "not-epub",
    );
    let whole = epub(vec![page("a.xhtml", Some("一"), "<p>正文</p>")]).build();
    // 砍掉开头：目录还在，但指向的位置对不上了
    assert!(matches!(
        parse_epub_bytes(&whole[200..]),
        Err(Error::Epub(_))
    ));
}

/// EPUB 3：书名、作者、语言，按目录分章，标题标出来，目录页不算正文
#[test]
fn epub3_metadata_and_chapters() {
    let book = parse_epub_bytes(
        &epub(vec![
            page(
                "ch1.xhtml",
                Some("第一章 开始"),
                "<h1>第一章 开始</h1><p>第一段。</p><p>第二段。</p>",
            ),
            page(
                "ch2.xhtml",
                Some("第二章 继续"),
                "<p class=\"title\">第二章 继续</p><p>又一段。</p>",
            ),
        ])
        .title("弹幕之书")
        .author("张三 & 李四")
        .lang("zh-CN")
        .build(),
    )
    .unwrap();
    assert_eq!(book.title, "弹幕之书");
    assert_eq!(book.author, "张三 & 李四");
    assert_eq!(book.lang, "zh-CN");
    assert_eq!(
        brief(&book),
        expect(&[
            ("第一章 开始", &["第一章 开始", "第一段。", "第二段。"]),
            ("第二章 继续", &["第二章 继续", "又一段。"]),
        ])
    );
    // 第二章的章名不是用标题标签写的，但开头那段就是章名：也当标题
    assert_eq!(
        book.chapters
            .iter()
            .map(|c| c.heads.clone())
            .collect::<Vec<_>>(),
        vec![vec![0], vec![0]]
    );
}

/// EPUB 2（NCX 目录）：目录前面的页归到「开头」，一章拆成几个文件的并回去，linear="no" 的不读
#[test]
fn epub2_ncx_front_matter_split_files_and_nonlinear() {
    let mut notes = page("notes.xhtml", None, "<p>脚注页</p>");
    notes.linear = false;
    let book = parse_epub_bytes(
        &epub(vec![
            page("cover.xhtml", None, "<p>某某出版社</p>"),
            page("copyright.xhtml", None, "<p>版权所有</p>"),
            page("ch1_split_000.xhtml", Some("第一章"), "<p>上半章。</p>"),
            page("ch1_split_001.xhtml", None, "<p>下半章。</p>"),
            notes,
            page("ch%202.xhtml", Some("第二章"), "<p>第二章正文。</p>"),
        ])
        .version(2)
        .build(),
    )
    .unwrap();
    assert_eq!(
        brief(&book),
        expect(&[
            ("开头", &["某某出版社", "版权所有"]),
            ("第一章", &["上半章。", "下半章。"]),
            ("第二章", &["第二章正文。"]),
        ])
    );
}

/// 整本书只有一页：按目录指到的位置拆成几章
#[test]
fn single_page_split_by_anchors() {
    let book = parse_epub_bytes(
        &epub(vec![page(
            "book.xhtml",
            None,
            "<p>题记</p><h2 id=\"a\">甲</h2><p>甲的正文。</p><div id=\"b\"><h2>乙</h2><p>乙的正文。</p></div>",
        )])
        .toc(&[("甲篇", "book.xhtml#a"), ("乙篇", "book.xhtml#b")])
        .build(),
    )
    .unwrap();
    assert_eq!(
        brief(&book),
        expect(&[
            ("开头", &["题记"]),
            ("甲篇", &["甲", "甲的正文。"]),
            ("乙篇", &["乙", "乙的正文。"])
        ])
    );
}

/// 没有目录：一页一章，章名用页里的标题，没有标题就编号
#[test]
fn no_toc_one_chapter_per_page() {
    let book = parse_epub_bytes(
        &epub(vec![
            page("a.xhtml", None, "<h1>序</h1><p>序的内容。</p>"),
            page("b.xhtml", None, "<p>没有标题的一页。</p>"),
            page(
                "blank.xhtml",
                None,
                "<p> </p><img src=\"x.png\" alt=\"图\"/>",
            ),
        ])
        .toc(&[])
        .build(),
    )
    .unwrap();
    assert_eq!(
        brief(&book),
        expect(&[
            ("序", &["序", "序的内容。"]),
            ("第 2 节", &["没有标题的一页。"])
        ])
    );
}

/// 日语书：注音留在正文里，朗读时按注音读
#[test]
fn japanese_ruby_kept_for_speech() {
    let book = parse_epub_bytes(
        &epub(vec![page(
            "a.xhtml",
            Some("一"),
            "<p>ある<ruby>天狗<rt>てんぐ</rt></ruby>が<ruby>住<rt>す</rt></ruby>んでいた。</p>",
        )])
        .lang("ja")
        .build(),
    )
    .unwrap();
    let para = &book.chapters[0].paras[0];
    assert_eq!(plain_text(para), "ある天狗が住んでいた。");
    assert_eq!(spoken_text(para), "あるてんぐがすんでいた。");
}

/// 漫画、图册：里面没有文字，说清楚读不了
#[test]
fn comics_have_no_text() {
    let comic = epub(vec![
        page("p1.xhtml", None, "<div><img src=\"1.jpg\" alt=\"\"/></div>"),
        page(
            "p2.xhtml",
            None,
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>图里的字不算</text></svg>",
        ),
    ])
    .toc(&[])
    .build();
    fails_with(parse_epub_bytes(&comic), "no-text");
}

/// 版权保护：正文被加密的读不了；只加密了字体的照常读
#[test]
fn drm_on_text_but_not_fonts() {
    let pages = vec![page("a.xhtml", Some("一"), "<p>正文。</p>")];
    let encryption = |uri: &str| {
        format!(
            "<?xml version=\"1.0\"?>\n<encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\">\n  <enc:EncryptedData><enc:CipherData><enc:CipherReference URI=\"{uri}\"/></enc:CipherData></enc:EncryptedData>\n</encryption>"
        )
    };
    fails_with(
        parse_epub_bytes(
            &epub(pages.clone())
                .extra("META-INF/encryption.xml", encryption("OEBPS/a.xhtml"))
                .build(),
        ),
        "drm",
    );
    let font_only = parse_epub_bytes(
        &epub(pages)
            .extra("META-INF/encryption.xml", encryption("OEBPS/fonts/a.otf"))
            .build(),
    )
    .unwrap();
    assert_eq!(brief(&font_only), expect(&[("一", &["正文。"])]));
}

/// 从文件读；「图书」应用解开存成文件夹的也能读
#[test]
fn from_file_and_unpacked_folder() {
    let dir = tempfile::tempdir().unwrap();
    let pages = vec![page("text/a.xhtml", Some("一"), "<p>文件里的正文。</p>")];
    let path = dir.path().join("book.epub");
    fs::write(&path, epub(pages).title("文件").build()).unwrap();
    assert_eq!(
        brief(&parse_epub_file(&path).unwrap()),
        expect(&[("一", &["文件里的正文。"])])
    );

    // 解开成文件夹
    let folder = dir.path().join("folder.epub");
    let zip = Zip::open(&path).unwrap();
    for name in zip.names() {
        let target = folder.join(&name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, zip.read(&name).unwrap().unwrap()).unwrap();
    }
    let from_folder = parse_epub_file(&folder).unwrap();
    assert_eq!(from_folder.title, "文件");
    assert_eq!(brief(&from_folder), expect(&[("一", &["文件里的正文。"])]));
}

/// 正文不是 UTF-8 的（按文件里声明的编码读）
#[test]
fn declared_encoding_is_honoured() {
    // 「国标码的正文。」的 GBK 编码：国 B9FA 标 B1EA 码 C2EB 的 B5C4 正 D5FD 文 CEC4 。 A1A3
    let mut gbk = b"<?xml version=\"1.0\" encoding=\"gbk\"?><html><body><p>".to_vec();
    gbk.extend_from_slice(&[
        0xb9, 0xfa, 0xb1, 0xea, 0xc2, 0xeb, 0xb5, 0xc4, 0xd5, 0xfd, 0xce, 0xc4, 0xa1, 0xa3,
    ]);
    gbk.extend_from_slice(b"</p></body></html>");
    let book = parse_epub_bytes(
        &epub(vec![page("a.xhtml", Some("一"), "")])
            .extra("OEBPS/a.xhtml", gbk)
            .build(),
    )
    .unwrap();
    assert_eq!(brief(&book), expect(&[("一", &["国标码的正文。"])]));
    // 顺带确认：造测试书的小工具生成的页面本身是合法的
    assert!(xhtml("<p>x</p>", "标题").contains("<title>标题</title>"));
}
