use super::{
    asset, bold, check_cancel, clean_text, columns, fonts, heading_number, image_size, italic,
    margins, marker_skip, rgb, skip_text, table_grid, underline,
};
use crate::document_ir::{self as ir, Block, Inline, ListMarker};
use crate::extract::ExtractError;
use crate::writer::{emu, tw};
use docx_rs::{
    AbstractNumbering, AlignmentType, BreakType, Docx, Footer, Header, HeightRule, IndentLevel,
    Level, LevelJc, LevelText, LineSpacing, LineSpacingType, NumberFormat, Numbering, NumberingId,
    PageMargin, PageOrientationType, PageSize, Paragraph, Pic, Run, RunFonts, Section,
    SectionProperty, SectionType, Shading, ShdType, SpecialIndentType, Start, Style, StyleType,
    Table, TableCell, TableLayoutType, TableRow, VAlignType, VMergeType, VertAlignType, WidthType,
};
use std::io::{Seek, Write};
use std::sync::atomic::AtomicBool;

enum Item {
    Text(Box<Paragraph>),
    Grid(Box<Table>),
}

#[derive(Default)]
struct Numberings(Vec<(AbstractNumbering, Numbering)>);

impl Item {
    fn text(paragraph: Paragraph) -> Self {
        Self::Text(Box::new(paragraph))
    }
}

impl Numberings {
    fn add(&mut self, marker: ListMarker) -> usize {
        let id = self.0.len() + 1;
        let (start, format, label) = match marker {
            ListMarker::Ordered { start } => (start.get(), "decimal", "%1."),
            ListMarker::Unordered | ListMarker::Unknown => (1, "bullet", "•"),
        };
        let level = Level::new(
            0,
            Start::new(start),
            NumberFormat::new(format),
            LevelText::new(label),
            LevelJc::new("left"),
        )
        .indent(Some(360), Some(SpecialIndentType::Hanging(180)), None, None);
        self.0.push((
            AbstractNumbering::new(id).add_level(level),
            Numbering::new(id, id),
        ));
        id
    }
}

pub(crate) fn write<W: Write + Seek>(
    pages: &[ir::Document],
    out: W,
    cancel: &AtomicBool,
) -> Result<(), ExtractError> {
    let mut docx = styled_document();
    if let [document] = pages
        && let [section] = document.sections.as_slice()
        && let Some(plan) = columns(section)
    {
        return write_columns(docx, document, section, plan, out, cancel);
    }
    let mut numbering = Numberings::default();
    let mut sections = pages
        .iter()
        .flat_map(|doc| doc.sections.iter().map(move |section| (doc, section)))
        .peekable();
    while let Some((doc, section)) = sections.next() {
        check_cancel(cancel)?;
        let page = page_spec(section).map_err(ExtractError::Other)?;
        let width_pt = (section.paper.width - page.margins.left - page.margins.right).max(24.);
        let items = render_blocks(doc, &section.blocks, width_pt, &mut numbering)
            .map_err(ExtractError::Other)?;
        let header =
            margin_paragraphs(doc, &section.header, width_pt).map_err(ExtractError::Other)?;
        let footer =
            margin_paragraphs(doc, &section.footer, width_pt).map_err(ExtractError::Other)?;
        if sections.peek().is_some() {
            let mut part = Section::new()
                .page_size(
                    PageSize::new()
                        .size(page.width, page.height)
                        .orient(page.orientation),
                )
                .page_margin(page.margin);
            if let Some(header) = header {
                part = part.header(
                    header
                        .into_iter()
                        .fold(Header::new(), Header::add_paragraph),
                );
            }
            if let Some(footer) = footer {
                part = part.footer(
                    footer
                        .into_iter()
                        .fold(Footer::new(), Footer::add_paragraph),
                );
            }
            if items.is_empty() {
                part = part.add_paragraph(Paragraph::new());
            }
            for item in items {
                part = match item {
                    Item::Text(p) => part.add_paragraph(*p),
                    Item::Grid(t) => part.add_table(*t),
                };
            }
            docx = docx.add_section(part);
        } else {
            docx = docx
                .page_size(page.width, page.height)
                .page_orient(page.orientation)
                .page_margin(page.margin);
            if let Some(header) = header {
                docx = docx.header(
                    header
                        .into_iter()
                        .fold(Header::new(), Header::add_paragraph),
                );
            }
            if let Some(footer) = footer {
                docx = docx.footer(
                    footer
                        .into_iter()
                        .fold(Footer::new(), Footer::add_paragraph),
                );
            }
            if items.is_empty() {
                docx = docx.add_paragraph(Paragraph::new());
            }
            for item in items {
                docx = match item {
                    Item::Text(p) => docx.add_paragraph(*p),
                    Item::Grid(t) => docx.add_table(*t),
                };
            }
        }
    }
    for (abstract_num, num) in numbering.0 {
        docx = docx.add_abstract_numbering(abstract_num).add_numbering(num);
    }
    docx.build()
        .pack(out)
        .map_err(|e| ExtractError::Other(format!("寫入 DOCX 失敗：{e}")))
}

