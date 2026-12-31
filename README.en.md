# ForgotShift

[繁體中文](README.md)

When you type with the Microsoft Bopomofo IME but forget to switch it to Chinese mode, you get strings such as `au/6wu0 vu84` instead of Chinese. ForgotShift sits in the system tray, recognizes such text while you type, shows the Chinese it stands for, and turns it into Chinese when you press Shift twice. It is made for the Microsoft Bopomofo IME on Windows 11.

> **Status: 1.0.1.** The automated tests and the Windows build run on every change. Acceptance testing with real typing was done on one Windows 11 computer and one Windows 11 virtual machine only, in LINE, Chrome, Edge, Excel and Notepad; other computers and other programs have not been tested. The demo animation and screenshots below were captured from release builds while they were running (the About page from 1.0.1, the rest from 1.0.0; the two versions look the same apart from the version number); the phrases shown in them are demo data.

The interface of the program is in Traditional Chinese. Only the third-party licenses window is in English.

![Demo animation: mistyped Bopomofo keystrokes are typed in Notepad in English mode, a teal hint box above the text shows the Chinese they stand for, and after Shift is pressed twice the text becomes Chinese and the box says it was converted](docs/images/demo.gif)

Mistyped text, the hint, Shift twice, and the text is Chinese. The demo sentence means "meet a better version of yourself".

## Features

- **A hint while you type.** In English mode, when your keystrokes form two or more Bopomofo syllables, a small box near the text cursor shows the Chinese text they convert to.
- **Press Shift twice to convert.** ForgotShift deletes the mistyped text, enters the Chinese text, and switches the IME to Chinese mode. You do not retype anything or reach for the mouse.
- **Enter is held back before you send.** In LINE, Chrome and Edge, a habitual press of Enter does not send the mistyped text. You can change the list of programs.
- **It uses the phrases you added to Microsoft Bopomofo.** Your custom phrases and the phrases the IME learned can be read for word selection. The files are only read, never changed.
- **Undo.** Within 30 seconds after a conversion, `Ctrl+Alt+U` restores what you typed. When you later type exactly the same text, it is not hinted again.
- **No network features.** This version does not connect to the network: there is no update check, no automatic update and no usage statistics.

![The hint while typing: a teal box above the mistyped text, with the Chinese preview on the first line and, on the second line, "press Shift twice to convert" and "Esc to keep the text as typed" in Chinese](docs/images/hint.png)

The hint while you type. The first line is the Chinese preview and the second line lists the keys you can press.

![Enter held back: an amber box says Enter was held back because the text looks mistyped, and shows the Chinese text, the original text, a Convert button (Enter) and a Keep button (Esc)](docs/images/blocked.png)

Enter was held back. Press Enter again or click the left button to convert without sending; press Esc or click the right button to keep the text as typed.

![After conversion: the mistyped text is now Chinese, and the box says it was converted and has an undo button labelled Ctrl+Alt+U](docs/images/converted.png)

After a conversion. Within 30 seconds, `Ctrl+Alt+U` or a click on the undo button restores what you typed.

## Requirements, download, first run

**Requirements**

- Windows 11, 64-bit.
- Microsoft Bopomofo with the Standard (Dachen) keyboard layout.
- No installation and no administrator rights. The program is a single file, `ForgotShift.exe`.

**Download**

