//! `TCEUDP.UPT`：微軟注音的使用者手動造詞。
//!
//! 版面（數值皆為小端序）：
//!
//! - 檔頭 128 位元組，開頭是 `USERDEFP`。`0x10` 資料起點、`0x14` 資料終點、`0x18` 檔案大小、
//!   `0x1C` 筆數，都是 u32。
//! - 資料區是一筆接一筆的記錄：u16 記錄長度（含這兩個位元組）、N 個 u32 注音碼、一個 u32 的 0、
//!   文字的 UTF-16LE 字元單位，其餘補 0 到記錄長度。N 是字數；文字讀到 0 為止。
//! - 資料終點之後是輸入法自己用的索引，這裡不讀。
//!
//! 2026-12-27 用一份實際的檔案核對過：從資料起點依記錄長度走到資料終點，剛好走完，
//! 筆數和檔頭記載相同；記錄長度都是 4 的倍數（2 字 24、3 字 28、4 字 36、5 字 40 位元組）。

use crate::reader::{u16_at, u32_at, usize_at};
use crate::report::{Collector, FormatError, Import};
use crate::screen;

/// 檔案開頭的識別碼。
pub const MAGIC: &[u8; 8] = b"USERDEFP";
/// 檔頭的長度。
pub const HEADER_LEN: usize = 128;
pub const DATA_START_OFFSET: usize = 0x10;
pub const DATA_END_OFFSET: usize = 0x14;
pub const FILE_SIZE_OFFSET: usize = 0x18;
pub const COUNT_OFFSET: usize = 0x1C;

/// 記錄開頭的長度欄位佔幾個位元組。
pub const RECORD_LEN_SIZE: usize = 2;
/// 實際檔案的記錄長度都是這個數字的倍數。只有產生測試檔時用到，讀取時不依賴它。
pub const RECORD_ALIGNMENT: usize = 4;
const CODE_SIZE: usize = 4;
/// 注音碼和文字之間的 u32 的 0。
const GAP_SIZE: usize = 4;
const CHAR_SIZE: usize = 2;
/// 一筆記錄至少要放得下長度欄位和注音碼後面的 0。
const MIN_RECORD_LEN: usize = RECORD_LEN_SIZE + GAP_SIZE;

/// 解析整個檔案的內容。
///
/// 檔頭或任何一筆記錄不合格式時回傳錯誤，一筆都不收：
/// 手動造詞在選字時優先度最高，寧可整份不用，也不要把讀錯位置的內容當成詞。
pub fn parse(bytes: &[u8]) -> Result<Import, FormatError> {
    if bytes.len() < HEADER_LEN {
        return Err(FormatError::TooSmall);
    }
    if !bytes.starts_with(MAGIC) {
        return Err(FormatError::BadMagic);
    }
    let data_start = usize_at(bytes, DATA_START_OFFSET).ok_or(FormatError::BadHeader)?;
    let data_end = usize_at(bytes, DATA_END_OFFSET).ok_or(FormatError::BadHeader)?;
    let declared_size = u32_at(bytes, FILE_SIZE_OFFSET).ok_or(FormatError::BadHeader)?;
    let declared_count = usize_at(bytes, COUNT_OFFSET).ok_or(FormatError::BadHeader)?;

    if u64::from(declared_size) != bytes.len() as u64 {
        return Err(FormatError::SizeMismatch { declared: u64::from(declared_size), actual: bytes.len() as u64 });
    }
    if data_start < HEADER_LEN || data_end < data_start || data_end > bytes.len() {
        return Err(FormatError::BadHeader);
    }

    let mut collector = Collector::default();
    let mut offset = data_start;
    while offset < data_end {
        let bad_record = FormatError::BadRecord { offset };
        let len = usize::from(u16_at(bytes, offset).ok_or(bad_record.clone())?);
        let end = offset
            .checked_add(len)
            .filter(|&end| len >= MIN_RECORD_LEN && end <= data_end)
            .ok_or(bad_record.clone())?;
        let (units, codes) = split_record(&bytes[offset..end]).ok_or(bad_record)?;
        collector.push(screen::from_binary(&units, &codes));
        offset = end;
    }

    if collector.records() != declared_count {
        return Err(FormatError::CountMismatch { declared: declared_count, found: collector.records() });
    }
    Ok(collector.finish())
}

