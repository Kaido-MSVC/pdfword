//! Markdown 的寫入流程：圖片放在旁邊的「檔名.files」資料夾，兩者以不取代既有項目的方式一起提交。
//!
//! 圖片先寫進暫存資料夾，再寫暫存的 `.md`，最後依序提交資料夾與 `.md`。中途失敗時只刪除這次建立的
//! 檔案，資料夾內有別人放入的檔案時保留資料夾。

use crate::extract::ExtractError;
use crate::output::{self, Committed, Format, Reservations, Target, TempFile};
use crate::stardust::{WriteFailure, commit_error, write_temp};
use stardust_sea_pdf::convert::Prepared;
use stardust_sea_pdf::output::{markdown_pictures, write_markdown};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// 寫出並提交 Markdown 與圖片。沒有圖片時不建立資料夾。
pub(crate) fn save(
    document: &Prepared,
    target: &Target,
    res: &Reservations,
    cancel: &AtomicBool,
) -> Result<Committed, ExtractError> {
    let pictures = markdown_pictures(document);
    let folder = if pictures.is_empty() {
        None
    } else {
        let files = pictures
            .iter()
            .map(|(name, picture)| (name.as_str(), &picture.data[..]));
        Some(PictureFolder::create(&target.path, files, cancel)?)
    };
    let write = |dest: &Path| {
        // 引用的資料夾名稱依實際的檔名，改用序號時重新寫出
        let pictures = output::pictures_dir(dest);
        let pictures = pictures.file_name().unwrap_or_default().to_string_lossy();
        let temp = write_temp(dest, Format::Markdown, cancel, |out| {
            write_markdown(document, out, &pictures, cancel).map(drop)
        })?;
        if cancel.load(Ordering::Relaxed) {
            return Err(ExtractError::Cancelled);
        }
        Ok(temp)
    };
    commit(folder, target, res, output::path_exists, write)
}

/// 提交資料夾與 `write` 寫出的 `.md`。撞名時依同名處理方式略過，或取下一個序號重新寫出。
fn commit(
    mut folder: Option<PictureFolder>,
    target: &Target,
    res: &Reservations,
    exists: impl Fn(&Path) -> bool,
    write: impl Fn(&Path) -> Result<TempFile, ExtractError>,
) -> Result<Committed, ExtractError> {
    let mut dest = target.path.clone();
    // 每次撞名都換新序號；設上限避免異常環境下無限重試
    for _ in 0..1000 {
        let temp = write(&dest)?;
        match place(folder.as_mut(), temp, &dest, &exists) {
            Ok(()) => {
                if let Some(folder) = folder {
                    folder.keep();
                }
                return Ok(Committed::Saved(dest));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if target.skips() {
                    // 先收回自己的資料夾，剩下的就是別人的項目
                    drop(folder);
                    let existing = output::existing(&dest, Format::Markdown, &exists);
                    return Ok(Committed::Skipped(existing.unwrap_or(dest)));
                }
                dest = target.renumber(res, &exists);
            }
            Err(error) => return Err(commit_error(&error, Format::Markdown)),
        }
    }
    Err(ExtractError::Other("找不到可用的輸出檔名".into()))
}

/// 依序提交資料夾與 `.md`。
///
/// 任一名稱已存在時回傳 `AlreadyExists`，既有項目不變。資料夾可能已搬到 `dest` 旁，由呼叫端再搬到
/// 下一個名稱，或丟棄而收回。
fn place(
    folder: Option<&mut PictureFolder>,
    temp: TempFile,
    dest: &Path,
    exists: impl Fn(&Path) -> bool,
) -> io::Result<()> {
    if output::existing(dest, Format::Markdown, exists).is_some() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    if let Some(folder) = folder {
        folder.move_to(&output::pictures_dir(dest))?;
    }
    temp.commit_new(dest)
}

/// 這次建立的圖片資料夾。未提交就被丟棄時，只刪除自己寫入的檔案，清空後才移除資料夾。
#[derive(Debug)]
struct PictureFolder {
    path: PathBuf,
    files: Vec<String>,
    kept: bool,
}

