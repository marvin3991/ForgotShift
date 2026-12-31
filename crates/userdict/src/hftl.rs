//! `TCHFTL.DAT`：微軟注音自動學習的詞。
//!
//! 版面（數值皆為小端序）：
//!
//! - 檔頭 64 位元組，位移 4 到 7 是 `LTeM` 或 `STeM`。`0x08` 檔案大小、`0x0C` 筆數、
//!   `0x10` 每筆大小（68）、`0x14` 資料起點，都是 u32。
//! - 每筆 68 位元組：開頭 20 位元組是以 0 結尾的 UTF-16LE 詞，`0x14` 是 u32 字數，
//!   `0x18` 起是最多 9 個 u32 注音碼，沒用到的填 0。
//! - 記錄區後面有預留的空位和輸入法自己用的索引，這裡不讀。
//!
//! 2026-12-27 用一份實際的檔案核對過：檔頭記載的每一筆，文字長度、`0x14` 的字數和注音碼的個數都相同。
//! 記錄最後 8 個位元組（`0x3C` 再一次字數、`0x40` 一個用途沒有查明的 u32）這裡不使用。

use crate::reader::{u16_at, u32_at, usize_at};
use crate::report::{Collector, FormatError, Import};
use crate::screen;

/// 檔頭的長度。
pub const HEADER_LEN: usize = 64;
pub const MAGIC_OFFSET: usize = 4;
/// 自動學習詞的識別碼。
pub const MAGIC_LEARNED: &[u8; 4] = b"LTeM";
/// 另一個識別碼，版面相同。
pub const MAGIC_ALTERNATE: &[u8; 4] = b"STeM";
/// 檔頭記載的檔案大小（u32）。
pub const FILE_SIZE_OFFSET: usize = 0x08;
pub const COUNT_OFFSET: usize = 0x0C;
pub const RECORD_SIZE_OFFSET: usize = 0x10;
pub const DATA_START_OFFSET: usize = 0x14;

/// 每筆記錄的大小。檔頭記載其他數值時，視為不認得的格式。
pub const RECORD_SIZE: usize = 68;
/// 記錄開頭留給文字的 UTF-16 字元單位數（20 位元組）。
pub const TEXT_UNITS: usize = 10;
pub const CHAR_COUNT_OFFSET: usize = 0x14;
pub const CODES_OFFSET: usize = 0x18;
/// 一筆記錄最多放幾個注音碼（`0x18` 到 `0x3C`）。
pub const MAX_CODES: usize = 9;

const CHAR_SIZE: usize = 2;
const CODE_SIZE: usize = 4;

/// 解析整個檔案的內容。檔頭不合格式時回傳錯誤，一筆都不收。
pub fn parse(bytes: &[u8]) -> Result<Import, FormatError> {
    if bytes.len() < HEADER_LEN {
        return Err(FormatError::TooSmall);
    }
    let magic = bytes.get(MAGIC_OFFSET..MAGIC_OFFSET + MAGIC_LEARNED.len()).ok_or(FormatError::TooSmall)?;
    if magic != MAGIC_LEARNED && magic != MAGIC_ALTERNATE {
        return Err(FormatError::BadMagic);
    }
    let declared_size = u32_at(bytes, FILE_SIZE_OFFSET).ok_or(FormatError::BadHeader)?;
    let count = usize_at(bytes, COUNT_OFFSET).ok_or(FormatError::BadHeader)?;
    let record_size = u32_at(bytes, RECORD_SIZE_OFFSET).ok_or(FormatError::BadHeader)?;

    // 和 `TCEUDP.UPT` 一樣核對檔案大小：斷在記錄區之後的檔案，記錄都讀得到，但它不完整，要讓使用者知道。
    if u64::from(declared_size) != bytes.len() as u64 {
        return Err(FormatError::SizeMismatch { declared: u64::from(declared_size), actual: bytes.len() as u64 });
    }
    let data_start = usize_at(bytes, DATA_START_OFFSET).ok_or(FormatError::BadHeader)?;

    if usize::try_from(record_size) != Ok(RECORD_SIZE) {
        return Err(FormatError::UnknownRecordSize(record_size));
    }
    let data_end = count.checked_mul(RECORD_SIZE).and_then(|size| size.checked_add(data_start));
    let data_end =
        data_end.filter(|&end| data_start >= HEADER_LEN && end <= bytes.len()).ok_or(FormatError::BadHeader)?;

    let mut collector = Collector::default();
    for record in bytes[data_start..data_end].as_chunks::<RECORD_SIZE>().0 {
        let (units, codes) = split_record(record);
        collector.push(screen::from_binary(&units, &codes));
    }
    Ok(collector.finish())
}

