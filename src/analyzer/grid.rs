use super::lines::{self, Cluster, Glyph, Line};
use crate::document_ir::{
    Block, Bounds, Cell, Confidence, LocatedBlock, Paragraph, Point, RowRole, SourceRef,
    SourceSpan, Table, TableRow,
};
use crate::layout::tables::{self, GridCell, TableGrid};
use crate::model::{Rect, Ruling};
use crate::raw_page::{FillRule, ImageClip, PathPointKind, RawObject, RawPage};
use std::num::NonZeroUsize;

const MAX_RULINGS: usize = 256;
const MAX_CELLS: usize = 512;
const MAX_REGIONS: usize = 8;
const MAX_PATH_POINTS: usize = 4096;
const EDGE_TOLERANCE: f32 = 2.5;

pub(super) struct Candidate {
    grid: TableGrid,
    objects: Vec<usize>,
    backgrounds: Vec<Option<(usize, [u8; 4])>>,
}

struct Segment {
    ruling: Ruling,
    object: usize,
}

pub(super) fn candidates(page: &RawPage) -> Vec<Candidate> {
    if page.objects.len() > MAX_PATH_POINTS {
        return Vec::new();
    }
    let mut segments = Vec::new();
    let mut point_count = 0;
    for (object, raw) in page.objects.iter().enumerate() {
        if let RawObject::Path(path) = raw {
            point_count += path.points.len().min(MAX_PATH_POINTS);
            if point_count >= MAX_PATH_POINTS || !add_path(page, path, object, &mut segments) {
                return Vec::new();
            }
        }
    }
    let rulings: Vec<_> = segments.iter().map(|s| s.ruling).collect();
    let page_rect = Rect::new(
        0.0,
        0.0,
        page.geometry.displayed_width,
        page.geometry.displayed_height,
    );
    let grids = tables::detect(&rulings, page_rect);
    if grids.len() > MAX_REGIONS {
        return Vec::new();
    }
    grids
        .into_iter()
        .filter_map(|grid| {
            verify_edges(&grid, &rulings).then(|| {
                let mut objects: Vec<_> = segments
                    .iter()
                    .filter(|s| {
                        let r = s.ruling;
                        let rect = Rect::new(r.x0, r.y0, r.x1, r.y1);
                        grid.bbox.intersects(&rect, EDGE_TOLERANCE) && on_axis(r, &grid)
                    })
                    .map(|s| s.object)
                    .collect();
                objects.sort_unstable();
                objects.dedup();
                let backgrounds = cell_backgrounds(page, &grid, &objects);
                Candidate {
                    grid,
                    objects,
                    backgrounds,
                }
            })
        })
        .collect()
}

fn cell_backgrounds(
    page: &RawPage,
    grid: &TableGrid,
    borders: &[usize],
) -> Vec<Option<(usize, [u8; 4])>> {
    // 和框線中心的差值包含描邊及矩形內緣。
    const INSET: f32 = 0.75;
    let fills: Vec<_> = page
        .objects
        .iter()
        .enumerate()
        .filter_map(|(index, object)| {
            let RawObject::Path(path) = object else {
                return None;
            };
            let [r, g, b, 255] = path.fill? else {
                return None;
            };
            if borders.binary_search(&index).is_ok()
                || path.stroked != Some(false)
                || !matches!(path.fill_rule, Some(FillRule::Winding | FillRule::EvenOdd))
            {
                return None;
            }
            let paper = path.bounds?;
            let inside = |area: Rect| {
                area.contains_point(paper.x0, paper.y0) && area.contains_point(paper.x1, paper.y1)
            };
            if !page.geometry.visible_box.is_some_and(inside)
                || !match path.clip {
                    ImageClip::NoPath => true,
                    ImageClip::Rectangle(area) => inside(area),
                    _ => false,
                }
            {
                return None;
            }
            let a = page.geometry.visible_point((paper.x0, paper.y0))?;
            let bnd = page.geometry.visible_point((paper.x1, paper.y1))?;
            let area = Rect::new(a.0, a.1, bnd.0, bnd.1);
            is_rectangle(path, paper).then_some((index, area, [r, g, b, 255]))
        })
        .collect();
    grid.cells
        .iter()
        .map(|cell| {
            let c = cell.rect(grid);
            let mut overlaps = fills.iter().filter(|(_, area, _)| {
                c.x1.min(area.x1) - c.x0.max(area.x0) > INSET
                    && c.y1.min(area.y1) - c.y0.max(area.y0) > INSET
            });
            let &(index, area, color) = overlaps.next()?;
            (overlaps.next().is_none()
                && [
                    c.x0 - area.x0,
                    c.y0 - area.y0,
                    c.x1 - area.x1,
                    c.y1 - area.y1,
                ]
                .into_iter()
                .all(|value| value.abs() <= INSET))
            .then_some((index, color))
        })
        .collect()
}

