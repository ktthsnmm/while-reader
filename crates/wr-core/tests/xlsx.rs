//! 对应 test/xlsx.test.js
//!
//! 原来的测试除了检查读出来的文本，还把文本交给 `parseImport`（shared/parse-import.js）看解析出来的卡片。
//! 那一步在页面那边做（页面拿到 `read_xlsx` 的文本以后自己跑 JS 版的 parseImport），Rust 版的 parse_import 只管 JSON，
//! 所以这些「卡片长什么样」的断言没有移植：
//!   - 带表头的表格：`parseImport(…)` 的 format / delimiter / deckName / cards；
//!   - 文字直接写在格子里：cardsOf(text)；
//!   - 好几张工作表：all.deckName、all.cards、cardsOf(sheets[1].text)；
//!   - 工作表全都藏着的话就都读：cardsOf(text)（换成了检查文本，文本是用 JS 版跑出来的）；
//!   - 一格里换了字体的文字接起来：cardsOf(text)；
//!   - 表头上面的大标题当词库名：r.deckName、r.cards；
//!   - 没有表头的表格里碰巧有一行像表头：cardsOf(text)（换成了检查文本，文本是用 JS 版跑出来的）；
//!   - 只有一列的表：cardsOf(one.text)。
//!
//! 文本和 JS 版一字不差，交给同一个 JS 解析，卡片也就一样。另外加了一条：`is_header_row` 和 JS 版的 `isHeaderRow`
//! 对一批行的判断一致（fixtures/header_rows.json，由 fixtures/gen_header_rows.mjs 用 JS 版生成）。

mod support;

use support::{file, make_xlsx, sheet, zip_files, Cell, Files, Sheet};
use wr_core::xlsx::{is_header_row, read_xlsx, SheetText, XlsxBook};

const XMLNS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";

fn s(text: &str) -> Cell {
    Cell::from(text)
}

fn n(value: i32) -> Cell {
    Cell::from(value)
}

const E: Cell = Cell::Empty;

/// 自己写一张工作表的 XML（要测 Excel 那些不常见的写法时用）
fn sheet_xml(sheet_data: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet {XMLNS}><sheetData>{sheet_data}</sheetData></worksheet>")
}

/// 只有一张表的文件，表的内容直接给 XML；strings 是 sharedStrings.xml 里的一条条 <si>
fn raw_book(sheet_data: &str, strings: &[&str], styles: &str, workbook_pr: &str) -> Vec<u8> {
    let mut files: Files = vec![
        file("xl/worksheets/sheet1.xml", sheet_xml(sheet_data)),
        file(
            "xl/sharedStrings.xml",
            format!("<sst {XMLNS}>{}</sst>", strings.join("")),
        ),
        file(
            "xl/styles.xml",
            format!("<styleSheet {XMLNS}>{styles}</styleSheet>"),
        ),
    ];
    if !workbook_pr.is_empty() {
        files.push(file(
            "xl/workbook.xml",
            format!(
                "<workbook {XMLNS} xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{workbook_pr}<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
            ),
        ));
    }
    make_xlsx(&[sheet("Sheet1", vec![])], false, files)
}

fn read(bytes: &[u8]) -> XlsxBook {
    read_xlsx(bytes).unwrap()
}

fn fails_with(bytes: &[u8], code: &str) {
    match read_xlsx(bytes) {
        Err(err) => assert_eq!(err.code, code, "{}", err.message),
        Ok(book) => panic!("应该读不了（{code}），却读出了 {:?}", book.text),
    }
}

/// 带表头的表格：按列名对应，列的顺序无所谓
#[test]
fn header_table() {
    let book = read(&make_xlsx(
        &[sheet(
            "Sheet1",
            vec![
                vec![s("序号"), s("释义"), s("单词"), s("发音"), s("例句")],
                vec![
                    n(1),
                    s("产生"),
                    s("生じる"),
                    s("しょうじる"),
                    s("カビが生じる。/发霉"),
                ],
                vec![n(2), s("更加"), s("一層"), s("いっそう"), E],
            ],
        )],
        false,
        vec![],
    ));
    assert_eq!(
        book.sheets,
        vec![SheetText {
            name: "Sheet1".into(),
            rows: 2,
            text: book.text.clone()
        }]
    );
    assert_eq!(
        book.text,
        "序号\t释义\t单词\t发音\t例句\n1\t产生\t生じる\tしょうじる\tカビが生じる。/发霉\n2\t更加\t一層\tいっそう\n"
    );
}

