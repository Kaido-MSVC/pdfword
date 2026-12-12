fn main() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = exe.parent().ok_or("無法定位執行檔資料夾")?;
    pdfword::cli::run(std::env::args_os().skip(1), folder)
}
