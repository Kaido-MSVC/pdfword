use super::*;
use std::num::NonZeroUsize;

fn page(source_index: usize) -> Page {
    Page {
        source_index,
        size: Size {
            width: 600.0,
            height: 800.0,
        },
        content: PageContent::Text,
        extraction: Extraction::Complete,
        glyph_count: Some(4),
        object_count: Some(2),
    }
}

fn source(page: usize, span: SourceSpan) -> SourceRef {
    SourceRef {
        page,
        span,
        bounds: None,
    }
}

fn located(block: Block, page: usize) -> LocatedBlock {
    LocatedBlock {
        block,
        sources: vec![source(page, SourceSpan::Page)],
        confidence: Confidence::High,
    }
}

fn document(block: Block) -> Document {
    let first = page(0);
    Document {
        sections: vec![Section {
            paper: first.size,
            margins: None,
            columns: None,
            start: SectionStart::Continuous,
            header: Vec::new(),
            footer: Vec::new(),
            blocks: vec![located(block, 0)],
        }],
        pages: vec![first],
        ..Document::default()
    }
}

fn violation(doc: &Document) -> Violation {
    doc.validate().expect_err("應偵測違反的資料契約").violation
}

#[test]
fn glyph_ranges_cover_utf8_text_and_match_source_count() {
    let make_doc = |second_bytes, source_range| {
        document(Block::Paragraph(Paragraph {
            lines: vec![TextLine {
                inlines: vec![Inline::Text(TextRun {
                    script_position: None,
                    glyph_gap: None,
                    word_gap: None,
                    font_fallback: None,
                    text: "中fi".into(),
                    style: None,
                    source: Some(source(0, SourceSpan::Glyphs(source_range))),
                    glyphs: vec![
                        GlyphPosition {
                            unicode_value: None,
                            generated: None,
                            bytes: 0..3,
                            origin: None,
                            bounds: None,
                        },
                        GlyphPosition {
                            unicode_value: None,
                            generated: None,
                            bytes: second_bytes,
                            origin: None,
                            bounds: None,
                        },
                    ],
                })],
                ..TextLine::default()
            }],
            ..Paragraph::default()
        }))
    };
    assert!(make_doc(3..5, 1..3).validate().is_ok());
    for bytes in [2..5, 3..3, 3..4, 3..6] {
        assert_eq!(
            violation(&make_doc(bytes, 1..3)),
            Violation::SourceReference
        );
    }
    assert_eq!(violation(&make_doc(3..5, 1..2)), Violation::SourceReference);
}

fn cell(row: usize, column: usize, height: usize, width: usize) -> Cell {
    Cell {
        row,
        column,
        row_span: NonZeroUsize::new(height).expect("測試列跨度應大於零"),
        column_span: NonZeroUsize::new(width).expect("測試欄跨度應大於零"),
        vertical_align: None,
        shading: None,
        contents: Vec::new(),
    }
}

fn table(cells: Vec<Cell>) -> Document {
    document(Block::Table(Table {
        bounds: None,
        column_widths: vec![25.0; 2],
        rows: (0..2)
            .map(|_| TableRow {
                height: None,
                role: RowRole::Body,
            })
            .collect(),
        cells,
    }))
}

#[test]
fn merged_empty_cells_cover_grid_and_overlaps_fail() {
    assert!(
        table(vec![cell(0, 0, 2, 1), cell(0, 1, 1, 1), cell(1, 1, 1, 1)])
            .validate()
            .is_ok()
    );
    assert_eq!(
        violation(&table(vec![cell(0, 0, 2, 2), cell(1, 1, 1, 1)])),
        Violation::TableOverlap
    );
    assert_eq!(
        violation(&table(vec![cell(0, 0, 1, 2)])),
        Violation::TableGrid
    );
    assert_eq!(
        violation(&table(vec![cell(usize::MAX, 0, 1, 1)])),
        Violation::TableGrid
    );
    assert_eq!(
        violation(&table(vec![cell(0, 1, 2, 2)])),
        Violation::TableGrid
    );
}

