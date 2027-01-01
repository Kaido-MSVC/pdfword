//! TXT 輸出：內容、沒有文字的原因、保護設定、取消與同名處理。

use pdfword::convert::{Outcome, convert_file};
use pdfword::extract::{ExtractError, NoText, Protection};
use pdfword::job::{self, Event, Request, Status};
use pdfword::output::{Committed, Conflict, Format, Reservations, Target};
use stardust_sea_pdf::output::write_text;
use stardust_sea_pdf::reader::Reader;
use stardust_sea_pdf::text::Options;
use stardust_sea_pdf::{Error, Password};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

/// 測試專用的資料夾，結束時刪除。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("pdfword-txt-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).expect("無法建立測試專用資料夾");
        Self(path)
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).expect("無法寫入測試檔");
        path
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .expect("無法列出資料夾")
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 有文字對照的字型 `F1`，以及字形名稱沒有對照的 Type 3 字型 `F2`。
const HELVETICA: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
const UNMAPPED: &str = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] \
     /FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 /LastChar 65 /Widths [1000] \
     /Encoding << /Type /Encoding /Differences [65 /shape] >> /CharProcs << /shape 5 0 R >> >>";
/// 不存在的壓縮方式，整頁無法讀取。
const UNREADABLE: &str = "/Filter /Synthetic";

/// 每頁為（內容串流的額外屬性, 內容）的合成 PDF，交叉引用正確。
fn pdf(pages: &[(&str, &str)]) -> String {
    let stream = |extra: &str, content: &str| {
        format!(
            "<< /Length {} {extra} >>\nstream\n{content}\nendstream",
            content.len()
        )
    };
    let kids: Vec<_> = (0..pages.len())
        .map(|index| format!("{} 0 R", 6 + index * 2))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>",
            pages.len(),
            kids.join(" ")
        ),
        HELVETICA.to_owned(),
        UNMAPPED.to_owned(),
        stream("", "1000 0 d0 0 0 500 500 re f"),
    ];
    for (index, (extra, content)) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
            7 + index * 2
        ));
        objects.push(stream(extra, content));
    }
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

const VISIBLE: &str = "BT /F1 12 Tf 72 700 Td (Visible words) Tj ET";
const INVISIBLE: &str = "BT /F1 12 Tf 3 Tr 72 700 Td (Recognized words) Tj ET";
const SPACES: &str = "BT /F1 12 Tf 72 700 Td (   ) Tj ET";
const SHAPES: &str = "BT /F2 12 Tf 72 700 Td (AAA) Tj ET";

fn convert(
    input: &Path,
    output: &Path,
    password: Option<&str>,
    conflict: Conflict,
) -> Result<(Outcome, Committed), ExtractError> {
    let password = password.map(|text| Password::new(text).expect("測試密碼不會太長"));
    convert_file(
        input,
        &Target::exact(output, conflict),
        password.as_ref(),
        &Reservations::default(),
        &AtomicBool::new(false),
        &|_| {},
    )
}

/// `write_text` 的內容與警告。
fn reference(source: &[u8], password: Option<&str>) -> Result<(Vec<u8>, Vec<String>), Error> {
    let password = password.map(|text| Password::new(text).expect("測試密碼不會太長"));
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(source, password.as_ref(), &cancel)?;
    let (text, warnings) = write_text(&mut reader, &Options::default(), Vec::new(), |_| {})?;
    let warnings = warnings
        .iter()
        .map(|warning| match warning.page {
            None => format!("整份文件：{warning}"),
            Some(page) => format!("第 {page} 頁：{warning}"),
        })
        .collect();
    Ok((text, warnings))
}

