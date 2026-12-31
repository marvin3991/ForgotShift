//! 把發行要附的檔案收集到一個資料夾：
//! `ForgotShift.exe`、`SHA256SUMS.txt`、`LICENSE`、`THIRD-PARTY-NOTICES.md`。
//!
//! 這個指令不負責建置。先執行 `cargo build --release --locked -p forgotshift-app`，再把 exe 的路徑交給它。
//! 收集之前會先檢查 exe：不能引用網路相關的系統程式庫，
//! 內嵌的授權文字要和 repo 裡的檔案相同，
//! 而且不能帶著建置那台電腦的帳號名稱（發行檔要用 CI 建置的；自己建置自己用時加 `--local`）。

use std::fs;
use std::path::Path;

use crate::{imports, sha256};

/// 發行時 exe 的檔名。
pub const EXE_NAME: &str = "ForgotShift.exe";
/// 檢查碼清單的檔名。
pub const SUMS_NAME: &str = "SHA256SUMS.txt";
/// 從 repo 根目錄原樣附上的檔案。這兩份的內容也內嵌在 exe 裡。
pub const TEXT_FILES: [&str; 2] = ["LICENSE", "THIRD-PARTY-NOTICES.md"];

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("讀不到 {}：{error}", path.display()))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|error| format!("無法寫入 {}：{error}", path.display()))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|window| window == needle)
}

/// `SHA256SUMS.txt` 的內容，格式和 `sha256sum` 相同：檢查碼、兩個空白、檔名，每行以 LF 結尾。
pub fn sums(files: &[(&str, &[u8])]) -> String {
    files.iter().map(|(name, bytes)| format!("{}  {name}\n", sha256::hex(bytes))).collect()
}

/// 確認 exe 內嵌的文字和 repo 裡的檔案相同。不同代表 exe 是用舊的檔案建置的。
pub fn check_embedded(exe: &[u8], name: &str, text: &[u8]) -> Result<(), String> {
    if contains(exe, text) {
        Ok(())
    } else {
        Err(format!("exe 內嵌的 {name} 和 repo 裡的檔案不同（或檔案是空的）。請重新建置後再打包。"))
    }
}

/// GitHub 代管的 Windows 執行機器用的帳號。CI 建置的 exe 裡，相依套件的原始碼路徑都在這個帳號底下。
///
/// 2026-12-30 從這個 repo 的 CI 記錄確認（建置輸出裡的 `C:\Users\runneradmin`）。GitHub 改了帳號名稱的話，
/// CI 的「收集發行檔」會失敗並指出這一項，到時候更新這個常數。
pub const CI_ACCOUNT: &str = "runneradmin";

/// 確認 exe 裡沒有帶著建置那台電腦的帳號名稱。
///
/// Rust 會把相依套件的原始碼路徑編進 exe（出錯訊息用的），那些路徑在使用者資料夾底下，
/// 所以在自己電腦上建置的 exe 帶有自己的 Windows 帳號名稱。發行檔要用 CI 建置的。
pub fn check_paths(exe: &[u8]) -> Result<(), String> {
    let foreign =
        user_folder_names(exe).into_iter().filter(|name| !name.eq_ignore_ascii_case(CI_ACCOUNT.as_bytes())).count();
    if foreign == 0 {
        return Ok(());
    }
    Err(format!(
        "exe 裡有 {foreign} 處使用者資料夾的路徑，帳號名稱不是 CI 的 {CI_ACCOUNT}：這個 exe 是在自己的電腦上建置的，\
         帶有這台電腦的 Windows 帳號名稱。發行檔請用 CI 建置的附件；只是自己要用的話，在指令最後加上 --local。"
    ))
}

/// 使用者資料夾底下一層資料夾名稱的長度上限：Windows 單一檔名的上限。
const MAX_FOLDER_NAME: usize = 255;

/// 找出 exe 裡每一處 `X:\Users\<名稱>\` 的名稱。斜線的方向、大小寫都不限。
fn user_folder_names(exe: &[u8]) -> Vec<&[u8]> {
    const USERS: &[u8] = b"users";
    let is_separator = |byte: u8| byte == b'\\' || byte == b'/';
    let skip_separators = |mut at: usize| {
        while exe.get(at).copied().is_some_and(is_separator) {
            at += 1;
        }
        at
    };
    let mut names = Vec::new();
    for start in 0..exe.len() {
        // 磁碟機代號、冒號、分隔符號。
        let drive = exe[start].is_ascii_alphabetic()
            && exe.get(start + 1) == Some(&b':')
            && exe.get(start + 2).copied().is_some_and(is_separator);
        if !drive {
            continue;
        }
        let users = skip_separators(start + 2);
        let after = users + USERS.len();
        if !exe.get(users..after).is_some_and(|found| found.eq_ignore_ascii_case(USERS)) {
            continue;
        }
        let name = skip_separators(after);
        if name == after {
            continue;
        }
        // 名稱到下一個分隔符號為止，中間不能有控制字元。
        let length = exe[name..]
            .iter()
            .take(MAX_FOLDER_NAME + 1)
            .position(|&byte| is_separator(byte) || byte.is_ascii_control());
        if let Some(length) = length
            && length > 0
            && is_separator(exe[name + length])
        {
            names.push(&exe[name..name + length]);
        }
    }
    names
}

