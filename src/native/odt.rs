use super::{
    asset, bold, check_cancel, clean_text, fonts, heading_number, image_size, italic, margins,
    marker_skip, rgb, skip_text, table_grid, underline,
};
use crate::document_ir::{self as ir, Block, Inline, ListMarker};
use crate::extract::ExtractError;
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use std::collections::BTreeSet;
use std::io::{self, Seek, Write};
use std::sync::atomic::AtomicBool;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MIME: &str = "application/vnd.oasis.opendocument.text";
const NS: &[(&str, &str)] = &[
    (
        "xmlns:office",
        "urn:oasis:names:tc:opendocument:xmlns:office:1.0",
    ),
    (
        "xmlns:style",
        "urn:oasis:names:tc:opendocument:xmlns:style:1.0",
    ),
    (
        "xmlns:text",
        "urn:oasis:names:tc:opendocument:xmlns:text:1.0",
    ),
    (
        "xmlns:table",
        "urn:oasis:names:tc:opendocument:xmlns:table:1.0",
    ),
    (
        "xmlns:draw",
        "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0",
    ),
    (
        "xmlns:fo",
        "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
    ),
    (
        "xmlns:svg",
        "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0",
    ),
    (
        "xmlns:meta",
        "urn:oasis:names:tc:opendocument:xmlns:meta:1.0",
    ),
    ("xmlns:xlink", "http://www.w3.org/1999/xlink"),
    ("office:version", "1.3"),
];

struct Xml<W: Write>(Writer<W>);
impl<W: Write> Xml<W> {
    fn new(out: W) -> io::Result<Self> {
        let mut w = Writer::new(out);
        w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        Ok(Self(w))
    }
    fn start(&mut self, name: &str, attrs: &[(&str, &str)]) -> io::Result<()> {
        self.0.write_event(Event::Start(tag(name, attrs)))
    }
    fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) -> io::Result<()> {
        self.0.write_event(Event::Empty(tag(name, attrs)))
    }
    fn end(&mut self, name: &str) -> io::Result<()> {
        self.0.write_event(Event::End(BytesEnd::new(name)))
    }
    fn text(&mut self, text: &str) -> io::Result<()> {
        self.0.write_event(Event::Text(BytesText::new(text)))
    }
}

fn tag<'a>(name: &'a str, attrs: &[(&str, &str)]) -> BytesStart<'a> {
    let mut start = BytesStart::new(name);
    for &attr in attrs {
        start.push_attribute(attr);
    }
    start
}

fn entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    method: CompressionMethod,
) -> io::Result<()> {
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(method),
    )
    .map_err(io::Error::other)
}

pub(crate) fn write<W: Write + Seek>(
    pages: &[ir::Document],
    out: W,
    cancel: &AtomicBool,
) -> Result<(), ExtractError> {
    package(pages, out, cancel).map_err(|error| {
        if error.kind() == io::ErrorKind::Interrupted {
            ExtractError::Cancelled
        } else {
            ExtractError::Other(format!("寫入 ODT 失敗：{error}"))
        }
    })
}

fn cancellation(cancel: &AtomicBool) -> io::Result<()> {
    check_cancel(cancel).map_err(|e| io::Error::new(io::ErrorKind::Interrupted, e))
}

fn package<W: Write + Seek>(pages: &[ir::Document], out: W, cancel: &AtomicBool) -> io::Result<()> {
    let mut zip = ZipWriter::new(out);
    entry(&mut zip, "mimetype", CompressionMethod::Stored)?;
    zip.write_all(MIME.as_bytes())?;
    let sections: Vec<_> = pages
        .iter()
        .enumerate()
        .flat_map(|(p, doc)| doc.sections.iter().map(move |section| (p, doc, section)))
        .collect();
    entry(&mut zip, "content.xml", CompressionMethod::Deflated)?;
    content(Xml::new(&mut zip)?, pages, &sections, cancel)?;
    entry(&mut zip, "styles.xml", CompressionMethod::Deflated)?;
    styles(Xml::new(&mut zip)?, &sections)?;
    entry(&mut zip, "meta.xml", CompressionMethod::Deflated)?;
    {
        let mut x = Xml::new(&mut zip)?;
        x.start("office:document-meta", NS)?;
        x.start("office:meta", &[])?;
        x.start("meta:generator", &[])?;
        x.text("pdfword")?;
        x.end("meta:generator")?;
        x.end("office:meta")?;
        x.end("office:document-meta")?;
    }
    for (page, doc) in pages.iter().enumerate() {
        cancellation(cancel)?;
        for (id, asset) in doc.assets.iter().enumerate() {
            entry(&mut zip, &picture_name(page, id), CompressionMethod::Stored)?;
            zip.write_all(&asset.bytes)?;
        }
    }
    entry(
        &mut zip,
        "META-INF/manifest.xml",
        CompressionMethod::Deflated,
    )?;
    manifest(Xml::new(&mut zip)?, pages)?;
    zip.finish().map_err(io::Error::other)?.flush()
}

