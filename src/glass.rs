//! Windows 11 毛玻璃（Acrylic）背景：判斷系統是否允許，並套用到主視窗。

use slint::winit_030::winit;
use std::cell::Cell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_SYSTEMBACKDROP_TYPE,
    DwmEnableBlurBehindWindow, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateRectRgn, DIB_RGB_COLORS, DeleteObject, GetWindowDC,
    RGBQUAD, ReleaseDC, SRCPAINT, StretchDIBits,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMenuBarInfo, GetWindowRect, MENUBARINFO, OBJID_MENU, SPI_GETHIGHCONTRAST,
    SystemParametersInfoW, WM_NCACTIVATE, WM_NCPAINT, WM_SETTINGCHANGE,
};
use windows_sys::core::PCWSTR;
use windows_sys::w;
use winit::platform::windows::{BackdropType, Color, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// 依使用者開關與系統狀態套用或移除毛玻璃，回傳毛玻璃是否真的生效。
///
/// 回傳 `false` 時，介面必須使用不透明底色。
pub(crate) fn apply(window: &Window, wanted: bool) -> bool {
    let allowed = wanted && transparency_enabled() && !high_contrast();
    window.set_system_backdrop(if allowed {
        BackdropType::TransientWindow
    } else {
        BackdropType::Auto
    });
    // winit 不回報設定失敗，因此讀回確認；不支援的 Windows 版本會讀取失敗
    allowed
        && hwnd(window).is_some_and(|hwnd| {
            backdrop(hwnd) == Some(BackdropType::TransientWindow as i32) && enable_alpha(hwnd)
        })
}

/// 深色介面使用固定顏色的標題列，淺色介面還原系統預設。
///
/// 程式啟動時 DWM 不一定會依深色屬性重繪標題列；毛玻璃後方是亮色視窗時，白字的對比也不足 4.5:1。
pub(crate) fn set_caption(window: &Window, dark: bool) {
    // 未改過時不可寫入預設值，否則 DWM 會固定當下的顏色，不再跟隨深淺色
    if CUSTOM_CAPTION.replace(dark) == dark {
        return;
    }
    let (background, text) = if dark {
        (
            Color::from_rgb(0x20, 0x20, 0x20),
            Color::from_rgb(0xff, 0xff, 0xff),
        )
    } else {
        (Color::SYSTEM_DEFAULT, Color::SYSTEM_DEFAULT)
    };
    window.set_title_background_color(Some(background));
    window.set_title_text_color(text);
}

thread_local! {
    /// 標題列目前是否使用深色的固定顏色。
    static CUSTOM_CAPTION: Cell<bool> = const { Cell::new(false) };
}

/// Windows 要求繪製選單列及其項目的訊息，沒有列在官方文件，muda 也使用相同的編號。
///
/// 編號若有變動，只會使選單列在毛玻璃下偏亮，不影響操作。
const WM_UAHDRAWMENU: u32 = 0x0091;
const WM_UAHDRAWMENUITEM: u32 = 0x0092;

/// 系統的透明效果、高對比、色彩設定改變時，在介面執行緒呼叫 `on_change`。
///
/// 同時讓原生選單列在毛玻璃下保持不透明。
pub(crate) fn watch(window: &Window, on_change: fn()) {
    if let Some(hwnd) = hwnd(window) {
        // SAFETY: `hwnd` 是本執行緒的有效視窗；`on_change` 是函式指標，永遠有效。
        unsafe { SetWindowSubclass(hwnd, Some(on_message), 1, on_change as usize) };
    }
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    on_change: usize,
) -> LRESULT {
    if message == WM_SETTINGCHANGE {
        // SAFETY: `on_change` 是 `watch` 傳入的 `fn()`。
        let on_change = unsafe { std::mem::transmute::<usize, fn()>(on_change) };
        // 等這則訊息處理完再更新，避免在視窗程序內重入
        let _ = slint::invoke_from_event_loop(on_change);
    }
    // SAFETY: 原樣轉交系統傳入的參數。
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if matches!(
        message,
        WM_NCPAINT | WM_NCACTIVATE | WM_UAHDRAWMENU | WM_UAHDRAWMENUITEM
    ) {
        make_menu_bar_opaque(hwnd);
    }
    result
}

/// 將選單列的透明度設為不透明，不改變顏色。
///
/// 選單列由 GDI 繪製，透明度為 0。毛玻璃生效時 DWM 會把它疊加在背景上，深色選單因此過亮而看不清楚。
fn make_menu_bar_opaque(hwnd: HWND) {
    // SAFETY: 全為零的 `MENUBARINFO` 是有效的初始值。
    let mut info: MENUBARINFO = unsafe { zeroed() };
    info.cbSize = size_of::<MENUBARINFO>() as u32;
    let mut window = RECT::default();
    // SAFETY: `info` 在呼叫期間有效，`cbSize` 已填入。
    let has_bar = unsafe { GetMenuBarInfo(hwnd, OBJID_MENU, 0, &raw mut info) } != 0;
    // SAFETY: `window` 在呼叫期間有效。
    let has_window = unsafe { GetWindowRect(hwnd, &raw mut window) } != 0;
    if !has_bar || !has_window {
        return;
    }
    let bar = info.rcBar;
    // 黑色、不透明的單一像素。與畫面做 OR 運算時只改變透明度
    let pixel = 0xff00_0000_u32;
    let bitmap = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 1,
            biHeight: 1,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        bmiColors: [RGBQUAD::default()],
    };
    // SAFETY: `hwnd` 是本執行緒的有效視窗。
    let dc = unsafe { GetWindowDC(hwnd) };
    if dc.is_null() {
        return;
    }
    // SAFETY: `dc` 有效，點陣圖資料與標頭相符。
    unsafe {
        StretchDIBits(
            dc,
            bar.left - window.left,
            bar.top - window.top,
            bar.right - bar.left,
            // 選單列與工作區之間另有一條一像素的分隔線
            bar.bottom - bar.top + 1,
            0,
            0,
            1,
            1,
            (&raw const pixel).cast::<c_void>(),
            &raw const bitmap,
            DIB_RGB_COLORS,
            SRCPAINT,
        )
    };
    // SAFETY: `dc` 由上方的 `GetWindowDC` 取得，之後不再使用。
    unsafe { ReleaseDC(hwnd, dc) };
}

