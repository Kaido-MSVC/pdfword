use super::{blocks, figures, grid, lines};
use crate::document_ir::{Block, Confidence, Diagnostic, LocatedBlock, Paragraph, TextStyle};
use crate::layout::tables::{GridCell, TableGrid};
use crate::model::Rect;
use lines::{Analysis, Line};

pub(super) const MAX_LAYOUT_GLYPHS: usize = 30_000;
const MAX_BARRIERS: usize = 64;

pub(super) enum Output {
    Text(LocatedBlock),
    Object(usize),
}

pub(super) struct Layout {
    pub output: Vec<Output>,
    pub diagnostics: Vec<Diagnostic>,
    pub tables: usize,
    pub columns: usize,
    pub consumed_images: Vec<usize>,
}

enum Item {
    Text(Line),
    Fixed { bounds: Rect, output: Output },
}

impl Item {
    fn rect(&self) -> Rect {
        match self {
            Self::Text(line) => line
                .ir
                .bounds
                .map_or(Rect::new(line.left, line.y, line.right, line.y), grid::rect),
            Self::Fixed { bounds, .. } => *bounds,
        }
    }

    fn top(&self) -> f32 {
        match self {
            Self::Text(line) => line.y,
            Self::Fixed { bounds, .. } => bounds.y0,
        }
    }
}

pub(super) fn reconstruct(
    fallback: &Paragraph,
    styles: &[TextStyle],
    candidates: &[grid::Candidate],
    objects: &[LocatedBlock],
) -> Result<Layout, &'static str> {
    let count: usize = fallback
        .lines
        .iter()
        .flat_map(|l| &l.inlines)
        .filter_map(|inline| {
            if let crate::document_ir::Inline::Text(run) = inline {
                Some(run.glyphs.len())
            } else {
                None
            }
        })
        .sum();
    if count > MAX_LAYOUT_GLYPHS {
        return Err("文字量超過單頁分析預算，保留擷取順序");
    }
    let (glyphs, clusters, em) = lines::prepare(fallback, styles)?;
    let (mut tables, rest) = grid::assign(candidates, clusters, &glyphs);
    let mut rows: Vec<_> = lines::bands(rest)
        .into_iter()
        .map(|band| lines::fragments(band, &glyphs))
        .collect::<Result<_, _>>()?;
    let mut images = figures::Images::new(objects);
    images.place_inline(&mut rows);
    if tables.is_empty()
        && let Some(boundaries) = borderless_grid(&rows, em)
    {
        let mut cells = Vec::new();
        for (row, lines) in rows.drain(..).enumerate() {
            for (col, line) in lines.into_iter().enumerate() {
                cells.push(grid::cell(
                    &GridCell {
                        row,
                        col,
                        row_span: 1,
                        col_span: 1,
                    },
                    vec![line],
                ));
            }
        }
        tables.push(grid::table(&boundaries, cells, [], Confidence::Medium));
    }
    images.place_in_cells(&mut tables);
    images.check_text_overlap(&rows);
    let split = gutter(&rows, em);
    if split.is_none() && rows.iter().any(|row| row.len() > 1) {
        return Err("橫向片段缺少穩定的欄間空白或表格證據，保留擷取順序");
    }
    let mut result = Layout {
        output: Vec::new(),
        diagnostics: std::mem::take(&mut images.diagnostics),
        tables: tables.len(),
        columns: split.map_or(1, |_| 2),
        consumed_images: images.consumed,
    };
    if split.is_none() && tables.is_empty() && images.free.is_empty() {
        let analysis = lines::checked(rows.into_iter().flatten().collect(), em)?;
        add_text(&mut result, analysis);
        return Ok(result);
    }
    let mut items: Vec<_> = rows.into_iter().flatten().map(Item::Text).collect();
    for table in tables {
        if let Block::Table(data) = &table.block
            && let Some(bounds) = data.bounds
        {
            items.push(Item::Fixed {
                bounds: grid::rect(bounds),
                output: Output::Text(table),
            });
        }
    }
    if split.is_none() && result.tables == 0 {
        // 插入圖片前後皆需通過原有的相鄰基線檢查。
        lines::check_alignment(
            items.iter().filter_map(|item| match item {
                Item::Text(line) => Some(line),
                Item::Fixed { .. } => None,
            }),
            em,
        )?;
    }
    for (index, bounds) in images.free {
        items.push(Item::Fixed {
            bounds,
            output: Output::Object(index),
        });
    }
    order(items, split, em, &mut result)?;
    Ok(result)
}

pub(super) fn gutter(rows: &[Vec<Line>], em: f32) -> Option<f32> {
    let mut left = f32::NEG_INFINITY;
    let mut right = f32::INFINITY;
    let mut support = 0;
    let mut streak = 0;
    let mut previous_y = None;
    let mut best = 0;
    for row in rows {
        let [a, b] = row.as_slice() else {
            if row.len() > 2 {
                return None;
            }
            continue;
        };
        if a.right - a.left < em * 3.5 || b.right - b.left < em * 3.5 {
            return None;
        }
        if previous_y.is_none_or(|y| a.y - y <= 2.2 * em) {
            streak += 1;
        } else {
            streak = 1;
        }
        previous_y = Some(a.y);
        best = best.max(streak);
        support += 1;
        left = left.max(a.right);
        right = right.min(b.left);
    }
    (support >= 3 && best >= 3 && right - left >= (em * 0.5).max(6.0)).then(|| left.midpoint(right))
}

