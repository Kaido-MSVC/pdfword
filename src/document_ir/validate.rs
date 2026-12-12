use super::{
    Asset, Block, BlockId, Bounds, ContinuationKind, Diagnostic, Document, Fallback, ImageAnchor,
    ImagePlacement, Inline, LocatedBlock, Paragraph, Point, Section, Size, SourceRef, SourceSpan,
    Table, TextRun, Unknown,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Violation {
    MissingPages,
    MissingSections,
    Geometry,
    StyleReference,
    AssetReference,
    AssetData,
    SourceReference,
    ListStructure,
    TableGrid,
    TableOverlap,
    Fallback,
    Continuation,
    Nesting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidDocument {
    pub violation: Violation,
    pub block: Option<BlockId>,
}

impl fmt::Display for InvalidDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "文件中介模型驗證失敗（{:?}）", self.violation)?;
        if let Some(id) = self.block {
            write!(f, "，區段 {}、區塊 {}", id.section, id.block)?;
        }
        Ok(())
    }
}

impl std::error::Error for InvalidDocument {}

type Check = Result<(), Violation>;

impl Document {
    /// 驗證引用、幾何、跨度與閱讀順序。寫出端仍須執行自身長度換算及編碼限制。
    ///
    /// # Errors
    /// 遇到第一個結構或資料違規時回傳錯誤，正文錯誤附頂層區塊位置。
    pub fn validate(&self) -> Result<(), InvalidDocument> {
        self.validate_shared().map_err(document_error)?;
        for (section_index, section) in self.sections.iter().enumerate() {
            self.validate_section(section).map_err(document_error)?;
            for (block_index, block) in section.blocks.iter().enumerate() {
                self.validate_block(block, 0)
                    .map_err(|violation| InvalidDocument {
                        violation,
                        block: Some(BlockId {
                            section: section_index,
                            block: block_index,
                        }),
                    })?;
            }
        }
        self.validate_continuations().map_err(document_error)
    }

    fn validate_shared(&self) -> Check {
        require(!self.pages.is_empty(), Violation::MissingPages)?;
        require(!self.sections.is_empty(), Violation::MissingSections)?;
        require(
            self.pages.iter().all(|page| valid_size(page.size)),
            Violation::Geometry,
        )?;
        require(
            self.pages
                .windows(2)
                .all(|pair| pair[0].source_index < pair[1].source_index),
            Violation::SourceReference,
        )?;
        for style in &self.text_styles {
            require(
                style.font.is_none_or(|id| id.0 < self.fonts.len()),
                Violation::StyleReference,
            )?;
            require(
                style.size.is_none_or(positive)
                    && style.weight.is_none_or(|w| (1..=1000).contains(&w)),
                Violation::Geometry,
            )?;
        }
        for style in &self.paragraph_styles {
            require(
                [style.indent_left, style.indent_first]
                    .into_iter()
                    .flatten()
                    .all(f32::is_finite)
                    && [style.space_before, style.space_after]
                        .into_iter()
                        .flatten()
                        .all(nonnegative)
                    && [style.line_height, style.default_text_size]
                        .into_iter()
                        .flatten()
                        .all(positive),
                Violation::Geometry,
            )?;
        }
        for asset in &self.assets {
            require(valid_asset(asset), Violation::AssetData)?;
            self.validate_source(asset.source.as_ref())?;
        }
        for Diagnostic {
            source, fallback, ..
        } in &self.diagnostics
        {
            self.validate_source(source.as_ref())?;
            if let Some(fallback) = fallback {
                self.validate_fallback(*fallback)?;
            }
        }
        Ok(())
    }

    fn validate_section(&self, section: &Section) -> Check {
        require(valid_size(section.paper), Violation::Geometry)?;
        let mut available = section.paper.width;
        if let Some(m) = section.margins {
            require(
                [m.top, m.right, m.bottom, m.left]
                    .into_iter()
                    .all(nonnegative)
                    && m.top + m.bottom < section.paper.height
                    && m.left + m.right < available,
                Violation::Geometry,
            )?;
            available -= m.left + m.right;
        }
        if let Some(columns) = section.columns {
            let count = u16::try_from(columns.count.get()).map_err(|_| Violation::Geometry)?;
            require(
                nonnegative(columns.gap) && columns.gap * f32::from(count - 1) < available,
                Violation::Geometry,
            )?;
        }
        for block in section.header.iter().chain(&section.footer) {
            self.validate_block(block, 0)?;
        }
        Ok(())
    }

    fn validate_source(&self, source: Option<&SourceRef>) -> Check {
        let Some(source) = source else { return Ok(()) };
        let page = self
            .pages
            .get(source.page)
            .ok_or(Violation::SourceReference)?;
        require(source.bounds.is_none_or(valid_bounds), Violation::Geometry)?;
        let (range, count) = match &source.span {
            SourceSpan::Page => return Ok(()),
            SourceSpan::Glyphs(range) => (range, page.glyph_count),
            SourceSpan::Objects(range) => (range, page.object_count),
        };
        require(
            range.start < range.end && count.is_some_and(|count| range.end <= count),
            Violation::SourceReference,
        )
    }

