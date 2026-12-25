#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("header");
    let rows: Vec<u8> = (0..height).flat_map(|row| [(row % 251) as u8; 4].repeat(width as usize)).collect();
    writer.write_image_data(&rows).expect("pixels");
    writer.finish().expect("end");
    bytes
}

fn png_size(path: &Path) -> (u32, u32) {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("page.png"));
    let reader = png::Decoder::new(file).read_info().expect("png");
    (reader.info().width, reader.info().height)
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path
}

fn capture(dir: &Path, browser: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .args(["capture", "https://example.com", "--width", "320", "--height", "240", "--timeout", "20"])
        .arg("-o")
        .arg(dir.join("out"))
        .arg("--browser")
        .arg(browser)
        .args(extra)
        .output()
        .expect("supermotion runs")
}

fn succeeded(output: &Output) -> String {
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{text}");
    text
}

fn fake_agent(dir: &Path, page_height: u32) -> PathBuf {
    let shot = dir.join("shot.png");
    std::fs::write(&shot, png_bytes(320, page_height)).expect("shot");
    let log = dir.join("calls.log");
    let body = format!(
        "echo \"$@\" >> '{}'\nif [ \"$1\" = screenshot ]; then for last; do :; done; cp '{}' \"$last\"; fi\nif [ \"$1\" = eval ]; then echo '<h1>Hi</h1>'; fi",
        log.display(),
        shot.display()
    );
    script(dir, "agent-browser", &body)
}

#[test]
fn full_page_asks_agent_browser_for_the_whole_page_and_cuts_it_at_8192() {
    let dir = tempfile::tempdir().expect("temp dir");
    let agent = fake_agent(dir.path(), 9000);
    let text = succeeded(&capture(dir.path(), &agent, &["--full-page"]));
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).expect("calls");
    let shot_at = calls.find("\nscreenshot --full ").expect("a full screenshot");
    assert!(calls[..shot_at].contains("scrollTo"), "the page is scrolled first: {calls}");
    assert!(text.contains("9000 px tall") && text.contains("top 8192"), "{text}");
    assert_eq!(png_size(&dir.path().join("out/page.png")), (320, 8192));
}

#[test]
fn without_full_page_agent_browser_shoots_the_viewport_and_nothing_is_cut() {
    let dir = tempfile::tempdir().expect("temp dir");
    let agent = fake_agent(dir.path(), 240);
    let text = succeeded(&capture(dir.path(), &agent, &[]));
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).expect("calls");
    assert!(!calls.contains("--full"), "{calls}");
    assert!(!text.contains("px tall"), "{text}");
}

#[test]
fn full_page_loads_what_only_appears_on_scrolling() {
    let chrome = std::env::var_os("CHROME").map(PathBuf::from).into_iter().chain(
        ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome"].map(PathBuf::from),
    );
    let Some(chrome) = chrome.into_iter().find(|path| path.is_file()) else {
        eprintln!("note: skipping full_page_loads_what_only_appears_on_scrolling: Chrome is not installed");
        return;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("lazy.png"), png_bytes(320, 200)).expect("image");
    let page = r#"<body style="margin:0;background:#fff"><div style="height:6000px;background:#00f"></div>
<img loading="lazy" src="lazy.png" style="display:block;width:320px;height:200px">
<div id="reveal" style="height:200px;background:#f00;opacity:0;transition:opacity .3s"></div>
<script>const box = document.getElementById("reveal");
new IntersectionObserver((seen) => { if (seen[0].isIntersecting) box.style.opacity = 1; }).observe(box);</script>"#;
    std::fs::write(dir.path().join("page.html"), page).expect("page");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .args(["capture", "page.html", "-o", "out", "--width", "320", "--height", "240", "--full-page", "--browser"])
        .arg(chrome)
        .output()
        .expect("supermotion runs");
    succeeded(&output);
    let file = std::io::BufReader::new(std::fs::File::open(dir.path().join("out/page.png")).expect("page.png"));
    let mut decoder = png::Decoder::new(file);
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder.read_info().expect("png");
    let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("pixels");
    let at = |row: usize| pixels[(row * 320 + 10) * 4..][..3].to_vec();
    assert_eq!(at(6100), [194, 194, 194], "the lazy image, whose row 100 is 100/255 opaque over white");
    assert_eq!(at(6300), [255, 0, 0], "the block revealed on scroll");
}

