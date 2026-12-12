use super::grid;
use crate::document_ir::{
    Block, Confidence, ContinuationKind, Document, HeadingLevel, Inline, ListMarker, Paragraph,
    Reason, Size, Table, TextLine,
};
use crate::model::Rect;

const MAX_BLOCKS: usize = 1024;
const LABEL_LIMIT: usize = 96;
const TABLE_COLUMNS: usize = 16;

/// 穩定位置使用原始文件頁索引與該頁 IR 正文區塊索引。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockLocation {
    pub source_page: usize,
    pub block: usize,
}

/// 以頁面區塊定位的跨頁關係，可由消費端按需轉成文件連結。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relation {
    pub from: BlockLocation,
    pub to: BlockLocation,
    pub kind: RelationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    Continuation(ContinuationKind),
    RepeatedTableHeader,
    TableRow { from_row: usize, to_row: usize },
    OrderedList,
    Caption,
    HeadingParent,
    RepeatedHeader,
    RepeatedFooter,
    PageNumber,
}

/// 相鄰頁判讀的增量結果。輸出不移除任何來源區塊。
#[derive(Debug, Default)]
pub struct PageObservation {
    pub source_page: usize,
    pub boundary: Option<PageBoundary>,
    pub relations: Vec<Relation>,
}

/// 來源頁界及候選區段起點。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageBoundary {
    SourcePage,
    NewPaper,
    LeadingHeading,
}

#[derive(Debug, Default)]
pub struct CrossPageAnalysis {
    previous: Option<Summary>,
    older_margins: Option<Margins>,
    heading_stack: [Option<BlockLocation>; 6],
}

#[derive(Debug)]
struct Summary {
    source_page: usize,
    paper: Size,
    first: Option<Edge>,
    last: Option<Edge>,
    margins: Margins,
}

#[derive(Debug, Default)]
struct Margins {
    header: Option<Margin>,
    footer: Option<Margin>,
}

#[derive(Debug)]
struct Margin {
    block: BlockLocation,
    bounds: Rect,
    label: String,
    number: Option<usize>,
}

#[derive(Debug)]
struct Edge {
    block: BlockLocation,
    bounds: Rect,
    kind: EdgeKind,
}

#[derive(Debug)]
enum EdgeKind {
    Paragraph(ParagraphEdge),
    Table(TableEdge),
    List { start: usize, next: usize },
    Figure,
    Other,
}

#[derive(Debug)]
struct ParagraphEdge {
    size: Option<f32>,
    family: Option<String>,
    start: Option<char>,
    end: Option<char>,
    filled: bool,
    caption: bool,
}

#[derive(Debug)]
struct TableEdge {
    widths: Vec<f32>,
    header: Vec<String>,
    first_data: Option<Vec<String>>,
    last_data: Option<Vec<String>>,
    last_row: usize,
}

impl CrossPageAnalysis {
    /// 接收按來源順序提交的一頁 IR，僅留存有上限的頁緣摘要。
    /// 跳頁或重複頁會重置跨頁線索。使用分析器產出的已驗證片段。
    pub fn observe(&mut self, page: &Document) -> Option<PageObservation> {
        let ([meta], [section]) = (page.pages.as_slice(), page.sections.as_slice()) else {
            return None;
        };
        let source_page = meta.source_index;
        let reference = |block| BlockLocation { source_page, block };
        let adjacent = self
            .previous
            .as_ref()
            .is_some_and(|p| p.source_page.checked_add(1) == Some(source_page));
        if !adjacent {
            *self = Self::default();
        }
        let mut result = PageObservation {
            source_page,
            boundary: self.previous.as_ref().map(|_| PageBoundary::SourcePage),
            relations: Vec::new(),
        };
        let mut summary = Summary {
            source_page,
            paper: meta.size,
            margins: Margins::default(),
            first: None,
            last: None,
        };
        if self
            .previous
            .as_ref()
            .is_some_and(|prior| !same_paper(prior.paper, meta.size))
        {
            self.heading_stack.fill(None);
        }
        let available = section.blocks.len() <= MAX_BLOCKS
            && !page.diagnostics.iter().any(|d| {
                matches!(
                    d.reason,
                    Reason::UnsupportedStructure | Reason::PartialStructure | Reason::MissingImage
                )
            })
            && !section.blocks.iter().any(
                |block| matches!(&block.block, Block::Image(f) if f.placement.bounds.is_none()),
            );
        if available {
            for (index, block) in section.blocks.iter().enumerate() {
                if matches!(block.block, Block::Unknown(_)) {
                    continue;
                }
                let at = reference(index);
                let Some(edge) = edge(page, at, &block.block, block.confidence) else {
                    continue;
                };
                if summary.add_margin(page, &edge, &block.block) {
                    continue;
                }
                if let Block::Heading { level, .. } = block.block {
                    self.heading(at, level, &mut result);
                    if summary.first.is_none() && level == HeadingLevel::One {
                        result.boundary = Some(PageBoundary::LeadingHeading);
                    }
                }
                if summary.first.is_none() {
                    summary.first = Some(edge);
                } else {
                    summary.last = Some(edge);
                }
            }
        }
        if !available {
            self.heading_stack.fill(None);
        }
        if let Some(previous) = self.previous.take() {
            if same_paper(previous.paper, summary.paper) {
                compare_boundary(&previous, &summary, &mut result.relations);
                if let Some(older) = &self.older_margins {
                    repeated_margins(
                        older,
                        &previous.margins,
                        &summary.margins,
                        &mut result.relations,
                    );
                }
                self.older_margins = Some(previous.margins);
            } else {
                result.boundary = Some(PageBoundary::NewPaper);
                self.older_margins = None;
            }
        }
        self.previous = Some(summary);
        Some(result)
    }

