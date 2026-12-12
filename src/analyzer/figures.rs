use super::{grid, lines};
use crate::document_ir::{
    Block, Confidence, Diagnostic, Fallback, Inline, LocatedBlock, PlacementClip, Reason, Severity,
    SourceSpan, Stage, Table,
};
use crate::model::Rect;

const MAX_ASSOCIATED_IMAGES: usize = 64;
const EDGE_TOLERANCE: f32 = 0.3;

pub(super) struct Images<'a> {
    objects: &'a [LocatedBlock],
    pub free: Vec<(usize, Rect)>,
    pub consumed: Vec<usize>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'a> Images<'a> {
    pub(super) fn new(objects: &'a [LocatedBlock]) -> Self {
        let mut result = Self {
            objects,
            free: objects
                .iter()
                .enumerate()
                .filter_map(|(index, block)| image_rect(block).map(|bounds| (index, bounds)))
                .take(MAX_ASSOCIATED_IMAGES + 1)
                .collect(),
            consumed: Vec::new(),
            diagnostics: Vec::new(),
        };
        if result.free.len() > MAX_ASSOCIATED_IMAGES {
            result.warn(result.free[0].0, "圖片數量超出單頁關聯預算，保留來源順序");
            result.free.clear();
            return result;
        }
        let candidates = std::mem::take(&mut result.free);
        for &(index, bounds) in &candidates {
            if candidates
                .iter()
                .any(|&(other, area)| other != index && overlaps(bounds, area))
            {
                result.warn(index, "圖片與其他圖片交疊，保留來源順序");
            } else if let Some(bounds) = visible_rect(&objects[index]) {
                result.free.push((index, bounds));
            }
        }
        result
    }

    pub(super) fn place_inline(&mut self, rows: &mut [Vec<lines::Line>]) {
        self.free.retain(|&(index, area)| {
            let block = &self.objects[index];
            let (Block::Image(figure), Some(source)) = (&block.block, block.sources.first()) else {
                return true;
            };
            let mut matches = rows.iter_mut().filter(|row| {
                row.iter().any(|line| {
                    inline_height(line, area)
                        && (line.right + line.size >= area.x0 && line.left - line.size <= area.x1)
                })
            });
            let Some(row) = matches.next() else {
                return true;
            };
            if matches.next().is_some() {
                return true;
            }
            let used = match row.as_mut_slice() {
                [line] => lines::insert_inline(line, figure.placement, source.clone(), area),
                [left, right] if bridges_gap(left, right, area) => {
                    let Some(right) = row.pop() else { return true };
                    lines::join_inline(&mut row[0], right, figure.placement, source.clone());
                    true
                }
                _ => false,
            };
            if used {
                self.consumed.push(index);
            }
            !used
        });
    }

    pub(super) fn place_in_cells(&mut self, tables: &mut [LocatedBlock]) {
        let mut free = std::mem::take(&mut self.free);
        free.retain(|&(index, area)| {
            let mut matched = tables.iter_mut().filter(|block| {
                matches!(&block.block, Block::Table(table) if table.bounds.is_some_and(|b| overlaps(grid::rect(b), area)))
            });
            let Some(block) = matched.next() else { return true };
            if matched.next().is_some() {
                self.warn(index, "圖片跨越多個候選表格，保留來源位置");
                return false;
            }
            let Block::Table(table) = &mut block.block else { return true };
            let Some(cell) = cell_index(table, area) else {
                self.warn(index, "圖片跨越格緣或與格內文字交疊，保留來源位置");
                return false;
            };
            let source = &self.objects[index];
            let Block::Image(figure) = &source.block else { return true };
            let contents = &mut table.cells[cell].contents;
            let position = contents.iter().position(|child| {
                match &child.block {
                    Block::Image(image) => image.placement.bounds.is_some_and(|b| b.min.y > area.y0),
                    Block::Paragraph(paragraph) => paragraph.lines.first()
                        .and_then(|line| line.bounds)
                        .is_some_and(|bounds| bounds.min.y > area.y0),
                    _ => false,
                }
            }).unwrap_or(contents.len());
            let sources = source.sources.clone();
            block.sources.extend(sources.iter().cloned());
            contents.insert(position, LocatedBlock {
                block: Block::Image(crate::document_ir::Figure { placement: figure.placement, caption: None }),
                sources,
                confidence: Confidence::Medium,
            });
            self.consumed.push(index);
            false
        });
        self.free = free;
    }

    pub(super) fn check_text_overlap(&mut self, rows: &[Vec<lines::Line>]) {
        let mut free = std::mem::take(&mut self.free);
        free.retain(|&(index, area)| {
            let clear = !rows.iter().flatten().any(|line| {
                line.ir
                    .bounds
                    .is_some_and(|bounds| overlaps(grid::rect(bounds), area))
            });
            if !clear {
                self.warn(index, "圖片與文字區域交疊，保留來源位置");
            }
            clear
        });
        self.free = free;
    }

    fn warn(&mut self, index: usize, detail: &str) {
        self.diagnostics.push(Diagnostic {
            source: self.objects[index].sources.first().cloned(),
            stage: Stage::Analysis,
            severity: Severity::Warning,
            reason: Reason::ImageAssociationUncertain,
            fallback: Some(Fallback::SourceOnly),
            detail: Some(detail.into()),
        });
    }
}

