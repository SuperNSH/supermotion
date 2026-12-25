use std::{
    collections::HashSet,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use super::{MAX_HEIGHT, POLL, SETTLE_MS, scroll_through};
use crate::Error;

const WHAT: &str = "the headless browser full-page capture";
const MAX_MESSAGE: u64 = 256 * 1024 * 1024;

pub(super) struct Shot {
    pub html: String,
    pub full_height: u32,
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Socket {
    stream: TcpStream,
    timeout: Duration,
    session: Option<String>,
    events: HashSet<String>,
    next_id: u64,
}

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::engine(format!("{WHAT} failed: {detail}"))
}

fn timed_out(timeout: Duration) -> Error {
    Error::engine(format!("{WHAT} timed out after {:.0}s and was stopped", timeout.as_secs_f64()))
}

impl Socket {
    fn connect(port: u16, path: &str, timeout: Duration) -> Result<Self, Error> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, timeout).map_err(failed)?;
        let mut socket = Self { stream, timeout, session: None, events: HashSet::new(), next_id: 0 };
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        socket.stream.write_all(request.as_bytes()).map_err(failed)?;
        let deadline = Instant::now() + timeout;
        let mut response = Vec::new();
        while !response.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.fill(&mut byte, deadline)?;
            response.push(byte[0]);
        }
        if !response.starts_with(b"HTTP/1.1 101") {
            return Err(failed("the browser refused the DevTools connection"));
        }
        Ok(socket)
    }

    fn fill(&mut self, buffer: &mut [u8], deadline: Instant) -> Result<(), Error> {
        let mut filled = 0;
        while filled < buffer.len() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(timed_out(self.timeout));
            }
            self.stream.set_read_timeout(Some(left)).map_err(failed)?;
            match self.stream.read(&mut buffer[filled..]) {
                Ok(0) => return Err(failed("the browser closed the DevTools connection")),
                Ok(read) => filled += read,
                Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    return Err(timed_out(self.timeout));
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(failed(error)),
            }
        }
        Ok(())
    }

    fn send(&mut self, text: &str) -> Result<(), Error> {
        let mut frame = vec![0x81];
        match text.len() {
            short @ 0..=125 => frame.push(0x80 | short as u8),
            medium @ 126..=65535 => {
                frame.push(0x80 | 126);
                frame.extend((medium as u16).to_be_bytes());
            }
            long => {
                frame.push(0x80 | 127);
                frame.extend((long as u64).to_be_bytes());
            }
        }
        // why: RFC 6455 requires a client to mask; a zero key is a valid mask that leaves the payload as it is.
        frame.extend([0; 4]);
        frame.extend(text.as_bytes());
        self.stream.write_all(&frame).map_err(failed)
    }

    fn receive(&mut self, deadline: Instant) -> Result<Value, Error> {
        let mut message = Vec::new();
        loop {
            let mut head = [0; 2];
            self.fill(&mut head, deadline)?;
            let length = match head[1] & 0x7f {
                126 => {
                    let mut bytes = [0; 2];
                    self.fill(&mut bytes, deadline)?;
                    u64::from(u16::from_be_bytes(bytes))
                }
                127 => {
                    let mut bytes = [0; 8];
                    self.fill(&mut bytes, deadline)?;
                    u64::from_be_bytes(bytes)
                }
                short => u64::from(short),
            };
            if length.saturating_add(message.len() as u64) > MAX_MESSAGE {
                return Err(failed("the browser sent an oversized message"));
            }
            let mut payload = vec![0; length as usize];
            self.fill(&mut payload, deadline)?;
            match head[0] & 0x0f {
                0..=2 => message.extend(payload),
                8 => return Err(failed("the browser closed the DevTools connection")),
                _ => continue,
            }
            if head[0] & 0x80 != 0 {
                return serde_json::from_slice(&message).map_err(failed);
            }
        }
    }

    fn note(&mut self, message: &Value) {
        if let Some(method) = message["method"].as_str() {
            self.events.insert(method.to_owned());
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        self.next_id += 1;
        let mut request = json!({ "id": self.next_id, "method": method, "params": params });
        if let Some(session) = &self.session {
            request["sessionId"] = json!(session);
        }
        self.send(&request.to_string())?;
        let deadline = Instant::now() + self.timeout;
        loop {
            let mut message = self.receive(deadline)?;
            if message["id"].as_u64() != Some(self.next_id) {
                self.note(&message);
                continue;
            }
            if let Some(error) = message["error"]["message"].as_str() {
                return Err(failed(format!("{method}: {error}")));
            }
            return Ok(message["result"].take());
        }
    }

    fn wait_for(&mut self, event: &str) -> Result<(), Error> {
        let deadline = Instant::now() + self.timeout;
        while !self.events.contains(event) {
            let message = self.receive(deadline)?;
            self.note(&message);
        }
        Ok(())
    }
}

