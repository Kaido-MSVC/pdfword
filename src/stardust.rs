//! 以 stardust-sea-pdf 將 PDF 轉成 DOCX、ODT、Markdown 或 TXT，沿用本程式的暫存檔與提交流程。

use crate::convert::{Outcome, Review};
use crate::extract::{ExtractError, Protection};
use crate::markdown;
use crate::output::{self, Committed, Format, Reservations, Target, TempFile};
use crate::text;
use stardust_sea_pdf::convert::{Options, PageSummary, Prepared, WarningCause, prepare};
use stardust_sea_pdf::{
    Error, InstalledFonts, PageWarningCause, Password, output as engine_output,
};
use std::any::Any;
use std::fmt::Display;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// 讀取與分析占整體進度的比例，其餘為寫出與提交。
const PREPARE_SHARE: f32 = 0.85;

/// 已安裝字型的索引，整個程式只掃描一次並由所有檔案共用。
fn installed_fonts() -> Arc<InstalledFonts> {
    static FONTS: OnceLock<Arc<InstalledFonts>> = OnceLock::new();
    Arc::clone(FONTS.get_or_init(|| Arc::new(InstalledFonts::system())))
}

/// 轉換並提交。失敗或取消時刪除暫存檔，既有目標保持不變。
pub(crate) fn convert(
    source: &[u8],
    format: Format,
    target: &Target,
    password: Option<&Password>,
    res: &Reservations,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<(Outcome, Committed), ExtractError> {
    catch_panic(|| {
        if format == Format::Txt {
            // 只取文字，不需要分析版面與已安裝的字型
            let saved = text::save(source, target, password, res, cancel, progress)?;
            progress(1.);
            return Ok(saved);
        }
        let options = Options {
            installed_fonts: Some(installed_fonts()),
            password: password.cloned(),
            ..Options::default()
        };
        let document = prepare(source, &options, cancel, |done| {
            progress(PREPARE_SHARE * done.fraction());
        })
        .map_err(|error| convert_error(&error, password))?;
        let package = |write: &dyn Fn(&mut BufWriter<File>) -> Result<(), Error>| {
            let temp = write_temp(&target.path, format, cancel, write)?;
            if cancel.load(Ordering::Relaxed) {
                return Err(ExtractError::Cancelled);
            }
            output::commit(temp, target, res, output::path_exists)
                .map_err(|error| commit_error(&error, format))
        };
        let committed = match format {
            Format::Docx => {
                package(&|out| engine_output::write_docx(&document, out, cancel).map(drop))
            }
            Format::Odt => {
                package(&|out| engine_output::write_odt(&document, out, cancel).map(drop))
            }
            Format::Markdown => markdown::save(&document, target, res, cancel),
            Format::Txt => unreachable!("TXT 已在前面輸出"),
        }?;
        progress(1.);
        Ok((outcome(&document), committed))
    })
}

/// 以引擎的 `write` 寫入 `target` 旁的新暫存檔。失敗時暫存檔隨即刪除。
pub(crate) fn write_temp(
    target: &Path,
    format: Format,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), Error>,
) -> Result<TempFile, ExtractError> {
    let write = |out: &mut BufWriter<File>| {
        write(out).map_err(|error| WriteFailure::from_engine(&error, cancel).into_error(format))
    };
    write_temp_with(target, format, cancel, write).map(|(temp, ())| temp)
}

/// 同 [`write_temp`]，並保留 `write` 自己的錯誤與結果。
pub(crate) fn write_temp_with<T>(
    target: &Path,
    format: Format,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<T, ExtractError>,
) -> Result<(TempFile, T), ExtractError> {
    let suffix = match format {
        Format::Docx => "tmp.docx",
        Format::Odt => "tmp.odt",
        Format::Markdown => "tmp.md",
        Format::Txt => "tmp.txt",
    };
    let (temp, file) = TempFile::create_with_suffix(target, suffix)
        .map_err(|error| ExtractError::Other(format!("無法建立輸出檔：{error}")))?;
    let mut out = BufWriter::new(file);
    let result = write(&mut out)?;
    out.flush()
        .map_err(|error| WriteFailure::from_io(&error, cancel).into_error(format))?;
    Ok((temp, result))
}

