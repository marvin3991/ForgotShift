//! 鍵盤事件，以及把 Windows 虛擬鍵碼歸類的對照表。
//!
//! 虛擬鍵碼只是數字，歸類不需要呼叫 Windows，所以放在這個可以單獨測試的 crate。
//! 數值取自 Microsoft 的 Virtual-Key Codes 表
//! （<https://learn.microsoft.com/en-us/windows/win32/inputdev/virtual-key-codes>）。
//! 字元對照是美式鍵盤配置，也就是台灣搭配微軟注音使用的配置。

use forgotshift_engine::Key;

/// 同時按住的修飾鍵。不包含這個事件本身的按鍵。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, win: false };

    /// 是否按著 Ctrl、Alt 或 Win。這些組合鍵是指令，不是打字。
    pub fn is_command(self) -> bool {
        self.ctrl || self.alt || self.win
    }

    pub fn any(self) -> bool {
        self.shift || self.is_command()
    }

    /// 兩邊任何一邊按著的都算。
    pub fn or(self, other: Modifiers) -> Modifiers {
        Modifiers {
            shift: self.shift || other.shift,
            ctrl: self.ctrl || other.ctrl,
            alt: self.alt || other.alt,
            win: self.win || other.win,
        }
    }
}

/// 一個按鍵對狀態轉換的意義。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyKind {
    /// 會打出字元的按鍵，包含空白鍵。
    Char(Key),
    /// 主鍵盤或數字鍵盤的 Enter。
    Enter,
    Backspace,
    Escape,
    /// 左或右 Shift。
    Shift,
    /// Ctrl、Alt、Win 本身。
    Modifier,
    /// 會移動游標或改變選取範圍的按鍵：方向鍵、Home、End、Page Up/Down、Tab、Delete。
    Navigation,
    /// 以 Unicode 直接送出的文字（`VK_PACKET`）。實體鍵盤不會產生，只會來自其他程式的模擬輸入。
    Text,
    /// 還原快捷鍵的主鍵，而且設定的修飾鍵正按著（見 [`Hotkey::matches`]）。
    ///
    /// [`classify`] 不會回傳這一種，由呼叫端比對設定後標記。
    /// 它不算使用者的輸入：按還原快捷鍵本身不能讓還原失效。
    UndoHotkey,
    /// 其他按鍵，例如功能鍵、CapsLock。
    Other,
}

/// 一組全域快捷鍵：一個主鍵加上要同時按住的修飾鍵。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    /// 主鍵的虛擬鍵碼。
    pub vk_code: u32,
    pub mods: Modifiers,
}

impl Hotkey {
    /// 預設的還原快捷鍵 `Ctrl+Alt+U`。
    pub const DEFAULT_UNDO: Hotkey =
        Hotkey { vk_code: vk::U, mods: Modifiers { shift: false, ctrl: true, alt: true, win: false } };

    /// 這個按鍵事件是不是這組快捷鍵。修飾鍵要完全相同，多按或少按都不算。
    pub fn matches(&self, vk_code: u32, mods: Modifiers) -> bool {
        self.vk_code == vk_code && self.mods == mods
    }
}

/// 攔截到的一個鍵盤事件。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyEvent {
    /// 虛擬鍵碼的低 8 位元，用來把放開和按下配對。
    pub id: u8,
    pub kind: KeyKind,
    /// `true` 是按下，`false` 是放開。
    pub down: bool,
    /// 按住不放產生的連發。
    pub repeat: bool,
    pub mods: Modifiers,
    pub caps_lock: bool,
    /// 事件發生的時間，毫秒，只要遞增即可。
    pub time_ms: u64,
}

