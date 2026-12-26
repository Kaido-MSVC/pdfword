fn main() -> Result<(), String> {
    pdfword::cli::run(std::env::args_os().skip(1))
}
