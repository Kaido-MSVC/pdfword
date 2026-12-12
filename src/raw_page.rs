//! 分析器的原始輸入。座標保留 PDF 使用者空間（Y 軸向上）。

use crate::model::Rect;
use image::DynamicImage;

pub type Point = (f32, f32);
pub type Rgba = [u8; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    None,
    Clockwise90,
    Clockwise180,
    Clockwise270,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGeometry {
    pub displayed_width: f32,
    pub displayed_height: f32,
    pub media_box: Option<Rect>,
    pub crop_box: Option<Rect>,
    /// `PDFium` 回報的 `MediaBox` 與 `CropBox` 交集。
    pub visible_box: Option<Rect>,
    pub rotation: Option<Rotation>,
}

impl PageGeometry {
    /// 將 PDF 使用者空間的點轉到裁切後頁面的左上座標。
    pub fn visible_point(&self, (x, y): Point) -> Option<Point> {
        let bounds = self.visible_box?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        Some(match self.rotation? {
            Rotation::None => (x - bounds.x0, bounds.y1 - y),
            Rotation::Clockwise90 => (y - bounds.y0, x - bounds.x0),
            Rotation::Clockwise180 => (bounds.x1 - x, y - bounds.y0),
            Rotation::Clockwise270 => (bounds.y1 - y, bounds.x1 - x),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPaint {
    Fill,
    Stroke,
    FillStroke,
    Invisible,
    FillClip,
    StrokeClip,
    FillStrokeClip,
    Clip,
}

#[derive(Debug, PartialEq)]
pub struct RawGlyph {
    pub index: usize,
    /// `PDFium` 回傳的 `Unicode` 值，原始字碼或 `CID` 未擷取。
    pub unicode_value: u32,
    pub generated: Option<bool>,
    pub loose_bounds: Option<Rect>,
    pub tight_bounds: Option<Rect>,
    pub origin: Option<Point>,
    pub angle_degrees: Option<f32>,
    pub font_name: String,
    pub font_size: f32,
    pub unscaled_font_size: f32,
    pub font_weight: Option<u32>,
    pub bold_flag: bool,
    pub italic_flag: bool,
    pub paint: Option<TextPaint>,
    pub fill: Option<Rgba>,
    pub stroke: Option<Rgba>,
}

impl RawGlyph {
    pub fn character(&self) -> Option<char> {
        char::from_u32(self.unicode_value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathPointKind {
    Move,
    Line,
    /// `PDFium` 回報的貝茲點，依原順序保留。
    Bezier,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    pub kind: PathPointKind,
    pub point: Point,
    pub closes_subpath: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    None,
    EvenOdd,
    Winding,
}

#[derive(Debug, PartialEq)]
pub struct RawPath {
    pub bounds: Option<Rect>,
    /// 裁切證據沿用軸對齊矩形的原始座標表示。
    pub clip: ImageClip,
    pub points: Vec<PathPoint>,
    pub stroked: Option<bool>,
    pub fill_rule: Option<FillRule>,
    pub fill: Option<Rgba>,
    pub stroke: Option<Rgba>,
    pub stroke_width: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterSource {
    /// 由 `PDFium` 套用可辨識的 `PDF` 遮罩。
    Processed,
    /// `PDFium` 未能取得套用遮罩的像素，已保留未套用遮罩的影像。
    WithoutMask,
}

#[derive(Debug)]
pub struct RawRaster {
    pub pixels: DynamicImage,
    pub source: RasterSource,
}

/// 原始圖形裁切的可辨識程度。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageClip {
    /// 相容路徑未讀取裁切資料。
    Unobserved,
    /// 未觀察到物件裁切路徑。
    NoPath,
    /// 僅支持經查核的軸對齊矩形。
    Rectangle(Rect),
    /// 已確認的裁切區域交集為空。
    Empty,
    /// 路徑或 Form 座標超出可確認範圍。
    Unsupported,
}

#[derive(Debug)]
pub struct RawImage {
    pub bounds: Option<Rect>,
    /// 來源頁座標的圖形裁切證據。
    pub clip: ImageClip,
    /// 依序為來源圖像的左上、右上、左下在頁面上的位置。
    pub corners: Option<[Point; 3]>,
    pub source_size: Option<(u32, u32)>,
    /// 無法在限制內解碼時仍保留位置與尺寸。
    pub raster: Option<RawRaster>,
}

#[derive(Debug)]
pub enum RawObject {
    Path(RawPath),
    Image(RawImage),
}

/// 文字依 `PDFium` 文字索引排列，路徑及圖片依展開 `Form` 後的物件順序排列。
#[derive(Debug)]
pub struct RawPage {
    pub index: usize,
    pub geometry: PageGeometry,
    pub glyphs: Vec<RawGlyph>,
    pub objects: Vec<RawObject>,
    /// 超過既有深度限制而略過的 Form 數量。
    pub skipped_forms: usize,
}
