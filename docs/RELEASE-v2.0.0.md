# pdfword v2.0.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。這一版改用以 Rust 撰寫的 stardust-sea-pdf 解析 PDF 並輸出 DOCX 與 ODT，移除舊引擎，套件不再附帶 `pdfium.dll`。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。程式與安裝程式均未簽章。

可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.0.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 輸出 ODF 1.3。字型替代、換行與分頁可能隨文書軟體而異。 |

主要變更：

- 正文旁的窄側欄會放在原位置的文字框，可以編輯，但不隨正文移動。
- 不需密碼的加密檔支援 RC4、AES-128 與 AES-256，圖片支援 JBIG2 與 JPEG 2000。
- 檔案結構損壞時嘗試修復一次。檔案已修復、內容不完整或幾乎沒有內容時會提示核對，並列出各頁的警告。
- 視窗加入毛玻璃外觀，可以關閉。

由舊版更新時，原本選用舊引擎的設定會改為相同格式的 DOCX 或 ODT，只轉換一次。命令列的 `--compatibility` 與 `--analyzer` 已移除，使用時會回報錯誤。`--stardust` 仍可使用，但沒有作用。

不再支援：

- 高通量編碼（HTJ2K）的 JPEG 2000 圖片，會留白並列出警告。
- 已加密而且交叉引用損壞的檔案，以及加密標示不符合標準的檔案。

限制：

- 不含 OCR，掃描型 PDF 只會得到圖片。
- 不轉換需要密碼或禁止複製內容的檔案，也不支援公開金鑰與自訂的加密方式。
- 少數 JBIG2 延伸編碼不支援，會留白並列出警告。
- 檔案上限為 128 MiB、4,096 頁。

建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

### SHA-256

| 檔案 | 雜湊值 |
| --- | --- |
| `pdfword-2.0.0-x64.msi` | `9f55e1e3c09fafb3fa5a47ed30db71da89f54133d3090fc181978fe7d3c2ac9d` |
| `pdfword-2.0.0-portable-x64.zip` | `099fce3413ace35618e84ba71dafa0483d5cf8b7911db351cda0fca48aa61f35` |

### 驗收結果

除另有說明外，MSI 於 2026-12-26 在隔離的 GitHub Hosted Windows Server 2025 上，以靜默方式安裝到預設位置驗收。

| 項目 | 結果 |
| --- | --- |
| 全新安裝、重複安裝與修復 | 通過。安裝的檔案雜湊正確，修復會補回刪除的檔案。 |
| 從 v1.0.0 與 v0.1.3 升級 | 通過。舊版登錄與 `pdfium.dll` 已移除，使用者設定保留。 |
| 舊設定轉換 | 通過。升級後啟動程式，舊引擎的三種輸出設定與缺少該欄位的設定都轉為正確的格式，其他設定不變。 |
| 阻擋降版 | 通過。v1.0.0 與 v0.1.3 的 MSI 都拒絕安裝，v2.0.0 保持完整。 |
| 解除安裝 | 通過。登錄、捷徑與安裝的檔案已移除，使用者設定保留。 |
| 安裝目錄寫入防護 | 通過。一般使用者無法修改安裝的檔案，也無法在安裝目錄建立檔案。 |
| 一般使用者的命令列轉換 | 通過。DOCX 與 ODT 轉換成功，兩個程序同時寫入同名檔案時不會互相覆寫。 |
| 安裝版的圖形介面 | 啟動通過，沒有載入 PDFium。 |
| 互動式安裝與轉換 | 通過。使用者於 2026-12-26 在自己的 Windows 電腦上以 MSI 互動式安裝，並在安裝後成功轉換檔案。 |
| 免安裝版的圖形介面 | 通過。在 Windows 11 以 5 份測試 PDF 轉成 DOCX。 |

未驗收的項目：自訂安裝路徑、非系統磁碟、安裝失敗時的回復，以及圖形介面的 ODT 轉換。

安全方面只做了下列檢查：

- `cargo audit` 沒有發現已知漏洞，另有 7 則套件停止維護與 6 則版本已撤回的提醒。
- 引擎 0.9.1 的 `convert` 做過 60 秒與 240 秒的模糊測試，後者約有 2,700 個新輸入。JPEG 2000、JBIG2 與加密檔的開啟在先前版本各做過 60 至 180 秒。都沒有發現問題。

