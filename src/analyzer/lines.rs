use crate::document_ir::{
    Bounds, FontFallback, GlyphPosition, ImageAnchor, ImagePlacement, Inline, Paragraph, Point,
    ScriptPosition, SourceRef, SourceSpan, TextLine, TextRun, TextStyle, TextStyleId,
};
use crate::model::Rect;
use std::ops::Range;

/// 容差按較小字級計算，避免大標題吸收相鄰正文。
const BASELINE_TOLERANCE: f32 = 0.26;
const DEFAULT_EM: f32 = 12.0;

pub(super) struct Analysis {
    pub lines: Vec<Line>,
    pub body_size: f32,
}

pub(super) struct Line {
    pub ir: TextLine,
    pub sources: Vec<SourceRef>,
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub y: f32,
    pub size: f32,
    pub bold: bool,
    pub content_left: Option<f32>,
}

pub(super) struct Glyph<'a> {
    pub(super) index: usize,
    pub(super) text: &'a str,
    style: Option<TextStyleId>,
    pub(super) position: &'a GlyphPosition,
}

#[derive(Clone)]
pub(super) struct Cluster {
    span: Range<usize>,
    pub origin: Point,
    pub bounds: Option<Bounds>,
    size: f32,
    bold: bool,
    script: Option<ScriptPosition>,
    baseline: f32,
}

pub(super) struct Band {
    clusters: Vec<Cluster>,
    y: f32,
    size: f32,
}

pub(super) fn checked(lines: Vec<Line>, body_size: f32) -> Result<Analysis, &'static str> {
    check_alignment(lines.iter(), body_size)?;
    Ok(Analysis { lines, body_size })
}

pub(super) fn check_alignment<'a>(
    lines: impl Iterator<Item = &'a Line>,
    body_size: f32,
) -> Result<(), &'static str> {
    let mut previous: Option<&Line> = None;
    for b in lines {
        if let Some(a) = previous {
            let horizontal_gap = (a.left - b.right).max(b.left - a.right);
            if horizontal_gap > 2.0 * body_size
                && b.y - a.y < 2.0 * body_size
                && a.right - a.left > body_size
                && b.right - b.left > body_size
            {
                return Err("相鄰基線的文字區域未對齊，保留擷取順序");
            }
        }
        previous = Some(b);
    }
    Ok(())
}

pub(super) fn prepare<'a>(
    fallback: &'a Paragraph,
    styles: &[TextStyle],
) -> Result<(Vec<Glyph<'a>>, Vec<Cluster>, f32), &'static str> {
    let glyphs = glyphs(fallback);
    let clusters = clusters(&glyphs, styles)?;
    let mut sizes: Vec<_> = clusters
        .iter()
        .filter(|c| c.script.is_none())
        .map(|cluster| cluster.size)
        .collect();
    let body_size = median(&mut sizes).unwrap_or(DEFAULT_EM);
    Ok((glyphs, clusters, body_size))
}

pub(super) fn reconstruct_clusters(
    clusters: Vec<Cluster>,
    glyphs: &[Glyph<'_>],
) -> Result<Vec<Line>, &'static str> {
    bands(clusters)
        .into_iter()
        .map(|band| line(band, glyphs))
        .collect()
}

pub(super) fn bands(mut clusters: Vec<Cluster>) -> Vec<Band> {
    clusters.sort_unstable_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then_with(|| a.span.start.cmp(&b.span.start))
    });
    let mut bands: Vec<Band> = Vec::new();
    for cluster in clusters {
        if let Some(band) = bands.last_mut()
            && cluster.baseline - band.y <= band.size.min(cluster.size) * BASELINE_TOLERANCE
        {
            if cluster.script.is_none() {
                band.size = band.size.min(cluster.size);
            }
            band.clusters.push(cluster);
        } else {
            bands.push(Band {
                y: cluster.baseline,
                size: cluster.size,
                clusters: vec![cluster],
            });
        }
    }
    bands
}

