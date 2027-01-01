//! The files a person copied in the file manager, as paths: the chat attaches them on paste, where the webview's paste
//! event only has names or nothing.

/// Absolute paths of the files on the clipboard; empty when there are none. Sync: GTK reads on the main thread.
#[tauri::command]
pub fn clipboard_files() -> Vec<String> {
    read()
}

/// The same read a terminal paste makes.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn read() -> Vec<String> {
    match crate::term::read_clipboard() {
        atlas_term::input::Clipboard::Files(files) => files,
        _ => Vec::new(),
    }
}

/// Explorer's copy (`CF_HDROP`). A clipboard another program holds open reads as empty.
#[cfg(windows)]
fn read() -> Vec<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP: u32 = 15;
    // SAFETY: the clipboard is open from `OpenClipboard` to `CloseClipboard`, the handle of `CF_HDROP` is an `HDROP`
    // that stays valid in between, and `DragQueryFileW` writes no more than the buffer it is given.
    unsafe {
        if OpenClipboard(None).is_err() {
            return Vec::new();
        }
        let files = GetClipboardData(CF_HDROP).map_or_else(
            |_| Vec::new(),
            |handle| {
                let drop = HDROP(handle.0);
                (0..DragQueryFileW(drop, u32::MAX, None))
                    .map(|i| {
                        let mut path = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                        let len = DragQueryFileW(drop, i, Some(&mut path)) as usize;
                        String::from_utf16_lossy(&path[..len])
                    })
                    .collect()
            },
        );
        let _ = CloseClipboard();
        files
    }
}
