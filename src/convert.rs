//! 單一檔案的路徑選擇、寫出及原子提交。

use crate::analyzer::{self, CrossPageAnalysis, RelationKind};
use crate::document_ir::{Document, Reason};
use crate::extract::{self, ExtractError};
use crate::model::PageLayout;
use crate::output::{self, Committed, Format, Reservations, Target, TempFile};
use crate::{ir_projection, layout, native, writer};
use rayon::prelude::*;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// 相容 DOCX 與選用結構重建共用一個轉換入口。ODT 使用共用 IR 寫出。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ConversionMode {
    #[default]
    Compatibility,
    Analyzer,
}

/// 已儲存文件的計數及降級訊息。
#[derive(Debug)]
pub struct Outcome {
    pub pages: usize,
    pub no_text: bool,
    pub native_pages: usize,
    pub partial_pages: usize,
    pub fallback_pages: usize,
    pub diagnostics: Vec<String>,
}

impl Outcome {
    fn new(pages: usize, glyphs: usize) -> Self {
        Self {
            pages,
            no_text: pages > 0 && glyphs < 10_usize.saturating_mul(pages),
            native_pages: 0,
            partial_pages: 0,
            fallback_pages: 0,
            diagnostics: Vec::new(),
        }
    }
}

/// 使用該副檔名的預設路徑。DOCX 保留相容模式，ODT 使用有門檻的 IR。
///
/// # Errors
/// 讀取、分析、寫出、提交失敗或取消時回傳錯誤。
pub fn convert_file(
    input: &Path,
    target: &Target,
    res: &Reservations,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<(Outcome, Committed), ExtractError> {
    convert_file_with_mode(
        input,
        target,
        res,
        cancel,
        progress,
        ConversionMode::Compatibility,
    )
}

/// 在新暫存檔寫出並確認完成後才提交。候選 DOCX 寫出失敗時可重走相容流程。
///
/// # Errors
/// 無法讀寫、輸出副檔名不支援、取消或提交失敗時回傳錯誤。
pub fn convert_file_with_mode(
    input: &Path,
    target: &Target,
    res: &Reservations,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    mode: ConversionMode,
) -> Result<(Outcome, Committed), ExtractError> {
    let format = Format::from_path(&target.path)
        .ok_or_else(|| ExtractError::Other("輸出副檔名須為 .docx 或 .odt".into()))?;
    if input == target.path
        || std::fs::canonicalize(input)
            .ok()
            .zip(std::fs::canonicalize(&target.path).ok())
            .is_some_and(|(a, b)| a == b)
    {
        return Err(ExtractError::Other("輸出路徑不可取代來源 PDF".into()));
    }
    native::check_cancel(cancel)?;
    let source = extract::read_source(input)?;
    let prepared = if format == Format::Docx && mode == ConversionMode::Compatibility {
        compatibility(&source, cancel, |done, total| {
            report(progress, done, total, 0., 0.70)
        })?
    } else {
        choose_pages(&source, format, cancel, progress)?
    };
    progress(0.85);
    let can_retry = match &prepared {
        Prepared::Native { stats, .. } | Prepared::Compatibility { stats, .. } => {
            stats.native_pages + stats.partial_pages > 0
        }
    };
    let (mut outcome, temp) = match write_prepared(prepared, format, target, cancel) {
        Ok(result) => result,
        Err(ExtractError::Cancelled) => return Err(ExtractError::Cancelled),
        Err(error) if can_retry => {
            let fallback = compatibility_for_output(
                &source,
                format,
                cancel,
                vec![format!("結構寫出已回到相容版面：{error}")],
                &[],
                |_, _| {},
            )?;
            write_prepared(fallback, format, target, cancel)?
        }
        Err(error) => return Err(error),
    };
    native::check_cancel(cancel)?;
    let committed = output::commit(temp, target, res, output::path_exists)
        .map_err(|e| ExtractError::Other(format!("無法提交輸出檔：{e}")))?;
    if matches!(committed, Committed::Skipped(_)) {
        outcome.diagnostics.clear();
    }
    progress(1.);
    Ok((outcome, committed))
}

enum Prepared {
    Compatibility {
        layouts: Vec<PageLayout>,
        size: f32,
        stats: Outcome,
    },
    Native {
        pages: Vec<Document>,
        stats: Outcome,
    },
}

fn write_prepared(
    prepared: Prepared,
    format: Format,
    target: &Target,
    cancel: &AtomicBool,
) -> Result<(Outcome, TempFile), ExtractError> {
    native::check_cancel(cancel)?;
    let suffix = match format {
        Format::Docx => "tmp.docx",
        Format::Odt => "tmp.odt",
    };
    let (temp, file) = TempFile::create_with_suffix(&target.path, suffix)
        .map_err(|e| ExtractError::Other(format!("無法建立輸出檔：{e}")))?;
    let mut out = BufWriter::new(file);
    let stats = match prepared {
        Prepared::Compatibility {
            layouts,
            size,
            stats,
        } => {
            writer::write_docx(&layouts, size, &mut out).map_err(ExtractError::Other)?;
            stats
        }
        Prepared::Native { pages, stats } => {
            match format {
                Format::Docx => {
                    native::write_docx(&pages, &mut out, cancel)?;
                }
                Format::Odt => {
                    native::write_odt(&pages, &mut out, cancel)?;
                }
            }
            stats
        }
    };
    out.flush()
        .map_err(|e| ExtractError::Other(format!("無法寫入完整輸出：{e}")))?;
    drop(out);
    Ok((stats, temp))
}

#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "僅計算進度比例，不用於檔案或結構索引"
)]
fn report(progress: &(dyn Fn(f32) + Sync), done: usize, total: usize, start: f32, end: f32) {
    progress(start + (end - start) * done as f32 / total.max(1) as f32);
}

