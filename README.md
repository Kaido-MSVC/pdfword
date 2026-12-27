# PDF 轉 Word（pdfword）

Windows x64 桌面程式，可離線將 PDF 批次轉成可編輯的 DOCX、ODT 或 Markdown。程式提供台灣繁體中文介面，以純 Rust 撰寫，不需要另外安裝或附帶 DLL。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 使用 ODF 1.3 開放文件格式。字型、換行及分頁可能因文書軟體而異。 |
| Markdown | 供離線閱讀與編輯。只保留文字、表格、圖片與超連結，不保留版面、頁首與頁尾。 |

Markdown 採用 CommonMark 與 GFM 表格，有合併儲存格的表格改用 HTML 標籤。圖片存在 `.md` 旁同名的 `.files` 資料夾，搬移時請一起帶走，沒有圖片時不建立。`.md` 或這個資料夾任一已存在就視為同名。Markdown 不覆寫既有檔案，選擇「覆寫」時改為自動加序號。

無法編輯的內容會轉成圖片並列出警告。正文旁的窄側欄會保留在原位置的文字框，可以編輯，但不隨正文移動。Markdown 則依垂直位置插在段落之間。

限制：

- 不含 OCR，掃描 PDF 只會得到圖片。
- 沒有框線的表格在 Markdown 中不會變成表格，欄位以空白分開。
- 需要密碼才能開啟，或權限禁止複製內容的 PDF 不轉換。
- 不需密碼的加密檔支援 RC4、AES-128 與 AES-256，不支援公開金鑰等其他加密方式。

使用方式見 [使用說明](docs/使用說明.txt)，封裝內的檔名為 `USER-GUIDE.txt`。

各版本的變更見 [CHANGELOG.md](CHANGELOG.md)。

## 正式下載

[v2.0.0 發布說明](docs/RELEASE-v2.0.0.md) 列出 Windows x64 成品、驗收範圍及已知限制。

- [Portable ZIP](https://github.com/Kaido-MSVC/pdfword/releases/download/v2.0.0/pdfword-2.0.0-portable-x64.zip)
- [MSI 安裝程式](https://github.com/Kaido-MSVC/pdfword/releases/download/v2.0.0/pdfword-2.0.0-x64.msi)
- [SHA256SUMS.txt](https://github.com/Kaido-MSVC/pdfword/releases/download/v2.0.0/SHA256SUMS.txt) 可用來核對下載的封包。

舊版仍可下載：[v1.0.0 Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v1.0.0)、[v1.0.0 發布說明](docs/RELEASE-v1.0.0.md)。更早的版本見 [v0.1.1 發布說明](docs/RELEASE-v0.1.1.md) 與 [Releases](https://github.com/Kaido-MSVC/pdfword/releases)。

建議以一般使用者權限執行轉換，並將文件存到非共用且只有可信使用者可寫入的資料夾。

程式與安裝程式均未數位簽章。不保證所有 PDF 都能完全還原。

## 技術組成

| 項目 | 採用 | 授權 |
|---|---|---|
| GUI | Slint 1.19.1（winit + femtovg/software 渲染） | Slint Royalty-free 2.0（需顯示 AboutSlint，已放在「說明 → 關於」） |
| PDF 解析與 DOCX、ODT、Markdown 輸出 | [stardust-sea-pdf](https://github.com/Kaido-MSVC/stardust-sea-pdf) 0.10.0 | MIT；內含的 JPEG 元件另依 MIT／Apache-2.0 與 IJG |
| 平行處理 | rayon 1.12.0 | MIT/Apache-2.0 |
| 檔案對話方塊 | rfd 0.18.0 | MIT |
| 連結器 | LLVM lld-link 23（`.cargo/config.toml`），靜態 CRT | 建置工具，不散布 |
| 安裝程式 | WiX Toolset 7 + WixToolset.UI.wixext | 建置工具；需接受 OSMF EULA（`-acceptEula wix7`） |

除 Slint 外，所有隨程式散布的 crate 皆為 MIT/Apache-2.0/BSD/Zlib/ISC/Unicode 等寬鬆授權；`scripts/gen-notices.py` 會檢查並在發現其他授權時中止。

## 建置

需要：Rust stable-x86_64-pc-windows-msvc、Visual Studio（MSVC 程式庫與 Windows SDK）、LLVM（`C:\Program Files\LLVM\bin\lld-link.exe`）、Python 3（只用標準函式庫）、WiX 7（`wix`）。

正式封裝使用現有 Portable ZIP 及英文 x64 MSI。建置前先取得鎖定套件。第三方標準授權由 `D:\licenses` 提供，可用環境變數 `PDFWORD_LICENSE_DIR` 指向其他本機條文庫。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo run                             # 開發執行
cargo test                            # 單元測試與整合測試
pwsh -File scripts\build.ps1          # 產生 dist\pdfword-<版本>-portable-x64.zip 與 dist\pdfword-<版本>-x64.msi
```

封裝隨附 `pdfword-cli.exe`。用法為 `pdfword-cli.exe "輸入.pdf" "輸出.docx"`，改用 `.odt` 或 `.md` 副檔名則輸出 ODT 或 Markdown。預設略過既有同名檔，需覆寫時加上 `--overwrite`。Markdown 不覆寫，`.md` 或 `.files` 資料夾已存在時回報錯誤。加上 `--version` 只顯示版本。

## 程式結構

```
src/convert.rs        單檔流程（檢查路徑與格式、讀取、轉換）
src/extract.rs        讀取來源檔案，以及無法轉換的原因
src/stardust.rs       呼叫 stardust-sea-pdf，寫入暫存檔後提交；整理警告與需要核對的原因
src/output.rs         輸出檔命名、暫存檔與不覆寫的提交
src/markdown.rs       Markdown 與圖片資料夾的寫入、提交與收回
src/job.rs            批次佇列、取消、進度事件
src/cli.rs            命令列的參數與流程
src/settings.rs       %APPDATA%\pdfword\settings.json
src/glass.rs          毛玻璃外觀與系統透明效果的偵測
src/main.rs、ui/      Slint 介面
installer/            WiX 7 安裝程式
scripts/              建置、授權聲明、圖示與開發測試工具
```

## 開發工具

- `cargo run --release --example batch -- <docx|odt|md> <同時數量> <取消毫秒|-> <輸出資料夾> <PDF…>`：量測批次轉換
- `scripts\word-check.ps1 <docx...>`：以 Word 開啟驗證並匯出 PDF
- `scripts\make-fixtures.ps1`：以 Edge 由 `tests\fixtures\src\*.html` 產生測試 PDF
- `scripts\ui-e2e.ps1 [-Exe <路徑>]`：以 UI Automation 操作 GUI 做端到端轉換測試

## 專案授權與測試資料

專案程式碼依 [MIT](LICENSE) 授權，第三方元件依各自條款授權，請保留其授權文件。官方空白公文測試檔另依來源網站宣告使用，出處及檔案核對資訊見 [測試資料來源](tests/fixtures/README.md)。
