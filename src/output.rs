//! 輸出檔命名與提交：決定輸出路徑、記錄同批次已分配的名稱，並以不覆寫的方式落檔。
//!
//! 規則：
//! - 序號名稱「檔名 (n).docx」在所有模式下都會避開磁碟上已存在的檔案與同批次已分配的名稱。
//! - 只有「覆寫」模式、且目標是原始檔名時，才允許取代既有檔案。
//! - 其他情況一律以不取代既有檔的方式提交；提交時才發現撞名，略過模式就略過，其餘取下一個序號重試。
//! - 清單中其他檔案先前寫出的輸出視同同批次已分配的名稱，重試時不會覆寫或略過。
//! - Markdown 的圖片放在旁邊的「檔名.files」資料夾，兩者任一存在就視為同名。Markdown 不覆寫，「覆寫」模式也改用序號。

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// 輸出檔已存在時的處理方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// 自動加序號「檔名 (1).docx」
    Rename,
    Overwrite,
    Skip,
}

/// 輸出 TXT 但文字很少時的提示。
pub const SPARSE_TXT: &str = "文字很少，可能有部分頁面是掃描圖片，請核對";

/// 輸出格式。轉換時依實際副檔名選擇。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    #[default]
    Docx,
    Odt,
    Markdown,
    Txt,
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Docx => "DOCX",
            Self::Odt => "ODT",
            Self::Markdown => "Markdown",
            Self::Txt => "TXT",
        })
    }
}

impl Format {
    /// 支援的檔案副檔名。
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("docx") {
            Some(Self::Docx)
        } else if extension.eq_ignore_ascii_case("odt") {
            Some(Self::Odt)
        } else if extension.eq_ignore_ascii_case("md") {
            Some(Self::Markdown)
        } else if extension.eq_ignore_ascii_case("txt") {
            Some(Self::Txt)
        } else {
            None
        }
    }

    /// 用於批次命名的副檔名。
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Odt => "odt",
            Self::Markdown => "md",
            Self::Txt => "txt",
        }
    }

    /// 是否可以取代既有檔案。Markdown 另有圖片資料夾，取代時可能遺失使用者放入的檔案。
    const fn can_overwrite(self) -> bool {
        !matches!(self, Self::Markdown)
    }
}

/// Markdown 檔的圖片資料夾。
pub fn pictures_dir(markdown: &Path) -> PathBuf {
    markdown.with_extension("files")
}

/// 輸出到 `path` 時占用的名稱，Markdown 包含圖片資料夾。
fn names(path: &Path, format: Format) -> impl Iterator<Item = PathBuf> {
    let pictures = (format == Format::Markdown).then(|| pictures_dir(path));
    std::iter::once(path.to_path_buf()).chain(pictures)
}

/// 輸出到 `path` 時會撞名的既有項目。
pub fn existing(path: &Path, format: Format, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    names(path, format).find(|name| exists(name))
}

/// 規劃好的輸出目標
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    dir: PathBuf,
    stem: String,
    conflict: Conflict,
    format: Format,
    /// 允許取代既有檔案（僅覆寫模式且為原始檔名）
    replace: bool,
}

impl Target {
    /// 直接指定輸出路徑（命令列工具用）
    pub fn exact(path: &Path, conflict: Conflict) -> Target {
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "output".into());
        let format = Format::from_path(path).unwrap_or_default();
        Target {
            path: path.to_path_buf(),
            dir,
            stem,
            conflict,
            format,
            replace: conflict == Conflict::Overwrite && format.can_overwrite(),
        }
    }

    /// 提交時撞名是否略過，不改用序號。
    pub(crate) fn skips(&self) -> bool {
        self.conflict == Conflict::Skip
    }

    /// 撞名後改用的下一個序號名稱。
    pub(crate) fn renumber(&self, res: &Reservations, exists: impl Fn(&Path) -> bool) -> PathBuf {
        res.next_numbered(&self.dir, &self.stem, self.format, &exists)
    }
}

/// 同一批次已分配的輸出路徑（不分大小寫）；可跨執行緒共用
#[derive(Default)]
pub struct Reservations {
    set: Mutex<HashSet<String>>,
}

fn key(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    abs.to_string_lossy().to_lowercase().replace('/', "\\")
}

