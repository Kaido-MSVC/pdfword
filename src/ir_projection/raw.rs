use super::{bounds, section, text_style};
use crate::document_ir::{
    Alpha, Asset, AssetId, AssetMime, Block, Confidence, Diagnostic, Document, Extraction,
    Fallback, Figure, GlyphPosition, ImageAnchor, ImagePlacement, Inline, InvalidDocument,
    LocatedBlock, Page, PageContent, Paragraph, PlacementClip, Point, Reason, Severity, Size,
    Slant, SourceRef, SourceSpan, Stage, StyleEvidence, TextLine, TextRun, TextStyle,
    TextStyleEvidence, Unknown, Violation,
};
use crate::model::Rect;
use crate::raw_page::{
    ImageClip, PageGeometry, RasterSource, RawGlyph, RawImage, RawObject, RawPage, TextPaint,
};
use std::io::Cursor;

/// 將逐頁擷取交付的原始頁投影成可獨立驗證的文件片段。片段保留原始頁索引，
/// 字形依擷取順序作為純文字降級，向量物件維持可追蹤的未知區塊。
///
/// # Errors
/// 頁面尺寸或來源索引違反結構契約時回傳錯誤。個別物件無法投影時保留診斷與來源。
pub fn from_raw_page(page: RawPage) -> Result<Document, InvalidDocument> {
    let geometry = page.geometry;
    let size = Size {
        width: geometry.displayed_width,
        height: geometry.displayed_height,
    };
    let has_text = page
        .glyphs
        .iter()
        .filter_map(crate::raw_page::RawGlyph::character)
        .any(|character| !character.is_whitespace() && !character.is_control());
    let has_images = page
        .objects
        .iter()
        .any(|object| matches!(object, RawObject::Image(_)));
    let content = if has_text {
        PageContent::Text
    } else if has_images {
        PageContent::ScanCandidate
    } else if page.objects.is_empty() && page.glyphs.is_empty() && page.skipped_forms == 0 {
        PageContent::Empty
    } else if page.glyphs.is_empty() && !page.objects.is_empty() {
        PageContent::GraphicsOnly
    } else {
        PageContent::Unknown
    };
    let mut doc = Document::default();
    doc.pages.push(Page {
        source_index: page.index,
        size,
        content,
        extraction: Extraction::Complete,
        glyph_count: Some(page.glyphs.len()),
        object_count: Some(page.objects.len()),
    });
    let mut section = section(size);
    let page_source = SourceRef {
        page: 0,
        bounds: None,
        span: SourceSpan::Page,
    };
    if let Some(reason) = (geometry.visible_box.is_none() || geometry.rotation.is_none())
        .then_some(Reason::InvalidGeometry)
    {
        warn(&mut doc, &page_source, reason, None);
    }
    if page.skipped_forms != 0 {
        warn(
            &mut doc,
            &page_source,
            Reason::SkippedObjects,
            Some(Fallback::SourceOnly),
        );
        if let Some(diagnostic) = doc.diagnostics.last_mut() {
            diagnostic.detail = Some(format!("略過 {} 個來源物件群組", page.skipped_forms));
        }
    }

    if !page.glyphs.is_empty() {
        section
            .blocks
            .push(text_block(&mut doc, &geometry, &page_source, page.glyphs)?);
    }

    for (index, object) in page.objects.into_iter().enumerate() {
        let (source_bounds, block) = match object {
            RawObject::Path(path) => (path.bounds, None),
            RawObject::Image(image) => {
                let source_bounds = image.bounds;
                (source_bounds, Some(image))
            }
        };
        let source = SourceRef {
            page: 0,
            bounds: source_bounds.and_then(|r| visible_bounds(&geometry, r)),
            span: SourceSpan::Objects(index..index + 1),
        };
        let block = block.map_or_else(
            || unknown(Reason::Unclassified),
            |image| image_block(&mut doc, &geometry, &source, image),
        );
        section.blocks.push(LocatedBlock {
            block,
            sources: vec![source],
            confidence: Confidence::Unknown,
        });
    }
    if !doc.diagnostics.is_empty() {
        doc.pages[0].extraction = Extraction::Partial;
    }
    doc.sections.push(section);
    doc.validate()?;
    Ok(doc)
}

