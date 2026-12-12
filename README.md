# PDF 轉 Word（pdfword）

Windows x64 桌面程式，可離線將 PDF 批次轉成可編輯的 DOCX 或 ODT。程式提供台灣繁體中文介面，依來源條件重建文字、表格、圖片及閱讀順序。

| 輸出模式 | 適用情況 |
| --- | --- |
| 相容 DOCX（預設） | 優先維持既有轉換與分頁行為。 |
| 結構 DOCX | 將通過驗證的段落、表格、圖說及限定多欄輸出成可編輯的結構。其餘內容採用相容版面。 |
| 原生 ODT | 使用 ODF 1.3 開放文件格式。字型、換行及分頁可能因文書軟體而異。 |

轉換可直接使用內附的 PDFium。Word 與 LibreOffice 可用來開啟和編輯結果。掃描 PDF 需另行進行 OCR；複雜表單、裁切、交疊、整頁旋轉及跨頁語意有適用限制。

使用方式見 [使用說明](docs/使用說明.txt)，封裝內的檔名為 `USER-GUIDE.txt`。

各版本的變更見 [CHANGELOG.md](CHANGELOG.md)。

## 正式下載

[v1.0.0 發布說明](docs/RELEASE-v1.0.0.md) 列出 Windows x64 成品、驗收範圍及已知限制。

- [Portable ZIP](https://github.com/Kaido-MSVC/pdfword/releases/download/v1.0.0/pdfword-1.0.0-portable-x64.zip)
- [MSI 安裝程式](https://github.com/Kaido-MSVC/pdfword/releases/download/v1.0.0/pdfword-1.0.0-x64.msi)
- [SHA256SUMS.txt](https://github.com/Kaido-MSVC/pdfword/releases/download/v1.0.0/SHA256SUMS.txt) 可用來核對下載的封包。

建議以一般使用者權限執行轉換，並將文件存到非共用且只有可信使用者可寫入的資料夾。

程式與安裝程式均未數位簽章。採流式重排，不保證所有 PDF 都能完全還原；不含 OCR。v0.1.1 的 MSI 已在 Windows 11 實機驗證「從 0.1.0 升級安裝」與「解除安裝／重新安裝」，解除安裝會保留使用者設定。完整驗證範圍與限制見 [v0.1.1 發布說明](docs/RELEASE-v0.1.1.md)。舊版封包仍可從 [v0.1.1 Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v0.1.1) 下載。

## 技術組成

| 項目 | 採用 | 授權 |
|---|---|---|
| GUI | Slint 1.18.1（winit + femtovg/software 渲染） | Slint Royalty-free 2.0（需顯示 AboutSlint，已放在「說明 → 關於」） |
| PDF 解析 | PDFium 161.0.8206.0（bblanchon/pdfium-binaries）及 pdfium-render 0.9.5 的 8125 API | PDFium 及所含元件依各自授權；Rust 繫結為 MIT／Apache-2.0 |
| DOCX | docx-rs 0.4.22 | MIT |
| ODT | ODF 1.3、quick-xml 0.41.0、zip 8.6.0 | MIT |
| 平行處理 | rayon 1.12.0 | MIT/Apache-2.0 |
| 檔案對話方塊 | rfd 0.18.0 | MIT |
| 連結器 | LLVM lld-link 23（`.cargo/config.toml`），靜態 CRT | 建置工具，不散布 |
| 安裝程式 | WiX Toolset 7 + WixToolset.UI.wixext | 建置工具；需接受 OSMF EULA（`-acceptEula wix7`） |

除 Slint 外，所有隨程式散布的 crate 皆為 MIT/Apache-2.0/BSD/Zlib/ISC/Unicode 等寬鬆授權；`scripts/gen-notices.py` 會檢查並在發現其他授權時中止。

## 建置

需要：Rust stable-x86_64-pc-windows-msvc、Visual Studio（MSVC 程式庫與 Windows SDK）、LLVM（`C:\Program Files\LLVM\bin\lld-link.exe`）、Python 3（只用標準函式庫）、WiX 7（`wix`）。

正式封裝使用現有 Portable ZIP 及英文 x64 MSI。建置前先取得鎖定套件。第三方標準授權由 `D:\licenses` 提供，可用環境變數 `PDFWORD_LICENSE_DIR` 指向其他本機條文庫。

```powershell
pwsh -File scripts\fetch-pdfium.ps1   # 下載 PDFium 到 vendor\pdfium（驗證 SHA-256）
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo run                             # 開發執行（debug 版會從 vendor\pdfium 載入 DLL）
cargo test                            # 單元測試 + 整合測試（缺 pdfium.dll 時整合測試略過並顯示警告）
$env:PDFWORD_REQUIRE_PDFIUM=1; cargo test -- --show-output   # 缺 DLL 改為失敗；每個整合測試會印出「已執行：<名稱>」
pwsh -File scripts\build.ps1          # 產生 dist\pdfword-<版本>-portable-x64.zip 與 dist\pdfword-<版本>-x64.msi
```

封裝隨附 `pdfword-cli.exe`。用法為 `pdfword-cli.exe "輸入.pdf" "輸出.docx"`，加上 `--analyzer` 可選用結構 DOCX，改用 `.odt` 副檔名則輸出原生 ODT。預設略過既有同名檔，需覆寫時加上 `--overwrite`。

## 程式結構

```
src/extract.rs        PDFium → PageData（字元、圖片、框線、向量圖；以頁為單位加鎖）
src/layout/           版面分析：lines（行）、columns（多欄閱讀順序）、tables（框線表格）、
                      blocks（段落／對齊／標題）、figures（向量圖點陣化）
src/writer.rs         PageLayout → DOCX（流式；頁面尺寸改變才分節）
src/fonts.rs          PDF 字型 → Word 字型對應
src/convert.rs        單檔流程（暫存檔 → 改名，取消／失敗不留殘檔）
src/job.rs            批次佇列、輸出路徑規劃、取消、進度事件
src/settings.rs       %APPDATA%\pdfword\settings.json
src/main.rs、ui/      Slint 介面
installer/            WiX 7 安裝程式
scripts/              下載、建置、授權聲明、圖示與開發測試工具
```

## 開發工具

- `cargo run --example dump -- <檔案.pdf>`：列出版面分析結果（`DUMP_LINES=1` 另列出行，`DUMP_RULINGS=1` 另列出框線）
- `cargo run --example glyphs -- <檔案.pdf>`：列出第一頁每個字元的原始字框、原點、字型與繪製模式
- `cargo run --example convert -- <in.pdf> <out.docx>`：命令列轉換
- `scripts\word-check.ps1 <docx...>`：以 Word 開啟驗證並匯出 PDF
- `scripts\make-fixtures.ps1`：以 Edge 由 `tests\fixtures\src\*.html` 產生測試 PDF
- `scripts\ui-e2e.ps1 [-Exe <路徑>]`：以 UI Automation 操作 GUI 做端到端轉換測試

## 專案授權與測試資料

專案程式碼依 [MIT](LICENSE) 授權，第三方元件依各自條款授權，請保留其授權文件。官方空白公文測試檔另依來源網站宣告使用，出處及檔案核對資訊見 [測試資料來源](tests/fixtures/README.md)。
