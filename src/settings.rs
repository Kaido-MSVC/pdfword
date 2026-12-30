//! 使用者設定：存於 %APPDATA%\pdfword\settings.json

use crate::output::TempFile;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// 設定檔的版本。第 1 版預設使用現在的引擎，第 2 版移除舊引擎，沒有版本的是更早的設定檔。
const VERSION: u32 = 2;
/// DOCX。
pub const DEFAULT_OUTPUT_MODE: i32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// 缺少時為 0，載入時轉換一次。
    #[serde(default)]
    version: u32,
    /// 上次加入檔案的資料夾
    pub last_input_dir: Option<PathBuf>,
    /// 輸出資料夾；None 表示與來源相同
    pub output_dir: Option<PathBuf>,
    /// 0 跟隨系統、1 淺色、2 深色
    pub theme: i32,
    /// 0 自動加序號、1 覆寫、2 略過
    pub conflict: i32,
    pub threads: i32,
    /// 3 DOCX、4 ODT、5 Markdown、6 TXT。0 至 2 屬於已移除的舊引擎，載入時轉換。
    ///
    /// 介面的順序不同，數值的意義不隨介面改變。
    pub output_mode: i32,
    /// 毛玻璃效果；系統不支援或停用透明效果時不套用
    pub glass: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Settings {
            version: VERSION,
            last_input_dir: None,
            output_dir: None,
            theme: 0,
            conflict: 0,
            output_mode: DEFAULT_OUTPUT_MODE,
            glass: true,
            threads: cpus.clamp(1, 4) as i32,
        }
    }
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("pdfword").join("settings.json"))
}

impl Settings {
    /// 讀不到或格式錯誤時回傳預設值。舊版的設定檔會轉換並存回
    pub fn load() -> Self {
        path().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    fn load_from(path: &Path) -> Self {
        let Some(mut settings) = fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
        else {
            return Self::default();
        };
        if settings.upgrade() {
            // 無法存回時檔案維持舊版內容，下次載入會得到相同的結果
            let _ = settings.save_to(path);
        }
        settings
    }

    /// 將舊引擎的選項換成相同格式的現有選項，只轉換一次。
    fn upgrade(&mut self) -> bool {
        if self.version >= VERSION {
            return false;
        }
        self.output_mode = match self.output_mode {
            0 | 1 => 3,
            2 => 4,
            other => other,
        };
        self.version = VERSION;
        true
    }

    /// 以同資料夾的暫存檔寫入設定，成功後才取代原檔。
    ///
    /// # Errors
    /// 找不到 APPDATA，或設定無法序列化、寫入、提交時傳回錯誤。
    pub fn save(&self) -> io::Result<()> {
        let path = path()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到 APPDATA 環境變數"))?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let (tmp, mut file) = TempFile::create_with_suffix(path, "tmp")?;
        let written = file.write_all(&bytes);
        drop(file);
        written?;
        tmp.replace(path)
    }
}

#[cfg(test)]
#[path = "../tests/common/temp_dir.rs"]
mod temp_dir;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_missing_fields() {
        let s = Settings {
            output_dir: Some(PathBuf::from("D:/輸出")),
            theme: 2,
            ..Default::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, back);
        // 舊版設定檔缺欄位時用預設值
        let partial: Settings = serde_json::from_str(r#"{"theme":1}"#).unwrap();
        assert_eq!(partial.theme, 1);
        assert_eq!(partial.conflict, 0);
        assert!(partial.glass, "舊設定檔應預設開啟毛玻璃");
        let off: Settings = serde_json::from_str(r#"{"glass":false}"#).unwrap();
        assert!(!off.glass);
    }

    #[test]
    fn legacy_engine_settings_are_converted_once() {
        let dir =
            std::env::temp_dir().join(format!("pdfword-settings-upgrade-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立設定測試資料夾");
        let path = dir.join("settings.json");
        // 沒有版本的設定檔，以及可以選用舊引擎的第 1 版
        for version in ["", r#""version":1,"#] {
            for (old, new) in [(0, 3), (1, 3), (2, 4), (3, 3), (4, 4), (5, 5)] {
                fs::write(
                    &path,
                    format!(r#"{{{version}"theme":2,"output_mode":{old}}}"#),
                )
                .unwrap();
                let settings = Settings::load_from(&path);
                assert_eq!(
                    (settings.output_mode, settings.theme),
                    (new, 2),
                    "{version} 原值 {old}"
                );
                let saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                assert_eq!(saved, settings, "轉換後應存回");
                assert_eq!(saved.version, 2);
            }
        }

        // 第 2 版不再轉換，也不重寫檔案
        let current = r#"{"version":2,"output_mode":4}"#;
        fs::write(&path, current).unwrap();
        assert_eq!(Settings::load_from(&path).output_mode, 4);
        assert_eq!(fs::read_to_string(&path).unwrap(), current);

        // 轉換後改選任何一項，重新載入都不再變更
        for chosen in [3, 4, 5, 6] {
            fs::write(&path, r#"{"output_mode":0}"#).unwrap();
            let mut settings = Settings::load_from(&path);
            settings.output_mode = chosen;
            settings.save_to(&path).unwrap();
            for _ in 0..2 {
                assert_eq!(Settings::load_from(&path).output_mode, chosen);
            }
        }

        // 缺少欄位、內容損壞與沒有設定檔時使用預設值
        for text in [r#"{"theme":1}"#, r#"{"version":1}"#, "{}", "not json"] {
            fs::write(&path, text).unwrap();
            assert_eq!(Settings::load_from(&path).output_mode, 3, "{text}");
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        assert!(!path.exists(), "沒有設定檔時不應建立");
        temp_dir::remove_empty_dir(&dir);
    }

    #[test]
    fn save_replaces_settings_and_cleans_up_after_failed_commit() {
        let dir =
            std::env::temp_dir().join(format!("pdfword-settings-test-{}", std::process::id()));
        fs::create_dir(&dir).expect("無法建立設定測試資料夾");
        let target = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.save_to(&target).expect("首次儲存設定應成功");
        settings.theme = 2;
        settings.save_to(&target).expect("再次儲存應取代設定檔");
        let loaded: Settings = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(loaded, settings);

        let blocked = dir.join("blocked.json");
        fs::create_dir(&blocked).unwrap();
        assert!(settings.save_to(&blocked).is_err());
        assert!(blocked.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "不應留下設定暫存檔");

        fs::remove_dir(blocked).unwrap();
        fs::remove_file(target).unwrap();
        temp_dir::remove_empty_dir(&dir);
    }
}
