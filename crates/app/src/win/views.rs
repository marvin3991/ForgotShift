//! 三個視窗的版面：設定（含關於）、第三方授權、首次執行。
//!
//! 這裡只決定每個控制項放在哪裡、上面的固定文字是什麼；會變動的內容由 `app` 模組填入。
//! 座標是 96 DPI 下的像素。

use super::form::{Dip, FontKind, Form, FormKind, ListMode, Look, dip};
use super::icons::{ABOUT_ICON_SIZE, Icons};
use crate::settings::MAX_APPS_PER_LIST;

/// 控制項的識別碼。
pub mod id {
    /// 不需要再找到它的固定文字（Windows 慣用的 IDC_STATIC）。
    pub const STATIC: u16 = 0xFFFF;
    /// 五個分頁按鈕，從這個數值開始依序編號。
    pub const NAV_FIRST: u16 = 100;

    pub const AUTOSTART: u16 = 200;
    pub const AUTOSTART_NOTE: u16 = 201;
    pub const HOTKEY_VALUE: u16 = 202;
    pub const HOTKEY_CHANGE: u16 = 203;
    pub const HOTKEY_RESET: u16 = 204;
    pub const HOTKEY_NOTE: u16 = 205;
    pub const STATUS: u16 = 206;

    pub const BLOCK_LIST: u16 = 300;
    pub const BLOCK_INPUT: u16 = 301;
    pub const BLOCK_ADD: u16 = 302;
    pub const BLOCK_REMOVE: u16 = 303;
    pub const DISABLED_LIST: u16 = 310;
    pub const DISABLED_INPUT: u16 = 311;
    pub const DISABLED_ADD: u16 = 312;
    pub const DISABLED_REMOVE: u16 = 313;
    pub const APPS_NOTE: u16 = 320;

    pub const MANUAL_CHECK: u16 = 400;
    pub const MANUAL_STATUS: u16 = 401;
    pub const LEARNED_CHECK: u16 = 402;
    pub const LEARNED_STATUS: u16 = 403;
    pub const EXPORT_PATH: u16 = 404;
    pub const EXPORT_PICK: u16 = 405;
    pub const EXPORT_CLEAR: u16 = 406;
    pub const EXPORT_STATUS: u16 = 407;
    pub const RELOAD: u16 = 408;

    pub const NOHINT_LIST: u16 = 500;
    pub const NOHINT_REMOVE: u16 = 501;
    pub const NOHINT_CLEAR: u16 = 502;
    pub const NOHINT_COUNT: u16 = 503;

    pub const ABOUT_LINK: u16 = 600;
    pub const ABOUT_COPY: u16 = 601;
    pub const LICENSE_TOGGLE: u16 = 602;
    pub const LICENSE_TEXT: u16 = 603;
    pub const THIRD_PARTY: u16 = 604;
    pub const DISCLAIMER: u16 = 605;

    pub const FIND_INPUT: u16 = 700;
    pub const FIND_NEXT: u16 = 701;
    pub const FIND_STATUS: u16 = 702;
    pub const NOTICES: u16 = 703;

    pub const FIRST_AUTOSTART: u16 = 800;
    pub const FIRST_AUTOSTART_NOTE: u16 = 801;
    pub const FIRST_MANUAL_CHECK: u16 = 802;
    pub const FIRST_MANUAL_STATUS: u16 = 803;
    pub const FIRST_MANUAL_LIST: u16 = 804;
    pub const FIRST_LEARNED_CHECK: u16 = 805;
    pub const FIRST_LEARNED_STATUS: u16 = 806;
    pub const FIRST_LEARNED_LIST: u16 = 807;
    pub const FIRST_START: u16 = 808;
}

/// 設定視窗的分頁。
pub const PAGE_GENERAL: u8 = 0;
pub const PAGE_APPS: u8 = 1;
pub const PAGE_PHRASES: u8 = 2;
pub const PAGE_NOHINT: u8 = 3;
pub const PAGE_ABOUT: u8 = 4;
pub const NAV_LABELS: [&str; 5] = ["一般", "程式清單", "造詞", "不提示清單", "關於"];

/// 專案的網址。
pub const REPO_URL: &str = "https://github.com/marvin3991/ForgotShift";
/// 本專案的授權全文，和 repo 根目錄的 `LICENSE` 是同一個檔案。
pub const LICENSE_TEXT: &str = include_str!("../../../../LICENSE");
/// 第三方授權的內容，和 repo 根目錄的 `THIRD-PARTY-NOTICES.md` 是同一個檔案（不能各寫一份）。
pub const NOTICES_TEXT: &str = include_str!("../../../../THIRD-PARTY-NOTICES.md");

