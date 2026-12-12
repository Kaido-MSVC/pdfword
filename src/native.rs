mod docx;
mod odt;

pub(crate) use docx::write as write_docx;
pub(crate) use odt::write as write_odt;

use crate::document_ir::{
    Asset, Block, Bounds, Cell, Decoration, Document, FontFallback, ImagePlacement, Inline,
    LocatedBlock, Margins, Paragraph, PlacementClip, Reason, Section, Slant, SourceSpan, Table,
};
use crate::extract::ExtractError;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const MAX_TABLE_SLOTS: usize = 65_536;

/// A flattened address map is bounded before allocation and shared by both writers.
pub(super) fn table_grid(table: &Table) -> Result<Vec<&Cell>, String> {
    let width = table.column_widths.len();
    let count = width
        .checked_mul(table.rows.len())
        .filter(|&n| n <= MAX_TABLE_SLOTS)
        .ok_or("表格超出輸出儲存格預算")?;
    let mut grid = vec![None; count];
    for cell in &table.cells {
        let end_row = cell
            .row
            .checked_add(cell.row_span.get())
            .filter(|&n| n <= table.rows.len())
            .ok_or("表格列跨度超出範圍")?;
        let end_col = cell
            .column
            .checked_add(cell.column_span.get())
            .filter(|&n| n <= width)
            .ok_or("表格欄跨度超出範圍")?;
        for row in cell.row..end_row {
            for slot in &mut grid[row * width + cell.column..row * width + end_col] {
                if slot.replace(cell).is_some() {
                    return Err("表格儲存格重疊".into());
                }
            }
        }
    }
    grid.into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "表格含缺少來源的儲存格".into())
}

pub(crate) fn eligible(doc: &Document) -> Result<(), &'static str> {
    let ([page], [section]) = (doc.pages.as_slice(), doc.sections.as_slice()) else {
        return Err("頁面結構無法驗證");
    };
    if doc.diagnostics.iter().any(|d| {
        matches!(
            d.reason,
            Reason::UnsupportedStructure
                | Reason::MissingImage
                | Reason::MissingMask
                | Reason::SkippedObjects
                | Reason::InvalidUnicode
                | Reason::InvalidGeometry
                | Reason::ImageClipUnavailable
                | Reason::ImageAssociationUncertain
        )
    }) {
        return Err("頁面方向、順序或圖像證據不足");
    }
    let mut audit = Audit {
        glyphs: vec![false; page.glyph_count.unwrap_or_default()],
        objects: vec![false; page.object_count.unwrap_or_default()],
        assets: vec![false; doc.assets.len()],
        deferred_paths: Vec::new(),
    };
    audit.visit(&section.blocks)?;
    if audit.glyphs.contains(&false) || audit.assets.contains(&false) {
        return Err("文字或圖片的來源未能唯一對應");
    }
    if audit
        .deferred_paths
        .iter()
        .any(|&object| !audit.objects.get(object).copied().unwrap_or(false))
    {
        return Err("保留相容向量圖或複雜表單");
    }
    Ok(())
}

struct Audit {
    glyphs: Vec<bool>,
    objects: Vec<bool>,
    assets: Vec<bool>,
    deferred_paths: Vec<usize>,
}