fn is_rectangle(path: &crate::raw_page::RawPath, b: Rect) -> bool {
    let Some((first, rest)) = path.points.split_first() else {
        return false;
    };
    if first.kind != PathPointKind::Move
        || !(3..=4).contains(&rest.len())
        || rest.iter().any(|p| p.kind != PathPointKind::Line)
    {
        return false;
    }
    let corners = [(b.x0, b.y0), (b.x0, b.y1), (b.x1, b.y0), (b.x1, b.y1)];
    let points = path.points.iter().map(|p| p.point);
    let same_point =
        |a: (f32, f32), b: (f32, f32)| a.0.total_cmp(&b.0).is_eq() && a.1.total_cmp(&b.1).is_eq();
    corners
        .iter()
        .all(|corner| points.clone().any(|p| same_point(p, *corner)))
        && points
            .clone()
            .all(|p| corners.iter().any(|corner| same_point(p, *corner)))
        && points
            .clone()
            .zip(points.clone().cycle().skip(1))
            .all(|(a, b)| a.0.total_cmp(&b.0).is_eq() || a.1.total_cmp(&b.1).is_eq())
        && (rest.len() == 3
            || rest
                .last()
                .is_some_and(|p| same_point(p.point, first.point)))
}

fn add_path(
    page: &RawPage,
    path: &crate::raw_page::RawPath,
    object: usize,
    segments: &mut Vec<Segment>,
) -> bool {
    let colored =
        |color: Option<[u8; 4]>| color.is_some_and(|[r, g, b, a]| a > 0 && r.min(g).min(b) < 240);
    let project = |point| {
        page.geometry
            .visible_point(point)
            .filter(|(x, y)| x.abs().max(y.abs()) <= 100_000.0)
    };
    if path.stroked == Some(true)
        && colored(path.stroke)
        && path.stroke_width.is_none_or(|w| (0.0..=3.0).contains(&w))
    {
        if path
            .points
            .iter()
            .any(|p| !matches!(p.kind, PathPointKind::Move | PathPointKind::Line))
        {
            return true;
        }
        let mut start = None;
        let mut previous = None;
        for point in &path.points {
            let current = project(point.point);
            if point.kind == PathPointKind::Move {
                start = current;
            } else if let Some(ruling) = previous.zip(current).and_then(|(a, b)| axis(a, b)) {
                segments.push(Segment { ruling, object });
            }
            previous = current;
            if point.closes_subpath {
                if let Some(ruling) = current.zip(start).and_then(|(a, b)| axis(a, b)) {
                    segments.push(Segment { ruling, object });
                }
                previous = start;
            }
            if segments.len() > MAX_RULINGS {
                return false;
            }
        }
    } else if path.fill_rule.is_some_and(|rule| rule != FillRule::None)
        && colored(path.fill)
        && path.points.len() >= 4
        && path
            .points
            .iter()
            .filter(|p| p.kind == PathPointKind::Move)
            .count()
            == 1
        && path
            .points
            .iter()
            .all(|p| matches!(p.kind, PathPointKind::Move | PathPointKind::Line))
        && let Some(b) = path.bounds
        && let Some(((x0, y0), (x1, y1))) = project((b.x0, b.y0)).zip(project((b.x1, b.y1)))
    {
        let rect = Rect::new(x0, y0, x1, y1);
        let has_corners = [
            (rect.x0, rect.y0),
            (rect.x0, rect.y1),
            (rect.x1, rect.y0),
            (rect.x1, rect.y1),
        ]
        .iter()
        .all(|corner| {
            path.points
                .iter()
                .any(|p| project(p.point) == Some(*corner))
        });
        if has_corners && rect.height() <= 2.5 && rect.width() > 5.0 {
            segments.push(Segment {
                ruling: Ruling::horizontal(rect.cy(), rect.x0, rect.x1),
                object,
            });
        } else if has_corners && rect.width() <= 2.5 && rect.height() > 5.0 {
            segments.push(Segment {
                ruling: Ruling::vertical(rect.cx(), rect.y0, rect.y1),
                object,
            });
        }
    }
    segments.len() <= MAX_RULINGS
}