/// 設定視窗內容區的大小。高度壓在 480：1920×1080 的螢幕放大到 175% 時，扣掉工作列和標題列還放得下。
pub const SETTINGS_CLIENT: (i32, i32) = (700, 480);
/// 第三方授權視窗比較寬：元件表每列 120 個等寬字，要排成一行。
pub const LICENSES_CLIENT: (i32, i32) = (960, 480);
pub const FIRST_RUN_CLIENT: (i32, i32) = (700, 480);

/// 左側分頁欄的寬度。
const NAV_WIDTH: i32 = 150;
/// 每個分頁按鈕的高度，以及第一個按鈕的位置。
const NAV_ROW: i32 = 40;
const NAV_TOP: i32 = 16;
/// 視窗內容和邊緣的距離。
const MARGIN: i32 = 24;
/// 設定頁內容的左邊界與寬度。
const LEFT: i32 = NAV_WIDTH + MARGIN;
const WIDTH: i32 = SETTINGS_CLIENT.0 - LEFT - MARGIN;
/// 分頁標題的位置。
const TITLE_TOP: i32 = 20;
const TITLE_HEIGHT: i32 = 30;
/// 按鈕與輸入框的高度。
const ROW: i32 = 30;
/// 勾選框一列的高度。
const CHECK_ROW: i32 = 26;
/// 相鄰控制項之間的距離。
const GAP: i32 = 8;
/// 勾選框底下的說明文字要往右縮，對齊勾選框的文字。
const CHECK_INDENT: i32 = 28;
/// 造詞來源狀態說明的高度，可以放三行（說明文字一行約 17 像素）：
/// 使用者名稱很長時，造詞檔的路徑會折成兩行；略過的原因有好幾種時說明也會超過兩行。
const STATUS_HEIGHT: i32 = 52;

fn title(form: Form, text: &str, page: u8) {
    form.label(id::STATIC, text, dip(LEFT, TITLE_TOP, WIDTH, TITLE_HEIGHT), Look::Text, FontKind::Title, Some(page));
}

fn section(form: Form, text: &str, top: i32, page: u8) {
    form.label(id::STATIC, text, dip(LEFT, top, WIDTH, 22), Look::Accent, FontKind::Bold, Some(page));
}

fn note(form: Form, id: u16, text: &str, rect: Dip, page: u8) {
    form.label(id, text, rect, Look::Dim, FontKind::Small, Some(page));
}

pub fn build_settings(icons: &Icons) -> Option<Form> {
    let form =
        Form::create(FormKind::Settings, "ForgotShift 設定", SETTINGS_CLIENT, NAV_WIDTH, icons.small, icons.large)?;
    for (index, label) in (0u16..).zip(NAV_LABELS) {
        let top = NAV_TOP + i32::from(index) * NAV_ROW;
        form.button(id::NAV_FIRST + index, label, dip(0, top, NAV_WIDTH, NAV_ROW), Look::Nav, None);
    }
    general_page(form);
    apps_page(form);
    phrases_page(form);
    no_hint_page(form);
    about_page(form);
    Some(form)
}

fn general_page(form: Form) {
    let page = PAGE_GENERAL;
    title(form, "一般", page);
    section(form, "啟動", 60, page);
    form.button(id::AUTOSTART, "開機時自動啟動 ForgotShift", dip(LEFT, 86, WIDTH, CHECK_ROW), Look::Check, Some(page));
    note(form, id::AUTOSTART_NOTE, "", dip(LEFT + CHECK_INDENT, 114, WIDTH - CHECK_INDENT, 20), page);

    section(form, "還原快捷鍵", 150, page);
    form.field(id::HOTKEY_VALUE, "", dip(LEFT, 176, 180, ROW), Some(page));
    form.button(id::HOTKEY_CHANGE, "更改", dip(LEFT + 180 + GAP, 176, 84, ROW), Look::Secondary, Some(page));
    form.button(id::HOTKEY_RESET, "恢復預設", dip(LEFT + 272 + GAP, 176, 96, ROW), Look::Secondary, Some(page));
    note(form, id::HOTKEY_NOTE, "", dip(LEFT, 214, WIDTH, 40), page);

    section(form, "狀態", 266, page);
    form.label(id::STATUS, "", dip(LEFT, 292, WIDTH, 170), Look::Text, FontKind::Small, Some(page));
}

