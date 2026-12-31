//! 驗收項目裡屬於引擎的部分，用內建詞庫實測。
//!
//! 這些測試依賴 `vendor/mcbopomofo/data.txt` 的內容。更新詞庫後選字結果改變時，
//! 要逐筆確認是詞庫變了還是程式錯了。

use forgotshift_engine::{Analysis, Engine, Key, Syllable, UserPhrases};

/// 把一串字元當成按鍵。大寫字母與 `?!:<>` 視為按住 Shift，其餘視為沒按。
fn typed(text: &str) -> Vec<Key> {
    text.chars()
        .map(|c| if c.is_ascii_uppercase() || "?!:<>".contains(c) { Key::Shifted(c) } else { Key::Plain(c) })
        .collect()
}

fn numpad(text: &str) -> Vec<Key> {
    text.chars().map(Key::Numpad).collect()
}

fn analyze(engine: &Engine, text: &str) -> Option<Analysis> {
    engine.analyze(&typed(text), &|_| false)
}

fn reading(parts: &[&str]) -> Vec<Syllable> {
    parts.iter().map(|p| Syllable::parse_zhuyin(p).unwrap()).collect()
}

#[test]
fn long_sentence_is_detected_and_blocks_enter() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "rup wu0 wu0 fu4cp3cl3ji3vu;3fm4ej/ m06n041j4").unwrap();
    assert_eq!(result.syllable_count, 13);
    assert!(result.meets_block_threshold);
    assert_eq!(result.preview, "今天天氣很好我想去公園散步");
    assert_eq!(result.start, 0);
    assert_eq!(result.replaced_len(), 44);
}

/// 有些輕聲的讀音沒有對應的單字，只出現在多字詞裡（ㄐㄧㄚ˙、ㄉㄤ˙、ㄧㄝ˙）。
#[test]
fn neutral_tone_readings_that_only_exist_inside_words_are_recognized() {
    let engine = Engine::with_builtin_dictionary();
    assert_eq!(analyze(&engine, "xl3bp6ru87").unwrap().preview, "老人家");
    assert_eq!(analyze(&engine, "1u042;7").unwrap().preview, "便當");
    assert_eq!(analyze(&engine, "u,6u,7").unwrap().preview, "爺爺");
}

/// 這種讀音單獨出現、前後又湊不成詞時選不出字：不提示，也不能當掉。
#[test]
fn a_reading_that_cannot_be_spelled_out_gives_no_hint() {
    let engine = Engine::with_builtin_dictionary();
    assert_eq!(analyze(&engine, "su32;7"), None);
}

/// 英文字後面接一個前後有空白的標點，仍然是英文：不提示，更不能擋 Enter。
#[test]
fn english_words_followed_by_spaced_punctuation_show_no_hint() {
    let engine = Engine::with_builtin_dictionary();
    assert_eq!(analyze(&engine, "up up up "), None);
    assert_eq!(analyze(&engine, "up up up !"), None);
    assert_eq!(analyze(&engine, "i < n "), None);
}

/// 選不出字的音節不能讓後面整段都沒有提示：和遇到不合法的音節一樣，從下一個空白之後重新判斷。
#[test]
fn an_unspellable_reading_does_not_silence_what_follows() {
    let engine = Engine::with_builtin_dictionary();
    // 「妥當」的「當」打成輕聲。詞庫的「妥當」是四聲，ㄉㄤ˙ 只出現在「便當」「行當」裡。
    let typed_text = "wji32;7au/6wu0 yl3g;4d9 cjo4";
    let result = analyze(&engine, typed_text).unwrap();
    assert_eq!(result.preview, "早上開會");
    assert_eq!(result.start, "wji32;7au/6wu0 ".len());
    assert_eq!(result.raw, "yl3g;4d9 cjo4");

    // 英文後面接注音：`b; ` 剛好是只出現在「鬧嚷嚷」裡的 ㄖㄤ。
    let result = analyze(&engine, "plan b; su3cl3").unwrap();
    assert_eq!(result.preview, "你好");
    assert_eq!(result.start, "plan b; ".len());
}

/// 「貓砂」不在內建詞庫（內建詞庫收的是同音的「貓沙」），要靠使用者的造詞。
#[test]
fn user_phrase_gives_the_expected_word() {
    let mut user = UserPhrases::new();
    assert!(user.add_manual(&reading(&["ㄇㄠ", "ㄕㄚ"]), "貓砂"));
    let engine = Engine::new(forgotshift_engine::Dictionary::builtin(), user);
    let result = analyze(&engine, "al g8 x03bp61l ").unwrap();
    assert_eq!(result.preview, "貓砂懶人包");
    assert_eq!(result.syllable_count, 5);
    assert!(result.meets_block_threshold);
}

#[test]
fn without_the_user_phrase_the_rest_is_still_converted() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "al g8 x03bp61l ").unwrap();
    assert!(result.preview.ends_with("懶人包"), "{}", result.preview);
    assert_eq!(result.preview.chars().count(), 5);
}

#[test]
fn everyday_sentences_convert_as_expected() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "au/6wu0 yl3g;4d9 cjo41j6ul4t62l4").unwrap();
    assert_eq!(result.preview, "明天早上開會不要遲到");
    assert!(result.meets_block_threshold);

    let result = analyze(&engine, "ao6jp4wu6").unwrap();
    assert_eq!(result.preview, "沒問題");
    assert!(result.meets_block_threshold);
}

