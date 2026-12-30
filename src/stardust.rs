//! 以 stardust-sea-pdf 將 PDF 轉成 DOCX、ODT、Markdown 或 TXT，沿用本程式的暫存檔與提交流程。

use crate::convert::{Outcome, Review};
use crate::extract::{ExtractError, Protection};
use crate::markdown;
use crate::output::{self, Committed, Format, Reservations, Target, TempFile};
use crate::text;
use stardust_sea_pdf::convert::{Options, Prepared, WarningCause, prepare};
use stardust_sea_pdf::engine::{InstalledFonts, content};
use stardust_sea_pdf::model::{Block, Figure, PageLayout, Run, RunKind};
use stardust_sea_pdf::{Error, Password, output as engine_output};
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
        let package = |write: &dyn Fn(&mut BufWriter<File>) -> io::Result<()>| {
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

/// 寫入 `target` 旁的新暫存檔。`write` 失敗時暫存檔隨即刪除。
pub(crate) fn write_temp(
    target: &Path,
    format: Format,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> Result<TempFile, ExtractError> {
    let write =
        |out: &mut BufWriter<File>| write(out).map_err(|error| write_error(&error, format, cancel));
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
        .map_err(|error| write_error(&error, format, cancel))?;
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

pub(crate) fn write_error(error: &io::Error, format: Format, cancel: &AtomicBool) -> ExtractError {
    match error.kind() {
        io::ErrorKind::Interrupted if cancel.load(Ordering::Relaxed) => ExtractError::Cancelled,
        io::ErrorKind::InvalidData => {
            ExtractError::Other(format!("內容無法表示為 {format}：{error}"))
        }
        _ => ExtractError::Other(format!("無法寫入完整輸出：{error}")),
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
    let characters = document.pages.iter().map(characters).sum();
    let mut outcome = Outcome::new(document.pages.len(), characters);
    outcome.picture_pages = document.picture_pages().count();
    let causes = || document.warnings.iter().map(|warning| &warning.cause);
    outcome.review = Review {
        rebuilt: causes().any(is_rebuilt),
        incomplete: causes().any(is_incomplete),
        nearly_empty: outcome.no_text && nearly_empty(document),
    };
    outcome.diagnostics = document
        .warnings
        .iter()
        .map(|warning| diagnostic(warning.page, warning))
        .collect();
    outcome
}

/// 給使用者看的警告。頁碼由 1 起算，0 代表整份文件。
pub(crate) fn diagnostic(page: usize, warning: &impl Display) -> String {
    match page {
        0 => format!("整份文件：{warning}"),
        page => format!("第 {page} 頁：{warning}"),
    }
}

/// 檔案的索引損壞並已修復。引擎將權限不一致等整份文件的警告也放在同一類，需另外排除。
pub(crate) fn is_rebuilt(cause: &WarningCause) -> bool {
    matches!(cause, WarningCause::Rebuilt(warning) if warning.cause == content::WarningCause::Rebuilt)
}

/// 原稿看得見的內容沒有出現在輸出中。改以圖片或近似方式表示的不算，權限設定的問題也不算。
pub(crate) fn is_incomplete(cause: &WarningCause) -> bool {
    use content::WarningCause as Flaw;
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
        WarningCause::Rebuilt(_)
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

/// 至少九成的頁面沒有內容。
fn nearly_empty(document: &Prepared) -> bool {
    let filled = document
        .pages
        .iter()
        .zip(1..)
        .filter(|&(page, number)| {
            characters(page) >= MIN_PAGE_CHARACTERS
                || pictures(page) > blank_images(document, number)
        })
        .count();
    !document.pages.is_empty() && filled * 10 <= document.pages.len()
}

/// 一頁中無法解碼、只留下空白位置的圖片數。
fn blank_images(document: &Prepared, page: usize) -> usize {
    document
        .warnings
        .iter()
        .filter(|warning| warning.page == page)
        .filter_map(|warning| match &warning.cause {
            WarningCause::Content(flaw) if flaw.cause == content::WarningCause::BlankImage => {
                Some(flaw.count)
            }
            _ => None,
        })
        .sum()
}

/// 段落與表格儲存格中的文字與行內圖片。
fn block_runs(blocks: &[Block]) -> impl Iterator<Item = &Run> {
    blocks
        .iter()
        .flat_map(|block| match block {
            Block::Paragraph(paragraph) => vec![paragraph],
            Block::Table(table) => table
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .flat_map(|cell| &cell.paragraphs)
                .collect(),
            Block::Separator(_) => Vec::new(),
        })
        .flat_map(|paragraph| &paragraph.runs)
}

/// 一頁的內文、頁首與頁尾，不含固定位置的圖片與文字框。
fn page_runs(page: &PageLayout) -> impl Iterator<Item = &Run> {
    let edges = page.header.iter().chain(&page.footer);
    block_runs(&page.blocks).chain(edges.flat_map(|paragraph| &paragraph.runs))
}

/// 一頁中的圖片數，包含留白的圖片與側欄文字框內的圖片。
fn pictures(page: &PageLayout) -> usize {
    page_runs(page).map(run_pictures).sum::<usize>()
        + page.floats.iter().map(figure_pictures).sum::<usize>()
}

fn run_pictures(run: &Run) -> usize {
    match &run.kind {
        RunKind::Figure(figure) => figure_pictures(figure),
        _ => 0,
    }
}

fn figure_pictures(figure: &Figure) -> usize {
    usize::from(figure.picture.is_some())
        + block_runs(&figure.blocks).map(run_pictures).sum::<usize>()
}

/// 一頁中可編輯的非空白字元數，用來判斷是否沒有文字層。
fn characters(page: &PageLayout) -> usize {
    page_runs(page).map(run_characters).sum::<usize>()
        + page.floats.iter().map(figure_characters).sum::<usize>()
}

/// 文字的字元數。行內圖片計算其中的文字。
fn run_characters(run: &Run) -> usize {
    match &run.kind {
        RunKind::Figure(figure) => figure_characters(figure),
        _ => run.text.chars().filter(|c| !c.is_whitespace()).count(),
    }
}

/// 圖片標籤與側欄文字框的字元數。
fn figure_characters(figure: &Figure) -> usize {
    let labels = figure.labels.iter().flat_map(|label| &label.runs);
    labels
        .chain(block_runs(&figure.blocks))
        .map(run_characters)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stardust_sea_pdf::model::{Cell, Paragraph, Row, Table};
    use std::fs;

    fn paragraph(run: Run) -> Paragraph {
        Paragraph {
            runs: vec![run],
            ..Paragraph::default()
        }
    }

    fn text(text: &str) -> Run {
        Run {
            text: text.to_owned(),
            ..Run::default()
        }
    }

    /// 只有一個側欄文字框的文件。
    fn sidebar_only(blocks: Vec<Block>) -> Prepared {
        let mut document = prepare(
            &fs::read("tests/fixtures/text.pdf").expect("無法讀取測試檔"),
            &Options::default(),
            &AtomicBool::new(false),
            |_| {},
        )
        .expect("測試檔應可轉換");
        document.warnings.clear();
        document.pages = vec![PageLayout {
            floats: vec![Figure {
                blocks,
                ..Figure::default()
            }],
            ..PageLayout::default()
        }];
        document
    }

    #[test]
    fn text_in_sidebar_boxes_counts_as_text() {
        let table = Table {
            rows: vec![Row {
                cells: vec![Cell {
                    paragraphs: vec![paragraph(text("表格 文字"))],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..Table::default()
        };
        let document = sidebar_only(vec![
            Block::Paragraph(paragraph(text("側欄 段落的文字"))),
            Block::Table(table),
        ]);
        assert_eq!(characters(&document.pages[0]), 11);
        let outcome = outcome(&document);
        assert!(!outcome.no_text);
        assert_eq!(outcome.review, Review::default());
    }

    #[test]
    fn pictures_in_sidebar_boxes_count_as_content() {
        let picture = Run {
            kind: RunKind::Figure(Box::new(Figure {
                picture: Some(0),
                ..Figure::default()
            })),
            ..Run::default()
        };
        let document = sidebar_only(vec![Block::Paragraph(paragraph(picture))]);
        assert_eq!(pictures(&document.pages[0]), 1);
        assert!(!nearly_empty(&document));
        assert!(nearly_empty(&sidebar_only(Vec::new())));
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
        let partial = |out: &mut BufWriter<fs::File>, kind| {
            out.write_all(&vec![0; 100_000])?;
            Err(io::Error::from(kind))
        };

        let failed = write_temp(&path, Format::Docx, &cancel, |out| {
            partial(out, io::ErrorKind::StorageFull)
        });
        assert!(matches!(failed, Err(ExtractError::Other(_))));
        for (format, name) in [
            (Format::Docx, "DOCX"),
            (Format::Odt, "ODT"),
            (Format::Markdown, "Markdown"),
        ] {
            let failed = write_temp(&path, format, &cancel, |out| {
                partial(out, io::ErrorKind::InvalidData)
            });
            let Err(ExtractError::Other(message)) = failed else {
                panic!("無法表示的內容應失敗");
            };
            assert!(message.contains(&format!("無法表示為 {name}")), "{message}");
        }

        let panicked =
            catch_panic(|| write_temp(&path, Format::Odt, &cancel, |_| panic!("寫出中斷")));
        assert!(matches!(panicked, Err(ExtractError::Other(_))));

        cancel.store(true, Ordering::Relaxed);
        let cancelled = write_temp(&path, Format::Odt, &cancel, |out| {
            partial(out, io::ErrorKind::Interrupted)
        });
        assert!(matches!(cancelled, Err(ExtractError::Cancelled)));

        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "不應留下暫存檔");
        fs::remove_dir_all(dir).unwrap();
    }
}