/// 把一筆記錄拆成文字的字元單位和注音碼。文字讀到 0 為止，注音碼也讀到 0 為止。
fn split_record(record: &[u8]) -> (Vec<u16>, Vec<u32>) {
    let units = (0..TEXT_UNITS).map_while(|i| u16_at(record, i * CHAR_SIZE).filter(|&unit| unit != 0)).collect();
    let codes =
        (0..MAX_CODES).map_while(|i| u32_at(record, CODES_OFFSET + i * CODE_SIZE).filter(|&code| code != 0)).collect();
    (units, codes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Record, hftl_file};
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
    fn reads_phrases_in_file_order() {
        let import = parse(&hftl_file(&sample())).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥", "懶人包"]);
        assert_eq!(import.records, 3);
        assert_eq!(import.skipped.total(), 0);
        let reading: Vec<String> = import.phrases[1].reading.iter().map(ToString::to_string).collect();
        assert_eq!(reading, ["ㄖㄡˋ", "ㄋㄧˊ"]);
    }

    #[test]
    fn reads_only_as_many_records_as_the_header_says() {
        // 檔頭說 2 筆，第 3 筆雖然存在也不讀。
        let mut bytes = hftl_file(&sample());
        set_u32(&mut bytes, COUNT_OFFSET, 2);
        let import = parse(&bytes).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥"]);
        assert_eq!(import.records, 2);
    }

    #[test]
    fn accepts_the_alternate_magic() {
        let mut bytes = hftl_file(&sample());
        bytes[MAGIC_OFFSET..MAGIC_OFFSET + 4].copy_from_slice(MAGIC_ALTERNATE);
        assert_eq!(parse(&bytes).unwrap().phrases.len(), 3);
    }

    #[test]
    fn a_nine_character_phrase_fills_the_record() {
        let nine = "一".repeat(9);
        let import = parse(&hftl_file(&[Record::new(&nine, &["ㄧ"; 9])])).unwrap();
        assert_eq!(texts(&import), [nine.as_str()]);
    }

    #[test]
    fn skips_records_that_do_not_qualify_and_says_why() {
        let mut records = sample();
        // 輸入法學到的注音符號序列：文字是聲調記號，注音碼只有聲調。
        records.push(Record::raw(&[0x02CA, 0x02C7], &[0x0008, 0x000C]));
        records.push(Record::new("刀", &["ㄖㄡˋ"]));
        // 文字佔滿 10 個單位、沒有結尾的 0。
        records.push(Record::raw(&[0x4E00; 10], &[0x0224; 9]));
        // 讀音比字多。
        records.push(Record::raw(&[0x8C93, 0x7802], &[0x18E4, 0x8824, 0x8824]));
        // 讀音比字少。
        records.push(Record::raw(&[0x8C93, 0x7802], &[0x18E4]));
        records.push(Record::raw(&[], &[]));
        records.push(Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"]));

        let import = parse(&hftl_file(&records)).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥", "懶人包"]);
        assert_eq!(import.records, 10);
        assert_eq!(
            import.skipped.iter().collect::<Vec<_>>(),
            [
                (SkipReason::TooShort, 2),
                (SkipReason::TooLong, 1),
                (SkipReason::NotChinese, 1),
                (SkipReason::LengthMismatch, 2),
                (SkipReason::Duplicate, 1),
            ]
        );
    }

    #[test]
    fn an_empty_file_with_a_valid_header_has_no_phrases() {
        assert_eq!(parse(&hftl_file(&[])).unwrap(), Import::default());
    }

    #[test]
    fn rejects_files_that_are_not_learned_phrase_files() {
        assert_eq!(parse(&[]), Err(FormatError::TooSmall));
        assert_eq!(parse(&[0u8; HEADER_LEN - 1]), Err(FormatError::TooSmall));
        assert_eq!(parse(&[0u8; HEADER_LEN]), Err(FormatError::BadMagic));
        // 手動造詞檔不是這個格式。
        let upt = crate::fixture::upt_file(&sample());
        assert_eq!(parse(&upt), Err(FormatError::BadMagic));
    }

    #[test]
    fn rejects_an_unknown_record_size() {
        let mut bytes = hftl_file(&sample());
        set_u32(&mut bytes, RECORD_SIZE_OFFSET, 72);
        assert_eq!(parse(&bytes), Err(FormatError::UnknownRecordSize(72)));
        set_u32(&mut bytes, RECORD_SIZE_OFFSET, 0);
        assert_eq!(parse(&bytes), Err(FormatError::UnknownRecordSize(0)));
    }

    #[test]
    fn rejects_counts_and_offsets_outside_the_file() {
        let good = hftl_file(&sample());

        // 筆數多到超出檔案。樣本檔在 3 筆之後有 2 筆空位，所以 5 筆還在範圍內，6 筆就超出。
        let mut bytes = good.clone();
        set_u32(&mut bytes, COUNT_OFFSET, 5);
        assert_eq!(parse(&bytes).unwrap().records, 5);
        set_u32(&mut bytes, COUNT_OFFSET, 6);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));
        set_u32(&mut bytes, COUNT_OFFSET, u32::MAX);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));

        let mut bytes = good.clone();
        set_u32(&mut bytes, DATA_START_OFFSET, 0);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));
        set_u32(&mut bytes, DATA_START_OFFSET, u32::MAX);
        assert_eq!(parse(&bytes), Err(FormatError::BadHeader));
    }

    #[test]
    fn a_truncated_file_is_rejected_rather_than_partly_read() {
        let bytes = hftl_file(&sample());
        let full = bytes.len() as u64;
        // 斷在記錄區之後（後面的空位與索引不見了）：記錄都讀得到，但檔案不完整，要讓使用者知道。
        let last_record_end = HEADER_LEN + 3 * RECORD_SIZE;
        assert_eq!(
            parse(&bytes[..last_record_end]),
            Err(FormatError::SizeMismatch { declared: full, actual: last_record_end as u64 })
        );
        assert_eq!(
            parse(&bytes[..last_record_end - 1]),
            Err(FormatError::SizeMismatch { declared: full, actual: last_record_end as u64 - 1 })
        );
    }

    #[test]
    fn never_panics_on_corrupted_input() {
        let good = hftl_file(&sample());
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
