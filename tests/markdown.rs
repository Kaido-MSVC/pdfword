//! Markdown 輸出的批次流程、圖片引用與同名處理。

use pdfword::job::{self, Conflict, Event, Request, Status};
use pdfword::output::{Format, pictures_dir};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn setup(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pdfword-markdown-{test}-{}", std::process::id()));
    fs::create_dir(&dir).expect("無法建立測試專用資料夾");
    dir
}

/// 批次轉換，回傳完成或略過的輸出路徑。
fn run(inputs: &[PathBuf], out: &Path, conflict: Conflict) -> Vec<Result<PathBuf, PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let _job = job::start(
        Request {
            inputs: inputs.to_vec(),
            out_dir: Some(out.to_path_buf()),
            conflict,
            threads: 4,
            format: Format::Markdown,
            password: None,
            reserved: Vec::new(),
        },
        move |event| {
            let _ = tx.send(event);
        },
    );
    let mut results = vec![None; inputs.len()];
    for event in rx {
        match event {
            Event::Finished(index, Status::Done { output, .. }) => {
                results[index] = Some(Ok(output));
            }
            Event::Finished(index, Status::Skipped { output }) => {
                results[index] = Some(Err(output));
            }
            Event::Finished(_, other) => panic!("應完成或略過：{other:?}"),
            Event::AllDone => break,
            Event::Started(_) | Event::Progress(..) => {}
        }
    }
    results
        .into_iter()
        .map(|result| result.expect("每個檔案都應回報結果"))
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 還原連結中的 `%XX`。
fn decode(link: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = link.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' {
            let hex = std::str::from_utf8(&tail[..2]).unwrap();
            bytes.push(u8::from_str_radix(hex, 16).unwrap());
            rest = &tail[2..];
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// 內文引用的圖片，須與同名資料夾的內容完全相同。
fn assert_links_match(markdown: &Path) {
    let text = fs::read_to_string(markdown).unwrap();
    let mut linked: Vec<_> = text
        .split("](")
        .skip(1)
        .map(|part| decode(part.split(')').next().unwrap()))
        .filter(|link| link.contains(".files/"))
        .collect();
    linked.sort();
    linked.dedup();
    assert!(!linked.is_empty(), "應引用圖片：{text}");
    let folder = pictures_dir(markdown);
    let folder_name = folder.file_name().unwrap().to_string_lossy();
    let stored: Vec<_> = names(&folder)
        .iter()
        .map(|name| format!("{folder_name}/{name}"))
        .collect();
    assert_eq!(linked, stored);
}

#[test]
fn special_names_and_same_named_sources_link_their_own_pictures() {
    let dir = setup("names");
    let out = dir.join("輸出 (新)");
    fs::create_dir(&out).unwrap();
    let inputs = ["甲", "乙"].map(|folder| {
        let folder = dir.join(folder);
        fs::create_dir(&folder).unwrap();
        let path = folder.join("報告 (草稿) 100%.v1.pdf");
        fs::copy(fixture("image.pdf"), &path).unwrap();
        path
    });
    let results = run(&inputs, &out, Conflict::Rename);
    let expected = ["報告 (草稿) 100%.v1", "報告 (草稿) 100%.v1 (1)"];
    for (result, stem) in results.iter().zip(expected) {
        let output = result.as_ref().expect("應完成");
        assert_eq!(*output, out.join(format!("{stem}.md")));
        assert_links_match(output);
    }
    assert_eq!(names(&out).len(), 4, "{:?}", names(&out));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conflict_modes_never_change_existing_items() {
    // 既有的項目：只有文件、只有資料夾
    for taken in ["image.md", "image.files"] {
        let out = setup(&format!("conflict-{taken}"));
        let existing = out.join(taken);
        let kept = if taken == "image.md" {
            existing.clone()
        } else {
            fs::create_dir(&existing).unwrap();
            existing.join("image-001.png")
        };
        fs::write(&kept, "原有").unwrap();
        let input = [fixture("image.pdf")];

        assert_eq!(run(&input, &out, Conflict::Skip), [Err(existing)]);
        assert_eq!(names(&out), [taken]);
        for (conflict, name) in [
            (Conflict::Rename, "image (1).md"),
            (Conflict::Overwrite, "image (2).md"),
        ] {
            assert_eq!(run(&input, &out, conflict), [Ok(out.join(name))]);
            assert_links_match(&out.join(name));
        }
        assert_eq!(
            names(&out),
            [
                "image (1).files",
                "image (1).md",
                "image (2).files",
                "image (2).md",
                taken
            ]
        );
        assert_eq!(fs::read_to_string(&kept).unwrap(), "原有");
        fs::remove_dir_all(out).unwrap();
    }
}

#[test]
fn document_without_pictures_has_no_folder() {
    let out = setup("no-pictures");
    let results = run(&[fixture("text.pdf")], &out, Conflict::Rename);
    assert_eq!(results, [Ok(out.join("text.md"))]);
    assert_eq!(names(&out), ["text.md"]);
    let text = fs::read(out.join("text.md")).unwrap();
    assert!(!text.starts_with(b"\xEF\xBB\xBF") && !text.contains(&b'\r'));
    fs::remove_dir_all(out).unwrap();
}
