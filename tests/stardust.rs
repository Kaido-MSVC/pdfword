//! 批次流程與輸出內容的整合測試。

use pdfword::convert::{Review, convert_file};
use pdfword::extract::{ExtractError, Protection};
use pdfword::job::{self, Conflict, Event, Request, Status};
use pdfword::output::{Format, Reservations, Target};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// 兩種輸出格式共用同一套流程，每項測試各執行一次。
macro_rules! for_both_formats {
    ($($(#[$attribute:meta])* $name:ident),* $(,)?) => {
        mod docx {
            $($(#[$attribute])* #[test] fn $name() { super::$name(super::Format::Docx); })*
        }
        mod odt {
            $($(#[$attribute])* #[test] fn $name() { super::$name(super::Format::Odt); })*
        }
    };
}

for_both_formats! {
    damaged_file_does_not_stop_the_batch,
    damaged_xref_is_rebuilt_and_flagged_for_the_whole_document,
    protected_files_report_separate_reasons,
    flawed_files_are_converted_and_flagged_as_incomplete,
    mismatched_permissions_are_reported_without_a_review,
    encrypted_file_with_a_damaged_xref_is_not_rebuilt,
    rotated_mirrored_and_masked_images_are_kept,
    columns_keep_the_reading_order,
    special_characters_are_escaped,
    jpeg2000_image_is_decoded_without_warnings,
    jbig2_scan_is_decoded_without_warnings,
    documents_without_content_are_flagged,
    conflict_modes_follow_the_existing_rules,
    #[cfg(windows)]
    target_opened_by_another_program_is_left_intact,
    cancelled_batch_reports_every_file_and_leaves_nothing,
    cancelling_midway_allows_the_next_conversion,
    source_pdf_is_never_replaced,
    official_form_keeps_text_table_and_pages,
    output_is_a_valid_package_with_the_source_text,
}

/// 與輸出內容無關的流程，Markdown 也必須相同。同名處理與圖片見 `markdown.rs`。
mod markdown {
    macro_rules! tests {
        ($($name:ident),* $(,)?) => {
            $(#[test] fn $name() { super::$name(super::Format::Markdown); })*
        };
    }
    tests! {
        damaged_file_does_not_stop_the_batch,
        damaged_xref_is_rebuilt_and_flagged_for_the_whole_document,
        protected_files_report_separate_reasons,
        flawed_files_are_converted_and_flagged_as_incomplete,
        mismatched_permissions_are_reported_without_a_review,
        encrypted_file_with_a_damaged_xref_is_not_rebuilt,
        documents_without_content_are_flagged,
        cancelled_batch_reports_every_file_and_leaves_nothing,
        cancelling_midway_allows_the_next_conversion,
        source_pdf_is_never_replaced,
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn setup(test: &str, format: Format) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pdfword-stardust-{test}-{format}-{}",
        std::process::id()
    ));
    fs::create_dir(&dir).expect("無法建立測試專用資料夾");
    dir
}

fn run(format: Format, inputs: Vec<PathBuf>, out: &Path, conflict: Conflict) -> Vec<Status> {
    let count = inputs.len();
    let (tx, rx) = mpsc::channel();
    let _job = job::start(
        Request {
            inputs,
            out_dir: Some(out.to_path_buf()),
            conflict,
            threads: 4,
            format,
            password: None,
            reserved: Vec::new(),
        },
        move |event| {
            let _ = tx.send(event);
        },
    );
    collect(&rx, count)
}

fn collect(events: &mpsc::Receiver<Event>, count: usize) -> Vec<Status> {
    let mut status = vec![None; count];
    for event in events {
        match event {
            Event::Finished(index, finished) => status[index] = Some(finished),
            Event::AllDone => break,
            Event::Started(_) | Event::Progress(..) => {}
        }
    }
    status
        .into_iter()
        .map(|status| status.expect("每個檔案都應回報結果"))
        .collect()
}

/// 依格式補上副檔名。
fn with_extension<const N: usize>(stems: [&str; N], format: Format) -> [String; N] {
    stems.map(|stem| format!("{stem}.{}", format.extension()))
}

/// 資料夾內的項目，不含已有對應 `.md` 的圖片資料夾。
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .expect("無法列出輸出資料夾")
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().is_none_or(|kind| kind != "files")
                || !path.with_extension("md").exists()
        })
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 一頁的合成 PDF，`resources` 與 `content` 為該頁的資源與內容。交叉引用正確。
fn one_page_pdf(resources: &str, content: &str, extra: &[&str]) -> String {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_owned(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
             /Resources << {resources} >> >>"
        ),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
    ];
    objects.extend(extra.iter().map(|&object| object.to_owned()));
    let mut pdf = String::from("%PDF-1.5\n");
    let mut offsets = String::new();
    for (index, object) in objects.iter().enumerate() {
        writeln!(offsets, "{:010} 00000 n ", pdf.len()).expect("寫入 String");
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).expect("寫入 String");
    }
    let xref = pdf.len();
    let size = objects.len() + 1;
    write!(
        pdf,
        "xref\n0 {size}\n0000000000 65535 f \n{offsets}trailer\n<< /Size {size} /Root 1 0 R >>\n\
         startxref\n{xref}\n%%EOF"
    )
    .expect("寫入 String");
    pdf
}

fn damaged_file_does_not_stop_the_batch(format: Format) {
    let input = setup("batch-in", format);
    let out = setup("batch-out", format);
    let damaged = input.join("損毀.pdf");
    fs::write(&damaged, b"%PDF-1.7 not really a pdf").unwrap();

    let status = run(
        format,
        vec![
            fixture("text.pdf"),
            damaged,
            fixture("table.pdf"),
            fixture("image.pdf"),
            fixture("columns.pdf"),
        ],
        &out,
        Conflict::Rename,
    );
    for index in [0, 2, 3, 4] {
        let Status::Done {
            output,
            pages: 1,
            no_text: false,
            ..
        } = &status[index]
        else {
            panic!("第 {index} 個檔案應轉換成功：{:?}", status[index]);
        };
        assert!(fs::metadata(output).unwrap().len() > 100);
    }
    assert!(matches!(&status[1], Status::Failed(_)), "{:?}", status[1]);
    assert_eq!(
        names(&out),
        with_extension(["columns", "image", "table", "text"], format)
    );
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

/// 一頁含一行文字的合成 PDF，交叉引用的位置錯誤。
fn damaged_xref_pdf() -> String {
    let content = "BT /F1 24 Tf 72 700 Td (Synthetic text) Tj ET";
    format!(
        "%PDF-1.4\n\
         1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n\
         5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n\
         trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n12\n%%EOF\n",
        content.len()
    )
}

fn damaged_xref_is_rebuilt_and_flagged_for_the_whole_document(format: Format) {
    let input = setup("rebuilt-in", format);
    let out = setup("rebuilt-out", format);
    let damaged = input.join("交叉引用損壞.pdf");
    fs::write(&damaged, damaged_xref_pdf()).unwrap();

    let status = run(
        format,
        vec![damaged, fixture("text.pdf")],
        &out,
        Conflict::Rename,
    );
    let Status::Done {
        pages: 1,
        review:
            Review {
                rebuilt: true,
                incomplete: false,
                nearly_empty: false,
            },
        no_text: false,
        warnings,
        ..
    } = &status[0]
    else {
        panic!("應重建並標示已修復：{:?}", status[0]);
    };
    assert!(warnings[0].starts_with("整份文件："), "{warnings:?}");
    assert!(
        warnings.iter().all(|text| !text.contains("第 0 頁")),
        "{warnings:?}"
    );
    assert!(
        matches!(&status[1], Status::Done { review, .. } if *review == Review::default()),
        "完好的檔案不應標示已修復：{:?}",
        status[1]
    );
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

fn protected_files_report_separate_reasons(format: Format) {
    let out = setup("protected", format);
    let cases = [
        ("password-rc4", Protection::PasswordRequired),
        ("password-aes", Protection::PasswordRequired),
        ("password-aes-256", Protection::PasswordRequired),
        ("custom-security", Protection::UnsupportedEncryption),
        ("text-no-copy", Protection::CopyingProhibited),
        ("../permissions/no-copy", Protection::CopyingProhibited),
        (
            "../permissions/no-copy-aes-256",
            Protection::CopyingProhibited,
        ),
        // `P` 被改成允許複製，`Perms` 仍禁止
        (
            "../permissions/mismatch-no-copy-aes-256",
            Protection::CopyingProhibited,
        ),
    ];
    let mut inputs: Vec<_> = cases
        .iter()
        .map(|(name, _)| fixture(&format!("stardust/{name}.pdf")))
        .collect();
    inputs.extend(
        [
            "stardust/rc4-128.pdf",
            "stardust/aes-128.pdf",
            "stardust/aes-256.pdf",
            "permissions/no-print.pdf",
            "permissions/no-print-aes-256.pdf",
            "permissions/unencrypted.pdf",
        ]
        .map(fixture),
    );
    let status = run(format, inputs, &out, Conflict::Rename);
    for ((name, expected), status) in cases.iter().zip(&status) {
        assert!(
            matches!(status, Status::Protected(actual, reported) if actual == expected && *reported == format),
            "{name}：{status:?}"
        );
    }
    for status in &status[cases.len()..] {
        assert!(
            matches!(status, Status::Done { review, .. } if *review == Review::default()),
            "不需密碼的檔案應正常轉換：{status:?}"
        );
    }
    let prohibited = Protection::CopyingProhibited.message(format);
    assert!(
        prohibited.contains(&format!("不允許轉成 {format}")),
        "{prohibited}"
    );
    let converted = [
        "aes-128",
        "aes-256",
        "no-print-aes-256",
        "no-print",
        "rc4-128",
        "unencrypted",
    ];
    assert_eq!(names(&out), with_extension(converted, format));
    fs::remove_dir_all(out).unwrap();
}

fn mismatched_permissions_are_reported_without_a_review(format: Format) {
    let out = setup("mismatch", format);
    let input = fixture("permissions/mismatch-no-print-aes-256.pdf");
    let status = run(format, vec![input], &out, Conflict::Rename);
    let Status::Done {
        no_text: false,
        review,
        warnings,
        ..
    } = &status[0]
    else {
        panic!("應轉換成功：{:?}", status[0]);
    };
    assert_eq!(*review, Review::default(), "{warnings:?}");
    let [warning] = &warnings[..] else {
        panic!("應只有權限的警告：{warnings:?}");
    };
    assert!(warning.starts_with("整份文件：檔案的權限設定"), "{warning}");
    fs::remove_dir_all(out).unwrap();
}

fn encrypted_file_with_a_damaged_xref_is_not_rebuilt(format: Format) {
    let input = setup("encrypted-xref-in", format);
    let out = setup("encrypted-xref-out", format);
    let mut pdf = fs::read(fixture("permissions/no-print-aes-256.pdf")).unwrap();
    let key = b"startxref\n";
    let at = pdf
        .windows(key.len())
        .rposition(|bytes| bytes == key)
        .unwrap();
    pdf.truncate(at + key.len());
    pdf.extend_from_slice(b"7\n%%EOF\n");
    let path = input.join("damaged.pdf");
    fs::write(&path, pdf).unwrap();
    let status = run(format, vec![path], &out, Conflict::Rename);
    let Status::Failed(message) = &status[0] else {
        panic!("已加密的檔案不重建：{:?}", status[0]);
    };
    assert!(message.contains("無法重建"), "{message}");
    assert_eq!(names(&out).len(), 0, "不應留下輸出或暫存檔");
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

fn flawed_files_are_converted_and_flagged_as_incomplete(format: Format) {
    let out = setup("incomplete", format);
    // 檔名、內容是否不完整
    let cases = [
        ("jpeg2000_truncated", true),
        ("jpeg2000-high-throughput", true),
        // 資料損壞的 JBIG2
        ("jbig2", true),
        ("jbig2-extended", true),
        ("jpeg_truncated", true),
        ("one_broken_page", true),
        ("soft_mask_missing", false),
    ];
    let inputs = cases.map(|(name, _)| fixture(&format!("stardust/{name}.pdf")));
    let status = run(format, inputs.to_vec(), &out, Conflict::Rename);
    for ((name, expected), status) in cases.iter().zip(&status) {
        let Status::Done {
            review, warnings, ..
        } = status
        else {
            panic!("{name} 應轉換成功：{status:?}");
        };
        assert_eq!(review.incomplete, *expected, "{name}：{warnings:?}");
        // 這份檔案只有一張圖片，留白後沒有其他內容
        assert_eq!(review.nearly_empty, *name == "jbig2-extended", "{name}");
        assert!(!warnings.is_empty(), "{name} 應列出警告");
    }
    fs::remove_dir_all(out).unwrap();
}

fn jpeg2000_image_is_decoded_without_warnings(format: Format) {
    let out = setup("jpeg2000", format);
    let input = fixture("stardust/jpeg2000.pdf");
    let status = run(format, vec![input], &out, Conflict::Rename);
    let Status::Done {
        output,
        review,
        warnings,
        ..
    } = &status[0]
    else {
        panic!("應轉換成功：{:?}", status[0]);
    };
    assert_eq!(*review, Review::default());
    assert!(warnings.is_empty(), "{warnings:?}");
    // 無失真的圖片存成 PNG
    assert_eq!(picture_size(output), [32, 16]);
    fs::remove_dir_all(out).unwrap();
}

fn jbig2_scan_is_decoded_without_warnings(format: Format) {
    let out = setup("jbig2", format);
    let status = run(
        format,
        vec![fixture("stardust/jbig2-scan.pdf")],
        &out,
        Conflict::Rename,
    );
    let Status::Done {
        output,
        no_text: true,
        review,
        warnings,
        ..
    } = &status[0]
    else {
        panic!("應轉換成功：{:?}", status[0]);
    };
    assert_eq!(*review, Review::default());
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(picture_size(output), [77, 53]);
    fs::remove_dir_all(out).unwrap();
}

/// 輸出檔中第一張 PNG 的寬與高。
fn picture_size(output: &Path) -> [u32; 2] {
    let mut package = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let picture = package
        .file_names()
        .map(|name| name.expect("檔名應可讀取"))
        .find(|name| {
            Path::new(name.as_ref())
                .extension()
                .is_some_and(|extension| extension == "png")
        })
        .expect("應有圖片")
        .into_owned();
    // PNG 檔頭之後是 IHDR，第 16 位元組起為寬與高
    let mut header = [0; 24];
    package
        .by_name(&picture)
        .unwrap()
        .read_exact(&mut header)
        .unwrap();
    [16, 20].map(|at| u32::from_be_bytes(header[at..at + 4].try_into().unwrap()))
}

fn documents_without_content_are_flagged(format: Format) {
    let input = setup("empty-in", format);
    let out = setup("empty-out", format);
    let unused = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let image = |filter: &str, data: &str| {
        format!(
            "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8 /Filter /{filter} /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
    };
    let draw = "q 612 0 0 792 0 0 cm /I Do Q";
    let picture = "/XObject << /I 5 0 R >>";
    let files = [
        ("空白", one_page_pdf("", "", &[unused])),
        (
            "無法解碼的掃描頁",
            one_page_pdf(picture, draw, &[&image("JPXDecode", "x")]),
        ),
        (
            "掃描頁",
            one_page_pdf(picture, draw, &[&image("ASCIIHexDecode", "80>")]),
        ),
    ]
    .map(|(name, pdf)| {
        let path = input.join(name).with_extension("pdf");
        fs::write(&path, pdf).unwrap();
        path
    });
    let reviews: Vec<_> = run(format, files.to_vec(), &out, Conflict::Rename)
        .into_iter()
        .map(|status| match status {
            Status::Done {
                no_text: true,
                review,
                ..
            } => (review.incomplete, review.nearly_empty),
            other => panic!("應轉換成功：{other:?}"),
        })
        .collect();
    assert_eq!(reviews, [(false, true), (true, true), (false, false)]);
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

fn conflict_modes_follow_the_existing_rules(format: Format) {
    let out = setup("conflict", format);
    let existing = out.join("text").with_extension(format.extension());
    fs::write(&existing, b"original").unwrap();

    let status = run(format, vec![fixture("text.pdf")], &out, Conflict::Skip);
    assert!(matches!(status[0], Status::Skipped { .. }));
    let status = run(format, vec![fixture("text.pdf")], &out, Conflict::Rename);
    assert!(
        matches!(&status[0], Status::Done { output, .. } if output.file_stem().is_some_and(|stem| stem == "text (1)"))
    );
    assert_eq!(fs::read(&existing).unwrap(), b"original");

    let status = run(format, vec![fixture("text.pdf")], &out, Conflict::Overwrite);
    assert!(matches!(&status[0], Status::Done { output, .. } if *output == existing));
    assert!(fs::read(&existing).unwrap().starts_with(b"PK"));
    assert_eq!(names(&out), with_extension(["text (1)", "text"], format));
    fs::remove_dir_all(out).unwrap();
}

/// 模擬 Word 開啟目標：允許他人讀取，拒絕寫入與刪除。
#[cfg(windows)]
fn target_opened_by_another_program_is_left_intact(format: Format) {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;

    let out = setup("locked", format);
    let existing = out.join("text").with_extension(format.extension());
    fs::write(&existing, b"original").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .open(&existing)
        .unwrap();
    let status = run(format, vec![fixture("text.pdf")], &out, Conflict::Overwrite);
    drop(lock);
    let Status::Failed(message) = &status[0] else {
        panic!("目標被占用時應失敗：{:?}", status[0]);
    };
    assert!(message.contains("Word"), "{message}");
    assert_eq!(fs::read(&existing).unwrap(), b"original");
    assert_eq!(names(&out), with_extension(["text"], format));
    fs::remove_dir_all(out).unwrap();
}

fn cancelled_batch_reports_every_file_and_leaves_nothing(format: Format) {
    let out = setup("cancel", format);
    let inputs = vec![fixture("columns.pdf"); 8];
    let count = inputs.len();
    let (tx, rx) = mpsc::channel();
    let handle = job::start(
        Request {
            inputs,
            out_dir: Some(out.clone()),
            conflict: Conflict::Rename,
            threads: 2,
            format,
            password: None,
            reserved: Vec::new(),
        },
        move |event| {
            let _ = tx.send(event);
        },
    );
    handle.cancel();
    let status = collect(&rx, count);
    assert!(status.iter().any(|s| matches!(s, Status::Cancelled)));
    let done = status
        .iter()
        .filter(|s| matches!(s, Status::Done { .. }))
        .count();
    assert_eq!(names(&out).len(), done, "取消的檔案不應留下輸出或暫存檔");
    fs::remove_dir_all(out).unwrap();
}

/// 轉換途中才取消：進度回報後取消，不留下檔案，之後同一個檔案仍可轉換。
fn cancelling_midway_allows_the_next_conversion(format: Format) {
    let out = setup("midway", format);
    let input = fixture("text.pdf");
    let path = out.join("text").with_extension(format.extension());
    let target = Target::exact(&path, Conflict::Skip);
    let reservations = Reservations::default();
    let cancel = AtomicBool::new(false);
    let result = convert_file(&input, &target, None, &reservations, &cancel, &|done| {
        assert!(done > 0.);
        cancel.store(true, Ordering::Relaxed);
    });
    assert!(cancel.load(Ordering::Relaxed), "應先回報進度");
    assert!(matches!(result, Err(ExtractError::Cancelled)), "{result:?}");
    assert!(names(&out).is_empty(), "不應留下輸出或暫存檔");

    cancel.store(false, Ordering::Relaxed);
    let (outcome, _) =
        convert_file(&input, &target, None, &reservations, &cancel, &|_| {}).unwrap();
    assert_eq!(outcome.pages, 1);
    assert_eq!(names(&out), with_extension(["text"], format));
    fs::remove_dir_all(out).unwrap();
}

fn source_pdf_is_never_replaced(format: Format) {
    let out = setup("source", format);
    // 副檔名符合輸出格式、內容是 PDF 的來源
    let path = out.join("來源").with_extension(format.extension());
    let pdf = fs::read(fixture("text.pdf")).unwrap();
    fs::write(&path, &pdf).unwrap();
    let result = convert_file(
        &path,
        &Target::exact(&path, Conflict::Overwrite),
        None,
        &Reservations::default(),
        &AtomicBool::new(false),
        &|_| {},
    );
    assert!(
        matches!(&result, Err(ExtractError::Other(message)) if message.contains("來源 PDF")),
        "{result:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), pdf);
    assert_eq!(names(&out).len(), 1);
    fs::remove_dir_all(out).unwrap();
}

/// 輸出檔的主要內容。
fn body(output: &Path, format: Format) -> String {
    let part = match format {
        Format::Docx => "word/document.xml",
        Format::Odt => "content.xml",
        Format::Markdown | Format::Txt => unreachable!("不是壓縮封裝"),
    };
    let mut xml = String::new();
    zip::ZipArchive::new(fs::File::open(output).unwrap())
        .unwrap()
        .by_name(part)
        .expect("應有主要內容")
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

/// 去除標籤與空白後的文字。
fn compact(xml: &str) -> String {
    let text = xml
        .split('<')
        .filter_map(|part| part.split_once('>'))
        .map(|(_, text)| text);
    text.flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// 轉換一個檔案，回傳輸出路徑與頁數。
fn convert_one(format: Format, input: PathBuf, out: &Path) -> (PathBuf, usize) {
    match run(format, vec![input], out, Conflict::Rename).remove(0) {
        Status::Done { output, pages, .. } => (output, pages),
        other => panic!("應轉換成功：{other:?}"),
    }
}

/// 官方空白表單：特殊字框的中文字型、模擬粗體、以線條畫的填空底線與表格。
fn official_form_keeps_text_table_and_pages(format: Format) {
    let out = setup("form", format);
    let (output, pages) = convert_one(format, fixture("customs-affidavit.pdf"), &out);
    assert_eq!(pages, 1);
    let xml = body(&output, format);
    let text = compact(&xml);

    // 標題、本文與日期依原稿順序，沒有缺字
    let mut rest = text.as_str();
    for expected in [
        "財政部關務署基隆關報關公司(行)承受切結書",
        "立切結書人為報關公司",
        "原負責人",
        "中華民國年月日",
    ] {
        let at = rest
            .find(expected)
            .unwrap_or_else(|| panic!("缺少或順序錯誤「{expected}」：{text}"));
        rest = &rest[at + expected.len()..];
    }

    let (table, cell) = match format {
        Format::Docx => ("<w:tbl>", "<w:tc>"),
        Format::Odt => ("<table:table ", "<table:table-cell"),
        Format::Markdown | Format::Txt => unreachable!("不檢查 XML"),
    };
    assert_eq!(xml.matches(table).count(), 1, "應有一個原生表格");
    let cells: Vec<_> = xml
        .split(cell)
        .skip(1)
        // 補回被切開的標籤，才能正確去除屬性
        .map(|part| compact(&format!("<{part}")))
        .collect();
    for label in [
        "公司行號",
        "營業地址",
        "公司統一編號",
        "箱號",
        "聯絡電話",
        "立切結書人-新負責人",
        "立切結書人-原負責人",
        "身分證字號",
        "住址",
        "（簽名）（印鑑）",
        "（印鑑）",
    ] {
        assert!(
            cells.iter().any(|text| text.starts_with(label)),
            "表格缺少「{label}」：{cells:?}"
        );
    }
    let addresses = cells.iter().filter(|text| *text == "住址").count();
    assert_eq!(addresses, 2, "{cells:?}");
    let underlined = match format {
        Format::Docx => xml.contains("<w:u "),
        Format::Odt => xml.contains("text-underline-style=\"solid\""),
        Format::Markdown | Format::Txt => unreachable!("不檢查 XML"),
    };
    assert!(underlined, "填空處應保留底線");
    fs::remove_dir_all(out).unwrap();
}

/// 兩欄文字先讀完左欄再讀右欄。
fn columns_keep_the_reading_order(format: Format) {
    let out = setup("columns", format);
    let (output, _) = convert_one(format, fixture("columns.pdf"), &out);
    let text = compact(&body(&output, format));
    let positions: Vec<_> = [
        "雙欄排版測試",
        "【左欄開頭】",
        "環保志工隊",
        "【右欄內容】",
        "最後提醒各位住戶",
    ]
    .iter()
    .map(|mark| {
        text.find(mark)
            .unwrap_or_else(|| panic!("缺少「{mark}」：{text}"))
    })
    .collect();
    assert!(positions.is_sorted(), "{positions:?}");
    fs::remove_dir_all(out).unwrap();
}

/// 同一張 4×2 圖片（左半紅、右半藍）以五種方式繪製：直立、順時針 90 度、水平鏡射、遮罩與縮小。
fn rotated_mirrored_and_masked_images_are_kept(format: Format) {
    let input = setup("images-in", format);
    let out = setup("images-out", format);
    let image = |extra: &str, data: &str| {
        format!(
            "<< /Type /XObject /Subtype /Image /Width 4 /Height 2 /BitsPerComponent 8 \
             /Filter /ASCIIHexDecode {extra} /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
    };
    let pixels = format!("{}>", "FF0000FF00000000FF0000FF".repeat(2));
    let draw = "q 40 0 0 20 100 700 cm /A Do Q\n\
        q 0 -40 20 0 100 600 cm /A Do Q\n\
        q -40 0 0 20 140 500 cm /A Do Q\n\
        q 40 0 0 20 100 400 cm /B Do Q\n\
        q 2 0 0 1 100 300 cm /A Do Q";
    let source = input.join("圖片.pdf");
    let pdf = one_page_pdf(
        "/XObject << /A 5 0 R /B 6 0 R >>",
        draw,
        &[
            &image("/ColorSpace /DeviceRGB", &pixels),
            &image("/ColorSpace /DeviceRGB /SMask 7 0 R", &pixels),
            &image("/ColorSpace /DeviceGray", "FFFF0000FFFF0000>"),
        ],
    );
    fs::write(&source, pdf).unwrap();
    let (output, _) = convert_one(format, source, &out);

    // 五處都保留，大小與方向依原稿
    let xml = body(&output, format);
    let sizes =
        [(40, 20), (20, 40), (40, 20), (40, 20), (2, 1)].map(|(width, height)| match format {
            Format::Docx => format!("cx=\"{}\" cy=\"{}\"", width * 12_700, height * 12_700),
            Format::Markdown | Format::Txt => unreachable!("不記錄尺寸"),
            Format::Odt => format!("svg:width=\"{width}.00pt\" svg:height=\"{height}.00pt\""),
        });
    let mut rest = xml.as_str();
    for size in sizes {
        let at = rest
            .find(&size)
            .unwrap_or_else(|| panic!("缺少 {size}：{xml}"));
        rest = &rest[at + size.len()..];
    }

    let pictures = pictures(&output, &input);
    let [upright, rotated, mirrored, masked] = &pictures[..] else {
        panic!("相同的圖片應共用，共四張：{}", pictures.len());
    };
    let red = |pixel: &slint::Rgba8Pixel| pixel.r > 200 && pixel.b < 60 && pixel.a > 200;
    let blue = |pixel: &slint::Rgba8Pixel| pixel.b > 200 && pixel.r < 60 && pixel.a > 200;
    let size = |picture: &Picture| (picture.width(), picture.height());
    let first = |picture: &Picture| picture.as_slice()[0];
    let last = |picture: &Picture| *picture.as_slice().last().unwrap();
    assert_eq!(
        [upright, rotated, mirrored, masked].map(size),
        [(4, 2), (2, 4), (4, 2), (4, 2)]
    );
    assert!(red(&first(upright)) && blue(&last(upright)));
    assert!(red(&first(rotated)) && blue(&last(rotated)), "上紅下藍");
    assert!(blue(&first(mirrored)) && red(&last(mirrored)), "左藍右紅");
    assert!(red(&first(masked)));
    assert_eq!(last(masked).a, 0, "右半應透明");
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

type Picture = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

/// 依檔名順序解碼輸出檔的 PNG，`dir` 供暫存。
fn pictures(output: &Path, dir: &Path) -> Vec<Picture> {
    let mut package = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let mut pictures = Vec::new();
    for index in 0..package.len() {
        let mut entry = package.by_index(index).unwrap();
        let name = entry.name().unwrap().replace('/', "-");
        if Path::new(&name)
            .extension()
            .is_none_or(|kind| kind != "png")
        {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        let path = dir.join(&name);
        fs::write(&path, data).unwrap();
        let picture = slint::Image::load_from_path(&path).expect("應為有效的 PNG");
        pictures.push((name, picture.to_rgba8().expect("應有像素")));
    }
    pictures.sort_by(|a, b| a.0.cmp(&b.0));
    pictures.into_iter().map(|(_, picture)| picture).collect()
}

fn special_characters_are_escaped(format: Format) {
    let input = setup("escape-in", format);
    let out = setup("escape-out", format);
    let source = input.join("符號.pdf");
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let draw = "BT /F1 24 Tf 72 700 Td (A<B>&\"C\") Tj ET";
    fs::write(
        &source,
        one_page_pdf("/Font << /F1 5 0 R >>", draw, &[font]),
    )
    .unwrap();
    let (output, _) = convert_one(format, source, &out);
    let text = compact(&body(&output, format));
    let text = text.replace("&quot;", "\"");
    assert!(text.contains("A&lt;B&gt;&amp;\"C\""), "{text}");
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}

fn output_is_a_valid_package_with_the_source_text(format: Format) {
    let input = setup("content-in", format);
    let out = setup("content-out", format);
    let source = input.join("內容.pdf");
    fs::write(&source, damaged_xref_pdf()).unwrap();
    let status = run(format, vec![source], &out, Conflict::Rename);
    let Status::Done { output, .. } = &status[0] else {
        panic!("應轉換成功：{:?}", status[0]);
    };
    let mut package = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let part = match format {
        Format::Docx => "word/document.xml",
        Format::Odt => "content.xml",
        Format::Markdown | Format::Txt => unreachable!("不是壓縮封裝"),
    };
    let mut xml = String::new();
    package
        .by_name(part)
        .expect("應有主要內容")
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("Synthetic text"), "{xml}");
    if format == Format::Odt {
        let mut kind = String::new();
        // ODF 要求 mimetype 是第一個項目
        package
            .by_index(0)
            .unwrap()
            .read_to_string(&mut kind)
            .unwrap();
        assert_eq!(kind, "application/vnd.oasis.opendocument.text");
    }
    drop(package);
    fs::remove_dir_all(input).unwrap();
    fs::remove_dir_all(out).unwrap();
}