fn compatibility(
    input: &[u8],
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<Prepared, ExtractError> {
    let (mut layouts, size, stats) = legacy_layouts(input, cancel, progress)?;
    layout::merge_across_pages(&mut layouts);
    native::check_cancel(cancel)?;
    Ok(Prepared::Compatibility {
        layouts,
        size,
        stats,
    })
}

fn legacy_layouts(
    input: &[u8],
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<(Vec<PageLayout>, f32, Outcome), ExtractError> {
    let doc = extract::extract_compatibility(input, cancel, progress)?;
    let size = layout::body_size(&doc.pages);
    let running = layout::running_lines(&doc.pages);
    let stats = Outcome::new(
        doc.pages.len(),
        doc.pages.iter().map(|p| p.glyphs.len()).sum(),
    );
    let layouts = doc
        .pages
        .par_iter()
        .map(|p| layout::analyze_with(p, size, &running))
        .collect();
    Ok((layouts, size, stats))
}

const MAX_PAGES: usize = 512;
const MAX_GLYPHS: usize = 300_000;
const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;

struct Selection {
    pages: Vec<Option<Document>>,
    regions: Vec<(usize, Vec<native::OutlineRegion>)>,
    glyphs: usize,
    diagnostics: Vec<String>,
    continuation: bool,
}

fn probe(
    input: &[u8],
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Selection, ExtractError> {
    let mut result = Selection {
        pages: Vec::new(),
        regions: Vec::new(),
        glyphs: 0,
        diagnostics: Vec::new(),
        continuation: false,
    };
    let mut budget_error = None;
    let mut bytes = 0usize;
    let mut stream = CrossPageAnalysis::default();
    let mut relations = 0usize;
    let analyzed = extract::try_for_each_raw_page(input, cancel, |raw, done, total| {
        result.glyphs = result.glyphs.saturating_add(raw.glyphs.len());
        if total > MAX_PAGES || result.glyphs > MAX_GLYPHS {
            budget_error = Some("文件頁數或字形超過結構輸出預算");
            return Err(ExtractError::Other("候選文件超出配置限制".into()));
        }
        let selected = match analyzer::analyze_page(raw) {
            Ok(doc) => match native::eligible(&doc) {
                Ok(()) => {
                    bytes = doc
                        .assets
                        .iter()
                        .fold(bytes, |sum, a| sum.saturating_add(a.bytes.len()));
                    if bytes > MAX_ASSET_BYTES {
                        budget_error = Some("圖片總量超過結構輸出預算");
                        return Err(ExtractError::Other("候選文件超出配置限制".into()));
                    }
                    if let Some(observation) = stream.observe(&doc) {
                        relations += observation.relations.len();
                        result.continuation |= observation
                            .relations
                            .iter()
                            .any(|r| matches!(r.kind, RelationKind::Continuation(_)));
                    }
                    Some(doc)
                }
                Err(reason) => {
                    let regions = native::compatible_regions(&doc);
                    if !regions.is_empty() {
                        result.regions.push((done - 1, regions));
                    }
                    result
                        .diagnostics
                        .push(format!("第 {done} 頁使用相容版面：{reason}"));
                    None
                }
            },
            Err(error) => {
                result
                    .diagnostics
                    .push(format!("第 {done} 頁使用相容版面：{error}"));
                None
            }
        };
        result.pages.push(selected);
        report(progress, done, total, 0., 0.55);
        Ok(())
    });
    if let Some(reason) = budget_error {
        result.pages.clear();
        result.regions.clear();
        result.diagnostics.clear();
        result.diagnostics.push(reason.into());
        return Ok(result);
    }
    analyzed?;
    if relations > 0 {
        result
            .diagnostics
            .push(format!("保留來源頁界，跨頁提示共 {relations} 筆"));
    }
    Ok(result)
}

fn choose_pages(
    input: &[u8],
    format: Format,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Prepared, ExtractError> {
    let mut selected = match probe(input, cancel, progress) {
        Ok(selected) => selected,
        Err(ExtractError::Other(message)) => {
            return compatibility_for_output(
                input,
                format,
                cancel,
                vec![format!("結構擷取失敗，使用相容版面：{message}")],
                &[],
                |_, _| {},
            );
        }
        Err(error) => return Err(error),
    };
    if !selected.continuation && supported_document(&selected.pages) {
        let pages: Vec<_> = selected.pages.into_iter().flatten().collect();
        let mut stats = Outcome::new(pages.len(), selected.glyphs);
        stats.diagnostics = selected.diagnostics;
        for (index, page) in pages.iter().enumerate() {
            if page
                .diagnostics
                .iter()
                .any(|d| d.reason == Reason::PartialStructure)
            {
                stats.partial_pages += 1;
                stats
                    .diagnostics
                    .push(format!("第 {} 頁保留已確認順序的文字區域", index + 1));
            }
        }
        stats.native_pages = stats.pages - stats.partial_pages;
        return Ok(Prepared::Native { pages, stats });
    }
    if selected.pages.len() > 1 && selected.pages.iter().any(Option::is_some) {
        selected.diagnostics.push(if selected.continuation {
            "偵測到可能的跨頁延續，保留相容版面與原分頁策略".into()
        } else {
            "多頁文件保留相容版面與原分頁策略，整份文件未達單欄結構寫出條件".into()
        });
    }
    compatibility_for_output(
        input,
        format,
        cancel,
        selected.diagnostics,
        &selected.regions,
        |done, total| report(progress, done, total, 0.55, 0.75),
    )
}

fn supported_document(pages: &[Option<Document>]) -> bool {
    let [Some(first), rest @ ..] = pages else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    // 正式啟用需全文件的紙張與頁面策略一致。每頁保留自己的段落及表格。
    let paper = first.sections[0].paper;
    pages.iter().all(|page| {
        page.as_ref()
            .is_some_and(|doc| doc.sections[0].paper == paper && native::fits_paged_flow(doc))
    })
}

fn compatibility_for_output(
    source: &[u8],
    format: Format,
    cancel: &AtomicBool,
    diagnostics: Vec<String>,
    regions: &[(usize, Vec<native::OutlineRegion>)],
    progress: impl Fn(usize, usize),
) -> Result<Prepared, ExtractError> {
    let (mut layouts, size, mut stats) = legacy_layouts(source, cancel, progress)?;
    layout::merge_across_pages(&mut layouts);
    stats.fallback_pages = stats.pages;
    stats.diagnostics = diagnostics;
    for (index, regions) in regions {
        if let Some(layout) = layouts.get_mut(*index) {
            let changed = regions.iter().filter(|region| region.apply(layout)).count();
            if changed == 0 {
                continue;
            }
            stats.partial_pages += 1;
            stats.fallback_pages -= 1;
            let page = index + 1;
            let prior = format!("第 {page} 頁使用相容版面：");
            stats.diagnostics.retain(|line| !line.starts_with(&prior));
            stats.diagnostics.push(format!(
                "第 {page} 頁使用已確認的標題與正文分類，其餘內容使用相容版面"
            ));
        }
    }
    if format == Format::Docx {
        Ok(Prepared::Compatibility {
            layouts,
            size,
            stats,
        })
    } else {
        let mut pages = Vec::with_capacity(layouts.len());
        for (index, layout) in layouts.into_iter().enumerate() {
            native::check_cancel(cancel)?;
            pages.push(compatibility_ir(layout, index)?);
        }
        Ok(Prepared::Native { pages, stats })
    }
}

fn compatibility_ir(layout: PageLayout, index: usize) -> Result<Document, ExtractError> {
    let mut doc = ir_projection::from_legacy_layouts([layout])
        .map_err(|e| ExtractError::Other(format!("相容版面轉為 IR 失敗：{e}")))?;
    doc.pages[0].source_index = index;
    Ok(doc)
}