impl Audit {
    fn visit(&mut self, blocks: &[LocatedBlock]) -> Result<(), &'static str> {
        for block in blocks {
            match &block.block {
                Block::Paragraph(p) | Block::Heading { paragraph: p, .. } => self.paragraph(p)?,
                Block::List(list) => {
                    for p in list.items.iter().flat_map(|item| &item.paragraphs) {
                        self.paragraph(p)?;
                    }
                }
                Block::Image(figure) => {
                    self.image(&figure.placement)?;
                    if let Some(p) = &figure.caption {
                        self.paragraph(p)?;
                    }
                }
                Block::Table(table) => {
                    if table.rows.len().saturating_mul(table.column_widths.len()) > MAX_TABLE_SLOTS
                    {
                        return Err("表格超過輸出預算");
                    }
                    for source in &block.sources {
                        if let SourceSpan::Objects(range) = &source.span {
                            let slots = self
                                .objects
                                .get_mut(range.clone())
                                .ok_or("表格物件來源不符")?;
                            if slots.iter_mut().any(|slot| std::mem::replace(slot, true)) {
                                return Err("表格物件來源重複");
                            }
                        }
                    }
                    for cell in &table.cells {
                        self.visit(&cell.contents)?;
                    }
                }
                Block::Unknown(u) => {
                    if let Some(p) = &u.text {
                        if u.reason != Reason::PartialStructure || !linear_fallback(p) {
                            return Err("保留整頁相容處理，區域閱讀順序未確認");
                        }
                        self.paragraph(p)?;
                    } else if u.reason != Reason::DecorativeGraphic {
                        for source in &block.sources {
                            if let SourceSpan::Objects(range) = &source.span {
                                self.deferred_paths.extend(range.clone());
                            }
                        }
                    }
                }
                Block::PageBreak => {}
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, p: &Paragraph) -> Result<(), &'static str> {
        for inline in p.lines.iter().flat_map(|l| &l.inlines) {
            match inline {
                Inline::Text(run) => {
                    if let Some(SourceSpan::Glyphs(range)) = run.source.as_ref().map(|s| &s.span) {
                        for used in self
                            .glyphs
                            .get_mut(range.clone())
                            .ok_or("字形來源超出範圍")?
                        {
                            if std::mem::replace(used, true) {
                                return Err("字形來源重複");
                            }
                        }
                    } else if !run.text.trim().is_empty() {
                        return Err("有文字缺少來源");
                    }
                }
                Inline::Image(image) => self.image(image)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn image(&mut self, image: &ImagePlacement) -> Result<(), &'static str> {
        if !matches!(image.clip, PlacementClip::Uncropped)
            || image.bounds.is_none()
            || image.opacity.is_some()
            || image.corners.is_none_or(|[a, b, c]| {
                a.x >= b.x || a.y >= c.y || (a.y - b.y).abs() > 0.25 || (a.x - c.x).abs() > 0.25
            })
        {
            return Err("保留相容圖像裁切、旋轉或定位");
        }
        *self
            .assets
            .get_mut(image.asset.0)
            .ok_or("圖片素材超出範圍")? = true;
        Ok(())
    }
}

// 區域備援只接受已按來源順序排列、可由文字 Run 完整表示的一條橫排行。
fn linear_fallback(p: &Paragraph) -> bool {
    let [line] = p.lines.as_slice() else {
        return false;
    };
    let mut previous: Option<(Bounds, f32)> = None;
    for inline in &line.inlines {
        let Inline::Text(run) = inline else {
            return false;
        };
        for glyph in &run.glyphs {
            let text = &run.text[glyph.bytes.clone()];
            if text.chars().all(char::is_whitespace) {
                continue;
            }
            if text
                .chars()
                .any(|ch| matches!(ch, '\u{0590}'..='\u{08ff}' | '\u{200e}'..='\u{206f}'))
            {
                return false;
            }
            let (Some(bounds), Some(origin)) = (glyph.bounds, glyph.origin) else {
                return false;
            };
            if previous.is_some_and(|(last, baseline)| {
                (origin.y - baseline).abs() > 0.5
                    || bounds.min.x < last.min.x
                    || bounds.min.x - last.max.x > 8.0
                    || last.max.x - bounds.min.x > 0.5 * (last.max.x - last.min.x)
            }) {
                return false;
            }
            previous = Some((bounds, origin.y));
        }
    }
    previous.is_some()
}

pub(super) fn asset<'a>(doc: &'a Document, image: &ImagePlacement) -> Result<&'a Asset, String> {
    doc.assets
        .get(image.asset.0)
        .ok_or_else(|| "找不到圖片素材".into())
}

