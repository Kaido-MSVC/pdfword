#![windows_subsystem = "windows"]

use pdfword::convert::Review;
use pdfword::extract::{NoText, Protection};
use pdfword::job::{self, Conflict, Event, JobHandle, Request, Status};
use pdfword::output::{Format, SPARSE_TXT};
use pdfword::scan;
use pdfword::settings::{DEFAULT_OUTPUT_MODE, Settings};
use slint::language::ColorScheme;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use stardust_sea_pdf::Password;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use winit::window::{Theme, Window};

#[expect(
    clippy::as_conversions,
    clippy::clone_on_ref_ptr,
    unreachable_pub,
    reason = "Slint 產生的轉型及參考計數程式碼"
)]
mod generated_ui {
    slint::include_modules!();
}
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::fn_params_excessive_bools,
    reason = "Win32 API 的整數與指標轉型；開關與深淺色各只有一個布林參數"
)]
mod glass;
use generated_ui::{AppWindow, FileRow};

const LICENSES: &str = concat!(
    "\
Slint 1.19.1 — Slint Royalty-free License 2.0
stardust-sea-pdf 1.0.0-rc.1（PDF 解析與 DOCX、ODT、Markdown、TXT 輸出）— MIT；內含 jpeg-decoder 0.3.2（MIT / Apache-2.0）、\
jpeg-encoder 0.6.1（MIT / Apache-2.0 及 IJG）、Adobe 字型度量與文字對照資料（聲明見下方）
This software is based in part on the work of the Independent JPEG Group.
rayon 1.12.0 — MIT / Apache-2.0
rfd 0.18.0 — MIT
serde、serde_json — MIT / Apache-2.0

完整授權條文請見程式目錄下的 licenses 資料夾。

────────────
stardust-sea-pdf 內含的 Adobe 資料

",
    include_str!("../licenses/ADOBE-NOTICES.txt")
);

/// 選單列提示顯示的時間。
const MENU_HINT_DURATION: Duration = Duration::from_secs(10);

/// 清單列的 `lock`：輸入密碼後可以重新轉換的原因，與 `app.slint` 相同。
const UNLOCKED: i32 = 0;
const NEEDS_PASSWORD: i32 = 1;
const COPYING_PROHIBITED: i32 = 2;

/// 清單列的狀態：密碼太長，沒有嘗試轉換。
const PASSWORD_TOO_LONG: i32 = 10;

/// 密碼要用在哪些檔案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 只有對話方塊顯示的檔案。
    Shown,
    /// 加上所有需要密碼才能開啟的檔案，不含禁止複製的檔案。
    AllLocked,
}

struct App {
    ui: slint::Weak<AppWindow>,
    rows: Rc<VecModel<FileRow>>,
    paths: RefCell<Vec<PathBuf>>,
    outputs: RefCell<Vec<Option<PathBuf>>>,
    settings: RefCell<Settings>,
    job: RefCell<Option<JobHandle>>,
    /// 本次批次：批次索引 → 清單列索引
    batch: RefCell<Vec<usize>>,
    quit_when_done: RefCell<bool>,
    /// 進行中的資料夾掃描（取消旗標）
    scan: RefCell<Option<Arc<AtomicBool>>>,
    /// 最近一筆實際寫出的輸出檔（開啟輸出資料夾用）
    last_output: RefCell<Option<PathBuf>>,
    /// 本次批次的輸出格式設定值
    batch_mode: Cell<i32>,
    /// 各列完成轉換時的輸出格式設定值
    converted: RefCell<Vec<Option<i32>>>,
    /// 清單中的來源與寫出的輸出，用來避免其他來源覆寫。移除單一檔案時保留，清除清單時清空
    written: RefCell<Vec<(PathBuf, PathBuf)>>,
    /// 密碼對話方塊顯示的清單列
    password_row: Cell<usize>,
    /// 本次執行已提示過選單列要重新啟動才會更新
    menu_hint_shown: Cell<bool>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn app() -> Rc<App> {
    try_app().expect("App 尚未初始化")
}

/// 背景工作回報時視窗可能已關閉
fn try_app() -> Option<Rc<App>> {
    APP.with(|a| a.borrow().clone())
}

impl App {
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("視窗已關閉")
    }

