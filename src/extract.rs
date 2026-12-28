//! 讀取來源檔案，以及無法轉換的原因。

use crate::output::Format;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug)]
pub enum ExtractError {
    /// 因檔案的保護設定而沒有轉換。
    Protected(Protection),
    Cancelled,
    Other(String),
}

/// 沒有轉換受保護檔案的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// 需要密碼才能開啟，而且沒有輸入密碼。
    PasswordRequired,
    /// 需要密碼才能開啟，輸入的密碼不正確。
    IncorrectPassword,
    /// 不支援的加密方式，例如公開金鑰或自訂的安全處理程式。
    UnsupportedEncryption,
    /// 檔案權限禁止複製內容。
    CopyingProhibited,
    /// 不需密碼就能開啟但禁止複製內容，輸入的密碼沒有解除限制。
    PasswordRejected,
}

impl Protection {
    /// 給使用者看的說明，指出無法轉成的格式。
    #[must_use]
    pub fn message(self, format: Format) -> String {
        match self {
            Self::CopyingProhibited => {
                format!("檔案的權限設定禁止複製內容，不允許轉成 {format}。輸入擁有者密碼才能轉換")
            }
            Self::PasswordRequired
            | Self::IncorrectPassword
            | Self::UnsupportedEncryption
            | Self::PasswordRejected => self.to_string(),
        }
    }
}

impl std::fmt::Display for Protection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PasswordRequired => "PDF 需要密碼才能開啟",
            Self::IncorrectPassword => "密碼不正確",
            Self::UnsupportedEncryption => "PDF 使用不支援的加密方式，無法轉換",
            Self::CopyingProhibited => "檔案的權限設定禁止複製內容，輸入擁有者密碼才能轉換",
            Self::PasswordRejected => "密碼不正確，或檔案禁止複製",
        })
    }
}

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Protected(protection) => protection.fmt(f),
            Self::Cancelled => write!(f, "已取消"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ExtractError {}

pub(crate) fn read_source(path: &Path) -> Result<Vec<u8>, ExtractError> {
    let read_error = |error| ExtractError::Other(format!("無法讀取檔案：{error}"));
    let mut file = File::open(path).map_err(read_error)?;
    let metadata = file.metadata().map_err(read_error)?;
    if !metadata.is_file() {
        return Err(ExtractError::Other("來源必須是一般 PDF 檔案".into()));
    }
    let too_large = || ExtractError::Other("PDF 超過 128 MiB 讀取上限".into());
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    // 檔案在查詢大小後仍可能增加，從同一個控制代碼限制實際讀取量。
    let mut source = Vec::new();
    file.by_ref()
        .take(MAX_SOURCE_BYTES)
        .read_to_end(&mut source)
        .map_err(read_error)?;
    if file.read(&mut [0]).map_err(read_error)? != 0 {
        return Err(too_large());
    }
    Ok(source)
}