fn text_block(
    doc: &mut Document,
    geometry: &PageGeometry,
    page_source: &SourceRef,
    glyphs: Vec<RawGlyph>,
) -> Result<LocatedBlock, InvalidDocument> {
    let mut inlines = Vec::new();
    let glyph_count = glyphs.len();
    for (index, glyph) in glyphs.into_iter().enumerate() {
        if glyph.index != index {
            return Err(InvalidDocument {
                violation: Violation::SourceReference,
                block: None,
            });
        }
        let source = SourceRef {
            page: 0,
            bounds: glyph
                .loose_bounds
                .or(glyph.tight_bounds)
                .and_then(|r| visible_bounds(geometry, r)),
            span: SourceSpan::Glyphs(index..index + 1),
        };
        let character = glyph.character();
        if character.is_none() {
            warn(
                doc,
                &source,
                Reason::InvalidUnicode,
                Some(Fallback::PlainText),
            );
        }
        let style = raw_text_style(&glyph);
        let style = text_style(doc, glyph.font_name, style);
        let character = character.unwrap_or(char::REPLACEMENT_CHARACTER);
        let origin = glyph
            .origin
            .and_then(|point| visible_point(geometry, point));
        let glyph_bounds = source.bounds;
        if let Some(Inline::Text(run)) = inlines.last_mut()
            && run.style == Some(style)
            && let Some(source) = &mut run.source
            && let SourceSpan::Glyphs(range) = &mut source.span
        {
            let start = run.text.len();
            run.text.push(character);
            run.glyphs.push(GlyphPosition {
                unicode_value: Some(glyph.unicode_value),
                generated: glyph.generated,
                bytes: start..run.text.len(),
                origin,
                bounds: glyph_bounds,
            });
            range.end = index + 1;
            // 每字框各自保留。合併後的 Run 只宣告來源範圍。
            source.bounds = None;
        } else {
            inlines.push(Inline::Text(TextRun {
                script_position: None,
                glyph_gap: None,
                word_gap: None,
                font_fallback: None,
                text: character.to_string(),
                style: Some(style),
                glyphs: vec![GlyphPosition {
                    unicode_value: Some(glyph.unicode_value),
                    generated: glyph.generated,
                    bytes: 0..character.len_utf8(),
                    origin,
                    bounds: glyph_bounds,
                }],
                source: Some(source),
            }));
        }
    }
    Ok(LocatedBlock {
        block: Block::Unknown(Unknown {
            reason: Reason::Unclassified,
            fallback: Fallback::PlainText,
            text: Some(Paragraph {
                lines: vec![TextLine {
                    inlines,
                    ..TextLine::default()
                }],
                ..Paragraph::default()
            }),
        }),
        sources: vec![SourceRef {
            span: SourceSpan::Glyphs(0..glyph_count),
            ..*page_source
        }],
        confidence: Confidence::Low,
    })
}

fn raw_text_style(glyph: &RawGlyph) -> TextStyle {
    let size = (glyph.font_size.is_finite() && glyph.font_size > 0.0).then_some(glyph.font_size);
    let weight = glyph
        .font_weight
        .filter(|weight| (1..=1000).contains(weight));
    let slant = glyph.italic_flag.then_some(Slant::Italic);
    let color = match glyph.paint {
        Some(TextPaint::Stroke | TextPaint::StrokeClip) => glyph.stroke,
        Some(TextPaint::Invisible | TextPaint::Clip) => None,
        _ => glyph.fill.or(glyph.stroke),
    };
    let extracted = StyleEvidence::Extracted;
    TextStyle {
        size,
        weight: weight.or(glyph.bold_flag.then_some(700)),
        slant,
        color,
        evidence: TextStyleEvidence {
            font: (!glyph.font_name.is_empty()).then_some(extracted),
            size: size.map(|_| extracted),
            weight: weight
                .map(|_| extracted)
                .or(glyph.bold_flag.then_some(StyleEvidence::Inferred)),
            slant: slant.map(|_| StyleEvidence::Inferred),
            color: color.map(|_| extracted),
        },
        ..TextStyle::default()
    }
}