fn hwnd(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

fn backdrop(hwnd: HWND) -> Option<i32> {
    let mut value = 0_i32;
    // SAFETY: 緩衝區是有效的 i32，長度相符。
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&raw mut value).cast::<c_void>(),
            size_of::<i32>() as u32,
        )
    };
    (result >= 0).then_some(value)
}

/// 讓 DWM 採用視窗內容的透明度。
///
/// Slint 在有原生選單列時建立不透明視窗，因此在此補上 winit 對透明視窗所做的設定。
fn enable_alpha(hwnd: HWND) -> bool {
    // SAFETY: 沒有前置條件；空區域表示不另加模糊。
    let region = unsafe { CreateRectRgn(0, 0, -1, -1) };
    let blur = DWM_BLURBEHIND {
        dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
        fEnable: 1,
        hRgnBlur: region,
        fTransitionOnMaximized: 0,
    };
    // SAFETY: `blur` 在呼叫期間有效。
    let result = unsafe { DwmEnableBlurBehindWindow(hwnd, &raw const blur) };
    // SAFETY: `region` 由本函式建立，DWM 不取得擁有權。
    unsafe { DeleteObject(region) };
    result >= 0
}

/// 設定 > 個人化 > 色彩 > 透明效果。讀不到時採系統預設值（開啟）。
fn transparency_enabled() -> bool {
    personalize_enabled(w!("EnableTransparency"))
}

/// 系統的應用程式模式是否為深色。高對比時與 winit 相同，視為淺色。
pub(crate) fn system_dark() -> bool {
    !personalize_enabled(w!("AppsUseLightTheme")) && !high_contrast()
}

/// 讀取個人化設定中的開關。`name` 必須以 NUL 結尾；讀不到時視為開啟，與系統預設值相同。
fn personalize_enabled(name: PCWSTR) -> bool {
    let mut value = 1_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `name` 只由本模組以 `w!` 傳入，以 NUL 結尾；`value` 與 `size` 是相符的有效緩衝區。
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast::<c_void>(),
            &raw mut size,
        )
    };
    result != ERROR_SUCCESS || value != 0
}

fn high_contrast() -> bool {
    let size = size_of::<HIGHCONTRASTW>() as u32;
    let mut info = HIGHCONTRASTW {
        cbSize: size,
        dwFlags: 0,
        lpszDefaultScheme: null_mut(),
    };
    // SAFETY: `info` 是有效緩衝區，`cbSize` 已填入。
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            (&raw mut info).cast::<c_void>(),
            0,
        )
    };
    ok != 0 && info.dwFlags & HCF_HIGHCONTRASTON != 0
}
