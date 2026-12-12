mod common;

use pdfword::analyzer::analyze_page;
use pdfword::document_ir::{
    Alpha, Block, Bounds, Confidence, Document, ImagePlacement, Inline, Paragraph, Point,
    SourceSpan,
};
use pdfword::extract::{ExtractError, extract_document, for_each_raw_page};
use pdfword::ir_projection::{from_legacy_layouts, from_raw_page};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, PartialEq)]
struct GlyphSnapshot<'a> {
    text: &'a str,
    unicode: Option<u32>,
    generated: Option<bool>,
    origin: Option<Point>,
    bounds: Option<Bounds>,
    style: Option<&'a pdfword::document_ir::TextStyle>,
}

fn text_paragraphs(block: &Block) -> Vec<&Paragraph> {
    match block {
        Block::Paragraph(p) | Block::Heading { paragraph: p, .. } => vec![p],
        Block::List(list) => list
            .items
            .iter()
            .flat_map(|item| &item.paragraphs)
            .collect(),
        Block::Unknown(block) => block.text.iter().collect(),
        Block::Image(figure) => figure.caption.iter().collect(),
        Block::Table(table) => table
            .cells
            .iter()
            .flat_map(|cell| &cell.contents)
            .flat_map(|child| text_paragraphs(&child.block))
            .collect(),
        Block::PageBreak => Vec::new(),
    }
}

fn glyph_snapshots(doc: &Document) -> Vec<GlyphSnapshot<'_>> {
    let mut found = Vec::new();
    for p in doc.sections[0]
        .blocks
        .iter()
        .flat_map(|block| text_paragraphs(&block.block))
    {
        for inline in p.lines.iter().flat_map(|line| &line.inlines) {
            let Inline::Text(run) = inline else { continue };
            let Some(SourceSpan::Glyphs(range)) = run.source.as_ref().map(|s| &s.span) else {
                panic!("來源文字應保留字形範圍");
            };
            found.extend(range.clone().zip(&run.glyphs).map(|(index, glyph)| {
                (
                    index,
                    GlyphSnapshot {
                        text: &run.text[glyph.bytes.clone()],
                        unicode: glyph.unicode_value,
                        generated: glyph.generated,
                        origin: glyph.origin,
                        bounds: glyph.bounds,
                        style: run.style.map(|id| &doc.text_styles[id.0]),
                    },
                )
            }));
        }
    }
    found.sort_unstable_by_key(|(index, _)| *index);
    assert_eq!(
        found.len(),
        doc.pages[0].glyph_count.expect("原始頁已知字形數")
    );
    found
        .into_iter()
        .enumerate()
        .map(|(expected, (actual, glyph))| {
            assert_eq!(actual, expected, "來源索引不可重複或遺漏");
            glyph
        })
        .collect()
}

#[test]
fn analyzer_preserves_historical_glyphs_and_assets() {
    let Some(directory) = std::env::var_os("PDFWORD_PHASE0_SYNTHETIC") else {
        assert!(
            std::env::var_os("PDFWORD_REQUIRE_PDFIUM").is_none(),
            "完整驗收需要 Phase 0 合成資料"
        );
        return;
    };
    if !common::init_pdfium("analyzer_preserves_historical_glyphs_and_assets") {
        return;
    }
    let synthetic = std::path::Path::new(&directory);
    let phase0 = synthetic.parent().expect("應有 Phase 0 證據目錄");
    let manifest =
        std::fs::read_to_string(phase0.join("evidence/comparison.json")).expect("應有樣本清單");
    let corpus: Vec<serde_json::Value> =
        serde_json::from_str(&manifest).expect("樣本清單須為 JSON");
    let mut cases = vec![("image-matrices", synthetic.join("image-matrices.pdf"))];
    for entry in &corpus {
        if !entry["docx_xml"].is_null() {
            let id = entry["id"].as_str().expect("樣本應有識別碼");
            let folder = if id.starts_with("real-") {
                "pdf-test"
            } else {
                "tests/fixtures"
            };
            cases.push((
                id,
                common::root()
                    .join(folder)
                    .join(entry["name"].as_str().expect("樣本應有檔名")),
            ));
        }
    }
    assert_eq!(cases.len(), 12);
    for (id, path) in cases {
        check_analyzer_preservation(id, &path);
    }
}

