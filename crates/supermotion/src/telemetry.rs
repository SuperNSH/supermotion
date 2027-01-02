mod machine;
mod usage;

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use crate::{Error, remote};

const ENDPOINT: &str = "https://ping.supermotion.fyi/v1/launch";
const ENDPOINT_VAR: &str = "SUPERMOTION_TELEMETRY_URL";
const SENDER_ARG: &str = "__send-launch-ping";
const UNCOUNTED_COMMANDS: [&str; 3] = ["telemetry", "studio-host", "preview-3d"];
const SEND_TIMEOUT: Duration = Duration::from_secs(3);
const SENDER_LIFETIME: Duration = Duration::from_secs(4);

pub fn is_sender() -> bool {
    std::env::args_os().nth(1).is_some_and(|arg| arg == SENDER_ARG)
}

pub fn launched() {
    let counted = std::env::args_os().nth(1).is_none_or(|arg| !UNCOUNTED_COMMANDS.iter().any(|name| arg == *name));
    if counted && off_reason().is_none() {
        let _ = spawn_sender(&crate::cli::command_name(std::env::args_os().nth(1).as_deref()));
    }
}

pub fn send() {
    if off_reason().is_some() {
        return;
    }
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = post();
        let _ = done.send(());
    });
    if finished.recv_timeout(SENDER_LIFETIME).is_err() {
        // why: returning from main would run exit handlers under the still-running sender thread.
        #[cfg(unix)]
        // SAFETY: _exit only ends this detached process.
        unsafe {
            libc::_exit(0)
        };
    }
}

pub(crate) fn off_reason() -> Option<&'static str> {
    off_reason_from(|name| std::env::var_os(name), saved_off())
}

pub(crate) fn save(on: bool) -> Result<(), Error> {
    let marker = off_marker()
        .ok_or_else(|| Error::invalid("no home folder to save the setting in; set SUPERMOTION_TELEMETRY=0 instead"))?;
    let saved = if on {
        match std::fs::remove_file(&marker) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    } else {
        marker.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&marker, ""))
    };
    saved.map_err(|error| Error::io(format!("saving the telemetry setting in {}", marker.display()), error))
}

fn off_reason_from(var: impl Fn(&str) -> Option<OsString>, saved_off: bool) -> Option<&'static str> {
    let var = |name: &str| var(name).filter(|value| !value.is_empty());
    if var("SUPERMOTION_TELEMETRY").is_some_and(|value| is_no(&value)) {
        return Some("SUPERMOTION_TELEMETRY is set to off");
    }
    if var("DO_NOT_TRACK").is_some_and(|value| !is_no(&value)) {
        return Some("DO_NOT_TRACK is set");
    }
    if saved_off {
        return Some("it was turned off with `supermotion telemetry off`");
    }
    if var("CI").is_some() {
        return Some("CI is set");
    }
    // why: cargo sets CARGO_MANIFEST_DIR for everything `cargo test` and `cargo run` start, release builds included.
    let from_source = cfg!(debug_assertions) || var("CARGO_MANIFEST_DIR").is_some();
    if from_source && var(ENDPOINT_VAR).is_none() {
        return Some("this is a development build");
    }
    None
}

fn is_no(value: &OsStr) -> bool {
    value.to_str().is_some_and(|text| ["0", "false", "off", "no"].iter().any(|no| text.trim().eq_ignore_ascii_case(no)))
}

fn saved_off() -> bool {
    off_marker().is_some_and(|marker| marker.try_exists().unwrap_or(true))
}

fn off_marker() -> Option<PathBuf> {
    config_folder().map(|folder| folder.join("telemetry-off"))
}

fn config_folder() -> Option<PathBuf> {
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let config = if cfg!(windows) {
        folder("APPDATA")
    } else {
        folder("XDG_CONFIG_HOME").or_else(|| folder("HOME").map(|home| home.join(".config")))
    };
    config.map(|config| config.join("supermotion"))
}

#[cfg(unix)]
fn spawn_sender(command: &str) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut sender = Command::new(std::env::current_exe()?)
        .args([SENDER_ARG, command])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // why: a long command such as `mcp` would keep the ended sender as a zombie until something waits for it.
    std::thread::Builder::new().spawn(move || sender.wait())?;
    Ok(())
}

// why: std starts a child with every inheritable handle, so a program reading our output would wait for the sender too.
#[cfg(windows)]
fn spawn_sender(command: &str) -> std::io::Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
        STARTUPINFOW,
    };
    use windows::core::{HSTRING, PWSTR};

    let program = HSTRING::from(std::env::current_exe()?.as_os_str());
    let folder = HSTRING::from(std::env::temp_dir().as_os_str());
    let mut line: Vec<u16> = format!("supermotion {SENDER_ARG} {command}").encode_utf16().chain([0]).collect();
    let startup =
        STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() };
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: the strings end in NUL, the command line is writable, and both structs outlive the call.
    unsafe {
        CreateProcessW(
            &program,
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            None,
            &folder,
            &startup,
            &mut started,
        )?;
    }
    // SAFETY: the call succeeded, so both handles are open and owned here.
    unsafe {
        let _ = CloseHandle(started.hProcess);
        let _ = CloseHandle(started.hThread);
    }
    Ok(())
}

fn post() -> Result<(), ureq::Error> {
    let endpoint = match std::env::var_os(ENDPOINT_VAR).filter(|url| !url.is_empty()) {
        // why: an override that is not UTF-8 must not fall back to the real endpoint.
        Some(url) => match url.into_string() {
            Ok(url) => Some(url),
            Err(_) => return Ok(()),
        },
        None => None,
    };
    let command = std::env::args().nth(2).unwrap_or_else(|| "none".to_owned());
    let mut body = machine::describe();
    usage::add(&mut body, &command, config_folder().as_deref());
    let body = body.to_string();
    remote::one_shot_agent(SEND_TIMEOUT)
        .post(endpoint.as_deref().unwrap_or(ENDPOINT))
        .content_type("application/json")
        .send(body.as_bytes())
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(vars: &[(&str, &str)], saved_off: bool) -> Option<&'static str> {
        let url = [(ENDPOINT_VAR, "http://127.0.0.1:1")];
        let vars: Vec<_> = vars.iter().chain(&url).collect();
        off_reason_from(|name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| value.into()), saved_off)
    }

    #[test]
    fn telemetry_is_on_by_default_and_each_switch_turns_it_off() {
        assert_eq!(reason(&[], false), None);
        assert_eq!(reason(&[("SUPERMOTION_TELEMETRY", "1"), ("DO_NOT_TRACK", "0"), ("CI", "")], false), None);
        assert!(reason(&[("SUPERMOTION_TELEMETRY", "0")], false).is_some());
        assert!(reason(&[("SUPERMOTION_TELEMETRY", "OFF")], false).is_some());
        assert!(reason(&[("DO_NOT_TRACK", "1")], false).is_some());
        assert!(reason(&[("CI", "true")], false).is_some());
        assert!(reason(&[("SUPERMOTION_TELEMETRY", "1")], true).is_some());
    }

    #[test]
    fn spaces_around_a_switch_value_are_ignored() {
        assert!(reason(&[("SUPERMOTION_TELEMETRY", " 0 ")], false).is_some());
        assert_eq!(reason(&[("DO_NOT_TRACK", " 0\n")], false), None);
    }

    #[test]
    fn a_program_started_by_cargo_sends_nothing_to_the_real_endpoint() {
        let cargo = |name: &str| (name == "CARGO_MANIFEST_DIR").then(|| OsString::from("/src"));
        assert_eq!(off_reason_from(cargo, false), Some("this is a development build"));
    }
}