    fn heading(&mut self, at: BlockLocation, level: HeadingLevel, out: &mut PageObservation) {
        let index = match level {
            HeadingLevel::One => 0,
            HeadingLevel::Two => 1,
            HeadingLevel::Three => 2,
            HeadingLevel::Four => 3,
            HeadingLevel::Five => 4,
            HeadingLevel::Six => 5,
        };
        if let Some(parent) = self.heading_stack[..index].iter().rev().flatten().next() {
            out.relations.push(Relation {
                from: *parent,
                to: at,
                kind: RelationKind::HeadingParent,
            });
        }
        self.heading_stack[index..].fill(None);
        self.heading_stack[index] = Some(at);
    }
}

impl Summary {
    fn add_margin(&mut self, doc: &Document, edge: &Edge, block: &Block) -> bool {
        let (Block::Paragraph(paragraph) | Block::Heading { paragraph, .. }) = block else {
            return false;
        };
        let [line] = paragraph.lines.as_slice() else {
            return false;
        };
        let label = line_label(line);
        if label.is_empty() || label.chars().count() >= LABEL_LIMIT {
            return false;
        }
        let number = label.parse::<usize>().ok().filter(|n| *n > 0);
        let (slot, extreme) = if edge.bounds.y1 <= self.paper.height * 0.09 {
            (
                &mut self.margins.header,
                edge.bounds.y1 <= self.paper.height * 0.05,
            )
        } else if edge.bounds.y0 >= self.paper.height * 0.91 {
            (
                &mut self.margins.footer,
                edge.bounds.y0 >= self.paper.height * 0.95,
            )
        } else {
            return false;
        };
        let EdgeKind::Paragraph(style) = &edge.kind else {
            return false;
        };
        let label_is_margin = number.is_some()
            || extreme
                && edge.bounds.width() < self.paper.width * 0.55
                && style.size.is_some_and(|size| size <= 11.0);
        if slot.is_some()
            || !label_is_margin
            || edge.bounds.x0 < 0.0
            || edge.bounds.x1 > doc.pages[0].size.width
        {
            return false;
        }
        *slot = Some(Margin {
            block: edge.block,
            bounds: edge.bounds,
            label,
            number,
        });
        true
    }
}

fn same_paper(a: Size, b: Size) -> bool {
    (a.width - b.width).abs() <= 2.0 && (a.height - b.height).abs() <= 2.0
}

fn compare_boundary(previous: &Summary, next: &Summary, output: &mut Vec<Relation>) {
    let (Some(a), Some(b)) = (
        previous.last.as_ref().or(previous.first.as_ref()),
        next.first.as_ref(),
    ) else {
        return;
    };
    if a.bounds.y1 < previous.paper.height * 0.80 || b.bounds.y0 > next.paper.height * 0.20 {
        return;
    }
    let push = |output: &mut Vec<Relation>, kind| {
        output.push(Relation {
            from: a.block,
            to: b.block,
            kind,
        });
    };
    let aligned = (a.bounds.x0 - b.bounds.x0).abs() <= 3.0;
    match (&a.kind, &b.kind) {
        (EdgeKind::Paragraph(left), EdgeKind::Paragraph(right))
            if aligned && continues_text(left, right) =>
        {
            push(
                output,
                RelationKind::Continuation(ContinuationKind::Paragraph),
            );
        }
        (EdgeKind::Table(left), EdgeKind::Table(right))
            if aligned && matching_tables(left, right) =>
        {
            push(output, RelationKind::Continuation(ContinuationKind::Table));
            push(output, RelationKind::RepeatedTableHeader);
            if left
                .last_data
                .as_ref()
                .zip(right.first_data.as_ref())
                .is_some_and(|(l, r)| continued_cells(l, r))
            {
                push(
                    output,
                    RelationKind::TableRow {
                        from_row: left.last_row,
                        to_row: 1,
                    },
                );
            }
        }
        (EdgeKind::List { next, .. }, EdgeKind::List { start, .. }) if aligned && next == start => {
            push(output, RelationKind::OrderedList);
        }
        (EdgeKind::Figure, EdgeKind::Paragraph(caption))
            if caption.caption
                && (a.bounds.cx() - b.bounds.cx()).abs() <= a.bounds.width() * 0.20
                && b.bounds.width() <= a.bounds.width() * 1.3 =>
        {
            push(output, RelationKind::Caption);
        }
        _ => {}
    }
}

