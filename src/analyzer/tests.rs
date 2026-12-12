use super::analyze_page;
use crate::document_ir::{Block, Document, Fallback, Inline, ListMarker, Paragraph, SourceSpan};
use crate::model::Rect;
use crate::raw_page::{PageGeometry, RawGlyph, RawPage, Rotation};

fn page() -> RawPage {
    RawPage {
        index: 7,
        geometry: PageGeometry {
            displayed_width: 500.0,
            displayed_height: 600.0,
            media_box: None,
            crop_box: None,
            visible_box: Some(Rect::new(0.0, 0.0, 500.0, 600.0)),
            rotation: Some(Rotation::None),
        },
        glyphs: Vec::new(),
        objects: Vec::new(),
        skipped_forms: 0,
    }
}

fn add(page: &mut RawPage, text: &str, [x, y]: [f32; 2], size: f32) {
    let mut left = x;
    for ch in text.chars() {
        let width = if ch.is_ascii() { size * 0.5 } else { size };
        let baseline = 600.0 - y;
        let bounds = Rect::new(left, baseline - 2.0, left + width, baseline + size);
        page.glyphs.push(RawGlyph {
            index: page.glyphs.len(),
            unicode_value: u32::from(ch),
            generated: Some(ch.is_control()),
            loose_bounds: (!ch.is_control()).then_some(bounds),
            tight_bounds: (!ch.is_control()).then_some(bounds),
            origin: (!ch.is_control()).then_some((left, baseline)),
            angle_degrees: Some(0.0),
            font_name: "Fixture".into(),
            font_size: size,
            unscaled_font_size: size,
            font_weight: Some(if size > 10.0 { 700 } else { 400 }),
            bold_flag: size > 10.0,
            italic_flag: false,
            paint: None,
            fill: None,
            stroke: None,
        });
        left += width;
    }
}

fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    doc.sections[0]
        .blocks
        .iter()
        .flat_map(|block| match &block.block {
            Block::Heading { paragraph, .. } | Block::Paragraph(paragraph) => vec![paragraph],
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
                .filter_map(|child| match &child.block {
                    Block::Paragraph(p) => Some(p),
                    _ => None,
                })
                .collect(),
            Block::PageBreak => Vec::new(),
        })
        .collect()
}

fn text(paragraph: &Paragraph) -> Vec<String> {
    paragraph
        .lines
        .iter()
        .map(|line| {
            line.inlines
                .iter()
                .map(|inline| match inline {
                    Inline::Text(run) => run.text.as_str(),
                    Inline::InferredSpace => " ",
                    _ => "",
                })
                .collect()
        })
        .collect()
}

fn verify_sources(doc: &Document, expected: &[char]) {
    let mut seen = Vec::new();
    for inline in paragraphs(doc)
        .into_iter()
        .flat_map(|p| &p.lines)
        .flat_map(|l| &l.inlines)
    {
        let Inline::Text(run) = inline else { continue };
        let source = run.source.as_ref().expect("文字保留來源");
        let SourceSpan::Glyphs(range) = &source.span else {
            panic!("缺少字形範圍")
        };
        for (index, glyph) in range.clone().zip(&run.glyphs) {
            assert_eq!(&run.text[glyph.bytes.clone()], expected[index].to_string());
            seen.push(index);
        }
    }
    seen.sort_unstable();
    assert!(
        seen.into_iter().eq(0..expected.len()),
        "每個來源索引只出現一次"
    );
}