type SectionRef<'a> = (usize, &'a ir::Document, &'a ir::Section);

fn manifest<W: Write>(mut x: Xml<W>, pages: &[ir::Document]) -> io::Result<()> {
    x.start(
        "manifest:manifest",
        &[
            (
                "xmlns:manifest",
                "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0",
            ),
            ("manifest:version", "1.3"),
        ],
    )?;
    x.empty(
        "manifest:file-entry",
        &[
            ("manifest:full-path", "/"),
            ("manifest:media-type", MIME),
            ("manifest:version", "1.3"),
        ],
    )?;
    for name in ["content.xml", "styles.xml", "meta.xml"] {
        x.empty(
            "manifest:file-entry",
            &[
                ("manifest:full-path", name),
                ("manifest:media-type", "text/xml"),
            ],
        )?;
    }
    for (page, doc) in pages.iter().enumerate() {
        for id in 0..doc.assets.len() {
            x.empty(
                "manifest:file-entry",
                &[
                    ("manifest:full-path", &picture_name(page, id)),
                    ("manifest:media-type", "image/png"),
                ],
            )?;
        }
    }
    x.end("manifest:manifest")
}

fn picture_name(page: usize, id: usize) -> String {
    format!("Pictures/p{page}-{id}.png")
}
fn pt(v: f32) -> String {
    format!("{v:.3}pt")
}
fn style_name(prefix: &str, p: usize, id: usize) -> String {
    format!("{prefix}{p}.{id}")
}