impl PictureFolder {
    /// 在 `output` 旁建立暫存資料夾並寫入圖片。
    fn create<'a>(
        output: &Path,
        pictures: impl Iterator<Item = (&'a str, &'a [u8])>,
        cancel: &AtomicBool,
    ) -> Result<Self, ExtractError> {
        let mut folder = Self::create_empty(output)
            .map_err(|error| ExtractError::Other(format!("無法建立圖片資料夾：{error}")))?;
        for (name, data) in pictures {
            if cancel.load(Ordering::Relaxed) {
                return Err(ExtractError::Cancelled);
            }
            folder.add(name, data).map_err(|error| {
                WriteFailure::from_io(&error, cancel).into_error(Format::Markdown)
            })?;
        }
        Ok(folder)
    }

    fn create_empty(output: &Path) -> io::Result<Self> {
        loop {
            let path = output::temp_path(output, "tmp.files");
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        files: Vec::new(),
                        kept: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn add(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.path.join(name))?;
        // 建立後就記錄，寫到一半失敗也會刪除
        self.files.push(name.to_owned());
        file.write_all(data)
    }

    /// 搬到 `dest`，已存在時失敗。
    ///
    /// 防毒或索引服務短暫開啟剛寫入的圖片時，Windows 會拒絕搬移資料夾，因此稍後重試。
    fn move_to(&mut self, dest: &Path) -> io::Result<()> {
        const TIMEOUT: Duration = Duration::from_secs(2);
        const INTERVAL: Duration = Duration::from_millis(20);
        let start = Instant::now();
        loop {
            match output::move_no_replace(&self.path, dest) {
                Ok(()) => {
                    self.path = dest.to_path_buf();
                    return Ok(());
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
                    ) && start.elapsed() < TIMEOUT =>
                {
                    thread::sleep(INTERVAL);
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for PictureFolder {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        for name in &self.files {
            let _ = fs::remove_file(self.path.join(name));
        }
        // 有別人的檔案時不是空資料夾，刪除會失敗而保留
        let _ = fs::remove_dir(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Conflict;

    const PICTURES: [(&str, &[u8]); 2] = [("image-001.png", b"one"), ("image-002.jpg", b"two")];
    const NOTHING: [&str; 0] = [];

    fn setup(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pdfword-md-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立測試資料夾");
        dir
    }

    fn folder(target: &Target) -> PictureFolder {
        let cancel = AtomicBool::new(false);
        PictureFolder::create(&target.path, PICTURES.into_iter(), &cancel).expect("應可寫入圖片")
    }

    /// 內容為目標檔名的暫存檔。
    fn write(dest: &Path) -> Result<TempFile, ExtractError> {
        let name = dest.file_name().unwrap().to_string_lossy();
        write_temp(dest, Format::Markdown, &AtomicBool::new(false), |out| {
            out.write_all(name.as_bytes()).expect("應可寫入暫存檔");
            Ok(())
        })
    }

    /// 資料夾內所有項目的相對路徑。
    fn tree(dir: &Path) -> Vec<String> {
        let mut all = Vec::new();
        for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() {
                all.extend(
                    tree(&entry.path())
                        .into_iter()
                        .map(|child| format!("{name}/{child}")),
                );
            }
            all.push(name);
        }
        all.sort();
        all
    }

    /// `exists` 看不到既有項目，等於檢查之後、提交之前才被別人建立。
    fn blind(_: &Path) -> bool {
        false
    }

    #[test]
    fn late_collision_moves_both_to_the_next_number() {
        for taken in ["x.md", "x.files"] {
            for conflict in [Conflict::Rename, Conflict::Overwrite] {
                let dir = setup(&format!("late-{taken}-{conflict:?}"));
                let target = Target::exact(&dir.join("x.md"), conflict);
                let folder = folder(&target);
                if taken == "x.md" {
                    fs::write(dir.join(taken), "別人的").unwrap();
                } else {
                    fs::create_dir(dir.join(taken)).unwrap();
                    fs::write(dir.join("x.files/別人的.txt"), "別人的").unwrap();
                }
                let saved = commit(
                    Some(folder),
                    &target,
                    &Reservations::default(),
                    blind,
                    write,
                );
                assert_eq!(
                    saved.unwrap(),
                    Committed::Saved(dir.join("x (1).md")),
                    "{taken} {conflict:?}"
                );
                assert_eq!(
                    fs::read_to_string(dir.join("x (1).md")).unwrap(),
                    "x (1).md",
                    "內容應依新檔名重寫"
                );
                let mut expected = vec![
                    "x (1).files",
                    "x (1).files/image-001.png",
                    "x (1).files/image-002.jpg",
                    "x (1).md",
                    taken,
                ];
                if taken == "x.files" {
                    expected.push("x.files/別人的.txt");
                }
                assert_eq!(tree(&dir), expected);
                fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    #[test]
    fn late_collision_is_skipped_without_leftovers() {
        for taken in ["x.md", "x.files"] {
            let dir = setup(&format!("skip-{taken}"));
            let target = Target::exact(&dir.join("x.md"), Conflict::Skip);
            let folder = folder(&target);
            fs::write(dir.join(taken), "別人的").unwrap();
            let skipped = commit(
                Some(folder),
                &target,
                &Reservations::default(),
                output::path_exists,
                write,
            );
            assert_eq!(skipped.unwrap(), Committed::Skipped(dir.join(taken)));
            assert_eq!(tree(&dir), [taken]);
            assert_eq!(fs::read_to_string(dir.join(taken)).unwrap(), "別人的");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn existing_folder_counts_even_without_pictures() {
        let dir = setup("no-pictures");
        fs::create_dir(dir.join("x.files")).unwrap();
        let target = Target::exact(&dir.join("x.md"), Conflict::Rename);
        let res = Reservations::default();
        let saved = commit(None, &target, &res, output::path_exists, write).unwrap();
        assert_eq!(saved, Committed::Saved(dir.join("x (1).md")));
        assert_eq!(tree(&dir), ["x (1).md", "x.files"]);
        fs::remove_dir_all(dir).unwrap();
    }

    /// 資料夾提交後 `.md` 才失敗：收回資料夾，別人這時放入的檔案保留。
    #[test]
    fn failed_document_takes_the_folder_back() {
        let dir = setup("rollback");
        let target = Target::exact(&dir.join("x.md"), Conflict::Rename);
        let res = Reservations::default();
        // 暫存檔消失，使提交失敗
        let vanish = |dest: &Path| {
            let temp = write(dest)?;
            fs::remove_file(temp.path()).unwrap();
            Ok(temp)
        };
        let failed = commit(Some(folder(&target)), &target, &res, blind, vanish);
        assert!(matches!(failed, Err(ExtractError::Other(_))), "{failed:?}");
        assert_eq!(tree(&dir), NOTHING);

        let folder = folder(&target);
        fs::write(folder.path.join("別人的.txt"), "別人的").unwrap();
        let failed = commit(Some(folder), &target, &res, blind, vanish);
        assert!(matches!(failed, Err(ExtractError::Other(_))), "{failed:?}");
        assert_eq!(tree(&dir), ["x.files", "x.files/別人的.txt"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelled_failed_or_panicking_write_leaves_nothing() {
        let dir = setup("cancel");
        let target = Target::exact(&dir.join("x.md"), Conflict::Rename);
        let cancel = AtomicBool::new(false);
        // 第二張圖片之前取消
        let pictures = PICTURES.into_iter().inspect(|(name, _)| {
            cancel.store(*name == "image-002.jpg", Ordering::Relaxed);
        });
        let cancelled = PictureFolder::create(&target.path, pictures, &cancel);
        assert!(
            matches!(cancelled, Err(ExtractError::Cancelled)),
            "{cancelled:?}"
        );
        assert_eq!(tree(&dir), NOTHING);

        // 同名的圖片無法建立
        let twice = [PICTURES[0], PICTURES[0]].into_iter();
        let failed = PictureFolder::create(&target.path, twice, &AtomicBool::new(false));
        assert!(matches!(failed, Err(ExtractError::Other(_))), "{failed:?}");
        assert_eq!(tree(&dir), NOTHING);

        let folder = folder(&target);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let res = Reservations::default();
            commit(Some(folder), &target, &res, blind, |_| panic!("寫出中斷"))
        }));
        assert!(panicked.is_err());
        assert_eq!(tree(&dir), NOTHING);
        fs::remove_dir(dir).unwrap();
    }
}
