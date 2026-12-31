//! 專案的維護工具。不會包進 ForgotShift.exe。
//!
//! ```text
//! cargo run -p xtask -- notices            重新產生 THIRD-PARTY-NOTICES.md
//! cargo run -p xtask -- notices --check    只比對，內容不同就失敗（CI 用）
//! cargo run -p xtask -- no-network         檢查相依套件裡沒有網路相關套件
//! cargo run -p xtask -- imports <exe>      檢查 exe 引用的系統程式庫
//! cargo run -p xtask -- package <exe> <資料夾>   檢查 exe 並收集發行要附的檔案（自己建置自己用時加 --local）
//! cargo run -p xtask -- release-tag <tag>  確認 tag 是 v 加三段數字，而且和主程式的版本一致（發行流程用）
//! ```

mod imports;
mod network;
mod notices;
mod package;
mod release;
mod sha256;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "用法：cargo run -p xtask -- <notices [--check] | no-network | imports <exe 路徑> | package <exe 路徑> <輸出資料夾> [--local] | release-tag <tag>>";

/// repo 的根目錄。這個 crate 固定放在 `crates/xtask`。
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// 執行 cargo 的子指令並取回標準輸出。失敗時把錯誤輸出一起放進錯誤訊息。
fn cargo_output(root: &Path, args: &[&str]) -> Result<String, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("無法執行 cargo {}：{error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!("cargo {} 失敗：\n{}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim_end()));
    }
    String::from_utf8(output.stdout).map_err(|_| format!("cargo {} 的輸出不是 UTF-8", args.join(" ")))
}

fn run(args: &[String]) -> Result<(), String> {
    let root = workspace_root();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["notices"] => notices::write(&root),
        ["notices", "--check"] => notices::check(&root),
        ["no-network"] => network::check(&root),
        ["imports", exe] => imports::check(Path::new(exe)),
        ["package", exe, out_dir] => package::run(&root, Path::new(exe), Path::new(out_dir), false),
        ["package", exe, out_dir, "--local"] => package::run(&root, Path::new(exe), Path::new(out_dir), true),
        ["release-tag", tag] => release::check(&root, tag),
        _ => Err(USAGE.to_owned()),
    }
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
