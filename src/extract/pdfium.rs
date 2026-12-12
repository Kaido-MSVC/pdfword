//! `PDFium` 型別、`DLL` 載入、頁面存取及原始資料對應集中於此。

use super::{ExtractError, MAX_IMAGE_PX};
use crate::model::Rect;
use crate::raw_page::{
    FillRule, ImageClip, PageGeometry, PathPoint, PathPointKind, Point, RasterSource, RawGlyph,
    RawImage, RawObject, RawPage, RawPath, RawRaster, Rgba, Rotation, TextPaint,
};
use image::DynamicImage;
use pdfium_render::prelude::*;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
static INIT: Mutex<()> = Mutex::new(());
static GATE: Mutex<()> = Mutex::new(());

const MAX_FIGURE_RENDER_PX: u16 = 4096;
// 限制兩條路徑的原生解碼來源尺寸及單頁保留的解碼像素。
const MAX_SOURCE_IMAGE_PIXELS: u64 = 36_000_000;
const MAX_PAGE_RASTER_PIXELS: u64 = 24_000_000;
const MAX_DOCUMENT_PAGES: usize = 4096;

impl From<PdfiumError> for ExtractError {
    fn from(error: PdfiumError) -> Self {
        match error {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                Self::Password
            }
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
                Self::Other("PDF 格式錯誤或檔案已損毀".into())
            }
            other => Self::Other(format!("PDFium 錯誤：{other:?}")),
        }
    }
}

/// 載入指定資料夾的 `pdfium.dll`。
///
/// # Errors
/// 初始化鎖失效或無法載入 `DLL` 時回傳錯誤。
pub fn init(dir: &Path) -> Result<(), String> {
    let _init = INIT
        .lock()
        .map_err(|_| "PDFium 初始化鎖已失效".to_owned())?;
    if PDFIUM.get().is_some() {
        return Ok(());
    }
    let absolute_dir =
        std::path::absolute(dir).map_err(|error| format!("無法確認 PDFium 的資料夾：{error}"))?;
    let bindings =
        Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&absolute_dir))
            .map_err(|error| format!("無法載入 pdfium.dll：{error:?}"))?;
    PDFIUM.get_or_init(|| Pdfium::new(bindings));
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum ImageCoverage {
    Original,
    Docx,
}

pub(super) fn read_pages<T>(
    path: &Path,
    cancel: &AtomicBool,
    coverage: ImageCoverage,
    project: impl FnMut(RawPage, &dyn Fn(f32) -> Option<DynamicImage>) -> T,
    on_page: impl FnMut(T, usize, usize) -> Result<(), ExtractError>,
) -> Result<(), ExtractError> {
    let source = super::read_source(path)?;
    read_bytes(&source, cancel, coverage, project, on_page)
}

pub(super) fn read_bytes<T>(
    bytes: &[u8],
    cancel: &AtomicBool,
    coverage: ImageCoverage,
    mut project: impl FnMut(RawPage, &dyn Fn(f32) -> Option<DynamicImage>) -> T,
    mut on_page: impl FnMut(T, usize, usize) -> Result<(), ExtractError>,
) -> Result<(), ExtractError> {
    let pdfium = PDFIUM
        .get()
        .ok_or_else(|| ExtractError::Other("PDFium 尚未初始化".into()))?;
    let doc = {
        let _guard = GATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pdfium.load_pdf_from_byte_slice(bytes, None)?
    };
    let result = (|| {
        let total = {
            let _guard = GATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            doc.pages().len()
        };
        let count = usize::try_from(total)
            .map_err(|_| ExtractError::Other(format!("PDF 頁數超出範圍：{total}")))?;
        if count == 0 || count > MAX_DOCUMENT_PAGES {
            return Err(ExtractError::Other(format!(
                "PDF 須有 1 至 {MAX_DOCUMENT_PAGES} 頁"
            )));
        }
        for (index, page_index) in (0..total).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(ExtractError::Cancelled);
            }
            let data = {
                let _guard = GATE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut page = doc.pages().get(page_index)?;
                page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
                let raw = read_page(&page, &doc, index, coverage)?;
                project(raw, &|width| render(&page, width))
            };
            on_page(data, index + 1, count)?;
        }
        Ok(())
    })();
    // 文件在成功、取消或錯誤後都在同一把鎖中關閉。
    let _guard = GATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    drop(doc);
    result
}

