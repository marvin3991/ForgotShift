//! 從造詞檔的內容一路到引擎的預覽：解析、篩選、放進引擎、轉換。
//!
//! 檔案內容都是人造的，版面和實際的檔案相同。

use forgotshift_engine::{Dictionary, Engine, Key, UserPhrases};
use forgotshift_userdict::fixture::{Record, export_line, hftl_file, upt_file, utf16le_with_bom};
use forgotshift_userdict::{add_learned, add_manual, hftl, parse_exported, upt};

/// 「貓砂懶人包」在大千鍵盤上的按鍵（驗收用的輸入）。
const TYPED: &str = "al g8 x03bp61l ";

fn typed(text: &str) -> Vec<Key> {
    text.chars().map(Key::Plain).collect()
}

fn preview(user: UserPhrases) -> String {
    let engine = Engine::new(Dictionary::builtin(), user);
    engine.analyze(&typed(TYPED), &|_| false).expect("the sample input is detected").preview
}

fn no_big5(_: &[u8]) -> Option<String> {
    None
}

#[test]
fn a_manual_phrase_file_changes_the_preview() {
    assert_ne!(preview(UserPhrases::new()), "貓砂懶人包", "the builtin dictionary alone should not know 貓砂");

    let bytes = upt_file(&[Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
    let mut user = UserPhrases::new();
    let applied = add_manual(&mut user, &upt::parse(&bytes).unwrap());
    assert_eq!((applied.added, applied.not_added), (1, 0));
    assert_eq!(preview(user), "貓砂懶人包");
}

#[test]
fn an_exported_text_file_works_as_the_fallback_source() {
    let bytes = utf16le_with_bom(&[export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
    let mut user = UserPhrases::new();
    add_manual(&mut user, &parse_exported(&bytes, &no_big5).unwrap());
    assert_eq!(preview(user), "貓砂懶人包");
}

#[test]
fn a_nine_character_manual_phrase_is_used_whole() {
    // 造詞不受內建詞庫 6 個字的上限限制。
    let text = "貓砂懶人包貓砂懶人";
    let reading = ["ㄇㄠ", "ㄕㄚ", "ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ", "ㄇㄠ", "ㄕㄚ", "ㄌㄢˇ", "ㄖㄣˊ"];
    let bytes = upt_file(&[Record::new(text, &reading)]);
    let mut user = UserPhrases::new();
    add_manual(&mut user, &upt::parse(&bytes).unwrap());

    let engine = Engine::new(Dictionary::builtin(), user);
    let keys = typed("al g8 x03bp61l al g8 x03bp6");
    assert_eq!(engine.analyze(&keys, &|_| false).unwrap().preview, text);
}

#[test]
fn a_learned_phrase_file_loads_into_the_learned_set() {
    let bytes = hftl_file(&[Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
    let mut user = UserPhrases::new();
    let applied = add_learned(&mut user, &hftl::parse(&bytes).unwrap());
    assert_eq!((applied.added, applied.not_added), (1, 0));
    assert_eq!(user.learned_count(), 1);
    assert_eq!(user.manual_count(), 0);
}

#[test]
fn a_broken_phrase_file_leaves_the_engine_working() {
    // 絕不能因為造詞檔壞掉而無法啟動。讀取失敗時照常用內建詞庫。
    let mut bytes = upt_file(&[Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
    bytes.truncate(bytes.len() / 2);

    assert!(upt::parse(&bytes).is_err(), "a truncated file must be rejected whole");
    assert!(preview(UserPhrases::new()).ends_with("懶人包"));
}
