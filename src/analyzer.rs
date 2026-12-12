//! 由單頁原始資料推斷橫排文字行、段落和閱讀順序。

mod blocks;
mod figures;
mod grid;
mod lines;
mod partial;
mod stream;

pub use stream::{
    BlockLocation, CrossPageAnalysis, PageBoundary, PageObservation, Relation, RelationKind,
};
mod regions;
#[cfg(test)]
mod tests;
mod typography;

use crate::document_ir::{
    Block, Diagnostic, Document, Fallback, InvalidDocument, Reason, Severity, Stage,
};
use crate::ir_projection;
use crate::raw_page::{RawPage, Rotation, TextPaint};

/// 分析單頁，回傳可獨立驗證的 IR 片段。定位或順序不明時保留擷取順序及診斷。
///
/// # Errors
/// 頁面或來源違反文件 IR 契約時回傳驗證錯誤。
pub fn analyze_page(page: RawPage) -> Result<Document, InvalidDocument> {
    let horizontal_page = page.geometry.rotation == Some(Rotation::None);
    let issue = orientation_issue(&page);
    let blocked: Vec<_> =
        if issue.is_some() && horizontal_page && page.glyphs.len() <= regions::MAX_LAYOUT_GLYPHS {
            (0..page.glyphs.len())
                .filter(|&i| glyph_issue(&page, i).is_some())
                .collect()
        } else {
            Vec::new()
        };
    let orientation = issue;
    let grids = if orientation.is_none() && !page.glyphs.is_empty() {
        grid::candidates(&page)
    } else {
        Vec::new()
    };
    let decoration = margin_decoration(&page);
    let mut document = ir_projection::from_raw_page(page)?;
    let blocks = &mut document.sections[0].blocks;
    figures::flag_decoration(blocks, &decoration);
    let Some(first) = blocks.first() else {
        return Ok(document);
    };
    let Block::Unknown(unknown) = &first.block else {
        return Ok(document);
    };
    let Some(fallback) = &unknown.text else {
        return Ok(document);
    };
    let result = orientation.map_or_else(
        || {
            regions::reconstruct(fallback, &document.text_styles, &grids, &blocks[1..])
                .map_err(|detail| (detail.into(), None))
        },
        Err,
    );
    match result {
        Ok(layout) => apply_layout(&mut document, layout),
        Err((detail, index)) => {
            let partial = if horizontal_page && (index.is_none() || !blocked.is_empty()) {
                partial::salvage(
                    fallback,
                    &document.text_styles,
                    &grids,
                    &blocks[1..],
                    &blocked,
                )
            } else {
                None
            };
            if let Some(rebuilt) = partial {
                blocks.splice(..1, rebuilt);
                typography::apply(&mut document, 0);
                document.diagnostics.push(Diagnostic {
                    source: None,
                    stage: Stage::Analysis,
                    severity: Severity::Info,
                    reason: Reason::PartialStructure,
                    fallback: None,
                    detail: Some(detail),
                });
            } else {
                document.diagnostics.push(Diagnostic {
                    source: first.sources.first().cloned().map(|mut source| {
                        if let Some(index) = index {
                            source.span = crate::document_ir::SourceSpan::Glyphs(index..index + 1);
                        }
                        source
                    }),
                    stage: Stage::Analysis,
                    severity: Severity::Warning,
                    reason: Reason::UnsupportedStructure,
                    fallback: Some(Fallback::PlainText),
                    detail: Some(detail),
                });
            }
        }
    }
    document.validate()?;
    Ok(document)
}

