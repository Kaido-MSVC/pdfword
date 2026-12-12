//! PDF 擷取入口及既有 DOCX 版面資料的相容投影。

mod compatibility;
mod pdfium;

use crate::model::PageData;
use crate::raw_page::RawPage;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub use compatibility::clean_font_name;
pub use pdfium::init;

const MAX_IMAGE_PX: u32 = 3000;
const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_COMPATIBILITY_GLYPHS: usize = 1_000_000;
const MAX_COMPATIBILITY_IMAGE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug)]
pub enum ExtractError {
    Password,
    Cancelled,
    Other(String),
}

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password => write!(f, "PDF 有密碼保護，無法開啟"),
            Self::Cancelled => write!(f, "已取消"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ExtractError {}

#[derive(Debug)]
pub struct DocInfo {
    pub pages: Vec<PageData>,
}

/// 擷取並投影成既有 `DOCX` 分析器使用的資料。進度於每頁處理完畢後回報。
///
/// # Errors
/// 檔案無法開啟、解碼失敗或取消時回傳錯誤。
pub fn extract_document(
    path: &Path,
    cancel: &AtomicBool,
    on_page: impl FnMut(usize, usize),
) -> Result<DocInfo, ExtractError> {
    let bytes = read_source(path)?;
    extract_compatibility(&bytes, cancel, on_page)
}

pub(crate) fn read_source(path: &Path) -> Result<Vec<u8>, ExtractError> {
    let read_error = |error| ExtractError::Other(format!("無法讀取檔案：{error}"));
    let mut file = File::open(path).map_err(read_error)?;
    let metadata = file.metadata().map_err(read_error)?;
    if !metadata.is_file() {
        return Err(ExtractError::Other("來源必須是一般 PDF 檔案".into()));
    }
    let too_large = || ExtractError::Other("PDF 超過 128 MiB 讀取上限".into());
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    // 檔案在查詢大小後仍可能增加，從同一個控制代碼限制實際讀取量。
    let mut source = Vec::new();
    file.by_ref()
        .take(MAX_SOURCE_BYTES)
        .read_to_end(&mut source)
        .map_err(read_error)?;
    if file.read(&mut [0]).map_err(read_error)? != 0 {
        return Err(too_large());
    }
    Ok(source)
}

pub(crate) fn extract_compatibility(
    bytes: &[u8],
    cancel: &AtomicBool,
    mut on_page: impl FnMut(usize, usize),
) -> Result<DocInfo, ExtractError> {
    let mut pages = Vec::new();
    let mut glyphs = 0usize;
    let mut image_bytes = 0usize;
    pdfium::read_bytes(
        bytes,
        cancel,
        pdfium::ImageCoverage::Docx,
        compatibility::project,
        |pending, done, total| {
            let page = pending.encode_images();
            glyphs = glyphs.saturating_add(page.glyphs.len());
            image_bytes = page.images.iter().fold(image_bytes, |sum, image| {
                sum.saturating_add(image.png.len())
            });
            if glyphs > MAX_COMPATIBILITY_GLYPHS || image_bytes > MAX_COMPATIBILITY_IMAGE_BYTES {
                return Err(ExtractError::Other(
                    "相容版面的文字或圖片總量超過處理上限".into(),
                ));
            }
            pages.push(page);
            on_page(done, total);
            Ok(())
        },
    )?;
    Ok(DocInfo { pages })
}

/// 逐頁交付原始資料。回呼取得完整的頁面所有權，可在 `PDFium` 鎖外執行分析。
///
/// # Errors
/// 檔案無法開啟、頁面擷取失敗或取消時回傳錯誤。
pub fn for_each_raw_page(
    path: &Path,
    cancel: &AtomicBool,
    mut on_page: impl FnMut(RawPage, usize, usize),
) -> Result<(), ExtractError> {
    pdfium::read_pages(
        path,
        cancel,
        pdfium::ImageCoverage::Original,
        |page, _| page,
        |page, done, total| {
            on_page(page, done, total);
            Ok(())
        },
    )
}

pub(crate) fn try_for_each_raw_page(
    bytes: &[u8],
    cancel: &AtomicBool,
    on_page: impl FnMut(RawPage, usize, usize) -> Result<(), ExtractError>,
) -> Result<(), ExtractError> {
    pdfium::read_bytes(
        bytes,
        cancel,
        pdfium::ImageCoverage::Original,
        |page, _| page,
        on_page,
    )
}
