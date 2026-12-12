# pdfword v1.0.0

## 繁體中文（台灣）

pdfword 可在 Windows x64 離線批次轉換 PDF。安裝版與免安裝版均隨附圖形介面、命令列工具及授權聲明。程式與安裝程式均未簽章。可從 [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v1.0.0) 下載 MSI、Portable ZIP 及 SHA256SUMS.txt。

| 輸出模式 | 適用情況 |
| --- | --- |
| 相容 DOCX（預設） | 優先維持既有版面重排與分頁行為。 |
| 結構 DOCX | 將支援的段落、表格、圖說及多欄輸出為可編輯結構，其餘內容依相容方式排版。 |
| 原生 ODT | 輸出 ODF 1.3。字型替代、換行與分頁可能隨文書軟體而異。 |

複雜表單、任意裁切、交疊、整頁旋轉與跨頁語意可能無法完整保留。掃描型 PDF 需另行進行 OCR。

Windows 遠端驗收涵蓋預設路徑的 MSI 靜默安裝、升級、修復、降版阻擋及解除安裝，也確認安裝目錄的寫入防護、一般使用者的 CLI 轉換與安裝版 GUI 啟動。人工驗收確認 MSI 互動式安裝、安裝版 GUI 啟動及三種模式的實際轉換均通過。Portable GUI 也已驗證三種模式。自訂安裝路徑、非系統 NTFS 磁碟及安裝失敗回復仍缺完整驗收紀錄。

Cloudflare Full Audit Mode Quick 維持 `incomplete`。PDFium 原生記憶體安全、敵意 PDF 的資源消耗及 Windows 共用可寫目錄的路徑競態仍有未驗證範圍。建議以一般使用者權限執行轉換，並使用非共用且只有可信使用者可寫入的輸出目錄。

## English

pdfword converts PDFs in batches offline on Windows x64. Both the installer and portable package include the GUI, CLI, and license notices. The application and installer are unsigned. Download the MSI, Portable ZIP, and SHA256SUMS.txt from the [GitHub Release](https://github.com/Kaido-MSVC/pdfword/releases/tag/v1.0.0).

| Output mode | When to use it |
| --- | --- |
| Compatible DOCX (default) | Preserves the existing layout reflow and pagination behavior. |
| Structured DOCX | Writes supported paragraphs, tables, captions, and columns as editable structures, with compatible layout for other content. |
| Native ODT | Produces ODF 1.3. Font substitution, line wrapping, and pagination may vary across office applications. |

Complex forms, arbitrary clipping, overlapping elements, full-page rotations, and meaning that spans pages may be only partially preserved. Scanned PDFs require separate OCR.

Remote Windows acceptance covered silent MSI installation, upgrade, repair, downgrade blocking, and uninstallation at the default location. It also checked installation directory write protection, CLI conversion as a standard user, and startup of the installed GUI. Manual acceptance confirmed interactive MSI installation, startup of the installed GUI, and successful conversion in all three modes. The portable GUI was also exercised in all three modes. Custom install paths, non-system NTFS volumes, and rollback after a failed install lack full acceptance records.

Cloudflare Full Audit Mode Quick remains `incomplete`. PDFium native memory safety, resource consumption when parsing hostile PDFs, and Windows path races in shared writable directories remain partly unverified. Run conversions as a standard user and use a non-shared output directory writable only by trusted users.