#[test]
fn visual_order_paragraphs_and_heading_preserve_every_glyph() {
    let mut p = page();
    add(&mut p, "下一段。", [20.0, 116.0], 10.0);
    add(&mut p, "次行收尾。\r\n", [20.0, 82.0], 10.0);
    add(&mut p, "繁體中文 日本語", [20.0, 68.0], 10.0);
    add(&mut p, "測試標題", [20.0, 35.0], 18.0);
    let chars: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let doc = analyze_page(p).expect("可重建單欄頁面");
    assert_eq!(doc.pages[0].source_index, 7);
    assert!(matches!(
        doc.sections[0].blocks[0].block,
        Block::Heading { .. }
    ));
    let groups = paragraphs(&doc);
    assert_eq!(groups.len(), 3);
    assert_eq!(text(groups[0]), ["測試標題"]);
    assert_eq!(text(groups[1]), ["繁體中文 日本語", "次行收尾。\r\n"]);
    assert_eq!(text(groups[2]), ["下一段。"]);
    assert_eq!(groups[1].lines[0].baseline.expect("應保留基線")[0].y, 68.0);
    verify_sources(&doc, &chars);
}

#[test]
fn inferred_word_space_and_combining_marks_keep_independent_sources() {
    let mut p = page();
    add(&mut p, "Hello", [20.0, 80.0], 10.0);
    add(&mut p, "World臺灣かな简体 e", [49.0, 80.0], 10.0);
    add(&mut p, "\u{0301}", [159.0, 73.0], 10.0);
    let chars: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let doc = analyze_page(p).expect("可分析混合文字");
    let groups = paragraphs(&doc);
    assert_eq!(text(groups[0]), ["Hello World臺灣かな简体 e\u{0301}"]);
    assert_eq!(
        groups[0].lines[0]
            .inlines
            .iter()
            .filter(|inline| matches!(inline, Inline::InferredSpace))
            .count(),
        1
    );
    verify_sources(&doc, &chars);
}

#[test]
fn aligned_list_wraps_and_single_marker_stays_plain() {
    let mut p = page();
    add(&mut p, "1. First", [20.0, 90.0], 10.0);
    add(&mut p, "wrapped", [35.0, 104.0], 10.0);
    add(&mut p, "2. Second", [20.0, 118.0], 10.0);
    add(&mut p, "7. A single marker", [20.0, 165.0], 10.0);
    let chars: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let doc = analyze_page(p).expect("可分析有序清單");
    let blocks = &doc.sections[0].blocks;
    let Block::List(list) = &blocks[0].block else {
        panic!("應有一組清單")
    };
    assert!(matches!(list.marker, ListMarker::Ordered { start } if start.get() == 1));
    assert_eq!(list.items[0].marker_text.as_deref(), Some("1."));
    assert_eq!(text(&list.items[0].paragraphs[0]), ["1. First", "wrapped"]);
    assert_eq!(text(&list.items[1].paragraphs[0]), ["2. Second"]);
    assert!(matches!(blocks[1].block, Block::Paragraph(_)));
    verify_sources(&doc, &chars);
}

#[test]
fn distant_columns_and_missing_geometry_keep_original_order() {
    let mut columns = page();
    add(&mut columns, "Right", [210.0, 80.0], 10.0);
    add(&mut columns, "Left", [20.0, 80.0], 10.0);
    let mut unpositioned = page();
    add(&mut unpositioned, "RightLeft", [20.0, 80.0], 10.0);
    unpositioned.glyphs[0].origin = None;
    for input in [columns, unpositioned] {
        let chars: Vec<_> = input
            .glyphs
            .iter()
            .filter_map(RawGlyph::character)
            .collect();
        let doc = analyze_page(input).expect("可交付降級結果");
        assert!(matches!(doc.sections[0].blocks[0].block, Block::Unknown(_)));
        assert_eq!(text(paragraphs(&doc)[0]), ["RightLeft"]);
        assert!(
            doc.diagnostics
                .iter()
                .any(|diag| diag.fallback == Some(Fallback::PlainText))
        );
        verify_sources(&doc, &chars);
    }
}

#[test]
fn rotated_text_and_invalid_unicode_remain_traceable() {
    let mut p = page();
    add(&mut p, "ab", [20.0, 70.0], 10.0);
    p.glyphs[0].angle_degrees = Some(90.0);
    p.glyphs[1].unicode_value = 0xd800;
    let doc = analyze_page(p).expect("可追蹤降級字形");
    assert_eq!(text(paragraphs(&doc)[0]), ["a�"]);
    assert_eq!(doc.diagnostics.len(), 2);
    verify_sources(&doc, &['a', '�']);
}