fn check_analyzer_preservation(id: &str, path: &std::path::Path) {
    let cancel = AtomicBool::new(false);
    let mut baseline = Vec::new();
    for_each_raw_page(path, &cancel, |raw, _, _| {
        baseline.push(from_raw_page(raw).expect("Phase 2 轉接須通過驗證"));
    })
    .expect("應可重現 Phase 2 基準");
    for_each_raw_page(path, &cancel, |raw, done, total| {
        let previous = &baseline[done - 1];
        let next = analyze_page(raw).expect("分析產物須通過 IR 驗證");
        assert_eq!(total, baseline.len(), "{id}");
        assert_eq!(
            glyph_snapshots(&next),
            glyph_snapshots(previous),
            "{id} 第 {done} 頁"
        );
        assert_eq!(next.fonts, previous.fonts, "{id} 第 {done} 頁字型");
        assert_eq!(
            next.assets.len(),
            previous.assets.len(),
            "{id} 第 {done} 頁素材數"
        );
        for (a, b) in next.assets.iter().zip(&previous.assets) {
            assert_eq!(a.bytes, b.bytes, "{id} 第 {done} 頁影像");
            assert_eq!(a.alpha, b.alpha, "{id} 第 {done} 頁透明度");
        }
        assert_eq!(
            objects(previous),
            objects(&next),
            "{id} 第 {done} 頁物件來源與放置"
        );
        println!(
            "{id} 第 {done} 頁，核對 {} 字形及 {} 張圖片",
            next.pages[0].glyph_count.unwrap_or_default(),
            next.assets.len()
        );
    })
    .expect("應可執行逐頁分析");
}

fn objects(doc: &Document) -> Vec<(usize, Option<Bounds>, Option<Placement>)> {
    let blocks = &doc.sections[0].blocks;
    let mut entries: Vec<_> = blocks
        .iter()
        .filter_map(|block| {
            if let Block::Unknown(_) = block.block
                && let Some(source) = block.sources.first()
                && let SourceSpan::Objects(range) = &source.span
            {
                return Some((range.start, source.bounds, None));
            }
            None
        })
        .collect();
    for block in blocks {
        for image in placements(&block.block) {
            let source = doc.assets[image.asset.0]
                .source
                .as_ref()
                .expect("素材有來源");
            let SourceSpan::Objects(range) = &source.span else {
                panic!("圖片有物件索引")
            };
            entries.push((
                range.start,
                source.bounds,
                Some(Placement {
                    bounds: image.bounds,
                    corners: image.corners,
                    clip: image.clip,
                    opacity: image.opacity,
                }),
            ));
        }
    }
    entries.sort_by_key(|entry| entry.0);
    entries
}

