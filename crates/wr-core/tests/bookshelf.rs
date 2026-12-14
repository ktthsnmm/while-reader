//! 对应 test/bookshelf.test.js
//!
//! 「删书」那条最后一句断言的是 `console.error` 被调用过（正文读不出来时记一笔日志）；Rust 版写到 stderr，
//! 测试里拿不到，这一句没有移植。

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use support::{epub, page, Epub};
use tempfile::TempDir;
use wr_core::book_text::plain_text;
use wr_core::bookshelf::{Bookshelf, Pos};

struct Setup {
    shelf: Bookshelf,
    dir: TempDir,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut shelf = Bookshelf::new(dir.path());
        shelf.load();
        Setup { shelf, dir }
    }

    fn data_dir(&self) -> &Path {
        self.dir.path()
    }

    fn write(&self, name: &str, book: &Epub) -> PathBuf {
        let file = self.dir.path().join(name);
        fs::write(&file, book.build()).unwrap();
        file
    }
}

fn novel() -> Epub {
    epub(vec![
        page(
            "a.xhtml",
            Some("第一章"),
            "<h1>第一章</h1><p>第一章的第一段。</p><p>第一章的第二段。</p>",
        ),
        page("b.xhtml", Some("第二章"), "<p>第二章只有一段。</p>"),
    ])
    .title("短篇")
    .author("作者")
    .lang("en")
}

fn plain(paras: &[String]) -> Vec<String> {
    paras.iter().map(|p| plain_text(p)).collect()
}

/// 导入一本书：放上书架，正文单独存，语言按内容猜（书里写错了也不怕）
#[test]
fn import_a_book() {
    let mut s = Setup::new();
    let file = s.write("novel.epub", &novel());
    let result = s.shelf.import_file(&file);
    assert!(result.ok());
    // 'change' 事件发了一次
    assert!(s.shelf.take_changed());
    assert!(!s.shelf.take_changed());

    let summaries = s.shelf.summaries();
    let book = &summaries[0];
    assert_eq!(Some(book.id.as_str()), result.id());
    assert_eq!(book.title, "短篇");
    assert_eq!(book.author, "作者");
    // 书里写的是 en，正文是中文
    assert_eq!(book.lang, "auto");
    assert_eq!(book.speech_lang, "zh-CN");
    assert_eq!(
        book.chapters
            .iter()
            .map(|c| (c.title.as_str(), c.paras))
            .collect::<Vec<_>>(),
        vec![("第一章", 3), ("第二章", 1)]
    );
    assert_eq!(
        book.chars,
        "第一章第一章的第一段。第一章的第二段。第二章只有一段。"
            .chars()
            .count() as i64
    );
    assert_eq!(
        book.pos,
        Pos {
            ch: 0,
            para: 0,
            seg: 0
        }
    );
    assert_eq!(book.progress, 0.0);

    assert_eq!(
        plain(&s.shelf.chapter(&book.id, 1).unwrap().paras),
        vec!["第二章只有一段。"]
    );
    assert_eq!(s.shelf.chapter(&book.id, 0).unwrap().heads, vec![0]);
    assert!(s.shelf.chapter(&book.id, 9).is_none());
    assert!(s
        .data_dir()
        .join("books")
        .join(format!("{}.json", book.id))
        .exists());
}

/// 同一本书不放两遍；书里没写书名就用文件名
#[test]
fn same_book_once_and_file_name_as_title() {
    let mut s = Setup::new();
    let first = s.shelf.import_file(&s.write("a.epub", &novel()));
    let again = s.shelf.import_file(&s.write("b.epub", &novel()));
    assert_eq!(
        again.to_value(),
        json!({ "ok": true, "id": first.id().unwrap(), "existed": true })
    );
    assert_eq!(s.shelf.books().len(), 1);

    let untitled = s
        .shelf
        .import_file(&s.write("我的小说.epub", &novel().title("")));
    assert_eq!(
        s.shelf.book(untitled.id().unwrap()).unwrap().title,
        "我的小说"
    );
}

/// 读不了的书：不抛错，原因放在返回值里
#[test]
fn unreadable_books_report_why() {
    let mut s = Setup::new();
    let comic = s.shelf.import_file(&s.write(
        "comic.epub",
        &epub(vec![page("p.xhtml", None, "<img src=\"1.jpg\" alt=\"\"/>")]).toc(&[]),
    ));
    assert!(!comic.ok());
    assert_eq!(comic.reason(), Some("no-text"));
    assert!(comic.message().unwrap().contains("没有文字"));

    let not_book = s.data_dir().join("x.epub");
    fs::write(&not_book, "不是电子书").unwrap();
    assert_eq!(s.shelf.import_file(&not_book).reason(), Some("not-epub"));
    assert!(!s.shelf.import_file(&s.data_dir().join("不存在.epub")).ok());
    assert_eq!(s.shelf.books().len(), 0);
}