#[test]
fn italic_shear_and_a_tilted_baseline_get_distinct_results() {
    let mut horizontal = page();
    let mut tilted = page();
    for input in [&mut horizontal, &mut tilted] {
        add(input, "Italic", [20.0, 70.0], 10.0);
        for glyph in &mut input.glyphs {
            glyph.italic_flag = true;
            glyph.angle_degrees = Some(14.04);
        }
    }
    for glyph in tilted.glyphs.iter_mut().skip(1) {
        if let Some((x, y)) = &mut glyph.origin {
            *y += (*x - 20.0) * 0.25;
        }
    }
    let horizontal = analyze_page(horizontal).expect("水平斜體可分析");
    let tilted = analyze_page(tilted).expect("傾斜基線可降級");
    assert!(matches!(
        horizontal.sections[0].blocks[0].block,
        Block::Paragraph(_)
    ));
    assert!(matches!(
        tilted.sections[0].blocks[0].block,
        Block::Unknown(_)
    ));
    assert_eq!(text(paragraphs(&horizontal)[0]), ["Italic"]);
    assert_eq!(text(paragraphs(&tilted)[0]), ["Italic"]);
}

#[test]
fn numeric_columns_form_a_borderless_table() {
    let mut p = page();
    for (y, row) in [
        (50.0, ["單位", "甲期", "乙期"]),
        (65.0, ["臺灣", "10", "11"]),
        (80.0, ["日本", "3", "22"]),
    ] {
        for (x, text) in [20.0, 140.0, 220.0].into_iter().zip(row) {
            add(&mut p, text, [x, y], 10.0);
        }
    }
    let raw: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let result = analyze_page(p).expect("可分析無框線數據表格");
    let Block::Table(table) = &result.sections[0].blocks[0].block else {
        panic!("須辨識單一數據表格")
    };
    assert_eq!(
        (
            table.rows.len(),
            table.column_widths.len(),
            table.cells.len()
        ),
        (3, 3, 9)
    );
    assert_eq!(
        paragraphs(&result)
            .into_iter()
            .flat_map(text)
            .collect::<Vec<_>>(),
        [
            "單位", "甲期", "乙期", "臺灣", "10", "11", "日本", "3", "22"
        ]
    );
    verify_sources(&result, &raw);
}

fn path(p: &mut RawPage, [x0, y0]: [f32; 2], [x1, y1]: [f32; 2]) {
    use crate::raw_page::{PathPoint, PathPointKind, RawObject, RawPath};
    let bottom = p.geometry.displayed_height;
    p.objects.push(RawObject::Path(RawPath {
        clip: crate::raw_page::ImageClip::NoPath,
        bounds: Some(Rect::new(x0, bottom - y0, x1, bottom - y1)),
        points: vec![
            PathPoint {
                point: (x0, bottom - y0),
                kind: PathPointKind::Move,
                closes_subpath: false,
            },
            PathPoint {
                point: (x1, bottom - y1),
                kind: PathPointKind::Line,
                closes_subpath: false,
            },
        ],
        stroked: Some(true),
        fill_rule: None,
        fill: None,
        stroke: Some([0, 0, 0, 255]),
        stroke_width: Some(1.0),
    }));
}

