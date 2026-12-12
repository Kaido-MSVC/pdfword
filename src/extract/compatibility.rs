//! 將原始頁投影為現有 DOCX 分析器所需的資料。

use super::MAX_IMAGE_PX;
use crate::imgxform::{self, Placement};
use crate::layout::{figures, lines::is_cjk};
use crate::model::{Glyph, ImageItem, PageData, Rect, Ruling, VectorShape};
use crate::raw_page::{
    FillRule, PathPointKind, RawGlyph, RawImage, RawObject, RawPage, RawPath, Rgba, TextPaint,
};
use image::DynamicImage;
use std::io::Cursor;

struct PendingImage {
    pixels: DynamicImage,
    bounds: Rect,
    placement: Option<Placement>,
}

pub(super) struct PendingPage {
    data: PageData,
    images: Vec<PendingImage>,
}

impl PendingPage {
    pub(super) fn encode_images(mut self) -> PageData {
        self.data.images = self.images.into_iter().filter_map(encode_image).collect();
        self.data
    }
}

pub(super) fn project(page: RawPage, render: &dyn Fn(f32) -> Option<DynamicImage>) -> PendingPage {
    let width = page.geometry.displayed_width;
    let height = page.geometry.displayed_height;
    let mut data = PageData {
        width,
        height,
        glyphs: project_glyphs(page.glyphs, height),
        ..PageData::default()
    };
    let mut images = Vec::new();
    let mut shapes = Vec::new();
    for object in page.objects {
        match object {
            RawObject::Image(image) => images.extend(project_image(image, height)),
            RawObject::Path(path) => project_path(path, &mut data, &mut shapes),
        }
    }
    let regions = figures::detect(
        &shapes,
        &data.glyphs,
        &data.rulings,
        Rect::new(0.0, 0.0, width, height),
    );
    if !regions.is_empty()
        && let Some(bitmap) = render(width * 2.0)
    {
        apply_crops(&mut data, &mut images, &bitmap, &regions);
    }
    PendingPage { data, images }
}

fn rgb(color: Option<Rgba>) -> [u8; 3] {
    color.map_or([0; 3], |[r, g, b, _]| [r, g, b])
}

fn page_rect(bounds: Rect, height: f32) -> Rect {
    Rect::new(bounds.x0, height - bounds.y1, bounds.x1, height - bounds.y0)
}

fn project_glyphs(raw: Vec<RawGlyph>, height: f32) -> Vec<Glyph> {
    let mut glyphs = Vec::new();
    let mut pending_space = false;
    for glyph in raw {
        let Some(ch) = glyph.character() else {
            continue;
        };
        if ch.is_control() || ch.is_whitespace() {
            if ch == ' ' || ch == '　' {
                pending_space |= glyph.generated == Some(false);
            }
            continue;
        }
        let Some(bounds) = glyph.loose_bounds else {
            continue;
        };
        let (ox, oy) = glyph.origin.unwrap_or((bounds.x0, bounds.y0));
        let size = glyph.font_size;
        let mut bbox = page_rect(bounds, height);
        let baseline = height - oy;
        // 保留現有 DOCX 字框補正，原始頁的字框不受影響。
        if size > 0.5
            && (bbox.width() > 1.3 * size
                || bbox.height() > 1.6 * size
                || (bbox.x0 - ox).abs() > 0.25 * size)
        {
            let advance = if is_cjk(ch) {
                size
            } else {
                bbox.width().min(0.6 * size)
            };
            bbox = Rect::new(
                ox,
                baseline - 0.88 * size,
                ox + advance,
                baseline + 0.12 * size,
            );
        }
        let font = clean_font_name(&glyph.font_name);
        let bold = glyph.font_weight.is_some_and(|weight| weight >= 600)
            || glyph.paint == Some(TextPaint::FillStroke)
            || glyph.bold_flag
            || name_is_bold(&font);
        let italic = glyph.italic_flag || name_is_italic(&font);
        glyphs.push(Glyph {
            ch,
            bbox,
            baseline,
            size,
            font,
            bold,
            italic,
            color: rgb(glyph.fill),
            space_before: std::mem::take(&mut pending_space),
            underline: false,
        });
    }
    glyphs
}

