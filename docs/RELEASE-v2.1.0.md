# pdfword v2.1.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。這一版新增 Markdown 輸出，並改善安裝程式。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。

程式與安裝程式均未簽章，Windows 可能在下載、安裝或首次執行時顯示警告，例如「不明的發行者」。請從下方的 GitHub Release 下載，並核對 SHA-256。

可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.1.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 輸出 ODF 1.3。字型替代、換行與分頁可能隨文書軟體而異。 |
| Markdown | 供離線閱讀與編輯。只保留文字、表格、圖片與超連結，不保留版面、頁首與頁尾。 |

Markdown 輸出：

- 採用 CommonMark 與 GFM 表格，有合併儲存格的表格改用 HTML 標籤。
- 圖片存在 `.md` 旁同名的 `.files` 資料夾，搬移時請一起帶走。沒有圖片時不建立。
- `.md` 或 `.files` 資料夾任一已存在，就視為同名。
- Markdown 不覆寫既有檔案。圖形介面選擇「覆寫」時改為自動加序號，命令列則回報錯誤，加上 `--overwrite` 也一樣。

安裝程式：

- 升級時沿用原本的安裝位置，仍可在安裝畫面修改。
- 為所有使用者建立桌面捷徑，解除安裝時移除。使用者自己建立的捷徑不受影響。
- 安裝或升級完成後可選擇啟動程式，預設勾選。靜默安裝與修復不會啟動。

DOCX 與 ODT 的轉換結果和 v2.0.0 相同。

限制：

- 不含 OCR，掃描型 PDF 只會得到圖片。
- 沒有框線的表格在 Markdown 中不會變成表格，欄位以空白分開。
- Markdown 的側欄依垂直位置插在段落之間，可能落在標題與內文中間。
- 由 v0.1.3 升級時不會沿用自訂的安裝位置，會改裝到 `C:\Program Files\pdfword`，可在安裝畫面自行修改。
- 不轉換需要密碼或禁止複製內容的檔案，也不支援公開金鑰與自訂的加密方式。
- 少數 JBIG2 延伸編碼與高通量編碼（HTJ2K）的 JPEG 2000 圖片不支援，會留白並列出警告。
- 檔案上限為 128 MiB、4,096 頁。

建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

### SHA-256

| 檔案 | 雜湊值 |
| --- | --- |
| `pdfword-2.1.0-x64.msi` | `3d3aea6e977d19a821fb0cf32f3e0f9a80243d6294e64f734009e1fd0498de80` |
| `pdfword-2.1.0-portable-x64.zip` | `c97bc6c802d74f59d98ca98203d8c0870f6436271d311e61dc5e465122bbb2c0` |

### 驗收結果

除另有說明外，MSI 於 2026-12-27 在隔離的 GitHub Hosted Windows Server 2025 上，以靜默方式安裝驗收。

| 項目 | 結果 |
| --- | --- |
| 全新安裝、重複安裝與修復 | 通過。安裝到預設位置，以及含中文與空白的自訂位置。安裝的檔案雜湊正確，修復會補回刪除的檔案並留在原位置。 |
| 從自訂位置的 v2.0.0 升級 | 通過。沒有指定位置時留在原位置，預設位置沒有多出資料夾。 |
| 從 v1.0.0 與 v0.1.3 升級 | 通過。舊版登錄與 `pdfium.dll` 已移除。v0.1.3 改裝到預設位置，沒有沿用原本的位置。 |
| 升級後的狀態 | 通過。清單中只有一個 pdfword，使用者設定保留。 |
| 阻擋降版 | 通過。v2.0.0、v1.0.0 與 v0.1.3 的 MSI 都拒絕安裝，v2.1.0 保持完整。 |
| 解除安裝 | 通過。登錄、捷徑與安裝的檔案已移除，使用者設定與自行建立的捷徑保留。 |
| 靜默安裝 | 通過。安裝、升級與修復後都沒有啟動程式。 |
| 安裝目錄寫入防護 | 通過。安裝在 Program Files 之下時，一般使用者無法修改安裝的檔案，也無法在安裝目錄建立檔案。 |
| 一般使用者的命令列轉換 | 通過。DOCX、ODT 與含圖片的 Markdown 轉換成功，既有的 Markdown 沒有被覆寫。兩個程序同時寫入同名 DOCX 時不會互相覆寫。 |
| 安裝版的圖形介面 | 啟動通過，沒有載入 PDFium。 |
| 互動式升級與轉換 | 通過。使用者於 2026-12-27 在自己的 Windows 電腦上，由裝在 E 槽自訂位置的 v2.0.0 以 MSI 互動式升級，沿用原位置，完成後可啟動並轉換 Markdown，清單中只有一個 pdfword。 |
| 圖形介面的 Markdown 轉換 | 通過。以封裝前的組建在 Windows 11 轉換 2 份合成 PDF，並從清單開啟結果。 |
| 免安裝版 | 較早建置的同版 ZIP 解壓到含中文與空白的資料夾後，命令列轉換 DOCX、ODT 與 Markdown 成功，圖形介面可以啟動。這次發布的 ZIP 內執行檔與它逐位元組相同。 |

未驗收的項目：exFAT 隨身碟、安裝失敗時的回復、圖形介面的 ODT 轉換，以及 `.md` 沒有關聯程式時的開啟方式。

安全方面只做了下列檢查：

- `cargo audit` 列出 1 則漏洞：zbus 5.19.0 的 [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)，可造成阻斷服務。它只存在於 Slint 的 Linux 相依，Windows 的相依樹與發布的執行檔都沒有它，等 Slint 更新後再處理。另有 7 則套件停止維護與 6 則版本已撤回的提醒。
- 引擎 0.10.0 的 `convert` 加入 Markdown 後做過 240 秒的模糊測試，執行 3,963 次，增加 235 個新輸入，沒有發現問題。