fn styles<W: Write>(mut x: Xml<W>, sections: &[SectionRef<'_>]) -> io::Result<()> {
    x.start("office:document-styles", NS)?;
    named_styles(&mut x)?;
    x.start("office:automatic-styles", &[])?;
    for (index, (_, _, section)) in sections.iter().enumerate() {
        let m = margins(section);
        let paper = section.paper;
        x.start(
            "style:page-layout",
            &[("style:name", &format!("Paper{index}"))],
        )?;
        x.empty(
            "style:page-layout-properties",
            &[
                ("fo:page-width", &pt(paper.width)),
                ("fo:page-height", &pt(paper.height)),
                (
                    "style:print-orientation",
                    if paper.width > paper.height {
                        "landscape"
                    } else {
                        "portrait"
                    },
                ),
                ("fo:margin-top", &pt(m.top)),
                ("fo:margin-right", &pt(m.right)),
                ("fo:margin-bottom", &pt(m.bottom)),
                ("fo:margin-left", &pt(m.left)),
            ],
        )?;
        x.end("style:page-layout")?;
    }
    x.end("office:automatic-styles")?;
    x.start("office:master-styles", &[])?;
    for (index, (page, doc, section)) in sections.iter().enumerate() {
        x.start(
            "style:master-page",
            &[
                ("style:name", &format!("Master{index}")),
                ("style:page-layout-name", &format!("Paper{index}")),
            ],
        )?;
        for (tag, blocks) in [
            ("style:header", &section.header),
            ("style:footer", &section.footer),
        ] {
            if blocks.is_empty() {
                continue;
            }
            x.start(tag, &[])?;
            // 頁緣採用同一共用 IR，保留文字與頁碼的順序。
            let ctx = Render {
                page: *page,
                doc,
                width: section.paper.width,
            };
            for block in blocks {
                if let Block::Paragraph(p) | Block::Heading { paragraph: p, .. } = &block.block {
                    ctx.paragraph(&mut x, "text:p", p, 0, &[])?;
                }
            }
            x.end(tag)?;
        }
        x.end("style:master-page")?;
    }
    x.end("office:master-styles")?;
    x.end("office:document-styles")
}

fn content<W: Write>(
    mut x: Xml<W>,
    documents: &[ir::Document],
    sections: &[SectionRef<'_>],
    cancel: &AtomicBool,
) -> io::Result<()> {
    x.start("office:document-content", NS)?;
    x.start("office:automatic-styles", &[])?;
    for (page, doc) in documents.iter().enumerate() {
        cancellation(cancel)?;
        emit_text_styles(&mut x, page, doc)?;
    }
    page_and_table_styles(&mut x, sections)?;
    x.end("office:automatic-styles")?;
    x.start("office:body", &[])?;
    x.start("office:text", &[])?;
    for (index, (page, doc, section)) in sections.iter().enumerate() {
        cancellation(cancel)?;
        x.empty("text:p", &[("text:style-name", &format!("Page{index}"))])?;
        let m = margins(section);
        let ctx = Render {
            page: *page,
            doc,
            width: (section.paper.width - m.left - m.right).max(24.),
        };
        if let Some(plan) = super::columns(section) {
            ctx.blocks(&mut x, &section.blocks[..plan.title_end])?;
            x.start(
                "text:section",
                &[
                    ("text:name", &format!("Columns{index}")),
                    ("text:style-name", &format!("Band{index}")),
                ],
            )?;
            let body = Render {
                width: (ctx.width - plan.gap) / 2.,
                ..ctx
            };
            body.blocks(&mut x, &section.blocks[plan.title_end..plan.right_start])?;
            x.empty("text:p", &[("text:style-name", "ColumnBreak")])?;
            body.blocks(&mut x, &section.blocks[plan.right_start..])?;
            x.end("text:section")?;
        } else {
            ctx.blocks(&mut x, &section.blocks)?;
        }
    }
    x.end("office:text")?;
    x.end("office:body")?;
    x.end("office:document-content")
}

fn named_styles<W: Write>(x: &mut Xml<W>) -> io::Result<()> {
    x.start("office:styles", &[])?;
    x.start("style:default-style", &[("style:family", "paragraph")])?;
    x.empty(
        "style:paragraph-properties",
        &[("fo:margin-top", "0pt"), ("fo:margin-bottom", "0pt")],
    )?;
    x.empty(
        "style:text-properties",
        &[
            ("fo:font-size", "11pt"),
            ("fo:font-family", "Calibri"),
            ("style:font-family-asian", "MingLiU"),
        ],
    )?;
    x.end("style:default-style")?;
    x.start(
        "style:style",
        &[
            ("style:name", "FigureWithCaption"),
            ("style:family", "paragraph"),
        ],
    )?;
    x.empty(
        "style:paragraph-properties",
        &[("fo:keep-with-next", "always")],
    )?;
    x.end("style:style")?;
    for (name, kind, value) in [
        ("Super", "style:text-position", "super 65%"),
        ("Sub", "style:text-position", "sub 65%"),
    ] {
        x.start(
            "style:style",
            &[("style:name", name), ("style:family", "text")],
        )?;
        x.empty("style:text-properties", &[(kind, value)])?;
        x.end("style:style")?;
    }
    for (name, style) in [
        ("NativeDecimal", "text:list-level-style-number"),
        ("NativeBullet", "text:list-level-style-bullet"),
    ] {
        x.start("text:list-style", &[("style:name", name)])?;
        if name == "NativeDecimal" {
            x.empty(
                style,
                &[
                    ("text:level", "1"),
                    ("style:num-format", "1"),
                    ("style:num-suffix", "."),
                ],
            )?;
        } else {
            x.empty(style, &[("text:level", "1"), ("text:bullet-char", "•")])?;
        }
        x.end("text:list-style")?;
    }
    x.end("office:styles")
}

fn page_and_table_styles<W: Write>(x: &mut Xml<W>, sections: &[SectionRef<'_>]) -> io::Result<()> {
    let mut columns = BTreeSet::new();
    let mut shades = BTreeSet::new();
    for (index, (_, _, section)) in sections.iter().enumerate() {
        let widths = margins(section);
        collect_table_styles(
            &section.blocks,
            (section.paper.width - widths.left - widths.right).max(24.),
            &mut columns,
            &mut shades,
        );
        x.start(
            "style:style",
            &[
                ("style:name", &format!("Page{index}")),
                ("style:family", "paragraph"),
                ("style:master-page-name", &format!("Master{index}")),
            ],
        )?;
        x.empty(
            "style:paragraph-properties",
            &[
                ("fo:break-before", if index == 0 { "auto" } else { "page" }),
                ("fo:line-height", "1pt"),
            ],
        )?;
        x.empty("style:text-properties", &[("fo:font-size", "1pt")])?;
        x.end("style:style")?;
    }
    for (name, kind) in [("ColumnBreak", "column"), ("HardPage", "page")] {
        x.start(
            "style:style",
            &[("style:name", name), ("style:family", "paragraph")],
        )?;
        x.empty(
            "style:paragraph-properties",
            &[("fo:break-before", kind), ("fo:line-height", "1pt")],
        )?;
        x.empty("style:text-properties", &[("fo:font-size", "1pt")])?;
        x.end("style:style")?;
    }
    for (index, (_, _, section)) in sections.iter().enumerate() {
        if let Some(plan) = super::columns(section) {
            x.start(
                "style:style",
                &[
                    ("style:name", &format!("Band{index}")),
                    ("style:family", "section"),
                ],
            )?;
            x.start("style:section-properties", &[])?;
            x.empty(
                "style:columns",
                &[("fo:column-count", "2"), ("fo:column-gap", &pt(plan.gap))],
            )?;
            x.end("style:section-properties")?;
            x.end("style:style")?;
        }
    }
    for value in columns {
        x.start(
            "style:style",
            &[
                ("style:name", &format!("Col{value}")),
                ("style:family", "table-column"),
            ],
        )?;
        x.empty(
            "style:table-column-properties",
            &[("style:column-width", &value)],
        )?;
        x.end("style:style")?;
    }
    shades.insert("Cell".to_string());
    for value in shades {
        x.start(
            "style:style",
            &[("style:name", &value), ("style:family", "table-cell")],
        )?;
        let color = value
            .strip_prefix("Cell.")
            .map_or_else(|| "transparent".into(), |s| format!("#{s}"));
        x.empty(
            "style:table-cell-properties",
            &[
                ("fo:border", "0.5pt solid #000000"),
                ("fo:padding", "2pt"),
                ("fo:background-color", &color),
            ],
        )?;
        x.end("style:style")?;
    }
    Ok(())
}

fn emit_text_styles<W: Write>(x: &mut Xml<W>, p: usize, doc: &ir::Document) -> io::Result<()> {
    for (id, s) in doc.paragraph_styles.iter().enumerate() {
        let style = style_name("P", p, id);
        x.start(
            "style:style",
            &[("style:name", &style), ("style:family", "paragraph")],
        )?;
        let align = match s.align {
            Some(ir::Align::Left) | None => "start",
            Some(ir::Align::Right) => "end",
            Some(ir::Align::Center) => "center",
            Some(ir::Align::Justify) => "justify",
        };
        let (left, first, before) = (
            pt(s.indent_left.unwrap_or_default()),
            pt(s.indent_first.unwrap_or_default()),
            pt(s.space_before.unwrap_or_default()),
        );
        let height = s.line_height.map(pt);
        let mut attrs = vec![
            ("fo:text-align", align),
            ("fo:margin-left", &left),
            ("fo:text-indent", &first),
            ("fo:margin-top", &before),
        ];
        if let Some(h) = &height {
            attrs.push(("style:line-height-at-least", h));
        }
        x.empty("style:paragraph-properties", &attrs)?;
        x.end("style:style")?;
    }
    for (id, s) in doc.text_styles.iter().enumerate() {
        let style = style_name("T", p, id);
        x.start(
            "style:style",
            &[("style:name", &style), ("style:family", "text")],
        )?;
        let example = ir::TextRun {
            text: String::new(),
            style: Some(ir::TextStyleId(id)),
            source: None,
            glyphs: Vec::new(),
            script_position: None,
            glyph_gap: None,
            word_gap: None,
            font_fallback: None,
        };
        let (latin, east) = fonts(doc, &example);
        let size = pt(s.size.unwrap_or(11.));
        let color = format!("#{}", rgb(s.color.unwrap_or([0, 0, 0, 255])));
        x.empty(
            "style:text-properties",
            &[
                ("fo:font-family", &latin),
                ("style:font-family-asian", &east),
                ("fo:font-size", &size),
                ("style:font-size-asian", &size),
                ("fo:color", &color),
                (
                    "fo:font-weight",
                    if bold(s.weight) { "bold" } else { "normal" },
                ),
                (
                    "style:font-weight-asian",
                    if bold(s.weight) { "bold" } else { "normal" },
                ),
                (
                    "fo:font-style",
                    if italic(s.slant) { "italic" } else { "normal" },
                ),
                (
                    "style:font-style-asian",
                    if italic(s.slant) { "italic" } else { "normal" },
                ),
                (
                    "style:text-underline-style",
                    if underline(s.decoration) {
                        "solid"
                    } else {
                        "none"
                    },
                ),
            ],
        )?;
        x.end("style:style")?;
    }
    Ok(())
}

fn cell_style(cell: &ir::Cell) -> String {
    cell.shading
        .map_or_else(|| "Cell".into(), |color| format!("Cell.{}", rgb(color)))
}
fn column_widths(table: &ir::Table, width: f32) -> impl Iterator<Item = f32> + '_ {
    let scale = (width / table.column_widths.iter().sum::<f32>()).min(1.);
    table.column_widths.iter().map(move |w| (w * scale).max(1.))
}
fn collect_table_styles(
    blocks: &[ir::LocatedBlock],
    width: f32,
    columns: &mut BTreeSet<String>,
    shades: &mut BTreeSet<String>,
) {
    for block in blocks {
        if let Block::Table(table) = &block.block {
            let sizes: Vec<_> = column_widths(table, width).collect();
            columns.extend(sizes.iter().copied().map(pt));
            for cell in &table.cells {
                shades.insert(cell_style(cell));
                let cell_width = sizes[cell.column..cell.column + cell.column_span.get()]
                    .iter()
                    .sum();
                collect_table_styles(&cell.contents, cell_width, columns, shades);
            }
        }
    }
}

struct Render<'a> {
    page: usize,
    doc: &'a ir::Document,
    width: f32,
}
impl Render<'_> {
    fn blocks<W: Write>(&self, x: &mut Xml<W>, blocks: &[ir::LocatedBlock]) -> io::Result<()> {
        for block in blocks {
            match &block.block {
                Block::Paragraph(p) => self.paragraph(x, "text:p", p, 0, &[])?,
                Block::Heading { level, paragraph } => {
                    let level = heading_number(*level).to_string();
                    self.paragraph(x, "text:h", paragraph, 0, &[("text:outline-level", &level)])?;
                }
                Block::Image(figure) => {
                    let style = [("text:style-name", "FigureWithCaption")];
                    x.start(
                        "text:p",
                        if figure.caption.is_some() {
                            &style
                        } else {
                            &[]
                        },
                    )?;
                    self.image(x, &figure.placement)?;
                    x.end("text:p")?;
                    if let Some(p) = &figure.caption {
                        self.paragraph(x, "text:p", p, 0, &[])?;
                    }
                }
                Block::Table(table) => self.table(x, table)?,
                Block::List(list) => self.list(x, list)?,
                Block::Unknown(u) => {
                    if let Some(p) = &u.text {
                        self.paragraph(x, "text:p", p, 0, &[])?;
                    }
                }
                Block::PageBreak => {
                    x.empty("text:p", &[("text:style-name", "HardPage")])?;
                }
            }
        }
        Ok(())
    }

    fn paragraph<W: Write>(
        &self,
        x: &mut Xml<W>,
        name: &str,
        p: &ir::Paragraph,
        mut skip: usize,
        attrs: &[(&str, &str)],
    ) -> io::Result<()> {
        let style = p.style.map(|id| style_name("P", self.page, id.0));
        let mut all = attrs.to_vec();
        if let Some(s) = &style {
            all.push(("text:style-name", s));
        }
        x.start(name, &all)?;
        for (index, line) in p.lines.iter().enumerate() {
            if index != 0 {
                x.empty("text:line-break", &[])?;
            }
            for inline in &line.inlines {
                match inline {
                    Inline::Text(run) => self.run(x, run, &mut skip)?,
                    Inline::Image(image) => self.image(x, image)?,
                    Inline::InferredSpace if skip > 0 => {
                        skip -= 1;
                    }
                    Inline::InferredSpace => x.empty("text:s", &[])?,
                    Inline::Tab => x.empty("text:tab", &[])?,
                    Inline::LineBreak => x.empty("text:line-break", &[])?,
                }
            }
        }
        x.end(name)
    }

    fn run<W: Write>(&self, x: &mut Xml<W>, run: &ir::TextRun, skip: &mut usize) -> io::Result<()> {
        let style = run.style.map(|id| style_name("T", self.page, id.0));
        let text = clean_text(skip_text(&run.text, skip));
        if text.is_empty() {
            return Ok(());
        }
        if let Some(s) = &style {
            x.start("text:span", &[("text:style-name", s)])?;
        }
        if let Some(pos) = run.script_position {
            x.start(
                "text:span",
                &[(
                    "text:style-name",
                    match pos {
                        ir::ScriptPosition::Superscript => "Super",
                        ir::ScriptPosition::Subscript => "Sub",
                    },
                )],
            )?;
        }
        for part in text.split_inclusive(' ') {
            if let Some(word) = part.strip_suffix(' ') {
                if !word.is_empty() {
                    x.text(word)?;
                }
                x.empty("text:s", &[])?;
            } else {
                x.text(part)?;
            }
        }
        if run.script_position.is_some() {
            x.end("text:span")?;
        }
        if style.is_some() {
            x.end("text:span")?;
        }
        Ok(())
    }

    fn image<W: Write>(&self, x: &mut Xml<W>, p: &ir::ImagePlacement) -> io::Result<()> {
        let asset = asset(self.doc, p).map_err(io::Error::other)?;
        let (w, h) = image_size(p, asset, self.width);
        x.start(
            "draw:frame",
            &[
                ("text:anchor-type", "as-char"),
                ("svg:width", &pt(w)),
                ("svg:height", &pt(h)),
            ],
        )?;
        x.empty(
            "draw:image",
            &[
                ("xlink:href", &picture_name(self.page, p.asset.0)),
                ("xlink:type", "simple"),
                ("xlink:show", "embed"),
                ("xlink:actuate", "onLoad"),
            ],
        )?;
        x.end("draw:frame")
    }

    fn list<W: Write>(&self, x: &mut Xml<W>, list: &ir::List) -> io::Result<()> {
        let native = list.items.iter().all(|item| {
            item.depth == 0
                && item
                    .marker_text
                    .as_ref()
                    .zip(item.paragraphs.first())
                    .is_some_and(|(m, p)| marker_skip(p, m) > 0)
        });
        let (style, start) = match list.marker {
            ListMarker::Ordered { start } => ("NativeDecimal", Some(start.to_string())),
            _ => ("NativeBullet", None),
        };
        if native {
            x.start("text:list", &[("text:style-name", style)])?;
        }
        for (i, item) in list.items.iter().enumerate() {
            if native {
                let v = start.as_ref().filter(|_| i == 0);
                if let Some(v) = v {
                    x.start("text:list-item", &[("text:start-value", v)])?;
                } else {
                    x.start("text:list-item", &[])?;
                }
            }
            for (j, p) in item.paragraphs.iter().enumerate() {
                let skip = item
                    .marker_text
                    .as_ref()
                    .filter(|_| native && j == 0)
                    .map_or(0, |m| marker_skip(p, m));
                self.paragraph(x, "text:p", p, skip, &[])?;
            }
            if native {
                x.end("text:list-item")?;
            }
        }
        if native {
            x.end("text:list")?;
        }
        Ok(())
    }

    fn table<W: Write>(&self, x: &mut Xml<W>, table: &ir::Table) -> io::Result<()> {
        let grid = table_grid(table).map_err(io::Error::other)?;
        let sizes: Vec<_> = column_widths(table, self.width).collect();
        x.start("table:table", &[])?;
        for &value in &sizes {
            x.empty(
                "table:table-column",
                &[("table:style-name", &format!("Col{}", pt(value)))],
            )?;
        }
        for (row, slots) in grid.chunks(sizes.len()).enumerate() {
            x.start("table:table-row", &[])?;
            for (column, cell) in slots.iter().enumerate() {
                if cell.row != row || cell.column != column {
                    x.empty("table:covered-table-cell", &[])?;
                    continue;
                }
                let span = cell.column_span.to_string();
                let height = cell.row_span.to_string();
                let style = cell_style(cell);
                let mut attrs = vec![("table:style-name", style.as_str())];
                if cell.column_span.get() > 1 {
                    attrs.push(("table:number-columns-spanned", &span));
                }
                if cell.row_span.get() > 1 {
                    attrs.push(("table:number-rows-spanned", &height));
                }
                x.start("table:table-cell", &attrs)?;
                if cell.contents.is_empty() {
                    x.empty("text:p", &[])?;
                } else {
                    let width = sizes[column..column + cell.column_span.get()].iter().sum();
                    Self { width, ..*self }.blocks(x, &cell.contents)?;
                }
                x.end("table:table-cell")?;
            }
            x.end("table:table-row")?;
        }
        x.end("table:table")
    }
}
