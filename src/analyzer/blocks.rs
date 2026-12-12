use super::lines::{Analysis, Line};
use crate::document_ir::{
    Block, Confidence, Diagnostic, HeadingLevel, List, ListItem, ListMarker, LocatedBlock,
    Paragraph, Reason, Severity, SourceRef, SourceSpan, Stage,
};
use std::collections::VecDeque;
use std::num::NonZeroUsize;

#[derive(Clone, Copy)]
struct Marker<'a> {
    text: &'a str,
    kind: ListMarker,
}

struct ListPlan {
    kind: ListMarker,
    starts: Vec<usize>,
    count: usize,
    last_y: f32,
}

pub(super) fn classify(analysis: Analysis) -> (Vec<LocatedBlock>, Vec<Diagnostic>) {
    let Analysis { lines, body_size } = analysis;
    let width = lines
        .iter()
        .map(|line| line.right - line.left)
        .fold(0.0, f32::max);
    let mut output = Vec::new();
    let mut diagnostics = vec![Diagnostic {
        source: Some(SourceRef {
            page: 0,
            bounds: None,
            span: SourceSpan::Page,
        }),
        stage: Stage::Analysis,
        severity: Severity::Info,
        reason: Reason::InferredStructure,
        fallback: None,
        detail: Some(format!("依可見頁基線及水平位置重建 {} 行", lines.len())),
    }];
    let mut pending = VecDeque::from(lines);
    let mut previous_y = None;
    while let Some(line) = pending.pop_front() {
        let before = previous_y.map(|y| line.y - y);
        previous_y = Some(line.y);
        if let Some(plan) = list_plan(&line, &pending, body_size) {
            previous_y = Some(plan.last_y);
            let list = list(line, &mut pending, &plan);
            diagnostics.push(note(&list, "對齊且連續的清單標記"));
            output.push(list);
        } else if let Some(level) = heading(&line, before, pending.front(), body_size) {
            let mut sources = Vec::new();
            let paragraph = paragraph([line], &mut sources);
            let result = located(Block::Heading { level, paragraph }, sources);
            diagnostics.push(note(&result, "字級、字重及留白支持標題分類"));
            output.push(result);
        } else {
            let mut lines = vec![line];
            while let (Some(last), Some(next)) = (lines.last(), pending.front()) {
                if !same_paragraph(last, next, lines.len(), width, body_size)
                    || heading(next, Some(next.y - last.y), pending.get(1), body_size).is_some()
                {
                    break;
                }
                let Some(next) = pending.pop_front() else {
                    break;
                };
                previous_y = Some(next.y);
                lines.push(next);
            }
            let mut sources = Vec::new();
            let paragraph = paragraph(lines, &mut sources);
            output.push(located(Block::Paragraph(paragraph), sources));
        }
    }
    (output, diagnostics)
}

fn same_paragraph(a: &Line, b: &Line, count: usize, width: f32, em: f32) -> bool {
    let shift = b.left - a.left;
    let same_indent = shift.abs() <= em * 0.45;
    let first_line_indent = count == 1 && (-(em * 1.9)..-(em * 0.45)).contains(&shift);
    let terminal = a
        .text
        .trim_end()
        .ends_with(['。', '！', '？', '.', '!', '?']);
    b.y - a.y <= em * 1.65
        && (same_indent || first_line_indent)
        && a.size.max(b.size) <= 1.19 * a.size.min(b.size)
        && !(terminal && a.right - a.left < width * 0.72)
        && marker(b).is_none()
}

fn heading(line: &Line, before: Option<f32>, next: Option<&Line>, em: f32) -> Option<HeadingLevel> {
    let text = line.text.trim();
    let ratio = line.size / em;
    if text.is_empty()
        || text.chars().count() > 80
        || marker(line).is_some()
        || text.ends_with(['。', '！', '？', '.', '!', '?'])
        || before.is_some_and(|gap| gap < em * 1.05)
        || next.is_some_and(|next| next.y - line.y < em * 1.05)
    {
        return None;
    }
    if ratio >= 1.6 {
        Some(HeadingLevel::One)
    } else if ratio >= 1.33 || ratio >= 1.24 && line.bold {
        Some(HeadingLevel::Two)
    } else {
        None
    }
}

