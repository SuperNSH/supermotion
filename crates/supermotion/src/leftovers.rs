use std::{
    path::Path,
    time::{Duration, SystemTime},
};

pub(crate) const SEGMENTS_PREFIX: &str = ".nsh-segments-";

// why: a process id means nothing to another machine or container sharing the folder, whose render keeps writing.
const UNTOUCHED: Duration = Duration::from_secs(60);

pub(crate) fn sweep(output: &Path) {
    let folder = output.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Some(stem) = output.file_stem().and_then(|stem| stem.to_str()) else { return };
    let extension = output.extension().and_then(|extension| extension.to_str());
    let extension = extension.map_or_else(String::new, |extension| format!(".{extension}"));
    let prefix = format!("{stem}.partial-");
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let owner = if let Some(rest) = name.strip_prefix(SEGMENTS_PREFIX) {
            rest.split_once('-').and_then(|(pid, _)| number(pid))
        } else {
            let marked = name.strip_prefix(&prefix).and_then(|rest| rest.strip_suffix(&extension));
            marked.and_then(|mark| match mark.split_once('-') {
                Some((pid, counter)) => number(counter).and(number(pid)),
                None => number(mark),
            })
        };
        let path = entry.path();
        let Some(pid) = owner.filter(|&pid| !running(pid)) else { continue };
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let is_dir = meta.is_dir();
        if !untouched(&path, &meta, is_dir) {
            continue;
        }
        let removed = if is_dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        match removed {
            Ok(()) => log::info!(
                target: nsh_media::USER_LOG_TARGET,
                "removed {}, left by a render that was stopped (process {pid})",
                path.display()
            ),
            Err(error) => log::debug!("leaving {}: {error}", path.display()),
        }
    }
}

fn number(text: &str) -> Option<u32> {
    text.bytes().all(|byte| byte.is_ascii_digit()).then(|| text.parse().ok()).flatten()
}

fn untouched(path: &Path, meta: &std::fs::Metadata, is_dir: bool) -> bool {
    let modified = |path: &Path| std::fs::symlink_metadata(path).and_then(|found| found.modified()).ok();
    let newest = if is_dir {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .try_fold(meta.modified().ok().unwrap_or(SystemTime::UNIX_EPOCH), |newest, child| {
                modified(&child).map(|found| newest.max(found))
            })
    } else {
        meta.modified().ok()
    };
    newest.and_then(|newest| newest.elapsed().ok()).is_some_and(|age| age >= UNTOUCHED)
}

#[cfg(unix)]
fn running(pid: u32) -> bool {
    let Some(pid) = i32::try_from(pid).ok().filter(|&pid| pid > 0) else { return true };
    // SAFETY: signal 0 only asks whether the process exists.
    let found = unsafe { libc::kill(pid, 0) };
    found == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(windows)]
fn running(pid: u32) -> bool {
    use std::ffi::c_void;

    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const INVALID_PARAMETER: i32 = 87;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    // SAFETY: the handle is checked before use and closed once, and `code` outlives its call.
    unsafe {
        let process = OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return std::io::Error::last_os_error().raw_os_error() != Some(INVALID_PARAMETER);
        }
        let mut code = 0;
        let asked = GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        asked == 0 || code == STILL_ACTIVE
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::File, path::PathBuf, process::Command};

    use super::*;

    fn gone() -> u32 {
        let mut child = Command::new(std::env::current_exe().expect("this program"))
            .args(["--list", "--exact", "no such test"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("starts");
        child.wait().expect("ends");
        child.id()
    }

    fn age(path: &Path) {
        let old = SystemTime::now() - UNTOUCHED * 2;
        let mut options = File::options();
        #[cfg(unix)]
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;

            const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            options.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
        }
        options.open(path).and_then(|file| file.set_modified(old)).expect("sets the time");
    }

    #[test]
    fn only_old_files_of_ended_renders_of_the_same_output_are_removed() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (gone, own) = (gone(), std::process::id());
        let file = |name: String, old: bool| -> PathBuf {
            let path = dir.path().join(name);
            std::fs::write(&path, "x").expect("writes");
            if old {
                age(&path);
            }
            path
        };
        let left = [file(format!("draft.partial-{gone}.mp4"), true), file(format!("draft.partial-{gone}-1.mp4"), true)];
        let segments = dir.path().join(format!("{SEGMENTS_PREFIX}{gone}-abc"));
        std::fs::create_dir(&segments).expect("creates");
        std::fs::write(segments.join("0.mp4"), "x").expect("writes");
        age(&segments.join("0.mp4"));
        age(&segments);
        let kept = [
            file(format!("draft.partial-{own}.mp4"), true),
            file(format!("draft.partial-{gone}-2.mp4"), false),
            file(format!("other.partial-{gone}.mp4"), true),
            file(format!("draft.partial-{gone}.webm"), true),
            file("draft.partial-notes.mp4".to_owned(), true),
            file("draft.mp4".to_owned(), true),
        ];
        sweep(&dir.path().join("draft.mp4"));
        assert!(left.iter().all(|path| !path.exists()), "{left:?}");
        assert!(!segments.exists());
        assert!(kept.iter().all(|path| path.exists()), "{kept:?}");
    }
}
