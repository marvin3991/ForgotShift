//! 檢查這台電腦上的微軟注音造詞檔讀不讀得出來。
//!
//! ```text
//! cargo run -p forgotshift-userdict --example inspect
//! cargo run -p forgotshift-userdict --example inspect -- --show 20
//! cargo run -p forgotshift-userdict --example inspect -- --type "al g8 x03bp61l "
//! cargo run -p forgotshift-userdict --example inspect -- --manual <TCEUDP.UPT> --learned <TCHFTL.DAT>
//! ```
//!
//! 預設只印統計數字。加上 `--show N` 才會把前 N 筆詞印在畫面上，供人工核對字和注音。
//! `--type` 後面接在英文模式下打出的按鍵，會印出套用這些造詞之後的中文預覽。
//! 這個工具只讀檔案、只輸出到畫面，不寫任何檔案。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use forgotshift_engine::{Dictionary, Engine, Key, Syllable, UserPhrases};
use forgotshift_userdict::{
    FormatError, Import, LEARNED_FILE_NAME, MANUAL_FILE_NAME, Phrase, add_learned, add_manual, hftl, upt,
};

/// 微軟注音在 `%APPDATA%` 底下存放造詞檔的資料夾。
const MSIME_DIR: [&str; 4] = ["Microsoft", "IME", "15.0", "IMETC"];

fn msime_dir(appdata: &Path) -> PathBuf {
    MSIME_DIR.iter().fold(appdata.to_path_buf(), |path, part| path.join(part))
}

/// 讀檔並解析。這是檢查用的小工具，讀不到時只回報原因；正式的讀檔（含大小上限）在 app。
fn load(path: &Path, parse: fn(&[u8]) -> Result<Import, FormatError>) -> Result<Import, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("檔案讀不出來（{}）", error.kind()))?;
    parse(&bytes).map_err(|error| error.to_string())
}

struct Options {
    manual: Option<PathBuf>,
    learned: Option<PathBuf>,
    show: usize,
    typed: Option<String>,
}

fn parse_args() -> Result<Options, String> {
    let default_dir = std::env::var_os("APPDATA").map(|appdata| msime_dir(Path::new(&appdata)));
    let mut options = Options {
        manual: default_dir.as_ref().map(|dir| dir.join(MANUAL_FILE_NAME)),
        learned: default_dir.as_ref().map(|dir| dir.join(LEARNED_FILE_NAME)),
        show: 0,
        typed: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} 後面少了一個值"));
        match arg.as_str() {
            "--manual" => options.manual = Some(PathBuf::from(value()?)),
            "--learned" => options.learned = Some(PathBuf::from(value()?)),
            "--show" => options.show = value()?.parse().map_err(|_| "--show 後面要接數字".to_owned())?,
            "--type" => options.typed = Some(value()?),
            other => return Err(format!("不認得的參數：{other}")),
        }
    }
    Ok(options)
}

/// 這個詞的每個字，在內建詞庫裡是不是都有這個讀音。
fn confirmed_by_builtin(dict: &Dictionary, phrase: &Phrase) -> bool {
    phrase
        .text
        .chars()
        .zip(&phrase.reading)
        .all(|(c, &syllable)| dict.candidates(&[syllable]).iter().any(|candidate| candidate.phrase.chars().eq([c])))
}

