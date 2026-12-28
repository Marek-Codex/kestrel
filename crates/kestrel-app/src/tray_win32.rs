//! Win32 window frame styling, system tray icon, popup menu, and foreground restore helpers.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BringWindowToTop, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics,
    IsIconic, IsWindowVisible, IsZoomed, LoadIconW, LoadImageW, SetForegroundWindow, SetWindowPos,
    ShowWindow, TrackPopupMenu, HICON, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDI_APPLICATION,
    IMAGE_ICON, LR_DEFAULTCOLOR, MF_STRING, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    WM_APP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOp {
    RestoreForeground,
    Hide,
    Minimize,
    ToggleMaximize,
}

pub fn execute_window_op_win32(hwnd: HWND, op: WindowOp) {
    match op {
        WindowOp::RestoreForeground => restore_window_foreground_win32(hwnd),
        WindowOp::Hide => unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        },
        WindowOp::Minimize => unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        },
        WindowOp::ToggleMaximize => unsafe {
            let zoomed = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
        },
    }
}

pub const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
pub const WM_TRAYICON: u32 = WM_APP + 1;
pub const WM_SHOW_STUDIO: u32 = WM_APP + 2;
pub const HOTKEY_RECENTER_ID: i32 = 1;
pub const HOTKEY_FREEZE_ID: i32 = 2;
pub const TRAY_ICON_ID: u32 = 1001;
pub const TRAY_CMD_OPEN: u32 = 1;
pub const TRAY_CMD_RECENTER: u32 = 2;
pub const TRAY_CMD_FREEZE: u32 = 3;
pub const TRAY_CMD_EXIT: u32 = 4;

pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub unsafe fn load_app_icon(hinst: HINSTANCE, small: bool) -> HICON {
    let (cx_metric, cy_metric) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    let cx = GetSystemMetrics(cx_metric);
    let cy = GetSystemMetrics(cy_metric);
    if let Ok(handle) = LoadImageW(
        hinst,
        PCWSTR(std::ptr::without_provenance::<u16>(1)),
        IMAGE_ICON,
        cx,
        cy,
        LR_DEFAULTCOLOR,
    ) {
        if !handle.0.is_null() {
            return HICON(handle.0);
        }
    }
    LoadIconW(hinst, PCWSTR(std::ptr::without_provenance::<u16>(1)))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default()
}

pub unsafe fn apply_dwm_smoke_frame(hwnd: HWND) {
    let dark: u32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const _ as *const _,
        4,
    );
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner as *const _ as *const _,
        std::mem::size_of_val(&corner) as u32,
    );
    let border_col: u32 = 0x0024201E;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border_col as *const _ as *const _,
        4,
    );
    let margins = MARGINS {
        cxLeftWidth: 1,
        cxRightWidth: 1,
        cyTopHeight: 1,
        cyBottomHeight: 1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
    );
}

pub fn add_tray_icon_win32(hwnd: HWND, warudo_managed: bool) -> bool {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: load_app_icon(GetModuleHandleW(None).unwrap_or_default().into(), true),
            ..Default::default()
        };
        let tip = wide(if warudo_managed {
            "Kestrel Tracker (Background) — Click to open Studio"
        } else {
            "Kestrel Studio — Click to open"
        });
        for (dst, &ch) in nid.szTip.iter_mut().zip(tip.iter()) {
            *dst = ch;
        }
        Shell_NotifyIconW(NIM_ADD, &nid).as_bool()
    }
}

pub fn remove_tray_icon_win32(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

pub fn restore_window_foreground_win32(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
        // Brief TOPMOST->NOTOPMOST toggle + BringWindowToTop breaks past Windows foreground
        // lock when waking from a background daemon via Warudo's localhost control socket.
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

pub unsafe fn popup_tray_menu_win32(hwnd: HWND) -> u32 {
    let Ok(menu) = CreatePopupMenu() else {
        return 0;
    };
    let s_open = wide("Open Kestrel Studio");
    let s_rec = wide("Recenter Pose (F8)");
    let s_frz = wide("Toggle Freeze / Privacy (F9)");
    let s_exit = wide("Exit Kestrel");
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_OPEN as usize,
        PCWSTR(s_open.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_RECENTER as usize,
        PCWSTR(s_rec.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_FREEZE as usize,
        PCWSTR(s_frz.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_EXIT as usize,
        PCWSTR(s_exit.as_ptr()),
    );

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    cmd.0 as u32
}
