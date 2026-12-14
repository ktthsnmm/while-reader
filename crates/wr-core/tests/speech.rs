//! 对应 test/speech.test.js。
//!
//! 没有移植的（只测页面那边的 JS）：
//! - 「挑语音：地区对得上的优先，搞怪音色垫底，没有就同语种，都没有返回 null」——`pickVoice` 留在页面里
//! - 「挑语音：装了高音质版本就用高音质的」——同上
//!
//! `isSpeechLang(undefined)` 那一条在 Rust 里写不出来（参数是 &str），只测了空串和不认识的代码。

use serde_json::json;
use wr_core::defaults::{sanitize, Settings, DEFAULT_CUES};
use wr_core::han_sets::{JA_ONLY, ZH_ONLY};
use wr_core::js;
use wr_core::speech_text::{
    card_language, chunk_speech_text, cue_lines, detect_language, is_speech_lang, language_runs,
    online_lang, pick_cue, speech_parts, split_example, ExampleParts, LangRun, SpeechCard,
    SpeechOptions, SpeechPart, SpeechRole, CUE_LANG, ONLINE_MAX_CHARS,
};

fn fronts(list: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    list.iter().map(|f| (*f, "")).collect()
}

fn card(front: &'static str) -> SpeechCard<'static> {
    SpeechCard {
        front,
        ..Default::default()
    }
}

fn part(role: SpeechRole, text: &str, lang: &str) -> SpeechPart {
    SpeechPart {
        role,
        text: text.into(),
        lang: lang.into(),
    }
}

fn run(text: &str, lang: &str) -> LangRun {
    LangRun {
        text: text.into(),
        lang: lang.into(),
    }
}

fn runs(text: &str) -> Vec<LangRun> {
    language_runs(text, "en-US")
}

fn plain() -> SpeechOptions {
    SpeechOptions::default()
}

fn all() -> SpeechOptions {
    SpeechOptions {
        with_back: true,
        with_example: true,
        with_translation: true,
        ..Default::default()
    }
}

use SpeechRole::{Back, Example, Repeat, Translation, Word};

/// 词库语言：日语词库里纯汉字的词很多，只要一部分带假名就按日语
#[test]
fn deck_language_japanese() {
    let japanese = [
        ("失調", "しっちょう"),
        ("接続", "せつぞく"),
        ("厨子", ""),
        ("一層", ""),
        ("ストレス", ""),
        ("見透かす", ""),
    ];
    assert_eq!(detect_language(&japanese), "ja-JP");
    // 正面全是汉字、但读音栏是假名：也是日语
    assert_eq!(
        detect_language(&[("失調", "しっちょう"), ("接続", "せつぞく")]),
        "ja-JP"
    );
}

/// 词库语言：英语、中文、韩语、俄语、空词库
#[test]
fn deck_language_others() {
    assert_eq!(
        detect_language(&fronts(&["abandon", "ability", "give up"])),
        "en-US"
    );
    assert_eq!(
        detect_language(&fronts(&[
            "机会成本",
            "幸存者偏差",
            "TCP 三次握手",
            "HTTP 404"
        ])),
        "zh-CN"
    );
    assert_eq!(
        detect_language(&fronts(&["안녕하세요", "감사합니다"])),
        "ko-KR"
    );
    assert_eq!(detect_language(&fronts(&["привет", "спасибо"])), "ru-RU");
    assert_eq!(detect_language(&[]), "en-US");
    assert_eq!(detect_language(&fronts(&["123", "…"])), "en-US");
}

/// 单张卡片的语言：跟着词库走，个别夹杂的词条单独判断
#[test]
fn card_language_follows_deck() {
    assert_eq!(card_language("厨子", "ja-JP"), "ja-JP");
    assert_eq!(card_language("OK", "ja-JP"), "en-US");
    assert_eq!(card_language("abandon", "ja-JP"), "en-US");
    assert_eq!(card_language("Tシャツ", "ja-JP"), "ja-JP");
    assert_eq!(card_language("123", "ja-JP"), "ja-JP");
    assert_eq!(card_language("abandon", "en-GB"), "en-GB");
    assert_eq!(card_language("放弃", "en-US"), "zh-CN");
    assert_eq!(card_language("HTTP 404 / 500", "zh-CN"), "en-US");
    assert_eq!(card_language("TCP 三次握手", "zh-CN"), "zh-CN");
    assert_eq!(card_language("ありがとう", "en-US"), "ja-JP");
    assert_eq!(card_language("bonjour", "fr-FR"), "fr-FR");
}

/// 日语：有汉字又有假名读音时读假名，纯假名的词直接读
#[test]
fn japanese_reads_kana() {
    let ja = |front, reading| {
        speech_parts(
            &SpeechCard {
                front,
                reading,
                ..Default::default()
            },
            "ja-JP",
            &plain(),
        )
    };
    assert_eq!(ja("厨子", "ずし"), [part(Word, "ずし", "ja-JP")]);
    assert_eq!(
        ja("見透かす", "みすかす"),
        [part(Word, "みすかす", "ja-JP")]
    );
    assert_eq!(
        ja("ストレス", "すとれす"),
        [part(Word, "ストレス", "ja-JP")]
    );
    assert_eq!(ja("失調", ""), [part(Word, "失調", "ja-JP")]);
    // 读音栏不是假名（比如写了罗马字）：读正面
    assert_eq!(ja("失調", "shicchou"), [part(Word, "失調", "ja-JP")]);
}

/// 英语：音标不读，只读单词
#[test]
fn english_skips_phonetics() {
    let c = SpeechCard {
        front: "abandon",
        reading: "[əˈbændən]",
        ..Default::default()
    };
    assert_eq!(
        speech_parts(&c, "en-US", &plain()),
        [part(Word, "abandon", "en-US")]
    );
}

/// 例句只读原文，不读后面的翻译
#[test]
fn example_reads_original_only() {
    let with_example = SpeechOptions {
        with_example: true,
        ..Default::default()
    };
    let second = |front, example, lang| {
        let c = SpeechCard {
            front,
            example,
            ..Default::default()
        };
        speech_parts(&c, lang, &with_example)
            .get(1)
            .map(|p| p.text.clone())
    };
    let ja = |example| second("こそ", example, "ja-JP");
    assert_eq!(ja("カビが生じる。/发霉").as_deref(), Some("カビが生じる。"));
    assert_eq!(ja("一層楼。/一层楼。").as_deref(), Some("一層楼。"));
    assert_eq!(
        ja("作業マニュアル／操作指南。").as_deref(),
        Some("作業マニュアル")
    );
    assert_eq!(
        ja("ことしこそがんばるぞ").as_deref(),
        Some("ことしこそがんばるぞ")
    );
    // 斜杠两边都是日语：不是「原文/译文」，整句读
    assert_eq!(
        ja("行く/行かない、どちらでもいい").as_deref(),
        Some("行く/行かない、どちらでもいい")
    );

    let en = |example| second("abandon", example, "en-US");
    assert_eq!(en("abandon hope 放弃希望").as_deref(), Some("abandon hope"));
    assert_eq!(
        en("He gave up smoking. / 他戒烟了。").as_deref(),
        Some("He gave up smoking.")
    );
    assert_eq!(
        en("He gave up smoking.（他戒烟了。）").as_deref(),
        Some("He gave up smoking.")
    );
    assert_eq!(
        en("and/or is common in contracts").as_deref(),
        Some("and/or is common in contracts")
    );
    // 例句整个是中文：英语语音读不了，跳过
    assert_eq!(en("放弃希望"), None);

    assert_eq!(
        second("机会成本", "时间也有机会成本。", "zh-CN").as_deref(),
        Some("时间也有机会成本。")
    );
}

/// 不开「连例句一起读」时只有单词
#[test]
fn word_only_by_default() {
    let c = SpeechCard {
        front: "abandon",
        example: "abandon hope",
        ..Default::default()
    };
    assert_eq!(
        speech_parts(&c, "en-US", &plain()),
        [part(Word, "abandon", "en-US")]
    );
    assert_eq!(speech_parts(&card(""), "en-US", &plain()), []);
}

/// 每一段都标着是单词还是例句：自动朗读时两段是分开读的（各自出现了才读）
#[test]
fn parts_are_labelled() {
    let c = SpeechCard {
        front: "厨子",
        reading: "ずし",
        example: "厨子を開ける。/打开橱柜。",
        ..Default::default()
    };
    let opts = SpeechOptions {
        with_example: true,
        ..Default::default()
    };
    assert_eq!(
        speech_parts(&c, "ja-JP", &opts),
        [
            part(Word, "ずし", "ja-JP"),
            part(Example, "厨子を開ける。", "ja-JP")
        ]
    );
    // 交给页面的 JSON 形状
    assert_eq!(
        serde_json::to_value(speech_parts(&c, "ja-JP", &opts)).unwrap(),
        json!([
            { "role": "word", "text": "ずし", "lang": "ja-JP" },
            { "role": "example", "text": "厨子を開ける。", "lang": "ja-JP" },
        ])
    );
}

/// 语言代码校验
#[test]
fn speech_lang_codes() {
    assert!(is_speech_lang("auto") && is_speech_lang("ja-JP"));
    assert!(!is_speech_lang("xx-XX") && !is_speech_lang(""));
}

/// 朗读相关的设置：默认都关着，数值夹到合法范围
#[test]
fn speech_settings() {
    let d = sanitize(&json!({}));
    assert!(!d.speak_on_appear);
    assert!(!d.speak_on_hover);
    assert!(d.show_reading);
    assert!(d.show_example);
    let s = sanitize(
        &json!({ "speakOnAppear": true, "speakOnHover": "yes", "speakRate": 9, "speakVolume": -3, "showExample": false }),
    );
    assert!(s.speak_on_appear);
    assert_eq!(s.speak_on_hover, Settings::default().speak_on_hover);
    assert_eq!(s.speak_rate, 1.5);
    assert_eq!(s.speak_volume, 0.0);
    assert!(!s.show_example);
    assert_eq!(sanitize(&json!({ "speakRate": 0.87 })).speak_rate, 0.85);
}

/// 在线语音：朗读语言对应到接口的语言参数
#[test]
fn online_lang_codes() {
    assert_eq!(online_lang("ja-JP"), "ja");
    assert_eq!(online_lang("ko-KR"), "ko");
    assert_eq!(online_lang("fr-FR"), "fr");
    // 英语、中文、葡萄牙语分地区
    assert_eq!(online_lang("en-US"), "en-US");
    assert_eq!(online_lang("en-GB"), "en-GB");
    assert_eq!(online_lang("zh-CN"), "zh-CN");
    assert_eq!(online_lang("zh-TW"), "zh-TW");
    assert_eq!(online_lang("pt-BR"), "pt-BR");
    // 粤语在接口里有自己的代码
    assert_eq!(online_lang("zh-HK"), "yue");
    assert_eq!(online_lang("ja_JP"), "ja");
    assert_eq!(online_lang(""), "en");
}

/// 在线语音：太长的文字在句子之间切开，每段都不超过接口的上限
#[test]
fn online_chunks() {
    let chunk = |text: &str| chunk_speech_text(text, ONLINE_MAX_CHARS);
    assert_eq!(chunk("カビが生じる。"), ["カビが生じる。"]);
    assert_eq!(
        chunk("  多余的   空白\n压成一个  "),
        ["多余的 空白 压成一个"]
    );
    assert!(chunk("").is_empty());

    let japanese = "これは長い文章です。".repeat(26);
    let pieces = chunk(&japanese);
    assert!(pieces.len() >= 2);
    assert!(pieces.iter().all(|p| js::char_count(p) <= ONLINE_MAX_CHARS));
    // 切在句号后面，内容一个字不少
    assert!(pieces.iter().all(|p| p.ends_with('。')));
    assert_eq!(pieces.join(""), japanese);

    let english = "This is a fairly long English sentence for testing, with commas, and more words to follow here. "
        .repeat(4)
        .trim()
        .to_string();
    let parts = chunk(&english);
    assert!(parts
        .iter()
        .all(|p| js::len(p) <= ONLINE_MAX_CHARS && p.ends_with('.')));
    assert_eq!(parts.join(" "), english);

    // 没有任何标点可切时硬切
    let lengths: Vec<usize> = chunk(&"あ".repeat(400))
        .iter()
        .map(|p| js::char_count(p))
        .collect();
    assert_eq!(lengths, [180, 180, 40]);
    // 没有句号但有逗号：在逗号后面切
    let commas = "一二三四五六七八九，".repeat(30);
    assert!(chunk(&commas)
        .iter()
        .all(|p| p.ends_with('，') && js::char_count(p) <= ONLINE_MAX_CHARS));
}

/// 「语音」这项设置：默认用系统语音，在线语音要自己打开
#[test]
fn voice_engine_setting() {
    assert_eq!(Settings::default().voice_engine, "system");
    assert_eq!(
        sanitize(&json!({ "voiceEngine": "online" })).voice_engine,
        "online"
    );
    assert_eq!(
        sanitize(&json!({ "voiceEngine": "cloud" })).voice_engine,
        "system"
    );
}

fn default_cues() -> Vec<String> {
    DEFAULT_CUES.iter().map(|s| s.to_string()).collect()
}

/// 提示语：一行一句，去掉空行和首尾空白；一句都没有就用默认的
#[test]
fn cue_lines_parse() {
    assert_eq!(
        cue_lines(" 注意咯。 \n\n  听好咯。\n"),
        ["注意咯。", "听好咯。"]
    );
    assert_eq!(cue_lines(""), default_cues());
    assert_eq!(cue_lines("   \n  "), default_cues());
    // 太长的一句截断
    assert_eq!(js::char_count(&cue_lines(&"长".repeat(100))[0]), 40);
    assert_eq!(CUE_LANG, "zh-CN");
}

/// 提示语：随机挑一句，不和上一次重复
#[test]
fn pick_cue_not_repeated() {
    let text = "一\n二\n三";
    let mut seed = 0.123_f64;
    let mut random = move || {
        seed = (seed * 9301.0 + 49297.0) % 233280.0 / 233280.0;
        seed
    };
    for _ in 0..20 {
        assert_ne!(pick_cue(text, Some("二"), &mut random), "二");
    }
    assert_eq!(pick_cue(text, None, || 0.0), "一");
    assert_eq!(pick_cue(text, Some("一"), || 0.0), "二");
    // 只有一句时只能重复
    assert_eq!(
        pick_cue("只有这一句", Some("只有这一句"), random),
        "只有这一句"
    );
}

/// 「读之前先提示一句」默认关着，提示语默认是那几句
#[test]
fn cue_settings() {
    let d = Settings::default();
    assert!(!d.speak_cue);
    assert_eq!(d.cue_text, DEFAULT_CUES.join("\n"));
    assert!(sanitize(&json!({ "speakCue": true })).speak_cue);
    assert_eq!(sanitize(&json!({ "cueText": 42 })).cue_text, d.cue_text);
    assert_eq!(
        js::len(&sanitize(&json!({ "cueText": "x".repeat(5000) })).cue_text),
        2000
    );
}

/// 一段文字按文字体系切开：日语、中文、英文各用各的语音
#[test]
fn language_runs_by_script() {
    assert_eq!(
        runs("sentimental多情善感（的），感伤（的）"),
        [
            run("sentimental", "en-US"),
            run("多情善感（的），感伤（的）", "zh-CN")
        ]
    );
    assert_eq!(
        runs("（英）gray scale；灰色标度"),
        [
            run("（英）", "zh-CN"),
            run("gray scale；", "en-US"),
            run("灰色标度", "zh-CN")
        ]
    );
    // 有假名的是日语
    assert_eq!(
        runs("手がすべってお茶をこぼした"),
        [run("手がすべってお茶をこぼした", "ja-JP")]
    );
    // 太短的西文片段（单位、OK）跟着前后的中文一起读；乘号不算字母
    assert_eq!(
        runs("真空中约 3×10⁸ m/s"),
        [run("真空中约 3×10⁸ m/s", "zh-CN")]
    );
    assert_eq!(runs("OK，没问题"), [run("OK，没问题", "zh-CN")]);
    assert_eq!(
        runs("TCP 三次握手"),
        [run("TCP", "en-US"), run("三次握手", "zh-CN")]
    );
    // 法语词库：夹着的西文按法语读
    assert_eq!(
        language_runs("bonjour 你好", "fr-FR"),
        [run("bonjour", "fr-FR"), run("你好", "zh-CN")]
    );
    assert_eq!(
        runs("안녕하세요 你好"),
        [run("안녕하세요", "ko-KR"), run("你好", "zh-CN")]
    );
    assert_eq!(runs(""), []);
}

/// 中文释义里夹着日语词：只有那个日语词用日语读，其余用中文读
#[test]
fn japanese_words_inside_chinese() {
    assert_eq!(
        runs("动词する的尊敬语；补助动词，表敬意"),
        [
            run("动词", "zh-CN"),
            run("する", "ja-JP"),
            run("的尊敬语；补助动词，表敬意", "zh-CN")
        ]
    );
    assert_eq!(
        runs("“タメ口”一词的意思是：不使用敬语说话"),
        [
            run("“タメ口”", "ja-JP"),
            run("一词的意思是：不使用敬语说话", "zh-CN")
        ]
    );
    // 日语词里的汉字跟着日语读：日文专用的字（様）、引号括号里的整段
    assert_eq!(
        runs("童话青蛙王子「カエルの王様」，故事里青蛙变成王子"),
        [
            run("童话青蛙王子「", "zh-CN"),
            run("カエルの王様」，", "ja-JP"),
            run("故事里青蛙变成王子", "zh-CN"),
        ]
    );
    assert_eq!(
        runs("「カエルの王子」的故事"),
        [run("「カエルの王子」", "ja-JP"), run("的故事", "zh-CN")]
    );
    assert_eq!(
        runs("我喜欢食べ物的味道"),
        [
            run("我喜欢", "zh-CN"),
            run("食べ物", "ja-JP"),
            run("的味道", "zh-CN")
        ]
    );
    // 假名后面直接跟「的」：是中文句子
    assert_eq!(
        runs("～ている的形式"),
        [run("～ている", "ja-JP"), run("的形式", "zh-CN")]
    );
    let c = SpeechCard {
        front: "なされる",
        back: "动词する的尊敬语",
        ..Default::default()
    };
    let opts = SpeechOptions {
        with_back: true,
        ..Default::default()
    };
    assert_eq!(
        speech_parts(&c, "ja-JP", &opts),
        [
            part(Word, "なされる", "ja-JP"),
            part(Back, "动词", "zh-CN"),
            part(Back, "する", "ja-JP"),
            part(Back, "的尊敬语", "zh-CN"),
        ]
    );
}

/// 日文的解释整段用日语读；没有假名的繁体中文还是用中文读
#[test]
fn japanese_explanations() {
    // 平假名不多，但有日文专用的汉字（電 気 鉄 線）
    assert_eq!(
        runs("所在地：京都府(京阪電気鉄道本線ほか)"),
        [run("所在地：京都府(京阪電気鉄道本線ほか)", "ja-JP")]
    );
    assert_eq!(
        runs("思考回路・精神的安定性などが切れる"),
        [run("思考回路・精神的安定性などが切れる", "ja-JP")]
    );
    // 只有片假名注音、拿不准的句子跟着整段走
    assert_eq!(
        runs("〔「お鳴らし」の略〕 屁(ヘ)。放屁(ホウヒ)。"),
        [run("〔「お鳴らし」の略〕 屁(ヘ)。放屁(ホウヒ)。", "ja-JP")]
    );
    // 日文里引用的中文词
    assert_eq!(
        runs("中国語で「你好」と言う"),
        [
            run("中国語で「", "ja-JP"),
            run("你好」", "zh-CN"),
            run("と言う", "ja-JP")
        ]
    );
    assert_eq!(runs("放棄；拋棄"), [run("放棄；拋棄", "zh-CN")]);
}

/// 简体专用字和日文专用字的表
#[test]
fn han_set_tables() {
    for ch in "动词语们说这".chars() {
        assert!(ZH_ONLY.contains(ch), "{ch}");
    }
    for ch in "動詞語様気込働".chars() {
        assert!(JA_ONLY.contains(ch), "{ch}");
    }
    // 中日通用的字两边都不算
    for ch in "的人大学王子".chars() {
        assert!(!ZH_ONLY.contains(ch) && !JA_ONLY.contains(ch), "{ch}");
    }
}

fn ex(original: &str, translation: &str) -> ExampleParts {
    ExampleParts {
        original: original.into(),
        translation: translation.into(),
    }
}

/// 例句拆成原文和翻译
#[test]
fn split_examples() {
    assert_eq!(
        split_example("カビが生じる。/发霉", "ja-JP"),
        ex("カビが生じる。", "发霉")
    );
    assert_eq!(
        split_example("作業マニュアル／操作指南。", "ja-JP"),
        ex("作業マニュアル", "操作指南。")
    );
    // 斜杠两边都是日语：没有翻译
    assert_eq!(
        split_example("行く/行かない", "ja-JP"),
        ex("行く/行かない", "")
    );
    assert_eq!(
        split_example("abandon hope 放弃希望", "en-US"),
        ex("abandon hope", "放弃希望")
    );
    assert_eq!(
        split_example("He gave up smoking.（他戒烟了。）", "en-US"),
        ex("He gave up smoking.", "他戒烟了。")
    );
    // 整句是中文：没有原文
    assert_eq!(split_example("放弃希望", "en-US"), ex("", "放弃希望"));
    assert_eq!(
        split_example("时间也有机会成本。", "zh-CN"),
        ex("时间也有机会成本。", "")
    );
}

/// 连释义、例句翻译一起读：每一段用它自己的语言
#[test]
fn back_and_translation_in_their_own_language() {
    let c = SpeechCard {
        front: "失調",
        reading: "しっちょう",
        back: "失调，不调和",
        example: "栄養失調。/营养失调。",
    };
    assert_eq!(
        speech_parts(&c, "ja-JP", &all()),
        [
            part(Word, "しっちょう", "ja-JP"),
            part(Back, "失调，不调和", "zh-CN"),
            part(Example, "栄養失調。", "ja-JP"),
            part(Translation, "营养失调。", "zh-CN"),
        ]
    );
    // 词性标记不读
    let c = SpeechCard {
        front: "ability",
        back: "n. 能力；v. 使能够",
        ..Default::default()
    };
    assert_eq!(
        speech_parts(&c, "en-US", &all()),
        [
            part(Word, "ability", "en-US"),
            part(Back, "能力；使能够", "zh-CN")
        ]
    );
    // 释义太长：只读弹幕上显示得下的那么长，在分隔处截断
    let c = SpeechCard {
        front: "溺れる",
        reading: "おぼれる",
        back: "溺水，淹没溺死，淹死；沉溺，沉湎，沉迷，迷恋；专心致志；临渴掘井",
        ..Default::default()
    };
    let long = speech_parts(
        &c,
        "ja-JP",
        &SpeechOptions {
            back_chars: 20,
            ..all()
        },
    );
    // 弹幕上显示的是「溺水，淹没溺死，淹死；沉溺，沉湎，沉迷…」
    assert_eq!(long[1].text, "溺水，淹没溺死，淹死；沉溺，沉湎，沉迷");
    // 不开就不读
    let c = SpeechCard {
        front: "abandon",
        back: "v. 放弃",
        example: "abandon hope 放弃希望",
        ..Default::default()
    };
    let opts = SpeechOptions {
        with_example: true,
        ..Default::default()
    };
    let roles: Vec<&str> = speech_parts(&c, "en-US", &opts)
        .iter()
        .map(|p| p.role.as_str())
        .collect();
    assert_eq!(roles, ["word", "example"]);
}

/// 读完之后把单词再读几遍
#[test]
fn repeat_word_at_the_end() {
    let c = SpeechCard {
        front: "失調",
        reading: "しっちょう",
        back: "失调，不调和",
        example: "栄養失調。/营养失调。",
    };
    // 排在释义、例句、翻译的后面；读的和开头那一遍一样（日语汉字词读假名）
    let triples: Vec<(&str, String, String)> = speech_parts(
        &c,
        "ja-JP",
        &SpeechOptions {
            repeat_word: 2,
            ..all()
        },
    )
    .into_iter()
    .map(|p| (p.role.as_str(), p.text, p.lang))
    .collect();
    let expected: Vec<(&str, String, String)> = [
        ("word", "しっちょう", "ja-JP"),
        ("back", "失调，不调和", "zh-CN"),
        ("example", "栄養失調。", "ja-JP"),
        ("translation", "营养失调。", "zh-CN"),
        ("repeat", "しっちょう", "ja-JP"),
        ("repeat", "しっちょう", "ja-JP"),
    ]
    .into_iter()
    .map(|(r, t, l)| (r, t.to_string(), l.to_string()))
    .collect();
    assert_eq!(triples, expected);
    // 只读单词的时候：单词连着多读几遍
    let c2 = SpeechCard {
        front: "abandon",
        back: "v. 放弃",
        ..Default::default()
    };
    let pairs: Vec<(SpeechRole, String)> = speech_parts(
        &c2,
        "en-US",
        &SpeechOptions {
            repeat_word: 3,
            ..Default::default()
        },
    )
    .into_iter()
    .map(|p| (p.role, p.text))
    .collect();
    assert_eq!(
        pairs,
        [
            (Word, "abandon".to_string()),
            (Repeat, "abandon".to_string()),
            (Repeat, "abandon".to_string()),
            (Repeat, "abandon".to_string()),
        ]
    );
    // 不开就不重复；没有单词可读的卡片没什么可重复的
    assert!(!speech_parts(&c, "ja-JP", &all())
        .iter()
        .any(|p| p.role == Repeat));
    let c3 = SpeechCard {
        front: "",
        back: "放弃",
        ..Default::default()
    };
    let roles: Vec<SpeechRole> = speech_parts(
        &c3,
        "en-US",
        &SpeechOptions {
            with_back: true,
            repeat_word: 2,
            ..Default::default()
        },
    )
    .iter()
    .map(|p| p.role)
    .collect();
    assert_eq!(roles, [Back]);

    let d = Settings::default();
    assert!(!d.speak_repeat);
    assert_eq!(d.speak_repeat_times, 2);
    assert!(sanitize(&json!({ "speakRepeat": true })).speak_repeat);
    assert_eq!(
        sanitize(&json!({ "speakRepeatTimes": 3 })).speak_repeat_times,
        3
    );
    assert_eq!(
        sanitize(&json!({ "speakRepeatTimes": 99 })).speak_repeat_times,
        5
    );
    assert_eq!(
        sanitize(&json!({ "speakRepeatTimes": 0 })).speak_repeat_times,
        1
    );
    assert_eq!(
        sanitize(&json!({ "speakRepeatTimes": 2.6 })).speak_repeat_times,
        3
    );
    assert_eq!(
        sanitize(&json!({ "speakRepeatTimes": "x" })).speak_repeat_times,
        2
    );
}