pub(super) fn image_size(image: &ImagePlacement, asset: &Asset, max_width: f32) -> (f32, f32) {
    let size = image
        .bounds
        .map_or((96.0, 96.0), |b| (b.max.x - b.min.x, b.max.y - b.min.y));
    let (w, h) = if image.bounds.is_none() {
        (size.0, size.1 * pixel_ratio(asset))
    } else {
        size
    };
    let ratio = (max_width / w.max(1.0)).min(1.0);
    ((w * ratio).max(1.0), (h * ratio).max(1.0))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "IR 已限定圖片的像素尺寸，僅以浮點數計算顯示比例"
)]
fn pixel_ratio(asset: &Asset) -> f32 {
    asset.height_px as f32 / asset.width_px.max(1) as f32
}

pub(super) fn margins(section: &Section) -> Margins {
    let size = section.paper;
    let bounds = section
        .blocks
        .iter()
        .filter_map(block_bounds)
        .reduce(|a, b| Bounds {
            min: crate::document_ir::Point {
                x: a.min.x.min(b.min.x),
                y: a.min.y.min(b.min.y),
            },
            max: crate::document_ir::Point {
                x: a.max.x.max(b.max.x),
                y: a.max.y.max(b.max.y),
            },
        });
    let default = bounds.map_or(
        Margins {
            top: 36.,
            right: 36.,
            bottom: 36.,
            left: 36.,
        },
        |b| Margins {
            top: b.min.y,
            left: b.min.x,
            bottom: size.height - b.max.y,
            right: size.width - b.max.x,
        },
    );
    let chosen = section.margins.unwrap_or(default);
    let x = |pt: f32| pt.clamp(0.0, 90.0_f32.min(size.width / 4.0));
    let y = |pt: f32| pt.clamp(0.0, 90.0_f32.min(size.height / 4.0));
    Margins {
        top: y(chosen.top),
        right: x(chosen.right),
        bottom: y(chosen.bottom),
        left: x(chosen.left),
    }
}

fn combine_bounds(a: Bounds, b: Bounds) -> Bounds {
    Bounds {
        min: crate::document_ir::Point {
            x: a.min.x.min(b.min.x),
            y: a.min.y.min(b.min.y),
        },
        max: crate::document_ir::Point {
            x: a.max.x.max(b.max.x),
            y: a.max.y.max(b.max.y),
        },
    }
}

fn block_bounds(block: &LocatedBlock) -> Option<Bounds> {
    match &block.block {
        Block::Paragraph(p) | Block::Heading { paragraph: p, .. } => p
            .lines
            .iter()
            .filter_map(|line| line.bounds)
            .reduce(combine_bounds),
        Block::Table(t) => t.bounds,
        Block::Image(f) => f.placement.bounds,
        _ => None,
    }
}

/// 多頁僅使用有明確留白的單欄頁，避免頁節與 Office 行高差異擠出空白頁。
pub(crate) fn fits_paged_flow(doc: &Document) -> bool {
    let section = &doc.sections[0];
    section.header.is_empty()
        && section.footer.is_empty()
        && columns(section).is_none()
        && section
            .blocks
            .iter()
            .filter(|b| !matches!(b.block, Block::Unknown(_)))
            .try_fold(None, |bottom, block| {
                let supported = match &block.block {
                    Block::Paragraph(_) | Block::Heading { .. } => true,
                    Block::Table(table) => {
                        block.confidence == crate::document_ir::Confidence::High
                            && table_grid(table).is_ok()
                    }
                    _ => false,
                };
                let b = block_bounds(block)?;
                (supported
                    && b.min.x >= 0.
                    && b.min.y >= bottom.unwrap_or(0.) - 2.
                    && b.max.x <= section.paper.width
                    && b.max.y <= section.paper.height - 72.)
                    .then_some(Some(b.max.y))
            })
            .flatten()
            .is_some()
        && section
            .blocks
            .iter()
            .all(|b| !matches!(&b.block, Block::Unknown(u) if u.text.is_some()))
}

pub(crate) struct OutlineRegion {
    lines: Vec<String>,
    heading: Option<u8>,
}