/// 程式清單頁的一組清單：左邊是清單，右邊是輸入框和兩個按鈕。
fn app_list(form: Form, top: i32, list: u16, input: u16, add: u16, remove: u16) {
    let page = Some(PAGE_APPS);
    const LIST_WIDTH: i32 = 330;
    const LIST_HEIGHT: i32 = ROW * 3 + 6 * 2;
    let side = LEFT + LIST_WIDTH + 12;
    let side_width = WIDTH - LIST_WIDTH - 12;
    form.list(list, dip(LEFT, top, LIST_WIDTH, LIST_HEIGHT), ListMode::Single, page);
    // 檔名長度的上限取 Windows 單一檔名的上限 255 個字元。
    form.input(input, dip(side, top, side_width, ROW), 255, page);
    form.button(add, "新增", dip(side, top + ROW + 6, side_width, ROW), Look::Secondary, page);
    form.button(remove, "移除選取的", dip(side, top + (ROW + 6) * 2, side_width, ROW), Look::Secondary, page);
}

fn apps_page(form: Form) {
    let page = PAGE_APPS;
    title(form, "程式清單", page);
    section(form, "擋 Enter 的程式", 58, page);
    let text = "在這些程式裡，如果偵測到忘了切換輸入法，按 Enter 送出之前會先擋下來讓你確認。";
    note(form, id::STATIC, text, dip(LEFT, 82, WIDTH, 34), page);
    app_list(form, 120, id::BLOCK_LIST, id::BLOCK_INPUT, id::BLOCK_ADD, id::BLOCK_REMOVE);

    section(form, "完全停用的程式", 236, page);
    let text = "在這些程式裡 ForgotShift 不偵測也不轉換，但還原快捷鍵仍然被它佔用。";
    note(form, id::STATIC, text, dip(LEFT, 260, WIDTH, 18), page);
    app_list(form, 284, id::DISABLED_LIST, id::DISABLED_INPUT, id::DISABLED_ADD, id::DISABLED_REMOVE);
    note(form, id::APPS_NOTE, "", dip(LEFT, 398, WIDTH, 36), page);
}

/// 程式清單頁底部平常顯示的說明。
pub fn apps_hint() -> String {
    format!("輸入執行檔名稱（例如 notepad.exe）再按「新增」。每個清單最多 {MAX_APPS_PER_LIST} 個。")
}

fn phrases_page(form: Form) {
    let page = PAGE_PHRASES;
    let indented = |top: i32| dip(LEFT + CHECK_INDENT, top, WIDTH - CHECK_INDENT, STATUS_HEIGHT);
    title(form, "造詞", page);
    let text = "造詞檔只會被讀取，不會修改，也不會複製到別的地方。每次啟動都重新讀取。";
    note(form, id::STATIC, text, dip(LEFT, 58, WIDTH, 36), page);
    form.button(id::MANUAL_CHECK, "使用微軟注音的手動造詞", dip(LEFT, 100, WIDTH, CHECK_ROW), Look::Check, Some(page));
    note(form, id::MANUAL_STATUS, "", indented(128), page);
    form.button(
        id::LEARNED_CHECK,
        "使用微軟注音自動學習的詞",
        dip(LEFT, 186, WIDTH, CHECK_ROW),
        Look::Check,
        Some(page),
    );
    note(form, id::LEARNED_STATUS, "", indented(214), page);

    section(form, "造詞匯出檔（備援）", 274, page);
    let text = "讀不到手動造詞檔時，可以用微軟注音的造詞工具匯出文字檔，再從這裡選。";
    note(form, id::STATIC, text, dip(LEFT, 298, WIDTH, 34), page);
    form.field(id::EXPORT_PATH, "", dip(LEFT, 336, WIDTH, ROW), Some(page));
    form.button(id::EXPORT_PICK, "選擇檔案…", dip(LEFT, 374, 110, ROW), Look::Secondary, Some(page));
    form.button(id::EXPORT_CLEAR, "清除", dip(LEFT + 110 + GAP, 374, 70, ROW), Look::Secondary, Some(page));
    form.button(id::RELOAD, "重新讀取", dip(LEFT + WIDTH - 110, 374, 110, ROW), Look::Secondary, Some(page));
    note(form, id::EXPORT_STATUS, "", dip(LEFT, 412, WIDTH, STATUS_HEIGHT), page);
}

