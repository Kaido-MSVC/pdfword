//! 批次轉換：決定輸出路徑、以 rayon 平行轉換、支援取消與進度回報。

use crate::convert::{self, Review};
use crate::extract::{ExtractError, NoText, Protection};
use crate::output::{self, Committed, Format, Reservations};
use stardust_sea_pdf::Password;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub use crate::output::Conflict;

#[derive(Debug, Clone)]
pub enum Status {
    Done {
        output: PathBuf,
        pages: usize,
        no_text: bool,
        picture_pages: usize,
        review: Review,
        warnings: Vec<String>,
    },
    Skipped {
        output: PathBuf,
    },
    /// 因檔案的保護設定而沒有轉換，不計入一般失敗。
    Protected(Protection, Format),
    /// 沒有文字可以輸出，沒有產生檔案，不計入一般失敗。
    NoText {
        reason: NoText,
        warnings: Vec<String>,
    },
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone)]
pub enum Event {
    Started(usize),
    Progress(usize, f32),
    Finished(usize, Status),
    AllDone,
}

pub struct JobHandle {
    cancel: Arc<AtomicBool>,
}

impl JobHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// 一次批次轉換的內容。
#[derive(Debug)]
pub struct Request {
    pub inputs: Vec<PathBuf>,
    /// `None` 表示存到各來源檔案的資料夾。
    pub out_dir: Option<PathBuf>,
    pub conflict: Conflict,
    pub threads: usize,
    pub format: Format,
    /// 用於這個批次的所有檔案，結束後隨即丟棄。
    pub password: Option<Password>,
    /// 其他來源先前寫出的輸出。仍存在的檔案不會被這個批次覆寫，同名時改用序號。
    pub reserved: Vec<PathBuf>,
}

/// 轉換時整個檔案與圖片都留在記憶體，達到此大小的檔案限制同時數量。
///
/// 合成掃描檔的記憶體峰值約為檔案的 2 至 5 倍：20 MiB 約 130 MiB，125 MiB 約 330 MiB。
const LARGE_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// 同時轉換的大檔數量上限。
const MAX_LARGE_FILES: usize = 2;

/// 無法取得大小時視為小檔，讀取失敗的原因由轉換流程回報。
fn size_of_file(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).map_or(0, |metadata| metadata.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QueuedFile {
    index: usize,
    large: bool,
}

/// 依清單順序分派檔案。大檔已達上限時先分派後面的小檔，不讓工作執行緒等待。
#[derive(Debug)]
struct Queue(Mutex<Pending>);

#[derive(Debug)]
struct Pending {
    files: VecDeque<QueuedFile>,
    large_active: usize,
}

impl Queue {
    fn new(sizes: impl Iterator<Item = u64>) -> Self {
        let files = sizes
            .enumerate()
            .map(|(index, size)| QueuedFile {
                index,
                large: size >= LARGE_FILE_BYTES,
            })
            .collect();
        Self(Mutex::new(Pending {
            files,
            large_active: 0,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.0.lock().expect("分派檔案時不會 panic")
    }

    /// 下一個可以開始的檔案。
    ///
    /// 只剩大檔而且已達上限時為 `None`，呼叫端可以結束：處理中的大檔完成後，該執行緒會接手其餘的檔案。
    fn next(&self) -> Option<QueuedFile> {
        let mut pending = self.lock();
        let full = pending.large_active >= MAX_LARGE_FILES;
        let position = pending
            .files
            .iter()
            .position(|file| !(file.large && full))?;
        let file = pending.files.remove(position)?;
        pending.large_active += usize::from(file.large);
        Some(file)
    }

    fn finish(&self, file: QueuedFile) {
        self.lock().large_active -= usize::from(file.large);
    }
}

/// 在背景執行緒開始批次轉換，可以取消。`on_event` 會從工作執行緒呼叫。
pub fn start(request: Request, on_event: impl Fn(Event) + Send + Sync + 'static) -> JobHandle {
    let Request {
        inputs,
        out_dir,
        conflict,
        threads,
        format,
        password,
        reserved,
    } = request;
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = JobHandle {
        cancel: cancel.clone(),
    };
    std::thread::spawn(move || {
        // 同批次已分配的名稱；提交時撞名重新取序號也會登記在這裡
        let res = Reservations::default();
        for output in reserved.iter().filter(|output| output::path_exists(output)) {
            res.reserve(output);
        }
        let outputs = output::plan_outputs_for(
            &inputs,
            out_dir.as_deref(),
            conflict,
            format,
            &res,
            output::path_exists,
        );
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .build();
        let convert_one = |i: usize| {
            let (input, output) = (&inputs[i], &outputs[i]);
            if cancel.load(Ordering::Relaxed) {
                on_event(Event::Finished(i, Status::Cancelled));
                return;
            }
            let target = match output {
                Ok(t) => t,
                Err(existing) => {
                    on_event(Event::Finished(
                        i,
                        Status::Skipped {
                            output: existing.clone(),
                        },
                    ));
                    return;
                }
            };
            on_event(Event::Started(i));
            let progress = |f: f32| on_event(Event::Progress(i, f));
            let status = match convert::convert_file(
                input,
                target,
                password.as_ref(),
                &res,
                &cancel,
                &progress,
            ) {
                Ok((o, Committed::Saved(output))) => Status::Done {
                    output,
                    pages: o.pages,
                    no_text: o.no_text,
                    picture_pages: o.picture_pages,
                    review: o.review,
                    warnings: o.diagnostics,
                },
                Ok((_, Committed::Skipped(output))) => Status::Skipped { output },
                Err(ExtractError::Cancelled) => Status::Cancelled,
                Err(ExtractError::Protected(protection)) => Status::Protected(protection, format),
                Err(ExtractError::NoText { reason, warnings }) => {
                    Status::NoText { reason, warnings }
                }
                Err(e) => Status::Failed(e.to_string()),
            };
            on_event(Event::Finished(i, status));
        };
        let run = || {
            let queue = Queue::new(inputs.iter().map(|path| size_of_file(path)));
            rayon::broadcast(|_| {
                while let Some(file) = queue.next() {
                    convert_one(file.index);
                    queue.finish(file);
                }
            });
        };
        match pool {
            Ok(p) => p.install(run),
            Err(_) => run(),
        }
        // 通知完成前先丟棄密碼
        drop(password);
        on_event(Event::AllDone);
    });
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_files_are_limited_while_small_files_keep_going() {
        let sizes = [
            LARGE_FILE_BYTES,
            LARGE_FILE_BYTES,
            LARGE_FILE_BYTES,
            LARGE_FILE_BYTES - 1,
            0,
        ];
        let queue = Queue::new(sizes.into_iter());
        let next = || queue.next().map(|file| file.index);
        let first = queue.next().expect("第一個大檔");
        assert_eq!((first.index, first.large), (0, true));
        assert_eq!(next(), Some(1));
        assert_eq!(next(), Some(3), "大檔已達上限，應先處理小檔");
        assert_eq!(next(), Some(4));
        assert_eq!(next(), None, "只剩大檔時不再分派");
        queue.finish(first);
        assert_eq!(next(), Some(2), "大檔完成後接手剩下的大檔");
        assert_eq!(next(), None);
    }
}
