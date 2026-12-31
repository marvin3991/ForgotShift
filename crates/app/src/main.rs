//! ForgotShift 的進入點。實際的程式在 `forgotshift_app` 裡。

// 不開主控台視窗：這是常駐在系統匣的程式。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use forgotshift_app::{cli, win};

    let code = match cli::parse(std::env::args_os().skip(1)) {
        Ok(options) => win::run(&options),
        Err(problem) => win::usage_error(&problem),
    };
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ForgotShift 只能在 Windows 上執行。");
    std::process::exit(1);
}
