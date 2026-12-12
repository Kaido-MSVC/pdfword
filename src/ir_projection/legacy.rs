use super::{PROJECTED_CONFIDENCE, bounds, section, text_style};
use crate::document_ir::{
    Align, Alpha, Asset, AssetId, AssetMime, Block, Cell, Decoration, Document, Extraction, Figure,
    HeadingLevel, ImageAnchor, ImagePlacement, Inline, InvalidDocument, LocatedBlock, Page,
    Margins, PageContent, Paragraph, ParagraphStyle, ParagraphStyleId, PlacementClip, RowRole, Size, Slant,
    SourceRef, SourceSpan, Table, TableRow, TextLine, TextRun, TextStyle, VerticalAlign, Violation,
};
use crate::model::{self, PageLayout, VMerge};
use std::collections::HashMap;
use std::num::NonZeroUsize;

/// 接收現有分析器的逐頁結果（執行跨頁合併前），依既有區塊順序建立文件快照。
/// 已編碼圖片和字串移交給 IR，來源精度限於版面層能提供的頁面與區域。
///
/// # Errors
/// 頁面、表格延續格、素材資料或其他欄位違反 IR 結構契約時回傳錯誤。
pub fn from_legacy_layouts(
    layouts: impl IntoIterator<Item = PageLayout>,
) -> Result<Document, InvalidDocument> {
    let mut doc = Document::default();
    for (page, layout) in layouts.into_iter().enumerate() {
        let size = Size {
            width: layout.width,
            height: layout.height,
        };
        let mut source = SourceRef {
            page,
            bounds: None,
            span: SourceSpan::Page,
        };
        doc.pages.push(Page {
            source_index: page,
            size,
            content: PageContent::Unknown,
            extraction: Extraction::Unknown,
            glyph_count: None,
            object_count: None,
        });
        let mut blocks = Vec::with_capacity(layout.blocks.len());
        for block in layout.blocks {
            let block = match block {
                model::Block::Paragraph(p) => {
                    source.bounds = None;
                    paragraph_block(&mut doc, p)?
                }
                model::Block::Table(t) => {
                    source.bounds = bounds(t.bbox);
                    Block::Table(table(&mut doc, t, &source).map_err(|violation| {
                        InvalidDocument {
                            violation,
                            block: None,
                        }
                    })?)
                }
                model::Block::Image(image) => {
                    source.bounds = bounds(image.bbox);
                    Block::Image(figure(&mut doc, image, &source))
                }
            };
            blocks.push(located(block, source.clone()));
        }
        if let Some(previous) = doc
            .sections
            .last_mut()
            .filter(|previous| previous.paper == size)
        {
            previous.blocks.extend(blocks);
        } else {
            let mut section = section(size);
            let clamp = |distance: f32| distance.clamp(18.0, 144.0);
            section.margins = Some(Margins {
                top: clamp(layout.content.y0),
                right: clamp(size.width - layout.content.x1),
                bottom: clamp(size.height - layout.content.y1),
                left: clamp(layout.content.x0),
            });
            section.blocks = blocks;
            doc.sections.push(section);
        }
    }
    doc.validate()?;
    Ok(doc)
}

fn located(block: Block, source: SourceRef) -> LocatedBlock {
    LocatedBlock {
        block,
        sources: vec![source],
        confidence: PROJECTED_CONFIDENCE,
    }
}

fn paragraph_block(doc: &mut Document, p: model::Paragraph) -> Result<Block, InvalidDocument> {
    let level = match p.heading {
        None => None,
        Some(1) => Some(HeadingLevel::One),
        Some(2) => Some(HeadingLevel::Two),
        Some(3) => Some(HeadingLevel::Three),
        _ => {
            return Err(InvalidDocument {
                violation: Violation::StyleReference,
                block: None,
            });
        }
    };
    let paragraph = paragraph(doc, p);
    Ok(match level {
        Some(level) => Block::Heading { level, paragraph },
        None => Block::Paragraph(paragraph),
    })
}