fn axis(a: (f32, f32), b: (f32, f32)) -> Option<Ruling> {
    if (a.1 - b.1).abs() <= 0.75 && (a.0 - b.0).abs() > 3.0 {
        Some(Ruling::horizontal(a.1.midpoint(b.1), a.0, b.0))
    } else if (a.0 - b.0).abs() <= 0.75 && (a.1 - b.1).abs() > 3.0 {
        Some(Ruling::vertical(a.0.midpoint(b.0), a.1, b.1))
    } else {
        None
    }
}

fn on_axis(r: Ruling, grid: &TableGrid) -> bool {
    let (value, axes) = if r.is_horizontal() {
        (r.y0, &grid.ys)
    } else {
        (r.x0, &grid.xs)
    };
    axes.iter()
        .any(|&axis| (axis - value).abs() <= EDGE_TOLERANCE)
}

#[derive(Clone, Copy)]
enum Direction {
    Horizontal,
    Vertical,
}

fn verify_edges(grid: &TableGrid, rulings: &[Ruling]) -> bool {
    if grid.rows() < 2 || grid.cols() < 2 || grid.rows() * grid.cols() > MAX_CELLS {
        return false;
    }
    grid.cells.iter().all(|cell| {
        let area = cell.rect(grid);
        let h = |y| edge(rulings, Direction::Horizontal, y, area.x0, area.x1);
        let v = |x| edge(rulings, Direction::Vertical, x, area.y0, area.y1);
        h(area.y0).0
            && h(area.y1).0
            && v(area.x0).0
            && v(area.x1).0
            && (cell.row + 1..cell.row + cell.row_span).all(|r| h(grid.ys[r]).1 <= EDGE_TOLERANCE)
            && (cell.col + 1..cell.col + cell.col_span).all(|c| v(grid.xs[c]).1 <= EDGE_TOLERANCE)
    })
}

fn edge(rulings: &[Ruling], dir: Direction, fixed: f32, low: f32, high: f32) -> (bool, f32) {
    let mut spans: Vec<_> = rulings
        .iter()
        .filter_map(|r| {
            let (at, a, b) = match (dir, r.is_horizontal()) {
                (Direction::Horizontal, true) => (r.y0, r.x0, r.x1),
                (Direction::Vertical, false) => (r.x0, r.y0, r.y1),
                _ => return None,
            };
            ((fixed - at).abs() <= EDGE_TOLERANCE && a < high && b > low)
                .then_some((a.max(low), b.min(high)))
        })
        .collect();
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut cursor = low;
    let mut max_gap: f32 = 0.0;
    let mut coverage = 0.0;
    for (a, b) in spans {
        max_gap = max_gap.max(a - cursor);
        coverage += (b - cursor.max(a)).max(0.0);
        cursor = cursor.max(b);
    }
    (
        max_gap.max(high - cursor) <= EDGE_TOLERANCE && coverage >= 0.8 * (high - low),
        coverage,
    )
}

