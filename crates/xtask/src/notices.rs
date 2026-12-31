//! 產生 `THIRD-PARTY-NOTICES.md`。
//!
//! 來源有兩種：
//!
//! - Rust 套件：`cargo about` 列出相依清單並判斷每個套件適用哪一種授權（清單以外的授權會直接失敗），
//!   授權全文則由這裡從套件自己的檔案讀出來，著作權聲明才會完整。
//! - `cargo about` 抓不到的項目：詞庫、Rust 標準函式庫、Visual C++ 執行階段與 Universal C Runtime，內容放在 `notices/` 和 `vendor/`。
//!
//! 產生的檔案同時是 repo 裡的文件和 exe 內建的第三方授權視窗的內容，所以全部使用英文。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::cargo_output;

const OUTPUT: &str = "THIRD-PARTY-NOTICES.md";
const APP_MANIFEST: &str = "crates/app/Cargo.toml";
/// 檢查所有相依套件（包含只在建置和測試時用到的）的授權。
const POLICY_CONFIG: &str = "about.toml";
/// 只列出會進到 exe 的套件。
const SHIPPED_CONFIG: &str = "notices/about.shipped.toml";

/// 套件資料夾裡可能是授權全文的檔名開頭（不分大小寫）。
const LICENSE_FILE_PREFIXES: &[&str] = &["license", "licence", "copying", "unlicense"];

/// 每一種授權的顯示名稱，以及用來從檔名認出它的關鍵字。順序就是輸出的順序。
const LICENSES: &[(&str, &str, &[&str])] = &[
    ("MIT", "MIT License", &["mit"]),
    ("Apache-2.0", "Apache License 2.0", &["apache"]),
    ("BSD-2-Clause", "BSD 2-Clause License", &["bsd"]),
    ("BSD-3-Clause", "BSD 3-Clause License", &["bsd"]),
    ("ISC", "ISC License", &["isc"]),
    ("Zlib", "zlib License", &["zlib"]),
    ("BSL-1.0", "Boost Software License 1.0", &["bsl", "boost"]),
    ("Unicode-3.0", "Unicode License v3", &["unicode"]),
    ("CC0-1.0", "Creative Commons Zero v1.0 Universal", &["cc0"]),
];

/// 元件表的一列。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Component {
    name: String,
    version: String,
    license: String,
    source: String,
}

/// 一段授權全文，以及適用它的元件。
#[derive(Debug)]
struct Notice {
    title: String,
    used_by: Vec<String>,
    text: String,
}

/// 把授權全文整理成固定的樣子：統一換行、去掉行尾空白、去掉共同的縮排和頭尾的空行。
///
/// 同一份授權在不同套件裡常常只差在這些地方，整理之後才能合併成一段。
pub fn normalize(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().map(str::trim_end).collect();
    let indent = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = lines.iter().map(|line| line.get(indent..).unwrap_or("")).collect();
    let first = lines.iter().position(|line| !line.is_empty()).unwrap_or(0);
    let last = lines.iter().rposition(|line| !line.is_empty()).map_or(0, |index| index + 1);
    lines.get(first..last).unwrap_or(&[]).join("\n")
}

/// 從套件資料夾裡的檔名挑出某一種授權的全文檔。
///
/// - 檔名帶有那種授權的關鍵字（例如 `LICENSE-MIT`）：就是它。
/// - 沒有，但套件只有一種授權、資料夾裡也只有一個授權檔（例如 `LICENSE`）：就是它。
/// - 其他情況回傳 `None`，由呼叫端報錯，不猜。
pub fn pick_license_file<'a>(files: &'a [String], license: &str, only_license: bool) -> Option<&'a str> {
    let candidates: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|name| LICENSE_FILE_PREFIXES.iter().any(|prefix| name.to_ascii_lowercase().starts_with(prefix)))
        .collect();
    let keywords = LICENSES.iter().find(|(id, ..)| *id == license).map(|(.., keywords)| *keywords)?;
    let named: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|name| keywords.iter().any(|keyword| name.to_ascii_lowercase().contains(keyword)))
        .collect();
    match (named.as_slice(), candidates.as_slice()) {
        ([only], _) => Some(only),
        ([], [only]) if only_license => Some(only),
        _ => None,
    }
}

