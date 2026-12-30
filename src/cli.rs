//! 命令列的參數與轉換流程。

use crate::convert;
use crate::extract::{ExtractError, Protection};
use crate::output::{self, Conflict, Format, Reservations, Target};
use stardust_sea_pdf::Password;
use std::ffi::OsString;
use std::io::{self, BufRead};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const MARKDOWN_EXISTS: &str =
    "輸出檔或同名的 .files 圖片資料夾已存在。Markdown 不覆寫既有檔案，請改用其他檔名";

const PASSWORD_HINT: &str = "加上 --password-stdin 可由標準輸入提供密碼";

/// 讀取一行作為密碼，只去掉結尾的換行。
fn read_password(input: impl BufRead) -> Result<Password, String> {
    let too_long = || format!("密碼太長，上限為 {} 位元組", Password::MAX_BYTES);
    // 多讀換行與一個位元組，才能分辨剛好到達上限的密碼
    let limit = u64::try_from(Password::MAX_BYTES + 3).unwrap_or(u64::MAX);
    let mut line = Vec::new();
    input
        .take(limit)
        .read_until(b'\n', &mut line)
        .map_err(|error| format!("無法讀取標準輸入：{}", error.kind()))?;
    let text = line.strip_suffix(b"\n").unwrap_or(&line);
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    if text.is_empty() {
        return Err("標準輸入沒有密碼".into());
    }
    // 截斷可能落在字元中間，先檢查長度
    if text.len() > Password::MAX_BYTES {
        return Err(too_long());
    }
    // 解碼錯誤不帶出內容
    let text = std::str::from_utf8(text).map_err(|_| "標準輸入的密碼不是 UTF-8")?;
    Password::new(text).map_err(|_| too_long())
}

/// 執行 PDF 轉換，由輸出的副檔名選擇格式。
///
/// `--password-stdin` 由標準輸入讀取一行密碼。`--version` 只顯示版本。`--stardust` 沒有作用，只為相容既有的指令碼而保留。舊引擎的選項會回報錯誤，不改用其他方式轉換。
///
/// # Errors
/// 參數、轉換或同名處理失敗時回傳錯誤。
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    run_with(args, io::stdin().lock())
}

