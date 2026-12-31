//! 不開視窗，把提示框的各種狀態畫成 BMP 圖檔，用來檢查外觀。
//!
//! ```text
//! cargo run -p forgotshift-overlay --example render -- <輸出資料夾>
//! ```
//!
//! 每個狀態各畫 100% 和 150% 兩種縮放、動畫的兩個時間點。圖檔合成在深灰色背景上，
//! 方便看出圓角和微光。只在 Windows 上有作用。

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use forgotshift_overlay::{Content, render_offscreen};
    use std::path::PathBuf;
    use std::process::ExitCode;

    /// 合成用的背景色（藍、綠、紅），取自漸層參考圖的背景。
    const BACKDROP: [u8; 3] = [0x36, 0x2F, 0x2B];
    /// BMP 檔頭與資訊區塊的大小，出自 BMP 檔案格式（BITMAPFILEHEADER 14、BITMAPINFOHEADER 40）。
    const FILE_HEADER_LEN: u32 = 14;
    const INFO_HEADER_LEN: u32 = 40;

    let Some(directory) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("用法：render <輸出資料夾>");
        return ExitCode::FAILURE;
    };
    if let Err(error) = std::fs::create_dir_all(&directory) {
        eprintln!("無法建立 {}：{error}", directory.display());
        return ExitCode::FAILURE;
    }
    let contents = [
        ("hint", Content::Hint { preview: "你好嗎".to_owned() }),
        (
            "hint-long",
            Content::Hint {
                preview: "明天早上開會不要遲到，主辦說這次的貓砂懶人包要在中午以前交出去才可以".to_owned(),
            },
        ),
        (
            "blocked",
            Content::Blocked {
                preview: "明天早上開會不要遲到".to_owned(),
                original: "au/6wu0 yl3g;4d9 cjo41j6ul4t62l4".to_owned(),
            },
        ),
        ("converted", Content::Converted { hotkey: "Ctrl+Alt+U".to_owned() }),
        ("notice", Content::Notice { text: "已經有新的輸入，無法還原".to_owned() }),
    ];
    let mut failed = false;
    for (name, content) in &contents {
        for (scale_name, scale) in [("100", 1.0f32), ("150", 1.5)] {
            for elapsed in [0u64, 1_300] {
                let Some(bitmap) = render_offscreen(content, scale, elapsed) else {
                    eprintln!("畫不出來：{name} {scale_name}% {elapsed}ms");
                    failed = true;
                    continue;
                };
                let (width, height) = (bitmap.width as usize, bitmap.height as usize);
                let row_len = (width * 3).div_ceil(4) * 4;
                let mut file = Vec::with_capacity(54 + row_len * height);
                let data_len = (row_len * height) as u32;
                file.extend_from_slice(b"BM");
                file.extend_from_slice(&(FILE_HEADER_LEN + INFO_HEADER_LEN + data_len).to_le_bytes());
                file.extend_from_slice(&0u32.to_le_bytes());
                file.extend_from_slice(&(FILE_HEADER_LEN + INFO_HEADER_LEN).to_le_bytes());
                file.extend_from_slice(&INFO_HEADER_LEN.to_le_bytes());
                file.extend_from_slice(&bitmap.width.to_le_bytes());
                file.extend_from_slice(&bitmap.height.to_le_bytes());
                file.extend_from_slice(&1u16.to_le_bytes());
                file.extend_from_slice(&24u16.to_le_bytes());
                file.extend_from_slice(&[0u8; 24]);
                // BMP 由下往上存。
                for y in (0..height).rev() {
                    let row = &bitmap.pixels[y * width * 4..(y + 1) * width * 4];
                    for pixel in row.as_chunks::<4>().0 {
                        // 像素的顏色已經乘過不透明度，所以只要再加上背景露出來的部分。
                        let alpha = u32::from(pixel[3]);
                        for channel in 0..3 {
                            let backdrop = u32::from(BACKDROP[channel]) * (255 - alpha) / 255;
                            file.push((u32::from(pixel[channel]) + backdrop).min(255) as u8);
                        }
                    }
                    file.resize(file.len() + row_len - width * 3, 0);
                }
                let path = directory.join(format!("{name}-{scale_name}-{elapsed}.bmp"));
                match std::fs::write(&path, file) {
                    Ok(()) => println!("{} {}x{}", path.display(), bitmap.width, bitmap.height),
                    Err(error) => {
                        eprintln!("無法寫入 {}：{error}", path.display());
                        failed = true;
                    }
                }
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("這個範例只在 Windows 上有作用。");
}
