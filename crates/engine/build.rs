//! 建置時把小麥注音的 `data.txt` 轉成精簡格式，放進 `OUT_DIR/dict.bin`，再由程式庫包進執行檔。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::{env, fs};

#[allow(dead_code)]
#[path = "src/syllable.rs"]
mod syllable;

#[allow(dead_code)]
#[path = "src/dict_format.rs"]
mod dict_format;

#[allow(dead_code)]
#[path = "src/source_data.rs"]
mod source_data;

/// 上游詞庫相對於這個 crate 的位置。
const SOURCE_PATH: &str = "../../vendor/mcbopomofo/data.txt";

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo 會設定 CARGO_MANIFEST_DIR"));
    let source = manifest_dir.join(SOURCE_PATH);
    println!("cargo::rerun-if-changed={}", source.display());
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src/syllable.rs");
    println!("cargo::rerun-if-changed=src/dict_format.rs");
    println!("cargo::rerun-if-changed=src/source_data.rs");

    let text =
        fs::read_to_string(&source).unwrap_or_else(|error| panic!("讀不到詞庫來源 {}：{error}", source.display()));

    let mut entries = Vec::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        match source_data::parse_line(line) {
            Ok(entry) => entries.push(entry),
            Err(reason) => *skipped.entry(format!("{reason:?}")).or_default() += 1,
        }
    }
    assert!(!entries.is_empty(), "詞庫來源 {} 沒有任何可用的詞條", source.display());

    let accepted = entries.len();
    let blob = dict_format::build_blob(entries);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("cargo 會設定 OUT_DIR"));
    fs::write(out_dir.join("dict.bin"), &blob).expect("寫入 dict.bin 失敗");

    // 統計資料寫成文字檔，方便建置後核對，不影響程式行為。
    let mut report = format!("accepted {accepted}\nbytes {}\n", blob.len());
    for (reason, count) in &skipped {
        report.push_str(&format!("skipped {reason} {count}\n"));
    }
    fs::write(out_dir.join("dict-report.txt"), report).expect("寫入 dict-report.txt 失敗");
}