impl Reservations {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.set.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 登記其他來源已寫出的輸出，讓後續的批次視同同批次的名稱。Markdown 包含圖片資料夾。
    pub(crate) fn reserve(&self, output: &Path) {
        let format = Format::from_path(output).unwrap_or_default();
        self.lock()
            .extend(names(output, format).map(|name| key(&name)));
    }

    fn contains(&self, path: &Path) -> bool {
        self.lock().contains(&key(path))
    }

    /// 取得第一個未被預留且不存在的序號名稱並預留
    fn next_numbered(
        &self,
        dir: &Path,
        stem: &str,
        format: Format,
        exists: &dyn Fn(&Path) -> bool,
    ) -> PathBuf {
        let mut set = self.lock();
        let mut n = 1u32;
        loop {
            let c = dir.join(format!("{stem} ({n}).{}", format.extension()));
            if names(&c, format).all(|name| !set.contains(&key(&name)) && !exists(&name)) {
                set.extend(names(&c, format).map(|name| key(&name)));
                return c;
            }
            n += 1;
        }
    }
}

/// 依輸入檔與設定決定每個輸出目標；`Err(既有檔)` 表示略過。
/// 同一批次內不同來源若對到同一檔名，後者改用序號，避免互相覆寫。
pub fn plan_outputs(
    inputs: &[PathBuf],
    out_dir: Option<&Path>,
    conflict: Conflict,
    res: &Reservations,
    exists: impl Fn(&Path) -> bool,
) -> Vec<Result<Target, PathBuf>> {
    plan_outputs_for(inputs, out_dir, conflict, Format::Docx, res, exists)
}

/// 依指定格式規劃批次輸出及序號。
pub fn plan_outputs_for(
    inputs: &[PathBuf],
    out_dir: Option<&Path>,
    conflict: Conflict,
    format: Format,
    res: &Reservations,
    exists: impl Fn(&Path) -> bool,
) -> Vec<Result<Target, PathBuf>> {
    inputs
        .iter()
        .map(|input| {
            let dir = out_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(|| input.parent().unwrap_or(Path::new(".")).to_path_buf());
            let stem = input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "output".into());
            let base = dir.join(format!("{stem}.{}", format.extension()));
            let found = existing(&base, format, &exists);
            // 已預留的名稱屬於清單中的其他來源，改用序號而不是略過
            if let (Conflict::Skip, Some(found)) = (conflict, &found)
                && !res.contains(found)
            {
                return Err(found.clone());
            }
            let overwrite = conflict == Conflict::Overwrite && format.can_overwrite();
            let base_free = {
                let mut set = res.lock();
                let free = (overwrite || found.is_none())
                    && names(&base, format).all(|name| !set.contains(&key(&name)));
                if free {
                    set.extend(names(&base, format).map(|name| key(&name)));
                }
                free
            };
            let (path, replace) = if base_free {
                (base, overwrite)
            } else {
                (res.next_numbered(&dir, &stem, format, &exists), false)
            };
            Ok(Target {
                path,
                dir,
                stem,
                conflict,
                format,
                replace,
            })
        })
        .collect()
}

/// 提交結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Committed {
    Saved(PathBuf),
    /// 略過模式下提交時才發現同名檔已存在
    Skipped(PathBuf),
}

/// 同資料夾的暫存檔；未提交就被丟棄時自動刪除，避免留下殘檔
pub struct TempFile {
    path: Option<PathBuf>,
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `output` 同一資料夾的暫存名稱，每次呼叫都不同。
pub(crate) fn temp_path(output: &Path, suffix: &str) -> PathBuf {
    let name = output.file_name().unwrap_or_default().to_string_lossy();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    output.with_file_name(format!(".{name}.{}-{seq}.{suffix}", std::process::id()))
}

impl TempFile {
    /// 在 `output` 同一資料夾建立新的暫存檔（不會覆用既有檔名）
    pub fn create_near(output: &Path) -> io::Result<(TempFile, fs::File)> {
        Self::create_with_suffix(output, "tmp.docx")
    }

