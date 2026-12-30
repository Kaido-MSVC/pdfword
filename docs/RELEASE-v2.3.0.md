# pdfword v2.3.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。這一版新增 TXT 輸出，並補齊第三方授權聲明。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。

程式與安裝程式均未簽章，Windows 可能在下載、安裝或首次執行時顯示警告，例如「不明的發行者」。請從下方的 GitHub Release 下載，並核對 SHA-256。

可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.3.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

| 輸出格式 | 說明 |
| --- | --- |
| DOCX（預設） | 供 Word 編輯。保留段落、表格、圖片、頁首、頁尾、頁碼與超連結。 |
| ODT | 輸出 ODF 1.3。字型替代、換行與分頁可能隨文書軟體而異。 |
| Markdown | 供離線閱讀與編輯。只保留文字、表格、圖片與超連結，不保留版面、頁首與頁尾。 |
| TXT（新增） | 只輸出文字，可用記事本開啟。不含圖片、表格框線與版面。 |

TXT 輸出：

- 在「輸出格式」選擇 TXT，或在命令列使用 `.txt` 副檔名。
- 包含掃描檔已有的辨識文字，以及其他看不見的文字。
- 完全沒有文字時不產生檔案，並說明可能是掃描檔，或字型缺少文字對照。
- 文字很少時仍會輸出，並提示可能有部分頁面是掃描圖片。
- 密碼、禁止複製、同名檔案與取消的處理方式和 DOCX 相同。

其他變更：

- stardust-sea-pdf 更新為 0.14.0。支援預先定義與內嵌的 CMap，先前缺字的部分中文 PDF 可以取出文字。
- 第三方聲明補上 Adobe 資料與部分套件的著作權檔案，「關於」視窗也列出 Adobe 聲明。
- 第三方聲明移除 Slint 的 GPL 與商業授權條文，本程式採用的是 Royalty-free 授權。
- 安裝規則和 v2.2.0 相同：沿用原本的安裝位置、建立桌面捷徑，完成後可選擇啟動程式。

限制：

- 不含 OCR。掃描型 PDF 只會得到圖片，不會產生 TXT。
- 沒有框線的表格在 Markdown 中不會變成表格，欄位以空白分開。
- Markdown 的側欄依垂直位置插在段落之間，可能落在標題與內文中間。
- 少數 JBIG2 延伸編碼與高通量編碼（HTJ2K）的 JPEG 2000 圖片不支援，會留白並列出警告。
- 檔案上限為 128 MiB、4,096 頁。
- 支援 RC4、AES-128 與 AES-256 加密，不支援公開金鑰與自訂的加密方式。
- 密碼不會儲存，輸出的檔案也沒有密碼保護。

建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

### SHA-256

| 檔案 | 雜湊值 |
| --- | --- |
| `pdfword-2.3.0-x64.msi` | `a4d7f1840e796b22796f48f0f207553c4ca8340721da1c428ae939125db47beb` |
| `pdfword-2.3.0-portable-x64.zip` | `658ddbdbbcbc187458785f9a6e43757edc00131341b863048f24c68f44571571` |

### 驗收結果

2026-12-30 在 Windows 11 以下列方式驗收。

| 項目 | 結果 |
| --- | --- |
| 自動測試 | 通過，共 107 項。 |
| TXT 輸出 | 通過。測試檔的文字與警告和 stardust-sea-pdf 0.14.0 的 TXT 輸出相同。涵蓋中文、加密、禁止複製、掃描檔、取消與同名檔案。 |
| 其他格式 | 通過。66 份測試 PDF 的 DOCX、ODT 與 Markdown，和 v2.2.0 的輸出逐位元組相同。比對後只修改了提示文字與版本號，沒有修改轉換程式。 |
| 圖形介面 | 通過。以試用版操作 TXT 轉換與「關於」視窗。 |
| 封裝內容 | 通過。MSI 與 ZIP 內的檔案相同，版本與授權聲明正確，安裝規則和 v2.2.0 的 MSI 相同。 |
| MSI 升級 | 通過。使用者已由 v2.2.0 升級，安裝位置、捷徑、設定與轉換都正常。 |

未驗收的項目：解除安裝與 exFAT 隨身碟。

