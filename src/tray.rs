//! Tray integration belongs to the unelevated window only. No service or
//! scheduled task. The Windows sign-in entry is strictly opt-in.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null;
use windows_registry::CURRENT_USER;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const KEY: &str = "TreeStorageExplorer";
const PROP: *const u16 = w!("Tree.StorageExplorer.Tray.1");
const EXITING: *const u16 = w!("Tree.StorageExplorer.Exiting.1");
const CALLBACK: u32 = WM_APP + 0x4a3;
const OPEN: u32 = WM_APP + 0x4a4;
const EXIT: u32 = WM_APP + 0x4a5;

pub fn startup() -> bool {
    CURRENT_USER
        .open(RUN)
        .and_then(|k| k.get_string(KEY))
        .is_ok()
}

pub fn set_startup(on: bool) -> anyhow::Result<()> {
    if on {
        let exe = std::env::current_exe()?;
        let value = format!(
            r#""{}" --tray"#,
            exe.to_str()
                .ok_or_else(|| anyhow::anyhow!("Invalid executable path"))?
        );
        anyhow::ensure!(
            value.encode_utf16().count() < 260,
            "Path is too long for Windows startup"
        );
        CURRENT_USER.create(RUN)?.set_string(KEY, value)?;
    } else if startup() {
        CURRENT_USER.create(RUN)?.remove_value(KEY)?;
    }
    Ok(())
}

fn handle(window: &gpui::Window) -> Option<HWND> {
    let RawWindowHandle::Win32(w) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(w.hwnd.get() as HWND)
}

fn icon(hwnd: HWND, action: u32) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: CALLBACK,
            // MAKEINTRESOURCEW(1), the icon resource from assets/tree.rc.
            hIcon: LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1)),
            ..Default::default()
        };
        for (dest, ch) in data
            .szTip
            .iter_mut()
            .zip("Tree · Disk usage".encode_utf16())
        {
            *dest = ch;
        }
        Shell_NotifyIconW(action, &data) != 0
    }
}

fn show(hwnd: HWND) {
    unsafe {
        ShowWindow(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(hwnd);
    }
}

unsafe extern "system" fn find(hwnd: HWND, out: LPARAM) -> i32 {
    unsafe {
        if !GetPropW(hwnd, PROP).is_null() {
            *(out as *mut HWND) = hwnd;
            return 0;
        }
    }
    1
}

pub fn reopen(background: bool) -> bool {
    let mut target: HWND = std::ptr::null_mut();
    unsafe {
        // EnumWindows calls find synchronously while target remains live.
        EnumWindows(Some(find), (&mut target as *mut HWND) as LPARAM);
        !target.is_null() && (background || PostMessageW(target, OPEN, 0, 0) != 0)
    }
}

pub fn hide(window: &gpui::Window) -> bool {
    if let Some(hwnd) = handle(window) {
        unsafe {
            if !GetPropW(hwnd, PROP).is_null() && GetPropW(hwnd, EXITING).is_null() {
                ShowWindow(hwnd, SW_HIDE);
                return true;
            }
        }
    }
    false
}

fn uninstall(hwnd: HWND) {
    unsafe {
        RemovePropW(hwnd, PROP);
        RemovePropW(hwnd, EXITING);
        icon(hwnd, NIM_DELETE);
        RemoveWindowSubclass(hwnd, Some(callback), 1);
    }
}

pub fn configure(window: &gpui::Window, enabled: bool) -> bool {
    let Some(hwnd) = handle(window) else {
        return false;
    };
    unsafe {
        if !enabled {
            uninstall(hwnd);
            return true;
        }
        if !GetPropW(hwnd, PROP).is_null() {
            return true;
        }
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if SetWindowSubclass(hwnd, Some(callback), 1, created as usize) == 0 {
            return false;
        }
        if !icon(hwnd, NIM_ADD) || SetPropW(hwnd, PROP, hwnd) == 0 {
            uninstall(hwnd);
            return false;
        }
    }
    true
}

// This subclass runs on the same UI thread as GPUI. Leave all normal messages
// (including the exit menu's WM_CLOSE) to the original window procedure.
unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    created: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCDESTROY => uninstall(hwnd),
            OPEN => {
                show(hwnd);
                return 0;
            }
            EXIT => {
                SetPropW(hwnd, EXITING, hwnd);
                let result = DefSubclassProc(hwnd, WM_CLOSE, 0, 0);
                if IsWindow(hwnd) != 0 {
                    RemovePropW(hwnd, EXITING);
                }
                return result;
            }
            CALLBACK => {
                match lp as u32 {
                    WM_LBUTTONUP => show(hwnd),
                    WM_RBUTTONUP => {
                        let menu = CreatePopupMenu();
                        if menu.is_null() {
                            return 0;
                        }
                        AppendMenuW(menu, MF_STRING, 1, w!("Open Tree"));
                        AppendMenuW(menu, MF_STRING, 2, w!("Exit Tree"));
                        let mut p = POINT::default();
                        GetCursorPos(&mut p);
                        SetForegroundWindow(hwnd);
                        let command = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            p.x,
                            p.y,
                            0,
                            hwnd,
                            null(),
                        );
                        DestroyMenu(menu);
                        match command {
                            1 => show(hwnd),
                            2 => {
                                show(hwnd);
                                PostMessageW(hwnd, EXIT, 0, 0);
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                return 0;
            }
            _ if created != 0 && msg as usize == created && !icon(hwnd, NIM_ADD) => {
                show(hwnd);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}