fn styled_document() -> Docx {
    let mut docx = Docx::new()
        .default_size(22)
        .default_line_spacing(LineSpacing::new().before(0).after(0))
        .default_fonts(
            RunFonts::new()
                .ascii(crate::fonts::DEFAULT_LATIN)
                .east_asia(crate::fonts::DEFAULT_EAST_ASIA),
        );
    for level in 1..=6 {
        docx = docx.add_style(
            Style::new(format!("Heading{level}"), StyleType::Paragraph)
                .name(format!("heading {level}"))
                .based_on("Normal")
                .outline_lvl(level - 1),
        );
    }
    docx.add_style(
        Style::new("Caption", StyleType::Paragraph)
            .name("Caption")
            .based_on("Normal"),
    )
}

fn write_columns<W: Write + Seek>(
    mut docx: Docx,
    doc: &ir::Document,
    section: &ir::Section,
    plan: super::ColumnPlan,
    out: W,
    cancel: &AtomicBool,
) -> Result<(), ExtractError> {
    check_cancel(cancel)?;
    let page = page_spec(section).map_err(ExtractError::Other)?;
    let width = section.paper.width - page.margins.left - page.margins.right;
    let mut numbering = Numberings::default();
    docx = docx
        .page_size(page.width, page.height)
        .page_orient(page.orientation)
        .page_margin(page.margin.clone());
    for item in render_blocks(
        doc,
        &section.blocks[..plan.title_end],
        width,
        &mut numbering,
    )
    .map_err(ExtractError::Other)?
    {
        let Item::Text(p) = item else {
            return Err(ExtractError::Other("雙欄頁首包含未知物件".into()));
        };
        docx = docx.add_paragraph(*p);
    }
    let heading_end = SectionProperty::new()
        .page_size(
            PageSize::new()
                .size(page.width, page.height)
                .orient(page.orientation),
        )
        .page_margin(page.margin);
    docx = docx.add_paragraph(Paragraph::new().size(2).section_property(heading_end));
    docx.document.section_property.section_type = Some(SectionType::Continuous);
    docx.document.section_property.columns = 2;
    docx.document.section_property.space =
        usize::try_from(tw(plan.gap).map_err(ExtractError::Other)?)
            .map_err(|e| ExtractError::Other(e.to_string()))?;
    for (index, block) in section.blocks[plan.title_end..].iter().enumerate() {
        if index + plan.title_end == plan.right_start {
            docx = docx.add_paragraph(
                Paragraph::new()
                    .size(2)
                    .add_run(Run::new().add_break(BreakType::Column)),
            );
        }
        let Block::Paragraph(p) = &block.block else {
            return Err(ExtractError::Other("雙欄正文包含未知物件".into()));
        };
        docx = docx.add_paragraph(
            paragraph_run(doc, p, (width - plan.gap) / 2., 0).map_err(ExtractError::Other)?,
        );
    }
    docx.build()
        .pack(out)
        .map_err(|e| ExtractError::Other(format!("寫入雙欄 DOCX 失敗：{e}")))
}

struct PageSpec {
    width: u32,
    height: u32,
    orientation: PageOrientationType,
    margins: ir::Margins,
    margin: PageMargin,
}

fn page_spec(section: &ir::Section) -> Result<PageSpec, String> {
    let width = u32::try_from(tw(section.paper.width)?).map_err(|e| e.to_string())?;
    let height = u32::try_from(tw(section.paper.height)?).map_err(|e| e.to_string())?;
    let orientation = if width > height {
        PageOrientationType::Landscape
    } else {
        PageOrientationType::Portrait
    };
    let margins = margins(section);
    let margin = PageMargin::new()
        .top(tw(margins.top)?)
        .bottom(tw(margins.bottom)?)
        .left(tw(margins.left)?)
        .right(tw(margins.right)?)
        .header(tw(margins.top / 2.)?)
        .footer(tw(margins.bottom / 2.)?);
    Ok(PageSpec {
        width,
        height,
        orientation,
        margins,
        margin,
    })
}

