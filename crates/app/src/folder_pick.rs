//! The OS folder picker beside the files folder field (G-166). Windows: the system dialog (rfd).
//! Linux: `zenity --file-selection --directory` when zenity is on PATH, as SockWorker does; without
//! it the button is not shown and the path is typed (zenity stays optional, as in SockWorker's
//! package).
//!
//! The picker blocks, so it runs on its own thread; the folder it gives waits here until the
//! settings window takes it in its next frame. Cancelled or failed: the field keeps its value.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::Context;

static OPEN: AtomicBool = AtomicBool::new(false);
static PICKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether this system has the picker (the [Browse…] button is shown only then).
pub fn available() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(not(windows))]
    {
        static ZENITY: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        ZENITY.get_or_init(|| find_on_path("zenity", std::env::var_os("PATH").as_deref())).is_some()
    }
}

/// The first file named `program` in the folders of `path_var` (PATH).
#[cfg_attr(windows, allow(dead_code))]
fn find_on_path(program: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path_var?)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

/// Whether a picker is open now (the button waits for it).
pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

/// The folder picked since the last call, if any.
pub fn take() -> Option<PathBuf> {
    PICKED.lock().ok()?.take()
}

/// Opens the picker at `start` (when it is a folder); one at a time.
pub fn open(ctx: &Context, title: String, start: Option<PathBuf>) {
    if !available() || OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let start = start.filter(|d| d.is_dir());
        if let (Some(dir), Ok(mut slot)) = (pick(&title, start), PICKED.lock()) {
            *slot = Some(dir);
        }
        OPEN.store(false, Ordering::SeqCst);
        ctx.request_repaint();
    });
}

#[cfg(windows)]
fn pick(title: &str, start: Option<PathBuf>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

/// zenity's answer: exit 0 and a folder on stdout = chosen; anything else (1 = cancelled) = none.
#[cfg(not(windows))]
fn pick(title: &str, start: Option<PathBuf>) -> Option<PathBuf> {
    let mut cmd = std::process::Command::new("zenity");
    cmd.arg("--file-selection").arg("--directory").arg(format!("--title={title}"));
    if let Some(dir) = start {
        // A trailing slash opens the folder itself rather than selecting it in its parent.
        let mut arg = std::ffi::OsString::from("--filename=");
        arg.push(dir.join(""));
        cmd.arg(arg);
    }
    let out = cmd.output().ok()?;
    chosen(out.status.code(), &out.stdout)
}

/// The folder zenity printed, when it ended with 0.
#[cfg_attr(windows, allow(dead_code))]
fn chosen(code: Option<i32>, stdout: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(stdout);
    let path = text.trim_end_matches(['\n', '\r']);
    (code == Some(0) && !path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zenity_answers_and_path_search() {
        assert_eq!(chosen(Some(0), b"/srv/fw\n"), Some(PathBuf::from("/srv/fw")));
        assert_eq!(chosen(Some(1), b""), None, "cancelled");
        assert_eq!(chosen(Some(0), b"\n"), None);
        assert_eq!(chosen(None, b"/x\n"), None, "ended by a signal");
        let dir = std::env::temp_dir().join(format!("acsworker-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("zenity"), "").unwrap();
        let path = std::env::join_paths([std::path::Path::new("/nonexistent"), &dir]).unwrap();
        assert_eq!(find_on_path("zenity", Some(&path)), Some(dir.join("zenity")));
        assert_eq!(find_on_path("kdialog", Some(&path)), None);
        assert_eq!(find_on_path("zenity", None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
