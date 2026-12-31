# libtabe 詞庫的授權聲明

小麥注音（McBopomofo）詞庫裡的多字詞源自 libtabe 的 `tsi.src`，所以 ForgotShift 要一併保留它的著作權聲明。這個資料夾只放聲明，沒有 libtabe 的程式或資料。

| 項目 | 內容 |
|---|---|
| 檔案 | `COPYING`，內容和上游完全相同，沒有修改（上游原文的拼字錯誤也照原樣保留） |
| 來源 | <https://sources.debian.org/src/libtabe/0.2.6-1.2/tsi-src/COPYING/> |
| 授權 | 三條款 BSD，共兩段，另有一行 1996 年的著作權聲明 |
| 取得日期 | 2026-12-27 |
| SHA-256 | `efe0869f6626da81c78537da381117fe64cfe24ac50d2f2b702d90d6d9a81bd4` |

`cargo run -p xtask -- notices` 會把 `COPYING` 的內容放進 `THIRD-PARTY-NOTICES.md`。
