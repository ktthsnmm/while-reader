//! 对应 test/cloud-export.test.js
//!
//! JS 版靠监听词库的 'change' 事件、用 setTimeout 攒着写；Rust 版由应用在 take_changed() 之后调 write_soon，
//! 到 due() 时调 on_timer。所以「没有 iCloud 云盘时什么都不做」里数监听者的那句改成：write_soon 不排任何写。

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::TempDir;
use wr_core::cloud_export::{cloud_dir_in, cloud_snapshot, CloudExport};
use wr_core::defaults::state as STATE;
use wr_core::library::Library;

/// 一个临时数据目录里的词库，和一个假装是 iCloud 云盘的临时目录
fn setup() -> (Library, CloudExport, TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cloud").join("While Reader");
    let mut library = Library::new(tmp.path());
    library.load();
    let cloud = CloudExport::with_delay(Some(dir), 0);
    (library, cloud, tmp)
}

fn read(cloud: &CloudExport) -> Value {
    serde_json::from_str(&fs::read_to_string(cloud.file().unwrap()).unwrap()).unwrap()
}

fn card() -> Value {
    json!({ "front": "欠席扱い", "reading": "けっせきあつかい", "back": "按缺席处理", "example": "欠席扱いになる。/会被算作缺席", "note": "", "accent": "5" })
}

fn mtime(path: PathBuf) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

/// 云盘词库：启动时写一份，带词库名、语言和卡片内容
#[test]
fn start_writes_snapshot() {
    let (mut library, mut cloud, _tmp) = setup();
    let deck = library.create_deck(&json!({ "name": "日语" })).id.clone();
    library.add_cards(
        &deck,
        &json!([card(), { "front": "abandon", "back": "v. 放弃" }]),
        false,
    );
    cloud.start(&library);

    let saved = read(&cloud);
    let decks = saved["decks"].as_array().unwrap();
    assert_eq!(decks.len(), 1);
    assert_eq!(decks[0]["name"], "日语");
    assert_eq!(
        decks[0]["lang"],
        library.speech_lang(library.deck(&deck).unwrap())
    );
    let cards: Vec<Value> = decks[0]["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let mut c = c.clone();
            c.as_object_mut().unwrap().remove("id");
            c
        })
        .collect();
    assert_eq!(
        cards,
        [
            card(),
            json!({ "front": "abandon", "reading": "", "back": "v. 放弃", "example": "", "note": "" })
        ]
    );
    assert!(decks[0]["cards"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["id"].as_str().is_some_and(|id| !id.is_empty())));
}

/// 云盘词库：内容变了重写，只是学习进度变了不重写
#[test]
fn rewrites_only_on_content_change() {
    let (mut library, mut cloud, _tmp) = setup();
    let deck = library.create_deck(&json!({ "name": "日语" })).id.clone();
    library.add_cards(&deck, &json!([card()]), false);
    cloud.start(&library);
    let before = mtime(cloud.file().unwrap());

    let first = library.cards(&deck)[0].card.id.clone();
    library.mark_card(&first, STATE::FAMILIAR);
    cloud.write(&library);
    assert_eq!(mtime(cloud.file().unwrap()), before);
    assert!(!cloud_snapshot(&library).contains("familiar"));

    library.add_cards(
        &deck,
        &json!([{ "front": "無沙汰", "back": "久疏问候" }]),
        false,
    );
    cloud.write(&library);
    assert_eq!(
        read(&cloud)["decks"][0]["cards"].as_array().unwrap().len(),
        2
    );
}

/// 云盘词库：没有 iCloud 云盘时什么都不做
#[test]
fn no_cloud_drive_does_nothing() {
    let (library, _cloud, _tmp) = setup();
    let mut cloud = CloudExport::new(None);
    cloud.start(&library);
    cloud.write(&library);
    cloud.write_soon(Instant::now());
    assert_eq!(cloud.due(), None);
    cloud.dispose(&library);
    assert_eq!(cloud.file(), None);
}

