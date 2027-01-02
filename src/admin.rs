use super::*;
use anyhow::{Result, ensure};
use std::ffi::OsString;
use std::path::Path;
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{
            Shell::{IsUserAnAdmin, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, w},
};

pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

// ShellExecuteW accepts a command line. Double trailing backslashes before
// the closing quote so a drive root like C:\ survives Windows argument parsing.
fn root_argument(path: &Path) -> Result<OsString> {
    let bytes = path.as_os_str().as_encoded_bytes();
    ensure!(
        path.is_absolute() && !bytes.contains(&b'"') && !bytes.contains(&0),
        "Invalid scan path"
    );
    let mut arg = OsString::from("\"");
    arg.push(path);
    for _ in bytes.iter().rev().take_while(|&&b| b == b'\\') {
        arg.push("\\");
    }
    arg.push("\"");
    Ok(arg)
}

fn launch(root: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(root_argument(root)?.as_os_str());
    let dir = HSTRING::from(exe.parent().unwrap().as_os_str());
    // Only launch our own binary and pass a single directory. UAC remains
    // controlled by Windows. Keep the current window if the launch fails.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = ShellExecuteW(None, w!("runas"), &file, &params, &dir, SW_SHOWNORMAL);
        CoUninitialize();
        ensure!(
            result.0 as isize > 32,
            "Administrator restart cancelled or denied"
        );
    }
    Ok(())
}

impl Tree {
    pub fn restart_as_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.elevated
            || self.deleting.is_some()
            || self.restarting
            || self.scanning
            || self.refreshing
            || self.confirmation.is_some()
        {
            return;
        }
        if crate::indexing::busy() {
            self.notice = Some("Wait for the current disk operation to finish.".into());
            cx.notify();
            return;
        }
        self.menu = None;
        self.restarting = true;
        cx.notify();
        let root = self.root.clone();
        let task = std::thread::spawn(move || launch(&root));
        cx.spawn_in(window, async move |this, cx| {
            while !task.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
            let result = task
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Administrator restart failed")));
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.restarting = false;
                    match result {
                        Ok(()) => {
                            this.session.store(true, Relaxed);
                            this.progress.cancel.store(true, Relaxed);
                            this.search_token.store(true, Relaxed);
                            window.remove_window();
                        }
                        Err(e) => {
                            this.notice = Some(e.to_string());
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::root_argument;
    use std::path::Path;
    #[test]
    fn elevation_only_forwards_one_path() {
        assert_eq!(root_argument(Path::new("C:\\")).unwrap(), "\"C:\\\\\"");
        assert_eq!(
            root_argument(Path::new(r"C:\Shared data\ảnh & nhạc")).unwrap(),
            "\"C:\\Shared data\\ảnh & nhạc\""
        );
        assert!(root_argument(Path::new("C:\\a\" b")).is_err());
        assert!(root_argument(Path::new("relative")).is_err());
    }
}