fn render(page: &PdfPage<'_>, width: f32) -> Option<DynamicImage> {
    let max_px = i32::from(MAX_FIGURE_RENDER_PX);
    let target = width.clamp(1.0, f32::from(MAX_FIGURE_RENDER_PX)).trunc();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "渲染寬度已限制在 1 至 4096"
    )]
    let target = target as i32;
    let config = PdfRenderConfig::new()
        .set_target_width(target)
        .set_maximum_width(max_px)
        .set_maximum_height(max_px);
    page.render_with_config(&config)
        .and_then(|bitmap| bitmap.as_image())
        .ok()
}

fn read_page(
    page: &PdfPage<'_>,
    doc: &PdfDocument<'_>,
    index: usize,
    coverage: ImageCoverage,
) -> Result<RawPage, ExtractError> {
    let displayed_width = page.width().value;
    let displayed_height = page.height().value;
    if !(displayed_width.is_normal()
        && displayed_height.is_normal()
        && displayed_width > 0.0
        && displayed_height > 0.0)
    {
        return Err(ExtractError::Other(format!(
            "PDF 頁面尺寸無效：{displayed_width} × {displayed_height} pt"
        )));
    }
    let boxes = page.boundaries();
    let geometry = PageGeometry {
        displayed_width,
        displayed_height,
        media_box: boxes.media().ok().and_then(|item| native_rect(item.bounds)),
        crop_box: boxes.crop().ok().and_then(|item| native_rect(item.bounds)),
        visible_box: boxes
            .bounding()
            .ok()
            .and_then(|item| native_rect(item.bounds)),
        rotation: page.rotation().ok().map(|rotation| match rotation {
            PdfPageRenderRotation::None => Rotation::None,
            PdfPageRenderRotation::Degrees90 => Rotation::Clockwise90,
            PdfPageRenderRotation::Degrees180 => Rotation::Clockwise180,
            PdfPageRenderRotation::Degrees270 => Rotation::Clockwise270,
        }),
    };
    let text = page.text()?;
    let glyphs = text
        .chars()
        .iter()
        .enumerate()
        .map(|(index, ch)| read_glyph(&ch, index))
        .collect();
    let mut raw = RawPage {
        index,
        geometry,
        glyphs,
        objects: Vec::new(),
        skipped_forms: 0,
    };
    let mut raster_budget = MAX_PAGE_RASTER_PIXELS;
    for mut object in page.objects().iter() {
        read_object(
            &mut object,
            doc,
            ObjectGeometry {
                transforms: &[],
                clip: ImageClip::NoPath,
            },
            &mut raw,
            coverage,
            &mut raster_budget,
        )?;
    }
    Ok(raw)
}

fn native_rect(rect: PdfRect) -> Option<Rect> {
    let points = [
        rect.left().value,
        rect.bottom().value,
        rect.right().value,
        rect.top().value,
    ];
    points
        .iter()
        .all(|x| x.is_finite())
        .then(|| Rect::new(points[0], points[1], points[2], points[3]))
}

fn rgba(color: PdfColor) -> Rgba {
    [color.red(), color.green(), color.blue(), color.alpha()]
}