    fn validate_block(&self, located: &LocatedBlock, depth: u8) -> Check {
        require(depth <= 32, Violation::Nesting)?;
        for source in &located.sources {
            self.validate_source(Some(source))?;
        }
        match &located.block {
            Block::Paragraph(p) | Block::Heading { paragraph: p, .. } => self.validate_paragraph(p),
            Block::PageBreak => Ok(()),
            Block::List(list) => {
                let mut max_depth = 0;
                require(!list.items.is_empty(), Violation::ListStructure)?;
                for item in &list.items {
                    require(
                        item.depth <= max_depth && !item.paragraphs.is_empty(),
                        Violation::ListStructure,
                    )?;
                    max_depth = item.depth.saturating_add(1);
                    for paragraph in &item.paragraphs {
                        self.validate_paragraph(paragraph)?;
                    }
                }
                Ok(())
            }
            Block::Table(table) => {
                validate_grid(table)?;
                for cell in &table.cells {
                    for child in &cell.contents {
                        self.validate_block(child, depth + 1)?;
                    }
                }
                Ok(())
            }
            Block::Image(figure) => {
                self.validate_image(&figure.placement)?;
                if let Some(caption) = &figure.caption {
                    self.validate_paragraph(caption)?;
                }
                Ok(())
            }
            Block::Unknown(Unknown { fallback, text, .. }) => {
                self.validate_fallback(*fallback)?;
                require(
                    matches!(fallback, Fallback::PlainText) == text.is_some(),
                    Violation::Fallback,
                )?;
                if let Some(text) = text {
                    self.validate_paragraph(text)?;
                }
                Ok(())
            }
        }
    }

    fn validate_paragraph(&self, paragraph: &Paragraph) -> Check {
        require(
            paragraph
                .style
                .is_none_or(|id| id.0 < self.paragraph_styles.len()),
            Violation::StyleReference,
        )?;
        for line in &paragraph.lines {
            require(
                line.bounds.is_none_or(valid_bounds)
                    && line
                        .baseline
                        .is_none_or(|[a, b]| valid_point(a) && valid_point(b) && a != b),
                Violation::Geometry,
            )?;
            for inline in &line.inlines {
                match inline {
                    Inline::Text(run) => self.validate_run(run)?,
                    Inline::Image(image) => {
                        require(image.anchor == ImageAnchor::Inline, Violation::Geometry)?;
                        self.validate_image(image)?;
                    }
                    Inline::InferredSpace | Inline::Tab | Inline::LineBreak => {}
                }
            }
        }
        Ok(())
    }

    fn validate_run(&self, run: &TextRun) -> Check {
        require(
            run.style.is_none_or(|id| id.0 < self.text_styles.len()),
            Violation::StyleReference,
        )?;
        self.validate_source(run.source.as_ref())?;
        match run.source.as_ref().map(|source| &source.span) {
            Some(SourceSpan::Glyphs(range)) => {
                require(range.len() == run.glyphs.len(), Violation::SourceReference)?;
            }
            _ => return require(run.glyphs.is_empty(), Violation::SourceReference),
        }
        let mut end = 0;
        for glyph in &run.glyphs {
            require(
                glyph.bytes.start == end
                    && glyph.bytes.end > end
                    && run.text.is_char_boundary(glyph.bytes.end),
                Violation::SourceReference,
            )?;
            require(
                glyph.origin.is_none_or(valid_point) && glyph.bounds.is_none_or(valid_bounds),
                Violation::Geometry,
            )?;
            end = glyph.bytes.end;
        }
        require(end == run.text.len(), Violation::SourceReference)
    }

    fn validate_fallback(&self, fallback: Fallback) -> Check {
        if let Fallback::Raster(id) = fallback {
            require(id.0 < self.assets.len(), Violation::AssetReference)?;
        }
        Ok(())
    }

    fn validate_image(&self, image: &ImagePlacement) -> Check {
        require(image.asset.0 < self.assets.len(), Violation::AssetReference)?;
        if let ImageAnchor::Page(index) = image.anchor {
            require(index < self.pages.len(), Violation::SourceReference)?;
            require(
                image.bounds.is_some() || image.corners.is_some(),
                Violation::Geometry,
            )?;
        }
        require(
            image
                .opacity
                .is_none_or(|value| (0.0..=1.0).contains(&value))
                && image
                    .bounds
                    .is_none_or(|b| valid_bounds(b) && b.max.x > b.min.x && b.max.y > b.min.y)
                && image.corners.is_none_or(valid_corners)
                && match image.clip {
                    super::PlacementClip::Rectangle(b) => {
                        valid_bounds(b) && b.max.x > b.min.x && b.max.y > b.min.y
                    }
                    _ => true,
                },
            Violation::Geometry,
        )
    }