fn project_image(image: RawImage, height: f32) -> Option<PendingImage> {
    let bounds = page_rect(image.bounds?, height);
    if bounds.width() < 4.0 || bounds.height() < 4.0 {
        return None;
    }
    let [(x, y), (right_x, right_y), (down_x, down_y)] = image.corners?;
    let top = height - y;
    let placement = Placement {
        origin: (x, top),
        cx: (right_x - x, (height - right_y) - top),
        ry: (down_x - x, (height - down_y) - top),
    };
    Some(PendingImage {
        pixels: image.raster?.pixels,
        bounds,
        placement: Some(placement),
    })
}

fn absent_or_white(color: Option<Rgba>) -> bool {
    color.is_some_and(|[r, g, b, a]| a == 0 || (r > 245 && g > 245 && b > 245))
}

fn project_path(path: RawPath, data: &mut PageData, shapes: &mut Vec<VectorShape>) {
    let Some(bounds) = path.bounds else { return };
    let height = data.height;
    let bbox = page_rect(bounds, height);
    let stroked = path.stroked.unwrap_or(false);
    let filled = path.fill_rule.is_some_and(|rule| rule != FillRule::None);
    if !stroked && (!filled || absent_or_white(path.fill)) {
        return;
    }
    let mut lines = Vec::new();
    let mut curve = false;
    let (mut current, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for segment in path.points {
        let point = (segment.point.0, height - segment.point.1);
        match segment.kind {
            PathPointKind::Move => start = point,
            PathPointKind::Line => lines.push((current.0, current.1, point.0, point.1)),
            PathPointKind::Bezier => curve = true,
            PathPointKind::Unknown => {}
        }
        current = point;
        if segment.closes_subpath {
            if (current.0 - start.0).abs() > 0.01 || (current.1 - start.1).abs() > 0.01 {
                lines.push((current.0, current.1, start.0, start.1));
            }
            current = start;
        }
    }
    let axis = lines
        .iter()
        .all(|&(x0, y0, x1, y1)| (x0 - x1).abs() < 0.8 || (y0 - y1).abs() < 0.8);
    if curve || !axis {
        let (bw, bh) = (bbox.width(), bbox.height());
        if filled && (2.0..=9.0).contains(&bw) && (2.0..=9.0).contains(&bh) && (bw - bh).abs() < 1.5
        {
            let size = bh * 2.5;
            data.glyphs.push(Glyph {
                ch: '•',
                bbox,
                baseline: bbox.cy() + 0.3 * size,
                size,
                font: String::new(),
                bold: false,
                italic: false,
                color: rgb(path.fill),
                space_before: false,
                underline: false,
            });
        } else {
            shapes.push(VectorShape {
                bbox,
                rect_only: false,
            });
        }
    } else if stroked && !absent_or_white(path.stroke) {
        for (x0, y0, x1, y1) in lines {
            if (y0 - y1).abs() < 0.8 && (x1 - x0).abs() > 3.0 {
                data.rulings.push(Ruling::horizontal(y0, x0, x1));
            } else if (x0 - x1).abs() < 0.8 && (y1 - y0).abs() > 3.0 {
                data.rulings.push(Ruling::vertical(x0, y0, y1));
            }
        }
    } else if filled {
        if bbox.height() <= 2.5 && bbox.width() > 5.0 {
            data.rulings
                .push(Ruling::horizontal(bbox.cy(), bbox.x0, bbox.x1));
        } else if bbox.width() <= 2.5 && bbox.height() > 5.0 {
            data.rulings
                .push(Ruling::vertical(bbox.cx(), bbox.y0, bbox.y1));
        } else {
            shapes.push(VectorShape {
                bbox,
                rect_only: true,
            });
            data.fills
                .extend(path.fill.map(|color| (bbox, rgb(Some(color)))));
        }
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "頁面點陣圖長邊限制為 4096 像素"
)]
#[expect(clippy::manual_midpoint, reason = "維持既有 DOCX 投影的框線中點運算")]
fn apply_crops(
    data: &mut PageData,
    images: &mut Vec<PendingImage>,
    bitmap: &DynamicImage,
    regions: &[Rect],
) {
    let sx = bitmap.width() as f32 / data.width;
    let sy = bitmap.height() as f32 / data.height;
    let crops: Vec<_> = regions
        .iter()
        .filter_map(|region| {
            let (x, width) = crop_axis(region.x0, region.width(), sx, bitmap.width())?;
            let (y, height) = crop_axis(region.y0, region.height(), sy, bitmap.height())?;
            Some(PendingImage {
                pixels: bitmap.crop_imm(x, y, width, height),
                bounds: *region,
                placement: None,
            })
        })
        .collect();
    let inside = |x, y| crops.iter().any(|crop| crop.bounds.contains_point(x, y));
    data.glyphs.retain(|g| !inside(g.bbox.cx(), g.bbox.cy()));
    data.rulings
        .retain(|r| !inside((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0));
    images.retain(|i| !inside(i.bounds.cx(), i.bounds.cy()));
    images.extend(crops);
}

fn encode_image(raw: PendingImage) -> Option<ImageItem> {
    let PendingImage {
        pixels,
        bounds: bbox,
        placement,
    } = raw;
    let pixels = if pixels.width().max(pixels.height()) > MAX_IMAGE_PX {
        pixels.resize(
            MAX_IMAGE_PX,
            MAX_IMAGE_PX,
            image::imageops::FilterType::Triangle,
        )
    } else {
        pixels
    };
    let mut rgba = pixels.into_rgba8();
    if let Some(placement) = placement {
        rgba = imgxform::apply(
            rgba,
            &placement,
            (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
            MAX_IMAGE_PX,
        )?;
    }
    let image = DynamicImage::ImageRgba8(rgba);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(ImageItem {
        bbox,
        png: png.into_inner(),
        px_w: image.width(),
        px_h: image.height(),
    })
}

/// 子集字型名稱去除 `ABCDEF+` 字首
pub fn clean_font_name(name: &str) -> String {
    let n = match name.split_once('+') {
        Some((p, rest)) if p.len() == 6 && p.chars().all(|c| c.is_ascii_uppercase()) => rest,
        _ => name,
    };
    n.trim().to_string()
}

fn name_is_bold(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    ["bold", "heavy", "black", "semibold", "demi", ",bold"]
        .iter()
        .any(|k| l.contains(k))
}

fn name_is_italic(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    l.contains("italic") || l.contains("oblique")
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    reason = "先驗證非負有限座標與 4096 像素內的點陣邊界，再截去小數"
)]
fn crop_axis(origin: f32, length: f32, scale: f32, extent: u32) -> Option<(u32, u32)> {
    let (start, pixels) = (origin * scale, length * scale);
    if !start.is_finite() || start < 0.0 || !pixels.is_finite() || pixels < 1.0 {
        return None;
    }
    // 點陣圖長邊受 MAX_FIGURE_RENDER_PX 限制，像素邊界可精確表示為 f32。
    if start >= extent as f32 {
        return None;
    }
    let start = start as u32;
    let pixels = pixels.min((extent - start) as f32) as u32;
    Some((start, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_prefix_removed() {
        assert_eq!(clean_font_name("ABCDEF+MingLiU"), "MingLiU");
        assert_eq!(clean_font_name("Arial+Bold"), "Arial+Bold");
        assert!(name_is_bold("Arial,Bold"));
        assert!(name_is_italic("TimesNewRoman-Italic"));
    }

    #[test]
    fn crop_axis_checks_bounds_before_quantizing() {
        assert_eq!(crop_axis(1.25, 2.25, 2.0, 10), Some((2, 4)));
        assert_eq!(crop_axis(4.5, 2.0, 2.0, 10), Some((9, 1)));
        assert_eq!(crop_axis(5.0, 2.0, 2.0, 10), None);
        assert_eq!(crop_axis(-2.0, 2.0, 2.0, 10), None);
        assert_eq!(crop_axis(0.0, 0.25, 2.0, 10), None);
        assert_eq!(crop_axis(0.0, f32::INFINITY, 2.0, 10), None);
    }
}