fn read_glyph(ch: &PdfPageTextChar<'_>, index: usize) -> RawGlyph {
    use PdfFontWeight::{
        Custom, Weight100, Weight200, Weight300, Weight400Normal, Weight500, Weight600,
        Weight700Bold, Weight800, Weight900,
    };
    use PdfPageTextRenderMode as Mode;
    let unicode_value = ch.unicode_value();
    let generated = ch.is_generated().ok();
    let mut raw = RawGlyph {
        index,
        unicode_value,
        generated,
        loose_bounds: ch.loose_bounds().ok().and_then(native_rect),
        tight_bounds: ch.tight_bounds().ok().and_then(native_rect),
        origin: ch
            .origin()
            .ok()
            .map(|(x, y)| (x.value, y.value))
            .filter(|(x, y)| x.is_finite() && y.is_finite()),
        angle_degrees: ch.angle_degrees().ok().filter(|x| x.is_finite()),
        font_name: String::new(),
        font_size: 0.0,
        unscaled_font_size: 0.0,
        font_weight: None,
        bold_flag: false,
        italic_flag: false,
        paint: None,
        fill: None,
        stroke: None,
    };
    // PDFium 產生的換行／空格沒有原始字型及文字物件。
    if generated == Some(true)
        && raw
            .character()
            .is_some_and(|c| c.is_control() || c.is_whitespace())
    {
        return raw;
    }
    raw.font_name = ch.font_name();
    raw.font_size = ch.scaled_font_size().value;
    raw.unscaled_font_size = ch.unscaled_font_size().value;
    raw.font_weight = ch.font_weight().map(|weight| match weight {
        Weight100 => 100,
        Weight200 => 200,
        Weight300 => 300,
        Weight400Normal => 400,
        Weight500 => 500,
        Weight600 => 600,
        Weight700Bold => 700,
        Weight800 => 800,
        Weight900 => 900,
        Custom(value) => value,
    });
    raw.bold_flag = ch.font_is_bold_reenforced();
    raw.italic_flag = ch.font_is_italic();
    raw.paint = ch.render_mode().ok().and_then(|mode| {
        Some(match mode {
            Mode::FilledUnstroked => TextPaint::Fill,
            Mode::StrokedUnfilled => TextPaint::Stroke,
            Mode::FilledThenStroked => TextPaint::FillStroke,
            Mode::Invisible => TextPaint::Invisible,
            Mode::FilledUnstrokedClipping => TextPaint::FillClip,
            Mode::StrokedUnfilledClipping => TextPaint::StrokeClip,
            Mode::FilledThenStrokedClipping => TextPaint::FillStrokeClip,
            Mode::InvisibleClipping => TextPaint::Clip,
            Mode::Unknown => return None,
        })
    });
    raw.fill = ch.fill_color().ok().map(rgba);
    raw.stroke = ch.stroke_color().ok().map(rgba);
    raw
}

fn apply_chain(chain: &[PdfMatrix], (x, y): Point) -> Point {
    let (x, y) = chain
        .iter()
        .fold((PdfPoints::new(x), PdfPoints::new(y)), |(x, y), matrix| {
            matrix.apply_to_points(x, y)
        });
    (x.value, y.value)
}

#[derive(Clone, Copy)]
struct ObjectGeometry<'a> {
    transforms: &'a [PdfMatrix],
    clip: ImageClip,
}

fn read_object(
    object: &mut PdfPageObject<'_>,
    doc: &PdfDocument<'_>,
    parent: ObjectGeometry<'_>,
    raw: &mut RawPage,
    coverage: ImageCoverage,
    raster_budget: &mut u64,
) -> Result<(), ExtractError> {
    let parents = parent.transforms;
    if let Some(form) = object.as_x_object_form_object() {
        if parents.len() < 8 {
            let matrix = form.matrix().ok();
            let mut chain = vec![matrix.unwrap_or(PdfMatrix::IDENTITY)];
            chain.extend_from_slice(parents);
            let clip = match coverage {
                ImageCoverage::Original if matrix.is_none() => ImageClip::Unsupported,
                ImageCoverage::Original => combine_clips(parent.clip, image_clip(object, parents)),
                ImageCoverage::Docx => ImageClip::Unobserved,
            };
            let geometry = ObjectGeometry {
                transforms: &chain,
                clip,
            };
            for mut child in form.iter() {
                read_object(&mut child, doc, geometry, raw, coverage, raster_budget)?;
            }
        } else {
            raw.skipped_forms += 1;
        }
        return Ok(());
    }
    let bounds = || {
        object.bounds().ok().and_then(|quad| {
            let rect = parents
                .iter()
                .fold(quad.to_rect(), |rect, matrix| rect.transform(*matrix));
            native_rect(rect)
        })
    };
    if let Some(path) = object.as_path_object() {
        let mut path = read_path(path, parents, bounds());
        if matches!(coverage, ImageCoverage::Original) && path.stroked == Some(false) {
            path.clip = combine_clips(parent.clip, image_clip(object, parents));
        }
        raw.objects.push(RawObject::Path(path));
    } else if object.as_image_object().is_some() {
        let bounds = bounds();
        let clip = match coverage {
            ImageCoverage::Original => combine_clips(parent.clip, image_clip(object, parents)),
            ImageCoverage::Docx => ImageClip::Unobserved,
        };
        if let Some(image) = object.as_image_object_mut() {
            let corners = image.matrix().ok().map(|matrix| {
                let mut chain = vec![matrix];
                chain.extend_from_slice(parents);
                [(0.0, 1.0), (1.0, 1.0), (0.0, 0.0)].map(|p| apply_chain(&chain, p))
            });
            let source_size = image
                .width()
                .ok()
                .zip(image.height().ok())
                .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)))
                .filter(|&(w, h)| w > 0 && h > 0);
            let decode = match coverage {
                ImageCoverage::Original => true,
                ImageCoverage::Docx => bounds.is_some_and(|bounds| {
                    let height = raw.geometry.displayed_height;
                    bounds.width() >= 4.0 && (height - bounds.y0) - (height - bounds.y1) >= 4.0
                }),
            };
            let raster = match source_size.filter(|_| decode) {
                Some(size) => budgeted_image(image, doc, size, coverage, raster_budget)?,
                None => None,
            };
            raw.objects.push(RawObject::Image(RawImage {
                bounds,
                clip,
                corners,
                source_size,
                raster,
            }));
        }
    }
    Ok(())
}