fn inline_height(line: &lines::Line, area: Rect) -> bool {
    let em = line.size;
    area.height() <= 1.35 * em
        && area.width() <= 3.3 * em
        && (area.y1 - line.y).abs() <= 0.28 * em
        && area.y0 < line.y - 0.15 * em
}

fn bridges_gap(left: &lines::Line, right: &lines::Line, area: Rect) -> bool {
    let em = left.size.min(right.size);
    (-EDGE_TOLERANCE..=0.6 * em).contains(&(area.x0 - left.right))
        && (-EDGE_TOLERANCE..=0.6 * em).contains(&(right.left - area.x1))
        && inline_height(left, area)
        && inline_height(right, area)
}

fn cell_index(table: &Table, image: Rect) -> Option<usize> {
    let origin = table.bounds?.min;
    let x = edges(origin.x, table.column_widths.iter().copied().map(Some))?;
    let y = edges(origin.y, table.rows.iter().map(|row| row.height))?;
    let cell = table.cells.iter().position(|cell| {
        image.x0 >= x[cell.column] + EDGE_TOLERANCE
            && image.x1 <= x[cell.column + cell.column_span.get()] - EDGE_TOLERANCE
            && image.y0 >= y[cell.row] + EDGE_TOLERANCE
            && image.y1 <= y[cell.row + cell.row_span.get()] - EDGE_TOLERANCE
    })?;
    let overlaps_text = table.cells[cell].contents.iter().any(|child| {
        matches!(&child.block, Block::Paragraph(p) if p.lines.iter().any(|line| {
            line.bounds.is_some_and(|b| overlaps(grid::rect(b), image))
        }))
    });
    (!overlaps_text).then_some(cell)
}

fn edges(start: f32, sizes: impl Iterator<Item = Option<f32>>) -> Option<Vec<f32>> {
    let mut coords = vec![start];
    let mut last = start;
    for size in sizes {
        last += size?;
        coords.push(last);
    }
    Some(coords)
}

fn image_rect(block: &LocatedBlock) -> Option<Rect> {
    if let Block::Image(figure) = &block.block
        && figure.placement.clip != PlacementClip::OutsidePage
    {
        visible_rect(block).or_else(|| figure.placement.bounds.map(grid::rect))
    } else {
        None
    }
}

fn visible_rect(block: &LocatedBlock) -> Option<Rect> {
    let Block::Image(figure) = &block.block else {
        return None;
    };
    let bounds = match figure.placement.clip {
        PlacementClip::OutsidePage | PlacementClip::Unsupported => return None,
        PlacementClip::Rectangle(bounds) => bounds,
        PlacementClip::Unknown | PlacementClip::Uncropped => figure.placement.bounds?,
    };
    Some(grid::rect(bounds))
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x1.min(b.x1) - a.x0.max(b.x0) > EDGE_TOLERANCE
        && a.y1.min(b.y1) - a.y0.max(b.y0) > EDGE_TOLERANCE
}

pub(super) fn attach_captions(blocks: &mut Vec<LocatedBlock>) {
    let mut output: Vec<LocatedBlock> = Vec::with_capacity(blocks.len());
    for block in blocks.drain(..) {
        if let Some(previous) = output.last_mut()
            && previous.confidence == Confidence::Medium
            && let Block::Image(figure) = &mut previous.block
            && let Some(bounds) = figure.placement.bounds
            && caption(&block.block, grid::rect(bounds)).is_some()
        {
            let Block::Paragraph(paragraph) = block.block else {
                unreachable!("圖說候選為段落")
            };
            previous.sources.extend(block.sources);
            figure.caption = Some(paragraph);
        } else {
            output.push(block);
        }
    }
    *blocks = output;
}

fn caption(block: &Block, image: Rect) -> Option<()> {
    let Block::Paragraph(paragraph) = block else {
        return None;
    };
    let [line] = paragraph.lines.as_slice() else {
        return None;
    };
    let bounds = grid::rect(line.bounds?);
    let gap = bounds.y0 - image.y1;
    if !(-EDGE_TOLERANCE..=bounds.height() * 1.5).contains(&gap)
        || (image.cx() - bounds.cx()).abs() > image.width() * 0.3
        || bounds.width() > image.width() * 1.3
    {
        return None;
    }
    let text: String = line
        .inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Text(run) => Some(run.text.as_str()),
            Inline::InferredSpace => Some(" "),
            _ => None,
        })
        .collect();
    let text = text.trim_start();
    let number = ["圖", "図", "Figure ", "Fig. "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))?;
    number
        .trim_start()
        .starts_with(|ch: char| ch.is_ascii_digit())
        .then_some(())
}

pub(super) fn flag_decoration(blocks: &mut [LocatedBlock], candidates: &[usize]) {
    for block in blocks {
        if let Block::Unknown(unknown) = &mut block.block
            && unknown.reason == Reason::Unclassified
            && let Some(source) = block.sources.first()
            && let SourceSpan::Objects(range) = &source.span
            && candidates.binary_search(&range.start).is_ok()
        {
            unknown.reason = Reason::DecorativeGraphic;
        }
    }
}
