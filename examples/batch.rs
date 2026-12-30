//! 量測批次轉換：`batch <docx|odt|md|txt> <同時數量> <取消毫秒|-> <輸出資料夾> <PDF…>`。
//!
//! 只印出結果種類與時間，不印檔名與內文。

use pdfword::job::{self, Conflict, Event, Request, Status};
use pdfword::output::Format;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let mut next = || args.next().ok_or("參數不足");
    let format = match next()?.to_str() {
        Some("docx") => Format::Docx,
        Some("odt") => Format::Odt,
        Some("md") => Format::Markdown,
        Some("txt") => Format::Txt,
        _ => return Err("格式須為 docx、odt、md 或 txt".into()),
    };
    let threads: usize = next()?.to_str().ok_or("同時數量無效")?.parse()?;
    let cancel = next()?;
    let cancel = match cancel.to_str() {
        Some("-") => None,
        Some(value) => Some(Duration::from_millis(value.parse()?)),
        None => return Err("取消時間無效".into()),
    };
    let out = PathBuf::from(next()?);
    let inputs: Vec<PathBuf> = args.map(PathBuf::from).collect();

    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let handle = job::start(
        Request {
            inputs,
            out_dir: Some(out),
            conflict: Conflict::Rename,
            threads,
            format,
            password: None,
            reserved: Vec::new(),
        },
        move |event| {
            let _ = tx.send(event);
        },
    );
    let requested = cancel.map(|delay| {
        std::thread::sleep(delay);
        handle.cancel();
        Instant::now()
    });
    let (mut done, mut cancelled, mut other) = (0, 0, 0);
    for event in rx {
        match event {
            Event::Finished(_, Status::Done { .. }) => done += 1,
            Event::Finished(_, Status::Cancelled) => cancelled += 1,
            Event::Finished(..) => other += 1,
            Event::AllDone => break,
            Event::Started(_) | Event::Progress(..) => {}
        }
    }
    println!(
        "完成={done} 取消={cancelled} 其他={other} 總時間={:?} 取消延遲={:?}",
        start.elapsed(),
        requested.map(|time| time.elapsed()),
    );
    Ok(())
}