    pub(crate) fn create_with_suffix(output: &Path, suffix: &str) -> io::Result<(Self, fs::File)> {
        loop {
            let path = temp_path(output, suffix);
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(f) => return Ok((TempFile { path: Some(path) }, f)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    pub fn path(&self) -> &Path {
        self.path.as_deref().expect("暫存檔已提交")
    }

    pub(crate) fn replace(self, dest: &Path) -> io::Result<()> {
        fs::rename(self.path(), dest)?;
        self.disarm();
        Ok(())
    }

    /// 搬到 `dest`，已存在時失敗並刪除暫存檔。
    pub(crate) fn commit_new(self, dest: &Path) -> io::Result<()> {
        move_no_replace(self.path(), dest)?;
        self.disarm();
        Ok(())
    }

    fn disarm(mut self) {
        self.path = None;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

/// 把 `from` 搬到 `to`；`to` 已存在時失敗（ErrorKind::AlreadyExists），不會取代既有檔案。
/// 同一磁碟區內為原子操作。
#[cfg(windows)]
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| {
        let mut units: Vec<u16> = p.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "檔案路徑含有 NUL 字元",
            ));
        }
        units.push(0);
        Ok(units)
    };
    let (f, t) = (wide(from)?, wide(to)?);
    // 不帶 MOVEFILE_REPLACE_EXISTING：目標存在時回傳 ERROR_ALREADY_EXISTS／ERROR_FILE_EXISTS
    // SAFETY: 兩個指標各自指向有效的 Vec<u16>，以單一 NUL 結尾。
    // Vec 在同步呼叫返回前皆存活且不會被更動，Win32 只讀取路徑且不保留指標。
    let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// 非 Windows：hard link 在目標存在時會失敗，成功後再刪除來源
#[cfg(not(windows))]
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    let _ = fs::remove_file(from);
    Ok(())
}

/// 提交 DOCX、ODT 或 TXT 的暫存檔到目標。`exists` 用來挑選重試用的序號名稱。
pub fn commit(
    tmp: TempFile,
    target: &Target,
    res: &Reservations,
    exists: impl Fn(&Path) -> bool,
) -> io::Result<Committed> {
    if target.replace {
        // 使用者明確選擇覆寫
        tmp.replace(&target.path)?;
        return Ok(Committed::Saved(target.path.clone()));
    }
    let mut dest = target.path.clone();
    // 每次撞名都換新序號；設上限避免異常環境下無限重試
    for _ in 0..1000 {
        match move_no_replace(tmp.path(), &dest) {
            Ok(()) => {
                tmp.disarm();
                return Ok(Committed::Saved(dest));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if target.skips() {
                    // tmp 在此被丟棄並刪除
                    return Ok(Committed::Skipped(dest));
                }
                dest = target.renumber(res, &exists);
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("找不到可用的輸出檔名"))
}

/// 以 symlink_metadata 判斷，失效的捷徑／連結也算已存在
pub fn path_exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[cfg(windows)]
    #[test]
    fn move_rejects_path_with_embedded_nul() {
        let source = p("來源.docx");
        let destination = p("輸出\0.docx");
        let err = move_no_replace(&source, &destination).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    fn paths(v: &[Result<Target, PathBuf>]) -> Vec<Result<PathBuf, PathBuf>> {
        v.iter()
            .map(|r| r.as_ref().map(|t| t.path.clone()).map_err(Clone::clone))
            .collect()
    }

    fn plan(
        ins: &[PathBuf],
        dir: &str,
        c: Conflict,
        exists: impl Fn(&Path) -> bool,
    ) -> Vec<Result<PathBuf, PathBuf>> {
        paths(&plan_outputs(
            ins,
            Some(Path::new(dir)),
            c,
            &Reservations::default(),
            exists,
        ))
    }

    #[test]
    fn same_folder_by_default() {
        let out = plan_outputs(
            &[p("C:/a/報告.pdf")],
            None,
            Conflict::Rename,
            &Reservations::default(),
            |_| false,
        );
        assert_eq!(out[0].as_ref().unwrap().path, p("C:/a/報告.docx"));
    }

    #[test]
    fn rename_when_exists_and_within_batch() {
        // 模擬 Windows 不分大小寫的檔案系統：D:/out/x.docx 已存在
        let exists =
            |q: &Path| q.to_string_lossy().to_lowercase().replace('\\', "/") == "d:/out/x.docx";
        let out = plan(
            &[p("C:/a/x.pdf"), p("C:/b/X.pdf")],
            "D:/out",
            Conflict::Rename,
            exists,
        );
        assert_eq!(
            out,
            vec![Ok(p("D:/out/x (1).docx")), Ok(p("D:/out/X (2).docx"))]
        );
    }

    #[test]
    fn overwrite_and_skip_when_base_exists() {
        let exists = |q: &Path| q.ends_with("x.docx");
        let ins = [p("C:/a/x.pdf"), p("C:/b/x.pdf")];
        // 覆寫只取代原始檔名；同批次第二個改用序號
        assert_eq!(
            plan(&ins, "D:/o", Conflict::Overwrite, exists),
            vec![Ok(p("D:/o/x.docx")), Ok(p("D:/o/x (1).docx"))]
        );
        assert_eq!(
            plan(&ins, "D:/o", Conflict::Skip, exists),
            vec![Err(p("D:/o/x.docx")), Err(p("D:/o/x.docx"))]
        );
    }

    /// 情境一：同批兩個同名 PDF，磁碟上都沒有輸出檔
    #[test]
    fn batch_duplicates_all_modes() {
        let ins = [p("C:/a/x.pdf"), p("C:/b/x.pdf")];
        for c in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            assert_eq!(
                plan(&ins, "D:/o", c, |_| false),
                vec![Ok(p("D:/o/x.docx")), Ok(p("D:/o/x (1).docx"))],
                "{c:?}"
            );
        }
    }

    /// 情境二：x (1).docx 已存在；同批第二個 x.pdf 不可選中它（審查報告 P1）
    #[test]
    fn existing_numbered_name_avoided_all_modes() {
        let ins = [p("C:/a/x.pdf"), p("C:/b/x.pdf")];
        let exists = |q: &Path| q.ends_with("x (1).docx");
        for c in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            assert_eq!(
                plan(&ins, "D:/o", c, exists),
                vec![Ok(p("D:/o/x.docx")), Ok(p("D:/o/x (2).docx"))],
                "{c:?}"
            );
        }
    }

    /// 清單中其他來源已寫出 x.docx，之後單獨重試另一個 x.pdf
    #[test]
    fn reserved_output_of_another_source_is_numbered_in_all_modes() {
        let exists = |q: &Path| q.ends_with("x.docx") || q.ends_with("x.md");
        for (format, output) in [
            (Format::Docx, "D:/o/x.docx"),
            (Format::Markdown, "D:/o/x.md"),
        ] {
            for conflict in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
                let res = Reservations::default();
                res.reserve(Path::new(output));
                let planned = plan_outputs_for(
                    &[p("C:/b/x.pdf")],
                    Some(Path::new("D:/o")),
                    conflict,
                    format,
                    &res,
                    exists,
                );
                let target = planned[0].as_ref().unwrap();
                assert_eq!(
                    target.path,
                    p(&format!("D:/o/x (1).{}", format.extension())),
                    "{conflict:?}"
                );
                assert!(!target.replace);
            }
        }
    }