/// 把一筆記錄拆成文字的字元單位和注音碼。記錄放不下它自己宣稱的內容時回傳 `None`。
fn split_record(record: &[u8]) -> Option<(Vec<u16>, Vec<u32>)> {
    let mut codes = Vec::new();
    let mut position = RECORD_LEN_SIZE;
    loop {
        // 注音碼以一個 0 結尾。讀到記錄結束還沒遇到 0，這筆記錄就不合格式。
        let code = u32_at(record, position)?;
        position += CODE_SIZE;
        if code == 0 {
            break;
        }
        codes.push(code);
    }
    // 文字讀到結尾的 0 為止，不用注音碼的個數推算：擴充區的字佔兩個單位；
    // 文字比讀音長的記錄也要整段讀出來，後面才分辨得出字數不符。
    let mut units = Vec::with_capacity(codes.len());
    loop {
        match u16_at(record, position) {
            Some(0) => break,
            Some(unit) => units.push(unit),
            // 記錄結束了還沒遇到 0。文字比讀音短的話，這筆記錄放不下它自己宣稱的內容。
            None if units.len() < codes.len() => return None,
            None => break,
        }
        position += CHAR_SIZE;
    }
    Some((units, codes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Record, upt_file, upt_record};
    use crate::report::SkipReason;

    fn sample() -> Vec<Record> {
        vec![
            Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"]),
            Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"]),
            Record::new("懶人包", &["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]),
        ]
    }

    fn texts(import: &Import) -> Vec<&str> {
        import.phrases.iter().map(|p| p.text.as_str()).collect()
    }

    fn set_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn text_longer_than_its_reading_is_skipped_not_cut_short() {
        // 兩個注音碼、三個字。讀音數和字數不同就略過，不能截成「貓砂」收進來。
        let mut odd = Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"]);
        odd.units = "貓砂盆".encode_utf16().collect();
        let import = parse(&upt_file(&[odd, Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])])).unwrap();
        assert_eq!(texts(&import), ["肉泥"]);
        assert_eq!(import.records, 2);
        assert_eq!(import.skipped.total(), 1);
    }

    #[test]
    fn a_character_outside_the_basic_plane_is_read_whole() {
        // 擴充區的字在 UTF-16 佔兩個單位，但只算一個字、配一個讀音。
        let rare = Record::new("𠀀盒", &["ㄇㄠ", "ㄕㄚ"]);
        assert_eq!(rare.units.len(), 3);
        let import = parse(&upt_file(&[rare])).unwrap();
        assert_eq!(texts(&import), ["𠀀盒"]);
        assert_eq!(import.skipped.total(), 0);
    }

    #[test]
    fn fixture_records_have_the_lengths_seen_in_a_real_file() {
        let lengths: Vec<usize> = [2usize, 3, 4, 5]
            .iter()
            .map(|&n| upt_record(&Record::new(&"一".repeat(n), &vec!["ㄧ"; n])).len())
            .collect();
        assert_eq!(lengths, [24, 28, 36, 40]);
    }

    #[test]
    fn reads_phrases_in_file_order() {
        let import = parse(&upt_file(&sample())).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥", "懶人包"]);
        assert_eq!(import.records, 3);
        assert_eq!(import.skipped.total(), 0);
        let reading: Vec<String> = import.phrases[2].reading.iter().map(ToString::to_string).collect();
        assert_eq!(reading, ["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]);
    }

    #[test]
    fn an_empty_data_area_is_a_valid_file_with_no_phrases() {
        let import = parse(&upt_file(&[])).unwrap();
        assert_eq!(import, Import::default());
    }

    #[test]
    fn skips_records_that_do_not_qualify_and_says_why() {
        let mut records = sample();
        records.push(Record::new("刀", &["ㄖㄡˋ"]));
        records.push(Record::new(&"一".repeat(10), &["ㄧ"; 10]));
        records.push(Record::raw(&[0x0041, 0x0042], &[0x18E4, 0x8824]));
        records.push(Record::raw(&[0x8C93, 0x7802], &[0x18E4, 0x0001_8824]));
        records.push(Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"]));

        let import = parse(&upt_file(&records)).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥", "懶人包"]);
        assert_eq!(import.records, 8);
        assert_eq!(
            import.skipped.iter().collect::<Vec<_>>(),
            [
                (SkipReason::TooShort, 1),
                (SkipReason::TooLong, 1),
                (SkipReason::NotChinese, 1),
                (SkipReason::BadReading, 1),
                (SkipReason::Duplicate, 1),
            ]
        );
    }

    #[test]
    fn ignores_whatever_follows_the_data_area() {
        let mut bytes = upt_file(&sample());
        bytes.extend_from_slice(&[0xAB; 4096]);
        let len = u32::try_from(bytes.len()).unwrap();
        set_u32(&mut bytes, FILE_SIZE_OFFSET, len);
        assert_eq!(texts(&parse(&bytes).unwrap()), ["貓砂", "肉泥", "懶人包"]);
    }

    #[test]
    fn rejects_files_that_are_not_user_phrase_files() {
        assert_eq!(parse(&[]), Err(FormatError::TooSmall));
        assert_eq!(parse(&[0u8; HEADER_LEN - 1]), Err(FormatError::TooSmall));
        assert_eq!(parse(&[0u8; HEADER_LEN]), Err(FormatError::BadMagic));
        let mut bytes = upt_file(&sample());
        bytes[0] = b'X';
        assert_eq!(parse(&bytes), Err(FormatError::BadMagic));
    }

    #[test]
    fn rejects_a_truncated_or_padded_file() {
        let bytes = upt_file(&sample());
        let declared = bytes.len() as u64;
        assert_eq!(parse(&bytes[..bytes.len() - 1]), Err(FormatError::SizeMismatch { declared, actual: declared - 1 }));
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(parse(&longer), Err(FormatError::SizeMismatch { declared, actual: declared + 1 }));
    }

    #[test]
    fn rejects_header_offsets_outside_the_file() {
        let good = upt_file(&sample());
        let len = u32::try_from(good.len()).unwrap();

        let mut bytes = good.clone();
        set_u32(&mut bytes, DATA_END_OFFSET, len + 1);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));

        let mut bytes = good.clone();
        set_u32(&mut bytes, DATA_END_OFFSET, u32::MAX);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));

        let mut bytes = good.clone();
        set_u32(&mut bytes, DATA_START_OFFSET, 0);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));

        let mut bytes = good.clone();
        set_u32(&mut bytes, DATA_START_OFFSET, len);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));
    }

    #[test]
    fn rejects_a_count_that_differs_from_the_records_found() {
        let mut bytes = upt_file(&sample());
        set_u32(&mut bytes, COUNT_OFFSET, 4);
        assert_eq!(parse(&bytes), Err(FormatError::CountMismatch { declared: 4, found: 3 }));
        set_u32(&mut bytes, COUNT_OFFSET, 0);
        assert_eq!(parse(&bytes), Err(FormatError::CountMismatch { declared: 0, found: 3 }));
    }

    #[test]
    fn rejects_record_lengths_that_leave_the_data_area() {
        let good = upt_file(&sample());
        let second = HEADER_LEN + 24;

        // 長度是 0：不能原地打轉。
        let mut bytes = good.clone();
        bytes[second..second + 2].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(parse(&bytes), Err(FormatError::BadRecord { offset: second }));

        // 長度小到放不下任何內容。
        let mut bytes = good.clone();
        bytes[second..second + 2].copy_from_slice(&4u16.to_le_bytes());
        assert_eq!(parse(&bytes), Err(FormatError::BadRecord { offset: second }));

        // 長度超出資料終點。
        let mut bytes = good.clone();
        bytes[second..second + 2].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(parse(&bytes), Err(FormatError::BadRecord { offset: second }));

        // 長度讓下一筆從記錄中間開始：後面一定對不上。
        let mut bytes = good.clone();
        bytes[second..second + 2].copy_from_slice(&22u16.to_le_bytes());
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn rejects_a_record_whose_codes_never_end() {
        // 記錄裡全是注音碼，沒有結尾的 0。
        let mut record = Vec::new();
        record.extend_from_slice(&14u16.to_le_bytes());
        for _ in 0..3 {
            record.extend_from_slice(&0x18E4u32.to_le_bytes());
        }
        assert_eq!(split_record(&record), None);
    }

    #[test]
    fn rejects_a_record_too_short_for_its_text() {
        // 兩個注音碼、結尾的 0，但只放得下一個字。
        let mut record = Vec::new();
        record.extend_from_slice(&16u16.to_le_bytes());
        record.extend_from_slice(&0x18E4u32.to_le_bytes());
        record.extend_from_slice(&0x8824u32.to_le_bytes());
        record.extend_from_slice(&0u32.to_le_bytes());
        record.extend_from_slice(&0x8C93u16.to_le_bytes());
        assert_eq!(record.len(), 16);
        assert_eq!(split_record(&record), None);
    }

    #[test]
    fn a_record_without_codes_is_counted_and_skipped() {
        let import = parse(&upt_file(&[Record::raw(&[], &[]), Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])])).unwrap();
        assert_eq!(texts(&import), ["貓砂"]);
        assert_eq!(import.records, 2);
        assert_eq!(import.skipped.get(SkipReason::TooShort), 1);
    }

    #[test]
    fn never_panics_on_corrupted_input() {
        // 把樣本檔的每一個位元組輪流改成幾種值，再試各種截斷長度。結果可以是錯誤，但不能 panic。
        let good = upt_file(&sample());
        for position in 0..good.len() {
            for value in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                let mut bytes = good.clone();
                bytes[position] = value;
                let _ = parse(&bytes);
            }
        }
        for len in 0..good.len() {
            let _ = parse(&good[..len]);
        }
    }
}
