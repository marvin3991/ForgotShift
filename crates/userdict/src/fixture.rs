//! 產生人造的造詞檔，供測試使用。
//!
//! 版面和實際的檔案相同，但內容都是呼叫端給的假資料。
//! 真實的造詞檔含有使用者的個人資料，不能放進 repo。

use crate::{hftl, upt};

const U32_SIZE: usize = 4;

/// 人造的一筆記錄：詞的 UTF-16 字元單位，加上注音碼。兩者的數量可以故意不同，用來測試例外。
#[derive(Clone, Debug)]
pub struct Record {
    pub units: Vec<u16>,
    pub codes: Vec<u32>,
}

impl Record {
    /// 由文字和注音組成，例如 `Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])`。
    ///
    /// # Panics
    ///
    /// 注音不合法時 panic。這是測試用的工具，寫錯要立刻看到。
    pub fn new(text: &str, reading: &[&str]) -> Record {
        let codes = reading
            .iter()
            .map(|part| {
                let syllable = forgotshift_engine::Syllable::parse_zhuyin(part)
                    .unwrap_or_else(|| panic!("fixture reading {part:?} is not valid zhuyin"));
                u32::from(syllable.code())
            })
            .collect();
        Record { units: text.encode_utf16().collect(), codes }
    }

    /// 直接指定字元單位和注音碼。
    pub fn raw(units: &[u16], codes: &[u32]) -> Record {
        Record { units: units.to_vec(), codes: codes.to_vec() }
    }
}

fn put_u32(bytes: &mut [u8], offset: usize, value: usize) {
    let value = u32::try_from(value).expect("fixture value fits in u32");
    bytes[offset..offset + U32_SIZE].copy_from_slice(&value.to_le_bytes());
}

/// 一筆 `TCEUDP.UPT` 記錄：u16 記錄長度、N 個 u32 注音碼、u32 的 0、文字、u32 的 0，再補齊到 4 的倍數。
pub fn upt_record(record: &Record) -> Vec<u8> {
    let mut body = Vec::new();
    for code in &record.codes {
        body.extend_from_slice(&code.to_le_bytes());
    }
    body.extend_from_slice(&0u32.to_le_bytes());
    for unit in &record.units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    body.extend_from_slice(&0u32.to_le_bytes());

    let mut len = upt::RECORD_LEN_SIZE + body.len();
    len = len.next_multiple_of(upt::RECORD_ALIGNMENT);
    let mut bytes = Vec::with_capacity(len);
    bytes.extend_from_slice(&u16::try_from(len).expect("fixture record fits in u16").to_le_bytes());
    bytes.extend_from_slice(&body);
    bytes.resize(len, 0);
    bytes
}

/// 一個完整的 `TCEUDP.UPT`。資料區後面加上一段不是 0 的內容，模擬實際檔案裡的索引區。
pub fn upt_file(records: &[Record]) -> Vec<u8> {
    let mut bytes = vec![0u8; upt::HEADER_LEN];
    bytes[..upt::MAGIC.len()].copy_from_slice(upt::MAGIC);
    for record in records {
        bytes.extend_from_slice(&upt_record(record));
    }
    let data_end = bytes.len();
    bytes.extend_from_slice(&[0x00, 0x30, 0xCA, 0x02, 0xFF, 0xFF, 0xFF, 0xFF]);

    let file_len = bytes.len();
    put_u32(&mut bytes, upt::DATA_START_OFFSET, upt::HEADER_LEN);
    put_u32(&mut bytes, upt::DATA_END_OFFSET, data_end);
    put_u32(&mut bytes, upt::FILE_SIZE_OFFSET, file_len);
    put_u32(&mut bytes, upt::COUNT_OFFSET, records.len());
    bytes
}

/// 一筆 `TCHFTL.DAT` 記錄，固定 68 位元組。字元單位超過 10 個或注音碼超過 9 個的部分會被截掉。
pub fn hftl_record(record: &Record) -> Vec<u8> {
    let mut bytes = vec![0u8; hftl::RECORD_SIZE];
    for (i, unit) in record.units.iter().take(hftl::TEXT_UNITS).enumerate() {
        bytes[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    put_u32(&mut bytes, hftl::CHAR_COUNT_OFFSET, record.units.len().min(hftl::TEXT_UNITS));
    for (i, code) in record.codes.iter().take(hftl::MAX_CODES).enumerate() {
        let offset = hftl::CODES_OFFSET + i * U32_SIZE;
        bytes[offset..offset + U32_SIZE].copy_from_slice(&code.to_le_bytes());
    }
    bytes
}

/// 一個完整的 `TCHFTL.DAT`。記錄後面加上幾筆全是 0 的空位，模擬實際檔案預留的空間。
pub fn hftl_file(records: &[Record]) -> Vec<u8> {
    const SPARE_RECORDS: usize = 2;

    let mut bytes = vec![0u8; hftl::HEADER_LEN];
    bytes[hftl::MAGIC_OFFSET..hftl::MAGIC_OFFSET + hftl::MAGIC_LEARNED.len()].copy_from_slice(hftl::MAGIC_LEARNED);
    for record in records {
        bytes.extend_from_slice(&hftl_record(record));
    }
    bytes.resize(bytes.len() + SPARE_RECORDS * hftl::RECORD_SIZE, 0);

    let file_len = bytes.len();
    put_u32(&mut bytes, hftl::FILE_SIZE_OFFSET, file_len);
    put_u32(&mut bytes, hftl::COUNT_OFFSET, records.len());
    put_u32(&mut bytes, hftl::RECORD_SIZE_OFFSET, hftl::RECORD_SIZE);
    put_u32(&mut bytes, hftl::DATA_START_OFFSET, hftl::HEADER_LEN);
    bytes
}

/// 造詞工具匯出的一行：詞、兩個空白，接著每個音節固定四格（聲母、介音、韻母、聲調），
/// 沒有的部分用全形空白補，一聲寫成 `ˉ`，音節之間隔一個空白。
pub fn export_line(text: &str, reading: &[&str]) -> String {
    use forgotshift_engine::Syllable;
    use forgotshift_engine::syllable::{FINALS, INITIALS, MEDIALS};

    const PADDING: char = '\u{3000}';
    const FIRST_TONE_MARK: char = 'ˉ';

    let pick = |table: &[char], number: u8| {
        usize::from(number).checked_sub(1).and_then(|i| table.get(i)).copied().unwrap_or(PADDING)
    };
    let cells: Vec<String> = reading
        .iter()
        .map(|part| {
            let syllable =
                Syllable::parse_zhuyin(part).unwrap_or_else(|| panic!("fixture reading {part:?} is not valid zhuyin"));
            [
                pick(&INITIALS, syllable.initial()),
                pick(&MEDIALS, syllable.medial()),
                pick(&FINALS, syllable.final_part()),
                syllable.tone().mark().unwrap_or(FIRST_TONE_MARK),
            ]
            .iter()
            .collect()
        })
        .collect();
    format!("{text}  {}", cells.join(" "))
}

/// 把文字編成帶 BOM 的 UTF-16LE，換行用 CRLF，和造詞工具匯出的檔案相同。
pub fn utf16le_with_bom(lines: &[String]) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for line in lines {
        for unit in line.encode_utf16().chain("\r\n".encode_utf16()) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes
}