Download `ForgotShift.exe` and `SHA256SUMS.txt` from the [Releases page](https://github.com/marvin3991/ForgotShift/releases) of this repository.

**Verify the file**

Open PowerShell in the folder that holds the downloaded files:

```powershell
Get-FileHash .\ForgotShift.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

The `Hash` value from the first command must equal the first 64 characters of the `ForgotShift.exe` line in `SHA256SUMS.txt`. Letter case does not matter. If they differ, do not run the file.

If you have the [GitHub CLI](https://cli.github.com/) installed and are signed in, you can also check that the exe was built by the release workflow of this repository:

```powershell
gh attestation verify .\ForgotShift.exe -R marvin3991/ForgotShift
```

A successful check means the file is exactly the one that workflow run produced.

**SmartScreen warning**

The file is not code-signed, so Windows shows "Windows protected your PC" the first time you run it. After you have verified the SHA-256 value, select "More info" and then "Run anyway".

If your antivirus flags the file, do not turn the antivirus off. Verify the SHA-256 value first. If the file is still blocked, you can build it from source as described under "Building from source".

**First run**

![The first-run window: check boxes for starting at sign-in, using custom phrases (12 entries found) and using learned phrases (6 entries found), two lists of phrases with their readings, and the start button at the bottom right](docs/images/import.png)

The first-run window. The phrase files are only read; they are never changed or copied.

On the first run a window asks two things:

1. Whether to start ForgotShift when you sign in to Windows.
2. Whether to use your custom phrases and the learned phrases from Microsoft Bopomofo. The window shows how many entries were found in each file and lists the first 20.

Nothing is applied until you press the start button. If you close the window instead, it appears again at the next start.

The start-up entry stores the full path of the exe. After you move the exe to another folder, tick the start-up option again on the General page of the settings; that page reminds you.

**How to learn about new versions**

The program has no network features, so it cannot tell you about new versions. On GitHub, select Watch on this repository, then Custom, then Releases, and GitHub notifies you. To update, exit the program from the tray icon and replace the old exe with the new one.

**Removal**

1. On the General page of the settings, clear the start-up option. Then choose Exit from the tray icon. If you moved the exe and the option shows as cleared, tick it and clear it once so that the old start-up entry in the registry is removed.
2. Delete `ForgotShift.exe`.
3. Delete the folders `%APPDATA%\ForgotShift` and `%LOCALAPPDATA%\ForgotShift`.

## Usage

| What you see | Shift twice | Enter | Esc | Keep typing |
|---|---|---|---|---|
| Teal box with the Chinese preview | Convert | In a listed program with three or more syllables (full conditions under "Specification and known limitations" below): held back, and the box turns amber. Otherwise: sent as usual | Keep this text as typed, no more hints for it | The preview updates |
| Amber box (Enter was held back) with the Chinese text, the original text and two buttons | Convert | Convert, nothing is sent | Keep this text as typed | Back to the teal box |
| Teal box that says the text was converted; it closes after 4 seconds | Nothing | Sent as usual | Close the box | Close the box |

- "Shift twice" means two separate presses and releases of Shift alone, at most 400 milliseconds apart. Either Shift key works.
- You can click the box: clicking the preview converts, and each button does the same as its key.
- Only a plain Enter is held back. `Shift+Enter`, `Ctrl+Enter` and `Alt+Enter` pass through.
- Undo: press `Ctrl+Alt+U` within 30 seconds after a conversion, or click the undo button on the box. Undo is no longer possible once you have typed, pressed Enter, an arrow key or another shortcut, clicked the mouse, or moved to another input field. You can change the shortcut in the settings.
- A mouse click, an arrow key, a switch to another window, or a pause of more than 30 seconds clears the collected keystrokes and starts over.

The tray icon menu has: pause for 10 minutes, pause until you resume, settings, about, open the log folder, exit. While paused, the menu also shows a status line and a resume item at the top.

![The General page of the settings window: five pages on the left (General, Program lists, Phrases, No-hint list, About) and, on the right, the start-up option, the undo shortcut Ctrl+Alt+U and the current status](docs/images/settings.png)

The General page of the settings, where you change the start-up option and the undo shortcut. The other pages hold the lists of programs where Enter is held back or ForgotShift is turned off, the phrase sources, and the no-hint list.

![The About page: ForgotShift version 1.0.1, the GitHub link of the project, the MIT License, a Third-party licenses button and a disclaimer](docs/images/about.png)

The About page shows the version, the project link and the license. The full third-party license texts open from here.

## Importing Microsoft Bopomofo phrases

| Source | Content | How it is used |
|---|---|---|
| `%APPDATA%\Microsoft\IME\15.0\IMETC\TCEUDP.UPT` | Phrases you added yourself | Used whenever the reading matches exactly |
| `TCHFTL.DAT` in the same folder | Phrases the IME learned | Preferred during word selection |
| A text file exported by the Microsoft Bopomofo phrase tool | Phrases you added yourself | A fallback when the first file cannot be read; choose the file on the phrases page of the settings. Once chosen it is always read and used like the first file; a phrase found in both counts once |

- The files are only read. They are not changed and not copied anywhere. They are read again at every start.
- Only Chinese phrases of 2 to 9 characters are used. Other entries are skipped, and the settings page shows how many were skipped and why.
- If a file is missing, locked or not in the expected format, the program still starts and simply does not use that source (the other sources and the built-in dictionary are used as usual). The settings page shows the reason.
- The first two sources can be turned on and off separately on the phrases page of the settings. The exported text file is not affected by those two switches; to stop using it, press the clear button on the same page.

The built-in dictionary comes from [McBopomofo](https://github.com/openvanilla/McBopomofo).

## Privacy

**Why it watches the keyboard**

To tell while you type whether your keystrokes are Bopomofo, the program has to see every keystroke. The tool cannot work without this, and you should know it before you use it.

**What is saved to disk**

| File | Content |
|---|---|
| `%APPDATA%\ForgotShift\settings.json` | Settings. If this file is damaged or cannot be read, it is renamed to `settings.json.corrupt-<number>` and kept with its original content |
| `%APPDATA%\ForgotShift\no-hint.json` | The no-hint list: text you converted and then restored with undo. **This is the only typed content that is ever written to disk.** You can view it, delete entries and clear it on the no-hint page of the settings. If this file is damaged, it is renamed to `no-hint.json.corrupt-<number>`. If it cannot be read at start-up, it stays where it is and is renamed only when the list is next saved. The renamed copies keep the original content; clearing the list deletes them too |
| `%LOCALAPPDATA%\ForgotShift\logs\` | Log files. They hold only a time, a module name, a code and, for some codes, one number (such as a system error code); see [docs/log-codes.md](docs/log-codes.md) (in Chinese). Each file is at most 512 KB and 3 files are kept |

Everything else you type stays in memory and is cleared when the keystroke buffer starts over. The log never contains keystrokes, original text, converted text, window titles or phrase content.

In a password field no hint is shown, Enter is not held back, and nothing is saved. In a standard Windows password box the keystrokes are not analyzed at all. A password field that a program draws itself, such as one on a web page, can only be identified at the moment a hint is about to be shown; until then its keystrokes are kept in memory like those of any other field, and they are cleared as soon as the field is identified.

**No network features**

This version of the program has no network features. The GitHub link on the About page is handed to your default browser; the program itself does not connect.

You can check this yourself:

1. **Look at the system libraries the exe imports.** In this repository, run `cargo run -p xtask -- imports <path to ForgotShift.exe>`. It fails if `winhttp.dll`, `wininet.dll`, `urlmon.dll` or `ws2_32.dll` appears. CI runs this check on every build.
2. **Look at the dependencies.** `cargo run -p xtask -- no-network` checks that no network-related crate is among the dependencies.
3. **Watch the connections while it runs.** While the program is running, the following PowerShell command should report that no connection was found:

   ```powershell
   Get-NetTCPConnection -OwningProcess (Get-Process ForgotShift).Id
   ```

   You can also open the Network tab of Resource Monitor; `ForgotShift.exe` should not appear in the list.

## Specification and known limitations

| Item | Condition | Scope and exceptions |
|---|---|---|
| Detection is active | The IME is in English mode, or the current keyboard is an English keyboard | Not in password fields, games in exclusive full-screen mode (Direct3D), Windows presentation mode, with CapsLock on, in programs on the disabled list, or while paused. If the IME state cannot be read, it is treated as Chinese mode and no hint is shown |
| A hint is shown | At least 2 complete Bopomofo syllables and at least one letter key | No hint for digits only (phone numbers, dates, quantities), capital letters typed with Shift, English words that happen to be valid syllables (such as `up`, `no`), or text on the no-hint list |
| Enter is held back | At least 3 complete syllables, the result contains at least one word of 2 or more characters, and the hint is already visible | Only in programs on the list. The default list is `LINE.exe`, `chrome.exe`, `msedge.exe` |
| Convert | Shift twice within 400 milliseconds | Cancelled without sending any key if the window or input field changed beforehand. If it changes, or you click the mouse, while the conversion is running, the conversion stops there: part of the mistyped text may already be deleted, and this conversion cannot be undone |
| Undo | `Ctrl+Alt+U` within 30 seconds after a conversion | Same input field; since the conversion nothing typed, no Enter, arrow key or other shortcut pressed, and no mouse click |
| Phrases | Chinese phrases of 2 to 9 characters with one reading per character | Others are skipped |
| No-hint list | At most 1,000 entries; the oldest is dropped when full | An entry longer than 256 characters is not stored. Only an exact match is skipped: while you are part-way through the text, or after you type more, the hint still appears |
| Program lists | At most 200 entries each | Use the executable name, for example `notepad.exe` |

Known limitations:

- Only the Standard (Dachen) layout of Microsoft Bopomofo is supported. Other layouts such as ETen and Hsu, and other IMEs, are not.
- Clicking a Send button with the mouse cannot be held back.
- It does not work in programs that run as administrator, because Windows does not let a normal program send keys to them.
- It does not work in Windows Terminal, which reports neither the IME state nor the caret position, so no hint is shown and nothing is converted.
- During a conversion the original characters are deleted one at a time, about 10 milliseconds each, so a longer sentence takes longer (about 0.3 seconds for 32 keys). Some programs drop keys that arrive in a single batch.
- When the wrong homophone is chosen, you can only undo, or fix the text yourself after converting.
- No hint is shown in programs that do not report whether a field is a password field: a hint appears only when the field is known not to be one. LINE, Chrome, Edge, Excel and Notepad report it; a few programs that draw their own input fields may not.
- If you mistype one syllable in the middle of a short phrase, recognition starts again only after the next space (first tone) or non-Bopomofo key; if no such key follows, the rest gets no hint. Enter is not held back when the newly recognized part has fewer than 3 syllables. For example, with the keys of the second character of 明天早上 in the wrong order, only 早上 gets a hint and Enter sends the text as typed.
- Neutral-tone readings that the built-in dictionary does not list are not recognized, for example sentence-final particles such as 喔 or 囉 typed with the neutral tone, or the 當 of 妥當 typed with the neutral tone. The hint disappears when you reach that syllable, and you have to handle that part yourself.
- The undo hotkey is registered with the system. While ForgotShift is paused, and in programs on the disabled list, the key combination is still taken by ForgotShift and the program does not receive it. If it clashes with a shortcut of another program, choose a different one on the General page of the settings.
- A game running in a borderless window does not count as full screen, so detection stays active. To keep hints out of a game, add its executable to the disabled list.
- Nothing is converted automatically. You always press a key or click the box.
- The exe is not code-signed; see the SmartScreen note above.

## Building from source

You need:

- Windows 11, 64-bit.
- [Rust](https://rustup.rs/). `rust-toolchain.toml` pins version 1.100.1, and rustup installs it on the first build.
- Visual Studio Build Tools with "Desktop development with C++".

```powershell
cargo build --release --locked -p forgotshift-app
cargo test --workspace --locked
cargo run --locked -p xtask -- package target\release\ForgotShift.exe dist --local
```

The third command checks the exe and puts `ForgotShift.exe`, `LICENSE`, `THIRD-PARTY-NOTICES.md` and `SHA256SUMS.txt` into the `dist` folder.

An exe you build yourself contains the source paths of its dependencies, and those paths include your Windows account name. Packaging therefore refuses such an exe by default; with `--local` it continues and prints a reminder. Keep this in mind before you give the exe to someone else. The exe files released from this repository are all built by CI.

Other checks:

```powershell
cargo run --locked -p xtask -- no-network
cargo install cargo-about --locked --version 0.9.3 --features cli
cargo run --locked -p xtask -- notices --check
```

**Dependencies**

| Package | Version | Purpose |
|---|---|---|
| `windows`, `windows-numerics` | 0.101.0 | Calls to Windows |
| `serde`, `serde_json` | 1.0.230, 1.0.157 | Reading and writing the settings file |
| `winresource` (build time only) | 0.1.34 | Puts the version information into the exe |
| McBopomofo dictionary data | commit `be42b29` (2026-12-22) | Built-in dictionary; see [vendor/mcbopomofo](vendor/mcbopomofo/README.md) |

The packages that end up in the exe, including indirect dependencies, and the procedural macros used at compile time are listed with their license texts in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Only the packages used by the build script (`winresource` and its dependency) are not in that list. `Cargo.lock` holds the exact versions.

## License and third-party notices

This project is licensed under the [MIT License](LICENSE).

The third-party components and their license texts are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). The same text is embedded in the program (About page, "Third-party licenses"). The built-in dictionary comes from McBopomofo (MIT); its multi-character words originate from libtabe (BSD).

The released exe contains parts of Microsoft's C and C++ runtime libraries (the Visual C++ runtime and the Universal C Runtime). That code stays under Microsoft's terms and is not covered by the MIT license.

The program contains no font files. Its text uses Microsoft JhengHei UI, which ships with Windows; on a computer without that font it uses the system's default interface font.

Unofficial project: it is not affiliated with Microsoft, LINE, Google or GitHub.