這是短時間的測試，沒有進行完整的安全審查。

## English

pdfword converts PDFs in batches offline on Windows x64. This version adds Markdown output and improves the installer. Both the installer and portable package include the GUI, CLI, and license notices.

The application and installer are unsigned. Windows may show a warning, such as "Unknown publisher", when you download, install, or first run them. Download them from the GitHub Release below and check the SHA-256 hashes.

Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.1.0).

| Output format | Description |
| --- | --- |
| DOCX (default) | For editing in Word. Keeps paragraphs, tables, images, headers, footers, page numbers, and hyperlinks. |
| ODT | Produces ODF 1.3. Font substitution, line wrapping, and pagination may vary across office applications. |
| Markdown | For offline reading and editing. Keeps only text, tables, images, and hyperlinks, not the layout, headers, or footers. |

Markdown output:

- Uses CommonMark and GFM tables. Tables with merged cells use HTML tags.
- Images are saved in a `.files` folder with the same name next to the `.md` file. Move them together. The folder is not created when there are no images.
- If either the `.md` file or the `.files` folder already exists, the name is treated as taken.
- Markdown never overwrites existing files. When "覆寫" (overwrite) is selected in the GUI, a number is added to the name instead. The CLI reports an error, even with `--overwrite`.

Installer:

- Upgrades keep the existing installation location, which can still be changed during setup.
- A desktop shortcut is created for all users and removed on uninstallation. Shortcuts that users created themselves are not affected.
- After installation or an upgrade, you can choose to start the application. This is selected by default. Silent installation and repair do not start it.

DOCX and ODT conversion results are the same as in v2.0.0.

Limitations:

- OCR is not included. Scanned PDFs produce images only.
- Tables without borders do not become tables in Markdown. Their columns are separated by spaces.
- Sidebars in Markdown are placed between paragraphs by vertical position and may appear between a heading and its text.
- Upgrades from v0.1.3 do not keep a custom installation location. The application is installed to `C:\Program Files\pdfword` instead, which you can change during setup.
- Files that require a password or prohibit copying are not converted. Public-key and custom encryption are not supported.
- A few JBIG2 extension codings and JPEG 2000 images with high-throughput coding (HTJ2K) are not supported. The images are left blank with a warning.
- Files are limited to 128 MiB and 4,096 pages.

Run conversions as a standard user and use a non-shared output directory writable only by trusted users.

### SHA-256

| File | Hash |
| --- | --- |
| `pdfword-2.1.0-x64.msi` | `3d3aea6e977d19a821fb0cf32f3e0f9a80243d6294e64f734009e1fd0498de80` |
| `pdfword-2.1.0-portable-x64.zip` | `c97bc6c802d74f59d98ca98203d8c0870f6436271d311e61dc5e465122bbb2c0` |

### Acceptance results

Unless otherwise noted, the MSI was tested on 2026-12-27 on an isolated GitHub-hosted Windows Server 2025 machine, using silent installation.

| Item | Result |
| --- | --- |
| Clean installation, repeated installation, and repair | Passed, both at the default location and at a custom location with Chinese characters and spaces. The installed files have the expected hashes, and repair restores a deleted file in the same location. |
| Upgrade from v2.0.0 at a custom location | Passed. Without a specified location, it stayed in place, and no folder was created at the default location. |
| Upgrade from v1.0.0 and v0.1.3 | Passed. The old registration and `pdfium.dll` were removed. v0.1.3 moved to the default location and did not keep its original one. |
| State after upgrades | Passed. Only one pdfword entry was listed, and user settings were kept. |
| Downgrade blocking | Passed. The v2.0.0, v1.0.0, and v0.1.3 MSIs all refused to install, and v2.1.0 remained intact. |
| Uninstallation | Passed. The registration, shortcuts, and installed files were removed. User settings and a shortcut created by the user were kept. |
| Silent installation | Passed. The application did not start after installation, upgrades, or repair. |
| Installation directory write protection | Passed. When installed under Program Files, a standard user could not modify the installed files or create files in the installation directory. |
| CLI conversion as a standard user | Passed. DOCX, ODT, and Markdown with an image were converted, and existing Markdown output was not overwritten. Two processes writing the same DOCX file name at the same time did not overwrite each other. |
| GUI in the installed package | Startup passed, and PDFium was not loaded. |
| Interactive upgrade and conversion | Passed. On 2026-12-27, a user upgraded v2.0.0 interactively with the MSI on their own Windows computer, from a custom location on drive E. The location was kept, the application started afterwards and converted to Markdown, and only one pdfword entry was listed. |
| Markdown conversion in the GUI | Passed. A build made before packaging converted two synthetic PDFs on Windows 11, and a result was opened from the list. |
| Portable package | An earlier ZIP of the same version was extracted to a folder with Chinese characters and spaces. The CLI converted to DOCX, ODT, and Markdown, and the GUI started. The executables in the released ZIP are byte-for-byte identical to those. |

Not tested: exFAT drives, rollback after a failed installation, ODT conversion in the GUI, and opening `.md` files without an associated application.

Only the following security checks were performed:

- `cargo audit` reported 1 vulnerability: [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) in zbus 5.19.0, which can cause a denial of service. It exists only in Slint's Linux dependencies. Neither the Windows dependency tree nor the released executables contain it, and it will be addressed after Slint is updated. The audit also reported 7 unmaintained packages and 6 yanked versions.
- The `convert` target of engine version 0.10.0, which now includes Markdown, was fuzzed for 240 seconds. It ran 3,963 times and added 235 new inputs. No problems were found.

These were short tests, and a full security review was not carried out.