fn license_title(id: &str) -> &str {
    LICENSES.iter().find(|(known, ..)| *known == id).map_or(id, |(_, title, _)| title)
}

fn license_rank(id: &str) -> usize {
    LICENSES.iter().position(|(known, ..)| *known == id).unwrap_or(LICENSES.len())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("讀不到 {}：{error}", path.display()))
}

/// 執行 `cargo about` 的參數。結果寫到 `output`，不走標準輸出。
///
/// `cargo about`（0.6.5 起）發現自己是從 PowerShell 執行、輸出又被別的程式接走時會拒絕執行，
/// 要求改用 `-o`。這個工具一律要接它的結果，所以固定請它寫到檔案再讀回來。
fn about_args<'a>(config: &'a str, output: &'a str) -> [&'a str; 12] {
    ["about", "generate", "--format", "json", "--fail", "--locked", "-m", APP_MANIFEST, "-c", config, "-o", output]
}

fn about(root: &Path, config: &str) -> Result<Value, String> {
    // 每個程序用自己的檔名，同時執行兩次也不會互相蓋掉。
    let output = std::env::temp_dir().join(format!("forgotshift-cargo-about-{}.json", std::process::id()));
    let output_text = output.to_str().ok_or_else(|| format!("暫存檔的路徑不是 UTF-8：{}", output.display()))?;
    let generated = cargo_output(root, &about_args(config, output_text)).and_then(|_| read(&output));
    // 不論成功失敗都把暫存檔刪掉。沒有產生檔案時刪除會失敗，不用處理。
    let _ = std::fs::remove_file(&output);
    let text = generated.map_err(|problem| {
        format!("{problem}\n\n需要 cargo-about：cargo install cargo-about --locked --version 0.9.3 --features cli\n授權不在允許清單（{POLICY_CONFIG}）裡的套件也會造成這個錯誤。")
    })?;
    serde_json::from_str(&text).map_err(|error| format!("看不懂 cargo about 的輸出：{error}"))
}

/// 整理 `cargo about` 的結果：每個套件的資料，以及每個套件實際適用的授權。
fn crates_from_about(data: &Value) -> Result<(Vec<Component>, Vec<Notice>), String> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    // (名稱, 版本) → 適用的授權代碼。
    let mut chosen: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for license in data["licenses"].as_array().into_iter().flatten() {
        for user in license["used_by"].as_array().into_iter().flatten() {
            let key = (text(&user["crate"]["name"]), text(&user["crate"]["version"]));
            chosen.entry(key).or_default().insert(text(&license["id"]));
        }
    }
    let mut components = Vec::new();
    // (授權代碼, 整理過的全文) → 適用的套件。
    let mut groups: BTreeMap<(usize, String, String), Vec<String>> = BTreeMap::new();
    for entry in data["crates"].as_array().into_iter().flatten() {
        let package = &entry["package"];
        let (name, version) = (text(&package["name"]), text(&package["version"]));
        let label = format!("{name} {version}");
        let ids = chosen
            .get(&(name.clone(), version.clone()))
            .filter(|ids| !ids.is_empty())
            .ok_or_else(|| format!("cargo about 沒有說 {label} 適用哪一種授權。"))?;
        let folder = PathBuf::from(text(&package["manifest_path"]));
        let folder = folder.parent().ok_or_else(|| format!("{label} 沒有資料夾位置。"))?;
        let mut files: Vec<String> = std::fs::read_dir(folder)
            .map_err(|error| format!("讀不到 {}：{error}", folder.display()))?
            .filter_map(Result::ok)
            .filter(|file| file.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|file| file.file_name().into_string().ok())
            .collect();
        files.sort();
        for id in ids {
            let file = pick_license_file(&files, id, ids.len() == 1 && text(&entry["license"]) == *id).ok_or_else(|| {
                format!(
                    "在 {} 裡找不到 {label} 的 {id} 授權全文（資料夾裡的檔案：{}）。\n請在 crates/xtask/src/notices.rs 補上判斷規則，不要略過。",
                    folder.display(),
                    files.join("、")
                )
            })?;
            let body = normalize(&read(&folder.join(file))?);
            if body.is_empty() {
                return Err(format!("{label} 的授權檔 {file} 是空的。"));
            }
            groups.entry((license_rank(id), id.clone(), body)).or_default().push(label.clone());
        }
        let mut ordered: Vec<&String> = ids.iter().collect();
        ordered.sort_by_key(|id| license_rank(id));
        components.push(Component {
            name,
            version,
            license: ordered.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(" AND "),
            source: text(&package["repository"]),
        });
    }
    components.sort();
    let notices = groups
        .into_iter()
        .map(|((_, id, text), mut used_by)| {
            used_by.sort();
            Notice { title: license_title(&id).to_owned(), used_by, text }
        })
        .collect();
    Ok((components, notices))
}