/// 攔截引擎的 panic，讓批次能繼續並回報原因。需要 `panic = "unwind"`。
fn catch_panic<T>(run: impl FnOnce() -> Result<T, ExtractError>) -> Result<T, ExtractError> {
    panic::catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|payload| {
        Err(ExtractError::Other(format!(
            "轉換時發生內部錯誤，沒有輸出檔案：{}",
            panic_text(payload.as_ref())
        )))
    })
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("原因不明")
}

pub(crate) fn convert_error(error: &Error, password: Option<&Password>) -> ExtractError {
    match error {
        Error::Cancelled => ExtractError::Cancelled,
        Error::PasswordRequired => ExtractError::Protected(Protection::PasswordRequired),
        Error::IncorrectPassword => ExtractError::Protected(Protection::IncorrectPassword),
        Error::UnsupportedEncryption => ExtractError::Protected(Protection::UnsupportedEncryption),
        // 不需密碼就能開啟的檔案，輸入錯誤的密碼時引擎仍回報禁止複製
        Error::CopyingProhibited if password.is_some() => {
            ExtractError::Protected(Protection::PasswordRejected)
        }
        Error::CopyingProhibited => ExtractError::Protected(Protection::CopyingProhibited),
        other => {
            let message = other.to_string();
            ExtractError::Other(match other.page() {
                Some(page) if !message.contains(&format!("第 {page} 頁")) => {
                    format!("第 {page} 頁：{message}")
                }
                _ => message,
            })
        }
    }
}

/// 寫出失敗的種類與細節。
///
/// 引擎的錯誤不能由外部建立，因此分類與訊息分開，讓訊息可以單獨測試。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteFailure {
    Cancelled,
    /// 內容無法以輸出格式表示。
    Unrepresentable(String),
    /// 沒有寫完，例如磁碟空間不足或超過大小上限。
    Incomplete(String),
}

impl WriteFailure {
    /// 引擎寫出時的錯誤。
    fn from_engine(error: &Error, cancel: &AtomicBool) -> Self {
        match error {
            Error::Cancelled if cancel.load(Ordering::Relaxed) => Self::Cancelled,
            Error::Unsupported(problem) => Self::Unrepresentable(problem.to_string()),
            Error::Write { source, .. } => Self::from_io(source, cancel),
            other => Self::Incomplete(other.to_string()),
        }
    }

    /// 本程式自己寫檔時的錯誤。
    pub(crate) fn from_io(error: &io::Error, cancel: &AtomicBool) -> Self {
        if error.kind() == io::ErrorKind::Interrupted && cancel.load(Ordering::Relaxed) {
            Self::Cancelled
        } else {
            Self::Incomplete(error.to_string())
        }
    }

    /// 給使用者看的結果。
    pub(crate) fn into_error(self, format: Format) -> ExtractError {
        match self {
            Self::Cancelled => ExtractError::Cancelled,
            Self::Unrepresentable(detail) => {
                // 引擎的說明以相同的意思開頭，不重複
                let detail = detail
                    .strip_prefix("無法表示為輸出格式：")
                    .unwrap_or(&detail);
                ExtractError::Other(format!("內容無法表示為 {format}：{detail}"))
            }
            Self::Incomplete(detail) => ExtractError::Other(format!("無法寫入完整輸出：{detail}")),
        }
    }
}

pub(crate) fn commit_error(error: &io::Error, format: Format) -> ExtractError {
    ExtractError::Other(match error.kind() {
        // 目標被 Word 等程式開啟時，Windows 會拒絕取代
        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy => {
            let programs = match format {
                Format::Docx | Format::Odt => " Word 或 LibreOffice 等",
                Format::Markdown | Format::Txt => "其他",
            };
            format!(
                "無法寫入輸出檔，可能正由{programs}程式開啟，或沒有寫入權限。既有檔案沒有變更（{error}）"
            )
        }
        _ => format!("無法提交輸出檔：{error}"),
    })
}