/// 讀一個來源並印出統計。讀取失敗時印出原因並回傳 `None`。
fn report(title: &str, path: Option<&Path>, result: Option<Result<Import, String>>, show: usize) -> Option<Import> {
    println!("== {title}");
    let (Some(path), Some(result)) = (path, result) else {
        println!("   沒有指定檔案，也找不到 APPDATA 環境變數。");
        return None;
    };
    println!("   檔案：{}", path.display());
    let import = match result {
        Ok(import) => import,
        Err(error) => {
            println!("   讀取失敗：{error}");
            return None;
        }
    };

    println!("   檔案裡的筆數：{}", import.records);
    println!("   收錄：{}", import.phrases.len());
    println!("   略過：{}", import.skipped.total());
    for (reason, count) in import.skipped.iter() {
        println!("     {reason}：{count}");
    }

    let mut per_reading: HashMap<&[Syllable], usize> = HashMap::new();
    for phrase in &import.phrases {
        *per_reading.entry(phrase.reading.as_slice()).or_default() += 1;
    }
    let shared = per_reading.values().filter(|&&count| count > 1).count();
    println!("   同一個讀音有不只一個詞：{shared} 組");

    let dict = Dictionary::builtin();
    let confirmed = import.phrases.iter().filter(|phrase| confirmed_by_builtin(dict, phrase)).count();
    let known = import.phrases.iter().filter(|phrase| dict.score_of(&phrase.reading, &phrase.text).is_some()).count();
    let unknown_syllables: BTreeSet<Syllable> = import
        .phrases
        .iter()
        .flat_map(|phrase| phrase.reading.iter().copied())
        .filter(|&syllable| !dict.is_valid_syllable(syllable))
        .collect();
    let untypeable =
        import.phrases.iter().filter(|phrase| phrase.reading.iter().any(|s| unknown_syllables.contains(s))).count();
    println!("   和內建詞庫比對：");
    println!("     每個字的讀音都對得上：{confirmed}");
    println!("     至少一個字的讀音對不上：{}", import.phrases.len() - confirmed);
    println!("     內建詞庫已經有同一個詞：{known}");
    println!("     含有內建詞庫沒有的音節：{untypeable} 筆，共 {} 種音節", unknown_syllables.len());

    for (index, phrase) in import.phrases.iter().take(show).enumerate() {
        let reading: Vec<String> = phrase.reading.iter().map(ToString::to_string).collect();
        let mark = if confirmed_by_builtin(dict, phrase) { "相符" } else { "請人工確認" };
        println!("   {:>3}. {}  {}  （{mark}）", index + 1, phrase.text, reading.join(" "));
    }
    Some(import)
}

/// 把一串字元當成按鍵：大寫字母與 `?!:<>` 視為按住 Shift，其餘視為沒按。
fn typed_keys(text: &str) -> Vec<Key> {
    text.chars()
        .map(|c| if c.is_ascii_uppercase() || "?!:<>".contains(c) { Key::Shifted(c) } else { Key::Plain(c) })
        .collect()
}

fn preview(typed: &str, manual: Option<&Import>, learned: Option<&Import>) {
    let mut user = UserPhrases::new();
    if let Some(import) = manual {
        add_manual(&mut user, import);
    }
    if let Some(import) = learned {
        add_learned(&mut user, import);
    }
    println!("== 預覽");
    println!("   按鍵：{typed:?}");
    println!("   套用手動造詞 {} 個、自動學習的詞 {} 個", user.manual_count(), user.learned_count());
    let engine = Engine::new(Dictionary::builtin(), user);
    match engine.analyze(&typed_keys(typed), &|_| false) {
        Some(analysis) => {
            println!("   中文：{}", analysis.preview);
            println!("   完整音節：{}", analysis.syllable_count);
            println!("   達到擋 Enter 的門檻：{}", if analysis.meets_block_threshold { "是" } else { "否" });
        }
        None => println!("   沒有達到提示門檻，不會提示。"),
    }
}

fn main() -> ExitCode {
    let options = match parse_args() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            eprintln!("用法：inspect [--manual <TCEUDP.UPT>] [--learned <TCHFTL.DAT>] [--show <筆數>] [--type <按鍵>]");
            return ExitCode::from(2);
        }
    };
    let manual = report(
        "手動造詞（TCEUDP.UPT）",
        options.manual.as_deref(),
        options.manual.as_deref().map(|path| load(path, upt::parse)),
        options.show,
    );
    let learned = report(
        "自動學習的詞（TCHFTL.DAT）",
        options.learned.as_deref(),
        options.learned.as_deref().map(|path| load(path, hftl::parse)),
        options.show,
    );
    if let Some(typed) = &options.typed {
        preview(typed, manual.as_ref(), learned.as_ref());
    }
    if manual.is_some() && learned.is_some() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
