use super::{blocks, grid, lines, regions};
use crate::document_ir::{
    Block, Confidence, Fallback, LocatedBlock, Paragraph, Reason, SourceRef, SourceSpan, TextStyle,
    Unknown,
};
use crate::model::Rect;
use std::ops::Range;

const MAX_REGIONS: usize = 64;

struct Region {
    range: Range<usize>,
    bounds: Rect,
    blocks: Vec<LocatedBlock>,
}

pub(super) fn salvage(
    fallback: &Paragraph,
    styles: &[TextStyle],
    grids: &[grid::Candidate],
    objects: &[LocatedBlock],
    blocked: &[usize],
) -> Option<Vec<LocatedBlock>> {
    let count = fallback
        .lines
        .iter()
        .flat_map(|line| &line.inlines)
        .map(|inline| {
            if let crate::document_ir::Inline::Text(run) = inline {
                run.glyphs.len()
            } else {
                0
            }
        })
        .sum::<usize>();
    // 物件位置與繪製次序不明時維持原整頁保護。
    if count > regions::MAX_LAYOUT_GLYPHS
        || objects.iter().any(|b| {
            matches!(&b.block, Block::Image(_))
                || matches!(&b.block, Block::Unknown(u) if u.reason == Reason::MissingImage)
        })
    {
        return None;
    }
    let (glyphs, clusters, em) = lines::prepare(fallback, styles).ok()?;
    let (tables, rest) = grid::assign(grids, clusters, &glyphs);
    let mut candidates: Vec<_> = tables
        .into_iter()
        .filter_map(|block| {
            let Block::Table(table) = &block.block else {
                return None;
            };
            let bounds = grid::rect(table.bounds?);
            let range = contiguous(block.sources.iter())?;
            Some(Region {
                range,
                bounds,
                blocks: vec![block],
            })
        })
        .collect();
    isolated_text(rest, &glyphs, em, &mut candidates);
    // 來源前綴／後綴的包絡用於驗證區域排序。遇未知字框時不猜測。
    let edges: Vec<_> = glyphs
        .iter()
        .map(|glyph| {
            if glyph.text.chars().all(char::is_whitespace) {
                Some((f32::INFINITY, f32::NEG_INFINITY))
            } else {
                glyph.position.bounds.map(|b| (b.min.y, b.max.y))
            }
        })
        .collect::<Option<_>>()?;
    let prefix: Vec<_> = std::iter::once(f32::NEG_INFINITY)
        .chain(edges.iter().scan(f32::NEG_INFINITY, |end, &(_, bottom)| {
            *end = end.max(bottom);
            Some(*end)
        }))
        .collect();
    let suffix: Vec<_> = std::iter::once(f32::INFINITY)
        .chain(edges.iter().rev().scan(f32::INFINITY, |start, &(top, _)| {
            *start = start.min(top);
            Some(*start)
        }))
        .collect();

    candidates.retain(|region| {
        let r = &region.range;
        let first_blocked = blocked.partition_point(|&i| i < r.start);
        prefix[r.start] + em * 0.25 <= region.bounds.y0
            && region.bounds.y1 + em * 0.25 <= suffix[glyphs.len() - r.end]
            && blocked.get(first_blocked).is_none_or(|&i| i >= r.end)
    });
    if candidates.is_empty() || candidates.len() > MAX_REGIONS {
        return None;
    }
    candidates.sort_unstable_by_key(|region| region.range.start);
    let mut next = 0;
    let mut result = Vec::new();
    for region in candidates {
        if region.range.start < next {
            return None;
        }
        if next < region.range.start {
            result.push(original(&glyphs[next..region.range.start]));
        }
        next = region.range.end;
        result.extend(region.blocks);
    }
    if next < glyphs.len() {
        result.push(original(&glyphs[next..]));
    }
    // 此入口只交付有區域降級的頁面。完整重建由原有入口判定。
    result
        .iter()
        .any(|b| matches!(b.block, Block::Unknown(_)))
        .then_some(result)
}