fn outcome(document: &Prepared) -> Outcome {
    let pages = document.summaries();
    let characters = pages.iter().map(|page| page.characters).sum();
    let mut outcome = Outcome::new(pages.len(), characters);
    outcome.picture_pages = document.picture_pages().count();
    let causes = || document.warnings.iter().map(|warning| &warning.cause);
    outcome.review = Review {
        rebuilt: causes().any(is_rebuilt),
        incomplete: causes().any(is_incomplete),
        nearly_empty: outcome.no_text
            && nearly_empty(pages.iter().map(|page| content(document, page))),
    };
    outcome.diagnostics = document
        .warnings
        .iter()
        .map(|warning| diagnostic(warning.page, warning))
        .collect();
    outcome
}

/// 給使用者看的警告。頁碼由 1 起算，`None` 代表整份文件。
pub(crate) fn diagnostic(page: Option<usize>, warning: &impl Display) -> String {
    match page {
        None => format!("整份文件：{warning}"),
        Some(page) => format!("第 {page} 頁：{warning}"),
    }
}

/// 檔案的索引損壞並已修復。引擎將權限不一致等整份文件的警告也放在同一類，需另外排除。
pub(crate) fn is_rebuilt(cause: &WarningCause) -> bool {
    matches!(cause, WarningCause::Document(warning) if warning.cause == PageWarningCause::Rebuilt)
}

/// 原稿看得見的內容沒有出現在輸出中。改以圖片或近似方式表示的不算，權限設定的問題也不算。
pub(crate) fn is_incomplete(cause: &WarningCause) -> bool {
    use PageWarningCause as Flaw;
    match cause {
        WarningCause::Content(warning) | WarningCause::Appearance(warning) => !matches!(
            warning.cause,
            Flaw::ApproximatedContent
                | Flaw::DefaultPageSize
                | Flaw::IgnoredRotation
                | Flaw::PermissionsMismatch
                | Flaw::ReducedDpi { .. }
                | Flaw::StaleAppearance
                | Flaw::UsageRestricted
        ),
        // 修復另有提示。看不見的文字在原稿上也看不見
        WarningCause::Document(_)
        | WarningCause::Redrawn { .. }
        | WarningCause::GlyphsAsPicture { .. }
        | WarningCause::ShapesAsPicture { .. }
        | WarningCause::PageAsPicture
        | WarningCause::HiddenText { .. } => false,
        // 圖形或文字沒有納入（NotDrawn、MissingText、UnmappedText）。引擎日後新增的原因也請使用者核對
        _ => true,
    }
}

/// 一頁少於這個字數，而且沒有可用的圖片時，視為沒有內容。
const MIN_PAGE_CHARACTERS: usize = 10;

/// 一頁的字數，以及可用的圖片數。
#[derive(Debug, Clone, Copy)]
struct PageContent {
    characters: usize,
    /// 不含無法解碼、只留下空白位置的圖片。
    pictures: usize,
}

fn content(document: &Prepared, page: &PageSummary) -> PageContent {
    PageContent {
        characters: page.characters,
        pictures: page
            .pictures
            .saturating_sub(blank_images(document, page.page)),
    }
}

/// 至少九成的頁面沒有內容。
fn nearly_empty(pages: impl ExactSizeIterator<Item = PageContent>) -> bool {
    let total = pages.len();
    let filled = pages
        .filter(|page| page.characters >= MIN_PAGE_CHARACTERS || page.pictures > 0)
        .count();
    total > 0 && filled * 10 <= total
}