/// （额外）词库变了攒一会儿再写：第一次 write_soon 定下时间，之后的不往后推；dispose 时把没写的写掉
#[test]
fn write_soon_waits_for_due() {
    let (mut library, _cloud, tmp) = setup();
    let dir = tmp.path().join("cloud").join("While Reader");
    let mut cloud = CloudExport::with_delay(Some(dir), 3000);
    // 没 start 时不理
    let t0 = Instant::now();
    cloud.write_soon(t0);
    assert_eq!(cloud.due(), None);

    cloud.start(&library);
    assert_eq!(read(&cloud)["decks"], json!([]));
    let deck = library.create_deck(&json!({ "name": "日语" })).id.clone();
    library.add_cards(&deck, &json!([card()]), false);
    cloud.write_soon(t0);
    cloud.write_soon(t0 + Duration::from_millis(1000));
    assert_eq!(cloud.due(), Some(t0 + Duration::from_millis(3000)));
    cloud.on_timer(t0 + Duration::from_millis(2999), &library);
    assert_eq!(read(&cloud)["decks"], json!([]));
    cloud.on_timer(t0 + Duration::from_millis(3000), &library);
    assert_eq!(cloud.due(), None);
    assert_eq!(
        read(&cloud)["decks"][0]["cards"].as_array().unwrap().len(),
        1
    );

    library.add_cards(&deck, &json!([{ "front": "無沙汰" }]), false);
    cloud.write_soon(t0 + Duration::from_millis(5000));
    cloud.dispose(&library);
    assert_eq!(
        read(&cloud)["decks"][0]["cards"].as_array().unwrap().len(),
        2
    );
    assert_eq!(cloud.due(), None);
    // dispose 之后不再跟着词库写
    cloud.write_soon(t0 + Duration::from_millis(6000));
    assert_eq!(cloud.due(), None);
}

/// （额外）云盘里已经是一样的内容时，start 不重写；写的是一个完整的文件，旁边不留临时文件
#[test]
fn start_skips_identical_file() {
    let (mut library, mut cloud, _tmp) = setup();
    let deck = library.create_deck(&json!({ "name": "日语" })).id.clone();
    library.add_cards(&deck, &json!([card()]), false);
    cloud.start(&library);
    let file = cloud.file().unwrap();
    let before = mtime(file.clone());
    assert_eq!(fs::read_to_string(&file).unwrap(), cloud_snapshot(&library));

    let mut again = CloudExport::with_delay(cloud.dir().map(PathBuf::from), 0);
    again.start(&library);
    assert_eq!(mtime(file.clone()), before);
    let names: Vec<String> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["library.json"]);
}

/// （额外）写到云盘里的内容和 JS 版一字不差（词库名里的引号、多余的空白规整掉、音调、空词库）
#[test]
fn snapshot_matches_js() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = json!({
        "version": 1,
        "decks": [
            { "id": "d1", "name": "日语 \"引号\"", "color": "#34d399", "enabled": true, "lang": "ja-JP", "createdAt": 1_700_000_000_000_i64,
              "cards": [
                { "id": "c1", "front": "欠席扱い", "reading": "けっせきあつかい", "back": "按缺席处理", "example": "a\nb", "note": "\t</script>\u{2028}", "accent": "0" },
                { "id": "c2", "front": "x", "reading": "", "back": "", "example": "", "note": "" },
              ] },
            { "id": "d2", "name": "Empty", "color": "#ffffff", "enabled": false, "lang": "en-GB", "createdAt": 1, "cards": [] },
        ],
    });
    fs::write(tmp.path().join("library.json"), raw.to_string()).unwrap();
    let mut library = Library::new(tmp.path());
    library.load();
    // node 跑 JS 版的 cloudSnapshot 得到的
    let expected = r#"{"app":"while-reader","version":1,"decks":[{"id":"d1","name":"日语 \"引号\"","lang":"ja-JP","cards":[{"id":"c1","front":"欠席扱い","reading":"けっせきあつかい","back":"按缺席处理","example":"a\nb","note":"</script>","accent":"0"},{"id":"c2","front":"x","reading":"","back":"","example":"","note":""}]},{"id":"d2","name":"Empty","lang":"en-GB","cards":[]}]}"#;
    assert_eq!(cloud_snapshot(&library), expected);
}

/// （额外）iCloud 云盘的位置：~/Library/Mobile Documents/com~apple~CloudDocs/While Reader；没开 iCloud 云盘就是 None
#[test]
fn cloud_dir_location() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(cloud_dir_in(home.path()), None);
    let drive = home
        .path()
        .join("Library/Mobile Documents/com~apple~CloudDocs");
    fs::create_dir_all(&drive).unwrap();
    assert_eq!(cloud_dir_in(home.path()), Some(drive.join("While Reader")));
}