`cargo audit` 列出 3 則漏洞：zbus 5.19.0 的 [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) 與 [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html)，以及 zvariant 5.15.1 的 [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html)。Windows 版不含這兩個套件。這一版沒有進行完整的安全審查。

## English

pdfword converts PDFs in batches offline on Windows x64. This version adds TXT output and completes the third-party license notices. Both the installer and portable package include the GUI, CLI, and license notices.

The application and installer are unsigned. Windows may show a warning, such as "Unknown publisher", when you download, install, or first run them. Download them from the GitHub Release below and check the SHA-256 hashes.

Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.3.0).

| Output format | Description |
| --- | --- |
| DOCX (default) | For editing in Word. Keeps paragraphs, tables, images, headers, footers, page numbers, and hyperlinks. |
| ODT | Produces ODF 1.3. Font substitution, line wrapping, and pagination may vary across office applications. |
| Markdown | For offline reading and editing. Keeps only text, tables, images, and hyperlinks, not the layout, headers, or footers. |
| TXT (new) | Text only, opens in Notepad. Does not include images, table borders, or layout. |

TXT output:

- Select TXT under "輸出格式" (output format), or use the `.txt` extension with the CLI.
- Text already recognized in scanned files and other invisible text is included.
- If a file has no text at all, no TXT file is created. The message says whether it may be a scan or its fonts lack text mappings.
- If a file has very little text, it is still converted, with a note that some pages may be scanned images.
- Passwords, copy restrictions, existing files, and canceling work as they do for DOCX.

Other changes:

- stardust-sea-pdf is updated to 0.14.0. It supports predefined and embedded CMaps, so text can be extracted from some Chinese PDFs that previously had missing characters.
- The third-party notices now include the Adobe data notices and copyright files that were missing for some packages. The About window also shows the Adobe notices.
- The GPL and commercial license texts for Slint are removed from the third-party notices. This application uses Slint under the Royalty-free license.
- Installation behaves as in v2.2.0: it keeps the existing location, creates a desktop shortcut, and can start the application when it finishes.

Limitations:

- OCR is not included. Scanned PDFs produce images only, and no TXT file.
- Tables without borders do not become tables in Markdown. Their columns are separated by spaces.
- Sidebars in Markdown are placed between paragraphs by vertical position and may appear between a heading and its text.
- A few JBIG2 extension codings and JPEG 2000 images with high-throughput coding (HTJ2K) are not supported. The images are left blank with a warning.
- Files are limited to 128 MiB and 4,096 pages.
- RC4, AES-128, and AES-256 encryption are supported. Public-key and custom encryption are not.
- Passwords are not saved, and output files are not password-protected.

Run conversions as a standard user and use a non-shared output directory writable only by trusted users.

### SHA-256

| File | Hash |
| --- | --- |
| `pdfword-2.3.0-x64.msi` | `a4d7f1840e796b22796f48f0f207553c4ca8340721da1c428ae939125db47beb` |
| `pdfword-2.3.0-portable-x64.zip` | `658ddbdbbcbc187458785f9a6e43757edc00131341b863048f24c68f44571571` |

### Acceptance results

Tested on Windows 11 on 2026-12-30.

| Item | Result |
| --- | --- |
| Automated tests | Passed, 107 tests. |
| TXT output | Passed. Text and warnings for the test files match the TXT output of stardust-sea-pdf 0.14.0. Covers Chinese text, encryption, copy restrictions, scans, canceling, and existing files. |
| Other formats | Passed. DOCX, ODT, and Markdown output for 66 test PDFs is byte-for-byte identical to v2.2.0. Only message text and the version number changed after this comparison, not the conversion code. |
| GUI | Passed. TXT conversion and the About window were checked in a trial build. |
| Package contents | Passed. The MSI and ZIP contain the same files, the version and license notices are correct, and the installation rules match the v2.2.0 MSI. |
| MSI upgrade | Passed. The user upgraded from v2.2.0. The install location, shortcuts, settings, and conversion all work. |

Not tested: uninstalling and exFAT drives.

`cargo audit` reports 3 vulnerabilities: [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) and [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html) in zbus 5.19.0, and [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html) in zvariant 5.15.1. The Windows version does not include these packages. No full security review was performed for this version.
