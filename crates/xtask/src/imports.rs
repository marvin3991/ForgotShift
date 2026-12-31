//! 檢查 exe 引用了哪些系統程式庫（發行前的檢查）。
//!
//! 直接讀 exe 檔案的引用表，不需要另外安裝工具。只支援 64 位元的 exe，本專案只發行這一種。

use std::collections::BTreeSet;
use std::path::Path;

/// 不能出現的程式庫：有任何一個就代表程式帶了連網功能。
pub const FORBIDDEN: &[&str] = &["winhttp.dll", "wininet.dll", "urlmon.dll"];
/// 出現時要查明來源並記錄原因的程式庫。
pub const SUSPICIOUS: &[&str] = &["ws2_32.dll"];

// 以下位移都出自 Microsoft 的 PE 格式文件：
// <https://learn.microsoft.com/windows/win32/debug/pe-format>
/// DOS 標頭裡「PE 標頭位置」這個欄位的位移。
const E_LFANEW: usize = 0x3C;
const PE_SIGNATURE: &[u8] = b"PE\0\0";
/// COFF 標頭（接在 PE 簽章後面）的大小，以及其中兩個欄位的位移。
const COFF_SIZE: usize = 20;
const COFF_SECTION_COUNT: usize = 2;
const COFF_OPTIONAL_SIZE: usize = 16;
/// 64 位元（PE32+）的可選標頭代碼，以及資料目錄在可選標頭裡的位移。
const PE32_PLUS_MAGIC: u16 = 0x20B;
const DATA_DIRECTORIES: usize = 112;
const DIRECTORY_ENTRY_SIZE: usize = 8;
/// 資料目錄裡的引用表與延遲載入引用表。
const DIRECTORY_IMPORT: usize = 1;
const DIRECTORY_DELAY_IMPORT: usize = 13;
/// 區段表每一筆的大小與欄位位移。
const SECTION_SIZE: usize = 40;
const SECTION_VIRTUAL_SIZE: usize = 8;
const SECTION_VIRTUAL_ADDRESS: usize = 12;
const SECTION_RAW_SIZE: usize = 16;
const SECTION_RAW_POINTER: usize = 20;
/// 引用表每一筆的大小，以及程式庫名稱欄位的位移。
const IMPORT_SIZE: usize = 20;
const IMPORT_NAME: usize = 12;
const DELAY_IMPORT_SIZE: usize = 32;
const DELAY_IMPORT_NAME: usize = 4;

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    let value = u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?);
    usize::try_from(value).ok()
}

struct Section {
    address: usize,
    size: usize,
    file_offset: usize,
}

/// 把載入後的位址換成檔案裡的位置。
fn file_offset(sections: &[Section], address: usize) -> Option<usize> {
    let section =
        sections.iter().find(|section| (section.address..section.address + section.size).contains(&address))?;
    Some(address - section.address + section.file_offset)
}

fn names(data: &[u8], sections: &[Section], table: usize, entry: usize, name_at: usize) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut at = file_offset(sections, table)?;
    loop {
        let record = data.get(at..at.checked_add(entry)?)?;
        // 整筆都是 0 表示表格結束。
        if record.iter().all(|byte| *byte == 0) {
            return Some(found);
        }
        let name = file_offset(sections, u32_at(record, name_at)?)?;
        let rest = data.get(name..)?;
        let end = rest.iter().position(|byte| *byte == 0)?;
        found.push(String::from_utf8_lossy(&rest[..end]).to_ascii_lowercase());
        at += entry;
    }
}

