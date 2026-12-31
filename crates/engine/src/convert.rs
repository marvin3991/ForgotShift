//! 選字：把一串音節轉成分數最高的中文（詞頻計分的最佳路徑）。

use crate::dict::Dictionary;
use crate::dict_format::MAX_WORD_LEN;
use crate::syllable::Syllable;
use crate::userphrase::UserPhrases;

/// 手動造詞每個字的分數。
///
/// 手動造詞優先度最高，讀音完全符合就採用。內建詞庫的分數都是負數，
/// 單字最低約 -8000，所以只要這個數字遠大於整段文字可能累積的負分，
/// 含有手動造詞的路徑就一定勝出。十億足以涵蓋十萬個音節。
pub const MANUAL_PHRASE_SCORE_PER_SYLLABLE: i64 = 1_000_000_000;

/// 替同音的手動造詞排順序時，詞庫裡沒有這個讀音的字所用的分數（千分之一為單位）。
///
/// 內建詞庫最低的分數是 -8000（`vendor/mcbopomofo/data.txt` 的最小值 -8.0），
/// 這個數字比它更低，讓詞庫認不得的字排在認得的字後面。
pub const UNKNOWN_CHARACTER_SCORE_MILLI: i64 = -10_000;

/// 自動學習的詞額外加的分數（千分之一為單位，等於對數機率加 2）。
///
/// 自動學習的詞加分但不強制。這個數值還沒有用實際語料校正，
/// 是依內建詞庫的分數分布訂的起始值：詞庫沒有的二字詞以中位數約 -6.3 估分，
/// 加分後約 -4.3，會贏過兩個單字各自選字，但不會蓋過常用的同音詞（約 -3.5 以上）。
pub const LEARNED_PHRASE_BONUS_MILLI: i64 = 2_000;

/// 一個詞的來源。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WordSource {
    /// 內建詞庫。
    Builtin,
    /// 使用者的手動造詞。
    Manual,
    /// 微軟注音自動學習的詞。
    Learned,
}

/// 選字結果裡的一個詞。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Word {
    pub text: String,
    /// 這個詞涵蓋幾個音節，也就是幾個字。
    pub len: usize,
    pub source: WordSource,
}

/// 一串音節的選字結果。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Conversion {
    pub words: Vec<Word>,
}

impl Conversion {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect()
    }

    /// 結果裡是否至少有一個 `min_len` 個字以上的詞。
    pub fn has_word_of_len(&self, min_len: usize) -> bool {
        self.words.iter().any(|w| w.len >= min_len)
    }
}

#[derive(Clone)]
struct Step {
    score: i64,
    previous: usize,
    word: Word,
}

/// 找出分數總和最高的斷詞與選字。
///
/// 任何一個音節在詞庫與使用者的詞裡都找不到對應的字時回傳 `None`。
/// 傳入空的音節串會得到空的結果。
pub fn convert(dict: &Dictionary, user: &UserPhrases, syllables: &[Syllable]) -> Option<Conversion> {
    let count = syllables.len();
    // steps[i] 是走到第 i 個音節之前的最佳路徑的最後一步。
    let mut steps: Vec<Option<Step>> = vec![None; count + 1];
    let mut reachable = vec![false; count + 1];
    reachable[0] = true;
    let longest = MAX_WORD_LEN.max(user.max_len());

    for start in 0..count {
        if !reachable[start] {
            continue;
        }
        let base_score = steps[start].as_ref().map_or(0, |s| s.score);
        for len in 1..=longest.min(count - start) {
            let key = &syllables[start..start + len];
            let Some((word_score, word)) = best_word(dict, user, key) else { continue };
            let total = base_score + word_score;
            let end = start + len;
            let better = steps[end].as_ref().is_none_or(|existing| total > existing.score);
            if better {
                steps[end] = Some(Step { score: total, previous: start, word });
                reachable[end] = true;
            }
        }
    }

    if count > 0 && !reachable[count] {
        return None;
    }
    let mut words = Vec::new();
    let mut at = count;
    while at > 0 {
        let step = steps[at].take()?;
        at = step.previous;
        words.push(step.word);
    }
    words.reverse();
    Some(Conversion { words })
}

/// 這段讀音分數最高的一個詞，連同它的分數。
fn best_word(dict: &Dictionary, user: &UserPhrases, key: &[Syllable]) -> Option<(i64, Word)> {
    let len = key.len();
    if let Some(phrase) = pick_manual(dict, key, user.manual(key)) {
        // 加上字數的平方，讓一個長的手動造詞贏過幾個短的手動造詞拼起來。
        let score = MANUAL_PHRASE_SCORE_PER_SYLLABLE * len as i64 + (len * len) as i64;
        return Some((score, Word { text: phrase.to_owned(), len, source: WordSource::Manual }));
    }

    let mut best: Option<(i64, Word)> = None;
    if let Some(candidate) = dict.best(key) {
        best =
            Some((i64::from(candidate.score_milli), Word { text: candidate.phrase, len, source: WordSource::Builtin }));
    }
    for phrase in user.learned(key) {
        let base = dict.score_of(key, phrase).unwrap_or_else(|| dict.default_score(len));
        let score = i64::from(base) + LEARNED_PHRASE_BONUS_MILLI;
        if best.as_ref().is_none_or(|(existing, _)| score > *existing) {
            best = Some((score, Word { text: phrase.clone(), len, source: WordSource::Learned }));
        }
    }
    best
}