#[test]
fn spanning_title_and_table_follow_column_order_with_an_empty_cell() {
    let mut p = page();
    for (y, left, right) in [
        (
            85.0,
            "Left paragraph first line",
            "Right paragraph first line",
        ),
        (
            99.0,
            "Left paragraph second line",
            "Right paragraph second line",
        ),
        (
            113.0,
            "Left paragraph final line",
            "Right paragraph final line",
        ),
    ] {
        add(&mut p, right, [255.0, y], 10.0);
        add(&mut p, left, [20.0, y], 10.0);
    }
    add(&mut p, "Across both columns report", [20.0, 35.0], 18.0);
    for x in [20.0, 210.0, 410.0] {
        path(&mut p, [x, 145.0], [x, 195.0]);
    }
    for y in [145.0, 195.0] {
        path(&mut p, [20.0, y], [410.0, y]);
    }
    path(&mut p, [20.0, 170.0], [270.0, 170.0]);
    path(&mut p, [271.0, 170.0], [410.0, 170.0]);
    add(&mut p, "A", [33.0, 160.0], 10.0);
    add(&mut p, "B", [224.0, 160.0], 10.0);
    add(&mut p, "C", [33.0, 186.0], 10.0);
    add(
        &mut p,
        "跨欄之後的單欄說明與後續閱讀順序必須保持正確",
        [20.0, 229.0],
        10.0,
    );
    let raw: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let result = analyze_page(p).expect("可分析混合版面");
    let items = &result.sections[0].blocks;
    assert!(matches!(items[0].block, Block::Heading { .. }));
    let Block::Table(table) = &items[3].block else {
        panic!("表格須位於兩欄之後：{:?}", result.diagnostics)
    };
    assert_eq!(table.cells.len(), 4);
    assert!(table.cells[3].contents.is_empty());
    let content: Vec<_> = paragraphs(&result).into_iter().flat_map(text).collect();
    assert_eq!(
        &content[1..7],
        [
            "Left paragraph first line",
            "Left paragraph second line",
            "Left paragraph final line",
            "Right paragraph first line",
            "Right paragraph second line",
            "Right paragraph final line"
        ]
    );
    assert!(content.last().is_some_and(|s| s.starts_with("跨欄之後")));
    verify_sources(&result, &raw);
}

fn image(p: &mut RawPage, [left, top, right, bottom]: [f32; 4]) {
    use crate::raw_page::{ImageClip, RasterSource, RawImage, RawObject, RawRaster};
    let top = 600.0 - top;
    let bottom = 600.0 - bottom;
    p.objects.push(RawObject::Image(RawImage {
        bounds: Some(Rect::new(left, bottom, right, top)),
        clip: ImageClip::NoPath,
        corners: Some([(left, top), (right, top), (left, bottom)]),
        source_size: Some((2, 2)),
        raster: Some(RawRaster {
            source: RasterSource::Processed,
            pixels: image::RgbaImage::from_pixel(2, 2, image::Rgba([50, 120, 150, 128])).into(),
        }),
    }));
}

