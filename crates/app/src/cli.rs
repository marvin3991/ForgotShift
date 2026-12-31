//! 命令列參數。
//!
//! 一般使用不需要任何參數。這些參數是給測試和檢查版面用的：
//!
//! - `--data-dir <資料夾>`：設定、不提示清單和記錄檔都放在這個資料夾，不碰使用者的 `%APPDATA%`。
//! - `--self-test`：照常啟動，確認各部分都能建立，約一秒半後自動結束。
//! - `--render <畫面> <檔案.bmp>`：把某個設定畫面畫成圖檔後結束，不啟動鍵盤偵測，也不顯示任何視窗。
//! - `--dpi <數值>`：搭配 `--render`，指定用哪個解析度排版（96 是 100%，144 是 150%）。
//! - `--accept-simulated-keys`：測試模式。其他程式送出的模擬按鍵也當成使用者打的字，
//!   讓自動化工具可以代替人打字測試。平常不列入偵測，所以只能用這個參數開啟，不會存進設定。

use std::ffi::OsString;
use std::path::PathBuf;

/// `--render` 可以畫的畫面。
pub const VIEWS: [&str; 8] =
    ["general", "apps", "phrases", "nohint", "about", "about-license", "licenses", "first-run"];

/// `--dpi` 接受的範圍：100% 到 500%（Windows 的縮放比例上限）。
pub const DPI_RANGE: std::ops::RangeInclusive<u32> = 96..=480;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    SelfTest,
    Render { view: String, output: PathBuf, dpi: Option<u32> },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Options {
    pub data_dir: Option<PathBuf>,
    pub mode: Mode,
    /// 測試模式：其他程式送出的模擬按鍵也列入偵測。
    pub accept_simulated_keys: bool,
}

