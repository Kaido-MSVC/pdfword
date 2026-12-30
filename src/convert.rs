//! 單一檔案的路徑檢查、讀取與轉換入口。

use crate::extract::{self, ExtractError};
use crate::output::{Committed, Format, Reservations, Target};
use crate::stardust;
use stardust_sea_pdf::Password;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// 輸出副檔名不支援時的訊息。
pub(crate) const UNSUPPORTED_OUTPUT: &str = "輸出副檔名須為 .docx、.odt、.md 或 .txt";

/// 輸出需要使用者與原稿核對的原因。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Review {
    /// 交叉引用損壞，已重建索引，內容可能有缺漏。
    pub rebuilt: bool,
    /// 有圖片留白、資料不完整、內容被略過或頁面無法完整解讀。
    pub incomplete: bool,
    /// 整份文件幾乎沒有文字與圖片。
    pub nearly_empty: bool,
}

/// 已儲存文件的頁數、警告與核對原因。
#[derive(Debug)]
pub struct Outcome {
    pub pages: usize,
    pub no_text: bool,
    /// 以整頁圖片表達的頁數。
    pub picture_pages: usize,
    /// 輸出需要使用者核對的原因。
    pub review: Review,
    pub diagnostics: Vec<String>,
}

impl Outcome {
    pub(crate) fn new(pages: usize, glyphs: usize) -> Self {
        Self {
            pages,
            no_text: pages > 0 && glyphs < 10_usize.saturating_mul(pages),
            picture_pages: 0,
            review: Review::default(),
            diagnostics: Vec::new(),
        }
    }
}

/// 依輸出副檔名轉成 DOCX、ODT、Markdown 或 TXT。在新暫存檔寫出並確認完成後才提交。
///
/// `password` 可以是使用者或擁有者密碼，不需要密碼的檔案不受影響。
///
/// # Errors
/// 無法讀寫、輸出副檔名不支援、取消、提交失敗，或輸出 TXT 而沒有任何文字時回傳錯誤。
pub fn convert_file(
    input: &Path,
    target: &Target,
    password: Option<&Password>,
    res: &Reservations,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<(Outcome, Committed), ExtractError> {
    let format = Format::from_path(&target.path)
        .ok_or_else(|| ExtractError::Other(UNSUPPORTED_OUTPUT.into()))?;
    if input == target.path
        || std::fs::canonicalize(input)
            .ok()
            .zip(std::fs::canonicalize(&target.path).ok())
            .is_some_and(|(a, b)| a == b)
    {
        return Err(ExtractError::Other("輸出路徑不可取代來源 PDF".into()));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(ExtractError::Cancelled);
    }
    let source = extract::read_source(input)?;
    stardust::convert(&source, format, target, password, res, cancel, progress)
}
