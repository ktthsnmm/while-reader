//! 对应 test/book-text.test.js。
//!
//! 没有移植的（只测页面那边的 JS，`layoutPieces` 留在页面里）：
//! - 「排版：中文分词，词首加粗，词和词之间可以留空」
//! - 「排版：日语的助词跟着前面的词，注音留在词里」

use std::collections::HashSet;

use serde_json::json;
use wr_core::book_text::{
    decode_entities, emphasis_length, guess_book_lang, html_to_blocks, plain_text, ruby,
    segment_paragraph, split_sentences, spoken_text, text_width, Block,
};

const WIDE_SPACE: char = '\u{3000}';

fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Anchor { anchor } => format!("#{anchor}"),
            Block::Text { text, .. } => plain_text(text),
        })
        .collect()
}

/// 注音：一段正文里的「底字 + 读音」，显示时留底字，朗读时换成读音
#[test]
fn ruby_marks() {
    let text = format!("{}の夜", ruby("宵山", "よいやま"));
    assert_eq!(plain_text(&text), "宵山の夜");
    assert_eq!(spoken_text(&text), "よいやまの夜");
    // 宽度只算看得见的字
    assert_eq!(text_width(&text), 4.0);
    assert_eq!(text_width("abcd，"), 3.0);
    assert_eq!(ruby("字", ""), "字");
}

/// XHTML → 段落：块级标签分段，标题标出来，样式和脚注记号不要
#[test]
fn xhtml_blocks() {
    // 中文、日文书常用全角空格缩进、隔开章号和章名：这里用 WIDE_SPACE 写明，免得源码里藏着看不见的字符
    let html = format!(
        "<html><head><title>不要</title><style>p {{ color: red }}</style></head><body>
    <h2>第一章{WIDE_SPACE}出发</h2>
    <p>{WIDE_SPACE}{WIDE_SPACE}这是<b>第一</b>段，&amp;符号&#8212;&mdash;。<sup>[1]</sup><sup>2</sup></p>
    <p>第二段<br/>换了一行&nbsp;</p>
    <div>嵌套的<div>里面的</div>外面的</div>
    <script>alert(1)</script><!-- 注释 -->
    <ul><li>一</li><li>二</li></ul>
  </body></html>"
    );
    let blocks = html_to_blocks(&html, None);
    assert_eq!(
        blocks[0],
        Block::Text {
            text: "第一章 出发".into(),
            head: true
        }
    );
    assert_eq!(
        texts(&blocks)[1..],
        [
            "这是第一段，&符号——。",
            "第二段",
            "换了一行",
            "嵌套的",
            "里面的",
            "外面的",
            "一",
            "二"
        ]
    );
    assert!(blocks[1..]
        .iter()
        .all(|block| matches!(block, Block::Text { head: false, .. })));
    // 交给调用方的 JSON 形状：标题带 head: true，正文没有 head
    assert_eq!(
        serde_json::to_value(&blocks[0]).unwrap(),
        json!({ "text": "第一章 出发", "head": true })
    );
    assert_eq!(
        serde_json::to_value(&blocks[2]).unwrap(),
        json!({ "text": "第二段" })
    );
}

/// XHTML → 段落：源文件里的折行，中日文直接接上，西文留一个空格
#[test]
fn xhtml_line_wraps() {
    let blocks = html_to_blocks(
        "<p>这是一段\n   折了行的中文，\n and some English\n words here.</p>",
        None,
    );
    assert_eq!(
        texts(&blocks),
        ["这是一段折了行的中文， and some English words here."]
    );
}

/// XHTML → 段落：日语书的注音留在正文里，括号（rp）不要
#[test]
fn xhtml_ruby() {
    let blocks = html_to_blocks(
        "<p><ruby>宵山<rt>よいやま</rt></ruby>の<ruby>万<rt>まん</rt>華<rt>げ</rt>鏡<rt>きょう</rt></ruby>を<ruby><rb>覗</rb><rp>(</rp><rt>のぞ</rt><rp>)</rp></ruby>く。</p>",
        None,
    );
    let Block::Text { text, .. } = &blocks[0] else {
        panic!("{blocks:?}")
    };
    assert_eq!(plain_text(text), "宵山の万華鏡を覗く。");
    assert_eq!(spoken_text(text), "よいやまのまんげきょうをのぞく。");
}

/// XHTML → 段落：目录指到的位置放一个记号
#[test]
fn xhtml_anchors() {
    let anchors: HashSet<String> = ["c1".to_string()].into();
    let blocks = html_to_blocks(
        "<p>前言</p><h1 id=\"c1\">第一章</h1><p>正文</p><p id=\"other\">不相干的 id</p>",
        Some(&anchors),
    );
    assert_eq!(
        texts(&blocks),
        ["前言", "#c1", "第一章", "正文", "不相干的 id"]
    );
    assert_eq!(
        serde_json::to_value(&blocks[1]).unwrap(),
        json!({ "anchor": "c1" })
    );
}

/// 命名字符和数字字符
#[test]
fn entities() {
    assert_eq!(
        decode_entities("caf&eacute; &lt;b&gt; &#x4E2D;&#25991; &hellip; &unknown; &amp;amp;"),
        "café <b> 中文 … &unknown; &amp;"
    );
}

/// 分句：中文、日文按句末标点，右引号留在前一句
#[test]
fn sentences_cjk() {
    assert_eq!(
        split_sentences(
            "他说：“你好。”然后走了……真的吗？是的！“好吧，”她说，“我们走。”第二天；他又来了。"
        ),
        [
            "他说：“你好。”",
            "然后走了……",
            "真的吗？",
            "是的！",
            "“好吧，”她说，“我们走。”",
            "第二天；他又来了。",
        ]
    );
    assert_eq!(
        split_sentences("吾輩は猫である。名前はまだ無い。「どこで生れたか」とんと見当がつかぬ。"),
        [
            "吾輩は猫である。",
            "名前はまだ無い。",
            "「どこで生れたか」とんと見当がつかぬ。"
        ]
    );
}

