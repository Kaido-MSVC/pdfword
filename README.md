# PDF 轉 Word（pdfword）

Windows x64 桌面程式，可離線將 PDF 批次轉成可編輯的 DOCX、ODT、Markdown 或純文字 TXT。程式提供台灣繁體中文介面，以純 Rust 撰寫，不需要另外安裝或附帶 DLL。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 使用 ODF 1.3 開放文件格式。字型、換行及分頁可能因文書軟體而異。 |
| Markdown | 供離線閱讀與編輯。只保留文字、表格、圖片與超連結，不保留版面、頁首與頁尾。 |
| TXT | 只輸出文字，不含圖片、表格框線與版面。掃描檔已有的辨識文字也會輸出。 |

Markdown 採用 CommonMark 與 GFM 表格，有合併儲存格的表格改用 HTML 標籤。圖片存在 `.md` 旁同名的 `.files` 資料夾，搬移時請一起帶走，沒有圖片時不建立。`.md` 或這個資料夾任一已存在就視為同名。Markdown 不覆寫既有檔案，選擇「覆寫」時改為自動加序號。

TXT 的編碼為 UTF-8（沒有 BOM），以 LF 換行，頁與頁之間空一行。完全沒有文字時不產生檔案，並說明可能是掃描檔，或字型缺少文字對照而無法取出。

無法編輯的內容會轉成圖片並列出警告。正文旁的窄側欄會保留在原位置的文字框，可以編輯，但不隨正文移動。Markdown 則依垂直位置插在段落之間。

需要密碼或禁止複製內容的 PDF，可在批次完成後按「輸入密碼…」重新轉換。依開啟方式：

- 使用者密碼：可以轉換。檔案設有使用限制（例如禁止複製、修改或列印）時會列出警告，請確認你有權使用內容。
- 擁有者密碼：可以轉換，沒有使用限制的警告。
- 沒有輸入密碼：不需密碼就能開啟的檔案可以轉換，但禁止複製內容時不轉換，須輸入擁有者密碼。

密碼只用於當次轉換，不會儲存。輸出的檔案沒有密碼保護。

限制：

- 不含 OCR，掃描 PDF 只會得到圖片。輸出 TXT 時，只能取出檔案原本就有的辨識文字。
- 格子密集的表格（例如信用卡申請表）可能無法完整還原，請與原稿核對。
- 沒有框線的表格在 Markdown 中不會變成表格，欄位以空白分開。
- 加密檔支援 RC4、AES-128 與 AES-256，不支援公開金鑰等其他加密方式。

使用方式見 [使用說明](docs/使用說明.txt)，封裝內的檔名為 `USER-GUIDE.txt`。

各版本的變更見 [CHANGELOG.md](CHANGELOG.md)。

## 正式下載