/// 读到哪了会存下来，重新打开还在；最近读的排前面
#[test]
fn position_persists_and_recent_first() {
    let mut s = Setup::new();
    let a = s
        .shelf
        .import_file(&s.write("a.epub", &novel()))
        .id()
        .unwrap()
        .to_string();
    let b = s
        .shelf
        .import_file(&s.write("b.epub", &novel().title("另一本")))
        .id()
        .unwrap()
        .to_string();
    s.shelf.set_position(
        &a,
        Pos {
            ch: 1,
            para: 0,
            seg: 2,
        },
        0.6,
        false,
    );
    s.shelf.update(&a, &json!({ "lang": "zh-TW" }));
    s.shelf.flush();

    let mut reopened = Bookshelf::new(s.data_dir());
    reopened.load();
    let summaries = reopened.summaries();
    let (first, second) = (&summaries[0], &summaries[1]);
    assert_eq!(first.id, a);
    assert_eq!(second.id, b);
    assert_eq!(
        first.pos,
        Pos {
            ch: 1,
            para: 0,
            seg: 2
        }
    );
    assert_eq!(first.progress, 0.6);
    assert_eq!(first.lang, "zh-TW");
    assert_eq!(first.speech_lang, "zh-TW");
    assert_eq!(
        plain(&reopened.chapter(&a, 1).unwrap().paras),
        vec!["第二章只有一段。"]
    );
}

/// 删书：书目和正文都拿掉；正文文件丢了的书读不出来但不报错
#[test]
fn remove_and_missing_content() {
    let mut s = Setup::new();
    let a = s
        .shelf
        .import_file(&s.write("a.epub", &novel()))
        .id()
        .unwrap()
        .to_string();
    let b = s
        .shelf
        .import_file(&s.write("b.epub", &novel().title("另一本")))
        .id()
        .unwrap()
        .to_string();
    assert!(s.shelf.remove(&a));
    assert!(!s.shelf.remove(&a));
    assert!(!s
        .data_dir()
        .join("books")
        .join(format!("{a}.json"))
        .exists());
    assert!(s.shelf.content(&a).is_none());

    // 另一本的正文文件被人手动删了
    let mut fresh = Bookshelf::new(s.data_dir());
    s.shelf.flush();
    fresh.load();
    fs::remove_file(s.data_dir().join("books").join(format!("{b}.json"))).unwrap();
    assert!(fresh.content(&b).is_none());
    assert!(fresh.chapter(&b, 0).is_none());
}

/// books.json 里来路不明的内容规整成合法的
#[test]
fn junk_in_books_json_is_cleaned() {
    let s = Setup::new();
    fs::write(
        s.data_dir().join("books.json"),
        json!({
            "books": [
                { "id": "ok-1", "title": "  有名字  ", "pos": { "ch": -3, "para": "x", "seg": 2.7 }, "progress": 9, "lang": "klingon", "chapters": [{ "title": "一", "paras": 3, "chars": 10 }] },
                { "id": "../evil", "title": "想往外写的" },
                { "title": "没有 id 的" },
                null,
            ],
        })
        .to_string(),
    )
    .unwrap();
    let mut shelf = Bookshelf::new(s.data_dir());
    shelf.load();
    assert_eq!(shelf.books().len(), 1);
    let book = &shelf.books()[0];
    assert_eq!(book.title, "有名字");
    assert_eq!(
        book.pos,
        Pos {
            ch: 0,
            para: 0,
            seg: 2
        }
    );
    assert_eq!(book.progress, 1.0);
    assert_eq!(book.lang, "auto");
}

/// （新加的）老版本写的 books.json 原样读进来，写回去的格式和 JS 版一样
#[test]
fn books_json_round_trips_like_js() {
    let s = Setup::new();
    // JS 版（JSON.stringify(data, null, 2)）写出来的样子
    let js_written = r#"{
  "version": 1,
  "books": [
    {
      "id": "iwMJrufA_fM",
      "title": "小书",
      "author": "",
      "lang": "auto",
      "guess": "zh-CN",
      "addedAt": 1759742553462,
      "readAt": 1759742600000,
      "chars": 1234,
      "chapters": [
        {
          "title": "第一章",
          "paras": 3,
          "chars": 1000
        }
      ],
      "pos": {
        "ch": 0,
        "para": 2,
        "seg": 1
      },
      "progress": 0.123456789,
      "finished": false
    }
  ]
}"#;
    fs::write(s.data_dir().join("books.json"), js_written).unwrap();
    let mut shelf = Bookshelf::new(s.data_dir());
    shelf.load();
    assert_eq!(shelf.books().len(), 1);
    // 改一下书名再改回来：标记要保存，写下去
    shelf.update("iwMJrufA_fM", &json!({ "title": "别的" }));
    shelf.update("iwMJrufA_fM", &json!({ "title": "小书" }));
    shelf.flush();
    assert_eq!(
        fs::read_to_string(s.data_dir().join("books.json")).unwrap(),
        js_written
    );
}
