//! 測試共用：清理暫存資料夾。單元測試與整合測試以 `#[path]` 各自引入。

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// 重試的總時間上限。
const TIMEOUT: Duration = Duration::from_secs(2);
const INTERVAL: Duration = Duration::from_millis(20);

/// 刪除已清空的暫存資料夾，暫時被占用時短暫重試。
///
/// Windows 上剛刪除的檔案若仍被其他程式（例如防毒或索引服務）開啟，資料夾會短暫無法刪除。
/// 只刪除空資料夾，因此真正殘留的檔案仍會使測試失敗。
///
/// # Panics
/// 逾時仍無法刪除，或發生其他錯誤時，顯示原因與殘留的項目。
pub(crate) fn remove_empty_dir(dir: &Path) {
    let start = Instant::now();
    while let Err(error) = fs::remove_dir(dir) {
        let busy = matches!(
            error.kind(),
            ErrorKind::DirectoryNotEmpty | ErrorKind::PermissionDenied | ErrorKind::ResourceBusy
        );
        if !busy || start.elapsed() >= TIMEOUT {
            let entries: Vec<_> = fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.file_name())
                .collect();
            panic!(
                "無法刪除測試資料夾 {}（已嘗試 {:?}）：{error}；殘留項目：{entries:?}",
                dir.display(),
                start.elapsed()
            );
        }
        thread::sleep(INTERVAL);
    }
}
