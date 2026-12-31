//! 診斷工具：顯示程式對「現在正在打字的地方」的判斷，給實測輸入法狀態（S2）和游標位置用。
//!
//! 只查詢，不送任何按鍵，也不寫任何檔案。顯示的是程式的執行檔名稱、輸入法狀態和游標座標；
//! 不讀視窗標題，也不讀輸入的內容。
//!
//! ```text
//! cargo run -p forgotshift-platform --example probe -- [秒數]
//! ```
//!
//! 執行後切到要測的程式、切換輸入法，判斷每改變一次就印一行。預設 60 秒後結束。

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("這個工具只能在 Windows 上執行。");
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    windows_main::run()
}

#[cfg(windows)]
mod windows_main {
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use forgotshift_platform::{
        Focus, Keyboard, PasswordPropertyCheck, Prober, input_mode, is_fullscreen, keyboard, process_file_name,
        read_ime,
    };
    use forgotshift_state::InputMode;

    /// 沒有指定時執行幾秒。
    const DEFAULT_SECONDS: u64 = 60;
    /// 最長可以執行幾秒（一小時），避免忘記關。
    const MAX_SECONDS: u64 = 3_600;
    /// 每隔多久查一次。
    const POLL_MS: u64 = 250;

    fn yes_no(value: bool) -> &'static str {
        if value { "是" } else { "否" }
    }

    fn number(value: Option<usize>) -> String {
        value.map_or_else(|| "查不到".to_owned(), |value| format!("0x{value:X}"))
    }

    /// 回傳（判斷的內容，游標座標）。分開是因為打字時座標一直變，只有判斷改變才需要印新的一行。
    fn describe(prober: &Prober, check: &PasswordPropertyCheck, focus: Focus) -> (String, String) {
        let name = process_file_name(focus.process).unwrap_or_else(|| "（查不到程式名稱）".to_owned());
        let keyboard = match keyboard(&focus) {
            Keyboard::English => "英文鍵盤",
            Keyboard::TraditionalChinese => "中文（台灣）輸入法",
            Keyboard::Other => "其他語言",
        };
        let mode = match input_mode(&focus) {
            InputMode::English => "英文，會偵測",
            InputMode::Chinese => "中文，不偵測",
            InputMode::Unknown => "無法判斷，當成中文，不偵測",
        };
        let reading = read_ime(&focus);
        let probe = prober.probe(focus);
        let password = match probe {
            Some(probe) if focus.has_password_style() || probe.password == Some(true) => "是",
            Some(probe) if probe.password.is_none() => "查不出來，當成可能是，不會顯示提示",
            Some(_) => "否",
            None if focus.has_password_style() => "是",
            None => "查詢逾時",
        };
        // 對方有沒有提供「是不是密碼欄」這個屬性。沒有提供時，上面的「否」其實是系統給的預設值。
        let provided = match check.supported() {
            Some(true) => "有提供",
            Some(false) => "沒有提供",
            None => "查不出來",
        };
        let (source, position) = match probe.map(|probe| probe.caret) {
            Some(Some((rect, source))) => {
                (format!("{source:?}"), format!("({}, {})-({}, {})", rect.left, rect.top, rect.right, rect.bottom))
            }
            Some(None) => ("查不到，不會顯示提示".to_owned(), String::new()),
            None => ("查詢逾時".to_owned(), String::new()),
        };
        let verdict = format!(
            "{name}｜{keyboard}｜判斷：{mode}｜語言 0x{:04X}、轉換模式 {}、開啟狀態 {}｜全螢幕或簡報 {}｜密碼欄 {password}｜密碼欄屬性 {provided}｜游標來源 {source}",
            reading.language,
            number(reading.conversion_mode),
            number(reading.open_status),
            yes_no(is_fullscreen()),
        );
        (verdict, position)
    }

    pub fn run() -> ExitCode {
        let seconds = match std::env::args().nth(1) {
            None => DEFAULT_SECONDS,
            Some(text) => match text.parse::<u64>() {
                Ok(seconds) if (1..=MAX_SECONDS).contains(&seconds) => seconds,
                _ => {
                    eprintln!("用法：probe [秒數]，秒數是 1 到 {MAX_SECONDS} 的整數，預設 {DEFAULT_SECONDS}。");
                    return ExitCode::FAILURE;
                }
            },
        };
        let Some(prober) = Prober::spawn(|| {}) else {
            eprintln!("查詢用的執行緒無法啟動。");
            return ExitCode::FAILURE;
        };
        let check = PasswordPropertyCheck::new();
        println!("執行 {seconds} 秒。切到要測的程式、切換輸入法，判斷每改變一次印一行。只查詢，不送按鍵。");
        let start = Instant::now();
        let end = start + Duration::from_secs(seconds);
        let mut last = String::new();
        while Instant::now() < end {
            let (verdict, position) = match Focus::current() {
                Some(focus) => describe(&prober, &check, focus),
                None => ("沒有前景視窗".to_owned(), String::new()),
            };
            if verdict != last {
                println!("{:>7.1} 秒｜{verdict} {position}", start.elapsed().as_secs_f64());
                last = verdict;
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
        ExitCode::SUCCESS
    }
}