/// 一頁中無法解碼、只留下空白位置的圖片數。
fn blank_images(document: &Prepared, page: usize) -> usize {
    document
        .warnings
        .iter()
        .filter(|warning| warning.page == Some(page))
        .filter_map(|warning| match &warning.cause {
            WarningCause::Content(flaw) if flaw.cause == PageWarningCause::BlankImage => {
                Some(flaw.count.unwrap_or(1))
            }
            _ => None,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stardust_sea_pdf::reader::Reader;
    use stardust_sea_pdf::text;
    use std::fs;

    /// 每頁為（字數, 可用的圖片數）。
    fn is_nearly_empty(pages: &[(usize, usize)]) -> bool {
        nearly_empty(pages.iter().map(|&(characters, pictures)| PageContent {
            characters,
            pictures,
        }))
    }

    #[test]
    fn nearly_empty_needs_nine_tenths_of_pages_without_content() {
        assert!(!is_nearly_empty(&[]), "沒有頁面時不判斷");
        assert!(is_nearly_empty(&[(0, 0)]));
        assert!(is_nearly_empty(&[(MIN_PAGE_CHARACTERS - 1, 0)]));
        assert!(!is_nearly_empty(&[(MIN_PAGE_CHARACTERS, 0)]));
        assert!(!is_nearly_empty(&[(0, 1)]), "圖片也是內容");
        let mut pages = [(0, 0); 10];
        pages[3] = (0, 1);
        assert!(is_nearly_empty(&pages));
        pages[7] = (500, 0);
        assert!(!is_nearly_empty(&pages));
    }

    fn message(failure: WriteFailure, format: Format) -> String {
        match failure.into_error(format) {
            ExtractError::Other(message) => message,
            other => panic!("應為一般錯誤：{other:?}"),
        }
    }

    #[test]
    fn write_failure_messages_name_the_format_and_the_reason() {
        for (format, name) in [
            (Format::Docx, "DOCX"),
            (Format::Odt, "ODT"),
            (Format::Markdown, "Markdown"),
            (Format::Txt, "TXT"),
        ] {
            let expected = format!("內容無法表示為 {name}：表格欄寬無效");
            for detail in ["表格欄寬無效", "無法表示為輸出格式：表格欄寬無效"]
            {
                let failure = WriteFailure::Unrepresentable(detail.to_owned());
                assert_eq!(message(failure, format), expected);
            }
            let failure = WriteFailure::Incomplete("輸出的檔案超過 512 MiB 的上限".to_owned());
            assert_eq!(
                message(failure, format),
                "無法寫入完整輸出：輸出的檔案超過 512 MiB 的上限"
            );
            assert!(matches!(
                WriteFailure::Cancelled.into_error(format),
                ExtractError::Cancelled
            ));
        }
    }

    #[test]
    fn write_failures_are_classified_by_their_cause() {
        let interrupted = io::Error::from(io::ErrorKind::Interrupted);
        let full = io::Error::from(io::ErrorKind::StorageFull);
        let running = AtomicBool::new(false);
        let cancelled = AtomicBool::new(true);
        let incomplete = |text: String| WriteFailure::Incomplete(text);

        // 使用者沒有取消時，中斷屬於寫入失敗
        for (error, cancel, expected) in [
            (&interrupted, &cancelled, WriteFailure::Cancelled),
            (&interrupted, &running, incomplete(interrupted.to_string())),
            (&full, &running, incomplete(full.to_string())),
            (&full, &cancelled, incomplete(full.to_string())),
        ] {
            assert_eq!(WriteFailure::from_io(error, cancel), expected);
        }
        for (error, cancel, expected) in [
            (Error::Cancelled, &cancelled, WriteFailure::Cancelled),
            (Error::Cancelled, &running, incomplete("已取消".to_owned())),
            (
                Error::NoPages,
                &running,
                incomplete(Error::NoPages.to_string()),
            ),
        ] {
            assert_eq!(WriteFailure::from_engine(&error, cancel), expected);
        }
    }

    /// `Error::Unsupported` 不能直接建立，由讀取壓縮方式不存在的頁面取得。
    #[test]
    fn unsupported_content_is_classified_as_unrepresentable() {
        let pdf = "%PDF-1.4\n\
             1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
             2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n\
             3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n\
             4 0 obj\n<< /Length 1 /Filter /Synthetic >>\nstream\nq\nendstream\nendobj\n\
             trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n12\n%%EOF\n";
        let cancel = AtomicBool::new(false);
        let error = Reader::open(pdf.as_bytes(), None, &cancel)
            .and_then(|mut reader| reader.page_text(1, &text::Options::default()))
            .expect_err("頁面應無法讀取");
        let Error::Unsupported(problem) = &error else {
            panic!("應為未支援：{error:?}");
        };
        assert_eq!(
            WriteFailure::from_engine(&error, &cancel),
            WriteFailure::Unrepresentable(problem.to_string())
        );
    }

    /// 空間不足的輸出端，讓引擎回報真正的寫入錯誤。
    struct FullDisk;

    impl Write for FullDisk {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn engine_write_errors_keep_the_system_reason() {
        let cancel = AtomicBool::new(false);
        let source = fs::read("tests/fixtures/text.pdf").expect("無法讀取測試檔");
        let document =
            prepare(&source, &Options::default(), &cancel, |_| {}).expect("測試檔應可轉換");
        let docx = engine_output::write_docx(&document, FullDisk, &cancel).map(drop);
        let odt = engine_output::write_odt(&document, FullDisk, &cancel).map(drop);
        let markdown =
            engine_output::write_markdown(&document, FullDisk, "x.files", &cancel).map(drop);
        let reason = io::Error::from(io::ErrorKind::StorageFull).to_string();
        for (result, format) in [
            (docx, Format::Docx),
            (odt, Format::Odt),
            (markdown, Format::Markdown),
        ] {
            let error = result.expect_err("寫入應失敗");
            assert_eq!(
                message(WriteFailure::from_engine(&error, &cancel), format),
                format!("無法寫入完整輸出：{reason}")
            );
        }
    }

    #[test]
    fn panic_becomes_an_error() {
        let result: Result<(), _> = catch_panic(|| panic!("測試 {}", 7));
        let Err(ExtractError::Other(message)) = result else {
            panic!("panic 應轉成錯誤：{result:?}");
        };
        assert!(message.ends_with("：測試 7"), "{message}");
    }

    #[test]
    fn failed_cancelled_or_panicking_write_keeps_target_and_removes_temp() {
        let dir = std::env::temp_dir().join(format!("pdfword-stardust-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立測試資料夾");
        let path = dir.join("既有.docx");
        fs::write(&path, b"original").expect("無法建立既有目標");
        let cancel = AtomicBool::new(false);
        let partial = |out: &mut BufWriter<fs::File>, failure: WriteFailure| {
            out.write_all(&vec![0; 100_000]).expect("應可寫入暫存檔");
            Err::<(), _>(failure.into_error(Format::Docx))
        };

        for failure in [
            WriteFailure::Incomplete("空間不足".to_owned()),
            WriteFailure::Unrepresentable("表格欄寬無效".to_owned()),
        ] {
            let failed = write_temp_with(&path, Format::Docx, &cancel, |out| partial(out, failure));
            assert!(matches!(failed, Err(ExtractError::Other(_))));
        }

        let panicked =
            catch_panic(|| write_temp(&path, Format::Odt, &cancel, |_| panic!("寫出中斷")));
        assert!(matches!(panicked, Err(ExtractError::Other(_))));

        cancel.store(true, Ordering::Relaxed);
        let cancelled = write_temp(&path, Format::Odt, &cancel, |out| {
            out.write_all(&vec![0; 100_000]).expect("應可寫入暫存檔");
            Err(Error::Cancelled)
        });
        assert!(matches!(cancelled, Err(ExtractError::Cancelled)));

        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "不應留下暫存檔");
        fs::remove_dir_all(dir).unwrap();
    }
}