fn run_with(args: impl IntoIterator<Item = OsString>, stdin: impl BufRead) -> Result<(), String> {
    let mut paths = Vec::new();
    let mut conflict = Conflict::Skip;
    let mut wants_password = false;
    for arg in args {
        match arg.to_str() {
            Some(value @ ("--compatibility" | "--analyzer")) => {
                return Err(format!(
                    "舊引擎已移除，不再支援 {value}。省略這個選項即可轉換"
                ));
            }
            Some("--version") => {
                println!("pdfword-cli {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--stardust") => {}
            Some("--password-stdin") => wants_password = true,
            Some("--overwrite") => conflict = Conflict::Overwrite,
            Some(value) if value.starts_with("--") => return Err(format!("未知選項 {value}")),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [input, output] = paths.as_slice() else {
        return Err("用法：pdfword-cli <輸入.pdf> <輸出.docx|輸出.odt|輸出.md|輸出.txt> [--overwrite] [--password-stdin]".into());
    };
    let Some(format) = Format::from_path(output) else {
        return Err(convert::UNSUPPORTED_OUTPUT.into());
    };
    if format == Format::Markdown {
        // 不覆寫，也不改用序號
        conflict = Conflict::Skip;
        if output::existing(output, format, output::path_exists).is_some() {
            return Err(MARKDOWN_EXISTS.into());
        }
    } else if conflict == Conflict::Skip && output.symlink_metadata().is_ok() {
        return Err("輸出檔已存在，需明確允許覆寫".into());
    }
    let password = wants_password.then(|| read_password(stdin)).transpose()?;
    let start = std::time::Instant::now();
    let (outcome, committed) = convert::convert_file(
        input,
        &Target::exact(output, conflict),
        password.as_ref(),
        &Reservations::default(),
        &AtomicBool::new(false),
        &|_| {},
    )
    .map_err(|error| match error {
        ExtractError::Protected(protection) => {
            let message = format!("轉換失敗：{}", protection.message(format));
            match protection {
                Protection::PasswordRequired | Protection::CopyingProhibited => {
                    format!("{message}。{PASSWORD_HINT}")
                }
                _ => message,
            }
        }
        ExtractError::NoText { reason, warnings } => {
            for message in warnings {
                eprintln!("{message}");
            }
            format!("轉換失敗：{reason}")
        }
        other => format!("轉換失敗：{other}"),
    })?;
    if matches!(committed, crate::output::Committed::Skipped(_)) {
        return Err(match format {
            Format::Docx | Format::Odt | Format::Txt => "輸出檔已存在".into(),
            Format::Markdown => MARKDOWN_EXISTS.into(),
        });
    }
    for message in &outcome.diagnostics {
        eprintln!("{message}");
    }
    if format == Format::Odt {
        eprintln!("ODT 的字型、換行及分頁可能隨文書軟體而變動。");
    }
    if format == Format::Txt && outcome.no_text {
        eprintln!("{}", crate::output::SPARSE_TXT);
    }
    println!(
        "完成：{} 頁，{:?}，{}={}，整頁圖片={}，警告={}，已修復={}，內容不完整={}，幾乎沒有內容={}",
        outcome.pages,
        start.elapsed(),
        if format == Format::Txt {
            "文字很少"
        } else {
            "無文字層"
        },
        outcome.no_text,
        outcome.picture_pages,
        outcome.diagnostics.len(),
        outcome.review.rebuilt,
        outcome.review.incomplete,
        outcome.review.nearly_empty,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn removed_options_fail_and_the_kept_one_converts() {
        let dir = std::env::temp_dir().join(format!("pdfword-cli-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立命令列測試資料夾");
        let output = dir.join("輸出.docx");
        let convert = |option: &str| {
            run([
                OsString::from("tests/fixtures/text.pdf"),
                output.clone().into(),
                option.into(),
            ])
        };
        for option in ["--compatibility", "--analyzer"] {
            let message = convert(option).expect_err("舊引擎的選項應回報錯誤");
            assert!(message.starts_with("舊引擎已移除"), "{message}");
            assert!(message.contains(option), "{message}");
            assert!(!output.exists(), "不應改用其他方式轉換");
        }
        assert_eq!(convert("--unknown"), Err("未知選項 --unknown".to_owned()));
        assert_eq!(convert("--stardust"), Ok(()));
        assert!(output.exists());
        assert!(convert("--stardust").is_err(), "未允許覆寫");
        assert_eq!(convert("--overwrite"), Ok(()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn password_is_one_line_and_keeps_its_spaces() {
        // 除錯輸出不含密碼，以實際開啟檔案確認內容
        let dir = std::env::temp_dir().join(format!("pdfword-cli-pw-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立命令列測試資料夾");
        let convert = |name: &str, stdin: &str| {
            let output = dir.join("輸出.docx");
            let args = [
                OsString::from(format!("tests/fixtures/password/{name}.pdf")),
                output.clone().into(),
                "--password-stdin".into(),
            ];
            let result = run_with(args, stdin.as_bytes());
            assert_eq!(output.exists(), result.is_ok());
            let _ = fs::remove_file(output);
            result
        };
        for stdin in ["  前後空白  ", "  前後空白  \n", "  前後空白  \r\n第二行"] {
            assert_eq!(convert("spaces-aes-256", stdin), Ok(()));
        }
        for (name, stdin, expected) in [
            ("spaces-aes-256", "前後空白\n", "轉換失敗：密碼不正確"),
            (
                "no-copy-aes-256",
                "nope\n",
                "轉換失敗：密碼不正確，或檔案禁止複製",
            ),
            ("plain-aes-256", "", "標準輸入沒有密碼"),
            ("plain-aes-256", "\r\nuser pw\n", "標準輸入沒有密碼"),
        ] {
            assert_eq!(convert(name, stdin), Err(expected.to_owned()));
        }
        let limit = "a".repeat(Password::MAX_BYTES);
        assert!(read_password(format!("{limit}\r\n").as_bytes()).is_ok());
        for long in [format!("{limit}a"), "長".repeat(2000)] {
            let message = read_password(long.as_bytes()).expect_err("超過上限");
            assert!(message.starts_with("密碼太長"), "{message}");
        }
        let message = read_password(&b"\xffsecret\n"[..]).expect_err("不是 UTF-8");
        assert!(!message.contains("secret"), "{message}");

        let args = [
            "tests/fixtures/password/plain-aes-256.pdf".into(),
            dir.join("無.docx").into(),
        ];
        let message = run_with(args, &b""[..]).expect_err("沒有輸入密碼");
        assert!(message.contains("--password-stdin"), "{message}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("pdfword-cli-md-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立命令列測試資料夾");
        let convert = |name: &str, options: &[&str]| {
            let mut args = vec!["tests/fixtures/image.pdf".into(), dir.join(name).into()];
            args.extend(options.iter().map(OsString::from));
            run(args)
        };
        assert_eq!(convert("輸出.md", &["--overwrite"]), Ok(()));
        let before = fs::read(dir.join("輸出.md")).unwrap();
        // 只有圖片資料夾
        fs::create_dir(dir.join("資料夾.files")).unwrap();
        for name in ["輸出.md", "資料夾.md"] {
            for options in [&[][..], &["--overwrite"]] {
                let message = convert(name, options).expect_err("既有項目不可覆寫");
                assert!(message.contains("Markdown 不覆寫"), "{message}");
            }
        }
        assert_eq!(fs::read(dir.join("輸出.md")).unwrap(), before);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3, "不應改用其他名稱");
        let message = convert("輸出.rtf", &[]).expect_err("不支援的副檔名");
        assert!(message.contains(".txt"), "{message}");
        fs::remove_dir_all(dir).unwrap();
    }
}
