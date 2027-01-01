# pdfword v2.4.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。這一版改善表單、漸層與粗線條圖形的轉換。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。

程式與安裝程式均未簽章，Windows 可能在下載、安裝或首次執行時顯示警告，例如「不明的發行者」。請從下方的 GitHub Release 下載，並核對 SHA-256。

可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.4.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

與 v2.3.0 相比的改變：

- **表單**：有些 PDF 表單只存了填寫的內容，沒有存顯示的樣子，先前只會列出警告。現在會輸出欄位裡的文字，密碼欄位只顯示星號。
- **漸層**：支援更多種漸層色彩，在 DOCX、ODT 與 Markdown 中以圖片呈現。先前會略過並列出警告。
- **粗線條圖形**：線條很粗的圖形，例如手繪筆跡與小圓圈，先前有時會遺漏。現在會以圖片呈現。

安裝方式不變：升級時沿用原本的安裝位置，也保留原本的設定。

已知限制：

- 不含文字辨識（OCR）。掃描檔只會得到圖片，不會產生 TXT。
- 格子密集的表格（例如信用卡申請表）可能無法完整還原，請與原稿核對。

其他限制和 v2.3.0 相同，見 [v2.3.0 發布說明](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.3.0)。

建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

### SHA-256

| 檔案 | 雜湊值 |
| --- | --- |
| `pdfword-2.4.0-x64.msi` | `cdb8ebaed87c5032a55b3cf03009a8dd849589c18935ba787c9d8f9294c6b5b1` |
| `pdfword-2.4.0-portable-x64.zip` | `89818f99f8170641fd42dc5f80cf1f61a70d9bfca09f29ee275364317279172a` |

### 驗收結果

2027-01-01 在 Windows 11 以下列方式驗收。

| 項目 | 結果 |
| --- | --- |
| 自動測試 | 通過，共 110 項。 |
| 新增的轉換內容 | 通過。以自製的 PDF 和 v2.3.0 對照，確認表單欄位、密碼欄位、漸層與粗線條圖形的改變。漸層只試了類型 1。 |
| 既有檔案 | 通過。27 份測試 PDF 的 DOCX、ODT、Markdown 與 TXT，和 v2.3.0 的輸出逐位元組相同。 |
| 封裝內容 | 通過。MSI 與 ZIP 內的檔案相同，版本與授權聲明正確，升級設定和 v2.3.0 的 MSI 相同。 |
| MSI 升級 | 通過。使用者已由 v2.3.0 升級，結果正常。 |
| 圖形介面與轉檔 | 通過。使用者在升級後手動確認，介面與轉檔都正常。 |

未驗收的項目：解除安裝與 exFAT 隨身碟。

`cargo audit` 列出 4 則漏洞：zbus 5.19.0 的 [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)、[RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html) 與 [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html)，以及 zvariant 5.15.1 的 [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html)。Windows 版不含這兩個套件。這一版沒有進行完整的安全審查。

## English

pdfword converts PDFs in batches offline on Windows x64. This version improves the conversion of forms, gradients, and graphics with thick lines. Both the installer and portable package include the GUI, CLI, and license notices.

The application and installer are unsigned. Windows may show a warning, such as "Unknown publisher", when you download, install, or first run them. Download them from the GitHub Release below and check the SHA-256 hashes.

Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.4.0).

Changes since v2.3.0:

- **Forms**: Some PDF forms store what was filled in but not how it should look. Previously these fields only produced a warning. Their text is now included in the output, and password fields show only asterisks.
- **Gradients**: More types of color gradients are supported. They appear as images in DOCX, ODT, and Markdown. Previously they were skipped with a warning.
- **Graphics with thick lines**: Graphics drawn with very thick lines, such as handwritten strokes and small circles, were sometimes missing. They now appear as images.

Installation is unchanged: upgrading keeps the existing install location and your settings.

Known limitations:

- OCR is not included. Scanned PDFs produce images only, and no TXT file.
- Tables with many small cells, such as credit card application forms, may not be fully reproduced. Check them against the original.

Other limitations are the same as in v2.3.0. See the [v2.3.0 release notes](https://github.com/Kaido-MSVC/pdfword/releases/tag/v2.3.0).

Run conversions as a standard user and use a non-shared output directory writable only by trusted users.

### SHA-256

| File | Hash |
| --- | --- |
| `pdfword-2.4.0-x64.msi` | `cdb8ebaed87c5032a55b3cf03009a8dd849589c18935ba787c9d8f9294c6b5b1` |
| `pdfword-2.4.0-portable-x64.zip` | `89818f99f8170641fd42dc5f80cf1f61a70d9bfca09f29ee275364317279172a` |

### Acceptance results

Tested on Windows 11 on 2027-01-01.

| Item | Result |
| --- | --- |
| Automated tests | Passed, 110 tests. |
| New conversion behavior | Passed. Form fields, password fields, gradients, and graphics with thick lines were compared with v2.3.0 using purpose-made PDFs. Only gradient type 1 was tried. |
| Existing files | Passed. DOCX, ODT, Markdown, and TXT output for 27 test PDFs is byte-for-byte identical to v2.3.0. |
| Package contents | Passed. The MSI and ZIP contain the same files, the version and license notices are correct, and the upgrade settings match the v2.3.0 MSI. |
| MSI upgrade | Passed. The user upgraded from v2.3.0 without problems. |
| GUI and conversion | Passed. The user checked both manually after upgrading. |

Not tested: uninstalling and exFAT drives.

`cargo audit` reports 4 vulnerabilities: [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html), [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html), and [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html) in zbus 5.19.0, and [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html) in zvariant 5.15.1. The Windows version does not include these packages. No full security review was performed for this version.
