//! 送出模擬按鍵。
//!
//! 所有按鍵都帶 [`INJECT_SIGNATURE`]，鍵盤攔截看到就略過，不會自己觸發自己。

use std::thread::sleep;
use std::time::Duration;

use forgotshift_hook::INJECT_SIGNATURE;
use forgotshift_state::key::{vk, vk_for_plain_char};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};

use crate::timing::BACKSPACE_GAP_MS;

fn input(virtual_key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(virtual_key),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECT_SIGNATURE,
            },
        },
    }
}

/// 一個實體按鍵的按下與放開。
fn push_key(inputs: &mut Vec<INPUT>, virtual_key: u32) {
    // 虛擬鍵碼都在一個位元組以內。
    let virtual_key = virtual_key as u16;
    // 有些程式和輸入法看的是掃描碼，所以一併填上。掃描碼只有低 16 位元有意義。
    // SAFETY：接受任何數值，查不到時回傳 0。
    let scan = unsafe { MapVirtualKeyW(u32::from(virtual_key), MAPVK_VK_TO_VSC) } as u16;
    inputs.push(input(virtual_key, scan, KEYBD_EVENT_FLAGS(0)));
    inputs.push(input(virtual_key, scan, KEYEVENTF_KEYUP));
}

/// 把整批按鍵一次交給系統，中途不會被使用者的按鍵插隊。回傳是否全部送出。
fn send(inputs: &[INPUT]) -> bool {
    if inputs.is_empty() {
        return true;
    }
    // INPUT 的大小遠小於 i32 的上限。
    let size = size_of::<INPUT>() as i32;
    // SAFETY：`inputs` 是完整初始化的 INPUT 陣列，`size` 是單一元素的大小。
    let sent = unsafe { SendInput(inputs, size) };
    sent as usize == inputs.len()
}

/// [`replace_text`] 的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Replaced {
    /// 全部送出。
    Done,
    /// 還沒送任何按鍵，`proceed` 就不答應了：畫面上的文字沒有變。
    Untouched,
    /// 送到一半被 `proceed` 擋下，或有按鍵送不出去：畫面上的文字狀態不明，可能已經刪掉一部分。
    Interrupted,
}

/// 刪字再送出文字的流程。和實際怎麼送鍵分開，才測得到中途停下的每一種情況。
///
/// 每送一次之前都先問 `proceed`；`backspace` 送一個 Backspace，`text` 送出整段文字，都回傳有沒有送成功。
fn replace_with(
    delete_count: usize,
    has_text: bool,
    proceed: &dyn Fn() -> bool,
    backspace: &mut dyn FnMut() -> bool,
    text: &mut dyn FnMut() -> bool,
) -> Replaced {
    let refused = |deleted: usize| if deleted == 0 { Replaced::Untouched } else { Replaced::Interrupted };
    for deleted in 0..delete_count {
        if !proceed() {
            return refused(deleted);
        }
        if !backspace() {
            return Replaced::Interrupted;
        }
    }
    if has_text {
        if !proceed() {
            return refused(delete_count);
        }
        if !text() {
            return Replaced::Interrupted;
        }
    }
    Replaced::Done
}