fn apply_layout(document: &mut Document, layout: regions::Layout) {
    let blocks = &mut document.sections[0].blocks;
    let mut remaining: Vec<_> = std::mem::take(blocks)
        .into_iter()
        .skip(1)
        .map(Some)
        .collect();
    for index in layout.consumed_images {
        remaining[index] = None;
    }
    blocks.extend(layout.output.into_iter().filter_map(|output| match output {
        regions::Output::Text(block) => Some(block),
        regions::Output::Object(index) => remaining[index].take().map(|mut block| {
            block.confidence = crate::document_ir::Confidence::Medium;
            block
        }),
    }));
    figures::attach_captions(blocks);
    blocks.extend(remaining.into_iter().flatten());
    typography::apply(document, layout.columns);
    document.diagnostics.extend(layout.diagnostics);
    if layout.tables > 0 || layout.columns > 1 {
        document.diagnostics.push(Diagnostic {
            source: Some(crate::document_ir::SourceRef {
                page: 0,
                bounds: None,
                span: crate::document_ir::SourceSpan::Page,
            }),
            stage: Stage::Analysis,
            severity: Severity::Info,
            reason: Reason::InferredStructure,
            fallback: None,
            detail: Some(format!(
                "重建 {} 個表格，主要閱讀帶為 {} 欄",
                layout.tables, layout.columns
            )),
        });
    }
}

fn orientation_issue(page: &RawPage) -> Option<(String, Option<usize>)> {
    if page.geometry.rotation != Some(Rotation::None) {
        return Some(("頁面旋轉或方向無法確認，保留擷取順序".into(), None));
    }
    page.glyphs.iter().enumerate().find_map(|(index, glyph)| {
        glyph_issue(page, index).map(|detail| (detail, Some(glyph.index)))
    })
}

fn glyph_issue(page: &RawPage, index: usize) -> Option<String> {
    let glyph = &page.glyphs[index];
    if glyph.character().is_some_and(char::is_whitespace) {
        return None;
    }
    if let Some(angle) = glyph.angle_degrees.filter(|angle| {
        let degrees = angle.rem_euclid(360.0);
        let tilt = degrees.min(360.0 - degrees);
        !angle.is_finite() || tilt > 5.0 && !(tilt <= 20.0 && horizontal_neighbor(page, index))
    }) {
        return Some(format!("字形方向為 {angle:.2} 度，保留擷取順序"));
    }
    if matches!(glyph.paint, Some(TextPaint::Invisible | TextPaint::Clip)) {
        return Some("含不可見文字，保留擷取順序".into());
    }
    if glyph.character().is_some_and(|ch| {
        matches!(ch,
            '\u{0590}'..='\u{08ff}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
    }) {
        return Some("含雙向文字線索，保留擷取順序".into());
    }
    None
}

fn horizontal_neighbor(page: &RawPage, index: usize) -> bool {
    let glyph = &page.glyphs[index];
    let Some((x, y)) = glyph.origin else {
        return false;
    };
    // PDF 斜體可由剪切矩陣產生。相鄰原點同基線才採用水平書寫方向。
    [index.checked_sub(1), index.checked_add(1)]
        .into_iter()
        .flatten()
        .any(|neighbor| {
            let Some(other) = page.glyphs.get(neighbor) else {
                return false;
            };
            if other.character().is_none_or(char::is_whitespace) {
                return false;
            }
            let Some((other_x, other_y)) = other.origin else {
                return false;
            };
            let advance = (other_x - x).abs();
            advance.is_finite() && advance >= 0.5 && (other_y - y).abs() <= advance * 0.035 + 0.03
        })
}

fn margin_decoration(page: &RawPage) -> Vec<usize> {
    use crate::raw_page::{FillRule, RawObject};
    let Some(view) = page.geometry.visible_box else {
        return Vec::new();
    };
    if page.geometry.rotation != Some(Rotation::None) {
        return Vec::new();
    }
    page.objects
        .iter()
        .enumerate()
        .take(4096)
        .filter_map(|(index, object)| {
            let RawObject::Path(path) = object else {
                return None;
            };
            let bounds = path.bounds?;
            // 僅標示紙張上下緣的狹長色帶。格線及一般向量維持可回查狀態。
            (path.stroked == Some(false)
                && matches!(path.fill_rule, Some(FillRule::Winding | FillRule::EvenOdd))
                && path.fill.is_some_and(|[_, _, _, alpha]| alpha != 0)
                && bounds.width() >= 0.8 * view.width()
                && (0.2..=2.0).contains(&bounds.height())
                && (bounds.y0 >= view.y1 - 8.0 || bounds.y1 <= view.y0 + 8.0))
                .then_some(index)
        })
        .collect()
}