/// 分句：英文的缩写、人名缩写、小数点不算句子结束
#[test]
fn sentences_english() {
    assert_eq!(
        split_sentences(
            "Mr. Smith went to Washington. He said, \"Hello there.\" Then he left... J. K. Rowling wrote it. It cost $3.50 at approx. 5 p.m. yesterday. Done"
        ),
        [
            "Mr. Smith went to Washington.",
            "He said, \"Hello there.\"",
            "Then he left...",
            "J. K. Rowling wrote it.",
            "It cost $3.50 at approx. 5 p.m. yesterday.",
            "Done",
        ]
    );
}

/// 分句：注音不会被拆开
#[test]
fn sentences_keep_ruby() {
    let text = format!(
        "{}は{}れ。{}は雨。",
        ruby("今日", "きょう"),
        ruby("晴", "は"),
        ruby("明日", "あした")
    );
    let sentences = split_sentences(&text);
    let plain: Vec<String> = sentences.iter().map(|s| plain_text(s)).collect();
    let spoken: Vec<String> = sentences.iter().map(|s| spoken_text(s)).collect();
    assert_eq!(plain, ["今日は晴れ。", "明日は雨。"]);
    assert_eq!(spoken, ["きょうははれ。", "あしたは雨。"]);
}

/// 切成一条一条：碎句并到旁边，长句在逗号处拆开，每条都不超过上限
#[test]
fn segments_merge_and_split() {
    let source = "嗯。他……他来了。这是一句非常非常长的话，里面有很多逗号，为的是看看它会不会在合适的地方被拆开，而不是从中间硬生生地断掉，那样读起来就太难受了。";
    let segments = segment_paragraph(source, 20.0, "zh-CN");
    assert_eq!(
        segments,
        [
            "嗯。他……他来了。",
            "这是一句非常非常长的话，",
            "里面有很多逗号，",
            "为的是看看它会不会在合适的地方被拆开，",
            "而不是从中间硬生生地断掉，",
            "那样读起来就太难受了。",
        ]
    );
    assert!(segments.iter().all(|s| text_width(s) <= 20.0));
    // 拆开再接起来还是原文
    assert_eq!(segments.join(""), source);
}

/// 切成一条一条：只超出一点点的句子不拆
#[test]
fn segments_slightly_long_kept() {
    let sentence = "そうやって人間の日常生活や年中行事にどこまでも相乗りして遊ぶのが、";
    assert_eq!(segment_paragraph(sentence, 32.0, "ja-JP"), [sentence]);
}

/// 切成一条一条：没有逗号的长句，西文在空格处断，中日文在词和词之间断，各段差不多长
#[test]
fn segments_hard_split() {
    let english = segment_paragraph(
        "The quick brown fox jumps over the lazy dog and keeps running through the forest until it finally reaches the river where it stops to drink.",
        20.0,
        "en-US",
    );
    assert_eq!(
        english,
        [
            "The quick brown fox jumps over the",
            "lazy dog and keeps running through",
            "the forest until it finally reaches",
            "the river where it stops to drink.",
        ]
    );

    let chinese = segment_paragraph(
        "这是一句完全没有任何标点符号的超级长的句子它一直写一直写一直写就是不肯停下来看看到底会被怎么切开才好呢",
        16.0,
        "zh-CN",
    );
    assert_eq!(chinese.len(), 4, "{chinese:?}");
    assert!(
        chinese
            .iter()
            .all(|s| text_width(s) >= 10.0 && text_width(s) <= 17.0),
        "{chinese:?}"
    );
    // 不会把「标点符号」这样的词从中间切开
    assert!(chinese[0].ends_with("标点符号"), "{}", chinese[0]);

    // 日语：不在助词前面断
    let japanese = segment_paragraph(
        "そうやって人間の日常生活や年中行事にどこまでも相乗りして遊ぶのがどうやら我々の性分なのである",
        16.0,
        "ja-JP",
    );
    assert!(japanese.len() >= 3, "{japanese:?}");
    assert!(
        japanese
            .iter()
            .all(|s| !s.starts_with(['は', 'が', 'を', 'に', 'で', 'と', 'も', 'の', 'へ'])),
        "{japanese:?}"
    );
}

/// 词首加粗几个字
#[test]
fn emphasis_lengths() {
    let latin: Vec<usize> = ["a", "is", "fun", "read", "reading", "international"]
        .iter()
        .map(|w| emphasis_length(w))
        .collect();
    assert_eq!(latin, [1, 1, 2, 2, 3, 6]);
    let cjk: Vec<usize> = ["去", "我们", "图书馆"]
        .iter()
        .map(|w| emphasis_length(w))
        .collect();
    assert_eq!(cjk, [0, 1, 1]);
}

/// 书的语言：正文是什么文字说了算，书里写的语言只在对得上时才信
#[test]
fn book_language() {
    // 转换工具随手填的 en
    assert_eq!(
        guess_book_lang(&["这是一本中文书。", "第二段也是中文。"], "en"),
        "zh-CN"
    );
    assert_eq!(guess_book_lang(&["繁體中文的書。"], "zh-TW"), "zh-TW");
    assert_eq!(guess_book_lang(&["吾輩は猫である。"], "ja"), "ja-JP");
    assert_eq!(guess_book_lang(&["Bonjour le monde."], "fr"), "fr-FR");
    assert_eq!(guess_book_lang(&["Colour and flavour."], "en-GB"), "en-GB");
    assert_eq!(guess_book_lang(&["Plain English text."], ""), "en-US");
}