    /// 加入檔案或資料夾。含資料夾時在背景執行緒掃描，避免大型或網路資料夾卡住視窗。
    fn add_paths(&self, items: impl IntoIterator<Item = PathBuf>) {
        let items: Vec<PathBuf> = items.into_iter().collect();
        if !items.iter().any(|p| p.is_dir()) {
            let found = items.into_iter().filter(|p| scan::is_pdf(p)).collect();
            self.add_found(found, 0, false);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *self.scan.borrow_mut() = Some(cancel.clone());
        let ui = self.ui();
        ui.set_scanning(true);
        ui.set_status("正在掃描資料夾…".into());
        let weak = self.ui.clone();
        std::thread::spawn(move || {
            let progress_weak = weak.clone();
            let r = scan::scan(items, &cancel, move |found, dirs| {
                let _ = progress_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_status(
                        format!("正在掃描資料夾…已檢查 {dirs} 個資料夾，找到 {found} 個 PDF")
                            .into(),
                    );
                });
            });
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_scanning(false);
                if let Some(a) = try_app() {
                    *a.scan.borrow_mut() = None;
                    a.add_found(r.found, r.skipped, r.cancelled);
                }
            });
        });
    }

    fn cancel_scan(&self) {
        if let Some(c) = self.scan.borrow().as_ref() {
            c.store(true, Ordering::Relaxed);
            self.ui().set_status("正在取消掃描…".into());
        }
    }

    /// 把找到的 PDF 加入清單（略過已在清單中的），並回報加入與略過數量
    fn add_found(&self, found: Vec<PathBuf>, skipped: usize, cancelled: bool) {
        let mut added = 0;
        {
            let mut paths = self.paths.borrow_mut();
            let mut known: HashSet<String> = paths
                .iter()
                .map(|q| q.to_string_lossy().to_lowercase())
                .collect();
            for p in found {
                if !known.insert(p.to_string_lossy().to_lowercase()) {
                    continue;
                }
                self.rows.push(FileRow {
                    name: p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                    folder: p
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                    status: "等待轉換".into(),
                    details: SharedString::new(),
                    progress: 0.0,
                    state: 0,
                    review: 0,
                    lock: UNLOCKED,
                });
                paths.push(p);
                self.outputs.borrow_mut().push(None);
                self.converted.borrow_mut().push(None);
                added += 1;
            }
        }
        let mut msg = if cancelled {
            format!("已取消掃描，加入 {added} 個 PDF 檔案")
        } else if added > 0 {
            format!("已加入 {added} 個 PDF 檔案")
        } else {
            "沒有找到新的 PDF 檔案".to_string()
        };
        if skipped > 0 {
            msg += &format!("（已略過 {skipped} 個無法讀取或層數過深的項目）");
        }
        self.ui().set_status(format!("{msg}。").into());
    }

    fn remove(&self, i: usize) {
        if i < self.rows.row_count() {
            self.rows.remove(i);
            self.paths.borrow_mut().remove(i);
            self.converted.borrow_mut().remove(i);
            let mut outputs = self.outputs.borrow_mut();
            if let Some(removed) = outputs.remove(i) {
                let mut last = self.last_output.borrow_mut();
                if last.as_ref() == Some(&removed) {
                    *last = None;
                }
            }
            self.ui()
                .set_can_open_output(outputs.iter().any(Option::is_some));
            self.update_password_button();
        }
        self.ui().set_selected_index(-1);
    }

    fn clear(&self) {
        self.rows.set_vec(Vec::new());
        self.paths.borrow_mut().clear();
        self.outputs.borrow_mut().clear();
        self.converted.borrow_mut().clear();
        self.written.borrow_mut().clear();
        self.last_output.replace(None);
        let ui = self.ui();
        ui.set_selected_index(-1);
        ui.set_total_progress(0.0);
        ui.set_can_open_output(false);
        self.update_password_button();
    }

    fn save_settings_from_ui(&self) {
        let ui = self.ui();
        self.update_settings(|s| {
            s.theme = ui.get_theme();
            s.glass = ui.get_glass_wanted();
            s.conflict = ui.get_conflict_mode();
            s.output_mode = output_mode(ui.get_output_index());
            s.threads = ui.get_threads();
        });
    }

    fn update_settings(&self, update: impl FnOnce(&mut Settings)) {
        let result = {
            let mut settings = self.settings.borrow_mut();
            update(&mut settings);
            settings.save()
        };
        let message = match result {
            Ok(()) => SharedString::new(),
            Err(error) => format!("無法儲存設定：{error}").into(),
        };
        self.ui().set_settings_error(message);
    }

    fn set_row(&self, i: usize, f: impl FnOnce(&mut FileRow)) {
        if let Some(mut r) = self.rows.row_data(i) {
            f(&mut r);
            self.rows.set_row_data(i, r);
        }
    }

    fn update_total(&self) {
        let batch = self.batch.borrow();
        if batch.is_empty() {
            return;
        }
        let sum: f32 = batch
            .iter()
            .filter_map(|&i| self.rows.row_data(i))
            .map(|r| if r.state >= 2 { 1.0 } else { r.progress })
            .sum();
        self.ui().set_total_progress(sum / batch.len() as f32);
    }

    fn start(&self) {
        let ui = self.ui();
        let selection = output_mode(ui.get_output_index());
        let todo: Vec<usize> = {
            let converted = self.converted.borrow();
            (0..self.rows.row_count())
                .filter(|&i| converted.get(i) != Some(&Some(selection)))
                .collect()
        };
        if todo.is_empty() {
            ui.set_status("清單中的檔案都已轉換完成。".into());
            return;
        }
        self.convert(todo, None);
    }

    /// 轉換指定的清單列，沿用目前的輸出格式、資料夾與同名處理。
    fn convert(&self, todo: Vec<usize>, password: Option<Password>) {
        let ui = self.ui();
        let selection = output_mode(ui.get_output_index());
        for &i in &todo {
            self.set_row(i, |r| {
                r.state = 0;
                r.review = 0;
                r.progress = 0.0;
                r.status = "等待轉換".into();
                r.details = SharedString::new();
            });
        }
        let inputs: Vec<PathBuf> = todo
            .iter()
            .map(|&i| self.paths.borrow()[i].clone())
            .collect();
        let reserved = written_by_others(&self.written.borrow(), &inputs);
        *self.batch.borrow_mut() = todo;
        let s = self.settings.borrow().clone();
        let conflict = match ui.get_conflict_mode() {
            1 => Conflict::Overwrite,
            2 => Conflict::Skip,
            _ => Conflict::Rename,
        };
        ui.set_running(true);
        ui.set_total_progress(0.0);
        ui.set_status(format!("正在轉換 {} 個檔案…", inputs.len()).into());

        let weak = self.ui.clone();
        self.batch_mode.set(selection);
        let handle = job::start(
            Request {
                inputs,
                out_dir: s.output_dir.clone(),
                conflict,
                threads: ui.get_threads().max(1) as usize,
                format: output_format(selection),
                password,
                reserved,
            },
            move |e| {
                let _ = weak.upgrade_in_event_loop(move |_| app().on_event(e));
            },
        );
        *self.job.borrow_mut() = Some(handle);
    }

    fn locks(&self) -> Vec<i32> {
        self.rows.iter().map(|row| row.lock).collect()
    }

    fn update_password_button(&self) {
        let locked = self.rows.iter().any(|row| row.lock != UNLOCKED);
        self.ui().set_can_enter_password(locked);
    }

    /// 開啟密碼對話方塊。選取的檔案不需要密碼時，改用清單中第一個需要的檔案。
    fn enter_password(&self) {
        let ui = self.ui();
        if ui.get_running() || ui.get_scanning() || ui.get_password_open() {
            return;
        }
        let locks = self.locks();
        let selected = usize::try_from(ui.get_selected_index()).ok();
        let Some(row) = locked_row(&locks, selected) else {
            return;
        };
        let Some(file) = self.rows.row_data(row) else {
            return;
        };
        self.password_row.set(row);
        if let Ok(index) = i32::try_from(row) {
            ui.set_selected_index(index);
        }
        let others = password_targets(&locks, row, Scope::AllLocked).len() - 1;
        ui.set_password_others(i32::try_from(others).unwrap_or(i32::MAX));
        ui.set_password_file(file);
        ui.set_password_open(true);
    }

    /// 以輸入的密碼重新轉換。回傳要顯示在對話方塊的錯誤，空字串表示已開始。
    fn submit_password(&self, text: &str, scope: Scope) -> SharedString {
        let ui = self.ui();
        if ui.get_running() || ui.get_scanning() {
            return "目前無法轉換，請稍後再試。".into();
        }
        let targets = password_targets(&self.locks(), self.password_row.get(), scope);
        if targets.is_empty() {
            return "檔案已不在清單中。".into();
        }
        let Ok(password) = Password::new(text) else {
            let limit = Password::MAX_BYTES;
            for i in targets {
                self.set_row(i, |r| {
                    r.state = PASSWORD_TOO_LONG;
                    r.status = "未轉換：密碼太長".into();
                    r.details = format!("密碼太長，上限為 {limit} 位元組").into();
                });
            }
            return format!("密碼太長，上限為 {limit} 位元組（中文每個字通常占 3 位元組）。")
                .into();
        };
        self.convert(targets, Some(password));
        SharedString::new()
    }

    fn on_event(&self, e: Event) {
        let row = |k: usize| self.batch.borrow().get(k).copied();
        let all_done = matches!(e, Event::AllDone);
        match e {
            Event::Started(k) => {
                if let Some(i) = row(k) {
                    self.set_row(i, |r| {
                        r.state = 1;
                        r.status = "轉換中…".into();
                    });
                }
            }
            Event::Progress(k, f) => {
                if let Some(i) = row(k) {
                    self.set_row(i, |r| {
                        r.progress = f;
                        r.status = format!("轉換中 {:.0}%", f * 100.0).into();
                    });
                }
            }
            Event::Finished(k, st) => {
                let Some(i) = row(k) else { return };
                let review = match &st {
                    Status::Done { review, .. } => review_code(*review),
                    _ => 0,
                };
                let lock = lock_after(&st);
                let (state, text, details, output) = describe(st);
                if state == 2 {
                    self.last_output.replace(output.clone());
                    if let Some(output) = &output {
                        let source = self.paths.borrow()[i].clone();
                        self.written.borrow_mut().push((source, output.clone()));
                    }
                }
                self.converted.borrow_mut()[i] = (state == 2).then(|| self.batch_mode.get());
                self.outputs.borrow_mut()[i] = output;
                self.set_row(i, |r| {
                    r.state = state;
                    r.review = review;
                    r.lock = lock.unwrap_or(r.lock);
                    r.progress = if state == 2 { 1.0 } else { r.progress };
                    r.status = SharedString::from(text);
                    r.details = SharedString::from(details);
                });
            }
            Event::AllDone => {
                *self.job.borrow_mut() = None;
                let ui = self.ui();
                ui.set_running(false);
                let rows: Vec<FileRow> = self
                    .batch
                    .borrow()
                    .iter()
                    .filter_map(|&i| self.rows.row_data(i))
                    .collect();
                let count = |s: i32| rows.iter().filter(|r| r.state == s).count();
                let done = count(2);
                let joined = |counts: &[(usize, &str)]| {
                    let parts: Vec<_> = counts
                        .iter()
                        .filter(|(count, _)| *count > 0)
                        .map(|(count, label)| format!("{label} {count} 個"))
                        .collect();
                    parts.join("、")
                };
                let reviews = |code: i32| rows.iter().filter(|r| r.review == code).count();
                let review = joined(&[
                    (reviews(1), "內容不完整"),
                    (reviews(2), "幾乎沒有內容"),
                    (reviews(3), "已修復"),
                ]);
                let mut msg = if review.is_empty() {
                    format!("完成 {done} 個")
                } else {
                    format!("完成 {done} 個（{review}，請核對）")
                };
                if count(3) > 0 {
                    msg += &format!("，失敗 {} 個", count(3));
                }
                if count(4) > 0 {
                    msg += &format!("，略過 {} 個", count(4));
                }
                if count(5) > 0 {
                    msg += &format!("，取消 {} 個", count(5));
                }
                let unconverted = joined(&[
                    (count(6), "需要密碼"),
                    (count(7), "加密方式不支援"),
                    (count(8), "禁止複製"),
                    (count(9), "密碼不正確"),
                    (count(11), "密碼不正確或禁止複製"),
                    (count(12), "沒有文字"),
                    (count(13), "字型缺少文字對照"),
                ]);
                if !unconverted.is_empty() {
                    msg.push_str("，未轉換：");
                    msg.push_str(&unconverted);
                }
                if rows.iter().any(|r| !r.details.is_empty()) {
                    msg += "。選取檔案可查看警告或原因";
                }
                self.update_password_button();
                if ui.get_can_enter_password() {
                    msg += "。按「輸入密碼…」可重新轉換需要密碼的檔案";
                }
                ui.set_status(format!("{msg}。").into());
                ui.set_can_open_output(self.outputs.borrow().iter().any(Option::is_some));
                if *self.quit_when_done.borrow() {
                    let _ = slint::quit_event_loop();
                }
            }
        }
        if !all_done {
            self.update_total();
        }
    }

    /// 開啟實際輸出檔所在的資料夾（不是目前的設定）：優先選取的列，其次最近一筆完成的輸出
    fn open_output_folder(&self) {
        let outputs = self.outputs.borrow();
        let selected = usize::try_from(self.ui().get_selected_index())
            .ok()
            .and_then(|i| outputs.get(i).cloned().flatten());
        let target = selected
            .or_else(|| self.last_output.borrow().clone())
            .or_else(|| outputs.iter().rev().flatten().next().cloned());
        let Some(file) = target else { return };
        if file.exists() {
            // 開啟資料夾並選取該檔；Windows 路徑不會含引號，可直接包起來
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", file.display()))
                .spawn();
        } else if let Some(dir) = file.parent().filter(|d| d.is_dir()) {
            let _ = std::process::Command::new("explorer").arg(dir).spawn();
        } else {
            self.ui()
                .set_status("找不到輸出檔所在的資料夾，可能已被移動或刪除。".into());
        }
    }
}