fn read_message(stream: &mut BufReader<TcpStream>) -> Option<Value> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).ok()?;
    if head[0] & 0x0f == 8 {
        return None;
    }
    assert!(head[1] & 0x80 != 0, "a client frame must be masked");
    let length = match head[1] & 0x7f {
        126 => {
            let mut bytes = [0u8; 2];
            stream.read_exact(&mut bytes).ok()?;
            u64::from(u16::from_be_bytes(bytes))
        }
        127 => {
            let mut bytes = [0u8; 8];
            stream.read_exact(&mut bytes).ok()?;
            u64::from_be_bytes(bytes)
        }
        short => u64::from(short),
    };
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask).ok()?;
    let mut payload = vec![0u8; usize::try_from(length).ok()?];
    stream.read_exact(&mut payload).ok()?;
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    serde_json::from_slice(&payload).ok()
}

fn send_message(stream: &mut TcpStream, value: &Value) {
    let payload = value.to_string().into_bytes();
    let mut frame = vec![0x81];
    match payload.len() {
        short @ 0..=125 => frame.push(short as u8),
        medium @ 126..=65535 => {
            frame.push(126);
            frame.extend((medium as u16).to_be_bytes());
        }
        long => {
            frame.push(127);
            frame.extend((long as u64).to_be_bytes());
        }
    }
    frame.extend(payload);
    let _ = stream.write_all(&frame);
}

fn serve_devtools(listener: TcpListener, page_height: u32) -> Vec<Value> {
    let (stream, _) = listener.accept().expect("a connection");
    let mut writer = stream.try_clone().expect("writer");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    while reader.read_line(&mut line).expect("handshake") > 2 {
        line.clear();
    }
    writer
        .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
        .expect("101");
    let mut seen = Vec::new();
    while let Some(request) = read_message(&mut reader) {
        let method = request["method"].as_str().unwrap_or_default().to_owned();
        let clip_height = request["params"]["clip"]["height"].as_f64().unwrap_or(0.0) as u32;
        let result = match method.as_str() {
            "Target.createTarget" => json!({ "targetId": "page" }),
            "Target.attachToTarget" => json!({ "sessionId": "session" }),
            "Page.getLayoutMetrics" => json!({ "cssContentSize": { "width": 320, "height": page_height } }),
            "Page.captureScreenshot" => json!({ "data": STANDARD.encode(png_bytes(320, clip_height)) }),
            "Runtime.evaluate" => json!({ "result": { "value": "<title>Fake</title><h1>Hi</h1>" } }),
            _ => json!({}),
        };
        send_message(&mut writer, &json!({ "id": request["id"], "result": result }));
        if method == "Page.navigate" {
            send_message(&mut writer, &json!({ "method": "Page.loadEventFired", "params": {} }));
        }
        seen.push(request);
        if method == "Browser.close" {
            break;
        }
    }
    seen
}

#[test]
fn full_page_drives_chrome_past_the_viewport_and_cuts_it_at_8192() {
    let dir = tempfile::tempdir().expect("temp dir");
    let listener = TcpListener::bind("127.0.0.1:0").expect("port");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || serve_devtools(listener, 20_000));
    let chrome = script(
        dir.path(),
        "chrome",
        &format!(
            "for arg; do case \"$arg\" in --user-data-dir=*) profile=\"${{arg#*=}}\";; esac; done\nprintf '{port}\\n/devtools/browser/fake\\n' > \"$profile/DevToolsActivePort\"\nexec sleep 30"
        ),
    );
    let text = succeeded(&capture(dir.path(), &chrome, &["--full-page", "--json"]));
    let seen = server.join().expect("server");
    let shot = seen.iter().find(|request| request["method"] == "Page.captureScreenshot").expect("a screenshot");
    assert_eq!(shot["params"]["captureBeyondViewport"], true);
    assert_eq!(shot["params"]["clip"]["height"].as_f64(), Some(8192.0));
    assert!(text.contains("20000 px tall"), "{text}");
    assert!(text.contains("\"pageHeight\":8192"), "{text}");
    assert_eq!(png_size(&dir.path().join("out/page.png")), (320, 8192));
    let tokens = std::fs::read_to_string(dir.path().join("out/tokens.json")).expect("tokens");
    assert!(tokens.contains("\"Fake\""), "{tokens}");
}
