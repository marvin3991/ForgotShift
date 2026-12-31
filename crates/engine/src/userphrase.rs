//! 使用者自己的詞：微軟注音的手動造詞與自動學習的詞。
//!
//! 這裡只負責保存與查詢。檔案解析在 `forgotshift-userdict`。

use std::collections::HashMap;

use crate::syllable::Syllable;

/// 使用者的詞最少要有幾個字（只收 2 到 9 個字的中文詞）。
pub const MIN_USER_PHRASE_LEN: usize = 2;
/// 使用者的詞最多可以有幾個字。
pub const MAX_USER_PHRASE_LEN: usize = 9;

/// 使用者的詞。同一個讀音可以有不只一個詞，依加入的順序保存；相同的詞不重複加入。
///
/// 同音的手動造詞要用哪一個，由選字時決定（見 [`crate::convert`]）。
#[derive(Clone, Debug, Default)]
pub struct UserPhrases {
    manual: HashMap<Vec<Syllable>, Vec<String>>,
    learned: HashMap<Vec<Syllable>, Vec<String>>,
    max_len: usize,
}

impl UserPhrases {
    pub fn new() -> UserPhrases {
        UserPhrases::default()
    }

    /// 加入一個手動造詞。字數不在 2 到 9 之間、字數和讀音數不同，
    /// 或同一個讀音下已經有相同的詞時，不加入並回傳 `false`。
    pub fn add_manual(&mut self, reading: &[Syllable], phrase: &str) -> bool {
        let added = add(&mut self.manual, reading, phrase);
        if added {
            self.max_len = self.max_len.max(reading.len());
        }
        added
    }

    /// 加入一個自動學習的詞。字數不合，或同一個讀音下已經有相同的詞時，不加入並回傳 `false`。
    pub fn add_learned(&mut self, reading: &[Syllable], phrase: &str) -> bool {
        let added = add(&mut self.learned, reading, phrase);
        if added {
            self.max_len = self.max_len.max(reading.len());
        }
        added
    }

    /// 這串讀音的手動造詞，依加入順序。
    pub fn manual(&self, reading: &[Syllable]) -> &[String] {
        self.manual.get(reading).map_or(&[], Vec::as_slice)
    }

    /// 這串讀音的自動學習詞，依加入順序。
    pub fn learned(&self, reading: &[Syllable]) -> &[String] {
        self.learned.get(reading).map_or(&[], Vec::as_slice)
    }

    /// 最長的詞有幾個字。沒有任何詞時是 0。
    pub fn max_len(&self) -> usize {
        self.max_len
    }

    pub fn manual_count(&self) -> usize {
        self.manual.values().map(Vec::len).sum()
    }

    pub fn learned_count(&self) -> usize {
        self.learned.values().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.manual.is_empty() && self.learned.is_empty()
    }
}

fn add(phrases: &mut HashMap<Vec<Syllable>, Vec<String>>, reading: &[Syllable], phrase: &str) -> bool {
    if !acceptable(reading, phrase) {
        return false;
    }
    let same_reading = phrases.entry(reading.to_vec()).or_default();
    if same_reading.iter().any(|p| p == phrase) {
        return false;
    }
    same_reading.push(phrase.to_owned());
    true
}

fn acceptable(reading: &[Syllable], phrase: &str) -> bool {
    (MIN_USER_PHRASE_LEN..=MAX_USER_PHRASE_LEN).contains(&reading.len()) && phrase.chars().count() == reading.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(parts: &[&str]) -> Vec<Syllable> {
        parts.iter().map(|p| Syllable::parse_zhuyin(p).unwrap()).collect()
    }

    #[test]
    fn manual_phrases_can_share_a_reading_but_not_repeat() {
        let mut user = UserPhrases::new();
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);
        assert!(user.add_manual(&key, "貓砂"));
        assert!(user.add_manual(&key, "貓沙"));
        assert!(!user.add_manual(&key, "貓砂"));
        assert_eq!(user.manual(&key), ["貓砂".to_owned(), "貓沙".to_owned()]);
        assert_eq!(user.manual_count(), 2);
        assert_eq!(user.max_len(), 2);
        assert!(user.manual(&reading(&["ㄇㄠ", "ㄏㄜˋ"])).is_empty());
    }

    #[test]
    fn learned_phrases_can_share_a_reading_but_not_repeat() {
        let mut user = UserPhrases::new();
        let key = reading(&["ㄖㄡˋ", "ㄋㄧˊ"]);
        assert!(user.add_learned(&key, "肉泥"));
        assert!(user.add_learned(&key, "肉尼"));
        assert!(!user.add_learned(&key, "肉泥"));
        assert_eq!(user.learned(&key), ["肉泥".to_owned(), "肉尼".to_owned()]);
        assert_eq!(user.learned_count(), 2);
        assert!(user.learned(&reading(&["ㄖㄡˋ", "ㄇㄛˋ"])).is_empty());
    }

    #[test]
    fn rejects_phrases_outside_two_to_nine_characters() {
        let mut user = UserPhrases::new();
        assert!(!user.add_manual(&reading(&["ㄖㄡˋ"]), "刀"));
        assert!(!user.add_learned(&reading(&["ㄖㄡˋ"]), "刀"));
        let ten = reading(&["ㄧ"; 10]);
        assert!(!user.add_manual(&ten, "一一一一一一一一一一"));
        let nine = reading(&["ㄧ"; 9]);
        assert!(user.add_manual(&nine, "一一一一一一一一一"));
        assert_eq!(user.max_len(), 9);
        assert!(!user.add_manual(&[], ""));
    }

    #[test]
    fn rejects_phrases_whose_length_differs_from_the_reading() {
        let mut user = UserPhrases::new();
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);
        assert!(!user.add_manual(&key, "貓"));
        assert!(!user.add_manual(&key, "貓砂盆"));
        assert!(!user.add_learned(&key, ""));
        assert!(user.is_empty());
        assert_eq!(user.max_len(), 0);
    }
}