fn no_hint_page(form: Form) {
    let page = PAGE_NOHINT;
    title(form, "不提示清單", page);
    // 設定頁要寫明這是唯一寫進磁碟的輸入內容。
    let text = "轉換之後按了還原的內容會記在這裡，之後打到相同的內容不再提示。\
                這是 ForgotShift 唯一會寫進硬碟的打字內容，其他打過的字都只留在記憶體，不會儲存。";
    note(form, id::STATIC, text, dip(LEFT, 58, WIDTH, 54), page);
    form.list(id::NOHINT_LIST, dip(LEFT, 120, WIDTH, 284), ListMode::Multiple, Some(page));
    form.button(id::NOHINT_REMOVE, "刪除選取的", dip(LEFT, 416, 110, ROW), Look::Secondary, Some(page));
    form.button(id::NOHINT_CLEAR, CLEAR_LABEL, dip(LEFT + 110 + GAP, 416, 160, ROW), Look::Secondary, Some(page));
    note(form, id::NOHINT_COUNT, "", dip(LEFT + 290, 422, WIDTH - 290, 20), page);
}

/// 「全部清空」按鈕平常的文字，以及按過一次、等待確認時的文字。
pub const CLEAR_LABEL: &str = "全部清空";
pub const CLEAR_CONFIRM_LABEL: &str = "再按一次確認清空";

fn about_page(form: Form) {
    let page = Some(PAGE_ABOUT);
    let text_left = LEFT + ABOUT_ICON_SIZE + 14;
    form.button(id::STATIC, "", dip(LEFT, 26, ABOUT_ICON_SIZE, ABOUT_ICON_SIZE), Look::Icon, page);
    form.label(id::STATIC, "ForgotShift", dip(text_left, 24, 300, TITLE_HEIGHT), Look::Text, FontKind::Title, page);
    // 版本取自 Cargo 的套件版本，建置時也寫進 exe 的檔案版本，兩邊一定相同。
    let version = concat!("版本 ", env!("CARGO_PKG_VERSION"));
    form.label(id::STATIC, version, dip(text_left, 56, 300, 20), Look::Dim, FontKind::Small, page);

    form.button(id::ABOUT_LINK, REPO_URL, dip(LEFT, 96, WIDTH - 120 - GAP, 28), Look::Link, page);
    form.button(id::ABOUT_COPY, COPY_LABEL, dip(LEFT + WIDTH - 120, 96, 120, 28), Look::Secondary, page);

    form.label(id::STATIC, "本專案採用 MIT License 授權。", dip(LEFT, 142, 300, 22), Look::Text, FontKind::Body, page);
    form.button(id::LICENSE_TOGGLE, "", dip(LEFT + WIDTH - 120, 138, 120, 28), Look::Secondary, page);
    form.area(id::LICENSE_TEXT, LICENSE_TEXT, dip(LEFT, 176, WIDTH, 170), FontKind::Small, page);
    // 這個按鈕的名稱是指定的，不要改。
    form.button(id::THIRD_PARTY, "Third-party licenses", dip(0, 0, 0, 0), Look::Secondary, page);
    let text = "非官方聲明：本專案與 Microsoft、LINE、Google、GitHub 沒有關聯。";
    form.label(id::DISCLAIMER, text, dip(0, 0, 0, 0), Look::Dim, FontKind::Small, page);
    about_layout(form, false);
}

/// 「複製連結」按鈕平常的文字，以及複製成功、失敗後的文字。
pub const COPY_LABEL: &str = "複製連結";
pub const COPIED_LABEL: &str = "已複製";
pub const COPY_FAILED_LABEL: &str = "複製失敗";

/// 授權全文展開或收合時，下面兩項要跟著移動。
pub fn about_layout(form: Form, license_open: bool) {
    let top = if license_open { 358 } else { 184 };
    form.set_text(id::LICENSE_TOGGLE, if license_open { "收合全文" } else { "顯示全文" });
    form.set_hidden(id::LICENSE_TEXT, !license_open);
    form.move_to(id::THIRD_PARTY, dip(LEFT, top, 200, ROW));
    form.move_to(id::DISCLAIMER, dip(LEFT, top + ROW + 16, WIDTH, 40));
}