fn image_block(
    doc: &mut Document,
    geometry: &PageGeometry,
    source: &SourceRef,
    image: RawImage,
) -> Block {
    let Some(raster) = image.raster else {
        warn(
            doc,
            source,
            Reason::MissingImage,
            Some(Fallback::SourceOnly),
        );
        return unknown(Reason::MissingImage);
    };
    let corners = image.corners.and_then(|[a, b, c]| {
        let points = [
            visible_point(geometry, a)?,
            visible_point(geometry, b)?,
            visible_point(geometry, c)?,
        ];
        crate::document_ir::valid_corners(points).then_some(points)
    });
    let bounds = source
        .bounds
        .filter(|b| b.max.x > b.min.x && b.max.y > b.min.y);
    let anchor = if bounds.is_some() || corners.is_some() {
        ImageAnchor::Page(source.page)
    } else {
        warn(doc, source, Reason::InvalidGeometry, None);
        ImageAnchor::Flow
    };

    let width_px = raster.pixels.width();
    let height_px = raster.pixels.height();
    let mut bytes = Cursor::new(Vec::new());
    if raster
        .pixels
        .write_to(&mut bytes, image::ImageFormat::Png)
        .is_err()
    {
        warn(
            doc,
            source,
            Reason::MissingImage,
            Some(Fallback::SourceOnly),
        );
        return unknown(Reason::MissingImage);
    }
    let alpha = if raster.source == RasterSource::WithoutMask {
        warn(doc, source, Reason::MissingMask, None);
        Alpha::MaskUnavailable
    } else if raster.pixels.color().has_alpha() {
        Alpha::Preserved
    } else {
        Alpha::Opaque
    };
    let clip = image_clip(doc, geometry, source, image.clip, bounds);
    let asset = AssetId(doc.assets.len());
    doc.assets.push(Asset {
        mime: AssetMime::Png,
        width_px,
        height_px,
        source_size: image.source_size.filter(|&(w, h)| w > 0 && h > 0),
        alpha,
        bytes: bytes.into_inner(),
        source: Some(source.clone()),
    });
    Block::Image(Figure {
        placement: ImagePlacement {
            asset,
            anchor,
            bounds,
            corners,
            opacity: None,
            clip,
        },
        caption: None,
    })
}

fn image_clip(
    doc: &mut Document,
    geometry: &PageGeometry,
    source: &SourceRef,
    clip: ImageClip,
    bounds: Option<crate::document_ir::Bounds>,
) -> PlacementClip {
    use crate::document_ir::Bounds;
    let page = Bounds {
        min: Point { x: 0.0, y: 0.0 },
        max: Point {
            x: geometry.displayed_width,
            y: geometry.displayed_height,
        },
    };
    let clip = match clip {
        ImageClip::Rectangle(rect) => match visible_bounds(geometry, rect) {
            Some(rect) => intersect(page, rect),
            None => return PlacementClip::Unknown,
        },
        ImageClip::NoPath => Some(page),
        ImageClip::Empty => return PlacementClip::OutsidePage,
        ImageClip::Unsupported => {
            warn(doc, source, Reason::ImageClipUnavailable, None);
            return PlacementClip::Unsupported;
        }
        ImageClip::Unobserved => return PlacementClip::Unknown,
    };
    if let (Some(clip), Some(bounds)) = (clip, bounds) {
        match intersect(clip, bounds) {
            Some(visible) if visible == bounds => PlacementClip::Uncropped,
            Some(visible) => PlacementClip::Rectangle(visible),
            None => PlacementClip::OutsidePage,
        }
    } else if clip.is_none() {
        PlacementClip::OutsidePage
    } else {
        PlacementClip::Unknown
    }
}

fn intersect(
    a: crate::document_ir::Bounds,
    b: crate::document_ir::Bounds,
) -> Option<crate::document_ir::Bounds> {
    let min = Point {
        x: a.min.x.max(b.min.x),
        y: a.min.y.max(b.min.y),
    };
    let max = Point {
        x: a.max.x.min(b.max.x),
        y: a.max.y.min(b.max.y),
    };
    (min.x < max.x && min.y < max.y).then_some(crate::document_ir::Bounds { min, max })
}

fn visible_point(geometry: &PageGeometry, point: crate::raw_page::Point) -> Option<Point> {
    let (x, y) = geometry.visible_point(point)?;
    (x.is_finite() && y.is_finite()).then_some(Point { x, y })
}

fn visible_bounds(geometry: &PageGeometry, rect: Rect) -> Option<crate::document_ir::Bounds> {
    let a = visible_point(geometry, (rect.x0, rect.y0))?;
    let b = visible_point(geometry, (rect.x1, rect.y1))?;
    bounds(Rect::new(a.x, a.y, b.x, b.y))
}

fn unknown(reason: Reason) -> Block {
    Block::Unknown(Unknown {
        reason,
        fallback: Fallback::SourceOnly,
        text: None,
    })
}

fn warn(doc: &mut Document, source: &SourceRef, reason: Reason, fallback: Option<Fallback>) {
    doc.diagnostics.push(Diagnostic {
        source: Some(source.clone()),
        stage: Stage::Projection,
        severity: Severity::Warning,
        reason,
        fallback,
        detail: None,
    });
}
