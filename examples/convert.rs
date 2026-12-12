//! 本機開發探查入口，使用相同正式命令列核心。
fn main() -> Result<(), String> {
    let dll = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium");
    pdfword::cli::run(std::env::args_os().skip(1), &dll)
}