/// `local` 為真時是自己建置自己用：exe 帶有這台電腦的帳號名稱只提醒，不擋。
pub fn run(root: &Path, exe_path: &Path, out_dir: &Path, local: bool) -> Result<(), String> {
    imports::check(exe_path)?;
    let exe = read(exe_path)?;
    match check_paths(&exe) {
        Err(warning) if local => eprintln!("注意：{warning}"),
        other => other?,
    }
    let mut texts = Vec::new();
    for name in TEXT_FILES {
        let text = read(&root.join(name))?;
        check_embedded(&exe, name, &text)?;
        texts.push((name, text));
    }

    fs::create_dir_all(out_dir).map_err(|error| format!("無法建立 {}：{error}", out_dir.display()))?;
    let mut files: Vec<(&str, &[u8])> = vec![(EXE_NAME, &exe)];
    files.extend(texts.iter().map(|(name, text)| (*name, text.as_slice())));
    for (name, bytes) in &files {
        write(&out_dir.join(name), bytes)?;
    }
    let list = sums(&files);
    write(&out_dir.join(SUMS_NAME), list.as_bytes())?;

    println!("已收集到 {}：", out_dir.display());
    for (name, bytes) in &files {
        println!("  {name}（{} 位元組）", bytes.len());
    }
    println!("  {SUMS_NAME}\n{list}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_list_uses_the_sha256sum_format() {
        let list = sums(&[("ForgotShift.exe", b"abc"), ("LICENSE", b"")]);
        assert_eq!(
            list,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  ForgotShift.exe\n\
             e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  LICENSE\n"
        );
    }

    #[test]
    fn an_executable_built_from_other_text_is_rejected() {
        let exe = b"....MIT License\n\nCopyright (c) 2026....";
        assert!(check_embedded(exe, "LICENSE", b"MIT License\n\nCopyright (c) 2026").is_ok());
        assert!(check_embedded(exe, "LICENSE", b"MIT License\n\nCopyright (c) 2027").is_err());
        // 空的檔案不能當作「有內嵌」。
        assert!(check_embedded(exe, "LICENSE", b"").is_err());
    }

    #[test]
    fn an_executable_built_on_the_ci_runner_or_without_paths_is_accepted() {
        assert!(check_paths(b"no paths in here at all").is_ok());
        assert!(check_paths(b"..C:\\Users\\runneradmin\\.cargo\\registry\\src\\x\\lib.rs..").is_ok());
        assert!(check_paths(b"..C:\\Users\\RunnerAdmin\\.cargo\\registry\\src\\x\\lib.rs..").is_ok());
        // 不在使用者資料夾底下的路徑不含帳號名稱。
        assert!(check_paths(b"..D:\\a\\work\\crates\\app\\src\\main.rs../rustc/abc/library/core..").is_ok());
        // 沒有帳號名稱的不算：`Users` 後面要有一層資料夾。
        assert!(check_paths(b"see C:\\Users\\ for details").is_ok());
    }

    #[test]
    fn an_executable_that_carries_another_account_name_is_rejected() {
        let local = b"..C:\\Users\\alice\\.cargo\\registry\\src\\a\\lib.rs..C:\\Users\\alice\\.cargo\\registry\\src\\b\\lib.rs..";
        let error = check_paths(local).unwrap_err();
        assert!(error.contains("2 處"), "{error}");
        assert!(!error.contains("alice"), "the account name itself is not repeated in the message: {error}");
        // 斜線的方向、大小寫、磁碟機代號不同都一樣算。
        assert!(check_paths(b"..d:/users/Alice/.cargo/registry/src/a/lib.rs..").is_err());
        // 只是開頭和 CI 的帳號相同的不算是 CI 的帳號。
        assert!(check_paths(b"..C:\\Users\\runneradmin2\\.cargo\\x.rs..").is_err());
        // 混在一起時，有一處不是就拒絕。
        assert!(check_paths(b"C:\\Users\\runneradmin\\a.rs C:\\Users\\bob\\b.rs").is_err());
    }
}
