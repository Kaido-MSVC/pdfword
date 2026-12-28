# 測試資料來源

`src/*.html` 與由它們產生的 `text.pdf`、`columns.pdf`、`table.pdf`、`image.pdf` 為本專案的合成測試資料，其中姓名及數字為範例內容。

`stardust/*.pdf` 取自 stardust-sea-pdf 的測試檔（MIT，v0.6.1 與 v0.9.1），內容全部合成，用來測試加密、權限限制與瑕疵檔案。需要密碼的檔案不含真實資料。

`permissions/*.pdf` 由 `src/permissions.py` 產生，內容為自製的一行文字，用來測試禁止複製、只禁止列印、未加密，以及 `P` 與 `Perms` 不一致的檔案。使用者密碼為空，不需要輸入密碼。

`password/*.pdf` 由 `src/password.py` 以 qpdf 加密 `permissions/unencrypted.pdf` 產生，用來測試輸入密碼轉換。密碼都是虛構的，列在腳本中。

`customs-affidavit.pdf` 為財政部關務署基隆關公開提供的「報關公司(行)承受切結書」空白表單，未填寫公司、姓名、身分證字號、住址、電話或簽章。僅用於 PDF 解析及版面回歸測試，不代表機關認可本程式，也不保證表單仍適用於辦理現行業務。

- 出處：[財政部關務署基隆關，報關公司(行)承受切結書](https://web.customs.gov.tw/keelung/singlehtml/2816?cntId=cus3_127612_2816)
- [官方 PDF 下載](https://web.customs.gov.tw/keelung/download/cus3_71691_2816)
- [基隆關政府網站資料開放宣告](https://web.customs.gov.tw/keelung/singlehtml/1389)：允許重製、改作及公開傳輸等利用，使用時應註明出處；其餘限制依該宣告。
- 2026-10-30 核對官方 PDF 與本專案檔案 SHA-256 相同：`8c7ff05fe41ed10b52a202053e4af074c43d6b70a7dacc02d1c55c92180e10d2`。

上述官方表單依其來源網站宣告使用，不適用本專案程式碼的 MIT 授權。