#[test]
fn mixed_font_script_and_color_preserve_geometry_and_provenance() {
    use crate::document_ir::{FontFallback, ScriptPosition, Slant, StyleEvidence};
    let mut p = page();
    add(&mut p, "A", [20., 80.], 12.);
    add(&mut p, "2", [26., 75.], 7.);
    add(&mut p, "B", [30., 80.], 12.);
    add(&mut p, "3", [36., 84.], 7.);
    add(&mut p, "台かな", [40., 80.], 12.);
    p.glyphs[0].font_name = "Helvetica".into();
    p.glyphs[2].font_name = "Test-Bold-Italic".into();
    p.glyphs[2].font_weight = None;
    p.glyphs[2].italic_flag = true;
    p.glyphs[2].fill = Some([50, 70, 90, 255]);
    let raw: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let doc = analyze_page(p).expect("支援同一基線的混合樣式");
    let paragraphs = paragraphs(&doc);
    assert_eq!(text(paragraphs[0]), ["A2B3台かな"]);
    let runs: Vec<_> = paragraphs[0].lines[0]
        .inlines
        .iter()
        .filter_map(|inline| {
            if let Inline::Text(run) = inline {
                Some(run)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(runs[1].script_position, Some(ScriptPosition::Superscript));
    assert_eq!(runs[3].script_position, Some(ScriptPosition::Subscript));
    assert_eq!(runs[4].font_fallback, Some(FontFallback::Japanese));
    assert_eq!(runs[0].font_fallback, Some(FontFallback::Latin));
    let style = &doc.text_styles[runs[2].style.expect("有來源樣式").0];
    assert_eq!(style.weight, Some(700));
    assert_eq!(style.evidence.weight, Some(StyleEvidence::Inferred));
    assert_eq!(style.slant, Some(Slant::Italic));
    assert_eq!(style.color, Some([50, 70, 90, 255]));
    assert_eq!(style.evidence.color, Some(StyleEvidence::Extracted));
    verify_sources(&doc, &raw);
}

#[test]
fn inline_and_caption_follow_ink_without_copying_assets() {
    let mut p = page();
    add(&mut p, "beforeafter", [20., 80.], 10.);
    // 一個原始 Run 穿越小圖。分析後分段仍對應原有字形。
    for glyph in &mut p.glyphs[6..] {
        if let Some((x, _)) = &mut glyph.origin {
            *x += 12.0;
        }
        for bounds in [&mut glyph.loose_bounds, &mut glyph.tight_bounds]
            .into_iter()
            .flatten()
        {
            bounds.x0 += 12.;
            bounds.x1 += 12.;
        }
    }
    add(&mut p, "Figure 1", [50., 162.], 10.);
    add(&mut p, "End of document", [20., 195.], 10.);
    image(&mut p, [52., 71., 60., 80.]);
    image(&mut p, [20., 100., 120., 150.]);
    let raw: Vec<_> = p.glyphs.iter().filter_map(RawGlyph::character).collect();
    let doc = analyze_page(p).expect("行內影像與圖說須通過 IR 檢查");
    let blocks = &doc.sections[0].blocks;
    let Block::Paragraph(first) = &blocks[0].block else {
        panic!("預期正文先於獨立圖片")
    };
    assert!(
        matches!(&first.lines[0].inlines[..], [Inline::Text(a), Inline::Image(image), Inline::Text(b)]
        if a.text == "before" && b.text == "after" && image.asset.0 == 0)
    );
    let Block::Image(figure) = &blocks[1].block else {
        panic!("預期獨立圖片在第二個區塊")
    };
    assert_eq!(figure.placement.asset.0, 1);
    assert_eq!(
        text(figure.caption.as_ref().expect("須關聯明確標記的圖說")),
        ["Figure 1"]
    );
    assert_eq!(doc.assets.len(), 2);
    verify_sources(&doc, &raw);
}

#[test]
fn cell_and_overlap_keep_distinct_image_sources() {
    use crate::document_ir::Reason;
    let mut p = page();
    for x in [20., 100., 180.] {
        path(&mut p, [x, 30.], [x, 130.]);
    }
    for y in [30., 80., 130.] {
        path(&mut p, [20., y], [180., y]);
    }
    add(&mut p, "A", [30., 45.], 10.);
    add(&mut p, "B", [110., 45.], 10.);
    add(&mut p, "C", [30., 98.], 10.);
    image(&mut p, [29., 55., 48., 72.]);
    image(&mut p, [27., 149., 57., 180.]);
    image(&mut p, [50., 164., 80., 185.]);
    let doc = analyze_page(p).expect("表格可接收不與文字重疊的圖片");
    let blocks = &doc.sections[0].blocks;
    let Block::Table(table) = &blocks[0].block else {
        panic!("預期先讀到表格")
    };
    assert_eq!(table.cells.len(), 4);
    assert_eq!(table.cells[0].contents.len(), 2);
    assert!(
        matches!(&table.cells[0].contents[1].block, Block::Image(figure) if figure.placement.asset.0 == 0)
    );
    assert_eq!(
        doc.diagnostics
            .iter()
            .filter(|d| d.reason == Reason::ImageAssociationUncertain)
            .count(),
        2
    );
    assert_eq!(
        blocks
            .iter()
            .filter(|b| matches!(b.block, Block::Image(_)))
            .count(),
        2
    );
}

#[test]
fn paragraphs_keep_measured_alignment_spacing_and_indent() {
    use crate::document_ir::{Align, StyleEvidence};
    let mut p = page();
    add(&mut p, "Intro on the indented first line", [28., 40.], 10.);
    add(
        &mut p,
        "This line includes words and spaces",
        [20., 54.],
        10.,
    );
    add(&mut p, "This line is shorter", [20., 68.], 10.);
    add(&mut p, "Another paragraph", [20., 98.], 10.);
    let doc = analyze_page(p).expect("一般段落可量測");
    let paragraphs = paragraphs(&doc);
    let first = paragraphs[0];
    let style = &doc.paragraph_styles[first.style.expect("有段落樣式").0];
    assert_eq!(style.indent_first, Some(8.));
    assert_eq!(style.align, Some(Align::Left));
    assert_eq!(style.line_height, Some(14.));
    assert_eq!(style.space_after, Some(18.));
    assert_eq!(style.evidence, Some(StyleEvidence::Inferred));
    assert!(
        first.lines[1]
            .inlines
            .iter()
            .any(|inline| matches!(inline, Inline::Text(run) if run.word_gap == Some(5.)))
    );
}

#[test]
fn image_bridges_a_wide_baseline_gap_but_bare_fragments_still_fall_back() {
    let with_gap = || {
        let mut p = page();
        add(&mut p, "Left", [20., 40.], 10.);
        add(&mut p, "Right", [67., 40.], 10.);
        p
    };
    let bare = analyze_page(with_gap()).expect("無依據處採安全降級");
    assert!(matches!(
        bare.sections[0].blocks[0].block,
        Block::Unknown(_)
    ));
    let mut p = with_gap();
    image(&mut p, [42., 31., 65., 40.]);
    let confirmed = analyze_page(p).expect("同基線間隔由圖片位置完整解釋");
    let Block::Paragraph(p) = &confirmed.sections[0].blocks[0].block else {
        panic!("應可重建成一行")
    };
    assert!(matches!(&p.lines[0].inlines[..],
        [Inline::Text(a), Inline::Image(_), Inline::Text(b)] if a.text == "Left" && b.text == "Right"));
}

#[test]
fn local_bands_keep_ambiguous_and_rotated_text_in_source_order() {
    use crate::document_ir::Reason;
    for rotation in [0.0, 90.0] {
        let mut input = page();
        add(&mut input, "Document heading", [20., 45.], 18.);
        let boundary = input.glyphs.len();
        add(&mut input, "Name", [20., 125.], 10.);
        add(&mut input, "Field", [200., 125.], 10.);
        for glyph in &mut input.glyphs[boundary..] {
            glyph.angle_degrees = Some(rotation);
        }
        add(
            &mut input,
            "This independent closing paragraph",
            [20., 215.],
            10.,
        );
        add(&mut input, "has clear horizontal lines", [20., 229.], 10.);
        let raw: Vec<_> = input
            .glyphs
            .iter()
            .filter_map(RawGlyph::character)
            .collect();
        let doc = analyze_page(input).expect("分帶結果須通過 IR 驗證");
        assert!(
            doc.diagnostics
                .iter()
                .any(|d| d.reason == Reason::PartialStructure)
        );
        let [heading, withheld, body] = &doc.sections[0].blocks[..] else {
            panic!("預期三個區域")
        };
        assert!(matches!(heading.block, Block::Heading { .. }));
        assert!(
            matches!(&withheld.block, Block::Unknown(u) if u.text.as_ref().is_some_and(|p| text(p) == ["NameField"]))
        );
        assert!(matches!(body.block, Block::Paragraph(_)));
        verify_sources(&doc, &raw);
    }
}

#[test]
fn overlapping_or_reversed_regions_keep_full_fallback() {
    use crate::document_ir::Reason;
    let mut input = page();
    add(&mut input, "Name", [20., 125.], 10.);
    add(&mut input, "Field", [200., 125.], 10.);
    add(&mut input, "Out of position heading", [20., 45.], 18.);
    let doc = analyze_page(input).expect("可保留整頁");
    assert!(
        doc.diagnostics
            .iter()
            .any(|d| d.reason == Reason::UnsupportedStructure)
    );
    assert!(
        !doc.diagnostics
            .iter()
            .any(|d| d.reason == Reason::PartialStructure)
    );
    assert!(matches!(doc.sections[0].blocks[0].block, Block::Unknown(_)));
}

fn observe(analysis: &mut super::CrossPageAnalysis, input: RawPage) -> super::PageObservation {
    let document = analyze_page(input).expect("逐頁 IR 可驗證");
    analysis.observe(&document).expect("需要單頁 IR")
}

#[test]
fn stream_locates_paragraph_margins_and_page_number_without_removing_text() {
    use super::{CrossPageAnalysis, RelationKind};
    use crate::document_ir::ContinuationKind;
    let build = |index, last: &str| {
        let mut input = page();
        input.index = index;
        add(&mut input, "Monthly status", [100., 24.], 10.);
        if index == 0 {
            add(
                &mut input,
                "The result found during the initial",
                [20., 510.],
                10.,
            );
            add(&mut input, last, [20., 524.], 10.);
        } else {
            add(
                &mut input,
                "continues on the following page",
                [20., 88.],
                10.,
            );
            add(
                &mut input,
                "with detail for two scenarios.",
                [20., 102.],
                10.,
            );
        }
        add(&mut input, &(index + 1).to_string(), [245., 580.], 10.);
        input
    };
    let mut analysis = CrossPageAnalysis::default();
    assert_eq!(
        observe(
            &mut analysis,
            build(0, "review also included matching data")
        )
        .relations,
        []
    );
    let second = observe(&mut analysis, build(1, ""));
    assert!(
        second
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::Continuation(ContinuationKind::Paragraph))
    );
    assert!(
        !second
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::PageNumber)
    );
    let third = observe(&mut analysis, build(2, ""));
    assert!(
        third
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::RepeatedHeader)
    );
    assert!(
        third
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::PageNumber)
    );
    assert_eq!(observe(&mut analysis, build(4, "")).relations, []);

    let mut negative = CrossPageAnalysis::default();
    observe(
        &mut negative,
        build(0, "review already completed the work."),
    );
    let second = observe(&mut negative, build(1, ""));
    assert!(
        !second
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::Continuation(ContinuationKind::Paragraph))
    );
}

