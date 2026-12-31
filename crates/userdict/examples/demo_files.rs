//! 產生示範用的造詞檔，給 README 的截圖用：首次執行的視窗會列出找到的造詞，畫面上不能出現真實的造詞。
//!
//! ```text
//! cargo run -p forgotshift-userdict --example demo_files -- <輸出資料夾>
//! ```
//!
//! 會在輸出資料夾寫出兩個檔案，檔名和版面都和微軟注音實際的造詞檔相同，內容是這裡寫死的示範詞。
//! 資料夾裡已經有同名的檔案時不覆蓋，直接結束：這個工具絕對不能蓋掉真的造詞檔。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use forgotshift_userdict::fixture::{Record, hftl_file, upt_file};
use forgotshift_userdict::{LEARNED_FILE_NAME, MANUAL_FILE_NAME};

/// 示範用的手動造詞：詞與每個字的注音。
const MANUAL: &[(&str, &[&str])] = &[
    ("貓砂", &["ㄇㄠ", "ㄕㄚ"]),
    ("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"]),
    ("貓抓板", &["ㄇㄠ", "ㄓㄨㄚ", "ㄅㄢˇ"]),
    ("逗貓棒", &["ㄉㄡˋ", "ㄇㄠ", "ㄅㄤˋ"]),
    ("貓跳台", &["ㄇㄠ", "ㄊㄧㄠˋ", "ㄊㄞˊ"]),
    ("罐罐", &["ㄍㄨㄢˋ", "ㄍㄨㄢˋ"]),
    ("踏踏", &["ㄊㄚˋ", "ㄊㄚˋ"]),
    ("呼嚕", &["ㄏㄨ", "ㄌㄨ"]),
    ("貓草", &["ㄇㄠ", "ㄘㄠˇ"]),
    ("乾乾", &["ㄍㄢ", "ㄍㄢ"]),
    ("木天蓼", &["ㄇㄨˋ", "ㄊㄧㄢ", "ㄌㄧㄠˇ"]),
    ("懶人包", &["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]),
];

/// 示範用的自動學習的詞。
const LEARNED: &[(&str, &[&str])] = &[
    ("貓咪", &["ㄇㄠ", "ㄇㄧ"]),
    ("喵喵", &["ㄇㄧㄠ", "ㄇㄧㄠ"]),
    ("貓奴", &["ㄇㄠ", "ㄋㄨˊ"]),
    ("鏟屎官", &["ㄔㄢˇ", "ㄕˇ", "ㄍㄨㄢ"]),
    ("肉球", &["ㄖㄡˋ", "ㄑㄧㄡˊ"]),
    ("貓窩", &["ㄇㄠ", "ㄨㄛ"]),
];

fn records(entries: &[(&str, &[&str])]) -> Vec<Record> {
    entries.iter().map(|(text, reading)| Record::new(text, reading)).collect()
}

/// 寫出一個檔案。已經存在就不寫。
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.exists() {
        return Err(format!("已經有 {}，不覆蓋。請換一個空的資料夾。", path.display()));
    }
    std::fs::write(path, bytes).map_err(|error| format!("寫不進 {}：{error}", path.display()))
}

fn run(args: &[String]) -> Result<(), String> {
    let [out_dir] = args else {
        return Err("用法：cargo run -p forgotshift-userdict --example demo_files -- <輸出資料夾>".to_owned());
    };
    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|error| format!("建立不了 {}：{error}", out_dir.display()))?;
    // 兩個都先確認不存在，才不會只寫了一半。
    let manual = out_dir.join(MANUAL_FILE_NAME);
    let learned = out_dir.join(LEARNED_FILE_NAME);
    for path in [&manual, &learned] {
        if path.exists() {
            return Err(format!("已經有 {}，不覆蓋。請換一個空的資料夾。", path.display()));
        }
    }
    write_new(&manual, &upt_file(&records(MANUAL)))?;
    write_new(&learned, &hftl_file(&records(LEARNED)))?;
    println!("已寫出 {}（{} 筆）與 {}（{} 筆）。", manual.display(), MANUAL.len(), learned.display(), LEARNED.len());
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}