pub mod vk {
    //! 用到的虛擬鍵碼。

    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const ESCAPE: u32 = 0x1B;
    pub const SPACE: u32 = 0x20;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const INSERT: u32 = 0x2D;
    pub const DELETE: u32 = 0x2E;
    pub const DIGIT_0: u32 = 0x30;
    pub const DIGIT_9: u32 = 0x39;
    pub const A: u32 = 0x41;
    pub const U: u32 = 0x55;
    pub const Z: u32 = 0x5A;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
    pub const NUMPAD_0: u32 = 0x60;
    pub const NUMPAD_9: u32 = 0x69;
    pub const MULTIPLY: u32 = 0x6A;
    pub const ADD: u32 = 0x6B;
    pub const SUBTRACT: u32 = 0x6D;
    pub const DECIMAL: u32 = 0x6E;
    pub const DIVIDE: u32 = 0x6F;
    pub const LSHIFT: u32 = 0xA0;
    pub const RSHIFT: u32 = 0xA1;
    pub const LCONTROL: u32 = 0xA2;
    pub const RCONTROL: u32 = 0xA3;
    pub const LMENU: u32 = 0xA4;
    pub const RMENU: u32 = 0xA5;
    pub const OEM_1: u32 = 0xBA;
    pub const OEM_PLUS: u32 = 0xBB;
    pub const OEM_COMMA: u32 = 0xBC;
    pub const OEM_MINUS: u32 = 0xBD;
    pub const OEM_PERIOD: u32 = 0xBE;
    pub const OEM_2: u32 = 0xBF;
    pub const OEM_3: u32 = 0xC0;
    pub const OEM_4: u32 = 0xDB;
    pub const OEM_5: u32 = 0xDC;
    pub const OEM_6: u32 = 0xDD;
    pub const OEM_7: u32 = 0xDE;
    pub const PACKET: u32 = 0xE7;
}

/// 主鍵盤數字列按住 Shift 打出的符號，依 0 到 9 排列。
const SHIFTED_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];

/// 主鍵盤的標點鍵：虛擬鍵碼、不按 Shift 的字元、按 Shift 的字元。
const PUNCTUATION: [(u32, char, char); 11] = [
    (vk::OEM_1, ';', ':'),
    (vk::OEM_PLUS, '=', '+'),
    (vk::OEM_COMMA, ',', '<'),
    (vk::OEM_MINUS, '-', '_'),
    (vk::OEM_PERIOD, '.', '>'),
    (vk::OEM_2, '/', '?'),
    (vk::OEM_3, '`', '~'),
    (vk::OEM_4, '[', '{'),
    (vk::OEM_5, '\\', '|'),
    (vk::OEM_6, ']', '}'),
    (vk::OEM_7, '\'', '"'),
];

/// 數字鍵盤的運算符號鍵。
const NUMPAD_SYMBOLS: [(u32, char); 5] =
    [(vk::MULTIPLY, '*'), (vk::ADD, '+'), (vk::SUBTRACT, '-'), (vk::DECIMAL, '.'), (vk::DIVIDE, '/')];