#[test]
fn stream_matches_table_columns_header_and_continued_row() {
    use super::{CrossPageAnalysis, RelationKind};
    use crate::document_ir::ContinuationKind;
    let make = |index, y, label, paired| {
        let mut input = page();
        input.index = index;
        for x in [20., 105., 195., 280.] {
            path(&mut input, [x, y], [x, y + 72.]);
        }
        for dy in [0., 24., 48., 72.] {
            path(&mut input, [20., y + dy], [280., y + dy]);
        }
        for (x, value) in [(30., "Record"), (115., label), (205., "Result")] {
            add(&mut input, value, [x, y + 16.], 10.);
        }
        if index == 0 {
            add(&mut input, "A11", [30., y + 40.], 10.);
            add(&mut input, "Checked", [115., y + 40.], 10.);
            add(&mut input, "A12", [30., y + 64.], 10.);
            add(&mut input, "Pending", [115., y + 64.], 10.);
        } else {
            add(&mut input, "A12", [30., y + 40.], 10.);
            add(&mut input, paired, [205., y + 40.], 10.);
            add(&mut input, "A13", [30., y + 64.], 10.);
            add(&mut input, "Approved", [115., y + 64.], 10.);
        }
        input
    };
    let mut analysis = CrossPageAnalysis::default();
    observe(&mut analysis, make(0, 480., "Review", ""));
    let joined = observe(&mut analysis, make(1, 55., "Review", "Result data"));
    for kind in [
        RelationKind::Continuation(ContinuationKind::Table),
        RelationKind::RepeatedTableHeader,
        RelationKind::TableRow {
            from_row: 2,
            to_row: 1,
        },
    ] {
        assert!(
            joined.relations.iter().any(|r| r.kind == kind),
            "{kind:?}: {:?}",
            joined.relations
        );
    }
    observe(&mut analysis, make(0, 480., "Review", ""));
    assert_eq!(
        observe(&mut analysis, make(1, 55., "Different", "Result data")).relations,
        []
    );
}