pub(crate) fn compatible_regions(doc: &Document) -> Vec<OutlineRegion> {
    if !doc
        .diagnostics
        .iter()
        .any(|d| d.reason == Reason::PartialStructure)
        || doc.diagnostics.iter().any(|d| {
            matches!(
                d.reason,
                Reason::InvalidGeometry | Reason::InvalidUnicode | Reason::SkippedObjects
            )
        })
    {
        return Vec::new();
    }
    doc.sections[0]
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let (paragraph, heading) = match &block.block {
                Block::Heading { level, paragraph } if index == 0 && paragraph.lines.len() == 1 => {
                    let bounds = paragraph.lines[0].bounds?;
                    if bounds.min.y < 0. || bounds.max.y > doc.pages[0].size.height * 0.25 {
                        return None;
                    }
                    let level = heading_number(*level);
                    (paragraph, Some(level).filter(|level| *level <= 3)?)
                }
                Block::Paragraph(paragraph) if (2..=4).contains(&paragraph.lines.len()) => {
                    return Some(OutlineRegion {
                        lines: region_lines(paragraph)?,
                        heading: None,
                    });
                }
                _ => return None,
            };
            Some(OutlineRegion {
                lines: region_lines(paragraph)?,
                heading: Some(heading),
            })
        })
        .collect()
}

fn region_lines(paragraph: &Paragraph) -> Option<Vec<String>> {
    paragraph
        .lines
        .iter()
        .map(|line| {
            let mut text = String::new();
            for inline in &line.inlines {
                match inline {
                    Inline::Text(run)
                        if matches!(
                            run.source.as_ref().map(|s| &s.span),
                            Some(SourceSpan::Glyphs(_))
                        ) =>
                    {
                        text.extend(run.text.chars().filter(|ch| !ch.is_whitespace()));
                    }
                    Inline::InferredSpace => (),
                    _ => return None,
                }
            }
            (!text.is_empty()).then_some(text)
        })
        .collect()
}

impl OutlineRegion {
    /// 只調整唯一連續對應區域的大綱。相容版面的文字、字級與區塊順序仍由原流程決定。
    pub(crate) fn apply(&self, layout: &mut crate::model::PageLayout) -> bool {
        use crate::model::Block as Legacy;
        let same_text = |block: &Legacy, text: &str| matches!(block, Legacy::Paragraph(p) if p.text().chars().filter(|ch| !ch.is_whitespace()).eq(text.chars()));
        let joined = self.lines.concat();
        let matches_joined = layout
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                (self.lines.len() > 1 && same_text(block, &joined)).then_some((index, 1))
            });
        let matches_lines = layout
            .blocks
            .windows(self.lines.len())
            .enumerate()
            .filter_map(|(index, blocks)| {
                ((self.heading.is_none() || index == 0)
                    && blocks
                        .iter()
                        .zip(&self.lines)
                        .all(|(block, line)| same_text(block, line)))
                .then_some((index, self.lines.len()))
            });
        let mut matches = matches_joined.chain(matches_lines);
        let Some((start, count)) = matches.next() else {
            return false;
        };
        if matches.next().is_some() {
            return false;
        }
        let mut changed = false;
        for block in &mut layout.blocks[start..start + count] {
            if let Legacy::Paragraph(p) = block
                && p.heading != self.heading
            {
                p.heading = self.heading;
                changed = true;
            }
        }
        changed
    }
}

pub(super) fn clean_text(text: &str) -> String {
    text.chars()
        .filter_map(|ch| match ch {
            '\n' | '\r' | '\t' => Some(' '),
            '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => {
                Some(ch)
            }
            _ => None,
        })
        .collect()
}

pub(super) fn fonts(doc: &Document, run: &crate::document_ir::TextRun) -> (String, String) {
    let family = run
        .style
        .and_then(|id| doc.text_styles.get(id.0))
        .and_then(|style| style.font)
        .and_then(|id| doc.fonts.get(id.0))
        .map_or("", |font| font.family.as_str());
    let (latin, east) = crate::fonts::map_font(family);
    let preferred = run.font_fallback.and_then(|fallback| match fallback {
        FontFallback::Japanese | FontFallback::Korean
            if family.is_empty() || east == crate::fonts::DEFAULT_EAST_ASIA =>
        {
            fallback.families().first()
        }
        _ => None,
    });
    (latin, preferred.map_or(east, |name| (*name).to_string()))
}