/// 資料夾與子資料夾內的 PDF。
fn pdfs(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("無法列出測試檔") {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(pdfs(&path));
        } else if path.extension().is_some_and(|kind| kind == "pdf") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// 測試檔的密碼，見 `tests/fixtures/src/password.py`。
fn password_of(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    [
        ("plain-", "user pw"),
        ("chinese-", "密碼"),
        ("spaces-", "  前後空白  "),
        ("restricted-", "user pw"),
        ("no-copy-", "owner pw"),
    ]
    .into_iter()
    .find_map(|(prefix, password)| name.starts_with(prefix).then_some(password))
}

/// 內容與警告都和 `write_text` 相同，包含無法讀取的頁面、沒有對照的字元與整份文件的警告。
#[test]
fn output_and_warnings_match_write_text() {
    let dir = TempDir::new();
    let synthetic = [
        (
            "混合.pdf",
            vec![
                ("", VISIBLE),
                (UNREADABLE, VISIBLE),
                ("", ""),
                ("", SHAPES),
                (UNREADABLE, ""),
                ("", INVISIBLE),
            ],
        ),
        ("首頁無法讀取.pdf", vec![(UNREADABLE, ""), ("", VISIBLE)]),
        ("空白頁與無法讀取.pdf", vec![("", ""), (UNREADABLE, "")]),
        ("全部無法讀取.pdf", vec![(UNREADABLE, ""); 2]),
    ]
    .map(|(name, pages)| dir.file(name, pdf(&pages)));
    let mut cases: Vec<_> = synthetic.into_iter().map(|path| (path, None)).collect();
    for path in pdfs(Path::new("tests/fixtures")) {
        let password = password_of(&path);
        if password.is_some() {
            cases.push((path.clone(), password));
        }
        cases.push((path, None));
    }

    let (mut same, mut blank, mut failed) = (0, 0, 0);
    let mut seen = String::new();
    for (index, (input, password)) in cases.iter().enumerate() {
        let output = dir.0.join(format!("{index}.txt"));
        let result = convert(input, &output, *password, Conflict::Skip);
        let expected = reference(&fs::read(input).unwrap(), *password);
        let name = input.display();
        match (result, expected) {
            (Ok((outcome, _)), Ok((text, warnings))) => {
                assert_eq!(fs::read(&output).unwrap(), text, "{name}");
                assert_eq!(outcome.diagnostics, warnings, "{name}");
                seen.push_str(&warnings.join("\n"));
                same += 1;
            }
            (
                Err(ExtractError::NoText {
                    warnings: found, ..
                }),
                Ok((text, warnings)),
            ) => {
                assert!(text.iter().all(u8::is_ascii_whitespace), "{name}");
                assert_eq!(found, warnings, "{name}");
                assert!(!output.exists(), "{name}");
                blank += 1;
            }
            (Err(ExtractError::Protected(_) | ExtractError::Other(_)), Err(_)) => {
                assert!(!output.exists(), "{name}");
                failed += 1;
            }
            (result, expected) => panic!("{name}：{result:?}，write_text：{expected:?}"),
        }
    }
    assert!(
        same >= 15 && blank >= 3 && failed >= 5,
        "{same} {blank} {failed}"
    );
    for expected in [
        "第 2 頁：頁面無法完整解讀",
        "第 4 頁：3 個字元沒有對應的文字",
        "整份文件：",
    ] {
        assert!(seen.contains(expected), "應比對到「{expected}」：{seen}");
    }
}

#[test]
fn pages_are_separated_and_invisible_text_is_included() {
    let dir = TempDir::new();
    let input = dir.file(
        "掃描.pdf",
        pdf(&[("", VISIBLE), (UNREADABLE, ""), ("", INVISIBLE)]),
    );
    let output = dir.0.join("掃描.txt");
    let (outcome, _) = convert(&input, &output, None, Conflict::Skip).expect("應可輸出");
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        "Visible words\n\n\n\nRecognized words\n"
    );
    assert_eq!(outcome.pages, 3);
    assert!(outcome.review.incomplete, "有頁面無法讀取");
}

#[test]
fn chinese_text_is_utf8_without_a_mark() {
    let dir = TempDir::new();
    let output = dir.0.join("中文.txt");
    let input = Path::new("tests/fixtures/text.pdf");
    let (outcome, _) = convert(input, &output, None, Conflict::Skip).expect("應可輸出");
    let text = String::from_utf8(fs::read(output).unwrap()).expect("應為 UTF-8");
    assert!(!text.starts_with('\u{feff}') && !text.contains('\r'));
    let chinese = text.chars().filter(|c| ('一'..='鿿').contains(c)).count();
    assert!(chinese > 50, "{text}");
    assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
}

/// 沒有文字時不產生檔案，覆寫模式也不更動既有檔案，並說明原因。
#[test]
fn files_without_text_are_not_written() {
    for (pages, expected) in [
        (vec![("", "")], NoText::Blank),
        (vec![("", SPACES), ("", "")], NoText::Blank),
        // 只有部分頁面無法讀取，不是檔案錯誤
        (vec![(UNREADABLE, ""), ("", SPACES)], NoText::Blank),
        (vec![("", SHAPES)], NoText::Unmapped(3)),
        (vec![("", SHAPES), ("", SPACES)], NoText::Unmapped(3)),
    ] {
        let dir = TempDir::new();
        let input = dir.file("來源.pdf", pdf(&pages));
        let output = dir.file("來源.txt", "既有");
        let result = convert(&input, &output, None, Conflict::Overwrite);
        let Err(ExtractError::NoText { reason, .. }) = result else {
            panic!("{pages:?} 應回報沒有文字：{result:?}");
        };
        assert_eq!(reason, expected, "{pages:?}");
        assert_eq!(
            reason.to_string().contains("掃描"),
            expected == NoText::Blank
        );
        assert_eq!(fs::read_to_string(&output).unwrap(), "既有");
        assert_eq!(dir.names(), ["來源.pdf", "來源.txt"], "不應留下暫存檔");
    }
}