這是短時間的測試，沒有進行完整的安全審查。

## English

pdfword converts PDFs in batches offline on Windows x64. This version parses PDFs and writes DOCX and ODT with stardust-sea-pdf, which is written in Rust. The legacy engine has been removed, and the packages no longer include `pdfium.dll`. Both the installer and portable package include the GUI, CLI, and license notices. The application and installer are unsigned.

Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.0.0).

| Output format | Description |
| --- | --- |
| DOCX (default) | For editing in Word. Keeps paragraphs, tables, images, headers, footers, page numbers, and hyperlinks. |
| ODT | Produces ODF 1.3. Font substitution, line wrapping, and pagination may vary across office applications. |

Main changes:

- Narrow sidebars next to the body text are placed in text boxes at their original position. They are editable but do not move with the body text.
- Encrypted files that open without a password are supported with RC4, AES-128, and AES-256. JBIG2 and JPEG 2000 images are supported.
- Files with a damaged structure are repaired once. The application asks you to check files that were repaired, are incomplete, or have almost no content, and lists warnings by page.
- The window has an optional translucent glass appearance.

When you update from an earlier version, settings that used the legacy engine are changed once to DOCX or ODT, keeping the same format. The `--compatibility` and `--analyzer` command-line options have been removed and now report an error. `--stardust` is still accepted but has no effect.

No longer supported:

- JPEG 2000 images with high-throughput coding (HTJ2K). They are left blank with a warning.
- Encrypted files with a damaged cross-reference table, and files with nonstandard encryption labels.

Limitations:

- OCR is not included. Scanned PDFs produce images only.
- Files that require a password or prohibit copying are not converted. Public-key and custom encryption are not supported.
- A few JBIG2 extension codings are not supported. The images are left blank with a warning.
- Files are limited to 128 MiB and 4,096 pages.

Run conversions as a standard user and use a non-shared output directory writable only by trusted users.

### SHA-256

| File | Hash |
| --- | --- |
| `pdfword-2.0.0-x64.msi` | `9f55e1e3c09fafb3fa5a47ed30db71da89f54133d3090fc181978fe7d3c2ac9d` |
| `pdfword-2.0.0-portable-x64.zip` | `099fce3413ace35618e84ba71dafa0483d5cf8b7911db351cda0fca48aa61f35` |

### Acceptance results

Unless otherwise noted, the MSI was tested on 2026-12-26 on an isolated GitHub-hosted Windows Server 2025 machine, using silent installation at the default location.

| Item | Result |
| --- | --- |
| Clean installation, repeated installation, and repair | Passed. The installed files have the expected hashes, and repair restores a deleted file. |
| Upgrade from v1.0.0 and v0.1.3 | Passed. The old registration and `pdfium.dll` were removed, and user settings were kept. |
| Conversion of old settings | Passed. When the application started after the upgrade, the three output settings of the legacy engine and settings without that field were changed to the correct format. Other settings did not change. |
| Downgrade blocking | Passed. The v1.0.0 and v0.1.3 MSIs both refused to install, and v2.0.0 remained intact. |
| Uninstallation | Passed. The registration, shortcut, and installed files were removed, and user settings were kept. |
| Installation directory write protection | Passed. A standard user could not modify the installed files or create files in the installation directory. |
| CLI conversion as a standard user | Passed. DOCX and ODT conversions succeeded, and two processes writing the same file name at the same time did not overwrite each other. |
| GUI in the installed package | Startup passed, and PDFium was not loaded. |
| Interactive installation and conversion | Passed. On 2026-12-26, a user installed the MSI interactively on their own Windows computer and converted files successfully after installation. |
| GUI in the portable package | Passed. Five test PDFs were converted to DOCX on Windows 11. |

Not tested: custom installation paths, non-system drives, rollback after a failed installation, and ODT conversion in the GUI.

Only the following security checks were performed:

- `cargo audit` found no known vulnerabilities. It also reported 7 unmaintained packages and 6 yanked versions.
- The `convert` target of engine version 0.9.1 was fuzzed for 60 seconds and 240 seconds. The longer run produced about 2,700 new inputs. JPEG 2000, JBIG2, and the opening of encrypted files were each fuzzed for 60 to 180 seconds in earlier versions. No problems were found.

These were short tests, and a full security review was not carried out.
