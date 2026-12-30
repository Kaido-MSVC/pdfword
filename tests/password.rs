//! 輸入密碼轉換：各種密碼的結果、重試時的同名處理與取消。測試檔以 qpdf 產生，密碼都是虛構的。

use pdfword::convert::Review;
use pdfword::extract::Protection;
use pdfword::job::{self, Conflict, Event, Request, Status};
use pdfword::output::Format;
use stardust_sea_pdf::Password;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

/// 測試專用的資料夾，結束時刪除。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("pdfword-password-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).expect("無法建立測試專用資料夾");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FORMATS: [Format; 4] = [Format::Docx, Format::Odt, Format::Markdown, Format::Txt];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/password/{name}.pdf"))
}

fn request(inputs: Vec<PathBuf>, out: &Path, format: Format, password: Option<&str>) -> Request {
    Request {
        inputs,
        out_dir: Some(out.to_path_buf()),
        conflict: Conflict::Rename,
        threads: 2,
        format,
        password: password.map(|text| Password::new(text).expect("測試密碼不會太長")),
        reserved: Vec::new(),
    }
}

fn run(request: Request) -> Vec<Status> {
    let mut status = vec![None; request.inputs.len()];
    let (tx, rx) = mpsc::channel();
    let _job = job::start(request, move |event| {
        let _ = tx.send(event);
    });
    for event in rx {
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

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .expect("無法列出資料夾")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn output(status: &Status) -> &Path {
    match status {
        Status::Done { output, .. } => output,
        other => panic!("應轉換完成：{other:?}"),
    }
}

fn protection(status: &Status) -> Protection {
    match status {
        Status::Protected(protection, _) => *protection,
        other => panic!("應因保護設定而沒有轉換：{other:?}"),
    }
}

/// 對兩種 AES 各轉換一次，沒有輸出時確認也沒有留下暫存檔。
fn each_aes(name: &str, password: Option<&str>, check: impl Fn(&Status)) {
    for bits in [128, 256] {
        let dir = TempDir::new();
        let input = fixture(&format!("{name}-aes-{bits}"));
        let status = run(request(vec![input], dir.path(), Format::Docx, password));
        check(&status[0]);
        let expected = usize::from(matches!(status[0], Status::Done { .. }));
        assert_eq!(names(dir.path()).len(), expected, "{name} {bits}");
    }
}

#[test]
fn correct_passwords_convert_without_a_review() {
    for (name, password) in [
        ("plain", "user pw"),
        ("chinese", "密碼"),
        ("chinese", "擁有者"),
        ("spaces", "  前後空白  "),
        ("spaces", "owner pw"),
        ("restricted", "owner pw"),
        ("no-copy", "owner pw"),
    ] {
        each_aes(name, Some(password), |status| {
            assert!(
                matches!(status, Status::Done { review, warnings, .. }
                    if *review == Review::default() && warnings.is_empty()),
                "{name}：{status:?}"
            );
        });
    }
}

#[test]
fn wrong_passwords_are_told_apart() {
    for (name, password, expected) in [
        ("chinese", None, Protection::PasswordRequired),
        ("chinese", Some("密嗎"), Protection::IncorrectPassword),
        // 前後空白屬於密碼的一部分
        ("spaces", Some("前後空白"), Protection::IncorrectPassword),
        ("restricted", Some("nope"), Protection::IncorrectPassword),
        ("no-copy", None, Protection::CopyingProhibited),
        ("no-copy", Some("nope"), Protection::PasswordRejected),
    ] {
        each_aes(name, password, |status| {
            assert_eq!(protection(status), expected, "{name}");
        });
    }
    assert_eq!(
        Protection::PasswordRejected.message(Format::Docx),
        "密碼不正確，或檔案禁止複製"
    );
}

#[test]
fn user_password_on_a_restricted_file_warns_without_a_review() {
    each_aes("restricted", Some("user pw"), |status| {
        let Status::Done {
            review, warnings, ..
        } = status
        else {
            panic!("應轉換完成：{status:?}");
        };
        assert_eq!(*review, Review::default(), "使用限制不是內容不完整");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("使用限制"), "{warnings:?}");
    });
}

#[test]
fn one_password_for_files_with_different_passwords() {
    for format in FORMATS {
        let dir = TempDir::new();
        let inputs = ["chinese-aes-128", "restricted-aes-256", "chinese-aes-256"].map(fixture);
        let status = run(request(inputs.to_vec(), dir.path(), format, Some("密碼")));
        assert_eq!(protection(&status[1]), Protection::IncorrectPassword);
        for index in [0, 2] {
            assert!(output(&status[index]).is_file());
        }
        // 剩下的檔案改用另一個密碼
        let status = run(request(
            vec![inputs[1].clone()],
            dir.path(),
            format,
            Some("user pw"),
        ));
        assert!(output(&status[0]).is_file());
        let expected = ["chinese-aes-128", "chinese-aes-256", "restricted-aes-256"]
            .map(|name| format!("{name}.{}", format.extension()));
        assert_eq!(names(dir.path()), expected, "不應產生多餘的檔案");
    }
}

/// 同一批次的另一個同名來源已寫出檔案，之後才以密碼重試。
#[test]
fn retry_keeps_the_output_of_another_source_with_the_same_name() {
    for format in FORMATS {
        for conflict in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            let dir = TempDir::new();
            let sources = ["甲", "乙"].map(|folder| {
                let folder = dir.path().join(folder);
                fs::create_dir(&folder).unwrap();
                folder.join("報告.pdf")
            });
            fs::copy("tests/fixtures/permissions/unencrypted.pdf", &sources[0]).unwrap();
            fs::copy(fixture("chinese-aes-256"), &sources[1]).unwrap();
            let out = dir.path().join("輸出");
            fs::create_dir(&out).unwrap();
            let start = |inputs: Vec<PathBuf>, password, reserved| {
                run(Request {
                    conflict,
                    reserved,
                    ..request(inputs, &out, format, password)
                })
            };
            let first = start(sources.to_vec(), None, Vec::new());
            assert_eq!(protection(&first[1]), Protection::PasswordRequired);
            let written = output(&first[0]).to_path_buf();
            let before = fs::read(&written).unwrap();

            let retry = |password| start(vec![sources[1].clone()], password, vec![written.clone()]);
            // 錯誤的密碼不占用名稱
            assert_eq!(
                protection(&retry(Some("nope"))[0]),
                Protection::IncorrectPassword
            );
            let status = retry(Some("密碼"));
            assert_eq!(fs::read(&written).unwrap(), before, "{conflict:?}");
            let extension = format.extension();
            assert_eq!(
                output(&status[0]),
                out.join(format!("報告 (1).{extension}"))
            );
            assert_eq!(
                names(&out),
                [format!("報告 (1).{extension}"), format!("報告.{extension}")],
                "{conflict:?}"
            );
            // 輸出已被刪除時不保留名稱
            fs::remove_file(&written).unwrap();
            fs::remove_file(output(&status[0])).unwrap();
            assert_eq!(output(&retry(Some("密碼"))[0]), written);
        }
    }
}