#[test]
fn validates_source_ranges_and_locates_the_block() {
    let mut doc = document(Block::Paragraph(Paragraph::default()));
    let block = &mut doc.sections[0].blocks[0];
    block.sources[0] = source(0, SourceSpan::Glyphs(3..4));
    assert!(doc.validate().is_ok());
    doc.sections[0].blocks[0].sources[0] = source(0, SourceSpan::Glyphs(4..5));
    let error = doc.validate().expect_err("超界字形應失敗");
    assert_eq!(error.violation, Violation::SourceReference);
    assert_eq!(
        error.block,
        Some(BlockId {
            section: 0,
            block: 0
        })
    );
    doc.sections[0].blocks[0].sources[0] = source(0, SourceSpan::Objects(1..1));
    assert_eq!(violation(&doc), Violation::SourceReference);
}

#[test]
fn validates_geometry_style_and_asset_references() {
    let mut doc = document(Block::Paragraph(Paragraph {
        style: Some(ParagraphStyleId(0)),
        lines: vec![],
    }));
    assert_eq!(violation(&doc), Violation::StyleReference);
    doc.paragraph_styles.push(ParagraphStyle::default());
    doc.text_styles.push(TextStyle {
        font: Some(FontId(0)),
        ..TextStyle::default()
    });
    assert_eq!(violation(&doc), Violation::StyleReference);
    doc.fonts.push(Font {
        family: "Example".into(),
    });
    doc.pages[0].size.width = f32::NAN;
    assert_eq!(violation(&doc), Violation::Geometry);
    doc.pages[0].size.width = 600.0;
    doc.sections[0].blocks[0].block = Block::Image(Figure {
        placement: ImagePlacement {
            clip: PlacementClip::Unknown,
            asset: AssetId(0),
            anchor: ImageAnchor::Flow,
            bounds: None,
            corners: None,
            opacity: Some(1.0),
        },
        caption: None,
    });
    assert_eq!(violation(&doc), Violation::AssetReference);
    doc.assets.push(Asset {
        mime: AssetMime::Png,
        width_px: 1,
        height_px: 1,
        source_size: None,
        alpha: Alpha::Unknown,
        bytes: vec![1],
        source: None,
    });
    assert_eq!(violation(&doc), Violation::AssetData);
}

#[test]
fn continuations_require_same_kind_forward_order_and_adjacent_source_pages() {
    let mut doc = document(Block::Paragraph(Paragraph::default()));
    doc.pages.push(page(1));
    doc.sections[0]
        .blocks
        .push(located(Block::Paragraph(Paragraph::default()), 1));
    let earlier = BlockId {
        section: 0,
        block: 0,
    };
    let later = BlockId {
        section: 0,
        block: 1,
    };
    doc.continuations.push(Continuation {
        from: earlier,
        to: later,
        kind: ContinuationKind::Paragraph,
    });
    assert!(doc.validate().is_ok());
    doc.pages[1].source_index = 5;
    assert_eq!(violation(&doc), Violation::Continuation);
    doc.pages[1].source_index = 1;
    doc.continuations[0].from = later;
    doc.continuations[0].to = earlier;
    assert_eq!(violation(&doc), Violation::Continuation);
    doc.continuations[0].from = earlier;
    doc.continuations[0].to = later;
    doc.continuations[0].kind = ContinuationKind::Table;
    assert_eq!(violation(&doc), Violation::Continuation);
}

#[test]
fn fallback_and_list_reject_inconsistent_structure() {
    let mut doc = document(Block::Unknown(Unknown {
        reason: Reason::Unclassified,
        fallback: Fallback::PlainText,
        text: None,
    }));
    assert_eq!(violation(&doc), Violation::Fallback);
    doc.sections[0].blocks[0].block = Block::List(List {
        marker: ListMarker::Unordered,
        items: vec![ListItem {
            depth: 1,
            marker_text: None,
            paragraphs: vec![Paragraph::default()],
        }],
    });
    assert_eq!(violation(&doc), Violation::ListStructure);
    let Block::List(list) = &mut doc.sections[0].blocks[0].block else {
        panic!("應保留清單")
    };
    list.items[0].depth = 0;
    assert!(doc.validate().is_ok());
}