#[test]
fn shifted_question_mark_is_converted_and_enter_is_blocked() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "su35 2l4a87?").unwrap();
    assert_eq!(result.preview, "你知道嗎？");
    assert!(result.meets_block_threshold);
    assert_eq!(result.replaced_len(), 12);
}

#[test]
fn two_syllables_show_a_hint_but_do_not_block_enter() {
    let engine = Engine::with_builtin_dictionary();
    for text in ["m4 m6", "g4 vu4", "m3 m4", "ul 94"] {
        let result = analyze(&engine, text).unwrap_or_else(|| panic!("{text} 應該提示"));
        assert_eq!(result.syllable_count, 2, "{text}");
        assert!(!result.meets_block_threshold, "{text}");
    }
}

#[test]
fn the_hint_appears_at_the_second_syllable() {
    let engine = Engine::with_builtin_dictionary();
    assert!(analyze(&engine, "su3").is_none());
    assert!(analyze(&engine, "su3cl").is_none());
    let result = analyze(&engine, "su3cl3").unwrap();
    assert_eq!(result.preview, "你好");
    assert!(!result.meets_block_threshold);
}

#[test]
fn uppercase_input_is_not_detected() {
    let engine = Engine::with_builtin_dictionary();
    let keys = [Key::Shifted('U'), Key::Shifted('L'), Key::Plain(' '), Key::Plain('9'), Key::Plain('4')];
    assert_eq!(engine.analyze(&keys, &|_| false), None);
    let keys = [Key::Shifted('M'), Key::Plain('3'), Key::Plain(' '), Key::Shifted('M'), Key::Plain('4')];
    assert_eq!(engine.analyze(&keys, &|_| false), None);
}

#[test]
fn short_english_and_codes_are_not_detected() {
    let engine = Engine::with_builtin_dictionary();
    for text in ["up", "ai", "k3", "mp3", "a8", "up ", "no up ", "i no "] {
        assert_eq!(analyze(&engine, text), None, "{text}");
    }
}

#[test]
fn numbers_are_not_detected() {
    let engine = Engine::with_builtin_dictionary();
    for text in ["0912345678", "2026/12/26", "350", "5454", "54 54 "] {
        assert_eq!(analyze(&engine, text), None, "主鍵盤 {text}");
        assert_eq!(engine.analyze(&numpad(text), &|_| false), None, "數字鍵盤 {text}");
    }
}

#[test]
fn ordinary_english_sentences_are_not_detected() {
    let engine = Engine::with_builtin_dictionary();
    let sentences = [
        "the quick brown fox jumps over the lazy dog",
        "please send me the quotation by friday",
        "hello this is a test of the system",
        "i think we should go up to the second floor",
        "thank you for your help with the order",
    ];
    for sentence in sentences {
        // 模擬逐鍵輸入：打到任何一個位置都不可以提示。
        let keys = typed(sentence);
        for end in 1..=keys.len() {
            let result = engine.analyze(&keys[..end], &|_| false);
            assert_eq!(result, None, "{:?}", &sentence[..end]);
        }
    }
}

#[test]
fn the_suppression_list_is_consulted_with_the_trimmed_raw_text() {
    let engine = Engine::with_builtin_dictionary();
    let keys = typed("ul 94");
    assert!(engine.analyze(&keys, &|_| false).is_some());
    assert_eq!(engine.analyze(&keys, &|raw| raw == "ul 94"), None);

    // 結尾的空白不影響比對。
    let keys = typed("g4 vu4 ");
    assert_eq!(engine.analyze(&keys, &|raw| raw == "g4 vu4"), None);

    // 繼續往下打就不是同一段，會再提示。
    let keys = typed("ul 94su3");
    assert!(engine.analyze(&keys, &|raw| raw == "ul 94").is_some());
}

#[test]
fn english_before_a_space_is_left_alone() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "line xu06xji4").unwrap();
    assert_eq!(result.start, 5);
    assert_eq!(result.preview, "聯絡");
    assert_eq!(result.raw, "xu06xji4");
    assert_eq!(result.replaced_len(), 8);
}

#[test]
fn an_unfinished_syllable_is_reported_as_the_tail() {
    let engine = Engine::with_builtin_dictionary();
    let result = analyze(&engine, "su3cl3a").unwrap();
    assert_eq!(result.preview, "你好");
    assert_eq!(result.raw, "su3cl3");
    assert_eq!(result.tail, "a");
    assert_eq!(result.replaced_len(), 7);
}

#[test]
fn numpad_digits_stay_in_the_preview() {
    let engine = Engine::with_builtin_dictionary();
    let mut keys = typed("ji3u.3");
    keys.extend(numpad("30"));
    keys.extend(typed("ek7"));
    let result = engine.analyze(&keys, &|_| false).unwrap();
    assert_eq!(result.preview, "我有30個");
    assert_eq!(result.syllable_count, 3);
}

#[test]
fn every_prefix_of_a_long_input_is_handled_without_panicking() {
    let engine = Engine::with_builtin_dictionary();
    let keys = typed("rup wu0 wu0 fu4cp3cl3ji3vu;3fm4ej/ m06n041j4 su35 2l4a87? line OK [x] 5454");
    for end in 0..=keys.len() {
        let _ = engine.analyze(&keys[..end], &|_| false);
    }
}
