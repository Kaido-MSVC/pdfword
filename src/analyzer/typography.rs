use super::grid;
use crate::document_ir::{
    Align, Block, Document, Inline, LocatedBlock, Paragraph, ParagraphStyle, ParagraphStyleId,
    StyleEvidence, TextRun, TextStyle,
};
use crate::model::Rect;

const MAX_DISTINCT_PARAGRAPH_STYLES: usize = 256;
const EDGE_VARIATION: f32 = 1.5;

pub(super) fn apply(document: &mut Document, columns: usize) {
    let blocks = &mut document.sections[0].blocks;
    let region = (columns == 1).then(|| body_region(blocks)).flatten();
    style_blocks(
        blocks,
        &document.text_styles,
        &mut document.paragraph_styles,
        region,
    );
}

fn style_blocks(
    blocks: &mut [LocatedBlock],
    text: &[TextStyle],
    styles: &mut Vec<ParagraphStyle>,
    region: Option<(f32, f32)>,
) {
    let mut previous = None;
    let mut pending = blocks.iter_mut().peekable();
    while let Some(block) = pending.next() {
        let next = pending.peek().and_then(|item| text_extent(&item.block));
        match &mut block.block {
            Block::Paragraph(paragraph) | Block::Heading { paragraph, .. } => {
                let extent = extent(paragraph);
                let before = previous.zip(extent).and_then(|(a, b)| paragraph_gap(a, b));
                let after = extent.zip(next).and_then(|(a, b)| paragraph_gap(a, b));
                style_paragraph(paragraph, text, styles, region, [before, after]);
                previous = extent;
            }
            Block::List(list) => {
                for paragraph in list.items.iter_mut().flat_map(|item| &mut item.paragraphs) {
                    style_paragraph(paragraph, text, styles, None, [None, None]);
                }
                previous = None;
            }
            Block::Table(table) => {
                let mut edges = vec![table.bounds.map_or(0.0, |b| b.min.x)];
                for &width in &table.column_widths {
                    let edge = edges.last().copied().unwrap_or_default();
                    edges.push(edge + width);
                }
                for cell in &mut table.cells {
                    let local = table.bounds.map(|_| {
                        (
                            edges[cell.column],
                            edges[cell.column + cell.column_span.get()],
                        )
                    });
                    style_blocks(&mut cell.contents, text, styles, local);
                }
                previous = None;
            }
            Block::Image(figure) => {
                if let Some(caption) = &mut figure.caption {
                    style_paragraph(caption, text, styles, None, [None, None]);
                }
                previous = None;
            }
            _ => previous = None,
        }
    }
}

fn style_paragraph(
    paragraph: &mut Paragraph,
    text: &[TextStyle],
    styles: &mut Vec<ParagraphStyle>,
    region: Option<(f32, f32)>,
    spacing: [Option<f32>; 2],
) {
    let mut font = None;
    let mut support = 0;
    for run in paragraph
        .lines
        .iter_mut()
        .flat_map(|line| &mut line.inlines)
    {
        if let Inline::Text(run) = run {
            measure_spacing(run);
            if run.glyphs.len() > support
                && let Some(size) = run
                    .style
                    .and_then(|id| text.get(id.0))
                    .and_then(|style| style.size)
            {
                font = Some(size);
                support = run.glyphs.len();
            }
        }
    }

    let geometry: Vec<_> = paragraph
        .lines
        .iter()
        .filter_map(|line| {
            line.bounds
                .zip(line.baseline)
                .map(|(b, baseline)| (grid::rect(b), baseline[0].y))
        })
        .collect();
    if geometry.is_empty() {
        return;
    }
    let (align, left, first) = alignment(&geometry, region);
    let style = ParagraphStyle {
        align,
        indent_left: left,
        indent_first: first,
        space_before: spacing[0],
        space_after: spacing[1],
        line_height: line_height(&geometry),
        default_text_size: font,
        evidence: Some(StyleEvidence::Inferred),
    };
    let index = styles
        .iter()
        .position(|existing| *existing == style)
        .or_else(|| {
            if styles.len() >= MAX_DISTINCT_PARAGRAPH_STYLES {
                return None;
            }
            let index = styles.len();
            styles.push(style);
            Some(index)
        });
    paragraph.style = index.map(ParagraphStyleId);
}

fn line_height(lines: &[(Rect, f32)]) -> Option<f32> {
    let first = lines.first()?.1;
    let last = lines.last()?.1;
    let step = (last - first) / f32::from(u16::try_from(lines.len().checked_sub(1)?).ok()?);
    (step.is_finite()
        && step > 0.0
        && lines
            .windows(2)
            .all(|pair| (pair[1].1 - pair[0].1 - step).abs() <= step * 0.15))
    .then_some(step)
}

