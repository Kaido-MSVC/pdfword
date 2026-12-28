# pdfword v2.2.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。這一版可以輸入密碼，轉換需要密碼或禁止複製內容的檔案。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。

程式與安裝程式均未簽章，Windows 可能在下載、安裝或首次執行時顯示警告，例如「不明的發行者」。請從下方的 GitHub Release 下載，並核對 SHA-256。

可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.2.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 輸出 ODF 1.3。字型替代、換行與分頁可能隨文書軟體而異。 |
| Markdown | 供離線閱讀與編輯。只保留文字、表格、圖片與超連結，不保留版面、頁首與頁尾。 |

輸入密碼：

- 批次照常轉換。全部完成後，清單中有需要密碼或禁止複製的檔案時，可按「輸入密碼…」重新轉換，已完成的檔案不會重轉。
- 可以將同一個密碼套用到所有需要密碼的檔案，密碼不符的檔案會個別標示。禁止複製的檔案須個別輸入。
- 命令列加上 `--password-stdin`，由標準輸入讀取一行 UTF-8 密碼。密碼不能寫在參數裡。
- 密碼只用於當次轉換，不寫入設定、訊息或輸出檔。

三種開啟方式：

| 開啟方式 | 結果 |
| --- | --- |
| 使用者密碼 | 可以轉換。檔案設有使用限制時會列出警告，請確認你有權使用內容。 |
| 擁有者密碼 | 可以轉換，沒有使用限制的警告。 |
| 沒有輸入密碼 | 不需密碼就能開啟的檔案可以轉換，但禁止複製內容時不轉換，須輸入擁有者密碼。 |

其他變更：

- stardust-sea-pdf 更新為 0.12.0，改善清單續行、跨頁儲存格和圖片遮罩，部分檔案的輸出會與 v2.1.0 不同。
- Markdown 文字之間的圖片改用 `<img>` 標籤，依原稿的寬度顯示。
- 清單中兩個來源同名時，分次轉換也不會覆寫另一個來源的輸出，改用序號。
- 安裝規則和 v2.1.0 相同：沿用原本的安裝位置、建立桌面捷徑，完成後可選擇啟動程式。

限制：

- 不含 OCR，掃描型 PDF 只會得到圖片。
- 沒有框線的表格在 Markdown 中不會變成表格，欄位以空白分開。
- Markdown 的側欄依垂直位置插在段落之間，可能落在標題與內文中間。
- 少數 JBIG2 延伸編碼與高通量編碼（HTJ2K）的 JPEG 2000 圖片不支援，會留白並列出警告。
- 檔案上限為 128 MiB、4,096 頁。
- 支援 RC4、AES-128 與 AES-256 加密，不支援公開金鑰與自訂的加密方式。
- 密碼不會儲存。改用其他格式重新轉換時，需要再輸入一次。
- 輸出的檔案沒有密碼保護。
- 密碼上限為 1024 位元組。

建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

### SHA-256

| 檔案 | 雜湊值 |
| --- | --- |
| `pdfword-2.2.0-x64.msi` | `73a58ee9294141cbe72902f6702f4ed1bfec9ba41c692b8657d8df1b38a48442` |
| `pdfword-2.2.0-portable-x64.zip` | `a2e4d964a988df3ac211e8635dcb5f5ed8338e7dc48f09bb28c5ad6c5aca6fe1` |

### 驗收結果

2026-12-28 在 Windows 11 以下列方式驗收，測試用的加密檔都是合成檔。

| 項目 | 結果 |
| --- | --- |
| 密碼轉換 | 通過。涵蓋 AES-128 與 AES-256，正確、錯誤、含前後空白與中文的密碼，使用者與擁有者密碼，以及禁止複製的檔案。 |
| 重試 | 通過。不覆寫清單中其他來源的輸出，也不產生多餘的序號檔。取消後沒有留下暫存檔，可以再次轉換。 |
| 圖形介面 | 通過。以封裝內的執行檔操作密碼視窗、套用到多個檔案、移除與清除清單。深色、淺色與毛玻璃效果以同一份程式碼的開發組建檢查。 |
| 引擎輸出 | 通過。27 份測試 PDF 的 DOCX、ODT 與 Markdown，和直接使用 stardust-sea-pdf 0.12.0 的結果逐位元組相同。 |
| 封裝內容 | 通過。MSI 與 ZIP 內的檔案相同，安裝規則和 v2.1.0 的 MSI 相同。 |
| MSI 安裝 | 通過。使用者已實際安裝 MSI 並完成密碼轉換。 |

未驗收的項目：升級、解除安裝與 exFAT 隨身碟。

