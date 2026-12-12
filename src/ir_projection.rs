//! 逐頁原始資料與既有版面分析結果的 IR 轉接。

mod legacy;
mod raw;

pub use legacy::from_legacy_layouts;
pub use raw::from_raw_page;

use crate::document_ir::{
    Bounds, Confidence, Document, Font, FontId, Point, Section, SectionStart, Size, TextStyle,
    TextStyleId,
};
use crate::model::Rect;

fn bounds(rect: Rect) -> Option<Bounds> {
    let Rect { x0, y0, x1, y1 } = rect;
    ([x0, y0, x1, y1, x1 - x0, y1 - y0]
        .into_iter()
        .all(f32::is_finite)
        && x0 <= x1
        && y0 <= y1)
        .then_some(Bounds {
            min: Point { x: x0, y: y0 },
            max: Point { x: x1, y: y1 },
        })
}

fn section(paper: Size) -> Section {
    Section {
        paper,
        margins: None,
        columns: None,
        start: SectionStart::Continuous,
        header: Vec::new(),
        footer: Vec::new(),
        blocks: Vec::new(),
    }
}

fn text_style(doc: &mut Document, family: String, mut style: TextStyle) -> TextStyleId {
    if !family.is_empty() {
        let font = doc
            .fonts
            .iter()
            .position(|font| font.family == family)
            .unwrap_or_else(|| {
                let index = doc.fonts.len();
                doc.fonts.push(Font { family });
                index
            });
        style.font = Some(FontId(font));
    }
    let index = doc
        .text_styles
        .iter()
        .position(|entry| *entry == style)
        .unwrap_or_else(|| {
            let index = doc.text_styles.len();
            doc.text_styles.push(style);
            index
        });
    TextStyleId(index)
}

const PROJECTED_CONFIDENCE: Confidence = Confidence::Unknown;