/// 文字直接写在格子里（openpyxl 这类库的写法）、关系文件里用从根算起的路径
#[test]
fn inline_strings_and_absolute_rels() {
    let data = String::from("<row r=\"1\"><c r=\"A1\" s=\"1\" t=\"inlineStr\"><is><t>&#32534;&#21495;</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>&#34920;&#36798;</t></is></c><c r=\"C1\" t=\"inlineStr\"><is><t>&#35835;&#38899;</t></is></c><c r=\"D1\" t=\"inlineStr\"><is><t>&#33521;&#25991;&#37322;&#20041;</t></is></c><c r=\"E1\" t=\"inlineStr\"><is><t>&#20013;&#25991;&#24847;&#24605;</t></is></c><c r=\"F1\" t=\"inlineStr\"><is><t>&#24050;&#25484;&#25569;</t></is></c></row>")
        + "<row r=\"2\"><c r=\"A2\" t=\"n\"><v>1</v></c><c r=\"B2\" t=\"inlineStr\"><is><t>&#27005;&#21213;</t></is></c><c r=\"C2\" t=\"inlineStr\"><is><t>&#12425;&#12367;&#12375;&#12423;&#12358;</t></is></c><c r=\"D2\" t=\"inlineStr\"><is><t>No problem; a breeze</t></is></c><c r=\"E2\" t=\"inlineStr\"><is><t>&#36731;&#26494;&#25630;&#23450;</t></is></c><c r=\"F2\" t=\"inlineStr\"></c></row>";
    let bytes = make_xlsx(
        &[sheet("惯用表达", vec![])],
        true,
        vec![
            file("xl/worksheets/sheet1.xml", sheet_xml(&data)),
            file(
                "xl/_rels/workbook.xml.rels",
                "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"/xl/worksheets/sheet1.xml\" Id=\"rId1\"/></Relationships>",
            ),
        ],
    );
    let book = read(&bytes);
    assert_eq!(book.text, "编号\t表达\t读音\t英文释义\t中文意思\t已掌握\n1\t楽勝\tらくしょう\tNo problem; a breeze\t轻松搞定\n");
}