pub(super) fn rgb(color: [u8; 4]) -> String {
    format!("{:02X}{:02X}{:02X}", color[0], color[1], color[2])
}

pub(super) fn bold(weight: Option<u32>) -> bool {
    weight.is_some_and(|w| w >= 600)
}
pub(super) fn italic(slant: Option<Slant>) -> bool {
    slant == Some(Slant::Italic)
}
pub(super) fn underline(decoration: Option<Decoration>) -> bool {
    decoration == Some(Decoration::Underline)
}

pub(super) fn check_cancel(cancel: &AtomicBool) -> Result<(), ExtractError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ExtractError::Cancelled)
    } else {
        Ok(())
    }
}

// 清單標記存在於來源第一行時，僅略過由原生編號元件重現的前綴。
pub(super) fn marker_skip(p: &Paragraph, marker: &str) -> usize {
    let Some(line) = p.lines.first() else {
        return 0;
    };
    let text: String = line
        .inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(run) => run.text.as_str(),
            Inline::InferredSpace => " ",
            _ => "",
        })
        .collect();
    let trimmed = text.trim_start();
    let Some(after) = trimmed.strip_prefix(marker) else {
        return 0;
    };
    if !after.starts_with(char::is_whitespace) {
        return 0;
    }
    text.len() - after.trim_start().len()
}

pub(super) fn skip_text<'a>(text: &'a str, remaining: &mut usize) -> &'a str {
    let taken = text.len().min(*remaining);
    *remaining -= taken;
    text.get(taken..).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub(super) struct ColumnPlan {
    pub title_end: usize,
    pub right_start: usize,
    pub gap: f32,
}

pub(super) fn columns(section: &Section) -> Option<ColumnPlan> {
    let title_end = section
        .blocks
        .iter()
        .take_while(|b| matches!(b.block, Block::Heading { .. }))
        .count();
    if title_end == 0 {
        return None;
    }
    let mut body = section
        .blocks
        .get(title_end..)?
        .iter()
        .map(|block| {
            let Block::Paragraph(p) = &block.block else {
                return None;
            };
            (p.lines.len() >= 2).then(|| block_bounds(block)).flatten()
        })
        .collect::<Option<Vec<_>>>()?;
    if body.len() < 4 {
        return None;
    }
    let left_x = body[0].min.x;
    let right = body
        .iter()
        .position(|b| b.min.x - left_x >= section.paper.width * 0.18)?;
    if right < 2 || body.len() - right < 2 {
        return None;
    }
    let right_x = body[right].min.x;
    if body[..right].iter().any(|b| (b.min.x - left_x).abs() > 8.)
        || body[right..].iter().any(|b| (b.min.x - right_x).abs() > 8.)
    {
        return None;
    }
    let lower = body.split_off(right);
    let left = body.into_iter().reduce(combine_bounds)?;
    let right_bounds = lower.into_iter().reduce(combine_bounds)?;
    let available = section.paper.width - margins(section).left - margins(section).right;
    let gap = right_bounds.min.x - left.max.x;
    if !(12. ..=80.).contains(&gap)
        || (left.min.y - right_bounds.min.y).abs() > 6.
        || ((available - gap) * 0.5 - (left.max.x - left.min.x)).abs() > 12.
        || ((available - gap) * 0.5 - (right_bounds.max.x - right_bounds.min.x)).abs() > 12.
    {
        return None;
    }
    Some(ColumnPlan {
        title_end,
        right_start: title_end + right,
        gap: (gap - 6.).max(10.),
    })
}

pub(super) const fn heading_number(level: crate::document_ir::HeadingLevel) -> u8 {
    match level {
        crate::document_ir::HeadingLevel::One => 1,
        crate::document_ir::HeadingLevel::Two => 2,
        crate::document_ir::HeadingLevel::Three => 3,
        crate::document_ir::HeadingLevel::Four => 4,
        crate::document_ir::HeadingLevel::Five => 5,
        crate::document_ir::HeadingLevel::Six => 6,
    }
}
