//! 純文字輸出：逐頁讀取並直接寫入暫存檔，每頁只讀一次。
//!
//! 內容與警告和 `stardust_sea_pdf::output::write_text` 相同。它不回報進度與字數，因此由這裡逐頁讀取。

use crate::convert::{Outcome, Review};
use crate::extract::{ExtractError, NoText};
use crate::output::{self, Committed, Format, Reservations, Target};
use crate::stardust::{self, commit_error, convert_error, write_error};
use stardust_sea_pdf::convert::WarningCause;
use stardust_sea_pdf::engine::document::PdfDocument;
use stardust_sea_pdf::engine::{Limits, content};
use stardust_sea_pdf::reader::Reader;
use stardust_sea_pdf::text::Options;
use stardust_sea_pdf::{Error, Password};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// 輸出 UTF-8 純文字並提交。沒有任何文字時不產生檔案。
pub(crate) fn save(
    source: &[u8],
    target: &Target,
    password: Option<&Password>,
    res: &Reservations,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<(Outcome, Committed), ExtractError> {
    let (temp, extracted) = stardust::write_temp_with(&target.path, Format::Txt, cancel, |out| {
        extract(source, password, cancel, progress, out)
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(ExtractError::Cancelled);
    }
    if extracted.characters == 0 {
        // `temp` 在此被丟棄並刪除
        return Err(ExtractError::NoText {
            reason: match extracted.unmapped {
                0 => NoText::Blank,
                count => NoText::Unmapped(count),
            },
            warnings: extracted.diagnostics(),
        });
    }
    let committed = output::commit(temp, target, res, output::path_exists)
        .map_err(|error| commit_error(&error, Format::Txt))?;
    Ok((extracted.outcome(), committed))
}

/// 寫出的內容摘要。
#[derive(Debug, Default)]
struct Extracted {
    pages: usize,
    /// 不含空白與換行。
    characters: usize,
    /// 沒有 Unicode 對照而未納入的字元數。
    unmapped: usize,
    flaws: Vec<Flaw>,
}

/// 一則警告。`page` 由 1 起算，0 代表整份文件。
#[derive(Debug)]
struct Flaw {
    page: usize,
    cause: WarningCause,
    message: String,
}

impl Flaw {
    fn of_document(warning: &content::Warning) -> Self {
        Self {
            page: 0,
            message: warning.to_string(),
            cause: WarningCause::Rebuilt(warning.clone()),
        }
    }

    fn of_page(page: usize, warning: &content::Warning) -> Self {
        let cause = if warning.cause.is_annotation() {
            WarningCause::Appearance
        } else {
            WarningCause::Content
        };
        Self {
            page,
            message: warning.to_string(),
            cause: cause(warning.clone()),
        }
    }

    fn unmapped(page: usize, count: usize) -> Self {
        Self {
            page,
            message: format!("{count} 個字元沒有對應的文字，未納入"),
            cause: WarningCause::UnmappedText { count },
        }
    }
}

impl Extracted {
    fn diagnostics(&self) -> Vec<String> {
        self.flaws
            .iter()
            .map(|flaw| stardust::diagnostic(flaw.page, &flaw.message))
            .collect()
    }

    fn outcome(&self) -> Outcome {
        let mut outcome = Outcome::new(self.pages, self.characters);
        let causes = || self.flaws.iter().map(|flaw| &flaw.cause);
        outcome.review = Review {
            rebuilt: causes().any(stardust::is_rebuilt),
            incomplete: causes().any(stardust::is_incomplete),
            // 圖片本來就不會輸出，文字過少時由 `no_text` 提示
            nearly_empty: false,
        };
        outcome.diagnostics = self.diagnostics();
        outcome
    }
}

/// 逐頁寫出文字，頁與頁之間空一行，包含看不見的文字。無法讀取的頁面留空並列入警告。
///
/// 所有頁面都無法讀取時，回傳第一頁的錯誤。
fn extract(
    source: &[u8],
    password: Option<&Password>,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    out: &mut impl Write,
) -> Result<Extracted, ExtractError> {
    let read_failed = |error: Error| convert_error(&error, password);
    let write_failed = |error: io::Error| write_error(&error, Format::Txt, cancel);
    let mut reader = Reader::open(source, password, cancel).map_err(read_failed)?;
    if !reader.allows_copying() {
        return Err(read_failed(Error::CopyingProhibited));
    }
    let mut extracted = Extracted {
        pages: reader.page_count(),
        flaws: reader.warnings().iter().map(Flaw::of_document).collect(),
        ..Extracted::default()
    };
    // `Reader` 不提供無法讀取的頁面的警告，遇到時才由引擎另外開啟。頁面內容不會重讀
    let mut structure = None;
    let mut first_error = None;
    let mut unread = 0_usize;
    for page in 1..=extracted.pages {
        if page > 1 {
            out.write_all(b"\n").map_err(write_failed)?;
        }
        match reader.page_text(page, &Options::default()) {
            Ok(content) => {
                let text = content.text();
                writeln!(out, "{text}").map_err(write_failed)?;
                extracted.characters += text.chars().filter(|c| !c.is_whitespace()).count();
                let warnings = content.warnings().iter();
                extracted
                    .flaws
                    .extend(warnings.map(|warning| Flaw::of_page(page, warning)));
                if content.unmapped() > 0 {
                    extracted.unmapped += content.unmapped();
                    extracted
                        .flaws
                        .push(Flaw::unmapped(page, content.unmapped()));
                }
            }
            // 只有這一頁損壞或未支援
            Err(error @ (Error::Damaged(_) | Error::Unsupported(_))) => {
                out.write_all(b"\n").map_err(write_failed)?;
                first_error.get_or_insert(error);
                unread += 1;
                let document = match &mut structure {
                    Some(document) => document,
                    empty => empty.insert(
                        PdfDocument::open_with_password(
                            source,
                            Limits::default(),
                            cancel,
                            password,
                        )
                        .map_err(|error| read_failed(error.into()))?,
                    ),
                };
                let blank = document
                    .blank_scene(page - 1)
                    .map_err(|error| read_failed(error.into()))?;
                let warnings = blank.warnings.iter();
                extracted
                    .flaws
                    .extend(warnings.map(|warning| Flaw::of_page(page, warning)));
            }
            Err(error) => return Err(read_failed(error)),
        }
        progress(fraction(page, extracted.pages));
    }
    match first_error {
        Some(error) if unread == extracted.pages => Err(read_failed(error)),
        _ => Ok(extracted),
    }
}

/// 已完成的比例。引擎的頁數上限為 4,096。
fn fraction(done: usize, total: usize) -> f32 {
    let float = |value: usize| f32::from(u16::try_from(value).unwrap_or(u16::MAX));
    float(done) / float(total).max(1.)
}