/// 從檔案內容裡取出夾在 `before` 和 `after` 之間的那一小段。
fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let start = text.find(before)? + before.len();
    let end = text[start..].find(after)? + start;
    Some(text[start..end].trim()).filter(|found| !found.is_empty())
}

/// `cargo about` 抓不到、要人工維護的項目。
fn manual_entries(root: &Path) -> Result<(Vec<Component>, Vec<Notice>), String> {
    let readme = read(&root.join("vendor/mcbopomofo/README.md"))?;
    let commit = between(&readme, "commit `", "`").ok_or("vendor/mcbopomofo/README.md 裡找不到詞庫的 commit。")?;
    // 完整的 commit 代碼太長，表格裡只放前 7 碼（git 短代碼預設的長度）；完整代碼在 vendor/mcbopomofo/README.md。
    const SHORT_COMMIT: usize = 7;
    let toolchain = read(&root.join("rust-toolchain.toml"))?;
    let rust = between(&toolchain, "channel = \"", "\"").ok_or("rust-toolchain.toml 裡找不到 channel。")?;

    let dictionary = "McBopomofo dictionary data";
    let word_list = "libtabe word list (tsi.src)";
    let std = "Rust standard library";
    let runtime = "Microsoft Visual C++ runtime";
    let ucrt = "Universal C Runtime (UCRT)";
    // 兩個執行階段都不是開放原始碼，適用微軟各自的條款；確切是哪一份寫在聲明裡。
    let microsoft_terms = "Microsoft license";
    let components = vec![
        Component {
            name: dictionary.to_owned(),
            version: commit.chars().take(SHORT_COMMIT).collect(),
            license: "MIT".to_owned(),
            source: "https://github.com/openvanilla/McBopomofo".to_owned(),
        },
        Component {
            name: word_list.to_owned(),
            version: "-".to_owned(),
            license: "BSD-3-Clause".to_owned(),
            // 表格要保持在一行以內，這裡只放套件的頁面；授權檔的確切位置寫在 vendor/libtabe/README.md。
            source: "https://sources.debian.org/src/libtabe/".to_owned(),
        },
        Component {
            name: std.to_owned(),
            version: rust.to_owned(),
            license: "MIT OR Apache-2.0".to_owned(),
            source: "https://github.com/rust-lang/rust".to_owned(),
        },
        Component {
            name: runtime.to_owned(),
            version: "-".to_owned(),
            license: microsoft_terms.to_owned(),
            source: "https://visualstudio.microsoft.com/license-terms/".to_owned(),
        },
        Component {
            name: ucrt.to_owned(),
            version: "-".to_owned(),
            license: microsoft_terms.to_owned(),
            // Universal C Runtime 的靜態程式庫屬於 Windows SDK，條款和 Visual Studio 的不同。
            // 表格不能比 [`TABLE_MAX_COLUMNS`] 寬，所以用不帶語系的網址。
            source: "https://learn.microsoft.com/legal/windows-sdk/license".to_owned(),
        },
    ];
    let notice = |title: &str, user: &str, path: &str| -> Result<Notice, String> {
        Ok(Notice {
            title: title.to_owned(),
            used_by: vec![user.to_owned()],
            text: normalize(&read(&root.join(path))?),
        })
    };
    // 兩個微軟的執行階段共用一段聲明，裡面各自寫出適用的條款。
    let mut runtimes = notice("Microsoft C and C++ runtime libraries", runtime, "notices/msvc-runtime.txt")?;
    runtimes.used_by.push(ucrt.to_owned());
    let notices = vec![
        notice("MIT License", dictionary, "vendor/mcbopomofo/LICENSE.txt")?,
        notice("BSD 3-Clause License", word_list, "vendor/libtabe/COPYING")?,
        notice("Rust standard library", &format!("{std} {rust}"), "notices/rust-standard-library.txt")?,
        runtimes,
    ];
    Ok((components, notices))
}