fn paragraph(doc: &mut Document, p: model::Paragraph) -> Paragraph {
    let style = ParagraphStyle {
        align: Some(match p.align {
            model::Align::Left => Align::Left,
            model::Align::Center => Align::Center,
            model::Align::Right => Align::Right,
            model::Align::Justify => Align::Justify,
        }),
        indent_left: Some(p.indent_left),
        indent_first: Some(p.indent_first),
        space_before: Some(p.space_before),
        default_text_size: Some(p.size),
        ..ParagraphStyle::default()
    };
    let key = doc
        .paragraph_styles
        .iter()
        .position(|entry| *entry == style)
        .unwrap_or_else(|| {
            let index = doc.paragraph_styles.len();
            doc.paragraph_styles.push(style);
            index
        });
    let inlines = p
        .runs
        .into_iter()
        .map(|run| {
            if run.tab {
                return Inline::Tab;
            }
            let style = TextStyle {
                size: Some(run.size),
                weight: Some(if run.bold { 700 } else { 400 }),
                slant: Some(if run.italic {
                    Slant::Italic
                } else {
                    Slant::Upright
                }),
                decoration: Some(if run.underline {
                    Decoration::Underline
                } else {
                    Decoration::None
                }),
                color: Some(opaque(run.color)),
                ..TextStyle::default()
            };
            let style = text_style(doc, run.font, style);
            Inline::Text(TextRun {
                script_position: None,
                glyph_gap: None,
                word_gap: None,
                font_fallback: None,
                text: run.text,
                style: Some(style),
                glyphs: Vec::new(),
                source: None,
            })
        })
        .collect();
    Paragraph {
        style: Some(ParagraphStyleId(key)),
        // 既有段落已合併實體行，只保留文字及行內結構。
        lines: vec![TextLine {
            inlines,
            ..TextLine::default()
        }],
    }
}

fn figure(doc: &mut Document, image: model::ImageItem, source: &SourceRef) -> Figure {
    let asset = AssetId(doc.assets.len());
    doc.assets.push(Asset {
        mime: AssetMime::Png,
        width_px: image.px_w,
        height_px: image.px_h,
        source_size: None,
        alpha: Alpha::Unknown,
        bytes: image.png,
        source: Some(source.clone()),
    });
    Figure {
        placement: ImagePlacement {
            clip: PlacementClip::Unknown,
            asset,
            anchor: ImageAnchor::Flow,
            bounds: source.bounds,
            corners: None,
            opacity: None,
        },
        caption: None,
    }
}

fn table(doc: &mut Document, table: model::Table, source: &SourceRef) -> Result<Table, Violation> {
    let mut cells: Vec<Cell> = Vec::new();
    let mut rows = Vec::with_capacity(table.rows.len());
    let mut previous = HashMap::<usize, usize>::new();
    for (row, input) in table.rows.into_iter().enumerate() {
        let mut active = HashMap::new();
        let mut column: usize = 0;
        rows.push(TableRow {
            height: Some(input.height),
            role: RowRole::Unspecified,
        });
        for cell in input.cells {
            let column_span = NonZeroUsize::new(cell.col_span).ok_or(Violation::TableGrid)?;
            let end = column
                .checked_add(column_span.get())
                .ok_or(Violation::TableGrid)?;
            if end > table.col_widths.len() {
                return Err(Violation::TableGrid);
            }
            if cell.vmerge == VMerge::Continue {
                let index = previous.remove(&column).ok_or(Violation::TableGrid)?;
                let anchor = &mut cells[index];
                if anchor.column_span != column_span || !cell.paragraphs.is_empty() {
                    return Err(Violation::TableGrid);
                }
                anchor.row_span = anchor.row_span.checked_add(1).ok_or(Violation::TableGrid)?;
                active.insert(column, index);
            } else {
                if cell.vmerge == VMerge::Restart {
                    active.insert(column, cells.len());
                }
                cells.push(Cell {
                    row,
                    column,
                    row_span: NonZeroUsize::MIN,
                    column_span,
                    shading: cell.shading.map(opaque),
                    vertical_align: cell.valign_center.then_some(VerticalAlign::Center),
                    contents: cell
                        .paragraphs
                        .into_iter()
                        .map(|p| located(Block::Paragraph(paragraph(doc, p)), source.clone()))
                        .collect(),
                });
            }
            column = end;
        }
        if column != table.col_widths.len()
            || previous
                .values()
                .any(|&i| cells[i].row_span == NonZeroUsize::MIN)
        {
            return Err(Violation::TableGrid);
        }
        previous = active;
    }
    if previous
        .values()
        .any(|&i| cells[i].row_span == NonZeroUsize::MIN)
    {
        return Err(Violation::TableGrid);
    }
    Ok(Table {
        bounds: source.bounds,
        column_widths: table.col_widths,
        rows,
        cells,
    })
}

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}
