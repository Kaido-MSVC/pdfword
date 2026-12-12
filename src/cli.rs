//! 正式與開發命令列共用的格式選擇。

use crate::convert::{self, ConversionMode};
use crate::output::{Conflict, Format, Reservations, Target};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// 執行 PDF 轉換。副檔名選擇格式，`--analyzer` 選用通過門檻的 DOCX 結構重建。
///
/// # Errors
/// 參數、PDFium 初始化、轉換或同名處理失敗時回傳錯誤。
pub fn run(args: impl IntoIterator<Item = OsString>, dll_dir: &Path) -> Result<(), String> {
    let mut paths = Vec::new();
    let mut mode = ConversionMode::Compatibility;
    let mut conflict = Conflict::Skip;
    for arg in args {
        match arg.to_str() {
            Some("--analyzer") => mode = ConversionMode::Analyzer,
            Some("--overwrite") => conflict = Conflict::Overwrite,
            Some(value) if value.starts_with("--") => return Err(format!("未知選項 {value}")),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [input, output] = paths.as_slice() else {
        return Err(
            "用法：pdfword-cli <輸入.pdf> <輸出.docx|輸出.odt> [--analyzer] [--overwrite]".into(),
        );
    };
    if Format::from_path(output).is_none() {
        return Err("輸出副檔名須為 .docx 或 .odt".into());
    }
    if conflict == Conflict::Skip && output.symlink_metadata().is_ok() {
        return Err("輸出檔已存在，需明確允許覆寫".into());
    }
    crate::extract::init(dll_dir)?;
    let start = std::time::Instant::now();
    let (outcome, committed) = convert::convert_file_with_mode(
        input,
        &Target::exact(output, conflict),
        &Reservations::default(),
        &AtomicBool::new(false),
        &|_| {},
        mode,
    )
    .map_err(|e| format!("轉換失敗：{e}"))?;
    if matches!(committed, crate::output::Committed::Skipped(_)) {
        return Err("輸出檔已存在".into());
    }
    for message in &outcome.diagnostics {
        eprintln!("{message}");
    }
    if Format::from_path(output) == Some(Format::Odt) {
        eprintln!("ODT 的字型、換行及分頁可能隨文書軟體而變動。");
    }
    println!(
        "完成：{} 頁，{:?}，無文字層={}，結構頁={}，相容降級頁={}，局部結構頁={}",
        outcome.pages,
        start.elapsed(),
        outcome.no_text,
        outcome.native_pages,
        outcome.fallback_pages,
        outcome.partial_pages,
    );
    Ok(())
}