pub(super) fn fragments(mut band: Band, glyphs: &[Glyph<'_>]) -> Result<Vec<Line>, &'static str> {
    sort_horizontal(&mut band.clusters);
    let mut output = Vec::new();
    let mut segment = Vec::new();
    for cluster in band.clusters {
        if segment
            .last()
            .is_some_and(|previous| wide_gap(previous, &cluster))
        {
            output.push(line(
                Band {
                    clusters: std::mem::take(&mut segment),
                    ..band
                },
                glyphs,
            )?);
        }
        segment.push(cluster);
    }
    if !segment.is_empty() {
        output.push(line(
            Band {
                clusters: segment,
                ..band
            },
            glyphs,
        )?);
    }
    Ok(output)
}

fn wide_gap(a: &Cluster, b: &Cluster) -> bool {
    let em = a.size.min(b.size);
    match (a.bounds, b.bounds) {
        (Some(left), Some(right)) => right.min.x - left.max.x > 2.0 * em,
        _ => b.origin.x - a.origin.x > 3.0 * em,
    }
}

fn sort_horizontal(clusters: &mut [Cluster]) {
    clusters.sort_unstable_by(|a, b| {
        a.origin
            .x
            .total_cmp(&b.origin.x)
            .then_with(|| a.span.start.cmp(&b.span.start))
    });
}

fn glyphs(paragraph: &Paragraph) -> Vec<Glyph<'_>> {
    paragraph
        .lines
        .iter()
        .flat_map(|line| &line.inlines)
        .filter_map(|inline| {
            let Inline::Text(run) = inline else {
                return None;
            };
            let Some(SourceRef {
                span: SourceSpan::Glyphs(range),
                ..
            }) = &run.source
            else {
                return None;
            };
            Some(
                range
                    .clone()
                    .zip(&run.glyphs)
                    .map(|(index, position)| Glyph {
                        index,
                        position,
                        style: run.style,
                        text: &run.text[position.bytes.clone()],
                    }),
            )
        })
        .flatten()
        .collect()
}

fn clusters(glyphs: &[Glyph<'_>], styles: &[TextStyle]) -> Result<Vec<Cluster>, &'static str> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for (offset, glyph) in glyphs.iter().enumerate() {
        if glyph
            .text
            .chars()
            .all(|ch| ch.is_whitespace() || attached_mark(ch))
        {
            if let Some(previous) = clusters.last_mut() {
                previous.span.end = offset + 1;
            }
            continue;
        }
        let Some(origin) = glyph.position.origin.filter(|p| sane(*p)) else {
            return Err("非空白字形缺少可用的基線原點，保留擷取順序");
        };
        let style = glyph.style.and_then(|index| styles.get(index.0));
        let start = if clusters.is_empty() { 0 } else { offset };
        clusters.push(Cluster {
            span: start..offset + 1,
            origin,
            baseline: origin.y,
            script: None,
            bounds: glyph.position.bounds.filter(|b| sane(b.min) && sane(b.max)),
            size: style
                .and_then(|s| s.size)
                .unwrap_or(DEFAULT_EM)
                .clamp(1.0, 1000.0),
            bold: style
                .and_then(|s| s.weight)
                .is_some_and(|weight| weight >= 600),
        });
    }
    if clusters.is_empty() {
        return Err("缺少可定位的非空白字形，保留擷取順序");
    }
    mark_scripts(&mut clusters);
    Ok(clusters)
}

fn mark_scripts(clusters: &mut [Cluster]) {
    // 兩側正常大小字形及同基線證據可避免把鄰行小字當作上下標。
    const LOOKAROUND: usize = 8;
    for index in 1..clusters.len().saturating_sub(1) {
        let (before, rest) = clusters.split_at_mut(index);
        let Some((current, after)) = rest.split_first_mut() else {
            continue;
        };
        let neighbor = |other: &&Cluster| {
            other.size >= 1.28 * current.size && other.size <= 2.5 * current.size
        };
        let Some(left) = before.iter().rev().take(LOOKAROUND).find(neighbor) else {
            continue;
        };
        let Some(right) = after.iter().take(LOOKAROUND).find(neighbor) else {
            continue;
        };
        let em = left.size.min(right.size);
        let (Some(a), Some(b), Some(c)) = (left.bounds, current.bounds, right.bounds) else {
            continue;
        };
        let offset = current.origin.y - left.origin.y;
        if (left.size - right.size).abs() > 0.12 * em
            || (left.origin.y - right.origin.y).abs() > 0.08 * em
            || !(0.24 * em..=0.64 * em).contains(&offset.abs())
            || !(-0.22 * em..=0.85 * em).contains(&(b.min.x - a.max.x))
            || !(-0.22 * em..=0.85 * em).contains(&(c.min.x - b.max.x))
            || current.origin.x <= left.origin.x
            || current.origin.x >= right.origin.x
        {
            continue;
        }
        current.baseline = left.origin.y;
        current.script = Some(if offset < 0.0 {
            ScriptPosition::Superscript
        } else {
            ScriptPosition::Subscript
        });
    }
}

fn sane(point: Point) -> bool {
    // 避免異常原點在差分與聯集運算時失去有效精度。
    point.x.abs() <= 10_000_000.0 && point.y.abs() <= 10_000_000.0
}

fn attached_mark(ch: char) -> bool {
    matches!(ch, '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{200c}'..='\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{3099}'..='\u{309a}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{fe20}'..='\u{fe2f}' | '\u{e0100}'..='\u{e01ef}')
}

fn line(mut band: Band, glyphs: &[Glyph<'_>]) -> Result<Line, &'static str> {
    sort_horizontal(&mut band.clusters);
    let mut output = TextLine::default();
    let mut text = String::new();
    let mut previous: Option<&Cluster> = None;
    let mut content_left = None;
    let mut seen_text = false;
    let mut seen_separator = false;
    let mut extents = None;
    let japanese = band.clusters.iter().any(|c| {
        glyphs[c.span.clone()]
            .iter()
            .flat_map(|g| g.text.chars())
            .any(is_kana)
    });
    let han_fallback = if japanese {
        FontFallback::Japanese
    } else {
        FontFallback::Han
    };
    for cluster in &band.clusters {
        if let Some(before) = previous
            && let (Some(a), Some(b)) = (before.bounds, cluster.bounds)
        {
            let gap = b.min.x - a.max.x;
            let em = before.size.min(cluster.size);
            if gap > em * 2.0 {
                return Err("同一基線有大幅水平間隔，可能涉及欄位或表格");
            }
            let next = glyphs[cluster.span.start].text.chars().next();
            if before.script.is_none()
                && cluster.script.is_none()
                && gap >= em * 0.23
                && word_boundary(text.chars().next_back(), next)
            {
                output.inlines.push(Inline::InferredSpace);
                text.push(' ');
                seen_separator = true;
            }
        }
        if content_left.is_none() && seen_separator {
            content_left = Some(cluster.origin.x);
        }
        let bounds = cluster.bounds.unwrap_or(Bounds {
            min: cluster.origin,
            max: cluster.origin,
        });
        extents = Some(extents.map_or(bounds, |previous| union(previous, bounds)));
        for glyph in &glyphs[cluster.span.clone()] {
            let separator = glyph.text.chars().all(char::is_whitespace);
            seen_separator |= seen_text && separator;
            seen_text |= !separator;
            let fallback = glyph
                .text
                .chars()
                .find_map(|ch| font_fallback(ch, han_fallback));
            append(&mut output.inlines, glyph, cluster.script, fallback);
            text.push_str(glyph.text);
        }
        previous = Some(cluster);
    }
    let bounds = extents.ok_or("基線無可用字形")?;
    let (left, right) = (bounds.min.x, bounds.max.x);
    output.bounds = Some(bounds);
    output.baseline = (right > left).then_some([
        Point { x: left, y: band.y },
        Point {
            x: right,
            y: band.y,
        },
    ]);
    let sources = output
        .inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Text(run) => run.source.clone(),
            _ => None,
        })
        .collect();
    let bold =
        band.clusters.iter().filter(|cluster| cluster.bold).count() > band.clusters.len() / 2;
    let mut sizes: Vec<_> = band.clusters.iter().map(|cluster| cluster.size).collect();
    Ok(Line {
        ir: output,
        sources,
        text,
        left,
        right,
        y: band.y,
        size: median(&mut sizes).unwrap_or(DEFAULT_EM),
        bold,
        content_left,
    })
}

/// 將橫向間隔兩側原本各自定位的文字接回同一條基線。
pub(super) fn join_inline(
    left: &mut Line,
    right: Line,
    mut image: ImagePlacement,
    source: SourceRef,
) {
    image.anchor = ImageAnchor::Inline;
    left.ir.inlines.push(Inline::Image(image));
    left.ir.inlines.extend(right.ir.inlines);
    left.ir.bounds = left
        .ir
        .bounds
        .zip(right.ir.bounds)
        .map(|(a, b)| union(a, b));
    if let (Some([_, end]), Some([_, right])) = (&mut left.ir.baseline, right.ir.baseline) {
        end.x = right.x;
    }
    left.text.push_str(&right.text);
    left.right = right.right;
    left.sources.push(source);
    left.sources.extend(right.sources);
}

pub(super) fn insert_inline(
    line: &mut Line,
    mut image: ImagePlacement,
    source: SourceRef,
    gap: Rect,
) -> bool {
    let mut before = None;
    let mut after = None;
    for (index, inline) in line.ir.inlines.iter().enumerate() {
        let Inline::Text(run) = inline else { continue };
        for (offset, glyph) in run.glyphs.iter().enumerate() {
            if run.text[glyph.bytes.clone()]
                .chars()
                .all(char::is_whitespace)
            {
                continue;
            }
            let Some(bounds) = glyph.bounds else {
                return false;
            };
            if bounds.max.x <= gap.x0 + 0.3 {
                before = Some(bounds.max.x);
            } else if bounds.min.x >= gap.x1 - 0.3 {
                after = Some((index, offset, bounds.min.x));
                break;
            } else {
                return false;
            }
        }
        if after.is_some() {
            break;
        }
    }
    let (Some(left), Some((index, offset, right))) = (before, after) else {
        return false;
    };
    if (gap.x0 - left).max(right - gap.x1) > 0.6 * line.size {
        return false;
    }
    image.anchor = ImageAnchor::Inline;
    if offset == 0 {
        if index > 0 && matches!(line.ir.inlines[index - 1], Inline::InferredSpace) {
            line.ir.inlines[index - 1] = Inline::Image(image);
        } else {
            line.ir.inlines.insert(index, Inline::Image(image));
        }
    } else {
        let Inline::Text(run) = &mut line.ir.inlines[index] else {
            return false;
        };
        let Some(SourceRef {
            span: SourceSpan::Glyphs(range),
            bounds,
            page,
        }) = &mut run.source
        else {
            return false;
        };
        let start = range.start + offset;
        let source = SourceRef {
            page: *page,
            bounds: None,
            span: SourceSpan::Glyphs(start..range.end),
        };
        range.end = start;
        *bounds = None;
        let split = run.glyphs[offset].bytes.start;
        let mut glyphs = run.glyphs.split_off(offset);
        for glyph in &mut glyphs {
            glyph.bytes = glyph.bytes.start - split..glyph.bytes.end - split;
        }
        let right = TextRun {
            text: run.text.split_off(split),
            glyphs,
            source: Some(source),
            style: run.style,
            font_fallback: run.font_fallback,
            script_position: run.script_position,
            glyph_gap: None,
            word_gap: None,
        };
        line.ir.inlines.insert(index + 1, Inline::Image(image));
        line.ir.inlines.insert(index + 2, Inline::Text(right));
    }
    line.sources.push(source);
    true
}

fn is_kana(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}')
}

fn font_fallback(ch: char, han_fallback: FontFallback) -> Option<FontFallback> {
    match ch {
        _ if is_kana(ch) => Some(FontFallback::Japanese),
        '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}' => {
            Some(han_fallback)
        }
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7af}' => {
            Some(FontFallback::Korean)
        }
        _ if ch.is_ascii_alphanumeric() || matches!(ch, '\u{00c0}'..='\u{024f}') => {
            Some(FontFallback::Latin)
        }
        _ => None,
    }
}

