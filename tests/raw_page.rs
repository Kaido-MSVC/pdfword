//! 原始頁面與既有版面使用不同的資料，確認兩者可同時保留。

mod common;

use pdfword::extract::for_each_raw_page;
use pdfword::raw_page::{FillRule, PathPointKind, RawObject};
use std::sync::atomic::AtomicBool;

#[test]
fn table_source_rectangles_and_positioned_text() {
    if !common::init_pdfium("table_source_rectangles_and_positioned_text") {
        return;
    }
    let path = common::root().join("tests/fixtures/table.pdf");
    let mut pages = 0;
    for_each_raw_page(&path, &AtomicBool::new(false), |page, completed, total| {
        pages += 1;
        assert_eq!((page.index, completed, total), (0, 1, 1));
        let rects: Vec<_> = page
            .objects
            .iter()
            .filter_map(|object| match object {
                RawObject::Path(path)
                    if path.fill_rule.is_some_and(|fill| fill != FillRule::None) =>
                {
                    Some(path)
                }
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), 70);
        let mut positions: Vec<_> = rects
            .iter()
            .map(|path| {
                let b = path.bounds.expect("原始矩形應有邊界");
                let (left, top) = page
                    .geometry
                    .visible_point((b.x0, b.y1))
                    .expect("可見頁座標");
                let (right, bottom) = page
                    .geometry
                    .visible_point((b.x1, b.y0))
                    .expect("可見頁座標");
                format!("{left:.2},{top:.2},{right:.2},{bottom:.2}")
            })
            .collect();
        positions.sort_unstable();
        let expected: Vec<_> = include_str!("fixtures/src/table-rectangles.csv")
            .lines()
            .skip(1)
            .collect();
        assert_eq!(positions, expected);
        assert!(rects.iter().all(|rect| {
            rect.bounds.is_some()
                && rect
                    .points
                    .first()
                    .is_some_and(|p| p.kind == PathPointKind::Move)
                && rect
                    .points
                    .iter()
                    .filter(|p| p.kind == PathPointKind::Line)
                    .count()
                    >= 3
                && rect.points.last().is_some_and(|p| p.closes_subpath)
        }));
        let text: String = page
            .glyphs
            .iter()
            .filter_map(pdfword::raw_page::RawGlyph::character)
            .collect();
        assert!(text.contains("第三季銷售統計表"));
        let glyph = page
            .glyphs
            .iter()
            .find(|glyph| glyph.character() == Some('第'))
            .expect("應保留表格標題");
        assert!(glyph.font_size > 0.0 && !glyph.font_name.is_empty());
        assert!(glyph.tight_bounds.is_some() && glyph.loose_bounds.is_some());
        let point = glyph
            .origin
            .and_then(|origin| page.geometry.visible_point(origin));
        assert!(point.is_some_and(|(x, y)| (62.9..63.1).contains(&x) && (88.4..88.6).contains(&y)));
    })
    .expect("可讀取表格的原始頁");
    assert_eq!(pages, 1);
}

#[test]
fn phase0_crop_rotation_and_control_points() {
    let Ok(directory) = std::env::var("PDFWORD_PHASE0_SYNTHETIC") else {
        println!("未設定 PDFWORD_PHASE0_SYNTHETIC，未執行 Phase 0 的旋轉裁切樣本");
        return;
    };
    if !common::init_pdfium("phase0_crop_rotation_and_control_points") {
        return;
    }
    let source = std::path::Path::new(&directory).join("crop-rotate.pdf");
    for_each_raw_page(&source, &AtomicBool::new(false), |page, _, _| {
        use pdfword::raw_page::Rotation;
        assert_eq!(page.geometry.rotation, Some(Rotation::Clockwise90));
        assert_eq!(
            (
                page.geometry.displayed_width,
                page.geometry.displayed_height
            ),
            (170.0, 250.0)
        );
        let glyph = page
            .glyphs
            .iter()
            .find(|glyph| glyph.character() == Some('G'))
            .expect("應有 Geometry 的首字");
        assert_eq!(glyph.origin, Some((80.0, 140.0)));
        assert_eq!(
            page.geometry.visible_point((80.0, 140.0)),
            Some((100.0, 60.0))
        );
    })
    .expect("Phase 0 旋轉裁切 PDF 應可擷取");

    let source = common::root().join("tests/fixtures/image.pdf");
    for_each_raw_page(&source, &AtomicBool::new(false), |page, _, _| {
        let points = page
            .objects
            .iter()
            .filter_map(|object| match object {
                RawObject::Path(path) => Some(path.points.iter()),
                RawObject::Image(_) => None,
            })
            .flatten()
            .filter(|point| point.kind == PathPointKind::Bezier)
            .count();
        assert!(
            points >= 3 && points % 3 == 0,
            "應保留三次貝茲曲線的控制點與終點"
        );
    })
    .expect("曲線測試 PDF 應可擷取");
}