fn devtools_address(browser: &mut Running, profile: &Path, timeout: Duration) -> Result<(u16, String), Error> {
    let file = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + timeout;
    loop {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut lines = text.split_inclusive('\n');
        if let (Some(port), Some(path)) = (lines.next(), lines.next())
            && port.ends_with('\n')
            && let Ok(port) = port.trim().parse()
        {
            return Ok((port, path.trim().to_owned()));
        }
        if let Some(status) = browser.0.try_wait().map_err(failed)? {
            return Err(failed(format!("the browser exited with {status}")));
        }
        if Instant::now() >= deadline {
            return Err(timed_out(timeout));
        }
        std::thread::sleep(POLL);
    }
}

fn text_of<'a>(value: &'a Value, what: &str) -> Result<&'a str, Error> {
    value.as_str().ok_or_else(|| failed(format!("the browser returned no {what}")))
}

pub(super) fn full_page(
    mut command: Command,
    profile: &Path,
    url: &str,
    (width, height): (u32, u32),
    page: &Path,
    timeout: Duration,
) -> Result<Shot, Error> {
    command.arg("--remote-debugging-port=0").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut browser = Running(command.spawn().map_err(|error| Error::io(format!("running {WHAT}"), error))?);
    let (port, path) = devtools_address(&mut browser, profile, timeout)?;
    let mut socket = Socket::connect(port, &path, timeout)?;
    let target = socket.call("Target.createTarget", json!({ "url": "about:blank" }))?;
    let attached = socket.call("Target.attachToTarget", json!({ "targetId": target["targetId"], "flatten": true }))?;
    socket.session = Some(text_of(&attached["sessionId"], "session")?.to_owned());
    socket.call(
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false }),
    )?;
    socket.call("Page.enable", json!({}))?;
    socket.events.clear();
    let navigated = socket.call("Page.navigate", json!({ "url": url }))?;
    if let Some(error) = navigated["errorText"].as_str() {
        return Err(failed(format!("loading {url}: {error}")));
    }
    socket.wait_for("Page.loadEventFired")?;
    // why: a virtual time budget pauses Chrome's clock when it ends, and captureScreenshot then never returns.
    std::thread::sleep(Duration::from_millis(u64::from(SETTLE_MS)));
    let scrolled = socket.call("Runtime.evaluate", json!({ "expression": scroll_through(), "awaitPromise": true }))?;
    if let Some(error) = scrolled["exceptionDetails"]["text"].as_str() {
        return Err(failed(format!("scrolling {url}: {error}")));
    }
    let metrics = socket.call("Page.getLayoutMetrics", json!({}))?;
    let content = metrics["cssContentSize"]["height"].as_f64().ok_or_else(|| failed("no page height"))?;
    let full_height = (content.ceil() as u32).max(height);
    let shot = socket.call(
        "Page.captureScreenshot",
        json!({
            "format": "png",
            "captureBeyondViewport": true,
            "clip": { "x": 0, "y": 0, "width": width, "height": full_height.min(MAX_HEIGHT), "scale": 1 },
        }),
    )?;
    let png = STANDARD.decode(text_of(&shot["data"], "screenshot")?).map_err(failed)?;
    std::fs::write(page, png).map_err(|error| Error::io(format!("writing {}", page.display()), error))?;
    let dom = socket.call(
        "Runtime.evaluate",
        json!({ "expression": "document.documentElement.outerHTML", "returnByValue": true }),
    )?;
    let html = text_of(&dom["result"]["value"], "document")?.to_owned();
    socket.session = None;
    let _ = socket.call("Browser.close", json!({}));
    Ok(Shot { html, full_height })
}