/// 路徑是否相同，不分大小寫。
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// 不在 `inputs` 中的來源先前寫出的輸出。同一來源重新轉換時仍依同名處理的設定。
fn written_by_others(written: &[(PathBuf, PathBuf)], inputs: &[PathBuf]) -> Vec<PathBuf> {
    written
        .iter()
        .filter(|(source, _)| !inputs.iter().any(|input| same_path(input, source)))
        .map(|(_, output)| output.clone())
        .collect()
}

/// 對話方塊要處理的列：選取的列，或第一個輸入密碼後可以轉換的列。
fn locked_row(locks: &[i32], selected: Option<usize>) -> Option<usize> {
    let locked = |i: &usize| locks.get(*i).is_some_and(|&lock| lock != UNLOCKED);
    selected
        .filter(locked)
        .or_else(|| (0..locks.len()).find(|i| locked(i)))
}

/// 使用這個密碼的列。
fn password_targets(locks: &[i32], row: usize, scope: Scope) -> Vec<usize> {
    (0..)
        .zip(locks)
        .filter(|&(i, &lock)| {
            (i == row && lock != UNLOCKED) || (scope == Scope::AllLocked && lock == NEEDS_PASSWORD)
        })
        .map(|(i, _)| i)
        .collect()
}

/// 轉換後的 `lock`，`None` 表示不變：取消、略過或寫入失敗後仍可再輸入密碼。
fn lock_after(status: &Status) -> Option<i32> {
    match status {
        // 沒有文字時檔案已順利開啟，不需要再輸入密碼
        Status::Done { .. }
        | Status::NoText { .. }
        | Status::Protected(Protection::UnsupportedEncryption, _) => Some(UNLOCKED),
        Status::Protected(Protection::PasswordRequired | Protection::IncorrectPassword, _) => {
            Some(NEEDS_PASSWORD)
        }
        Status::Protected(Protection::CopyingProhibited | Protection::PasswordRejected, _) => {
            Some(COPYING_PROHIBITED)
        }
        Status::Skipped { .. } | Status::Failed(_) | Status::Cancelled => None,
    }
}