/// 使用者原本就有的同名檔案仍依設定處理。
#[test]
fn retry_follows_the_conflict_setting_for_existing_files() {
    for (conflict, expected) in [
        (
            Conflict::Rename,
            vec!["plain-aes-256 (1).docx", "plain-aes-256.docx"],
        ),
        (Conflict::Overwrite, vec!["plain-aes-256.docx"]),
        (Conflict::Skip, vec!["plain-aes-256.docx"]),
    ] {
        let dir = TempDir::new();
        let existing = dir.path().join("plain-aes-256.docx");
        fs::write(&existing, "既有").unwrap();
        let status = run(Request {
            conflict,
            ..request(
                vec![fixture("plain-aes-256")],
                dir.path(),
                Format::Docx,
                Some("user pw"),
            )
        });
        assert_eq!(names(dir.path()), expected, "{conflict:?}");
        let kept = fs::read(&existing).unwrap() == "既有".as_bytes();
        assert_eq!(kept, conflict != Conflict::Overwrite);
        assert_eq!(
            matches!(status[0], Status::Skipped { .. }),
            conflict == Conflict::Skip
        );
    }
}

#[test]
fn cancelled_retry_leaves_nothing_and_can_be_repeated() {
    for format in FORMATS {
        let dir = TempDir::new();
        let inputs = vec![fixture("plain-aes-128"), fixture("plain-aes-256")];
        let (tx, rx) = mpsc::channel();
        let handle = job::start(
            Request {
                threads: 1,
                ..request(inputs.clone(), dir.path(), format, Some("user pw"))
            },
            move |event| {
                let _ = tx.send(event);
            },
        );
        let mut cancelled = 0;
        for event in rx {
            match event {
                Event::Started(0) => handle.cancel(),
                Event::Finished(_, Status::Cancelled) => cancelled += 1,
                Event::AllDone => break,
                _ => {}
            }
        }
        // 第一個檔案可能在收到取消前完成，第二個一定還沒開始提交
        assert!(cancelled >= 1);
        assert!(names(dir.path()).len() <= 2 - cancelled);
        for name in names(dir.path()) {
            assert!(!name.starts_with('.'), "不應留下暫存檔：{name}");
        }
        let again = TempDir::new();
        let status = run(request(inputs, again.path(), format, Some("user pw")));
        assert!(status.iter().all(|s| matches!(s, Status::Done { .. })));
    }
}

/// 警告、狀態與輸出檔都不帶出密碼。
#[test]
fn password_never_appears_in_reports_or_outputs() {
    let secret = "zq-secret-9731";
    let dir = TempDir::new();
    let inputs = ["plain-aes-256", "no-copy-aes-256"].map(fixture).to_vec();
    let failed = request(inputs, dir.path(), Format::Markdown, Some(secret));
    assert!(!format!("{failed:?}").contains(secret));
    assert!(!format!("{:?}", run(failed)).contains(secret));

    let input = fixture("restricted-aes-256");
    let status = run(request(
        vec![input],
        dir.path(),
        Format::Markdown,
        Some("user pw"),
    ));
    assert!(!format!("{status:?}").contains("user pw"));
    let text = fs::read_to_string(output(&status[0])).unwrap();
    assert!(!text.contains("user pw"));
}