#[test]
fn stream_orders_lists_heading_hierarchy_and_figures_across_pages() {
    use super::{CrossPageAnalysis, PageBoundary, RelationKind};
    let mut first = page();
    first.index = 0;
    add(&mut first, "First chapter", [20., 80.], 24.);
    add(&mut first, "1. First item", [20., 521.], 10.);
    add(&mut first, "2. Second item", [20., 535.], 10.);
    let mut second = page();
    second.index = 1;
    add(&mut second, "3. Third item", [20., 81.], 10.);
    add(&mut second, "4. Fourth item", [20., 95.], 10.);
    add(&mut second, "Notes", [20., 145.], 14.);
    add(
        &mut second,
        "More details for the section",
        [20., 175.],
        10.,
    );
    image(&mut second, [30., 460., 130., 550.]);
    let mut third = page();
    third.index = 2;
    add(&mut third, "Figure 2", [60., 90.], 10.);
    add(&mut third, "Results after the figure.", [20., 150.], 10.);
    let mut analysis = CrossPageAnalysis::default();
    assert_eq!(
        observe(&mut analysis, first).boundary,
        Some(PageBoundary::LeadingHeading)
    );
    let next = observe(&mut analysis, second);
    assert!(
        next.relations
            .iter()
            .any(|r| r.kind == RelationKind::OrderedList)
    );
    assert!(
        next.relations
            .iter()
            .any(|r| r.kind == RelationKind::HeadingParent)
    );
    let last = observe(&mut analysis, third);
    assert!(
        last.relations
            .iter()
            .any(|r| r.kind == RelationKind::Caption)
    );
}