`cargo audit` 列出 1 則漏洞：zbus 5.19.0 的 [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)。它只存在於 Slint 的 Linux 相依，Windows 版沒有它。這一版沒有進行完整的安全審查。

## English

pdfword converts PDFs in batches offline on Windows x64. This version can convert PDFs that require a password or prohibit copying once you enter the password. Both the installer and portable package include the GUI, CLI, and license notices.

The application and installer are unsigned. Windows may show a warning, such as "Unknown publisher", when you download, install, or first run them. Download them from the GitHub Release below and check the SHA-256 hashes.

Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.2.0).

| Output format | Description |
| --- | --- |
| DOCX (default) | For editing in Word. Keeps paragraphs, tables, images, headers, footers, page numbers, and hyperlinks. |
| ODT | Produces ODF 1.3. Font substitution, line wrapping, and pagination may vary across office applications. |
| Markdown | For offline reading and editing. Keeps only text, tables, images, and hyperlinks, not the layout, headers, or footers. |

Passwords:

- Batches run as usual. When a batch finishes and the list contains files that require a password or prohibit copying, select "輸入密碼…" (enter password) to convert them again. Finished files are not converted again.
- One password can be applied to all files that require a password. Files it does not open are marked individually. Files that prohibit copying must be entered one at a time.
- With `--password-stdin`, the CLI reads one line of UTF-8 from standard input as the password. Passwords cannot be passed as arguments.
- A password is used only for that conversion. It is not written to settings, messages, or output files.

Ways to open a file:

| Opened with | Result |
| --- | --- |
| User password | Converted. If the file has usage restrictions, a warning asks you to confirm that you may use its content. |
| Owner password | Converted without a usage-restriction warning. |
| No password | Files that open without a password are converted, unless copying is prohibited. Those need the owner password. |

Other changes:

- stardust-sea-pdf is updated to 0.12.0, which improves list continuation lines, table cells that span pages, and image masks. Output for some files differs from v2.1.0.
- Images between text in Markdown now use `<img>` tags and keep their original width.
- When two sources in the list share a name, converting them separately no longer overwrites the other output. A number is added instead.
- Installation behaves as in v2.1.0: it keeps the existing location, creates a desktop shortcut, and can start the application when it finishes.

Limitations:

- OCR is not included. Scanned PDFs produce images only.
- Tables without borders do not become tables in Markdown. Their columns are separated by spaces.
- Sidebars in Markdown are placed between paragraphs by vertical position and may appear between a heading and its text.
- A few JBIG2 extension codings and JPEG 2000 images with high-throughput coding (HTJ2K) are not supported. The images are left blank with a warning.
- Files are limited to 128 MiB and 4,096 pages.
- RC4, AES-128, and AES-256 encryption are supported. Public-key and custom encryption are not.
- Passwords are not saved. Enter the password again to convert the file to another format.
- Output files are not password-protected.
- Passwords are limited to 1024 bytes.

Run conversions as a standard user and use a non-shared output directory writable only by trusted users.

### SHA-256

| File | Hash |
| --- | --- |
| `pdfword-2.2.0-x64.msi` | `73a58ee9294141cbe72902f6702f4ed1bfec9ba41c692b8657d8df1b38a48442` |
| `pdfword-2.2.0-portable-x64.zip` | `a2e4d964a988df3ac211e8635dcb5f5ed8338e7dc48f09bb28c5ad6c5aca6fe1` |

### Acceptance results

Tested on Windows 11 on 2026-12-28. All encrypted test files are synthetic.

| Item | Result |
| --- | --- |
| Password conversion | Passed. Covers AES-128 and AES-256; correct, incorrect, space-padded, and Chinese passwords; user and owner passwords; and files that prohibit copying. |
| Retries | Passed. Output from other sources in the list is not overwritten, and no extra numbered files are created. Canceling leaves no temporary files, and the files can be converted again. |
| GUI | Passed. The packaged executable was used for the password window, applying one password to several files, and removing and clearing list items. Dark, light, and glass appearances were checked in a development build of the same code. |
| Engine output | Passed. DOCX, ODT, and Markdown output for 27 test PDFs is byte-for-byte identical to using stardust-sea-pdf 0.12.0 directly. |
| Package contents | Passed. The MSI and ZIP contain the same files, and the installation rules match the v2.1.0 MSI. |
| MSI installation | Passed. The user installed the MSI and completed password conversion. |

Not tested: upgrading, uninstalling, and exFAT drives.

`cargo audit` reports 1 vulnerability: [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) in zbus 5.19.0. It exists only in Slint's Linux dependencies and is not part of the Windows version. No full security review was performed for this version.