/// 清單列的核對代碼，每個檔案只計入最需要注意的一項。
fn review_code(review: Review) -> i32 {
    match review {
        Review {
            incomplete: true, ..
        } => 1,
        Review {
            nearly_empty: true, ..
        } => 2,
        Review { rebuilt: true, .. } => 3,
        _ => 0,
    }
}

/// 清單列的狀態代碼、狀態文字、詳細訊息與輸出檔。
fn describe(status: Status) -> (i32, String, String, Option<PathBuf>) {
    match status {
        Status::Done {
            output,
            pages,
            no_text,
            picture_pages,
            review,
            mut warnings,
        } => {
            let name = output
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut notes = Vec::new();
            if picture_pages > 0 {
                notes.push(format!("整頁圖片 {picture_pages} 頁"));
            }
            // 每個整頁圖片頁與檔案修復各有一則警告，已另行表達，不重複計算
            let others = warnings
                .len()
                .saturating_sub(picture_pages + usize::from(review.rebuilt));
            if others > 0 {
                notes.push(format!("警告 {others} 則"));
            }
            // 開頭已提示內容不完整時，仍要說明整份幾乎沒有內容
            if review.nearly_empty && review.incomplete {
                notes.insert(0, "幾乎沒有內容".to_owned());
            }
            let sparse_txt = no_text
                && output
                    .extension()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case(Format::Txt.extension()));
            let text = if no_text && !review.nearly_empty {
                let note = if sparse_txt {
                    "文字很少，請核對"
                } else {
                    "無文字層，未做 OCR"
                };
                notes.insert(0, note.to_owned());
                format!("完成（{}）→ {name}", notes.join("、"))
            } else if !notes.is_empty() {
                format!("完成 {pages} 頁（{}）→ {name}", notes.join("、"))
            } else {
                format!("完成 {pages} 頁 → {name}")
            };
            // 清單列的狀態文字空間較窄，放在最前面以免被截斷
            let text = match review_code(review) {
                1 if review.rebuilt => format!("內容不完整，請核對。檔案已修復。{text}"),
                1 => format!("內容不完整，請核對。{text}"),
                2 => format!("幾乎沒有內容，請核對。{text}"),
                3 => format!("檔案已修復，請核對內容。{text}"),
                _ => text,
            };
            if review.nearly_empty {
                warnings.insert(0, "整份文件：幾乎沒有文字與圖片，請與原稿核對".to_owned());
            }
            // 清單列放不下完整說明，寫在詳細訊息
            if sparse_txt {
                warnings.insert(0, SPARSE_TXT.to_owned());
            }
            (2, text, warnings.join("\n"), Some(output))
        }
        Status::Skipped { output } => {
            let pictures = output.extension().is_some_and(|kind| kind == "files");
            let name = if pictures {
                "圖片資料夾"
            } else {
                "輸出檔"
            };
            let text = format!("略過（{name}已存在）");
            (4, text, String::new(), Some(output))
        }
        Status::Protected(protection, format) => {
            let (state, text) = match protection {
                Protection::PasswordRequired => (6, "未轉換：需要密碼"),
                Protection::UnsupportedEncryption => (7, "未轉換：不支援的加密方式"),
                Protection::CopyingProhibited => (8, "未轉換：禁止複製內容"),
                Protection::IncorrectPassword => (9, "未轉換：密碼不正確"),
                Protection::PasswordRejected => (11, "密碼不正確，或檔案禁止複製"),
            };
            (state, text.to_owned(), protection.message(format), None)
        }
        Status::NoText { reason, warnings } => {
            let (state, text) = match reason {
                NoText::Blank => (12, "未轉換：沒有文字，可能是掃描檔"),
                NoText::Unmapped(_) => (13, "未轉換：字型缺少文字對照"),
            };
            let mut details = vec![reason.to_string()];
            details.extend(warnings);
            (state, text.to_owned(), details.join("\n"), None)
        }
        Status::Failed(msg) => (3, format!("失敗：{msg}"), msg, None),
        Status::Cancelled => (5, "已取消".to_string(), String::new(), None),
    }
}