fn read_path(path: &PdfPagePathObject<'_>, parents: &[PdfMatrix], bounds: Option<Rect>) -> RawPath {
    let mut chain = vec![path.matrix().unwrap_or(PdfMatrix::IDENTITY)];
    chain.extend_from_slice(parents);
    let points = path
        .segments()
        .iter()
        .map(|segment| {
            let (x, y) = segment.point();
            let point = apply_chain(&chain, (x.value, y.value));
            let kind = match segment.segment_type() {
                PdfPathSegmentType::MoveTo => PathPointKind::Move,
                PdfPathSegmentType::LineTo => PathPointKind::Line,
                PdfPathSegmentType::BezierTo => PathPointKind::Bezier,
                PdfPathSegmentType::Unknown => PathPointKind::Unknown,
            };
            PathPoint {
                point,
                kind,
                closes_subpath: segment.is_close(),
            }
        })
        .collect();
    let fill_rule = path.fill_mode().ok().map(|mode| match mode {
        PdfPathFillMode::None => FillRule::None,
        PdfPathFillMode::EvenOdd => FillRule::EvenOdd,
        PdfPathFillMode::Winding => FillRule::Winding,
    });
    RawPath {
        clip: ImageClip::Unobserved,
        bounds,
        points,
        stroked: path.is_stroked().ok(),
        fill_rule,
        fill: path.fill_color().ok().map(rgba),
        stroke: path.stroke_color().ok().map(rgba),
        stroke_width: path.stroke_width().ok().map(|width| width.value),
    }
}

fn budgeted_image(
    image: &mut PdfPageImageObject<'_>,
    doc: &PdfDocument<'_>,
    size: (u32, u32),
    coverage: ImageCoverage,
    budget: &mut u64,
) -> Result<Option<RawRaster>, ExtractError> {
    let (width, height) = target_image_size(size);
    let target = u64::from(width.unsigned_abs()) * u64::from(height.unsigned_abs());
    let source = u64::from(size.0) * u64::from(size.1);
    if source > MAX_SOURCE_IMAGE_PIXELS || target > *budget {
        return match coverage {
            ImageCoverage::Original => Ok(None),
            ImageCoverage::Docx => Err(ExtractError::Other("PDF 圖片超過解碼像素上限".into())),
        };
    }
    *budget -= target;
    decode_image(image, doc, size)
}

