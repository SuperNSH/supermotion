use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::Value;

const PATIENCE: Duration = Duration::from_secs(20);
const STRAGGLER: Duration = Duration::from_millis(500);
const SEND_TIMEOUT: Duration = Duration::from_secs(3);

struct Ping {
    request_line: String,
    headers: String,
    length: usize,
    body: Value,
}

fn read_ping(stream: TcpStream) -> Option<Ping> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let mut headers = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.trim().is_empty() {
            break;
        }
        let line = line.to_ascii_lowercase();
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
        headers.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    reader.get_mut().write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n").ok()?;
    Some(Ping {
        request_line: request_line.trim().to_owned(),
        headers,
        length,
        body: serde_json::from_slice(&body).ok()?,
    })
}

fn server() -> (String, Receiver<Ping>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, pings) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Some(ping) = read_ping(stream.unwrap()) else { continue };
            if sender.send(ping).is_err() {
                break;
            }
        }
    });
    (url, pings)
}

fn supermotion(home: &Path, url: &str, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_supermotion"));
    command
        .args(args)
        .env("SUPERMOTION_TELEMETRY_URL", url)
        .env("XDG_CONFIG_HOME", home)
        .env("APPDATA", home)
        .env_remove("CI")
        .env_remove("DO_NOT_TRACK")
        .env_remove("SUPERMOTION_TELEMETRY");
    command
}

fn run(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    output
}

#[test]
fn a_launch_sends_one_ping_with_only_the_listed_fields_and_prints_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (url, pings) = server();
    let on = run(&mut supermotion(home.path(), &format!("{url}/v1/launch"), &["skill", "--help"]));
    let off = run(supermotion(home.path(), &url, &["skill", "--help"]).env("SUPERMOTION_TELEMETRY", "0"));
    assert_eq!((&on.stdout, &on.stderr), (&off.stdout, &off.stderr));

    let ping = pings.recv_timeout(PATIENCE).unwrap();
    assert_eq!(ping.request_line, "POST /v1/launch HTTP/1.1");
    assert!(ping.headers.contains("content-type: application/json\r\n"), "{}", ping.headers);
    let mut fields: Vec<_> = ping.body.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    let listed = [
        "agent",
        "arch",
        "command",
        "cores",
        "cpu",
        "ffmpeg",
        "gpus",
        "os",
        "os_version",
        "ram_gb",
        "version",
        "visit",
    ];
    assert_eq!(fields, listed);
    assert_eq!(ping.body["command"], "skill");
    assert_eq!(ping.body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(ping.body["os"], std::env::consts::OS);
    assert_eq!(ping.body["arch"], std::env::consts::ARCH);
    assert!(ping.length <= 1024, "{} bytes", ping.length);
    assert!(!ping.headers.contains("content-encoding"), "{}", ping.headers);
    for number in ["cores", "ram_gb"] {
        assert!(ping.body[number].as_u64().is_some_and(|value| value >= 1), "{}", ping.body);
    }
    let plain = |value: &Value, max: usize| {
        value.as_str().is_some_and(|text| text.len() <= max && text.bytes().all(|b| b == b' ' || b.is_ascii_graphic()))
    };
    assert!(plain(&ping.body["os_version"], 32), "{}", ping.body);
    assert!(plain(&ping.body["cpu"], 64), "{}", ping.body);
    let gpus = ping.body["gpus"].as_array().unwrap();
    assert!(gpus.len() <= 4 && gpus.iter().all(|gpu| plain(gpu, 64) && gpu != ""), "{}", ping.body);
    assert!(pings.recv_timeout(STRAGGLER).is_err(), "a second ping");
}

#[test]
fn every_switch_and_the_telemetry_command_itself_send_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (url, pings) = server();
    let said = |args: &[&str]| {
        let output = run(&mut supermotion(home.path(), &format!("{url}/telemetry"), args));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    for (name, value) in [("SUPERMOTION_TELEMETRY", "0"), ("DO_NOT_TRACK", "1"), ("CI", "true")] {
        run(supermotion(home.path(), &format!("{url}/{name}"), &["--version"]).env(name, value));
    }
    run(supermotion(home.path(), "", &["--version"]).env("CARGO_MANIFEST_DIR", home.path()));
    for hidden in ["studio-host", "preview-3d"] {
        run(&mut supermotion(home.path(), &format!("{url}/{hidden}"), &[hidden, "--help"]));
    }
    let direct = format!("{url}/direct");
    run(supermotion(home.path(), &direct, &["__send-launch-ping"]).env("SUPERMOTION_TELEMETRY", "0"));
    #[cfg(unix)]
    {
        let user = tempfile::tempdir().unwrap();
        let in_home = |path: &str, args: &[&str]| {
            let mut command = supermotion(home.path(), &format!("{url}/{path}"), args);
            run(command.env_remove("XDG_CONFIG_HOME").env("HOME", user.path()));
        };
        in_home("home", &["telemetry", "off"]);
        assert!(user.path().join(".config/supermotion/telemetry-off").is_file());
        in_home("home", &["--version"]);
    }

    assert_eq!(said(&["telemetry", "status"]), "telemetry is on");
    assert_eq!(said(&["telemetry", "off"]), "telemetry is off: it was turned off with `supermotion telemetry off`");
    run(&mut supermotion(home.path(), &format!("{url}/saved-off"), &["--version"]));
    assert_eq!(said(&["telemetry", "on"]), "telemetry is on");

    run(&mut supermotion(home.path(), &format!("{url}/on"), &["--version"]));
    assert_eq!(pings.recv_timeout(PATIENCE).unwrap().request_line, "POST /on HTTP/1.1");
    assert!(pings.recv_timeout(STRAGGLER).is_err(), "a second ping");
}

#[test]
fn a_server_that_never_answers_does_not_hold_the_command_or_its_output() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (unused, _pings) = server();
    let off = run(supermotion(home.path(), &unused, &["--version"]).env("SUPERMOTION_TELEMETRY", "0"));
    let started = Instant::now();
    let on = run(&mut supermotion(home.path(), &url, &["--version"]));
    assert!(started.elapsed() < SEND_TIMEOUT, "{:?}", started.elapsed());
    assert_eq!((on.stdout, on.stderr), (off.stdout, off.stderr));
    let (accepted, connections) = channel();
    std::thread::spawn(move || accepted.send(listener.accept().is_ok()));
    assert!(connections.recv_timeout(PATIENCE).unwrap());
}

#[test]
fn a_ping_says_which_agent_ran_it_and_whether_this_machine_was_seen_today() {
    let home = tempfile::tempdir().unwrap();
    let (url, pings) = server();
    let sent = |args: &[&str]| {
        let mut command = supermotion(home.path(), &url, args);
        for name in ["CLAUDECODE", "CLAUDE_CODE", "AI_AGENT", "AGENT", "CODEX_THREAD_ID", "CURSOR_AGENT"] {
            command.env_remove(name);
        }
        run(command.env("CODEX_THREAD_ID", "a").env("FFMPEG", home.path().join("missing")));
        pings.recv_timeout(PATIENCE).unwrap().body
    };
    let first = sent(&["--version"]);
    assert_eq!(
        (&first["command"], &first["agent"], &first["ffmpeg"]),
        (&"none".into(), &"codex".into(), &"none".into())
    );
    assert_eq!(first["visit"], "new");
    let second = sent(&["--help"]);
    assert_eq!(second["visit"], "repeat");
    std::fs::write(home.path().join("supermotion").join("telemetry-seen"), "1").unwrap();
    assert_eq!(sent(&["--version"])["visit"], "daily");
}
