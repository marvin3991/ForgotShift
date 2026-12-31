//! 英文排除字表。
//!
//! 有些英文字剛好可以整個當成一個注音音節，例如 `up` 是 ㄧㄣ、`no` 是 ㄙㄟ。
//! 一段內容用空白切開後，如果每一段都是這張表裡的字，就當成英文，不提示。
//!
//! 原本的設計是「整段在英文排除字表中就排除」。只比對整段的話，這張表幾乎不會生效，
//! 因為單一個字最多只有一個音節，本來就達不到提示門檻。所以這裡改成逐字比對，
//! 連續打兩個以上這類英文字（例如 `no up `）才不會跳出提示。

/// 既是常用英文字、又能整個當成一個一聲音節的字。
///
/// 產生方式：把大千鍵盤上只用字母鍵、而且在內建詞庫裡有一聲讀音的按鍵組合全部列出（119 組），
/// 再和 google-10000-english 的一萬個常用英文字取交集，得到下面 48 個。
/// 詞庫版本見 `vendor/mcbopomofo/README.md`，英文字表取自
/// <https://github.com/first20hours/google-10000-english> 的 `google-10000-english.txt`（2026-12-27）。
pub const ENGLISH_WORDS: [&str; 48] = [
    "ai", "ak", "al", "ap", "au", "cj", "cl", "co", "dj", "dk", "dl", "el", "ep", "fm", "fu", "g", "gl", "gp", "h",
    "hl", "hp", "i", "j", "jo", "jp", "k", "l", "m", "mp", "n", "nj", "nl", "no", "np", "p", "rm", "ru", "sk", "sl",
    "t", "tp", "u", "ui", "ul", "up", "wu", "xl", "y",
];

/// 會原樣留在原文裡的標點（`parse` 把它們換成全形的那幾個）。它們不是字，比對時不算。
const PUNCTUATION: [char; 5] = ['?', '!', ':', '<', '>'];

/// 這段原文是否每個字都在英文排除字表裡。空的內容回傳 `false`。
///
/// 字前後的標點先去掉，只有標點的一段略過：`up up up !` 仍然是英文。
pub fn is_all_english(raw: &str) -> bool {
    let mut any = false;
    for word in raw.split(' ').map(|word| word.trim_matches(PUNCTUATION)).filter(|word| !word.is_empty()) {
        if !ENGLISH_WORDS.contains(&word) {
            return false;
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Dictionary;
    use crate::parse::{Key, parse};

    #[test]
    fn the_list_is_sorted_and_has_no_duplicates() {
        let mut sorted = ENGLISH_WORDS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, ENGLISH_WORDS.to_vec());
    }

    /// 表裡的每個字後面接空白，都真的會被當成一個一聲的音節。不是的話就不該在表裡。
    #[test]
    fn every_listed_word_is_a_complete_first_tone_syllable() {
        for word in ENGLISH_WORDS {
            let keys: Vec<Key> = word.chars().chain([' ']).map(Key::Plain).collect();
            let segment = parse(Dictionary::builtin(), &keys).unwrap_or_else(|| panic!("{word} 不是注音"));
            assert_eq!(segment.syllable_count, 1, "{word}");
            assert!(segment.tail.is_empty(), "{word}");
        }
    }

    #[test]
    fn punctuation_next_to_the_words_does_not_stop_them_being_english() {
        // `?!:<>` 會原樣留在原文裡。前後有空白時自成一段，不能因為它不在表裡就當成不是英文。
        assert!(is_all_english("up up up !"));
        assert!(is_all_english("i < n"));
        assert!(is_all_english("u up ?"));
        assert!(is_all_english("no !up"));
        assert!(!is_all_english("? !"), "punctuation alone is not English");
        assert!(!is_all_english("up su3 !"));
    }

    #[test]
    fn matches_only_when_every_word_is_listed() {
        assert!(is_all_english("no up"));
        assert!(is_all_english("no up "));
        assert!(is_all_english("i"));
        assert!(!is_all_english("no su3"));
        assert!(!is_all_english("su3cl3"));
        assert!(!is_all_english("up ji3"));
        assert!(!is_all_english(""));
        assert!(!is_all_english("   "));
    }
}
