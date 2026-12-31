# 小麥注音詞庫（McBopomofo）

`data.txt` 是 ForgotShift 內建詞庫的來源，建置時由 `crates/engine/build.rs` 轉成精簡格式包進執行檔。

| 項目 | 內容 |
|---|---|
| 上游 | <https://github.com/openvanilla/McBopomofo> |
| 版本 | commit `be42b296b2c1b1b88af8d5cc16592ea4b02a35c7`（2026-12-22） |
| 授權 | MIT，全文見同資料夾的 `LICENSE.txt` |
| 取得日期 | 2026-12-27 |
| SHA-256 | `3d49dd7d2e7abec6201b2ce78a1993d29f99edb6799e3801447f4ed9caf9fd58` |

## 產生方式

`data.txt` 不在上游 repo 裡，要用上游的建置流程產生。內容沒有經過任何修改。

```bash
git clone https://github.com/openvanilla/McBopomofo
cd McBopomofo
git checkout be42b296b2c1b1b88af8d5cc16592ea4b02a35c7
cd Source/Data
make data.txt
sha256sum data.txt
```

需要 Python 3.9 以上與 `make`，不需要額外套件。

## 更新詞庫

1. 用上面的步驟在新的 commit 重新產生 `data.txt`，覆蓋這個資料夾的檔案。
2. 更新這份文件的版本、取得日期與 SHA-256。
3. 執行 `cargo test --workspace`。`crates/engine/tests/` 裡有依賴詞庫內容的測試，選字結果改變時要逐筆確認。
4. 上游的著作權年份或授權有變動時，同步更新 `LICENSE.txt` 與 `THIRD-PARTY-NOTICES.md`。