fn body_region(blocks: &[LocatedBlock]) -> Option<(f32, f32)> {
    let mut edges: Option<Rect> = None;
    let mut lines = 0;
    for block in blocks {
        if let Block::Paragraph(paragraph) = &block.block {
            for bounds in paragraph.lines.iter().filter_map(|line| line.bounds) {
                let rect = grid::rect(bounds);
                edges = Some(edges.map_or(rect, |area| area.union(&rect)));
                lines += 1;
            }
        }
    }
    let bounds = edges?;
    if lines < 3 || bounds.width() < 30.0 {
        return None;
    }
    Some((bounds.x0, bounds.x1))
}

fn alignment(
    lines: &[(Rect, f32)],
    region: Option<(f32, f32)>,
) -> (Option<Align>, Option<f32>, Option<f32>) {
    let first = lines[0].0;
    let sample = &lines[usize::from(lines.len() >= 3)..];
    let repeated = |edge: fn(Rect) -> f32| {
        sample
            .iter()
            .all(|&(rect, _)| (edge(rect) - edge(sample[0].0)).abs() <= EDGE_VARIATION)
    };
    let left = repeated(|r| r.x0);
    let right = repeated(|r| r.x1);
    let center = repeated(|r| r.cx());
    let indent = region.and_then(|(x, _)| left.then_some((sample[0].0.x0 - x).max(0.0)));
    let first_delta = first.x0 - sample[0].0.x0;
    let first_indent =
        (left && lines.len() >= 3 && first_delta > EDGE_VARIATION).then_some(first_delta);
    let justified = lines.len() >= 3
        && left
        && region.is_some_and(|(a, b)| {
            lines[..lines.len() - 1].iter().all(|&(line, _)| {
                (line.x0 - a).abs() <= EDGE_VARIATION && (line.x1 - b).abs() <= EDGE_VARIATION
            }) && lines
                .last()
                .is_some_and(|&(last, _)| last.x1 < b - 3.0 * EDGE_VARIATION)
        });
    let align = if justified {
        Some(Align::Justify)
    } else if lines.len() >= 2 && left && !right {
        Some(Align::Left)
    } else if lines.len() >= 2 && right && !left {
        Some(Align::Right)
    } else if lines.len() >= 2 && center && !left && !right {
        Some(Align::Center)
    } else {
        region.and_then(|(a, b)| {
            let l = first.x0 - a;
            let r = b - first.x1;
            if l > 3.0 * EDGE_VARIATION && (l - r).abs() <= EDGE_VARIATION {
                Some(Align::Center)
            } else if r.abs() <= EDGE_VARIATION && l > 3.0 * EDGE_VARIATION {
                Some(Align::Right)
            } else if l.abs() <= EDGE_VARIATION && r > 3.0 * EDGE_VARIATION {
                Some(Align::Left)
            } else {
                None
            }
        })
    };
    // 置中及靠右已由排版引擎定位，不能再套用以格緣量得的左縮排。
    if matches!(align, Some(Align::Center | Align::Right)) {
        (align, None, None)
    } else {
        (align, indent, first_indent)
    }
}

fn text_extent(block: &Block) -> Option<Rect> {
    match block {
        Block::Heading { paragraph, .. } | Block::Paragraph(paragraph) => extent(paragraph),
        _ => None,
    }
}

fn extent(paragraph: &Paragraph) -> Option<Rect> {
    paragraph
        .lines
        .iter()
        .filter_map(|line| line.bounds.map(grid::rect))
        .reduce(|a, b| a.union(&b))
}

fn paragraph_gap(a: Rect, b: Rect) -> Option<f32> {
    let gap = b.y0 - a.y1;
    (gap >= 0.0 && a.x1.min(b.x1) > a.x0.max(b.x0)).then_some(gap)
}

fn measure_spacing(run: &mut TextRun) {
    let mut previous: Option<Rect> = None;
    let mut word = false;
    let mut spacing = [(0.0, 0_u16); 2];
    for glyph in &run.glyphs {
        let value = &run.text[glyph.bytes.clone()];
        if value.contains(['\r', '\n']) {
            previous = None;
        } else if value.chars().all(char::is_whitespace) {
            word = true;
        } else {
            let current = glyph.bounds.map(grid::rect);
            if let Some((a, b)) = previous.zip(current) {
                let distance = b.x0 - a.x1;
                let (total, count) = &mut spacing[usize::from(word)];
                if distance.is_finite() && *count < u16::MAX {
                    *total += distance;
                    *count += 1;
                }
            }
            previous = current;
            word = false;
        }
    }
    let [glyph_gap, word_gap] = spacing
        .map(|(total, count)| (count > 0 && total.is_finite()).then(|| total / f32::from(count)));
    run.glyph_gap = glyph_gap;
    run.word_gap = word_gap;
}