/// 刪掉游標前的 `delete_count` 個字，再以 Unicode 方式送出 `text`。
///
/// Backspace 一個一個送，每個之後等 [`BACKSPACE_GAP_MS`]：整批送出時有些程式會漏掉其中幾個。
/// 文字仍然整批送出。這段期間使用者的按鍵由鍵盤攔截暫存，不會插進來。
///
/// 每送一個 Backspace 之前、送出文字之前都先問 `proceed`，它答 `false` 就停在那裡：
/// 逐一刪字要花一段時間（32 個字約 0.3 秒），這段時間使用者可能已經點到別的地方，
/// 繼續送的話，剩下的 Backspace 和文字會落在新的位置。滑鼠點擊不會被鍵盤攔截暫存，所以只能每次都確認。
pub fn replace_text(delete_count: usize, text: &str, proceed: &dyn Fn() -> bool) -> Replaced {
    let mut backspace = Vec::with_capacity(2);
    push_key(&mut backspace, vk::BACK);
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        inputs.push(input(0, unit, KEYEVENTF_UNICODE));
        inputs.push(input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    let mut send_backspace = || {
        let sent = send(&backspace);
        if sent {
            sleep(Duration::from_millis(BACKSPACE_GAP_MS));
        }
        sent
    };
    replace_with(delete_count, !inputs.is_empty(), proceed, &mut send_backspace, &mut || send(&inputs))
}

/// 照實體按鍵的方式重打一串字元，讓輸入法接著組字。
///
/// 只接受不用按 Shift 就打得出來的字元；有任何一個不是就整串不送，回傳 `false`。
pub fn type_keys(chars: &str) -> bool {
    let mut inputs = Vec::with_capacity(chars.len() * 2);
    for c in chars.chars() {
        let Some(virtual_key) = vk_for_plain_char(c) else { return false };
        push_key(&mut inputs, virtual_key);
    }
    send(&inputs)
}

/// 單獨按一下左 Shift：微軟注音預設的中英切換鍵。
pub fn tap_shift() -> bool {
    let mut inputs = Vec::with_capacity(2);
    push_key(&mut inputs, vk::LSHIFT);
    send(&inputs)
}

/// 修飾鍵的虛擬鍵碼：左右的 Shift、Ctrl、Alt、Win。
const MODIFIER_KEYS: [u32; 8] =
    [vk::LSHIFT, vk::RSHIFT, vk::LCONTROL, vk::RCONTROL, vk::LMENU, vk::RMENU, vk::LWIN, vk::RWIN];

fn is_down(virtual_key: u32) -> bool {
    // SAFETY：接受任何數值。最高位元表示按著。虛擬鍵碼都在一個位元組以內。
    unsafe { GetAsyncKeyState(virtual_key as i32) < 0 }
}

/// 使用者現在是否按著任何修飾鍵（轉換前要確認 Shift 已經放開）。
///
/// Ctrl、Alt、Win 也一併檢查：按著它們送 Backspace 會變成別的指令，例如 Ctrl+Backspace 會刪掉整個詞。
pub fn modifiers_are_down() -> bool {
    MODIFIER_KEYS.into_iter().any(is_down)
}

/// 替使用者放開還按著的修飾鍵，回傳是否全部送出。
///
/// 還原快捷鍵本身就含修飾鍵，使用者的手指通常還沒離開。先讓系統認為它們已經放開，
/// 接下來送的 Backspace 和文字才不會變成組合鍵。使用者之後真的放開時，多出來的放開事件沒有作用。
pub fn release_modifiers() -> bool {
    let mut inputs = Vec::new();
    for virtual_key in MODIFIER_KEYS.into_iter().filter(|&key| is_down(key)) {
        // 虛擬鍵碼都在一個位元組以內。掃描碼只有低 16 位元有意義。
        // SAFETY：接受任何數值，查不到時回傳 0。
        let scan = unsafe { MapVirtualKeyW(virtual_key, MAPVK_VK_TO_VSC) } as u16;
        // 右邊的 Ctrl、Alt 和兩個 Win 鍵是延伸鍵，要標示出來，看掃描碼的程式才分得出左右。
        let extended = matches!(virtual_key, vk::RCONTROL | vk::RMENU | vk::LWIN | vk::RWIN);
        let flags = if extended { KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_KEYUP };
        inputs.push(input(virtual_key as u16, scan, flags));
    }
    send(&inputs)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// 跑一次流程。`allowed` 是 `proceed` 會答應幾次；`failing` 是第幾次送鍵（從 0 算）送不出去。
    /// 回傳結果與實際送出的內容：`B` 是一個 Backspace，`T` 是整段文字。
    fn run(delete_count: usize, has_text: bool, allowed: usize, failing: Option<usize>) -> (Replaced, String) {
        let asked = Cell::new(0);
        let sent = RefCell::new(String::new());
        let attempts = Cell::new(0);
        let proceed = || {
            asked.set(asked.get() + 1);
            asked.get() <= allowed
        };
        let attempt = |mark: char| {
            let index = attempts.get();
            attempts.set(index + 1);
            if failing == Some(index) {
                return false;
            }
            sent.borrow_mut().push(mark);
            true
        };
        let result = replace_with(delete_count, has_text, &proceed, &mut || attempt('B'), &mut || attempt('T'));
        (result, sent.into_inner())
    }

    const ALWAYS: usize = usize::MAX;

    #[test]
    fn everything_is_sent_in_order_when_nothing_gets_in_the_way() {
        assert_eq!(run(3, true, ALWAYS, None), (Replaced::Done, "BBBT".to_owned()));
        assert_eq!(run(2, false, ALWAYS, None), (Replaced::Done, "BB".to_owned()));
        assert_eq!(run(0, true, ALWAYS, None), (Replaced::Done, "T".to_owned()));
        assert_eq!(run(0, false, 0, None), (Replaced::Done, String::new()));
    }

    #[test]
    fn nothing_is_sent_when_the_target_is_already_gone() {
        assert_eq!(run(3, true, 0, None), (Replaced::Untouched, String::new()));
        assert_eq!(run(0, true, 0, None), (Replaced::Untouched, String::new()));
    }

    #[test]
    fn it_stops_at_the_first_key_after_the_target_changed() {
        // 送了兩個 Backspace 之後使用者換了視窗：第三個不能再送，文字也不能送。
        assert_eq!(run(5, true, 2, None), (Replaced::Interrupted, "BB".to_owned()));
    }

    #[test]
    fn the_text_is_not_sent_if_the_target_changed_after_the_deletion() {
        assert_eq!(run(3, true, 3, None), (Replaced::Interrupted, "BBB".to_owned()));
    }

    #[test]
    fn a_key_that_cannot_be_sent_stops_the_rest_and_is_never_reported_as_untouched() {
        // 系統拒收時（例如對方是系統管理員權限的視窗）不知道實際送進去多少，不能說文字沒有變。
        assert_eq!(run(3, true, ALWAYS, Some(0)), (Replaced::Interrupted, String::new()));
        assert_eq!(run(3, true, ALWAYS, Some(2)), (Replaced::Interrupted, "BB".to_owned()));
        // 刪完了，文字送不出去。
        assert_eq!(run(3, true, ALWAYS, Some(3)), (Replaced::Interrupted, "BBB".to_owned()));
        assert_eq!(run(0, true, ALWAYS, Some(0)), (Replaced::Interrupted, String::new()));
    }
}
