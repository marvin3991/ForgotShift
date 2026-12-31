//! 還原快捷鍵的文字表示法，例如 `Ctrl+Alt+U`。
//!
//! 設定檔裡存的是這種文字，設定頁和提示框也用它顯示。

use forgotshift_state::key::{Hotkey, Modifiers, vk};

/// F1 與 F12 的虛擬鍵碼，取自 Microsoft 的 Virtual-Key Codes 表
/// （<https://learn.microsoft.com/en-us/windows/win32/inputdev/virtual-key-codes>）。
const VK_F1: u32 = 0x70;
const VK_F12: u32 = 0x7B;
const VK_F4: u32 = VK_F1 + 3;

const SEPARATOR: char = '+';

/// 主鍵的名稱。只接受字母、數字和 F1 到 F12，其他鍵不能當快捷鍵。
pub fn key_name(vk_code: u32) -> Option<String> {
    match vk_code {
        vk::A..=vk::Z => char::from_u32('A' as u32 + (vk_code - vk::A)).map(String::from),
        vk::DIGIT_0..=vk::DIGIT_9 => char::from_u32('0' as u32 + (vk_code - vk::DIGIT_0)).map(String::from),
        VK_F1..=VK_F12 => Some(format!("F{}", vk_code - VK_F1 + 1)),
        _ => None,
    }
}

fn key_code(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    let mut chars = upper.chars();
    match (chars.next(), chars.as_str()) {
        (Some(c @ 'A'..='Z'), "") => Some(vk::A + (c as u32 - 'A' as u32)),
        (Some(c @ '0'..='9'), "") => Some(vk::DIGIT_0 + (c as u32 - '0' as u32)),
        (Some('F'), digits) => {
            let number: u32 = digits.parse().ok()?;
            // 拒絕 `F01` 這種寫法，存回去時才會和讀進來的相同。
            let canonical = number.to_string() == digits;
            (canonical && (1..=VK_F12 - VK_F1 + 1).contains(&number)).then(|| VK_F1 + number - 1)
        }
        _ => None,
    }
}

/// 這組快捷鍵能不能用。
///
/// 一定要有 Ctrl 或 Alt：只有 Shift 加字母等於打大寫，會吃掉正常的打字。
/// 不接受 Win 鍵：Windows 把含 Win 鍵的組合保留給系統
/// （<https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey>）。
///
/// 不接受 Alt+F4：它是 Windows 關閉視窗的組合鍵。登記成全系統的快捷鍵之後，所有程式都不能再用它關視窗。
pub fn is_acceptable(hotkey: &Hotkey) -> bool {
    let alt_f4 = hotkey.vk_code == VK_F4 && hotkey.mods.alt && !hotkey.mods.ctrl && !hotkey.mods.shift;
    (hotkey.mods.ctrl || hotkey.mods.alt) && !hotkey.mods.win && !alt_f4 && key_name(hotkey.vk_code).is_some()
}

/// 轉成文字，例如 `Ctrl+Alt+U`。不能用的組合（見 [`is_acceptable`]）回傳 `None`：
/// 文字裡沒有 Win 鍵，含 Win 鍵的組合如果照轉，會變成另一組快捷鍵。
pub fn format(hotkey: &Hotkey) -> Option<String> {
    if !is_acceptable(hotkey) {
        return None;
    }
    let key = key_name(hotkey.vk_code)?;
    let mods = [(hotkey.mods.ctrl, "Ctrl"), (hotkey.mods.alt, "Alt"), (hotkey.mods.shift, "Shift")];
    let mut parts: Vec<&str> = mods.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
    parts.push(&key);
    Some(parts.join(&SEPARATOR.to_string()))
}