/// 列出 exe 引用的程式庫名稱（小寫、已排序、不重複）。檔案格式不對時回傳 `None`。
pub fn imported_libraries(data: &[u8]) -> Option<BTreeSet<String>> {
    let pe = u32_at(data, E_LFANEW)?;
    if data.get(pe..pe.checked_add(PE_SIGNATURE.len())?)? != PE_SIGNATURE {
        return None;
    }
    let coff = pe + PE_SIGNATURE.len();
    let section_count = usize::from(u16_at(data, coff + COFF_SECTION_COUNT)?);
    let optional_size = usize::from(u16_at(data, coff + COFF_OPTIONAL_SIZE)?);
    let optional = coff + COFF_SIZE;
    if u16_at(data, optional)? != PE32_PLUS_MAGIC {
        return None;
    }
    let mut sections = Vec::new();
    for index in 0..section_count {
        let at = optional + optional_size + index * SECTION_SIZE;
        let raw_size = u32_at(data, at + SECTION_RAW_SIZE)?;
        sections.push(Section {
            address: u32_at(data, at + SECTION_VIRTUAL_ADDRESS)?,
            // 兩個大小取大的：未初始化的區段在檔案裡沒有內容。
            size: u32_at(data, at + SECTION_VIRTUAL_SIZE)?.max(raw_size),
            file_offset: u32_at(data, at + SECTION_RAW_POINTER)?,
        });
    }
    let mut all = BTreeSet::new();
    for (directory, entry, name_at) in
        [(DIRECTORY_IMPORT, IMPORT_SIZE, IMPORT_NAME), (DIRECTORY_DELAY_IMPORT, DELAY_IMPORT_SIZE, DELAY_IMPORT_NAME)]
    {
        let table = u32_at(data, optional + DATA_DIRECTORIES + directory * DIRECTORY_ENTRY_SIZE)?;
        // 位址是 0 表示沒有這張表。
        if table != 0 {
            all.extend(names(data, &sections, table, entry, name_at)?);
        }
    }
    Some(all)
}