#[test]
fn isolated_columns_and_local_grid_survive_unresolved_form_fields() {
    use crate::document_ir::Reason;
    let mut input = page();
    add(&mut input, "Name", [20., 45.], 10.);
    add(&mut input, "Field", [260., 45.], 10.);
    for (y, left, right) in [
        (
            130.,
            "Left heading line for column",
            "Right heading line for column",
        ),
        (
            144.,
            "Left middle line for column",
            "Right middle line for column",
        ),
        (
            158.,
            "Left final line for column",
            "Right final line for column",
        ),
    ] {
        add(&mut input, left, [20., y], 10.);
        add(&mut input, right, [260., y], 10.);
    }
    for x in [20., 105., 220.] {
        path(&mut input, [x, 250.], [x, 320.]);
    }
    for y in [250., 285., 320.] {
        path(&mut input, [20., y], [220., y]);
    }
    add(&mut input, "A", [40., 272.], 10.);
    add(&mut input, "B", [125., 272.], 10.);
    add(&mut input, "C", [40., 307.], 10.);
    let raw: Vec<_> = input
        .glyphs
        .iter()
        .filter_map(RawGlyph::character)
        .collect();
    let doc = analyze_page(input).expect("局部欄與表格應有足夠證據");
    assert!(
        doc.diagnostics
            .iter()
            .any(|d| d.reason == Reason::PartialStructure)
    );
    let blocks = &doc.sections[0].blocks;
    assert!(matches!(blocks[0].block, Block::Unknown(_)));
    assert!(matches!(&blocks[3].block, Block::Table(table) if table.cells.len() == 4));
    let order: Vec<_> = paragraphs(&doc).into_iter().flat_map(text).collect();
    assert!(order[1..4].iter().all(|line| line.starts_with("Left")));
    assert!(order[4..7].iter().all(|line| line.starts_with("Right")));
    verify_sources(&doc, &raw);
}