/// 把元件表排成欄位對齊的 Markdown 表格：在 GitHub 上是表格，在 exe 裡用等寬字顯示時也整齊。
fn table(components: &[Component]) -> String {
    let headers = ["Component", "Version", "License", "Source"];
    let rows: Vec<[&str; 4]> = components
        .iter()
        .map(|c| [c.name.as_str(), c.version.as_str(), c.license.as_str(), c.source.as_str()])
        .collect();
    let mut widths = headers.map(str::len);
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.len());
        }
    }
    let line = |cells: [&str; 4]| {
        let padded: Vec<String> = cells.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        format!("| {} |", padded.join(" | ")).trim_end().to_owned()
    };
    let rule: Vec<String> = widths.iter().map(|width| "-".repeat(*width)).collect();
    let mut out = vec![line(headers), format!("| {} |", rule.join(" | "))];
    out.extend(rows.into_iter().map(line));
    out.join("\n")
}

/// 元件表一行的字元數上限。
///
/// exe 裡的第三方授權視窗用等寬字顯示這份文件，不會橫向捲動：超過寬度的行會折到下一行，表格就亂掉。
/// 2026-12-30 用 `ForgotShift.exe --render licenses` 畫出來看過：120 個字元在 96、120、144、168、192 DPI
/// 都放得下；125 個字元在 120 與 144 DPI 會折行。
const TABLE_MAX_COLUMNS: usize = 120;

/// 確認元件表的每一行都在授權視窗放得下的寬度以內。
fn check_table_width(table: &str) -> Result<(), String> {
    match table.lines().map(|line| line.chars().count()).max() {
        Some(width) if width > TABLE_MAX_COLUMNS => Err(format!(
            "元件表最寬的一行有 {width} 個字元，超過 {TABLE_MAX_COLUMNS} 個：第三方授權視窗裡會折行。請縮短名稱、授權或來源那一欄的內容。"
        )),
        _ => Ok(()),
    }
}

fn render(components: &[Component], notices: &[Notice]) -> String {
    let mut out = String::new();
    out.push_str("# Third-Party Notices\n\n");
    out.push_str(
        "ForgotShift is built with the third-party components listed below. The first section is\n\
         the component table; the second section reproduces each license text and its copyright\n\
         notices.\n\n\
         This file is generated by `cargo run -p xtask -- notices`. Do not edit it by hand. The\n\
         same text is embedded in ForgotShift.exe and shown in its \"Third-party licenses\" window.\n\n",
    );
    out.push_str("## Components\n\n");
    out.push_str(&table(components));
    out.push_str("\n\n## License texts\n");
    for notice in notices {
        // 寫進 String 不會失敗。
        let _ = write!(
            out,
            "\n### {}\n\nUsed by: {}\n\n```text\n{}\n```\n",
            notice.title,
            notice.used_by.join(", "),
            notice.text
        );
    }
    out
}

/// 產生整份文件的內容。
pub fn generate(root: &Path) -> Result<String, String> {
    // 先檢查所有相依套件的授權；這一步的輸出不使用，只看它有沒有失敗。
    about(root, POLICY_CONFIG)?;
    let (mut components, mut notices) = crates_from_about(&about(root, SHIPPED_CONFIG)?)?;
    if components.is_empty() {
        return Err("cargo about 沒有列出任何套件，結果不可信。".to_owned());
    }
    let (manual_components, manual_notices) = manual_entries(root)?;
    components.extend(manual_components);
    notices.extend(manual_notices);
    check_table_width(&table(&components))?;
    let text = render(&components, &notices);
    // 第三方授權視窗不能有中文。這裡檢查整份文件只有 ASCII 以外極少數的符號。
    if let Some(found) =
        text.chars().find(|c| ('\u{2E80}'..='\u{9FFF}').contains(c) || ('\u{3000}'..='\u{303F}').contains(c))
    {
        return Err(format!("產生的內容含有中日韓文字「{found}」，這份文件要全部使用英文。"));
    }
    Ok(text)
}