fn order(
    mut items: Vec<Item>,
    split: Option<f32>,
    em: f32,
    layout: &mut Layout,
) -> Result<(), &'static str> {
    items.sort_by(|a, b| {
        a.top()
            .total_cmp(&b.top())
            .then_with(|| a.rect().x0.total_cmp(&b.rect().x0))
    });
    if let Some(x) = split {
        let barriers: Vec<_> = items
            .iter()
            .filter(|i| side(i.rect(), x).is_none())
            .collect();
        if barriers.len() > MAX_BARRIERS
            || barriers.iter().any(|barrier| {
                let bounds = barrier.rect();
                items.iter().any(|item| {
                    side(item.rect(), x).is_some()
                        && item.top() > bounds.y0 + 2.0
                        && item.top() < bounds.y1 - 2.0
                })
            })
        {
            return Err("跨欄物件與欄內文字交疊，無法確認閱讀順序");
        }
        let mut columns = [Vec::new(), Vec::new()];
        for item in items {
            if let Some(column) = side(item.rect(), x) {
                columns[column].push(item);
            } else {
                for run in &mut columns {
                    add_items(std::mem::take(run), em, layout)?;
                }
                add_items(vec![item], em, layout)?;
            }
        }
        for column in columns {
            add_items(column, em, layout)?;
        }
    } else {
        add_items(items, em, layout)?;
    }
    Ok(())
}

fn side(bounds: Rect, x: f32) -> Option<usize> {
    if bounds.x1 <= x {
        Some(0)
    } else if bounds.x0 >= x {
        Some(1)
    } else {
        None
    }
}

fn add_items(items: Vec<Item>, em: f32, layout: &mut Layout) -> Result<(), &'static str> {
    let mut lines = Vec::new();
    for item in items {
        match item {
            Item::Text(line) => lines.push(line),
            Item::Fixed { output, .. } => {
                flush(&mut lines, em, layout)?;
                layout.output.push(output);
            }
        }
    }
    flush(&mut lines, em, layout)
}

fn flush(lines: &mut Vec<Line>, em: f32, layout: &mut Layout) -> Result<(), &'static str> {
    if !lines.is_empty() {
        add_text(layout, lines::checked(std::mem::take(lines), em)?);
    }
    Ok(())
}

fn add_text(layout: &mut Layout, analysis: Analysis) {
    let (text, notes) = blocks::classify(analysis);
    layout.output.extend(text.into_iter().map(Output::Text));
    layout.diagnostics.extend(notes);
}

fn borderless_grid(rows: &[Vec<Line>], em: f32) -> Option<TableGrid> {
    let header = rows.first()?;
    let columns = header.len();
    if !(3..=8).contains(&columns)
        || !(3..=24).contains(&rows.len())
        || header.iter().any(|cell| numeric(&cell.text))
    {
        return None;
    }
    let reference = rows.get(1)?;
    if reference.len() != columns {
        return None;
    }
    if rows[1..].iter().any(|row| {
        row.len() != columns
            || row[0].text.trim().chars().count() > 24
            || numeric(&row[0].text)
            || (row[0].left - reference[0].left).abs() > 0.35 * em
            || row[1..]
                .iter()
                .zip(&reference[1..])
                .any(|(cell, reference)| {
                    !numeric(&cell.text)
                        || (cell.left - reference.left)
                            .abs()
                            .min((cell.right - reference.right).abs())
                            > 0.35 * em
                })
    }) || rows
        .windows(2)
        .any(|pair| !(0.65 * em..=2.5 * em).contains(&(pair[1][0].y - pair[0][0].y)))
    {
        return None;
    }
    let mut xs = Vec::new();
    let left = |c: usize| {
        rows.iter()
            .map(|row| row[c].left)
            .fold(f32::INFINITY, f32::min)
    };
    let right = |c: usize| {
        rows.iter()
            .map(|row| row[c].right)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    xs.push(left(0) - em * 0.2);
    for c in 1..columns {
        let (a, b) = (right(c - 1), left(c));
        if b - a < em * 1.0 {
            return None;
        }
        xs.push(a.midpoint(b));
    }
    xs.push(right(columns - 1) + em * 0.2);
    let mut ys = vec![header[0].y - em];
    ys.extend(
        rows.windows(2)
            .map(|pair| pair[0][0].y.midpoint(pair[1][0].y)),
    );
    ys.push(rows.last()?[0].y + em * 0.4);
    Some(TableGrid {
        bbox: Rect::new(xs[0], ys[0], xs[columns], ys[rows.len()]),
        xs,
        ys,
        cells: Vec::new(),
    })
}

fn numeric(text: &str) -> bool {
    let text = text.trim();
    text.bytes().any(|b| b.is_ascii_digit())
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',' | b'-' | b'+' | b'%'))
}