/// 同一個讀音有好幾個手動造詞時選一個：每個字在內建詞庫的單字分數加起來最高的，
/// 也就是由比較常用的字組成的那一個。分數相同時選先加入的。
///
/// 提示框只顯示一個預覽，沒有選字清單，所以一定要選定一個。
/// 微軟注音自己怎麼排這些同音詞沒有公開的資料，這個做法是本程式自己訂的。
fn pick_manual<'a>(dict: &Dictionary, key: &[Syllable], phrases: &'a [String]) -> Option<&'a str> {
    let (first, rest) = phrases.split_first()?;
    if rest.is_empty() {
        return Some(first);
    }
    let familiarity = |phrase: &str| -> i64 {
        let mut buffer = [0u8; 4];
        phrase
            .chars()
            .zip(key)
            .map(|(c, &syllable)| {
                dict.score_of(&[syllable], c.encode_utf8(&mut buffer)).map_or(UNKNOWN_CHARACTER_SCORE_MILLI, i64::from)
            })
            .sum()
    };
    let mut best = (familiarity(first), first.as_str());
    for phrase in rest {
        let score = familiarity(phrase);
        if score > best.0 {
            best = (score, phrase.as_str());
        }
    }
    Some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict_format::{Entry, build_blob};

    fn reading(parts: &[&str]) -> Vec<Syllable> {
        parts.iter().map(|p| Syllable::parse_zhuyin(p).unwrap()).collect()
    }

    fn entry(parts: &[&str], phrase: &str, score_milli: i16) -> Entry {
        Entry { key: reading(parts).iter().map(|s| s.code()).collect(), phrase: phrase.into(), score_milli }
    }

    /// 測試用的小詞庫，分數是為了測試情境自己訂的。
    fn small() -> Dictionary {
        Dictionary::from_bytes(build_blob(vec![
            entry(&["ㄇㄠ"], "貓", -3000),
            entry(&["ㄕㄚ"], "沙", -2000),
            entry(&["ㄕㄚ"], "砂", -4500),
            entry(&["ㄌㄢˇ"], "懶", -3000),
            entry(&["ㄖㄣˊ"], "人", -3200),
            entry(&["ㄅㄠ"], "包", -3100),
            entry(&["ㄌㄢˇ", "ㄖㄣˊ"], "懶人", -5300),
            entry(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"], "懶人包", -5800),
            entry(&["ㄖㄣˊ", "ㄅㄠ"], "人包", -7000),
        ]))
        .unwrap()
    }

    #[test]
    fn empty_input_gives_an_empty_result() {
        let result = convert(&small(), &UserPhrases::new(), &[]).unwrap();
        assert!(result.words.is_empty());
        assert_eq!(result.text(), "");
        assert!(!result.has_word_of_len(1));
    }

    #[test]
    fn prefers_the_path_with_the_highest_total_score() {
        // 懶人包 -5800 贏過 懶人 + 包（-8400）與 懶 + 人包（-10000）。
        let result = convert(&small(), &UserPhrases::new(), &reading(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])).unwrap();
        assert_eq!(result.text(), "懶人包");
        assert_eq!(result.words.len(), 1);
        assert!(result.has_word_of_len(2));
        assert_eq!(result.words[0].source, WordSource::Builtin);
    }

    #[test]
    fn falls_back_to_single_characters() {
        let result = convert(&small(), &UserPhrases::new(), &reading(&["ㄇㄠ", "ㄕㄚ"])).unwrap();
        assert_eq!(result.text(), "貓沙");
        assert!(!result.has_word_of_len(2));
    }

    #[test]
    fn a_manual_phrase_is_always_adopted_when_the_reading_matches() {
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&reading(&["ㄇㄠ", "ㄕㄚ"]), "貓砂"));
        let result = convert(&small(), &user, &reading(&["ㄇㄠ", "ㄕㄚ", "ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])).unwrap();
        assert_eq!(result.text(), "貓砂懶人包");
        assert_eq!(result.words[0].source, WordSource::Manual);
        assert_eq!(result.words[1].source, WordSource::Builtin);
    }

    #[test]
    fn a_manual_phrase_wins_even_against_a_strong_overlapping_word() {
        // 人包 是手動造詞時，就算 懶人包 是高分的內建詞，也要採用 懶 + 人包。
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&reading(&["ㄖㄣˊ", "ㄅㄠ"]), "人包"));
        let result = convert(&small(), &user, &reading(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])).unwrap();
        assert_eq!(result.text(), "懶人包");
        assert_eq!(result.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["懶", "人包"]);
    }

    #[test]
    fn a_longer_manual_phrase_beats_two_shorter_ones() {
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&reading(&["ㄇㄠ", "ㄕㄚ"]), "貓砂"));
        assert!(user.add_manual(&reading(&["ㄌㄢˇ", "ㄖㄣˊ"]), "覽仁"));
        assert!(user.add_manual(&reading(&["ㄇㄠ", "ㄕㄚ", "ㄌㄢˇ", "ㄖㄣˊ"]), "貓砂懶人"));
        let result = convert(&small(), &user, &reading(&["ㄇㄠ", "ㄕㄚ", "ㄌㄢˇ", "ㄖㄣˊ"])).unwrap();
        assert_eq!(result.words.len(), 1);
        assert_eq!(result.text(), "貓砂懶人");
    }

    #[test]
    fn among_manual_phrases_with_one_reading_the_more_common_characters_win() {
        // 小詞庫的單字分數：貓 -3000、沙 -2000、砂 -4500。
        // 貓沙 = -5000，貓砂 = -7500，所以不論加入的順序，都選 貓沙。
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);
        for order in [["貓砂", "貓沙"], ["貓沙", "貓砂"]] {
            let mut user = UserPhrases::new();
            for phrase in order {
                assert!(user.add_manual(&key, phrase));
            }
            let result = convert(&small(), &user, &key).unwrap();
            assert_eq!(result.text(), "貓沙", "{order:?}");
            assert_eq!(result.words[0].source, WordSource::Manual);
        }
    }

    #[test]
    fn a_manual_phrase_with_characters_the_dictionary_lacks_ranks_last() {
        // 「猫紗」的兩個字在小詞庫裡都沒有，排在 貓砂 後面。
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&key, "猫紗"));
        assert!(user.add_manual(&key, "貓砂"));
        assert_eq!(convert(&small(), &user, &key).unwrap().text(), "貓砂");
    }

    #[test]
    fn manual_phrases_that_tie_keep_the_order_they_were_added() {
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&key, "猫紗"));
        assert!(user.add_manual(&key, "猫莎"));
        assert_eq!(convert(&small(), &user, &key).unwrap().text(), "猫紗");
    }

    #[test]
    fn a_learned_phrase_gets_a_bonus_but_is_not_forced() {
        let key = reading(&["ㄇㄠ", "ㄕㄚ"]);

        // 詞庫沒有的學習詞：預設分數是二字詞中位數 -5300，加分後 -3300，贏過 貓 + 沙 的 -5000。
        let mut user = UserPhrases::new();
        assert!(user.add_learned(&key, "貓砂"));
        let result = convert(&small(), &user, &key).unwrap();
        assert_eq!(result.text(), "貓砂");
        assert_eq!(result.words[0].source, WordSource::Learned);

        // 但是詞庫裡有更高分的同音詞時，學習詞不會硬蓋過去。
        // 多放兩個低分的二字詞，讓二字詞的中位數（學習詞的預設分數）是 -6000，加分後 -4000。
        let strong = Dictionary::from_bytes(build_blob(vec![
            entry(&["ㄇㄠ"], "貓", -3000),
            entry(&["ㄕㄚ"], "沙", -2000),
            entry(&["ㄇㄠ", "ㄕㄚ"], "貓沙", -1000),
            entry(&["ㄕㄚ", "ㄇㄠ"], "沙貓", -6000),
            entry(&["ㄕㄚ", "ㄕㄚ"], "沙沙", -6000),
        ]))
        .unwrap();
        let result = convert(&strong, &user, &key).unwrap();
        assert_eq!(result.text(), "貓沙");
        assert_eq!(result.words[0].source, WordSource::Builtin);
    }

    #[test]
    fn a_learned_phrase_already_in_the_dictionary_starts_from_its_own_score() {
        // 人包 在詞庫是 -7000，學習後是 -5000；懶 + 人包 = -8000，仍然輸給 懶人包 的 -5800。
        let mut user = UserPhrases::new();
        assert!(user.add_learned(&reading(&["ㄖㄣˊ", "ㄅㄠ"]), "人包"));
        let result = convert(&small(), &user, &reading(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])).unwrap();
        assert_eq!(result.words.len(), 1);
        assert_eq!(result.text(), "懶人包");
    }

    #[test]
    fn user_phrases_longer_than_the_builtin_limit_are_found() {
        let key = reading(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ", "ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ", "ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]);
        let mut user = UserPhrases::new();
        assert!(user.add_manual(&key, "懶人包懶人包懶人包"));
        let result = convert(&small(), &user, &key).unwrap();
        assert_eq!(result.words.len(), 1);
        assert_eq!(result.words[0].len, 9);
    }

    #[test]
    fn a_syllable_without_any_character_gives_no_result() {
        let unknown = reading(&["ㄌㄢˇ", "ㄇㄚ"]);
        assert_eq!(convert(&small(), &UserPhrases::new(), &unknown), None);
    }
}