#[test]
fn file_with_only_unreadable_pages_is_an_error() {
    let dir = TempDir::new();
    let input = dir.file("損壞.pdf", pdf(&[(UNREADABLE, ""), (UNREADABLE, "")]));
    let result = convert(&input, &dir.0.join("損壞.txt"), None, Conflict::Skip);
    assert!(matches!(result, Err(ExtractError::Other(_))), "{result:?}");
    assert_eq!(dir.names(), ["損壞.pdf"]);
}

#[test]
fn protected_files_need_the_right_password() {
    use Protection::{CopyingProhibited, IncorrectPassword, PasswordRejected, PasswordRequired};
    for (name, password, expected) in [
        ("plain", None, Some(PasswordRequired)),
        ("plain", Some("nope"), Some(IncorrectPassword)),
        ("plain", Some("user pw"), None),
        ("no-copy", None, Some(CopyingProhibited)),
        ("no-copy", Some("nope"), Some(PasswordRejected)),
        ("no-copy", Some("owner pw"), None),
    ] {
        let dir = TempDir::new();
        let input = PathBuf::from(format!("tests/fixtures/password/{name}-aes-256.pdf"));
        let result = convert(&input, &dir.0.join("輸出.txt"), password, Conflict::Skip);
        let found = match &result {
            Ok(_) => None,
            Err(ExtractError::Protected(protection)) => Some(*protection),
            Err(error) => panic!("{name}：{error}"),
        };
        assert_eq!(found, expected, "{name} {password:?}");
        assert_eq!(dir.names().len(), usize::from(expected.is_none()));
    }
    let message = CopyingProhibited.message(Format::Txt);
    assert!(message.contains("不允許轉成 TXT"), "{message}");
}

#[test]
fn existing_files_follow_the_conflict_setting() {
    for (conflict, names, replaced) in [
        (
            Conflict::Rename,
            vec!["來源 (1).txt", "來源.pdf", "來源.txt"],
            false,
        ),
        (Conflict::Overwrite, vec!["來源.pdf", "來源.txt"], true),
        (Conflict::Skip, vec!["來源.pdf", "來源.txt"], false),
    ] {
        let dir = TempDir::new();
        let input = dir.file("來源.pdf", pdf(&[("", VISIBLE)]));
        let output = dir.file("來源.txt", "既有");
        let (tx, rx) = mpsc::channel();
        let _job = job::start(
            Request {
                inputs: vec![input],
                out_dir: None,
                conflict,
                threads: 1,
                format: Format::Txt,
                password: None,
                reserved: Vec::new(),
            },
            move |event| {
                let _ = tx.send(event);
            },
        );
        let status = rx.iter().find_map(|event| match event {
            Event::Finished(_, status) => Some(status),
            _ => None,
        });
        assert_eq!(
            matches!(status, Some(Status::Skipped { .. })),
            conflict == Conflict::Skip,
            "{status:?}"
        );
        assert_eq!(dir.names(), names, "{conflict:?}");
        let expected = if replaced {
            "Visible words\n"
        } else {
            "既有"
        };
        assert_eq!(
            fs::read_to_string(output).unwrap(),
            expected,
            "{conflict:?}"
        );
    }
}

/// 讀到一半才取消，包含最後一頁已寫出之後。
#[test]
fn cancelling_keeps_the_existing_file() {
    for stop_at in [0., 0.5, 1.] {
        let dir = TempDir::new();
        let input = dir.file("來源.pdf", pdf(&[("", VISIBLE); 4]));
        let output = dir.file("來源.txt", "既有");
        let cancel = AtomicBool::new(stop_at == 0.);
        let result = convert_file(
            &input,
            &Target::exact(&output, Conflict::Overwrite),
            None,
            &Reservations::default(),
            &cancel,
            &|done| {
                if done >= stop_at {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert!(
            matches!(result, Err(ExtractError::Cancelled)),
            "{stop_at}：{result:?}"
        );
        assert_eq!(fs::read_to_string(&output).unwrap(), "既有");
        assert_eq!(dir.names(), ["來源.pdf", "來源.txt"], "不應留下暫存檔");
    }
}

#[test]
fn progress_advances_page_by_page() {
    let dir = TempDir::new();
    let input = dir.file("來源.pdf", pdf(&[("", VISIBLE); 4]));
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    convert_file(
        &input,
        &Target::exact(&dir.0.join("輸出.txt"), Conflict::Skip),
        None,
        &Reservations::default(),
        &AtomicBool::new(false),
        &|done| tx.lock().unwrap().send(done).unwrap(),
    )
    .expect("應可輸出");
    drop(tx);
    assert_eq!(rx.iter().collect::<Vec<_>>(), [0.25, 0.5, 0.75, 1., 1.]);
}