/// 把虛擬鍵碼歸類。`shift` 是此刻有沒有按著 Shift，用來決定打出的字元。
///
/// CapsLock 不在這裡處理：CapsLock 開著的時候根本不偵測。
pub fn classify(vk_code: u32, shift: bool) -> KeyKind {
    let plain_or_shifted =
        |plain: char, shifted: char| KeyKind::Char(if shift { Key::Shifted(shifted) } else { Key::Plain(plain) });
    // 範圍內的鍵碼減去起點之後一定小於 26，轉成 u8 不會失真。
    let offset = |start: u32| (vk_code - start) as u8;

    match vk_code {
        vk::RETURN => KeyKind::Enter,
        vk::BACK => KeyKind::Backspace,
        vk::ESCAPE => KeyKind::Escape,
        vk::SHIFT | vk::LSHIFT | vk::RSHIFT => KeyKind::Shift,
        vk::CONTROL | vk::MENU | vk::LWIN | vk::RWIN | vk::LCONTROL | vk::RCONTROL | vk::LMENU | vk::RMENU => {
            KeyKind::Modifier
        }
        vk::TAB | vk::PRIOR | vk::NEXT | vk::END | vk::HOME | vk::LEFT | vk::UP | vk::RIGHT | vk::DOWN | vk::DELETE => {
            KeyKind::Navigation
        }
        vk::PACKET => KeyKind::Text,
        vk::SPACE => plain_or_shifted(' ', ' '),
        vk::A..=vk::Z => {
            let letter = offset(vk::A);
            plain_or_shifted(char::from(b'a' + letter), char::from(b'A' + letter))
        }
        vk::DIGIT_0..=vk::DIGIT_9 => {
            let digit = offset(vk::DIGIT_0);
            plain_or_shifted(char::from(b'0' + digit), SHIFTED_DIGITS[usize::from(digit)])
        }
        vk::NUMPAD_0..=vk::NUMPAD_9 => KeyKind::Char(Key::Numpad(char::from(b'0' + offset(vk::NUMPAD_0)))),
        _ => {
            if let Some(&(_, plain, shifted)) = PUNCTUATION.iter().find(|&&(code, _, _)| code == vk_code) {
                plain_or_shifted(plain, shifted)
            } else if let Some(&(_, symbol)) = NUMPAD_SYMBOLS.iter().find(|&&(code, _)| code == vk_code) {
                KeyKind::Char(Key::Numpad(symbol))
            } else {
                KeyKind::Other
            }
        }
    }
}

/// 沒按 Shift 時會打出字元 `c` 的虛擬鍵碼，也就是 [`classify`] 的反查。
///
/// 轉換後要把還沒打完的音節照原樣重打給輸入法時使用。數字鍵盤的鍵不在範圍內。
pub fn vk_for_plain_char(c: char) -> Option<u32> {
    (0..=u32::from(u8::MAX)).find(|&vk_code| classify(vk_code, false) == KeyKind::Char(Key::Plain(c)))
}