fn marker(line: &Line) -> Option<Marker<'_>> {
    let (text, body) = line.text.trim_start().split_once(char::is_whitespace)?;
    if body.trim().is_empty() {
        return None;
    }
    let kind = if matches!(text, "•" | "●" | "◦" | "▪" | "‣" | "-" | "–") {
        ListMarker::Unordered
    } else {
        let digits = text.strip_suffix(['.', ')', '、'])?;
        let digits = digits.strip_prefix('(').unwrap_or(digits);
        if digits.len() > 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        ListMarker::Ordered {
            start: digits.parse::<NonZeroUsize>().ok()?,
        }
    };
    Some(Marker { text, kind })
}

fn matches_successor(a: Marker<'_>, b: Marker<'_>) -> bool {
    match (a.kind, b.kind) {
        (ListMarker::Unordered, ListMarker::Unordered) => a.text == b.text,
        (ListMarker::Ordered { start: a }, ListMarker::Ordered { start: b }) => {
            a.get() + 1 == b.get()
        }
        _ => false,
    }
}

fn continuation(line: &Line, next: &Line, em: f32) -> bool {
    marker(next).is_none()
        && line.content_left.is_some_and(|left| {
            left - line.left >= em * 0.35 && (left - next.left).abs() <= em * 0.4
        })
        && next.y - line.y <= em * 1.55
        && next.size.max(line.size) <= next.size.min(line.size) * 1.19
}

fn list_plan(first: &Line, pending: &VecDeque<Line>, em: f32) -> Option<ListPlan> {
    let first_marker = marker(first)?;
    // 單獨標記保留在普通段落。先確認整組的範圍，再移動文字行。
    let mut starts = vec![0];
    let mut current = first;
    let mut last_y = first.y;
    let mut count = 1;
    for (offset, line) in pending.iter().enumerate() {
        let is_next = marker(current)
            .zip(marker(line))
            .is_some_and(|(a, b)| matches_successor(a, b) && aligned_markers(current, line, em));
        if is_next {
            starts.push(offset + 1);
            current = line;
        } else if !continuation(current, line, em) || line.y - last_y > em * 1.55 {
            break;
        }
        count += 1;
        last_y = line.y;
    }
    (starts.len() >= 2).then_some(ListPlan {
        kind: first_marker.kind,
        starts,
        count,
        last_y,
    })
}

fn list(first: Line, pending: &mut VecDeque<Line>, plan: &ListPlan) -> LocatedBlock {
    let mut output = List {
        marker: plan.kind,
        items: Vec::new(),
    };
    let mut context = Vec::new();
    let mut lines = std::iter::once(first)
        .chain(pending.drain(..plan.count - 1))
        .peekable();
    let ends = plan.starts.iter().copied().skip(1).chain([plan.count]);
    for (start, end) in plan.starts.iter().copied().zip(ends) {
        let marker_text = lines
            .peek()
            .and_then(marker)
            .map(|marker| marker.text.into());
        output.items.push(ListItem {
            depth: 0,
            marker_text,
            paragraphs: vec![paragraph(lines.by_ref().take(end - start), &mut context)],
        });
    }
    located(Block::List(output), context)
}

fn aligned_markers(a: &Line, b: &Line, em: f32) -> bool {
    (a.left - b.left).abs() <= em * 0.45
        && b.y - a.y <= em * 3.05
        && a.content_left
            .zip(b.content_left)
            .is_some_and(|(x, y)| (x - y).abs() <= em * 0.65)
}

fn paragraph(lines: impl IntoIterator<Item = Line>, sources: &mut Vec<SourceRef>) -> Paragraph {
    Paragraph {
        style: None,
        lines: lines
            .into_iter()
            .map(|line| {
                sources.extend(line.sources);
                line.ir
            })
            .collect(),
    }
}

fn located(block: Block, sources: Vec<SourceRef>) -> LocatedBlock {
    LocatedBlock {
        block,
        sources,
        confidence: Confidence::Medium,
    }
}

fn note(block: &LocatedBlock, detail: &str) -> Diagnostic {
    Diagnostic {
        source: block.sources.first().cloned(),
        stage: Stage::Analysis,
        severity: Severity::Info,
        reason: Reason::InferredStructure,
        fallback: None,
        detail: Some(detail.into()),
    }
}