    fn validate_continuations(&self) -> Check {
        let mut incoming = HashSet::new();
        let mut outgoing = HashSet::new();
        for link in &self.continuations {
            let block = |id: BlockId| self.sections.get(id.section)?.blocks.get(id.block);
            let from = block(link.from).ok_or(Violation::Continuation)?;
            let to = block(link.to).ok_or(Violation::Continuation)?;
            let same_kind = match link.kind {
                ContinuationKind::Paragraph => matches!(
                    (&from.block, &to.block),
                    (Block::Paragraph(_), Block::Paragraph(_))
                ),
                ContinuationKind::Table => {
                    matches!((&from.block, &to.block), (Block::Table(_), Block::Table(_)))
                }
            };
            let last_page = from
                .sources
                .iter()
                .map(|r| self.pages[r.page].source_index)
                .max();
            let first_page = to
                .sources
                .iter()
                .map(|r| self.pages[r.page].source_index)
                .min();
            require(
                same_kind
                    && link.from < link.to
                    && last_page
                        .and_then(|page| page.checked_add(1))
                        .is_some_and(|page| Some(page) == first_page)
                    && incoming.insert(link.to)
                    && outgoing.insert(link.from),
                Violation::Continuation,
            )?;
        }
        Ok(())
    }
}

fn document_error(violation: Violation) -> InvalidDocument {
    InvalidDocument {
        violation,
        block: None,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "內部驗證以布林運算式檢查單一契約"
)]
fn require(condition: bool, violation: Violation) -> Check {
    if condition { Ok(()) } else { Err(violation) }
}

fn nonnegative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn valid_size(size: Size) -> bool {
    positive(size.width) && positive(size.height)
}

fn valid_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn valid_bounds(b: Bounds) -> bool {
    valid_point(b.min)
        && valid_point(b.max)
        && nonnegative(b.max.x - b.min.x)
        && nonnegative(b.max.y - b.min.y)
}

pub(crate) fn valid_corners([origin, right, down]: [Point; 3]) -> bool {
    let cross =
        (right.x - origin.x) * (down.y - origin.y) - (right.y - origin.y) * (down.x - origin.x);
    [origin, right, down].into_iter().all(valid_point) && cross.is_finite() && cross != 0.0
}

fn valid_asset(asset: &Asset) -> bool {
    let dimensions_match = |offset, value: u32| {
        asset.bytes.get(offset..offset + 4) == Some(value.to_be_bytes().as_slice())
    };
    let valid_payload = match asset.mime {
        super::AssetMime::Png => {
            asset.bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")
                && dimensions_match(16, asset.width_px)
                && dimensions_match(20, asset.height_px)
                && asset.bytes.len() >= 45
                && asset.bytes.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82")
        }
    };
    asset.width_px > 0
        && asset.height_px > 0
        && valid_payload
        && asset.source_size.is_none_or(|(w, h)| w > 0 && h > 0)
}

fn validate_grid(table: &Table) -> Check {
    let rows = table.rows.len();
    let columns = table.column_widths.len();
    require(
        table.bounds.is_none_or(valid_bounds)
            && table.rows.iter().all(|row| row.height.is_none_or(positive))
            && table.column_widths.iter().copied().all(positive),
        Violation::Geometry,
    )?;
    let area = rows
        .checked_mul(columns)
        .filter(|area| *area > 0)
        .ok_or(Violation::TableGrid)?;
    let mut sorted: Vec<_> = table.cells.iter().collect();
    sorted.sort_unstable_by_key(|cell| (cell.row, cell.column));
    // 掃描錨點，依結束列移除過期儲存格。配置量取決於錨點數。
    let mut active = BTreeMap::new();
    let mut endings = BinaryHeap::new();
    let mut covered: usize = 0;
    for cell in sorted {
        let end_row = cell
            .row
            .checked_add(cell.row_span.get())
            .ok_or(Violation::TableGrid)?;
        let end_col = cell
            .column
            .checked_add(cell.column_span.get())
            .ok_or(Violation::TableGrid)?;
        require(end_row <= rows && end_col <= columns, Violation::TableGrid)?;
        while let Some(&Reverse((end, start_col))) = endings.peek() {
            if end > cell.row {
                break;
            }
            endings.pop();
            active.remove(&start_col);
        }
        require(
            active
                .range(..end_col)
                .next_back()
                .is_none_or(|(_, &end)| end <= cell.column),
            Violation::TableOverlap,
        )?;
        active.insert(cell.column, end_col);
        endings.push(Reverse((end_row, cell.column)));
        covered = covered
            .checked_add(cell.row_span.get() * cell.column_span.get())
            .ok_or(Violation::TableGrid)?;
    }
    require(covered == area, Violation::TableGrid)
}