fn isolated_text(
    clusters: Vec<lines::Cluster>,
    glyphs: &[lines::Glyph<'_>],
    em: f32,
    candidates: &mut Vec<Region>,
) {
    let mut run = Vec::new();
    let mut columns = Vec::new();
    let mut prior = None;
    for band in lines::bands(clusters) {
        let row = lines::fragments(band, glyphs).unwrap_or_default();
        let next = row.first().map(|line| line.y);
        let close = prior.zip(next).is_some_and(|(a, b)| b - a <= em * 1.8);
        if row.len() != 1 || !close {
            add_run(std::mem::take(&mut run), em, candidates);
        }
        if row.len() != 2 || !close {
            add_columns(std::mem::take(&mut columns), em, candidates);
        }
        match row.len() {
            1 => run.extend(row),
            2 => columns.push(row),
            _ => {}
        }
        prior = next;
    }
    add_run(run, em, candidates);
    add_columns(columns, em, candidates);
}

fn add_columns(rows: Vec<Vec<lines::Line>>, em: f32, candidates: &mut Vec<Region>) {
    if candidates.len() >= MAX_REGIONS || regions::gutter(&rows, em).is_none() {
        return;
    }
    let lines = rows.iter().flatten();
    let Some(range) = contiguous(lines.clone().flat_map(|line| &line.sources)) else {
        return;
    };
    let Some(bounds) = lines
        .filter_map(|line| line.ir.bounds.map(grid::rect))
        .reduce(|a, b| a.union(&b))
    else {
        return;
    };
    let mut columns = [Vec::new(), Vec::new()];
    for row in rows {
        for (column, line) in columns.iter_mut().zip(row) {
            column.push(line);
        }
    }
    let [left, right] = columns;
    if let (Ok(left), Ok(right)) = (lines::checked(left, em), lines::checked(right, em)) {
        let (mut blocks, _) = blocks::classify(left);
        blocks.extend(blocks::classify(right).0);
        candidates.push(Region {
            range,
            bounds,
            blocks,
        });
    }
}

fn add_run(run: Vec<lines::Line>, em: f32, candidates: &mut Vec<Region>) {
    if candidates.len() >= MAX_REGIONS {
        return;
    }
    let Some(first) = run.first() else { return };
    let isolated_heading =
        run.len() == 1 && first.size >= 1.33 * em && first.text.trim().chars().count() >= 4;
    let aligned_body = run.len() >= 2
        && run.iter().all(|line| {
            (line.left - first.left).abs() <= em * 0.6
                && line.right - line.left >= em * 3.5
                && line.text.trim().chars().count() >= 5
        });
    if !isolated_heading && !aligned_body {
        return;
    }
    let Some(range) = contiguous(run.iter().flat_map(|line| &line.sources)) else {
        return;
    };
    let Some(bounds) = run
        .iter()
        .filter_map(|line| line.ir.bounds.map(grid::rect))
        .reduce(|a, b| a.union(&b))
    else {
        return;
    };
    if let Ok(analysis) = lines::checked(run, em) {
        let (blocks, _) = blocks::classify(analysis);
        candidates.push(Region {
            range,
            bounds,
            blocks,
        });
    }
}

fn contiguous<'a>(sources: impl Iterator<Item = &'a SourceRef>) -> Option<Range<usize>> {
    let mut ranges: Vec<_> = sources
        .filter_map(|s| match &s.span {
            SourceSpan::Glyphs(range) => Some(range),
            _ => None,
        })
        .collect();
    ranges.sort_unstable_by_key(|r| r.start);
    let first = ranges.first()?;
    let mut end = first.start;
    for range in &ranges {
        if range.start != end {
            return None;
        }
        end = range.end;
    }
    Some(first.start..end)
}

fn original(glyphs: &[lines::Glyph<'_>]) -> LocatedBlock {
    LocatedBlock {
        sources: vec![SourceRef {
            page: 0,
            bounds: glyphs
                .iter()
                .filter_map(|glyph| glyph.position.bounds.map(grid::rect))
                .reduce(|a, b| a.union(&b))
                .map(|b| crate::document_ir::Bounds {
                    min: crate::document_ir::Point { x: b.x0, y: b.y0 },
                    max: crate::document_ir::Point { x: b.x1, y: b.y1 },
                }),
            span: SourceSpan::Glyphs(glyphs[0].index..glyphs[glyphs.len() - 1].index + 1),
        }],
        confidence: Confidence::Low,
        block: Block::Unknown(Unknown {
            reason: Reason::PartialStructure,
            fallback: Fallback::PlainText,
            text: Some(lines::original_text(glyphs)),
        }),
    }
}