fn continues_text(left: &ParagraphEdge, right: &ParagraphEdge) -> bool {
    left.filled
        && left.family.is_some()
        && left.family == right.family
        && left
            .size
            .zip(right.size)
            .is_some_and(|(a, b)| (a - b).abs() <= a.min(b) * 0.08)
        && !left.caption
        && !right.caption
        && left.end.is_some_and(|ch| {
            !matches!(
                ch,
                '.' | '!' | '?' | '。' | '！' | '？' | ':' | '：' | ';' | '；'
            )
        })
        && right.start.is_some_and(|ch| {
            ch.is_ascii_lowercase()
                || matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}')
        })
}

fn matching_tables(a: &TableEdge, b: &TableEdge) -> bool {
    a.header == b.header
        && a.widths.len() == b.widths.len()
        && a.widths
            .iter()
            .zip(&b.widths)
            .all(|(l, r)| (l - r).abs() <= 1.5)
}

fn continued_cells(a: &[String], b: &[String]) -> bool {
    let (Some(key), Some(other)) = (a.first(), b.first()) else {
        return false;
    };
    key == other
        && !key.is_empty()
        && key.chars().any(|ch| ch.is_ascii_digit())
        && a[1..]
            .iter()
            .zip(&b[1..])
            .all(|(l, r)| l.is_empty() || r.is_empty())
        && a[1..].iter().any(|s| !s.is_empty())
        && b[1..].iter().any(|s| !s.is_empty())
}

fn repeated_margins(old: &Margins, prev: &Margins, current: &Margins, out: &mut Vec<Relation>) {
    for (left, middle, right, role) in [
        (
            &old.header,
            &prev.header,
            &current.header,
            RelationKind::RepeatedHeader,
        ),
        (
            &old.footer,
            &prev.footer,
            &current.footer,
            RelationKind::RepeatedFooter,
        ),
    ] {
        let (Some(left), Some(middle), Some(right)) = (left, middle, right) else {
            continue;
        };
        let aligns = |a: &Margin, b: &Margin| {
            (a.bounds.y0 - b.bounds.y0).abs() <= 3.0 && (a.bounds.cx() - b.bounds.cx()).abs() <= 5.0
        };
        if !aligns(left, middle) || !aligns(middle, right) {
            continue;
        }
        let kind = match (left.number, middle.number, right.number) {
            (Some(x), Some(y), Some(z))
                if x.checked_add(1) == Some(y) && y.checked_add(1) == Some(z) =>
            {
                RelationKind::PageNumber
            }
            (None, None, None) if left.label == middle.label && middle.label == right.label => role,
            _ => continue,
        };
        out.push(Relation {
            from: left.block,
            to: right.block,
            kind,
        });
        out.push(Relation {
            from: middle.block,
            to: right.block,
            kind,
        });
    }
}

fn edge(
    doc: &Document,
    block: BlockLocation,
    data: &Block,
    confidence: Confidence,
) -> Option<Edge> {
    let paragraph_edge =
        |p: &Paragraph| Some((paragraph_bounds(p)?, EdgeKind::Paragraph(text_edge(doc, p))));
    let (bounds, kind) = match data {
        Block::Paragraph(p) => paragraph_edge(p)?,
        Block::Heading { paragraph, .. } => {
            let (bounds, kind) = paragraph_edge(paragraph)?;
            // 頁緣段落可用相同字級證據。正文標題禁止參與續段。
            let kind = if bounds.y1 <= doc.pages[0].size.height * 0.05
                || bounds.y0 >= doc.pages[0].size.height * 0.95
            {
                kind
            } else {
                EdgeKind::Other
            };
            (bounds, kind)
        }
        Block::Table(table) => (
            grid::rect(table.bounds?),
            table_edge(table, confidence).map_or(EdgeKind::Other, EdgeKind::Table),
        ),
        Block::List(list) => {
            let bounds = list
                .items
                .iter()
                .flat_map(|item| &item.paragraphs)
                .filter_map(paragraph_bounds)
                .reduce(|a, b| a.union(&b))?;
            let kind = if let ListMarker::Ordered { start } = list.marker {
                EdgeKind::List {
                    start: start.get(),
                    next: start.get().checked_add(list.items.len())?,
                }
            } else {
                EdgeKind::Other
            };
            (bounds, kind)
        }
        Block::Image(image) => {
            let kind = if image.caption.is_none()
                && confidence == Confidence::Medium
                && !matches!(
                    image.placement.clip,
                    crate::document_ir::PlacementClip::Unsupported
                        | crate::document_ir::PlacementClip::OutsidePage
                ) {
                EdgeKind::Figure
            } else {
                EdgeKind::Other
            };
            (grid::rect(image.placement.bounds?), kind)
        }
        _ => return None,
    };
    Some(Edge {
        block,
        bounds,
        kind,
    })
}

