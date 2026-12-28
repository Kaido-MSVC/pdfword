//! 命令列的參數與轉換流程。

use crate::convert;
use crate::extract::ExtractError;
use crate::output::{self, Conflict, Format, Reservations, Target};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const MARKDOWN_EXISTS: &str =
    "輸出檔或同名的 .files 圖片資料夾已存在。Markdown 不覆寫既有檔案，請改用其他檔名";

/// 執行 PDF 轉換，由輸出的副檔名選擇格式。
///
/// `--version` 只顯示版本。`--stardust` 沒有作用，只為相容既有的指令碼而保留。舊引擎的選項會回報錯誤，不改用其他方式轉換。
///
/// # Errors
/// 參數、轉換或同名處理失敗時回傳錯誤。
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let mut paths = Vec::new();
    let mut conflict = Conflict::Skip;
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
            Some("--overwrite") => conflict = Conflict::Overwrite,
            Some(value) if value.starts_with("--") => return Err(format!("未知選項 {value}")),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [input, output] = paths.as_slice() else {
        return Err(
            "用法：pdfword-cli <輸入.pdf> <輸出.docx|輸出.odt|輸出.md> [--overwrite]".into(),
        );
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
    let start = std::time::Instant::now();
    let (outcome, committed) = convert::convert_file(
        input,
        &Target::exact(output, conflict),
        &Reservations::default(),
        &AtomicBool::new(false),
        &|_| {},
    )
    .map_err(|error| match error {
        ExtractError::Protected(protection) => format!("轉換失敗：{}", protection.message(format)),
        other => format!("轉換失敗：{other}"),
    })?;
    if matches!(committed, crate::output::Committed::Skipped(_)) {
        return Err(match format {
            Format::Docx | Format::Odt => "輸出檔已存在".into(),
            Format::Markdown => MARKDOWN_EXISTS.into(),
        });
    }
    for message in &outcome.diagnostics {
        eprintln!("{message}");
    }
    if format == Format::Odt {
        eprintln!("ODT 的字型、換行及分頁可能隨文書軟體而變動。");
    }
    println!(
        "完成：{} 頁，{:?}，無文字層={}，整頁圖片={}，警告={}，已修復={}，內容不完整={}，幾乎沒有內容={}",
        outcome.pages,
        start.elapsed(),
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
        let message = convert("輸出.txt", &[]).expect_err("不支援的副檔名");
        assert!(message.contains(".md"), "{message}");
        fs::remove_dir_all(dir).unwrap();
    }
}