/// 解析命令列（不含程式自己的名稱）。看不懂的參數回傳說明文字，不會猜測使用者的意思。
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let mut data_dir = None;
    let mut self_test = false;
    let mut accept_simulated_keys = false;
    let mut render = None;
    let mut dpi = None;
    // 後面接的是另一個參數（`--` 開頭）時，表示這一個的內容忘了給，不能把它當成內容。
    let value = |args: &mut dyn Iterator<Item = OsString>, name: &str| {
        args.next()
            .filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with("--"))
            .ok_or_else(|| format!("{name} 後面少了內容"))
    };
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => data_dir = Some(PathBuf::from(value(&mut args, "--data-dir")?)),
            Some("--self-test") => self_test = true,
            Some("--accept-simulated-keys") => accept_simulated_keys = true,
            Some("--render") => {
                let view = value(&mut args, "--render")?.to_string_lossy().into_owned();
                if !VIEWS.contains(&view.as_str()) {
                    return Err(format!("沒有「{view}」這個畫面。可以用的有：{}", VIEWS.join("、")));
                }
                let output = PathBuf::from(value(&mut args, "--render 的畫面名稱")?);
                render = Some((view, output));
            }
            Some("--dpi") => {
                let text = value(&mut args, "--dpi")?;
                let number = text.to_str().and_then(|text| text.parse::<u32>().ok());
                dpi =
                    Some(number.filter(|number| DPI_RANGE.contains(number)).ok_or_else(|| {
                        format!("--dpi 要是 {} 到 {} 之間的整數", DPI_RANGE.start(), DPI_RANGE.end())
                    })?);
            }
            _ => return Err(format!("不認識的參數：{}", arg.to_string_lossy())),
        }
    }
    let mode = match (render, self_test) {
        (Some(_), true) => return Err("--render 和 --self-test 不能一起用".to_owned()),
        (Some(_), false) if accept_simulated_keys => {
            return Err("--render 不啟動鍵盤偵測，不能和 --accept-simulated-keys 一起用".to_owned());
        }
        (Some((view, output)), false) => Mode::Render { view, output, dpi },
        (None, _) if dpi.is_some() => return Err("--dpi 要搭配 --render".to_owned()),
        (None, true) => Mode::SelfTest,
        (None, false) => Mode::Normal,
    };
    Ok(Options { data_dir, mode, accept_simulated_keys })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Options, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn no_arguments_means_a_normal_start() {
        assert_eq!(run(&[]), Ok(Options { data_dir: None, mode: Mode::Normal, accept_simulated_keys: false }));
    }

    #[test]
    fn simulated_keys_are_only_accepted_when_asked_for() {
        assert!(!run(&["--data-dir", "x"]).unwrap().accept_simulated_keys);
        for args in [&["--accept-simulated-keys"][..], &["--data-dir", "x", "--accept-simulated-keys"]] {
            let options = run(args).unwrap();
            assert!(options.accept_simulated_keys);
            assert_eq!(options.mode, Mode::Normal);
        }
        assert!(run(&["--accept-simulated-keys", "--self-test"]).unwrap().accept_simulated_keys);
    }

    #[test]
    fn the_data_folder_can_be_moved() {
        let options = run(&["--data-dir", r"C:\temp\fs"]).unwrap();
        assert_eq!(options.data_dir, Some(PathBuf::from(r"C:\temp\fs")));
        assert_eq!(options.mode, Mode::Normal);
    }

    #[test]
    fn the_self_test_can_be_combined_with_a_data_folder_in_any_order() {
        for args in [["--self-test", "--data-dir", "x"], ["--data-dir", "x", "--self-test"]] {
            let options = run(&args).unwrap();
            assert_eq!(options.mode, Mode::SelfTest);
            assert_eq!(options.data_dir, Some(PathBuf::from("x")));
        }
    }

    #[test]
    fn rendering_takes_a_view_a_file_and_an_optional_dpi() {
        let options = run(&["--render", "about", "out.bmp"]).unwrap();
        assert_eq!(
            options.mode,
            Mode::Render { view: "about".to_owned(), output: PathBuf::from("out.bmp"), dpi: None }
        );
        let options = run(&["--dpi", "144", "--render", "first-run", "a.bmp"]).unwrap();
        assert_eq!(
            options.mode,
            Mode::Render { view: "first-run".to_owned(), output: PathBuf::from("a.bmp"), dpi: Some(144) }
        );
    }

    #[test]
    fn every_listed_view_is_accepted() {
        for view in VIEWS {
            assert!(run(&["--render", view, "x.bmp"]).is_ok(), "{view}");
        }
    }

    #[test]
    fn mistakes_are_reported_instead_of_guessed() {
        for args in [
            &["--data-dir"][..],
            &["--data-dir", ""],
            &["--render"],
            &["--render", "about"],
            &["--render", "nowhere", "x.bmp"],
            &["--dpi", "144"],
            &["--dpi", "abc", "--render", "about", "x.bmp"],
            &["--dpi", "95", "--render", "about", "x.bmp"],
            &["--dpi", "481", "--render", "about", "x.bmp"],
            &["--render", "about", "x.bmp", "--self-test"],
            &["--render", "about", "x.bmp", "--accept-simulated-keys"],
            &["--unknown"],
            &["settings"],
        ] {
            assert!(run(args).is_err(), "{args:?} 應該被拒絕");
        }
    }

    #[test]
    fn the_dpi_limits_themselves_are_allowed() {
        for dpi in ["96", "480"] {
            assert!(run(&["--dpi", dpi, "--render", "about", "x.bmp"]).is_ok());
        }
    }

    #[test]
    fn a_forgotten_value_does_not_swallow_the_next_option() {
        // `--data-dir` 後面忘了給資料夾：不能把下一個參數當成資料夾名稱，照著建立一個叫 `--self-test` 的資料夾。
        assert!(run(&["--data-dir", "--self-test"]).is_err());
        assert!(run(&["--render", "about", "--dpi", "144"]).is_err());
        assert!(run(&["--render", "--dpi", "144"]).is_err());
    }
}