fn paragraph_bounds(p: &Paragraph) -> Option<Rect> {
    p.lines
        .iter()
        .filter_map(|l| l.bounds.map(grid::rect))
        .reduce(|a, b| a.union(&b))
}

fn text_edge(doc: &Document, p: &Paragraph) -> ParagraphEdge {
    let first = p.lines.first().map_or_else(String::new, line_label);
    let last = p.lines.last().and_then(|l| {
        l.inlines.iter().rev().find_map(|inline| {
            if let Inline::Text(run) = inline {
                run.text.trim_end().chars().next_back()
            } else {
                None
            }
        })
    });
    let longest = p
        .lines
        .iter()
        .filter_map(|l| l.bounds.map(grid::rect))
        .map(|b| b.width())
        .fold(0.0, f32::max);
    let style = p
        .lines
        .first()
        .and_then(|line| {
            line.inlines
                .iter()
                .filter_map(|inline| {
                    if let Inline::Text(run) = inline {
                        Some(run)
                    } else {
                        None
                    }
                })
                .max_by_key(|run| run.glyphs.len())
        })
        .and_then(|run| doc.text_styles.get(run.style?.0));
    ParagraphEdge {
        size: style.and_then(|s| s.size),
        family: style
            .and_then(|s| doc.fonts.get(s.font?.0))
            .map(|f| f.family.chars().take(LABEL_LIMIT).collect()),
        start: first.chars().next(),
        end: last,
        filled: p.lines.len() >= 2
            && longest >= 50.0
            && p.lines
                .last()
                .and_then(|l| l.bounds)
                .is_some_and(|b| grid::rect(b).width() >= 0.86 * longest),
        caption: p.lines.len() == 1
            && ["圖", "図", "Figure ", "Fig. "].iter().any(|prefix| {
                first.strip_prefix(prefix).is_some_and(|tail| {
                    tail.trim_start()
                        .starts_with(|ch: char| ch.is_ascii_digit())
                })
            }),
    }
}

fn line_label(line: &TextLine) -> String {
    let flattened: String = line
        .inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Text(run) => Some(run.text.as_str()),
            Inline::InferredSpace => Some(" "),
            _ => None,
        })
        .flat_map(str::chars)
        .take(LABEL_LIMIT)
        .collect();
    flattened.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn table_edge(table: &Table, confidence: Confidence) -> Option<TableEdge> {
    let width = table.column_widths.len();
    if confidence != Confidence::High
        || !(2..=TABLE_COLUMNS).contains(&width)
        || table.rows.len() < 2
        || table.cells.len() > 512
    {
        return None;
    }
    let row = |index| {
        let mut fields = vec![String::new(); width];
        let mut count = 0;
        for cell in &table.cells {
            if !((cell.row..cell.row.checked_add(cell.row_span.get())?).contains(&index)) {
                continue;
            }
            if cell.row_span.get() != 1 || cell.column_span.get() != 1 {
                return None;
            }
            let content = match cell.contents.as_slice() {
                [child] => match &child.block {
                    Block::Paragraph(p) => {
                        let [line] = p.lines.as_slice() else {
                            return None;
                        };
                        line_label(line)
                    }
                    _ => return None,
                },
                [] => String::new(),
                _ => return None,
            };
            if content.chars().count() >= LABEL_LIMIT {
                return None;
            }
            *fields.get_mut(cell.column)? = content;
            count += 1;
        }
        (count == width).then_some(fields)
    };
    let header = row(0)?;
    if header.iter().any(|s| !s.chars().any(char::is_alphabetic)) {
        return None;
    }
    let last_row = table.rows.len() - 1;
    Some(TableEdge {
        widths: table.column_widths.clone(),
        header,
        first_data: row(1),
        last_data: row(last_row),
        last_row,
    })
}