fn margin_paragraphs(
    doc: &ir::Document,
    blocks: &[ir::LocatedBlock],
    width: f32,
) -> Result<Option<Vec<Paragraph>>, String> {
    if blocks.is_empty() {
        return Ok(None);
    }
    blocks
        .iter()
        .map(|block| match &block.block {
            Block::Paragraph(paragraph) | Block::Heading { paragraph, .. } => {
                paragraph_run(doc, paragraph, width, 0)
            }
            _ => Err("無法在頁首頁尾寫入該區塊".into()),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn render_blocks(
    doc: &ir::Document,
    blocks: &[ir::LocatedBlock],
    width: f32,
    nums: &mut Numberings,
) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for block in blocks {
        match &block.block {
            Block::Paragraph(p) => items.push(Item::text(paragraph_run(doc, p, width, 0)?)),
            Block::Heading { level, paragraph } => {
                items.push(Item::text(
                    paragraph_run(doc, paragraph, width, 0)?
                        .style(&format!("Heading{}", heading_number(*level))),
                ));
            }
            Block::PageBreak => items.push(Item::text(
                Paragraph::new().add_run(Run::new().add_break(BreakType::Page)),
            )),
            Block::List(list) => {
                let native = list.items.iter().all(|item| {
                    item.depth == 0
                        && item
                            .marker_text
                            .as_ref()
                            .zip(item.paragraphs.first())
                            .is_some_and(|(m, p)| marker_skip(p, m) > 0)
                });
                let id = native.then(|| nums.add(list.marker));
                for item in &list.items {
                    for (i, p) in item.paragraphs.iter().enumerate() {
                        let skip = item
                            .marker_text
                            .as_deref()
                            .map_or(0, |marker| marker_skip(p, marker));
                        let mut paragraph = paragraph_run(
                            doc,
                            p,
                            width,
                            if i == 0 && id.is_some() { skip } else { 0 },
                        )?;
                        if let Some(id) = id.filter(|_| i == 0) {
                            paragraph =
                                paragraph.numbering(NumberingId::new(id), IndentLevel::new(0));
                        }
                        items.push(Item::text(paragraph));
                    }
                }
            }
            Block::Table(t) => items.push(Item::Grid(Box::new(render_table(doc, t, width, nums)?))),
            Block::Image(figure) => {
                let image = Paragraph::new().add_run(image_run(doc, &figure.placement, width)?);
                items.push(Item::text(if figure.caption.is_some() {
                    image.keep_next(true)
                } else {
                    image
                }));
                if let Some(p) = &figure.caption {
                    items.push(Item::text(
                        paragraph_run(doc, p, width, 0)?.style("Caption"),
                    ));
                }
            }
            Block::Unknown(u) => {
                if let Some(p) = &u.text {
                    items.push(Item::text(paragraph_run(doc, p, width, 0)?));
                }
            }
        }
    }
    Ok(items)
}

fn paragraph_run(
    doc: &ir::Document,
    source: &ir::Paragraph,
    width: f32,
    mut skip: usize,
) -> Result<Paragraph, String> {
    let mut p = Paragraph::new();
    if let Some(style) = source.style.and_then(|id| doc.paragraph_styles.get(id.0)) {
        p = p.align(match style.align {
            Some(ir::Align::Right) => AlignmentType::Right,
            Some(ir::Align::Center) => AlignmentType::Center,
            Some(ir::Align::Justify) => AlignmentType::Both,
            _ => AlignmentType::Left,
        });
        let first = style
            .indent_first
            .map(tw)
            .transpose()?
            .and_then(|v| match v.cmp(&0) {
                std::cmp::Ordering::Greater => Some(SpecialIndentType::FirstLine(v)),
                std::cmp::Ordering::Less => Some(SpecialIndentType::Hanging(v.saturating_abs())),
                std::cmp::Ordering::Equal => None,
            });
        p = p.indent(style.indent_left.map(tw).transpose()?, first, None, None);
        let mut spacing = LineSpacing::new()
            .before(
                u32::try_from(tw(style.space_before.unwrap_or_default())?.max(0))
                    .map_err(|e| e.to_string())?,
            )
            .after(0);
        if let Some(height) = style.line_height {
            spacing = spacing
                .line(tw(height)?)
                .line_rule(LineSpacingType::AtLeast);
        }
        p = p.line_spacing(spacing);
    }
    for (index, line) in source.lines.iter().enumerate() {
        if index != 0 {
            p = p.add_run(Run::new().add_break(BreakType::TextWrapping));
        }
        for inline in &line.inlines {
            let run = match inline {
                Inline::Text(text) => {
                    let text_value = clean_text(skip_text(&text.text, &mut skip));
                    if text_value.is_empty() {
                        continue;
                    }
                    styled_run(doc, text, &text_value)
                }
                Inline::InferredSpace if skip > 0 => {
                    skip -= 1;
                    continue;
                }
                Inline::InferredSpace => Run::new().add_text(" "),
                Inline::Tab => Run::new().add_tab(),
                Inline::LineBreak => Run::new().add_break(BreakType::TextWrapping),
                Inline::Image(place) => image_run(doc, place, width)?,
            };
            p = p.add_run(run);
        }
    }
    Ok(p)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "字級已限定為正整數半點且不超過 3276"
)]
fn styled_run(doc: &ir::Document, source: &ir::TextRun, text: &str) -> Run {
    let (latin, east) = fonts(doc, source);
    let mut run = Run::new().add_text(text).fonts(
        RunFonts::new()
            .ascii(&latin)
            .hi_ansi(&latin)
            .east_asia(&east),
    );
    if let Some(style) = source.style.and_then(|id| doc.text_styles.get(id.0)) {
        if let Some(size) = style.size {
            run = run.size((size * 2.).round().clamp(2., 3276.) as usize);
        }
        if bold(style.weight) {
            run = run.bold();
        }
        if italic(style.slant) {
            run = run.italic();
        }
        if underline(style.decoration) {
            run = run.underline("single");
        }
        if let Some(color) = style.color {
            run = run.color(rgb(color));
        }
    }
    if let Some(position) = source.script_position {
        run.run_property = run.run_property.vert_align(match position {
            ir::ScriptPosition::Superscript => VertAlignType::SuperScript,
            ir::ScriptPosition::Subscript => VertAlignType::SubScript,
        });
    }
    run
}

fn image_run(doc: &ir::Document, image: &ir::ImagePlacement, width: f32) -> Result<Run, String> {
    let asset = asset(doc, image)?;
    let (w, h) = image_size(image, asset, width);
    // docx-rs 擁有封裝資料。此處傳入編碼後的 PNG，避免再次解碼。
    let pic = Pic::new_with_dimensions(asset.bytes.clone(), asset.width_px, asset.height_px)
        .size(emu(w)?, emu(h)?);
    Ok(Run::new().add_image(pic))
}

fn render_table(
    doc: &ir::Document,
    table: &ir::Table,
    width: f32,
    nums: &mut Numberings,
) -> Result<Table, String> {
    let grid = table_grid(table)?;
    let scale = (width / table.column_widths.iter().sum::<f32>()).min(1.);
    let widths = table
        .column_widths
        .iter()
        .map(|w| usize::try_from(tw(w * scale)?.max(1)).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut rows = Vec::with_capacity(table.rows.len());
    for (row, slots) in grid.chunks(widths.len()).enumerate() {
        let mut cells = Vec::new();
        for (column, cell) in slots
            .iter()
            .enumerate()
            .filter(|(c, cell)| *c == cell.column)
        {
            let end = column + cell.column_span.get();
            let cell_width: f32 = table.column_widths[column..end].iter().sum::<f32>() * scale;
            let mut out = TableCell::new().width(widths[column..end].iter().sum(), WidthType::Dxa);
            if cell.column_span.get() > 1 {
                out = out.grid_span(cell.column_span.get());
            }
            if cell.row_span.get() > 1 {
                out = out.vertical_merge(if row == cell.row {
                    VMergeType::Restart
                } else {
                    VMergeType::Continue
                });
            }
            if let Some(fill) = cell.shading {
                out = out.shading(
                    Shading::new()
                        .shd_type(ShdType::Clear)
                        .color("auto")
                        .fill(rgb(fill)),
                );
            }
            if cell.vertical_align == Some(ir::VerticalAlign::Center) {
                out = out.vertical_align(VAlignType::Center);
            }
            let items = if row == cell.row {
                render_blocks(doc, &cell.contents, cell_width, nums)?
            } else {
                Vec::new()
            };
            if items.is_empty() {
                out = out.add_paragraph(Paragraph::new());
            }
            for item in items {
                out = match item {
                    Item::Text(p) => out.add_paragraph(*p),
                    Item::Grid(table) => out.add_table(*table),
                };
            }
            cells.push(out);
        }
        let mut r = TableRow::new(cells).height_rule(HeightRule::AtLeast);
        if let Some(height) = table.rows[row].height {
            r = r.row_height(height * 20.);
        }
        rows.push(r);
    }
    Ok(Table::new(rows)
        .set_grid(widths.clone())
        .layout(TableLayoutType::Fixed)
        .width(widths.iter().sum(), WidthType::Dxa))
}