    #[test]
    fn markdown_and_its_pictures_share_one_name() {
        let plan = |conflict, existing: &'static [&str]| {
            let ins = [p("C:/a/x.pdf"), p("C:/b/x.pdf")];
            let exists = move |q: &Path| existing.iter().any(|name| q.ends_with(name));
            paths(&plan_outputs_for(
                &ins,
                Some(Path::new("D:/o")),
                conflict,
                Format::Markdown,
                &Reservations::default(),
                exists,
            ))
        };
        let numbered = |first: u32, second: u32| {
            vec![
                Ok(p(&format!("D:/o/x ({first}).md"))),
                Ok(p(&format!("D:/o/x ({second}).md"))),
            ]
        };
        for taken in [&["x.md"][..], &["x.files"], &["x.md", "x.files"]] {
            // 覆寫模式也不取代
            for conflict in [Conflict::Rename, Conflict::Overwrite] {
                assert_eq!(
                    plan(conflict, taken),
                    numbered(1, 2),
                    "{conflict:?} {taken:?}"
                );
            }
            assert_eq!(
                plan(Conflict::Skip, taken),
                vec![Err(p("D:/o").join(taken[0])); 2]
            );
        }
        // 序號名稱同樣兩者一起看
        assert_eq!(
            plan(Conflict::Rename, &["x.files", "x (1).files", "x (3).md"]),
            numbered(2, 4)
        );
        assert_eq!(
            plan(Conflict::Skip, &["x (1).files"]),
            vec![Ok(p("D:/o/x.md")), Ok(p("D:/o/x (2).md"))]
        );
        assert!(!Target::exact(&p("D:/o/x.md"), Conflict::Overwrite).replace);
        // 其他格式不受 .files 影響
        let docx = plan_outputs(
            &[p("C:/a/x.pdf")],
            None,
            Conflict::Skip,
            &Reservations::default(),
            |q| q.ends_with("x.files"),
        );
        assert_eq!(paths(&docx), vec![Ok(p("C:/a/x.docx"))]);
    }