pub fn check(exe: &Path) -> Result<(), String> {
    let data = std::fs::read(exe).map_err(|error| format!("讀不到 {}：{error}", exe.display()))?;
    let libraries = imported_libraries(&data)
        .ok_or_else(|| format!("{} 不是 64 位元的 Windows 執行檔，或檔案已損壞。", exe.display()))?;
    if libraries.is_empty() {
        return Err(format!("{} 沒有引用任何程式庫，檢查結果不可信。", exe.display()));
    }
    println!("{} 引用的程式庫（{} 個）：", exe.display(), libraries.len());
    for library in &libraries {
        println!("  {library}");
    }
    let forbidden: Vec<&str> = FORBIDDEN.iter().copied().filter(|name| libraries.contains(*name)).collect();
    if !forbidden.is_empty() {
        return Err(format!("引用了不允許的網路程式庫：{}", forbidden.join("、")));
    }
    let suspicious: Vec<&str> = SUSPICIOUS.iter().copied().filter(|name| libraries.contains(*name)).collect();
    if !suspicious.is_empty() {
        return Err(format!("引用了 {}。發行前要查明來源並記錄原因，確認之前不能發行。", suspicious.join("、")));
    }
    println!("沒有 {}，也沒有 {}。", FORBIDDEN.join("、"), SUSPICIOUS.join("、"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PE_AT: usize = 0x80;
    const OPTIONAL_SIZE: usize = 240;
    const SECTION_ADDRESS: usize = 0x1000;
    const SECTION_FILE_OFFSET: usize = 0x400;
    const SECTION_LENGTH: usize = 0x200;

    fn put_u16(data: &mut [u8], at: usize, value: u16) {
        data[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(data: &mut [u8], at: usize, value: usize) {
        data[at..at + 4].copy_from_slice(&u32::try_from(value).unwrap().to_le_bytes());
    }

    /// 做一個只有標頭、一個區段和引用表的最小 exe。
    fn sample(imports: &[&str], delayed: &[&str]) -> Vec<u8> {
        let mut data = vec![0u8; SECTION_FILE_OFFSET + SECTION_LENGTH];
        put_u32(&mut data, E_LFANEW, PE_AT);
        data[PE_AT..PE_AT + 4].copy_from_slice(PE_SIGNATURE);
        let coff = PE_AT + 4;
        put_u16(&mut data, coff + COFF_SECTION_COUNT, 1);
        put_u16(&mut data, coff + COFF_OPTIONAL_SIZE, u16::try_from(OPTIONAL_SIZE).unwrap());
        let optional = coff + COFF_SIZE;
        put_u16(&mut data, optional, PE32_PLUS_MAGIC);
        let section = optional + OPTIONAL_SIZE;
        put_u32(&mut data, section + SECTION_VIRTUAL_SIZE, SECTION_LENGTH);
        put_u32(&mut data, section + SECTION_VIRTUAL_ADDRESS, SECTION_ADDRESS);
        put_u32(&mut data, section + SECTION_RAW_SIZE, SECTION_LENGTH);
        put_u32(&mut data, section + SECTION_RAW_POINTER, SECTION_FILE_OFFSET);

        // 區段的內容：先放兩張表，名稱接在後面。
        let import_table = 0;
        let delay_table = import_table + (imports.len() + 1) * IMPORT_SIZE;
        let mut name_at = delay_table + (delayed.len() + 1) * DELAY_IMPORT_SIZE;
        let mut place = |data: &mut Vec<u8>, record: usize, field: usize, name: &str| {
            put_u32(data, SECTION_FILE_OFFSET + record + field, SECTION_ADDRESS + name_at);
            let start = SECTION_FILE_OFFSET + name_at;
            data[start..start + name.len()].copy_from_slice(name.as_bytes());
            name_at += name.len() + 1;
        };
        for (index, name) in imports.iter().enumerate() {
            place(&mut data, import_table + index * IMPORT_SIZE, IMPORT_NAME, name);
        }
        for (index, name) in delayed.iter().enumerate() {
            place(&mut data, delay_table + index * DELAY_IMPORT_SIZE, DELAY_IMPORT_NAME, name);
        }
        let directories = optional + DATA_DIRECTORIES;
        put_u32(&mut data, directories + DIRECTORY_IMPORT * DIRECTORY_ENTRY_SIZE, SECTION_ADDRESS + import_table);
        if !delayed.is_empty() {
            put_u32(
                &mut data,
                directories + DIRECTORY_DELAY_IMPORT * DIRECTORY_ENTRY_SIZE,
                SECTION_ADDRESS + delay_table,
            );
        }
        data
    }

    #[test]
    fn lists_normal_and_delayed_imports_in_lowercase() {
        let data = sample(&["KERNEL32.dll", "USER32.dll"], &["WS2_32.dll"]);
        let found: Vec<String> = imported_libraries(&data).unwrap().into_iter().collect();
        assert_eq!(found, ["kernel32.dll", "user32.dll", "ws2_32.dll"]);
    }

    #[test]
    fn a_file_that_is_not_an_exe_is_rejected() {
        assert_eq!(imported_libraries(b"not an exe"), None);
        assert_eq!(imported_libraries(&[]), None);
        let mut data = sample(&["KERNEL32.dll"], &[]);
        data[PE_AT] = b'X';
        assert_eq!(imported_libraries(&data), None);
    }

    #[test]
    fn a_truncated_file_is_rejected_instead_of_panicking() {
        let data = sample(&["KERNEL32.dll", "USER32.dll"], &[]);
        for length in [0x40, PE_AT + 10, SECTION_FILE_OFFSET + 5] {
            assert_eq!(imported_libraries(&data[..length]), None, "長度 {length}");
        }
    }

    #[test]
    fn a_32_bit_exe_is_rejected() {
        let mut data = sample(&["KERNEL32.dll"], &[]);
        const PE32_MAGIC: u16 = 0x10B;
        put_u16(&mut data, PE_AT + 4 + COFF_SIZE, PE32_MAGIC);
        assert_eq!(imported_libraries(&data), None);
    }
}