pub fn write(root: &Path) -> Result<(), String> {
    let text = generate(root)?;
    let path = root.join(OUTPUT);
    std::fs::write(&path, &text).map_err(|error| format!("寫不進 {}：{error}", path.display()))?;
    println!("已寫入 {OUTPUT}（{} 位元組）。", text.len());
    Ok(())
}

pub fn check(root: &Path) -> Result<(), String> {
    let expected = generate(root)?;
    // Windows 上取出的檔案可能是 CR LF 換行，比對前先統一。
    let actual = read(&root.join(OUTPUT))?.replace("\r\n", "\n");
    if actual == expected {
        println!("{OUTPUT} 和重新產生的內容一致。");
        return Ok(());
    }
    let line = expected
        .lines()
        .zip(actual.lines())
        .position(|(a, b)| a != b)
        .map_or_else(|| expected.lines().count().min(actual.lines().count()) + 1, |index| index + 1);
    Err(format!(
        "{OUTPUT} 和重新產生的內容不一致（第一個不同在第 {line} 行）。\n請執行 cargo run -p xtask -- notices 之後一起 commit。"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn normalize_removes_indentation_trailing_space_and_outer_blank_lines() {
        let raw = "\u{feff}\r\n    MIT License  \r\n\r\n    Copyright (c) Someone\r\n      indented more\r\n\r\n";
        assert_eq!(normalize(raw), "MIT License\n\nCopyright (c) Someone\n  indented more");
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("\n \n"), "");
    }

    #[test]
    fn normalize_makes_copies_that_differ_only_in_layout_equal() {
        assert_eq!(normalize("    a\n    b\n"), normalize("a  \r\nb"));
    }

    #[test]
    fn a_file_named_after_the_license_is_picked() {
        let files = names(&["Cargo.toml", "LICENSE-APACHE", "LICENSE-MIT", "README.md"]);
        assert_eq!(pick_license_file(&files, "MIT", false), Some("LICENSE-MIT"));
        assert_eq!(pick_license_file(&files, "Apache-2.0", false), Some("LICENSE-APACHE"));
        // 小寫檔名也要認得（windows 系列套件就是這樣命名）。
        let files = names(&["license-apache-2.0", "license-mit", "readme.md"]);
        assert_eq!(pick_license_file(&files, "MIT", false), Some("license-mit"));
    }

    #[test]
    fn a_lone_license_file_is_picked_only_for_a_single_licensed_crate() {
        let files = names(&["Cargo.toml", "LICENSE", "src"]);
        assert_eq!(pick_license_file(&files, "MIT", true), Some("LICENSE"));
        assert_eq!(pick_license_file(&files, "MIT", false), None);
    }

    #[test]
    fn nothing_is_guessed_when_the_choice_is_unclear() {
        // 沒有授權檔。
        assert_eq!(pick_license_file(&names(&["Cargo.toml"]), "MIT", true), None);
        // 兩個檔名都帶有關鍵字。
        assert_eq!(pick_license_file(&names(&["LICENSE-MIT", "LICENSE-MIT.txt"]), "MIT", true), None);
        // 有兩個授權檔，但沒有一個指名這種授權。
        assert_eq!(pick_license_file(&names(&["COPYING", "LICENSE"]), "ISC", true), None);
        // 不在允許清單裡的授權。
        assert_eq!(pick_license_file(&names(&["LICENSE-GPL"]), "GPL-3.0", true), None);
    }

    #[test]
    fn cargo_about_is_asked_to_write_its_result_to_a_file() {
        // cargo about 從 PowerShell 執行、輸出又被接走時會拒絕執行，所以結果一定要請它寫到檔案。
        let args = about_args("about.toml", "out.json");
        let at = args.iter().position(|arg| *arg == "-o").expect("要帶 -o");
        assert_eq!(args.get(at + 1), Some(&"out.json"));
        assert!(args.windows(2).any(|pair| pair == ["--format", "json"]));
        assert!(args.windows(2).any(|pair| pair == ["-c", "about.toml"]));
    }

    #[test]
    fn the_table_is_aligned_and_keeps_markdown_syntax() {
        let components = [
            Component {
                name: "a".into(),
                version: "1.0.0".into(),
                license: "MIT".into(),
                source: "https://a.invalid".into(),
            },
            Component {
                name: "longer-name".into(),
                version: "2".into(),
                license: "MIT AND Unicode-3.0".into(),
                source: String::new(),
            },
        ];
        let lines: Vec<String> = table(&components).lines().map(str::to_owned).collect();
        assert_eq!(lines[0], "| Component   | Version | License             | Source            |");
        assert_eq!(lines[1], "| ----------- | ------- | ------------------- | ----------------- |");
        assert_eq!(lines[2], "| a           | 1.0.0   | MIT                 | https://a.invalid |");
        // 最後一欄是空的時，行尾不留空白。
        assert_eq!(lines[3], "| longer-name | 2       | MIT AND Unicode-3.0 |                   |");
    }

    #[test]
    fn between_finds_the_marked_part() {
        assert_eq!(between("版本 | commit `abc123`（日期）", "commit `", "`"), Some("abc123"));
        assert_eq!(between("channel = \"1.2.3\"\n", "channel = \"", "\""), Some("1.2.3"));
        assert_eq!(between("沒有", "commit `", "`"), None);
        assert_eq!(between("commit ``", "commit `", "`"), None);
    }

    #[test]
    fn the_two_microsoft_runtime_libraries_are_listed_with_their_own_terms() {
        let (components, notices) = manual_entries(&crate::workspace_root()).unwrap();
        let source_of = |name: &str| components.iter().find(|c| c.name == name).map(|c| c.source.as_str());
        // Visual C++ 執行階段屬於 Visual Studio，Universal C Runtime 屬於 Windows SDK，兩者的條款不同。
        let visual_studio = "https://visualstudio.microsoft.com/license-terms/";
        let windows_sdk = "https://learn.microsoft.com/legal/windows-sdk/license";
        assert_eq!(source_of("Microsoft Visual C++ runtime"), Some(visual_studio));
        assert_eq!(source_of("Universal C Runtime (UCRT)"), Some(windows_sdk));
        let notice = notices
            .iter()
            .find(|notice| notice.title == "Microsoft C and C++ runtime libraries")
            .expect("兩個執行階段共用一段聲明");
        assert_eq!(notice.used_by, ["Microsoft Visual C++ runtime", "Universal C Runtime (UCRT)"]);
        // 聲明裡要各自寫出適用的條款。
        assert!(notice.text.contains(visual_studio));
        assert!(notice.text.contains(windows_sdk));
        // 人工維護的這幾列本身就要放得下；加上套件之後的整張表由 `generate` 檢查。
        assert!(check_table_width(&table(&components)).is_ok());
    }

    #[test]
    fn a_table_wider_than_the_licenses_window_is_rejected() {
        let fits = "|".repeat(TABLE_MAX_COLUMNS);
        let too_wide = "|".repeat(TABLE_MAX_COLUMNS + 1);
        assert!(check_table_width(&fits).is_ok());
        assert!(check_table_width(&format!("{fits}\n{fits}")).is_ok());
        let problem = check_table_width(&format!("{fits}\n{too_wide}")).unwrap_err();
        assert!(problem.contains(&(TABLE_MAX_COLUMNS + 1).to_string()), "{problem}");
        assert!(check_table_width("").is_ok());
    }

    #[test]
    fn licenses_come_out_in_the_listed_order() {
        assert!(license_rank("MIT") < license_rank("Unicode-3.0"));
        assert_eq!(license_title("Unicode-3.0"), "Unicode License v3");
        assert_eq!(license_title("Something-Else"), "Something-Else");
    }
}