/// 英文鍵盤上打出字元 `c` 的主鍵盤按鍵：虛擬鍵碼，以及這個按鍵的種類（要按 Shift 的字元是 [`Key::Shifted`]）。
///
/// 測試模式把其他程式以 Unicode 直接送出的字元換成按鍵時使用。數字鍵盤的鍵不在範圍內；
/// 英文鍵盤打不出來的字元回傳 `None`。
pub fn key_for_char(c: char) -> Option<(u32, KeyKind)> {
    let find = |shift: bool| {
        (0..=u32::from(u8::MAX)).find_map(|vk_code| match classify(vk_code, shift) {
            kind @ KeyKind::Char(Key::Plain(typed) | Key::Shifted(typed)) if typed == c => Some((vk_code, kind)),
            _ => None,
        })
    };
    find(false).or_else(|| find(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_typable_character_maps_to_a_main_keyboard_key() {
        assert_eq!(key_for_char('a'), Some((vk::A, KeyKind::Char(Key::Plain('a')))));
        assert_eq!(key_for_char('U'), Some((vk::U, KeyKind::Char(Key::Shifted('U')))));
        assert_eq!(key_for_char(' '), Some((vk::SPACE, KeyKind::Char(Key::Plain(' ')))));
        // 數字和運算符號用主鍵盤的鍵，不用數字鍵盤的。
        for c in "0123456789/-.".chars() {
            let (vk_code, kind) = key_for_char(c).unwrap_or_else(|| panic!("找不到 {c:?} 的按鍵"));
            assert_eq!(kind, KeyKind::Char(Key::Plain(c)));
            assert_eq!(classify(vk_code, false), kind);
        }
        for c in "!?:+*".chars() {
            let (vk_code, kind) = key_for_char(c).unwrap_or_else(|| panic!("找不到 {c:?} 的按鍵"));
            assert_eq!(kind, KeyKind::Char(Key::Shifted(c)));
            assert_eq!(classify(vk_code, true), kind);
        }
        // 英文鍵盤打不出來的字元沒有對應的按鍵。
        assert_eq!(key_for_char('你'), None);
        assert_eq!(key_for_char('\n'), None);
    }

    #[test]
    fn every_plain_character_maps_back_to_its_key() {
        for c in "abcdefghijklmnopqrstuvwxyz0123456789 ;,./-".chars() {
            let vk_code = vk_for_plain_char(c).unwrap_or_else(|| panic!("找不到 {c:?} 的按鍵"));
            assert_eq!(classify(vk_code, false), KeyKind::Char(Key::Plain(c)));
        }
        assert_eq!(vk_for_plain_char('a'), Some(vk::A));
        assert_eq!(vk_for_plain_char(' '), Some(vk::SPACE));
        // 要按 Shift 才打得出來的字元、中文字，都沒有對應的按鍵。
        assert_eq!(vk_for_plain_char('A'), None);
        assert_eq!(vk_for_plain_char('?'), None);
        assert_eq!(vk_for_plain_char('你'), None);
    }

    fn plain(c: char) -> KeyKind {
        KeyKind::Char(Key::Plain(c))
    }

    fn shifted(c: char) -> KeyKind {
        KeyKind::Char(Key::Shifted(c))
    }

    #[test]
    fn letters_follow_the_shift_state() {
        assert_eq!(classify(0x41, false), plain('a'));
        assert_eq!(classify(0x5A, false), plain('z'));
        assert_eq!(classify(0x4D, true), shifted('M'));
    }

    #[test]
    fn digit_row_gives_digits_or_symbols() {
        assert_eq!(classify(0x30, false), plain('0'));
        assert_eq!(classify(0x39, false), plain('9'));
        assert_eq!(classify(0x31, true), shifted('!'));
        assert_eq!(classify(0x32, true), shifted('@'));
        assert_eq!(classify(0x30, true), shifted(')'));
    }

    #[test]
    fn punctuation_keys_cover_every_daqian_key_and_the_fullwidth_marks() {
        // 大千鍵盤用到的標點鍵。
        assert_eq!(classify(vk::OEM_COMMA, false), plain(','));
        assert_eq!(classify(vk::OEM_PERIOD, false), plain('.'));
        assert_eq!(classify(vk::OEM_2, false), plain('/'));
        assert_eq!(classify(vk::OEM_1, false), plain(';'));
        assert_eq!(classify(vk::OEM_MINUS, false), plain('-'));
        // 按住 Shift 打的標點。
        assert_eq!(classify(vk::OEM_2, true), shifted('?'));
        assert_eq!(classify(vk::OEM_1, true), shifted(':'));
        assert_eq!(classify(vk::OEM_COMMA, true), shifted('<'));
        assert_eq!(classify(vk::OEM_PERIOD, true), shifted('>'));
        assert_eq!(classify(vk::OEM_7, false), plain('\''));
        assert_eq!(classify(vk::OEM_5, true), shifted('|'));
    }

    #[test]
    fn every_daqian_key_is_reachable_without_shift() {
        // 大千鍵盤的 41 個注音鍵，加上四個聲調鍵與空白，都要對得到一個不按 Shift 的虛擬鍵碼。
        let reachable: Vec<char> = (0u32..=0xFF)
            .filter_map(|code| match classify(code, false) {
                KeyKind::Char(Key::Plain(c)) => Some(c),
                _ => None,
            })
            .collect();
        for c in "1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-3467 ".chars() {
            assert!(reachable.contains(&c), "{c:?}");
        }
    }

    #[test]
    fn numpad_keys_are_marked_as_numpad() {
        assert_eq!(classify(vk::NUMPAD_0, false), KeyKind::Char(Key::Numpad('0')));
        assert_eq!(classify(vk::NUMPAD_9, true), KeyKind::Char(Key::Numpad('9')));
        assert_eq!(classify(vk::DECIMAL, false), KeyKind::Char(Key::Numpad('.')));
        assert_eq!(classify(vk::DIVIDE, false), KeyKind::Char(Key::Numpad('/')));
    }

    #[test]
    fn control_keys_are_grouped_by_meaning() {
        assert_eq!(classify(vk::RETURN, false), KeyKind::Enter);
        assert_eq!(classify(vk::BACK, true), KeyKind::Backspace);
        assert_eq!(classify(vk::ESCAPE, false), KeyKind::Escape);
        for code in [vk::SHIFT, vk::LSHIFT, vk::RSHIFT] {
            assert_eq!(classify(code, false), KeyKind::Shift);
        }
        for code in [vk::CONTROL, vk::MENU, vk::LWIN, vk::RWIN, vk::LCONTROL, vk::RCONTROL, vk::LMENU, vk::RMENU] {
            assert_eq!(classify(code, false), KeyKind::Modifier);
        }
        for code in [vk::TAB, vk::PRIOR, vk::NEXT, vk::END, vk::HOME, vk::LEFT, vk::UP, vk::RIGHT, vk::DOWN, vk::DELETE]
        {
            assert_eq!(classify(code, false), KeyKind::Navigation);
        }
        assert_eq!(classify(vk::SPACE, false), plain(' '));
        assert_eq!(classify(vk::PACKET, false), KeyKind::Text);
    }

    #[test]
    fn classify_never_returns_the_undo_hotkey() {
        for code in 0u32..=0x200 {
            for shift in [false, true] {
                assert_ne!(classify(code, shift), KeyKind::UndoHotkey, "{code:#X}");
            }
        }
    }

    #[test]
    fn a_hotkey_matches_only_its_exact_modifiers() {
        let ctrl_alt = Modifiers { ctrl: true, alt: true, ..Modifiers::NONE };
        let undo = Hotkey::DEFAULT_UNDO;
        assert!(undo.matches(vk::U, ctrl_alt));
        assert!(!undo.matches(vk::U, Modifiers { ctrl: true, ..Modifiers::NONE }));
        assert!(!undo.matches(vk::U, Modifiers { shift: true, ..ctrl_alt }));
        assert!(!undo.matches(vk::U, Modifiers { win: true, ..ctrl_alt }));
        assert!(!undo.matches(vk::U, Modifiers::NONE));
        assert!(!undo.matches(vk::A, ctrl_alt));
    }

    #[test]
    fn unknown_codes_are_other_and_never_panic() {
        // F1、CapsLock、Insert，以及超出一個位元組的數值。
        for code in [0x70, 0x14, 0x2D, 0x00, 0xFF, 0x100, u32::MAX] {
            assert_eq!(classify(code, false), KeyKind::Other, "{code:#X}");
        }
        for code in 0u32..=0x200 {
            let _ = classify(code, false);
            let _ = classify(code, true);
        }
    }

    #[test]
    fn command_modifiers_exclude_shift() {
        assert!(!Modifiers::NONE.is_command());
        assert!(!Modifiers { shift: true, ..Modifiers::NONE }.is_command());
        assert!(Modifiers { ctrl: true, ..Modifiers::NONE }.is_command());
        assert!(Modifiers { alt: true, ..Modifiers::NONE }.is_command());
        assert!(Modifiers { win: true, ..Modifiers::NONE }.is_command());
        assert!(Modifiers { shift: true, ..Modifiers::NONE }.any());
        assert!(!Modifiers::NONE.any());
        let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
        let shift_alt = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
        assert_eq!(ctrl.or(shift_alt), Modifiers { shift: true, ctrl: true, alt: true, win: false });
        assert!(Modifiers::NONE.or(Modifiers { win: true, ..Modifiers::NONE }).win);
        assert_eq!(ctrl.or(Modifiers::NONE), ctrl);
    }
}
