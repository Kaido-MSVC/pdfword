//! 從 PDF 逐頁產生文字 IR 摘要，或以 `--lines` 輸出文本及來源範圍。

use pdfword::analyzer::{CrossPageAnalysis, PageObservation};
use pdfword::document_ir::{Block, Document, Inline, LocatedBlock, Paragraph, SourceSpan};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
enum Report {
    Summary,
    Lines,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let usage = "用法：analyze <輸入.pdf> <project|analyze|stream> [--lines]";
    let input = args.next().ok_or(usage)?;
    let mode = args.next().ok_or(usage)?;
    let report = match args.next() {
        None => Report::Summary,
        Some(flag) if flag == "--lines" => Report::Lines,
        _ => return Err(usage.into()),
    };
    if args.next().is_some() {
        return Err(usage.into());
    }
    let streaming = mode == "stream";
    let mut cross_page = (mode != "project").then(CrossPageAnalysis::default);
    let project = match mode.to_str() {
        Some("project") => pdfword::ir_projection::from_raw_page,
        Some("analyze" | "stream") => pdfword::analyzer::analyze_page,
        _ => return Err(usage.into()),
    };
    let start = Instant::now();
    let dll_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium");
    pdfword::extract::init(&dll_dir)?;
    let cancel = AtomicBool::new(false);
    let mut pages = Vec::new();
    let mut analysis_time = Duration::ZERO;
    let mut error = None;
    let extraction =
        pdfword::extract::for_each_raw_page(Path::new(&input), &cancel, |page, _, _| {
            let start = Instant::now();
            let result = project(page).map(|doc| {
                let observation = cross_page
                    .as_mut()
                    .and_then(|analysis| analysis.observe(&doc));
                (doc, observation)
            });
            analysis_time += start.elapsed();
            match result {
                Ok((doc, observation)) => {
                    let page = page_report(&doc, report, observation.as_ref());
                    if streaming {
                        println!("{page}");
                    } else {
                        pages.push(page);
                    }
                }
                Err(cause) => {
                    error = Some(cause);
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
    if let Some(cause) = error {
        return Err(cause.into());
    }
    extraction?;
    println!(
        "{}",
        json!({"summary": streaming, "pages": pages, "elapsed_ms": start.elapsed().as_secs_f64() * 1000.0,
        "analysis_ms": analysis_time.as_secs_f64() * 1000.0})
    );
    Ok(())
}

fn page_report(doc: &Document, report: Report, observation: Option<&PageObservation>) -> Value {
    let blocks: Vec<_> = doc.sections[0]
        .blocks
        .iter()
        .map(|block| block_report(block, report))
        .collect();
    json!({
        "source_page": doc.pages[0].source_index,
        "glyph_count": doc.pages[0].glyph_count,
        "assets": doc.assets.len(),
        "paragraph_styles": doc.paragraph_styles.len(),
        "observation": observation.map(|o| json!({
            "boundary": o.boundary.map(|boundary| format!("{boundary:?}")),
            "relations": o.relations.iter().map(|r| json!({
                "from": [r.from.source_page,r.from.block], "to": [r.to.source_page,r.to.block],
                "kind": format!("{:?}",r.kind),
            })).collect::<Vec<_>>()
        })),
        "blocks": blocks,
        "diagnostics": doc.diagnostics.iter().map(|d| json!({"stage": format!("{:?}", d.stage),
            "reason": format!("{:?}", d.reason), "detail": d.detail})).collect::<Vec<_>>()
    })
}

fn block_report(block: &LocatedBlock, report: Report) -> Value {
    if let Block::Table(table) = &block.block {
        let cells: Vec<_> = table.cells.iter().map(|cell| json!({
            "row": cell.row, "column": cell.column, "row_span": cell.row_span,
            "column_span": cell.column_span,
            "blocks": cell.contents.iter().map(|child| block_report(child, report)).collect::<Vec<_>>()
        })).collect();
        let count = cells
            .iter()
            .flat_map(|cell| cell["blocks"].as_array().into_iter().flatten())
            .filter_map(|child| child["line_count"].as_u64())
            .sum::<u64>();
        return json!({"kind": "table", "confidence": format!("{:?}", block.confidence),
            "line_count": count, "rows": table.rows.len(), "columns": table.column_widths.len(), "cells": cells});
    }
    let (kind, paragraphs) = match &block.block {
        Block::Paragraph(p) => ("paragraph", vec![p]),
        Block::Heading { paragraph, .. } => ("heading", vec![paragraph]),
        Block::List(list) => (
            "list",
            list.items
                .iter()
                .flat_map(|item| &item.paragraphs)
                .collect(),
        ),
        Block::Unknown(unknown) => ("unknown", unknown.text.iter().collect()),
        Block::Image(figure) => ("image", figure.caption.iter().collect()),
        Block::PageBreak => ("page-break", Vec::new()),
        Block::Table(_) => ("table", Vec::new()),
    };
    let count: usize = paragraphs.iter().map(|p| p.lines.len()).sum();
    let image = match &block.block {
        Block::Image(figure) => Some(json!({"asset": figure.placement.asset.0,
            "caption": figure.caption.is_some(), "clip": format!("{:?}", figure.placement.clip)})),
        _ => None,
    };
    json!({"kind": kind, "confidence": format!("{:?}", block.confidence), "line_count": count,
        "image": image,
        "paragraphs": matches!(report, Report::Lines).then(|| paragraphs.into_iter().map(paragraph_report).collect::<Vec<_>>())})
}

fn paragraph_report(paragraph: &Paragraph) -> Vec<Value> {
    paragraph
        .lines
        .iter()
        .map(|line| {
            let mut text = String::new();
            let mut spans = Vec::new();
            let mut inline_assets = Vec::new();
            for inline in &line.inlines {
                match inline {
                    Inline::Text(run) => {
                        text.push_str(&run.text);
                        if let Some(SourceSpan::Glyphs(range)) =
                            run.source.as_ref().map(|source| &source.span)
                        {
                            spans.push([range.start, range.end]);
                        }
                    }
                    Inline::InferredSpace => text.push(' '),
                    Inline::Image(image) => inline_assets.push(image.asset.0),
                    _ => {}
                }
            }
            json!({"text": text, "source_spans": spans, "inline_assets": inline_assets,
            "baseline": line.baseline.map(|points| points.map(|p| [p.x, p.y]))})
        })
        .collect()
}
