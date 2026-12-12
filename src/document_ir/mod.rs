//! 格式中立的文件語意、來源與診斷。座標採可見頁面左上原點，單位為 pt。

#[cfg(test)]
mod tests;
mod validate;

use std::num::NonZeroUsize;
use std::ops::Range;

pub(crate) use validate::valid_corners;
pub use validate::{InvalidDocument, Violation};

/// 本機模型版本，供回歸快照識別。
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Default)]
pub struct Document {
    pub language: Option<String>,
    pub pages: Vec<Page>,
    pub sections: Vec<Section>,
    pub fonts: Vec<Font>,
    pub text_styles: Vec<TextStyle>,
    pub paragraph_styles: Vec<ParagraphStyle>,
    pub assets: Vec<Asset>,
    pub continuations: Vec<Continuation>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

#[derive(Debug)]
pub struct Page {
    /// 原始文件中的零起算頁索引。片段可從任意來源頁開始。
    pub source_index: usize,
    pub size: Size,
    pub content: PageContent,
    pub extraction: Extraction,
    /// 已知時用來驗證來源範圍，索引從零開始。
    pub glyph_count: Option<usize>,
    pub object_count: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageContent {
    Unknown,
    Empty,
    Text,
    GraphicsOnly,
    ScanCandidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extraction {
    Unknown,
    Complete,
    Partial,
    Unreadable,
}

#[derive(Debug)]
pub struct Section {
    pub paper: Size,
    pub margins: Option<Margins>,
    pub columns: Option<Columns>,
    pub start: SectionStart,
    pub header: Vec<LocatedBlock>,
    pub footer: Vec<LocatedBlock>,
    /// 區段及正文的排列順序即建議閱讀順序。
    pub blocks: Vec<LocatedBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Columns {
    pub count: NonZeroUsize,
    pub gap: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionStart {
    Continuous,
    NewPage,
}

#[derive(Debug)]
pub struct LocatedBlock {
    pub block: Block,
    pub sources: Vec<SourceRef>,
    pub confidence: Confidence,
}

#[derive(Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Heading {
        level: HeadingLevel,
        paragraph: Paragraph,
    },
    List(List),
    Table(Table),
    Image(Figure),
    PageBreak,
    Unknown(Unknown),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadingLevel {
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
}

#[derive(Debug)]
pub struct List {
    pub marker: ListMarker,
    pub items: Vec<ListItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    Unordered,
    Ordered { start: NonZeroUsize },
    Unknown,
}

#[derive(Debug)]
pub struct ListItem {
    /// 零代表最外層。
    pub depth: usize,
    pub marker_text: Option<String>,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Default)]
pub struct Paragraph {
    pub style: Option<ParagraphStyleId>,
    pub lines: Vec<TextLine>,
}

#[derive(Debug, Default)]
pub struct TextLine {
    pub bounds: Option<Bounds>,
    /// 可見頁座標的基線起點與終點。
    pub baseline: Option<[Point; 2]>,
    pub inlines: Vec<Inline>,
}

#[derive(Debug)]
pub enum Inline {
    Text(TextRun),
    /// 由字間距推斷的單一字詞分隔，沒有來源字形。
    InferredSpace,
    Tab,
    LineBreak,
    Image(ImagePlacement),
}

#[derive(Debug)]
pub struct TextRun {
    pub text: String,
    pub style: Option<TextStyleId>,
    pub source: Option<SourceRef>,
    /// 有逐字形資料時，依來源範圍順序保存對應位置。
    pub glyphs: Vec<GlyphPosition>,
    /// 基線位置推斷。缺少足夠的相鄰正文證據時留空。
    pub script_position: Option<ScriptPosition>,
    /// 由可見字框量測的平均字距，單位為 pt。
    pub glyph_gap: Option<f32>,
    /// 有來源空白兩側的平均字距，單位為 pt。
    pub word_gap: Option<f32>,
    /// 文字字系與替代候選，不代表本機已安裝該字型。
    pub font_fallback: Option<FontFallback>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptPosition {
    Superscript,
    Subscript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFallback {
    Latin,
    Japanese,
    Han,
    Korean,
}

impl FontFallback {
    /// 提供缺字時可試用的本機字型，依優先順序排列。
    pub const fn families(self) -> &'static [&'static str] {
        match self {
            Self::Latin => &["Calibri", "Arial"],
            Self::Japanese => &["Yu Gothic", "MS Gothic"],
            Self::Han => &["Microsoft JhengHei", "MingLiU"],
            Self::Korean => &["Malgun Gothic"],
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlyphPosition {
    /// 文字 Run 內的 UTF-8 位元組範圍，可包含多個 Unicode 字元。
    pub bytes: Range<usize>,
    /// 擷取器的 Unicode 值，含無效而以替代字元輸出的值。
    pub unicode_value: Option<u32>,
    pub generated: Option<bool>,
    pub origin: Option<Point>,
    pub bounds: Option<Bounds>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Font {
    pub family: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextStyleId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParagraphStyleId(pub usize);

#[derive(Debug, Default, PartialEq)]
pub struct TextStyle {
    pub font: Option<FontId>,
    pub size: Option<f32>,
    pub weight: Option<u32>,
    pub slant: Option<Slant>,
    pub decoration: Option<Decoration>,
    pub color: Option<[u8; 4]>,
    pub evidence: TextStyleEvidence,
}

/// 依欄位區分擷取器回報與衍生樣式。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TextStyleEvidence {
    pub font: Option<StyleEvidence>,
    pub size: Option<StyleEvidence>,
    pub weight: Option<StyleEvidence>,
    pub slant: Option<StyleEvidence>,
    pub color: Option<StyleEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleEvidence {
    /// 擷取器回報值。可能已經過 PDF 引擎的字型替代或座標轉換。
    Extracted,
    /// 根據字型旗標、名稱或版面位置推斷。
    Inferred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slant {
    Upright,
    Italic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoration {
    None,
    Underline,
}

#[derive(Debug, Default, PartialEq)]
pub struct ParagraphStyle {
    pub align: Option<Align>,
    pub indent_left: Option<f32>,
    pub indent_first: Option<f32>,
    pub space_before: Option<f32>,
    pub space_after: Option<f32>,
    pub line_height: Option<f32>,
    pub default_text_size: Option<f32>,
    pub evidence: Option<StyleEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug)]
pub struct Table {
    pub bounds: Option<Bounds>,
    pub column_widths: Vec<f32>,
    pub rows: Vec<TableRow>,
    /// 每個儲存格只存錨點與跨度，包括內容為空的格。
    pub cells: Vec<Cell>,
}

#[derive(Debug)]
pub struct TableRow {
    pub height: Option<f32>,
    pub role: RowRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRole {
    Unspecified,
    Body,
    Header,
    Footer,
}

#[derive(Debug)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub row_span: NonZeroUsize,
    pub column_span: NonZeroUsize,
    pub shading: Option<[u8; 4]>,
    pub vertical_align: Option<VerticalAlign>,
    pub contents: Vec<LocatedBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AssetId(pub usize);

#[derive(Debug)]
pub struct Asset {
    pub mime: AssetMime,
    pub width_px: u32,
    pub height_px: u32,
    /// 原始點陣尺寸。取樣後的尺寸見 `width_px` 與 `height_px`。
    pub source_size: Option<(u32, u32)>,
    pub alpha: Alpha,
    pub bytes: Vec<u8>,
    pub source: Option<SourceRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetMime {
    Png,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alpha {
    Unknown,
    Opaque,
    Preserved,
    MaskUnavailable,
}

#[derive(Debug)]
pub struct Figure {
    pub placement: ImagePlacement,
    pub caption: Option<Paragraph>,
}

#[derive(Debug, Clone, Copy)]
pub struct ImagePlacement {
    pub asset: AssetId,
    pub anchor: ImageAnchor,
    pub bounds: Option<Bounds>,
    /// 依序為影像原始左上、右上、左下在同一頁面的座標。
    pub corners: Option<[Point; 3]>,
    pub opacity: Option<f32>,
    /// 可見頁座標的裁切區，與原始影像三角點分開保存。
    pub clip: PlacementClip,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum PlacementClip {
    #[default]
    Unknown,
    Uncropped,
    Rectangle(Bounds),
    OutsidePage,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageAnchor {
    Inline,
    Flow,
    Page(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceRef {
    pub page: usize,
    pub bounds: Option<Bounds>,
    pub span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSpan {
    Page,
    Glyphs(Range<usize>),
    Objects(Range<usize>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Unknown,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId {
    pub section: usize,
    pub block: usize,
}

#[derive(Debug)]
pub struct Continuation {
    pub from: BlockId,
    pub to: BlockId,
    pub kind: ContinuationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationKind {
    Paragraph,
    Table,
}

#[derive(Debug)]
pub struct Unknown {
    pub reason: Reason,
    pub fallback: Fallback,
    pub text: Option<Paragraph>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    SourceOnly,
    PlainText,
    Raster(AssetId),
}

#[derive(Debug)]
pub struct Diagnostic {
    pub source: Option<SourceRef>,
    pub stage: Stage,
    pub severity: Severity,
    pub reason: Reason,
    pub fallback: Option<Fallback>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Extraction,
    Projection,
    Analysis,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    PartialStructure,
    ImageClipUnavailable,
    ImageAssociationUncertain,
    DecorativeGraphic,
    Unclassified,
    InferredStructure,
    InvalidGeometry,
    InvalidUnicode,
    MissingImage,
    MissingMask,
    SkippedObjects,
    UnsupportedStructure,
}