fn append(
    inlines: &mut Vec<Inline>,
    glyph: &Glyph<'_>,
    script_position: Option<ScriptPosition>,
    font_fallback: Option<FontFallback>,
) {
    let position = |start| GlyphPosition {
        bytes: start..start + glyph.text.len(),
        ..glyph.position.clone()
    };
    if let Some(Inline::Text(run)) = inlines.last_mut()
        && run.style == glyph.style
        && run.script_position == script_position
        && (font_fallback.is_none() || run.font_fallback == font_fallback)
        && let Some(SourceRef {
            span: SourceSpan::Glyphs(range),
            bounds,
            ..
        }) = &mut run.source
        && range.end == glyph.index
    {
        run.glyphs.push(position(run.text.len()));
        run.text.push_str(glyph.text);
        range.end += 1;
        *bounds = None;
        return;
    }
    inlines.push(Inline::Text(TextRun {
        script_position,
        font_fallback,
        glyph_gap: None,
        word_gap: None,
        text: glyph.text.into(),
        style: glyph.style,
        source: Some(SourceRef {
            page: 0,
            bounds: glyph.position.bounds,
            span: SourceSpan::Glyphs(glyph.index..glyph.index + 1),
        }),
        glyphs: vec![position(0)],
    }));
}

fn word_boundary(left: Option<char>, right: Option<char>) -> bool {
    left.is_some_and(|ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, ',' | ';' | ':' | '.' | '!' | '?' | ')')
    }) && right.is_some_and(|ch| {
        ch.is_ascii_alphabetic()
            || (ch.is_ascii_digit() && left.is_some_and(|c| c.is_ascii_alphanumeric()))
    })
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    Bounds {
        min: Point {
            x: a.min.x.min(b.min.x),
            y: a.min.y.min(b.min.y),
        },
        max: Point {
            x: a.max.x.max(b.max.x),
            y: a.max.y.max(b.max.y),
        },
    }
}

fn median(values: &mut [f32]) -> Option<f32> {
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f32::total_cmp).1)
}

pub(super) fn original_text(glyphs: &[Glyph<'_>]) -> Paragraph {
    let mut line = TextLine::default();
    for glyph in glyphs {
        append(&mut line.inlines, glyph, None, None);
    }
    Paragraph {
        style: None,
        lines: vec![line],
    }
}