/// 好几张工作表：各用各的表头；隐藏的、空的、图表页不算
#[test]
fn several_sheets() {
    let mut hidden = sheet(
        "藏起来的",
        vec![vec![s("单词"), s("释义")], vec![s("secret"), s("秘密")]],
    );
    hidden.hidden = true;
    let rels = String::from("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">")
        + &[1, 2, 3, 4]
            .iter()
            .map(|n| format!("<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"))
            .collect::<String>()
        + "<Relationship Id=\"rId5\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartsheet\" Target=\"worksheets/sheet5.xml\"/>"
        + "<Relationship Id=\"rIdS\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>";
    let sheets: Vec<Sheet> = vec![
        sheet(
            "惯用表达",
            vec![
                vec![s("表达"), s("读音"), s("中文意思")],
                vec![s("楽勝"), s("らくしょう"), s("轻松搞定")],
                vec![s("朝飯前"), s("あさめしまえ"), s("小菜一碟")],
            ],
        ),
        sheet("空的", vec![]),
        hidden,
        sheet(
            "一词多义",
            vec![
                vec![s("编号"), s("词"), s("读音"), s("引申义"), s("备注")],
                vec![n(1), s("緑"), s("みどり"), s("自然、草木"), E],
                vec![n(2), s("熱い"), s("あつい"), s("热情"), s("词头为推断")],
            ],
        ),
        sheet(
            "图表",
            vec![vec![s("单词"), s("释义")], vec![s("chart"), s("图表")]],
        ),
    ];
    let book = read(&make_xlsx(
        &sheets,
        false,
        vec![file("xl/_rels/workbook.xml.rels", rels)],
    ));
    assert_eq!(
        book.sheets
            .iter()
            .map(|s| (s.name.as_str(), s.rows))
            .collect::<Vec<_>>(),
        vec![("惯用表达", 2), ("一词多义", 2)]
    );
    assert_eq!(book.sheets[1].text, "编号\t词\t读音\t引申义\t备注\n1\t緑\tみどり\t自然、草木\n2\t熱い\tあつい\t热情\t词头为推断\n");
    assert_eq!(
        book.text,
        format!(
            "## 惯用表达\n{}## 一词多义\n{}",
            book.sheets[0].text, book.sheets[1].text
        )
    );
}

/// 工作表全都藏着的话就都读
#[test]
fn all_hidden_sheets_are_read() {
    let mut only = sheet("数据", vec![vec![s("apple"), s("苹果")]]);
    only.hidden = true;
    let book = read(&make_xlsx(&[only], false, vec![]));
    assert_eq!(book.text, "apple\t苹果\n");
    assert_eq!(book.sheets[0].rows, 1);
}

/// 一格里换了字体的文字接起来；日文注音（rPh）不算；格子里的换行、Tab、引号原样留着
#[test]
fn rich_text_phonetics_and_escapes() {
    let strings = [
        "<si><t>单词</t></si>",
        "<si><t>例句</t></si>",
        "<si><t>释义</t></si>",
        // 「漢字」上面标着注音「カンジ」
        "<si><r><rPr><b/></rPr><t>漢</t></r><r><t xml:space=\"preserve\">字 </t></r><rPh sb=\"0\" eb=\"2\"><t>カンジ</t></rPh><phoneticPr fontId=\"1\"/></si>",
        "<si><t>第一行_x000D_\n第二行\n第三行\n第四行\n第五行\n第六行</t></si>",
        "<si><t>\"引号\"开头，中间有\tTab &amp; &lt;尖括号&gt;</t></si>",
        "<si/>",
    ];
    let data = "<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c><c r=\"C1\" t=\"s\"><v>2</v></c></row><row r=\"2\"><c r=\"A2\" t=\"s\"><v>3</v></c><c r=\"B2\" t=\"s\"><v>4</v></c><c r=\"C2\" t=\"s\"><v>5</v></c><c r=\"D2\" t=\"s\"><v>6</v></c></row>";
    let book = read(&raw_book(data, &strings, "", ""));
    assert_eq!(
        book.text,
        "单词\t例句\t释义\n漢字\t\"第一行\n第二行\n第三行\n第四行\n第五行\n第六行\"\t\"\"\"引号\"\"开头，中间有\tTab & <尖括号>\"\n"
    );
}

/// 表头上面的大标题当词库名；表格没从 A 列开始也行
#[test]
fn title_above_header_and_offset_table() {
    let book = read(&make_xlsx(
        &[sheet(
            "Sheet1",
            vec![
                vec![],
                vec![E, s("我的生词本")],
                vec![E, s("2026 年秋")],
                vec![],
                vec![E, s("单词"), E, s("释义")],
                vec![E, s("apple"), E, s("苹果")],
                vec![E, s("banana"), E, s("香蕉")],
            ],
        )],
        false,
        vec![],
    ));
    assert_eq!(
        book.text,
        "# 我的生词本\n单词\t释义\napple\t苹果\nbanana\t香蕉\n"
    );
    assert_eq!(book.sheets[0].rows, 2);
}

/// 没有表头的表格里碰巧有一行像表头：上面的数据一行都不能丢
#[test]
fn header_like_row_inside_data() {
    let rows = vec![
        vec![s("apple"), s("苹果")],
        vec![s("banana"), s("香蕉")],
        vec![s("word"), s("meaning")],
        vec![s("cherry"), s("樱桃")],
    ];
    let book = read(&make_xlsx(&[sheet("Sheet1", rows)], false, vec![]));
    assert_eq!(book.sheets[0].rows, 4);
    assert_eq!(
        book.text,
        "apple\t苹果\nbanana\t香蕉\nword\tmeaning\ncherry\t樱桃\n"
    );
}

/// 数字、日期、百分比、公式、出错的格子
#[test]
fn numbers_dates_percents_formulas_errors() {
    let styles = String::from("<numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"yyyy&quot;年&quot;m&quot;月&quot;d&quot;日&quot;\"/><numFmt numFmtId=\"165\" formatCode=\"[Red]#,##0.00&quot; d&quot;\"/></numFmts>")
        // cellStyleXfs 里的不算数，格子的 s 指的是 cellXfs 里的第几个
        + "<cellStyleXfs count=\"1\"><xf numFmtId=\"14\"/></cellStyleXfs>"
        + "<cellXfs count=\"6\"><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/><xf numFmtId=\"164\"/><xf numFmtId=\"22\"/><xf numFmtId=\"10\"/><xf numFmtId=\"165\"/><xf numFmtId=\"20\"/></cellXfs>";
    let data = String::from("<row r=\"1\">")
        + "<c r=\"A1\"><v>0.30000000000000004</v></c>"
        + "<c r=\"B1\" s=\"1\"><v>45296</v></c>"
        + "<c r=\"C1\" s=\"2\"><v>45296</v></c>"
        + "<c r=\"D1\" s=\"3\"><v>45296.354166666664</v></c>"
        + "<c r=\"E1\" s=\"4\"><v>0.855</v></c>"
        + "<c r=\"F1\" s=\"5\"><v>1234.5</v></c>"
        + "<c r=\"G1\" s=\"6\"><v>0.75</v></c>"
        + "<c r=\"H1\" t=\"str\"><f>A1&amp;\"x\"</f><v>拼出来的字</v></c>"
        + "<c r=\"I1\" t=\"b\"><v>1</v></c>"
        + "<c r=\"J1\" t=\"e\"><v>#N/A</v></c>"
        + "<c r=\"K1\" t=\"d\"><v>2024-01-05T00:00:00Z</v></c>"
        + "<c r=\"L1\" s=\"1\"><v>59</v></c>"
        + "<c r=\"M1\"><v>13800138000</v></c>"
        + "</row>";
    // 出错的那一格（J 列）是空的，整列空着的列不留
    assert_eq!(
        read(&raw_book(&data, &[], &styles, "")).text,
        "0.3\t2024-01-05\t2024-01-05\t2024-01-05 08:30\t85.5%\t1234.5\t18:00\t拼出来的字\tTRUE\t2024-01-05\t1900-02-28\t13800138000\n"
    );
    // 老的 Mac 版 Excel 从 1904 年算起
    let mac = raw_book(
        "<row r=\"1\"><c r=\"A1\" s=\"1\"><v>43834</v></c><c r=\"B1\"><v>2</v></c></row>",
        &[],
        &styles,
        "<workbookPr date1904=\"1\"/>",
    );
    assert_eq!(read(&mac).text, "2024-01-05\t2\n");
}

/// 标签带命名空间前缀、格子没写位置
#[test]
fn namespace_prefixes_and_cells_without_ref() {
    let sheet_data = String::from("<x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:sheetData>")
        + "<x:row><x:c t=\"inlineStr\"><x:is><x:t>word</x:t></x:is></x:c><x:c t=\"inlineStr\"><x:is><x:t>meaning</x:t></x:is></x:c></x:row>"
        + "<x:row><x:c t=\"inlineStr\"><x:is><x:t>apple</x:t></x:is></x:c><x:c/><x:c t=\"inlineStr\"><x:is><x:t>苹果</x:t></x:is></x:c></x:row>"
        + "</x:sheetData></x:worksheet>";
    let book = read(&make_xlsx(
        &[sheet("Sheet1", vec![])],
        true,
        vec![file("xl/worksheets/sheet1.xml", sheet_data)],
    ));
    assert_eq!(book.text, "word\tmeaning\napple\t\t苹果\n");
}

/// 只有一列的表：当普通文本，一格一行
#[test]
fn single_column_is_plain_text() {
    let one = read(&make_xlsx(
        &[sheet(
            "Sheet1",
            vec![
                vec![s("abandon v. 放弃")],
                vec![s("give up 放弃")],
                vec![s("分两行\n写的")],
            ],
        )],
        false,
        vec![],
    ));
    assert_eq!(one.text, "abandon v. 放弃\ngive up 放弃\n分两行 写的\n");
    // 每张表都只有一列：接在一起，不加表名（按普通文本解析时，表名会被当成一条内容的标题）
    let two = read(&make_xlsx(
        &[
            sheet("Unit 1", vec![vec![s("apple")], vec![s("banana")]]),
            sheet("Unit 2", vec![vec![s("cherry")]]),
        ],
        false,
        vec![],
    ));
    assert_eq!(two.text, "apple\nbanana\ncherry\n");
    assert_eq!(two.sheets[1].text, "cherry\n");
}

/// 很靠右的孤零零一格不读；空行跳过
#[test]
fn far_right_cells_and_empty_rows() {
    let data = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>a</t></is></c><c r=\"XFD1\" t=\"inlineStr\"><is><t>远处</t></is></c></row><row r=\"2\"/><row r=\"3\"><c r=\"A3\" s=\"2\"/></row><row r=\"9\"><c r=\"B9\"><v>7</v></c></row>";
    assert_eq!(read(&raw_book(data, &[], "", "")).text, "a\n\t7\n");
}

/// 读不了的文件
#[test]
fn unreadable_files() {
    fails_with("这只是一段文字，不是压缩包".as_bytes(), "not-xlsx");
    // Word 文档、Anki 牌组也是压缩包
    fails_with(
        &zip_files(&vec![file("word/document.xml", "<w:document/>")]),
        "not-xlsx",
    );
    fails_with(
        &make_xlsx(
            &[
                sheet("Sheet1", vec![]),
                sheet("Sheet2", vec![vec![E, s("")]]),
            ],
            false,
            vec![],
        ),
        "empty",
    );
    let whole = make_xlsx(
        &[sheet("Sheet1", vec![vec![s("apple"), s("苹果")]])],
        false,
        vec![],
    );
    fails_with(&whole[40..], "broken");
}

/// （新加的）is_header_row 和 JS 版的 isHeaderRow 判断一致
#[test]
fn header_rows_match_js() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/header_rows.json")).expect("header_rows.json");
    for case in fixture.as_array().unwrap() {
        let cells: Vec<String> = case["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            is_header_row(&cells),
            case["header"].as_bool().unwrap(),
            "{cells:?}"
        );
    }
}