    // ---- 實際檔案系統 ----

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pdfword-output-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_tmp(output: &Path, body: &str) -> TempFile {
        let (t, mut f) = TempFile::create_near(output).unwrap();
        io::Write::write_all(&mut f, body.as_bytes()).unwrap();
        t
    }

    fn leftovers(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".tmp.docx")
            })
            .count()
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    /// 情境二（實檔）：x (1).docx 已存在，三種模式轉完兩個 x.pdf 後原檔內容不變
    #[test]
    fn existing_numbered_file_untouched_on_disk() {
        for c in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            let d = temp_dir(&format!("numbered-{c:?}"));
            fs::write(d.join("x (1).docx"), "原有").unwrap();
            let res = Reservations::default();
            let ins = [p("C:/a/x.pdf"), p("C:/b/x.pdf")];
            let plan = plan_outputs(&ins, Some(&d), c, &res, path_exists);
            for (i, t) in plan.iter().enumerate() {
                let t = t.as_ref().unwrap();
                let got =
                    commit(write_tmp(&t.path, &format!("新{i}")), t, &res, path_exists).unwrap();
                assert!(matches!(got, Committed::Saved(_)), "{c:?}: {got:?}");
            }
            assert_eq!(read(&d.join("x (1).docx")), "原有", "{c:?}");
            assert_eq!(read(&d.join("x.docx")), "新0", "{c:?}");
            assert_eq!(read(&d.join("x (2).docx")), "新1", "{c:?}");
            assert_eq!(leftovers(&d), 0);
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// 情境三：規劃時目標不存在，提交前才被別的程式建立同名檔
    #[test]
    fn collision_created_before_commit() {
        for c in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            let d = temp_dir(&format!("race-{c:?}"));
            let res = Reservations::default();
            let t = plan_outputs(&[p("C:/a/x.pdf")], Some(&d), c, &res, path_exists)
                .remove(0)
                .unwrap();
            let tmp = write_tmp(&t.path, "新");
            fs::write(d.join("x.docx"), "別人的").unwrap();
            let got = commit(tmp, &t, &res, path_exists).unwrap();
            match c {
                Conflict::Rename => {
                    assert_eq!(got, Committed::Saved(d.join("x (1).docx")));
                    assert_eq!(read(&d.join("x.docx")), "別人的");
                    assert_eq!(read(&d.join("x (1).docx")), "新");
                }
                Conflict::Skip => {
                    assert_eq!(got, Committed::Skipped(d.join("x.docx")));
                    assert_eq!(read(&d.join("x.docx")), "別人的");
                    assert!(!d.join("x (1).docx").exists());
                }
                Conflict::Overwrite => {
                    // 使用者明確選了覆寫
                    assert_eq!(got, Committed::Saved(d.join("x.docx")));
                    assert_eq!(read(&d.join("x.docx")), "新");
                }
            }
            assert_eq!(leftovers(&d), 0, "{c:?} 留下暫存檔");
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// 覆寫模式下的序號名稱（同批次重名）提交時撞名也不可取代
    #[test]
    fn overwrite_numbered_never_replaces() {
        let d = temp_dir("ow-numbered");
        let res = Reservations::default();
        let plan = plan_outputs(
            &[p("C:/a/x.pdf"), p("C:/b/x.pdf")],
            Some(&d),
            Conflict::Overwrite,
            &res,
            path_exists,
        );
        let t = plan[1].as_ref().unwrap();
        let tmp = write_tmp(&t.path, "新");
        fs::write(d.join("x (1).docx"), "別人的").unwrap();
        assert_eq!(
            commit(tmp, t, &res, path_exists).unwrap(),
            Committed::Saved(d.join("x (2).docx"))
        );
        assert_eq!(read(&d.join("x (1).docx")), "別人的");
        assert_eq!(leftovers(&d), 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn dropped_temp_is_removed() {
        let d = temp_dir("drop");
        drop(write_tmp(&d.join("x.docx"), "半成品"));
        assert_eq!(leftovers(&d), 0);
        let _ = fs::remove_dir_all(&d);
    }
}