/// 從文字讀回來。不分大小寫，修飾鍵的順序不限；寫錯、重複或不能用的組合回傳 `None`。
pub fn parse(text: &str) -> Option<Hotkey> {
    let mut mods = Modifiers::NONE;
    let mut key = None;
    for part in text.split(SEPARATOR).map(str::trim) {
        let flag = match part.to_ascii_lowercase().as_str() {
            "ctrl" => &mut mods.ctrl,
            "alt" => &mut mods.alt,
            "shift" => &mut mods.shift,
            _ => {
                if key.replace(key_code(part)?).is_some() {
                    return None;
                }
                continue;
            }
        };
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    let hotkey = Hotkey { vk_code: key?, mods };
    is_acceptable(&hotkey).then_some(hotkey)
}

/// 預設還原快捷鍵的文字（`Ctrl+Alt+U`）。
pub fn default_text() -> String {
    format(&Hotkey::DEFAULT_UNDO).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hotkey(vk_code: u32, ctrl: bool, alt: bool, shift: bool) -> Hotkey {
        Hotkey { vk_code, mods: Modifiers { shift, ctrl, alt, win: false } }
    }

    #[test]
    fn a_combination_that_cannot_be_used_has_no_text() {
        // 設定頁用轉成文字的結果判斷按下的組合能不能用。含 Win 鍵的不能默默變成另一組。
        let with_win = Hotkey { vk_code: vk::U, mods: Modifiers { ctrl: true, win: true, ..Modifiers::NONE } };
        assert_eq!(format(&with_win), None);
        // 沒有 Ctrl 也沒有 Alt 的會吃掉正常的打字。
        assert_eq!(format(&hotkey(vk::U, false, false, false)), None);
        assert_eq!(format(&hotkey(vk::U, false, false, true)), None);
    }

    #[test]
    fn alt_f4_cannot_become_the_undo_hotkey() {
        // 設定頁等新快捷鍵時，使用者按 Alt+F4 是想關視窗。登記成全系統的快捷鍵的話，之後所有程式都不能用它關視窗。
        let alt_f4 = hotkey(VK_F4, false, true, false);
        assert!(!is_acceptable(&alt_f4));
        assert_eq!(format(&alt_f4), None);
        assert_eq!(parse("Alt+F4"), None);
        // 多一個修飾鍵就是另一組，可以用。
        assert!(is_acceptable(&hotkey(VK_F4, true, true, false)));
        assert!(is_acceptable(&hotkey(VK_F4, false, true, true)));
    }

    #[test]
    fn the_default_is_the_one_in_the_spec() {
        assert_eq!(default_text(), "Ctrl+Alt+U");
        assert_eq!(parse("Ctrl+Alt+U"), Some(Hotkey::DEFAULT_UNDO));
    }

    #[test]
    fn every_usable_key_survives_a_round_trip() {
        let keys = (vk::A..=vk::Z).chain(vk::DIGIT_0..=vk::DIGIT_9).chain(VK_F1..=VK_F12);
        let mut count = 0;
        for vk_code in keys {
            for (ctrl, alt, shift) in
                [(true, false, false), (false, true, true), (true, true, false), (true, true, true)]
            {
                let original = hotkey(vk_code, ctrl, alt, shift);
                let text = format(&original).unwrap();
                assert_eq!(parse(&text), Some(original), "{text}");
                count += 1;
            }
        }
        // 26 個字母、10 個數字、12 個功能鍵，各 4 種修飾鍵組合。
        assert_eq!(count, (26 + 10 + 12) * 4);
    }

    #[test]
    fn parsing_ignores_case_order_and_spaces() {
        assert_eq!(parse(" alt + CTRL + u "), Some(Hotkey::DEFAULT_UNDO));
        assert_eq!(parse("shift+ctrl+f12"), Some(hotkey(VK_F12, true, false, true)));
    }

    #[test]
    fn unusable_combinations_are_rejected() {
        for text in [
            "",
            "U",
            "Shift+U",
            "Ctrl",
            "Ctrl+Alt",
            "Ctrl+Ctrl+U",
            "Ctrl+U+K",
            "Ctrl+F13",
            "Ctrl+F0",
            "Ctrl+F01",
            "Ctrl+Enter",
            "Win+U",
            "Ctrl+Win+U",
            "Ctrl++U",
            "Ctrl+Ｕ",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_hotkey_needs_ctrl_or_alt_and_never_win() {
        assert!(is_acceptable(&hotkey(vk::U, true, false, false)));
        assert!(is_acceptable(&hotkey(vk::U, false, true, false)));
        assert!(!is_acceptable(&hotkey(vk::U, false, false, true)));
        assert!(!is_acceptable(&hotkey(vk::RETURN, true, true, false)));
        let with_win = Hotkey { vk_code: vk::U, mods: Modifiers { shift: false, ctrl: true, alt: false, win: true } };
        assert!(!is_acceptable(&with_win));
        assert_eq!(format(&hotkey(vk::RETURN, true, false, false)), None);
    }
}