fn image_clip(object: &PdfPageObject<'_>, parents: &[PdfMatrix]) -> ImageClip {
    const MAX_CLIP_PATHS: u16 = 8;
    let Some(clip) = object.get_clip_path() else {
        return ImageClip::NoPath;
    };
    if clip.len() > MAX_CLIP_PATHS {
        return ImageClip::Unsupported;
    }
    clip.as_range().fold(ImageClip::NoPath, |result, index| {
        let rectangle = clip.get(index).ok().and_then(|path| {
            if !matches!(path.len(), 4 | 5) {
                return None;
            }
            let mut points = Vec::with_capacity(5);
            let mut closed = false;
            for index in path.as_range() {
                let segment = path.get(index).ok()?;
                let expected = if index == 0 {
                    PdfPathSegmentType::MoveTo
                } else {
                    PdfPathSegmentType::LineTo
                };
                if segment.segment_type() != expected || closed {
                    return None;
                }
                let (x, y) = segment.point();
                let (x, y) = apply_chain(parents, (x.value, y.value));
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                points.push((x, y));
                closed = segment.is_close();
            }
            closed.then(|| rectangle_clip(&mut points)).flatten()
        });
        combine_clips(
            result,
            rectangle.map_or(ImageClip::Unsupported, ImageClip::Rectangle),
        )
    })
}

fn combine_clips(a: ImageClip, b: ImageClip) -> ImageClip {
    match (a, b) {
        (ImageClip::Empty, _) | (_, ImageClip::Empty) => ImageClip::Empty,
        (ImageClip::Unsupported, _) | (_, ImageClip::Unsupported) => ImageClip::Unsupported,
        (ImageClip::Rectangle(a), ImageClip::Rectangle(b)) => {
            let (x0, y0) = (a.x0.max(b.x0), a.y0.max(b.y0));
            let (x1, y1) = (a.x1.min(b.x1), a.y1.min(b.y1));
            if x0 < x1 && y0 < y1 {
                ImageClip::Rectangle(Rect::new(x0, y0, x1, y1))
            } else {
                ImageClip::Empty
            }
        }
        (ImageClip::NoPath, other) | (other, ImageClip::NoPath) => other,
        _ => ImageClip::Unobserved,
    }
}

#[expect(clippy::float_cmp, reason = "僅接受端點座標相同的軸對齊原始路徑")]
fn rectangle_clip(points: &mut Vec<Point>) -> Option<Rect> {
    if points.len() == 5 && points.first() == points.last() {
        points.pop();
    }
    let [a, b, c, d] = points.as_slice() else {
        return None;
    };
    let bounds = Rect::new(a.0, a.1, c.0, c.1);
    let axis_aligned = [(a, b), (b, c), (c, d), (d, a)]
        .into_iter()
        .all(|(p, q)| (p.0 == q.0) != (p.1 == q.1));
    (axis_aligned && bounds.width() > 0.0 && bounds.height() > 0.0).then_some(bounds)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "維持既有比例及像素捨入，解碼尺寸受 3000 px 限制"
)]
fn target_image_size((width, height): (u32, u32)) -> (i32, i32) {
    let scale = (MAX_IMAGE_PX as f32 / width.max(height) as f32).min(1.0);
    (
        ((width as f32 * scale).round() as i32).max(1),
        ((height as f32 * scale).round() as i32).max(1),
    )
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "傳入矩陣的尺寸是 3000 以內的整數"
)]
fn decode_image(
    image: &mut PdfPageImageObject<'_>,
    doc: &PdfDocument<'_>,
    size: (u32, u32),
) -> Result<Option<RawRaster>, ExtractError> {
    let (tw, th) = target_image_size(size);
    if let Ok(matrix) = image.matrix()
        && image
            .reset_matrix(PdfMatrix::new(tw as f32, 0.0, 0.0, th as f32, 0.0, 0.0))
            .is_ok()
    {
        let processed = image.get_processed_image_with_size(doc, tw, th);
        image.reset_matrix(matrix)?;
        if let Ok(pixels) = processed {
            return Ok(Some(RawRaster {
                pixels,
                source: RasterSource::Processed,
            }));
        }
    }
    // 遮罩失敗時保留原始像素，但不得讓備援路徑失去尺寸上限。
    Ok((size.0.max(size.1) <= MAX_IMAGE_PX)
        .then(|| image.get_raw_image().ok())
        .flatten()
        .map(|pixels| RawRaster {
            pixels,
            source: RasterSource::WithoutMask,
        }))
}