/// 第三方授權視窗。標題和內容全部英文。
pub fn build_licenses(icons: &Icons) -> Option<Form> {
    let (width, height) = LICENSES_CLIENT;
    let form = Form::create(FormKind::Licenses, "Third-Party Licenses", LICENSES_CLIENT, 0, icons.small, icons.large)?;
    const FIND_WIDTH: i32 = 420;
    const BUTTON_WIDTH: i32 = 110;
    let button_left = MARGIN + FIND_WIDTH + GAP;
    let status_left = button_left + BUTTON_WIDTH + 12;
    // 搜尋字串的上限：夠放一整行授權文字。
    form.input(id::FIND_INPUT, dip(MARGIN, 18, FIND_WIDTH, ROW), 200, None);
    form.button(id::FIND_NEXT, "Find next", dip(button_left, 18, BUTTON_WIDTH, ROW), Look::Secondary, None);
    form.label(
        id::FIND_STATUS,
        "",
        dip(status_left, 24, width - status_left - MARGIN, 20),
        Look::Dim,
        FontKind::Small,
        None,
    );
    form.area(
        id::NOTICES,
        NOTICES_TEXT,
        dip(MARGIN, 60, width - MARGIN * 2, height - 60 - MARGIN),
        FontKind::Mono,
        None,
    );
    Some(form)
}

/// 首次執行的視窗。
pub fn build_first_run(icons: &Icons) -> Option<Form> {
    let (width, _) = FIRST_RUN_CLIENT;
    let full = width - MARGIN * 2;
    let form = Form::create(FormKind::FirstRun, "歡迎使用 ForgotShift", FIRST_RUN_CLIENT, 0, icons.small, icons.large)?;
    form.label(
        id::STATIC,
        "歡迎使用 ForgotShift",
        dip(MARGIN, 20, full, TITLE_HEIGHT),
        Look::Text,
        FontKind::Title,
        None,
    );
    let text = "忘了切換輸入法、用英文模式打出注音時，ForgotShift 會顯示對應的中文，連按兩下 Shift 就能換成中文。\
                開始之前請確認下面的設定，之後都可以在「設定」裡更改。";
    form.label(id::STATIC, text, dip(MARGIN, 56, full, 40), Look::Dim, FontKind::Small, None);

    form.button(
        id::FIRST_AUTOSTART,
        "開機時自動啟動 ForgotShift",
        dip(MARGIN, 106, full, CHECK_ROW),
        Look::Check,
        None,
    );
    form.label(
        id::FIRST_AUTOSTART_NOTE,
        "",
        dip(MARGIN + CHECK_INDENT, 134, full - CHECK_INDENT, 20),
        Look::Dim,
        FontKind::Small,
        None,
    );

    form.label(id::STATIC, "微軟注音的造詞", dip(MARGIN, 166, full, 22), Look::Accent, FontKind::Bold, None);
    let text =
        "勾選後，你在微軟注音造的詞也會用來判斷。造詞檔只會被讀取，不會修改，也不會複製。下面各列出前 20 筆供你確認。";
    form.label(id::STATIC, text, dip(MARGIN, 190, full, 36), Look::Dim, FontKind::Small, None);

    let column = (full - 16) / 2;
    let right = MARGIN + column + 16;
    for (left, check, label, status, list) in [
        (MARGIN, id::FIRST_MANUAL_CHECK, "使用手動造詞", id::FIRST_MANUAL_STATUS, id::FIRST_MANUAL_LIST),
        (right, id::FIRST_LEARNED_CHECK, "使用自動學習的詞", id::FIRST_LEARNED_STATUS, id::FIRST_LEARNED_LIST),
    ] {
        form.button(check, label, dip(left, 232, column, CHECK_ROW), Look::Check, None);
        form.label(status, "", dip(left, 260, column, STATUS_HEIGHT), Look::Dim, FontKind::Small, None);
        // 清單的高度是四列（每列 24），其餘的造詞用捲動看。
        form.list(list, dip(left, 316, column, 100), ListMode::ReadOnly, None);
    }

    let text = "直接關閉這個視窗不會套用上面的設定，下次啟動會再問一次。";
    form.label(id::STATIC, text, dip(MARGIN, 438, full - 140, 20), Look::Dim, FontKind::Small, None);
    form.button(id::FIRST_START, "開始使用", dip(width - MARGIN - 124, 430, 124, 34), Look::Primary, None);
    Some(form)
}