從 [最新版本](https://github.com/Kaido-MSVC/pdfword/releases/latest) 下載 Windows x64 的 MSI 安裝程式、Portable ZIP，以及用來核對封包的 SHA256SUMS.txt。

[v2.4.0 發布說明](docs/RELEASE-v2.4.0.md) 列出這一版的變更、驗收範圍及已知限制。舊版見 [Releases](https://github.com/Kaido-MSVC/pdfword/releases)，以及 [v2.3.0](docs/RELEASE-v2.3.0.md)、[v2.2.0](docs/RELEASE-v2.2.0.md)、[v2.1.0](docs/RELEASE-v2.1.0.md)、[v2.0.0](docs/RELEASE-v2.0.0.md)、[v1.0.0](docs/RELEASE-v1.0.0.md) 與 [v0.1.1](docs/RELEASE-v0.1.1.md) 的發布說明。

由舊版升級時，MSI 會沿用原本的安裝位置，仍可在安裝畫面修改。v0.1.3 的自訂位置除外。

建議以一般使用者權限執行轉換，並將文件存到非共用且只有可信使用者可寫入的資料夾。

程式與安裝程式均未數位簽章，Windows 可能顯示警告。不保證所有 PDF 都能完全還原。

## 技術組成

| 項目 | 採用 | 授權 |
|---|---|---|
| GUI | Slint 1.19.1（winit + femtovg/software 渲染） | Slint Royalty-free 2.0（需顯示 AboutSlint，已放在「說明 → 關於」） |
| PDF 解析與 DOCX、ODT、Markdown、TXT 輸出 | [stardust-sea-pdf](https://github.com/Kaido-MSVC/stardust-sea-pdf) 1.0.0 | MIT；內含的 JPEG 元件另依 MIT／Apache-2.0 與 IJG，Adobe 資料另依 BSD-3-Clause 等聲明 |
| 平行處理 | rayon 1.12.0 | MIT/Apache-2.0 |
| 檔案對話方塊 | rfd 0.18.0 | MIT |
| 連結器 | LLVM lld-link 23（`.cargo/config.toml`），靜態 CRT | 建置工具，不散布 |
| 安裝程式 | WiX Toolset 7 + WixToolset.UI.wixext | 建置工具；需接受 OSMF EULA（`-acceptEula wix7`） |

除 Slint 外，所有隨程式散布的 crate 皆為 MIT/Apache-2.0/BSD/Zlib/ISC/Unicode 等寬鬆授權；`scripts/gen-notices.py` 會檢查並在發現其他授權，或沒有處理的授權檔案時中止。`licenses/ADOBE-NOTICES.txt` 由同一個指令碼擷取，會編入執行檔並顯示在「關於」。

## 建置

需要：Rust stable-x86_64-pc-windows-msvc、Visual Studio（MSVC 程式庫與 Windows SDK）、LLVM（`C:\Program Files\LLVM\bin\lld-link.exe`）、Python 3（只用標準函式庫）、WiX 7（`wix`）。

正式封裝使用現有 Portable ZIP 及英文 x64 MSI。建置前先取得鎖定套件。第三方標準授權由 `D:\licenses` 提供，可用環境變數 `PDFWORD_LICENSE_DIR` 指向其他本機條文庫。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo run                             # 開發執行
cargo test                            # 單元測試與整合測試
pwsh -File scripts\build.ps1          # 產生 dist\pdfword-<版本>-portable-x64.zip 與 dist\pdfword-<版本>-x64.msi
```

封裝隨附 `pdfword-cli.exe`。用法為 `pdfword-cli.exe "輸入.pdf" "輸出.docx"`，改用 `.odt`、`.md` 或 `.txt` 副檔名則輸出 ODT、Markdown 或 TXT。預設略過既有同名檔，需覆寫時加上 `--overwrite`。Markdown 不覆寫，`.md` 或 `.files` 資料夾已存在時回報錯誤。加上 `--password-stdin` 會由標準輸入讀取一行 UTF-8 密碼，只去掉結尾的換行；密碼不能寫在參數裡。加上 `--version` 只顯示版本。

### 更新 stardust-sea-pdf

stardust-sea-pdf 只以標籤發布。修改 `Cargo.toml` 的標籤後執行 `cargo update -p stardust-sea-pdf`，再檢查 `Cargo.lock` 的差異。

cargo 可能順帶把 `bindgen` 相依的 `syn` 換成另一個版本（例如 3.0.9 改為 2.0.119）。這不是必要的變動，還原該行，再以 `cargo metadata --locked --format-version 1` 確認即可。之後的建置與測試都加上 `--locked`。

## 程式結構

```
src/convert.rs        單檔流程（檢查路徑與格式、讀取、轉換）
src/extract.rs        讀取來源檔案，以及無法轉換的原因
src/stardust.rs       呼叫 stardust-sea-pdf，寫入暫存檔後提交；整理警告與需要核對的原因
src/output.rs         輸出檔命名、暫存檔與不覆寫的提交
src/markdown.rs       Markdown 與圖片資料夾的寫入、提交與收回
src/text.rs           TXT 的逐頁讀取與寫入
src/job.rs            批次佇列、取消、進度事件
src/cli.rs            命令列的參數與流程
src/settings.rs       %APPDATA%\pdfword\settings.json
src/glass.rs          毛玻璃外觀與系統透明效果的偵測
src/main.rs、ui/      Slint 介面
installer/            WiX 7 安裝程式
scripts/              建置、授權聲明、圖示與開發測試工具
```

## 開發工具

- `cargo run --release --example batch -- <docx|odt|md|txt> <同時數量> <取消毫秒|-> <輸出資料夾> <PDF…>`：量測批次轉換
- `scripts\word-check.ps1 <docx...>`：以 Word 開啟驗證並匯出 PDF
- `scripts\make-fixtures.ps1`：以 Edge 由 `tests\fixtures\src\*.html` 產生測試 PDF
- `scripts\ui-e2e.ps1 [-Exe <路徑>]`：以 UI Automation 操作 GUI 做端到端轉換測試

## 專案授權與測試資料

專案程式碼依 [MIT](LICENSE) 授權，第三方元件依各自條款授權，請保留其授權文件。官方空白公文測試檔另依來源網站宣告使用，出處及檔案核對資訊見 [測試資料來源](tests/fixtures/README.md)。