/// 「輸出格式」各項由上而下對應的 `output_mode`，順序須與 `app.slint` 的清單相同。
const OUTPUT_ORDER: [i32; 4] = [3, 4, 5, 6];

/// 介面選取項目對應的設定值。
fn output_mode(index: i32) -> i32 {
    usize::try_from(index)
        .ok()
        .and_then(|index| OUTPUT_ORDER.get(index).copied())
        .unwrap_or(DEFAULT_OUTPUT_MODE)
}

/// 設定值對應的介面項目，無效的值使用第一項（預設）。
fn output_index(mode: i32) -> i32 {
    (0..)
        .zip(OUTPUT_ORDER)
        .find_map(|(index, value)| (value == mode).then_some(index))
        .unwrap_or(0)
}

fn output_format(mode: i32) -> Format {
    match mode {
        4 => Format::Odt,
        5 => Format::Markdown,
        6 => Format::Txt,
        _ => Format::Docx,
    }
}

/// 主題設定對應的視窗主題，`None` 為跟隨系統。
fn window_theme(setting: i32) -> Option<Theme> {
    match setting {
        1 => Some(Theme::Light),
        2 => Some(Theme::Dark),
        _ => None,
    }
}

/// 以固定主題建立視窗，讓原生選單列一開始就是正確的顏色。必須在建立視窗前呼叫。
fn create_window_with(theme: Theme) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(move |attributes| attributes.with_theme(Some(theme)))
        .select()
}

fn system_scheme() -> ColorScheme {
    if glass::system_dark() {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// 選單列的顏色是否與介面不同。
///
/// 選單列採用 winit 記錄的視窗主題，執行中呼叫 `set_theme` 不會改變它。
fn menu_outdated(ui: &AppWindow) -> bool {
    ui.window()
        .with_winit_window(Window::theme)
        .flatten()
        .is_some_and(|theme| (theme == Theme::Dark) != ui.get_dark())
}

/// 切換主題後選單列無法跟著更新時，提示一次。
fn hint_menu_restart(app: &App) {
    let ui = app.ui();
    if app.menu_hint_shown.get() || !menu_outdated(&ui) {
        return;
    }
    app.menu_hint_shown.set(true);
    ui.set_menu_hint(true);
    let weak = ui.as_weak();
    slint::Timer::single_shot(MENU_HINT_DURATION, move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_menu_hint(false);
        }
    });
}

/// 讓 Windows 標題列跟著主題設定（0 跟隨系統）
fn apply_titlebar_theme(ui: &AppWindow) {
    let theme = window_theme(ui.get_theme());
    let dark = ui.get_dark();
    ui.window().with_winit_window(|w| {
        w.set_theme(theme);
        glass::set_caption(w, dark);
    });
}