pub(super) fn assign(
    candidates: &[Candidate],
    mut remaining: Vec<Cluster>,
    glyphs: &[Glyph<'_>],
) -> (Vec<LocatedBlock>, Vec<Cluster>) {
    let mut output = Vec::new();
    for candidate in candidates {
        if let Some((table, keep)) = ruled(candidate, &remaining, glyphs) {
            output.push(table);
            remaining = remaining
                .into_iter()
                .zip(keep)
                .filter_map(|(cluster, keep)| keep.then_some(cluster))
                .collect();
        }
    }
    (output, remaining)
}

fn ruled(
    candidate: &Candidate,
    glyphs_on_page: &[Cluster],
    glyphs: &[Glyph<'_>],
) -> Option<(LocatedBlock, Vec<bool>)> {
    let grid = &candidate.grid;
    let areas: Vec<_> = grid.cells.iter().map(|c| c.rect(grid)).collect();
    let owners = cell_owners(grid);
    let mut assigned = vec![Vec::new(); areas.len()];
    let mut keep = Vec::with_capacity(glyphs_on_page.len());
    for cluster in glyphs_on_page {
        let origin = cluster.origin;
        let Some(b) = cluster.bounds else {
            if grid.bbox.contains_point(origin.x, origin.y) {
                return None;
            }
            keep.push(true);
            continue;
        };
        let rect = rect(b);
        if !grid.bbox.contains_point(rect.cx(), rect.cy()) {
            if overlap(grid.bbox, rect) > 0.25 * rect.area() {
                return None;
            }
            keep.push(true);
            continue;
        }
        let row = interval(&grid.ys, rect.cy())?;
        let col = interval(&grid.xs, rect.cx())?;
        let index = owners[row * grid.cols() + col];
        let area = *areas.get(index)?;
        if !area.contains_point(origin.x, origin.y) || overlap(area, rect) < 0.75 * rect.area() {
            return None;
        }
        assigned[index].push(cluster.clone());
        keep.push(false);
    }
    let occupied: Vec<_> = grid
        .cells
        .iter()
        .zip(&assigned)
        .filter(|(_, content)| !content.is_empty())
        .map(|(cell, _)| (cell.row, cell.col))
        .collect();
    let first = occupied.first()?;
    if !occupied.iter().any(|(r, _)| *r != first.0) || !occupied.iter().any(|(_, c)| *c != first.1)
    {
        return None;
    }
    let mut cells = Vec::with_capacity(grid.cells.len());
    for ((anchor, clusters), background) in
        grid.cells.iter().zip(assigned).zip(&candidate.backgrounds)
    {
        let lines = lines::reconstruct_clusters(clusters, glyphs).ok()?;
        let mut cell = cell(anchor, lines);
        cell.shading = background.map(|(_, color)| color);
        cells.push(cell);
    }
    let geometry = candidate
        .objects
        .iter()
        .copied()
        .chain(
            candidate
                .backgrounds
                .iter()
                .flatten()
                .map(|&(index, _)| index),
        )
        .map(|index| SourceRef {
            page: 0,
            bounds: None,
            span: SourceSpan::Objects(index..index + 1),
        });
    Some((table(grid, cells, geometry, Confidence::High), keep))
}

fn interval(edges: &[f32], center: f32) -> Option<usize> {
    let upper = edges.partition_point(|edge| *edge <= center);
    (upper < edges.len())
        .then_some(upper.checked_sub(1))
        .flatten()
}

fn cell_owners(grid: &TableGrid) -> Vec<usize> {
    let cols = grid.cols();
    let mut owners = vec![usize::MAX; grid.rows() * cols];
    for (index, cell) in grid.cells.iter().enumerate() {
        for row in cell.row..cell.row + cell.row_span {
            owners[row * cols + cell.col..row * cols + cell.col + cell.col_span].fill(index);
        }
    }
    owners
}

fn overlap(a: Rect, b: Rect) -> f32 {
    (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0) * (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0)
}

pub(super) fn rect(b: Bounds) -> Rect {
    Rect::new(b.min.x, b.min.y, b.max.x, b.max.y)
}

pub(super) fn cell(anchor: &GridCell, lines: Vec<Line>) -> Cell {
    let mut cell = Cell {
        row: anchor.row,
        column: anchor.col,
        row_span: NonZeroUsize::new(anchor.row_span).expect("表格列跨度為正"),
        column_span: NonZeroUsize::new(anchor.col_span).expect("表格欄跨度為正"),
        vertical_align: None,
        shading: None,
        contents: Vec::new(),
    };
    if !lines.is_empty() {
        let mut sources = Vec::new();
        let lines = lines
            .into_iter()
            .map(|line| {
                sources.extend(line.sources);
                line.ir
            })
            .collect();
        cell.contents.push(LocatedBlock {
            block: Block::Paragraph(Paragraph { style: None, lines }),
            sources,
            confidence: Confidence::Medium,
        });
    }
    cell
}

pub(super) fn table(
    grid: &TableGrid,
    cells: Vec<Cell>,
    geometry: impl IntoIterator<Item = SourceRef>,
    confidence: Confidence,
) -> LocatedBlock {
    let mut sources: Vec<_> = geometry.into_iter().collect();
    sources.extend(
        cells
            .iter()
            .flat_map(|cell| &cell.contents)
            .flat_map(|block| block.sources.iter().cloned()),
    );
    let b = grid.bbox;
    LocatedBlock {
        confidence,
        sources,
        block: Block::Table(Table {
            bounds: Some(Bounds {
                min: Point { x: b.x0, y: b.y0 },
                max: Point { x: b.x1, y: b.y1 },
            }),
            column_widths: grid.xs.windows(2).map(|pair| pair[1] - pair[0]).collect(),
            rows: grid
                .ys
                .windows(2)
                .map(|pair| TableRow {
                    height: Some(pair[1] - pair[0]),
                    role: RowRole::Unspecified,
                })
                .collect(),
            cells,
        }),
    }
}
