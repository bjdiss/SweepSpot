//! Non-blocking native file dialogs integrated with Slint's event loop.
//!
//! Calling synchronous `rfd::FileDialog::{pick_file,save_file}` directly inside a Slint/winit
//! callback on Windows re-enters Win32's modal message loop while `winit`'s `EventLoopRunner`
//! is still borrowed (`should_buffer() == true`). That makes `winit`'s `WM_PAINT` handler
//! immediately re-arm `RDW_INTERNALPAINT` on every paint tick in an infinite spin-loop,
//! starving lower-priority `WM_TIMER` messages on the STA thread that Windows Explorer's
//! `IFileDialog` relies on to finish enumerating subfolders and clear its search progress bar.
//!
//! Running `rfd::AsyncFileDialog` via `slint::spawn_local` returns from the winit callback
//! immediately (restoring `should_buffer() == false`) and hosts the Win32 `IFileDialog` on its
//! own clean STA thread, while still anchoring it to the app window via `set_parent`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use rfd::AsyncFileDialog;
use slint::ComponentHandle;

use crate::AppWindow;

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

struct DialogGuard;

impl DialogGuard {
    fn try_acquire() -> Option<Self> {
        DIALOG_OPEN.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Self)
    }
}

impl Drop for DialogGuard {
    fn drop(&mut self) {
        DIALOG_OPEN.store(false, Ordering::Release);
    }
}

fn build_dialog(ui: &AppWindow, configure: impl FnOnce(AsyncFileDialog) -> AsyncFileDialog) -> AsyncFileDialog {
    let handle = ui.window().window_handle();
    configure(AsyncFileDialog::new().set_parent(&handle))
}

/// Append `ext` (without leading dot) when the user omitted an extension (common on Linux GTK/portal).
pub fn ensure_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_none() && !ext.is_empty() {
        path.set_extension(ext);
    }
    path
}

/// Show a native Save File dialog without blocking the Slint/winit event loop.
///
/// No `RefCell` or `Mutex` guards may be held when calling this; `on_picked` runs back on the
/// UI thread only when the user confirms a path.
pub fn save_file(
    ui: &AppWindow,
    configure: impl FnOnce(AsyncFileDialog) -> AsyncFileDialog,
    on_picked: impl FnOnce(AppWindow, PathBuf) + 'static,
) {
    let Some(guard) = DialogGuard::try_acquire() else { return };
    let dialog = build_dialog(ui, configure);
    let weak = ui.as_weak();
    let spawn_res = slint::spawn_local(async move {
        let _guard = guard;
        let picked = dialog.save_file().await.map(|h| h.path().to_path_buf());
        if let (Some(ui), Some(path)) = (weak.upgrade(), picked) {
            on_picked(ui, path);
        }
    });
    if spawn_res.is_err() {
        // Guard drops automatically here if no event loop is active.
    }
}

/// Show a native Open File dialog without blocking the Slint/winit event loop.
///
/// No `RefCell` or `Mutex` guards may be held when calling this; `on_picked` runs back on the
/// UI thread only when the user chooses a file.
pub fn pick_file(
    ui: &AppWindow,
    configure: impl FnOnce(AsyncFileDialog) -> AsyncFileDialog,
    on_picked: impl FnOnce(AppWindow, PathBuf) + 'static,
) {
    let Some(guard) = DialogGuard::try_acquire() else { return };
    let dialog = build_dialog(ui, configure);
    let weak = ui.as_weak();
    let spawn_res = slint::spawn_local(async move {
        let _guard = guard;
        let picked = dialog.pick_file().await.map(|h| h.path().to_path_buf());
        if let (Some(ui), Some(path)) = (weak.upgrade(), picked) {
            on_picked(ui, path);
        }
    });
    if spawn_res.is_err() {
        // Guard drops automatically here if no event loop is active.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_guard_prevents_concurrent_dialogs_and_releases_on_drop() {
        let g1 = DialogGuard::try_acquire().expect("first acquire succeeds");
        assert!(DialogGuard::try_acquire().is_none(), "second concurrent acquire is blocked");
        drop(g1);
        let g2 = DialogGuard::try_acquire().expect("acquire succeeds after drop");
        drop(g2);
    }

    #[test]
    fn ensure_extension_appends_only_when_missing() {
        assert_eq!(ensure_extension(PathBuf::from("/tmp/my-room"), "sphroom"), PathBuf::from("/tmp/my-room.sphroom"));
        assert_eq!(
            ensure_extension(PathBuf::from("/tmp/my-room.sphroom"), "sphroom"),
            PathBuf::from("/tmp/my-room.sphroom")
        );
        assert_eq!(ensure_extension(PathBuf::from("/tmp/my-room.json"), "sphroom"), PathBuf::from("/tmp/my-room.json"));
    }
}