/// 套用標題列主題與毛玻璃；毛玻璃未生效時介面改用不透明底色。
fn apply_appearance(ui: &AppWindow) {
    // 視窗以固定主題建立時，winit 不回報系統深淺色的變更
    if ui.get_system_scheme() != ColorScheme::Unknown {
        ui.set_system_scheme(system_scheme());
        ui.invoke_apply_theme();
    }
    apply_titlebar_theme(ui);
    let wanted = ui.get_glass_wanted();
    let active = ui
        .window()
        .with_winit_window(|w| glass::apply(w, wanted))
        .unwrap_or(false);
    ui.set_glass_active(active);
    if !menu_outdated(ui) {
        ui.set_menu_hint(false);
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let settings = Settings::load();
    let fixed_theme = window_theme(settings.theme);
    if let Some(theme) = fixed_theme {
        create_window_with(theme)?;
    }
    let ui = AppWindow::new()?;
    if fixed_theme.is_some() {
        ui.set_system_scheme(system_scheme());
    }
    let rows = Rc::new(VecModel::<FileRow>::default());
    ui.set_files(ModelRc::from(rows.clone()));
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_licenses(LICENSES.into());
    ui.set_theme(settings.theme);
    ui.set_glass_wanted(settings.glass);
    ui.invoke_apply_theme();
    ui.set_conflict_mode(settings.conflict.clamp(0, 2));
    ui.set_output_index(output_index(settings.output_mode));
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16) as i32;
    ui.set_max_threads(cpus);
    ui.set_threads(settings.threads.clamp(1, cpus));
    ui.set_output_dir(
        settings
            .output_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
    );

    let state = Rc::new(App {
        ui: ui.as_weak(),
        rows,
        paths: RefCell::default(),
        outputs: RefCell::default(),
        settings: RefCell::new(settings),
        job: RefCell::default(),
        batch: RefCell::default(),
        quit_when_done: RefCell::new(false),
        scan: RefCell::default(),
        last_output: RefCell::default(),
        batch_mode: Cell::default(),
        converted: RefCell::default(),
        written: RefCell::default(),
        password_row: Cell::default(),
        menu_hint_shown: Cell::default(),
    });
    APP.with(|a| *a.borrow_mut() = Some(state));

    // 命令列參數（拖放到 exe 圖示、「開啟檔案」）在事件迴圈開始後加入清單
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if !args.is_empty() {
        slint::Timer::single_shot(Duration::ZERO, move || app().add_paths(args));
    }

    bind_file_actions(&ui);
    bind_conversion_actions(&ui);

    ui.show()?;
    // 原生視窗在事件迴圈開始後才建立，建立後再套用外觀
    let weak = ui.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        if let Ok(window) = ui.window().winit_window().await {
            glass::watch(&window, || {
                if let Some(a) = try_app() {
                    apply_appearance(&a.ui());
                }
            });
            apply_appearance(&ui);
        }
    });

    // 從檔案總管拖放（Slint 1.19 的 DropArea 不接受外部檔案，改用 winit 事件）
    ui.window().on_winit_window_event(|_, ev| {
        match ev {
            winit::event::WindowEvent::HoveredFile(_) => {
                let a = app();
                if !a.ui().get_running() && !a.ui().get_scanning() && !a.ui().get_password_open() {
                    a.ui().set_drag_hover(true);
                }
            }
            winit::event::WindowEvent::HoveredFileCancelled => app().ui().set_drag_hover(false),
            winit::event::WindowEvent::DroppedFile(path) => {
                let a = app();
                let ui = a.ui();
                ui.set_drag_hover(false);
                if ui.get_running() {
                    ui.set_status("轉換進行中，請完成後再加入檔案。".into());
                } else if ui.get_scanning() {
                    ui.set_status("正在掃描資料夾，請完成或取消後再加入檔案。".into());
                } else if ui.get_password_open() {
                    ui.set_status("請先關閉密碼視窗，再加入檔案。".into());
                } else {
                    a.add_paths([path.clone()]);
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });

    slint::run_event_loop()?;
    APP.with(|a| *a.borrow_mut() = None);
    Ok(())
}

fn bind_file_actions(ui: &AppWindow) {
    ui.on_add_files(|| {
        let a = app();
        let mut dlg = rfd::FileDialog::new()
            .set_title("選擇 PDF 檔案")
            .add_filter("PDF 檔案", &["pdf", "PDF"]);
        if let Some(d) = &a.settings.borrow().last_input_dir {
            dlg = dlg.set_directory(d);
        }
        if let Some(files) = dlg.pick_files() {
            if let Some(dir) = files.first().and_then(|f| f.parent()) {
                a.update_settings(|s| s.last_input_dir = Some(dir.to_path_buf()));
            }
            a.add_paths(files);
        }
    });
    ui.on_add_folder(|| {
        let a = app();
        let mut dlg = rfd::FileDialog::new().set_title("選擇包含 PDF 的資料夾");
        if let Some(d) = &a.settings.borrow().last_input_dir {
            dlg = dlg.set_directory(d);
        }
        if let Some(dir) = dlg.pick_folder() {
            a.update_settings(|s| s.last_input_dir = Some(dir.clone()));
            a.add_paths([dir]);
        }
    });
    ui.on_remove_selected(|| {
        let a = app();
        let i = a.ui().get_selected_index();
        if i >= 0 {
            a.remove(i as usize);
        }
    });
    ui.on_clear_list(|| app().clear());
    ui.on_choose_output(|| {
        let a = app();
        let mut dlg = rfd::FileDialog::new().set_title("選擇輸出資料夾");
        let current = a
            .settings
            .borrow()
            .output_dir
            .clone()
            .or_else(|| a.settings.borrow().last_input_dir.clone());
        if let Some(d) = current {
            dlg = dlg.set_directory(d);
        }
        if let Some(dir) = dlg.pick_folder() {
            a.ui()
                .set_output_dir(dir.to_string_lossy().into_owned().into());
            a.update_settings(|s| s.output_dir = Some(dir));
        }
    });
    ui.on_reset_output(|| {
        let a = app();
        a.ui().set_output_dir(SharedString::new());
        a.update_settings(|s| s.output_dir = None);
    });
}

fn bind_conversion_actions(ui: &AppWindow) {
    ui.on_start(|| app().start());
    ui.on_cancel(|| {
        let a = app();
        if let Some(j) = a.job.borrow().as_ref() {
            j.cancel();
            a.ui().set_status("正在取消…".into());
        }
    });
    ui.on_cancel_scan(|| app().cancel_scan());
    ui.on_open_output(|| app().open_output_folder());
    ui.on_enter_password(|| app().enter_password());
    ui.on_submit_password(|text, all| {
        let scope = if all { Scope::AllLocked } else { Scope::Shown };
        app().submit_password(&text, scope)
    });
    ui.on_open_file(|i| {
        let a = app();
        let out = a.outputs.borrow().get(i as usize).cloned().flatten();
        let target = out
            .filter(|p| p.exists())
            .or_else(|| a.paths.borrow().get(i as usize).cloned());
        if let Some(p) = target {
            let _ = std::process::Command::new("explorer").arg(p).spawn();
        }
    });
    ui.on_settings_changed(|| {
        let a = app();
        a.save_settings_from_ui();
        apply_appearance(&a.ui());
        hint_menu_restart(&a);
    });
    ui.on_scheme_changed(|| {
        if let Some(a) = try_app() {
            apply_appearance(&a.ui());
        }
    });
    ui.on_quit(|| {
        let a = app();
        if a.job.borrow().is_some() {
            a.ui()
                .window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        } else {
            let _ = slint::quit_event_loop();
        }
    });

    // 轉換中關閉視窗：先取消，等工作結束再離開，避免留下暫存檔
    ui.window().on_close_requested(|| {
        let a = app();
        if let Some(c) = a.scan.borrow().as_ref() {
            c.store(true, Ordering::Relaxed);
        }
        if let Some(j) = a.job.borrow().as_ref() {
            j.cancel();
            *a.quit_when_done.borrow_mut() = true;
            a.ui().set_status("正在取消，完成後會自動關閉…".into());
            return CloseRequestResponse::KeepWindowShown;
        }
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_list_matches_the_saved_modes() {
        let source = include_str!("../ui/app.slint");
        let list = source
            .split("model: [")
            .find(|part| part.starts_with("\"DOCX\""))
            .and_then(|part| part.split(']').next())
            .expect("應有輸出格式清單");
        let names: Vec<_> = list
            .split(", ")
            .map(|name| name.trim_matches('"'))
            .collect();
        assert_eq!(names, ["DOCX", "ODT", "Markdown", "TXT"]);

        for (index, (mode, format)) in (0..).zip([
            (3, Format::Docx),
            (4, Format::Odt),
            (5, Format::Markdown),
            (6, Format::Txt),
        ]) {
            assert_eq!(output_mode(index), mode);
            assert_eq!(output_index(mode), index);
            assert_eq!(output_format(mode), format);
        }
        for invalid in [-1, 0, 1, 2, 7, i32::MAX] {
            assert_eq!(output_index(invalid), 0);
            assert_eq!(output_format(invalid), Format::Docx);
        }
        for invalid in [-1, 4] {
            assert_eq!(output_mode(invalid), DEFAULT_OUTPUT_MODE);
        }
    }

    #[test]
    fn password_applies_to_the_chosen_rows_only() {
        let locks = [UNLOCKED, NEEDS_PASSWORD, COPYING_PROHIBITED, NEEDS_PASSWORD];
        assert_eq!(locked_row(&locks, Some(3)), Some(3));
        for selected in [None, Some(0), Some(9)] {
            assert_eq!(locked_row(&locks, selected), Some(1), "{selected:?}");
        }
        assert_eq!(locked_row(&[UNLOCKED], Some(0)), None);
        assert_eq!(locked_row(&[], None), None);

        assert_eq!(password_targets(&locks, 3, Scope::Shown), [3]);
        assert_eq!(password_targets(&locks, 1, Scope::AllLocked), [1, 3]);
        assert_eq!(password_targets(&locks, 2, Scope::AllLocked), [1, 2, 3]);
        // 已完成或不在清單中的檔案不重新轉換
        assert_eq!(password_targets(&locks, 0, Scope::Shown), [0; 0]);
        assert_eq!(password_targets(&[], 1, Scope::AllLocked), [0; 0]);
    }

    #[test]
    fn protected_states_are_told_apart() {
        let cases = [
            (Protection::PasswordRequired, 6, NEEDS_PASSWORD),
            (Protection::UnsupportedEncryption, 7, UNLOCKED),
            (Protection::CopyingProhibited, 8, COPYING_PROHIBITED),
            (Protection::IncorrectPassword, 9, NEEDS_PASSWORD),
            (Protection::PasswordRejected, 11, COPYING_PROHIBITED),
        ];
        for (protection, state, lock) in cases {
            let status = Status::Protected(protection, Format::Docx);
            assert_eq!(lock_after(&status), Some(lock), "{protection:?}");
            assert_eq!(describe(status).0, state, "{protection:?}");
        }
        // 取消或失敗後仍可再輸入密碼
        assert_eq!(lock_after(&Status::Cancelled), None);
        assert_eq!(lock_after(&Status::Failed(String::new())), None);
    }

    #[test]
    fn files_without_text_explain_the_reason() {
        for (reason, state, expected) in [
            (NoText::Blank, 12, "掃描檔"),
            (NoText::Unmapped(9), 13, "缺少文字對照"),
        ] {
            let status = Status::NoText {
                reason,
                warnings: vec!["第 2 頁：警告".to_owned()],
            };
            assert_eq!(lock_after(&status), Some(UNLOCKED));
            let (code, text, details, output) = describe(status);
            assert_eq!((code, output), (state, None));
            for message in [&text, &details] {
                assert!(message.contains(expected), "{message}");
                assert_eq!(
                    message.contains("掃描"),
                    reason == NoText::Blank,
                    "{message}"
                );
            }
            assert!(details.ends_with("第 2 頁：警告"), "{details}");
        }
    }

    #[test]
    fn about_page_shows_every_adobe_notice() {
        for notice in [
            "Adobe Core 14 font metrics",
            "Adobe Glyph List",
            "Copyright 1990-2023 Adobe. All rights reserved.",
            "Copyright 1990-2019 Adobe. All rights reserved.",
        ] {
            assert!(LICENSES.contains(notice), "{notice}");
        }
        assert_eq!(LICENSES.matches("EVEN IF ADVISED OF THE").count(), 2);
    }

    #[test]
    fn only_outputs_of_other_sources_are_reserved() {
        let written = [("C:/a/x.pdf", "D:/x.docx"), ("C:/b/x.pdf", "D:/x (1).docx")]
            .map(|(source, output)| (PathBuf::from(source), PathBuf::from(output)));
        let reserved = written_by_others(&written, &[PathBuf::from("C:/B/X.pdf")]);
        assert_eq!(reserved, [PathBuf::from("D:/x.docx")]);
    }

    #[test]
    fn done_status_lists_warnings() {
        // (無文字層, 整頁圖片, 警告總數, 預期文字)；警告總數含整頁圖片
        let cases = [
            (false, 1, 4, "完成 5 頁（整頁圖片 1 頁、警告 3 則）"),
            (false, 1, 1, "完成 5 頁（整頁圖片 1 頁）"),
            (false, 0, 3, "完成 5 頁（警告 3 則）"),
            (true, 0, 3, "完成（無文字層，未做 OCR、警告 3 則）"),
            (
                true,
                5,
                7,
                "完成（無文字層，未做 OCR、整頁圖片 5 頁、警告 2 則）",
            ),
            (true, 0, 0, "完成（無文字層，未做 OCR）"),
            (false, 0, 0, "完成 5 頁"),
        ];
        for (no_text, picture_pages, count, expected) in cases {
            let (state, text, details, _) = describe(Status::Done {
                output: PathBuf::from("輸出.docx"),
                pages: 5,
                no_text,
                picture_pages,
                review: Review::default(),
                warnings: vec!["警告".to_owned(); count],
            });
            assert_eq!(state, 2);
            let arrow = if text.contains('）') { "→" } else { " →" };
            assert_eq!(text, format!("{expected}{arrow} 輸出.docx"));
            assert_eq!(details.lines().count(), count, "詳細訊息應列出全部警告");
        }
    }

    #[test]
    fn sparse_txt_has_its_own_hint() {
        let done = |name: &str, no_text| {
            describe(Status::Done {
                output: PathBuf::from(name),
                pages: 2,
                no_text,
                picture_pages: 0,
                review: Review::default(),
                warnings: vec!["第 1 頁：警告".to_owned()],
            })
        };
        let (_, text, details, _) = done("a.txt", true);
        assert_eq!(text, "完成（文字很少，請核對、警告 1 則）→ a.txt");
        assert_eq!(details, format!("{SPARSE_TXT}\n第 1 頁：警告"));

        let (_, text, details, _) = done("a.txt", false);
        assert_eq!(text, "完成 2 頁（警告 1 則）→ a.txt");
        assert_eq!(details, "第 1 頁：警告");

        for name in ["a.docx", "a.odt", "a.md"] {
            let (_, text, details, _) = done(name, true);
            assert_eq!(
                text,
                format!("完成（無文字層，未做 OCR、警告 1 則）→ {name}")
            );
            assert_eq!(details, "第 1 頁：警告");
        }
    }

    #[test]
    fn files_to_review_are_announced_before_the_result() {
        let review = |rebuilt, incomplete, nearly_empty| Review {
            rebuilt,
            incomplete,
            nearly_empty,
        };
        for (review, count, expected) in [
            (
                review(true, false, false),
                1,
                "檔案已修復，請核對內容。完成 5 頁 → 輸出.docx",
            ),
            (
                review(true, false, false),
                3,
                "檔案已修復，請核對內容。完成 5 頁（警告 2 則）→ 輸出.docx",
            ),
            (
                review(false, true, false),
                1,
                "內容不完整，請核對。完成 5 頁（警告 1 則）→ 輸出.docx",
            ),
            (
                review(true, true, false),
                2,
                "內容不完整，請核對。檔案已修復。完成 5 頁（警告 1 則）→ 輸出.docx",
            ),
            (
                review(false, true, true),
                1,
                "內容不完整，請核對。完成 5 頁（幾乎沒有內容、警告 1 則）→ 輸出.docx",
            ),
            (
                review(false, false, true),
                0,
                "幾乎沒有內容，請核對。完成 5 頁 → 輸出.docx",
            ),
        ] {
            let (state, text, details, _) = describe(Status::Done {
                output: PathBuf::from("輸出.docx"),
                pages: 5,
                no_text: false,
                picture_pages: 0,
                review,
                warnings: vec!["警告".to_owned(); count],
            });
            assert_eq!((state, text.as_str()), (2, expected));
            let lines = count + usize::from(review.nearly_empty);
            assert_eq!(details.lines().count(), lines, "詳細訊息應列出全部警告");
        }
    }
}
