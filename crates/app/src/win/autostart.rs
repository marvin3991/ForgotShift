//! 開機自動啟動。
//!
//! 做法是在目前使用者的登錄檔 `Run` 機碼底下放一個值，內容是本程式的完整路徑。
//! 只影響目前的使用者，不需要系統管理員權限。只有使用者在設定裡勾選或取消時才會寫入。

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

use super::util::{from_wide, wide};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("ForgotShift");
/// 讀登錄值用的緩衝區大小（UTF-16 字元數）。Windows 的長路徑上限是 32,767 個字元，再加上引號和結尾。
const VALUE_CAPACITY: usize = 32_770;

/// 目前的登記狀態。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// 沒有登記。
    Off,
    /// 登記的就是現在執行的這個檔案。
    On,
    /// 有登記，但指向別的位置（例如程式被搬動過）。
    Elsewhere,
}

/// 登記在登錄檔裡的指令：加了引號的執行檔完整路徑。取不到路徑時回傳 `None`。
fn command() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", path.to_str()?))
}

fn read() -> Result<Option<String>, u32> {
    let mut buffer = vec![0u16; VALUE_CAPACITY];
    // 緩衝區大小以位元組計，遠小於 u32 的上限。
    let mut size = (buffer.len() * size_of::<u16>()) as u32;
    // SAFETY：機碼與值的名稱是以 0 結尾的字串常數；`buffer` 與 `size` 在呼叫期間有效，`size` 是緩衝區的位元組數。
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    match result {
        ERROR_SUCCESS => Ok(Some(from_wide(&buffer))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        other => Err(other.0),
    }
}

/// 查詢目前的狀態。讀不到登錄檔時回傳 Windows 的錯誤代碼。
pub fn state() -> Result<State, u32> {
    Ok(match (read()?, command()) {
        (None, _) => State::Off,
        // Windows 的路徑不分大小寫。
        (Some(registered), Some(mine)) if registered.eq_ignore_ascii_case(&mine) => State::On,
        (Some(_), _) => State::Elsewhere,
    })
}

/// 登記或取消。失敗時回傳 Windows 的錯誤代碼。
pub fn set(enabled: bool) -> Result<(), u32> {
    let result = if enabled {
        // 取不到自己的路徑（理論上不會發生）時當作找不到檔案。
        let command = wide(&command().ok_or(ERROR_FILE_NOT_FOUND.0)?);
        // 含結尾 0 的位元組數。路徑長度有上限，不會超過 u32。
        let bytes = (command.len() * size_of::<u16>()) as u32;
        // SAFETY：名稱是以 0 結尾的字串常數；`command` 在呼叫期間有效，`bytes` 是它的位元組數。
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME, REG_SZ.0, Some(command.as_ptr().cast()), bytes)
        }
    } else {
        // SAFETY：名稱是以 0 結尾的字串常數。
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME) }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        // 要取消的值本來就不存在：結果就是使用者要的狀態。
        ERROR_FILE_NOT_FOUND if !enabled => Ok(()),
        other => Err(other.0),
    }
}