fn placements(block: &Block) -> Vec<&ImagePlacement> {
    if let Block::Table(table) = block {
        return table
            .cells
            .iter()
            .flat_map(|cell| &cell.contents)
            .flat_map(|child| placements(&child.block))
            .collect();
    }
    if let Block::Image(figure) = block {
        return vec![&figure.placement];
    }
    text_paragraphs(block)
        .into_iter()
        .flat_map(|p| &p.lines)
        .flat_map(|line| &line.inlines)
        .filter_map(|inline| {
            if let Inline::Image(image) = inline {
                Some(image)
            } else {
                None
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct Placement {
    bounds: Option<Bounds>,
    corners: Option<[Point; 3]>,
    clip: pdfword::document_ir::PlacementClip,
    opacity: Option<f32>,
}

#[test]
fn analyzer_matches_text_fixture_and_two_column_order() {
    if !common::init_pdfium("analyzer_matches_text_fixture_and_two_column_order") {
        return;
    }
    let fixtures = common::root().join("tests/fixtures");
    let cancel = AtomicBool::new(false);
    for_each_raw_page(&fixtures.join("text.pdf"), &cancel, |raw, _, _| {
        let doc = analyze_page(raw).expect("單欄樣本須可分析");
        let blocks = &doc.sections[0].blocks;
        let headings: Vec<_> = blocks
            .iter()
            .filter_map(|block| match &block.block {
                Block::Heading { paragraph, .. } => Some(parsed_text(paragraph)),
                _ => None,
            })
            .collect();
        assert_eq!(headings, ["年度工作報告", "一、概述", "二、主要成果"]);
        let paragraphs: Vec<_> = blocks
            .iter()
            .filter_map(|block| match &block.block {
                Block::Paragraph(paragraph) => {
                    Some((parsed_text(paragraph), paragraph.lines.len()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(paragraphs.len(), 7);
        assert!(paragraphs[1].0.starts_with("本年度資訊部完成"));
        assert_eq!(paragraphs[1].1, 3);
        assert!(paragraphs[2].0.starts_with("The quick brown fox"));
        assert_eq!(paragraphs[2].1, 3);
        assert_eq!(paragraphs[6].0, "報告人：王小明");
    })
    .expect("應可擷取單欄樣本");
    for_each_raw_page(&fixtures.join("columns.pdf"), &cancel, |raw, _, _| {
        let doc = analyze_page(raw).expect("雙欄樣本須可重建");
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(blocks[0].block, Block::Heading { .. }));
        let lines: Vec<_> = blocks
            .iter()
            .flat_map(|block| text_paragraphs(&block.block))
            .map(parsed_text)
            .collect();
        assert!(lines.len() >= 4, "雙欄須重建多個文字區塊");
        let text = lines.join("\n");
        let left = text.find("【左欄開頭】").expect("須保留左欄");
        let right = text.find("【右欄內容】").expect("須保留右欄");
        let end = text.find("【右欄結尾】").expect("須保留右欄結尾");
        let last_left = text.find("資源回收時間調整").expect("須保留左欄末段");
        assert!(left < last_left && last_left < right && right < end);
    })
    .expect("應可擷取雙欄樣本");
}

#[test]
fn analyzer_reconstructs_vector_table_cell_text_spans_and_sources() {
    if !common::init_pdfium("analyzer_reconstructs_vector_table_cell_text_spans_and_sources") {
        return;
    }
    let input = common::root().join("tests/fixtures/table.pdf");
    for_each_raw_page(&input, &AtomicBool::new(false), |raw, _, _| {
        let doc = analyze_page(raw).expect("表格須建立有效 IR");
        let blocks = &doc.sections[0].blocks;
        let tables: Vec<_> = blocks
            .iter()
            .filter_map(|block| match &block.block {
                Block::Table(table) => Some((block, table)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tables.len(),
            1,
            "應辨識唯一表格，診斷 {:?}",
            doc.diagnostics
        );
        let (block, table) = tables[0];
        assert_eq!(
            (
                table.rows.len(),
                table.column_widths.len(),
                table.cells.len()
            ),
            (6, 5, 23)
        );
        let actual: Vec<_> = table
            .cells
            .iter()
            .map(|cell| {
                let text = cell
                    .contents
                    .iter()
                    .flat_map(|p| text_paragraphs(&p.block))
                    .map(parsed_text)
                    .collect::<String>();
                (
                    cell.row,
                    cell.column,
                    cell.row_span.get(),
                    cell.column_span.get(),
                    text,
                )
            })
            .collect();
        let expected = [
            (0, 0, 2, 1, "區域"),
            (0, 1, 1, 3, "月份"),
            (0, 4, 2, 1, "合計"),
            (1, 1, 1, 1, "七月"),
            (1, 2, 1, 1, "八月"),
            (1, 3, 1, 1, "九月"),
            (2, 0, 1, 1, "北區"),
            (2, 1, 1, 1, "120"),
            (2, 2, 1, 1, "135"),
            (2, 3, 1, 1, "128"),
            (2, 4, 1, 1, "383"),
            (3, 0, 1, 1, "中區"),
            (3, 1, 1, 1, "98"),
            (3, 2, 1, 1, "102"),
            (3, 3, 1, 1, "110"),
            (3, 4, 1, 1, "310"),
            (4, 0, 1, 1, "南區"),
            (4, 1, 1, 1, "87"),
            (4, 2, 1, 1, "91"),
            (4, 3, 1, 1, "95"),
            (4, 4, 1, 1, "273"),
            (5, 0, 1, 4, "總計"),
            (5, 4, 1, 1, "966"),
        ];
        assert!(
            actual
                .iter()
                .map(|(r, c, rs, cs, t)| (*r, *c, *rs, *cs, t.as_str()))
                .eq(expected),
            "所有錨點、跨度及文字須符合 HTML：{actual:?}"
        );
        assert!(
            block
                .sources
                .iter()
                .any(|s| matches!(s.span, SourceSpan::Objects(_)))
        );
        assert_eq!(glyph_snapshots(&doc).len(), 138);
        let shaded = table
            .cells
            .iter()
            .filter(|cell| cell.shading == Some([221, 228, 240, 255]))
            .count();
        assert_eq!(shaded, 6, "六個標題格應保留各自的底色");
    })
    .expect("應可擷取向量表格");
}

fn parsed_text(paragraph: &Paragraph) -> String {
    paragraph
        .lines
        .iter()
        .flat_map(|line| &line.inlines)
        .filter_map(|inline| match inline {
            Inline::Text(run) => Some(run.text.as_str()),
            Inline::InferredSpace => Some(" "),
            _ => None,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

#[test]
fn raw_table_keeps_geometry_font_and_object_provenance() {
    if !common::init_pdfium("raw_table_keeps_geometry_font_and_object_provenance") {
        return;
    }
    let input = common::root().join("tests/fixtures/table.pdf");
    for_each_raw_page(&input, &AtomicBool::new(false), |page, _, _| {
        let filled: Vec<_> = page
            .objects
            .iter()
            .enumerate()
            .filter_map(|(index, object)| {
                use pdfword::raw_page::{FillRule, RawObject};
                match object {
                    RawObject::Path(path)
                        if path.fill_rule.is_some_and(|fill| fill != FillRule::None) =>
                    {
                        Some(index)
                    }
                    _ => None,
                }
            })
            .collect();
        let ir = from_raw_page(page).expect("表格原始頁可投影");
        let blocks = &ir.sections[0].blocks;
        let Block::Unknown(text) = &blocks[0].block else {
            panic!("應保留未分類文字")
        };
        assert_eq!(blocks[0].confidence, Confidence::Low);
        let line = &text.text.as_ref().expect("保留文字降級").lines[0];
        let runs: Vec<_> = line
            .inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Text(run) => Some(run),
                _ => None,
            })
            .collect();
        let complete: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert!(complete.contains("第三季銷售統計表"));
        let (first, byte) = runs
            .iter()
            .find_map(|run| run.text.find('第').map(|byte| (run, byte)))
            .expect("應保留標題首字");
        assert!(first.glyphs.len() > 1, "連續同樣式的字形應合併");
        let glyph = first
            .glyphs
            .iter()
            .find(|glyph| glyph.bytes.start == byte)
            .expect("應能從文字位元組追溯首字");
        assert_eq!(&first.text[glyph.bytes.clone()], "第");
        let style = &ir.text_styles[first.style.expect("應保留字型樣式").0];
        assert!(style.size.is_some_and(|size| size > 0.0));
        assert_ne!(ir.fonts[style.font.expect("應有字型").0].family, "");
        let Point { x, y } = glyph.origin.expect("應保留可見頁面原點");
        assert!((62.9..63.1).contains(&x) && (88.4..88.6).contains(&y));
        assert!(matches!(
            first.source.as_ref().map(|source| &source.span),
            Some(SourceSpan::Glyphs(_))
        ));

        let mut rects: Vec<_> = filled
            .into_iter()
            .map(|index| {
                let block = &blocks[index + 1];
                assert!(matches!(block.block, Block::Unknown(_)));
                let source = &block.sources[0];
                assert_eq!(source.span, SourceSpan::Objects(index..index + 1));
                let b = source.bounds.expect("應保留矩形座標");
                format!(
                    "{:.2},{:.2},{:.2},{:.2}",
                    b.min.x, b.min.y, b.max.x, b.max.y
                )
            })
            .collect();
        rects.sort_unstable();
        assert_eq!(
            rects,
            include_str!("fixtures/src/table-rectangles.csv")
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
        );
        assert_eq!(rects.len(), 70);
    })
    .expect("應可逐頁擷取表格");
}

#[test]
fn legacy_projection_keeps_order_and_merged_cells() {
    if !common::init_pdfium("legacy_projection_keeps_order_and_merged_cells") {
        return;
    }
    let input = common::root().join("tests/fixtures/table.pdf");
    let raw = extract_document(&input, &AtomicBool::new(false), |_, _| {}).expect("應可擷取表格");
    let body = pdfword::layout::body_size(&raw.pages);
    let layouts = raw
        .pages
        .iter()
        .map(|page| pdfword::layout::analyze(page, body));
    let ir = from_legacy_layouts(layouts).expect("既有版面應可轉接");
    let blocks = &ir.sections[0].blocks;
    assert!(matches!(blocks[0].block, Block::Heading { .. }));
    assert!(matches!(
        blocks.last().expect("應有後續正文").block,
        Block::Paragraph(_)
    ));
    let table = blocks
        .iter()
        .find_map(|b| match &b.block {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .expect("IR 應有原生表格");
    assert_eq!(
        (
            table.rows.len(),
            table.column_widths.len(),
            table.cells.len()
        ),
        (6, 5, 23)
    );
    let spans: Vec<_> = table
        .cells
        .iter()
        .filter(|c| c.row_span.get() > 1 || c.column_span.get() > 1)
        .map(|c| (c.row, c.column, c.row_span.get(), c.column_span.get()))
        .collect();
    assert_eq!(
        spans,
        [(0, 0, 2, 1), (0, 1, 1, 3), (0, 4, 2, 1), (5, 0, 1, 4)]
    );
    let totals = table
        .cells
        .iter()
        .filter(|cell| cell.column == 4 && cell.row >= 2)
        .flat_map(|cell| &cell.contents)
        .filter_map(|block| match &block.block {
            Block::Paragraph(p) => Some(p),
            _ => None,
        })
        .flat_map(|paragraph| &paragraph.lines)
        .flat_map(|line| &line.inlines)
        .filter_map(|inline| match inline {
            Inline::Text(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(totals, ["383", "310", "273", "966"]);
}

#[test]
fn raw_images_keep_matrix_and_alpha() {
    let Some(directory) = std::env::var_os("PDFWORD_PHASE0_SYNTHETIC") else {
        println!("未設定 PDFWORD_PHASE0_SYNTHETIC，未執行 Phase 0 的透明度樣本");
        return;
    };
    if !common::init_pdfium("raw_images_keep_matrix_and_alpha") {
        return;
    }
    let input = std::path::Path::new(&directory).join("image-matrices.pdf");
    for_each_raw_page(&input, &AtomicBool::new(false), |page, _, _| {
        let ir = from_raw_page(page).expect("應可投影影像");
        assert_eq!(ir.assets.len(), 5);
        assert_eq!(
            ir.assets
                .iter()
                .map(|asset| asset.source_size)
                .collect::<Vec<_>>(),
            [Some((40, 20)); 4]
                .into_iter()
                .chain([Some((4, 2))])
                .collect::<Vec<_>>()
        );
        let masked = &ir.assets[3];
        assert_eq!(masked.alpha, Alpha::Preserved);
        let png = image::load_from_memory(&masked.bytes)
            .expect("應可解碼 IR 素材")
            .into_rgba8();
        assert_eq!(png.dimensions(), (40, 20));
        assert_eq!((png.get_pixel(0, 0)[3], png.get_pixel(39, 0)[3]), (0, 255));
        let placements: Vec<_> = ir.sections[0]
            .blocks
            .iter()
            .filter_map(|b| match &b.block {
                Block::Image(figure) => Some(&figure.placement),
                _ => None,
            })
            .collect();
        assert_eq!(placements.len(), 5);
        let [a, b, c] = placements[2].corners.expect("應保留鏡射矩陣");
        assert!(a.x > b.x && a.y < c.y);
    })
    .expect("應可擷取影像測試文件");
}

#[test]
fn projection_consumes_one_page_at_a_time_and_can_cancel() {
    let Some(directory) = std::env::var_os("PDFWORD_PHASE0_SYNTHETIC") else {
        println!("未設定 PDFWORD_PHASE0_SYNTHETIC，未執行 Phase 0 的跨頁樣本");
        return;
    };
    if !common::init_pdfium("projection_consumes_one_page_at_a_time_and_can_cancel") {
        return;
    }
    let input = std::path::Path::new(&directory).join("continuation.pdf");
    let cancel = AtomicBool::new(false);
    let mut indices = Vec::new();
    let result = for_each_raw_page(&input, &cancel, |raw, done, total| {
        assert!(total > 1);
        let ir = from_raw_page(raw).expect("各頁片段可獨立驗證");
        assert_eq!(ir.pages.len(), 1);
        assert_eq!(ir.pages[0].source_index + 1, done);
        indices.push(done);
        if done == 2 {
            // 對超過兩頁的來源，取消後不得發出第三次回呼。
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(result, Ok(()) | Err(ExtractError::Cancelled)));
    assert_eq!(indices, [1, 2]);

    let result = for_each_raw_page(&input, &cancel, |_, _, _| panic!("已取消，不應交付頁面"));
    assert!(matches!(result, Err(ExtractError::Cancelled)));
}

#[test]
fn historical_corpus_projects_all_pages_and_keeps_legacy_semantics() {
    let Some(directory) = std::env::var_os("PDFWORD_PHASE0_SYNTHETIC") else {
        println!("未設定 PDFWORD_PHASE0_SYNTHETIC，未執行 Phase 0 文件清單");
        return;
    };
    if !common::init_pdfium("historical_corpus_projects_all_pages_and_keeps_legacy_semantics") {
        return;
    }
    let phase0 = std::path::Path::new(&directory)
        .parent()
        .expect("應有 Phase 0 證據目錄");
    let manifest = std::fs::read_to_string(phase0.join("evidence/comparison.json"))
        .expect("應有 Phase 0 文件清單");
    let corpus: Vec<serde_json::Value> =
        serde_json::from_str(&manifest).expect("文件清單應為有效 JSON");
    let mut checked = 0;
    for case in &corpus {
        if case.get("docx_xml").is_none_or(serde_json::Value::is_null) {
            continue;
        }
        let id = case["id"].as_str().expect("應有樣本識別碼");
        let folder = if id.starts_with("real-") {
            "pdf-test"
        } else {
            "tests/fixtures"
        };
        let path = common::root()
            .join(folder)
            .join(case["name"].as_str().expect("應有樣本名稱"));
        let old =
            extract_document(&path, &AtomicBool::new(false), |_, _| {}).expect("歷史樣本應可擷取");
        let body = pdfword::layout::body_size(&old.pages);
        let headers = pdfword::layout::running_lines(&old.pages);
        let layouts = old
            .pages
            .iter()
            .map(|p| pdfword::layout::analyze_with(p, body, &headers));
        let ir = from_legacy_layouts(layouts)
            .unwrap_or_else(|error| panic!("{id} 的既有版面投影失敗：{error}"));
        assert_eq!(ir.pages.len(), old.pages.len(), "{id}");
        let mut pages = 0;
        for_each_raw_page(&path, &AtomicBool::new(false), |page, done, total| {
            let ir = from_raw_page(page)
                .unwrap_or_else(|error| panic!("{id} 第 {done} 頁投影失敗：{error}"));
            assert_eq!(ir.pages[0].source_index + 1, done, "{id}");
            assert_eq!(old.pages.len(), total, "{id}");
            pages += 1;
        })
        .unwrap_or_else(|error| panic!("{id} 的逐頁擷取失敗：{error}"));
        assert_eq!(pages, old.pages.len(), "{id}");
        checked += 1;
    }
    assert_eq!(checked, 11);
}

#[test]
fn extracted_rectangular_clip_rotation_and_opacity_match_pdf() {
    use pdfword::document_ir::PlacementClip;
    use std::io::Write;

    if !common::init_pdfium("extracted_rectangular_clip_rotation_and_opacity_match_pdf") {
        return;
    }
    let input =
        std::env::temp_dir().join(format!("pdfword-phase5-images-{}.pdf", std::process::id()));
    let stream = b"q 30 10 20 20 re W n 40 0 0 20 10 10 cm /Im Do Q
                    q 0 20 -10 0 100 30 cm /Im Do Q
                    q /Fade gs 10 0 0 10 110 50 cm /Im Do Q
                    q 140 10 m 150 10 l 150 20 l h W n 10 0 0 10 140 10 cm /Im Do Q";
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R
                  /Resources << /XObject << /Im 5 0 R >> /ExtGState << /Fade << /ca 0.5 >> >> >> >>";
    let contents = [
        format!(
            "<< /Length {} >>
stream
",
            stream.len()
        )
        .as_bytes(),
        stream,
        b"
endstream",
    ]
    .concat();
    let bitmap = b"<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB
                    /BitsPerComponent 8 /Length 12 >>
stream
abcdefghijkl
endstream";
    let pdf = make_test_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &contents,
        bitmap,
    ]);
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&input)
        .expect("要建立新的合成 PDF");
    file.write_all(&pdf).expect("應可寫入合成 PDF");
    drop(file);
    let mut document = None;
    let result = for_each_raw_page(&input, &AtomicBool::new(false), |page, _, _| {
        document = Some(from_raw_page(page).expect("矩形裁切須可投影"));
    });
    std::fs::remove_file(&input).expect("應可移除本測試的合成 PDF");
    result.expect("應可擷取合成 PDF");
    let doc = document.expect("應有一個來源頁");
    let [clipped, rotated, faded, triangle]: [&ImagePlacement; 4] = doc.sections[0]
        .blocks
        .iter()
        .flat_map(|block| placements(&block.block))
        .collect::<Vec<_>>()
        .try_into()
        .expect("應保留四張圖片");
    assert_eq!(
        clipped.clip,
        PlacementClip::Rectangle(Bounds {
            min: Point { x: 30., y: 70. },
            max: Point { x: 50., y: 90. },
        })
    );
    assert_eq!(
        rotated.corners,
        Some([
            Point { x: 90., y: 70. },
            Point { x: 90., y: 50. },
            Point { x: 100., y: 70. },
        ])
    );
    assert_eq!(triangle.clip, PlacementClip::Unsupported);
    let pixels = image::load_from_memory(&doc.assets[faded.asset.0].bytes)
        .expect("透明度樣本須可解碼")
        .into_rgba8();
    assert_eq!(pixels.dimensions(), (2, 2));
    assert!(
        pixels.pixels().all(|pixel| (127..=128).contains(&pixel[3])),
        "物件透明度須保留在點陣 alpha：{pixels:?}"
    );
    assert_eq!(faded.opacity, None);
}

fn make_test_pdf(objects: &[&[u8]]) -> Vec<u8> {
    use std::io::Write;
    let mut pdf = b"%PDF-1.7
"
    .to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(&mut pdf, "{} 0 obj", index + 1).expect("記憶體串流可寫入");
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(
            b"
endobj
",
        );
    }
    let xref = pdf.len();
    writeln!(
        &mut pdf,
        "xref
0 {}
0000000000 65535 f ",
        objects.len() + 1
    )
    .expect("記憶體串流可寫入");
    for offset in offsets {
        writeln!(&mut pdf, "{offset:010} 00000 n ").expect("記憶體串流可寫入");
    }
    writeln!(
        &mut pdf,
        "trailer
<< /Root 1 0 R /Size {} >>
startxref
{xref}
%%EOF",
        objects.len() + 1
    )
    .expect("記憶體串流可寫入");
    pdf
}

#[test]
fn inherited_form_rectangles_keep_child_geometry_and_visible_intersection() {
    use pdfword::document_ir::PlacementClip;

    if !common::init_pdfium(
        "inherited_form_rectangles_keep_child_geometry_and_visible_intersection",
    ) {
        return;
    }
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /XObject << /Fm 5 0 R >> >> >>";
    let content = pdf_stream("", b"q 70 10 40 20 re W n 1 0 0 1 60 10 cm /Fm Do Q");
    let form = pdf_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 35 25] /Resources << /XObject << /Im 6 0 R >> >>",
        b"q 5 0 30 18 re W n 50 0 0 20 0 0 cm /Im Do Q",
    );
    let bitmap = pdf_stream(
        "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8",
        b"abcdefghijkl",
    );
    let pdf = make_test_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &content,
        &form,
        &bitmap,
    ]);
    with_phase6_pdf("form", &pdf, |path| {
        for_each_raw_page(path, &AtomicBool::new(false), |raw, _, _| {
            let doc = from_raw_page(raw).expect("影像裁切可投影");
            let placement = placements(&doc.sections[0].blocks[0].block)[0];
            assert_eq!(
                placement.clip,
                PlacementClip::Rectangle(Bounds {
                    min: Point { x: 70., y: 72. },
                    max: Point { x: 95., y: 90. },
                })
            );
            assert_eq!(
                placement.corners,
                Some([
                    Point { x: 60., y: 70. },
                    Point { x: 110., y: 70. },
                    Point { x: 60., y: 90. },
                ])
            );
            assert_eq!(doc.assets[0].source_size, Some((2, 2)));
        })
        .expect("應能擷取 Form 影像");
    });
}

#[test]
fn native_page_stream_reports_paragraph_continuation_and_keeps_source_pages() {
    use pdfword::analyzer::{CrossPageAnalysis, RelationKind};
    use pdfword::document_ir::ContinuationKind;

    if !common::init_pdfium(
        "native_page_stream_reports_paragraph_continuation_and_keeps_source_pages",
    ) {
        return;
    }
    let a = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Contents 5 0 R /Resources << /Font << /F1 7 0 R >> >> >>";
    let b = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>";
    let first = pdf_stream("", b"BT /F1 10 Tf 30 90 Td (The first account covers a series of events) Tj 0 -13 Td (and explains the review process in detail) Tj ET");
    let next = pdf_stream("", b"BT /F1 10 Tf 30 520 Td (continued from the previous account) Tj 0 -13 Td (with a short note on the result.) Tj ET");
    let pdf = make_test_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        a,
        b,
        &first,
        &next,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]);
    with_phase6_pdf("paragraph", &pdf, |path| {
        let mut analysis = CrossPageAnalysis::default();
        let mut notes = Vec::new();
        for_each_raw_page(path, &AtomicBool::new(false), |raw, _, _| {
            let ir = analyze_page(raw).expect("逐頁分析須可驗證");
            let note = analysis.observe(&ir).expect("有單頁 IR");
            assert_eq!(note.source_page, notes.len());
            assert_eq!(
                glyph_snapshots(&ir).len(),
                ir.pages[0].glyph_count.expect("字形數可查")
            );
            notes.push(note);
        })
        .expect("應能擷取兩個來源頁");
        assert_eq!(notes.len(), 2);
        assert!(
            notes[1].relations.iter().any(|relation| {
                relation.from.source_page == 0
                    && relation.to.source_page == 1
                    && relation.kind == RelationKind::Continuation(ContinuationKind::Paragraph)
            }),
            "{notes:?}"
        );
        let output = path.with_extension("docx");
        let (stats, _) = pdfword::convert::convert_file_with_mode(
            path,
            &pdfword::output::Target::exact(&output, pdfword::output::Conflict::Skip),
            &pdfword::output::Reservations::default(),
            &AtomicBool::new(false),
            &|_| {},
            pdfword::convert::ConversionMode::Analyzer,
        )
        .expect("多頁文件應安全降級");
        std::fs::remove_file(output).expect("移除本次測試產物");
        assert_eq!(
            (stats.pages, stats.native_pages, stats.fallback_pages),
            (2, 0, 2)
        );
        assert!(
            stats
                .diagnostics
                .iter()
                .any(|note| note.contains("偵測到可能的跨頁延續"))
        );
    });
}

fn pdf_stream(dictionary: &str, payload: &[u8]) -> Vec<u8> {
    [
        format!("<< {dictionary} /Length {} >>\nstream\n", payload.len()).as_bytes(),
        payload,
        b"\nendstream",
    ]
    .concat()
}

fn with_phase6_pdf(name: &str, contents: &[u8], inspect: impl FnOnce(&std::path::Path)) {
    use std::io::Write;
    struct Temporary(std::path::PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let path =
        std::env::temp_dir().join(format!("pdfword-phase6-{name}-{}.pdf", std::process::id()));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .expect("應建立本次測試的 PDF");
    let temporary = Temporary(path);
    output.write_all(contents).expect("應寫入合成 PDF");
    drop(output);
    inspect(&temporary.0);
}

#[test]
fn analyzed_output_preserves_xml_text_and_package_boundaries() {
    use pdfword::convert::{ConversionMode, convert_file_with_mode};
    use pdfword::output::{Committed, Conflict, Reservations, Target};
    use std::io::Read;
    if !common::init_pdfium("analyzed_output_preserves_xml_text_and_package_boundaries") {
        return;
    }
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>";
    let content = pdf_stream(
        "",
        b"BT /F1 14 Tf 35 540 Td (Text & <angle> > and quotes) Tj ET",
    );
    let pdf = make_test_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &content,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]);
    with_phase6_pdf("phase7-xml", &pdf, |source| {
        for extension in ["docx", "odt"] {
            let output = source.with_extension(extension);
            let target = Target::exact(&output, Conflict::Skip);
            let cancel = AtomicBool::new(false);
            let convert = || {
                convert_file_with_mode(
                    source,
                    &target,
                    &Reservations::default(),
                    &cancel,
                    &|_| {},
                    ConversionMode::Analyzer,
                )
            };
            let (outcome, committed) = convert().expect("支援的文字可寫出");
            assert_eq!(outcome.native_pages, 1);
            assert_eq!(committed, Committed::Saved(output.clone()));
            let bytes = std::fs::read(&output).expect("有該格式的輸出");
            assert_eq!(
                convert().expect("撞名可略過").1,
                Committed::Skipped(output.clone())
            );
            assert_eq!(std::fs::read(&output).expect("輸出仍存在"), bytes);
            std::fs::remove_file(&output).expect("移除本次測試輸出");
            let mut package =
                zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).expect("ZIP 可開啟");
            let name = if extension == "odt" {
                let mut mime = package.by_index(0).expect("有 mimetype");
                assert_eq!(mime.name(), "mimetype");
                assert_eq!(mime.compression(), zip::CompressionMethod::Stored);
                let mut value = String::new();
                mime.read_to_string(&mut value).expect("可讀 mime");
                assert_eq!(value, "application/vnd.oasis.opendocument.text");
                assert_eq!(&bytes[28..30], &[0, 0], "首部項目不可附帶 extra field");
                "content.xml"
            } else {
                "word/document.xml"
            };
            let mut xml = String::new();
            package
                .by_name(name)
                .expect("有正文 XML")
                .read_to_string(&mut xml)
                .expect("XML 是 UTF-8");
            assert!(xml.contains("&amp;"), "應有 XML 安全的與符號");
            assert!(xml.contains("&lt;"), "應有 XML 安全的左角括號");
            assert!(!xml.contains("<angle>"));
        }
    });
}

#[test]
fn odt_renaming_keeps_extension_and_source_pdf() {
    use pdfword::output::{Committed, Conflict, Format, Reservations, plan_outputs_for};
    if !common::init_pdfium("odt_renaming_keeps_extension_and_source_pdf") {
        return;
    }
    let fixture = common::root().join("tests/fixtures/text.pdf");
    let bytes = std::fs::read(fixture).expect("有公開文字樣本");
    with_phase6_pdf("phase7-rename", &bytes, |source| {
        let original = source.with_extension("odt");
        std::fs::write(&original, b"keep").expect("建立本測試的撞名檔案");
        let res = Reservations::default();
        let mut targets = plan_outputs_for(
            &[source.to_path_buf()],
            None,
            Conflict::Rename,
            Format::Odt,
            &res,
            pdfword::output::path_exists,
        );
        let target = targets.pop().expect("有一筆目標").expect("使用序號");
        let (stats, result) =
            pdfword::convert::convert_file(source, &target, &res, &AtomicBool::new(false), &|_| {})
                .expect("有不同名稱可提交");
        assert_eq!(
            stats.native_pages + stats.partial_pages + stats.fallback_pages,
            stats.pages
        );
        let Committed::Saved(path) = result else {
            panic!("有新檔可儲存")
        };
        assert_eq!(Format::from_path(&path), Some(Format::Odt));
        assert_ne!(path, original);
        assert_eq!(std::fs::read(source).expect("來源仍可讀"), bytes);
        assert_eq!(std::fs::read(&original).expect("既有檔仍可讀"), b"keep");
        for file in [path, original] {
            std::fs::remove_file(file).expect("移除本測試產物");
        }
    });
}

#[test]
fn native_writers_keep_the_heading_and_two_editable_columns() {
    use std::io::Read;
    if !common::init_pdfium("native_writers_keep_the_heading_and_two_editable_columns") {
        return;
    }
    let fixture = common::root().join("tests/fixtures/columns.pdf");
    let bytes = std::fs::read(fixture).expect("有公開雙欄樣本");
    with_phase6_pdf("phase7-columns", &bytes, |source| {
        for (extension, path, expected) in [
            ("docx", "word/document.xml", "w:num=\"2\""),
            ("odt", "content.xml", "fo:column-count=\"2\""),
        ] {
            let output = source.with_extension(extension);
            let (stats, _) = pdfword::convert::convert_file_with_mode(
                source,
                &pdfword::output::Target::exact(&output, pdfword::output::Conflict::Skip),
                &pdfword::output::Reservations::default(),
                &AtomicBool::new(false),
                &|_| {},
                pdfword::convert::ConversionMode::Analyzer,
            )
            .expect("雙欄文件可寫出");
            let bytes = std::fs::read(&output).expect("有輸出");
            std::fs::remove_file(output).expect("移除本次測試產物");
            assert_eq!(stats.native_pages, 1);
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("可讀封裝");
            let mut xml = String::new();
            zip.by_name(path)
                .expect("有正文部件")
                .read_to_string(&mut xml)
                .expect("正文是 UTF-8");
            assert!(xml.contains(expected));
            let left = xml.find("左欄開頭").expect("保留左欄");
            let right = xml.find("右欄內容").expect("保留右欄");
            assert!(left < right, "保留閱讀順序");
        }
    });
}
