use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use nsh_media::{ffmpeg_binary, ffmpeg_version};
use serde_json::{Value, json};

const SEEN: &str = "telemetry-seen";
const DAY_SECONDS: u64 = 86_400;

// why: AGENTS is ordered by who sets these; an agent running in an editor's terminal must come before the editor.
const AGENTS: [(&str, &[&str]); 12] = [
    ("claude-code", &["CLAUDECODE", "CLAUDE_CODE"]),
    ("codex", &["CODEX_THREAD_ID", "CODEX_SANDBOX", "CODEX_CI"]),
    ("gemini", &["GEMINI_CLI"]),
    ("antigravity", &["ANTIGRAVITY_AGENT"]),
    ("opencode", &["OPENCODE", "OPENCODE_CLIENT"]),
    ("copilot", &["COPILOT_CLI", "COPILOT_AGENT", "COPILOT_AGENT_SESSION_ID"]),
    ("augment", &["AUGMENT_AGENT"]),
    ("junie", &["JUNIE_DATA", "JUNIE_SHIM_PATH"]),
    ("pi", &["PI_CODING_AGENT"]),
    ("cursor", &["CURSOR_AGENT"]),
    ("replit", &["REPL_ID"]),
    ("devin", &["DEVIN_SESSION_ID"]),
];

// why: AI_AGENT and AGENT hold free text, so only these names are passed on.
const NAMED: [&str; 8] = ["claude-code", "codex", "gemini", "opencode", "goose", "amp", "copilot", "cursor"];

pub(super) fn add(body: &mut Value, command: &str, folder: Option<&Path>) {
    body["command"] = json!(command);
    body["agent"] = json!(agent(|name| std::env::var_os(name)));
    body["ffmpeg"] = json!(ffmpeg());
    body["visit"] = json!(visit(folder));
}

fn agent(var: impl Fn(&str) -> Option<OsString>) -> &'static str {
    let set = |name: &&str| var(name).is_some_and(|value| !value.is_empty());
    if let Some((agent, _)) = AGENTS.iter().find(|(_, names)| names.iter().any(set)) {
        return agent;
    }
    for name in ["AI_AGENT", "AGENT"] {
        let value = var(name).and_then(|value| value.into_string().ok()).unwrap_or_default().to_ascii_lowercase();
        if let Some(agent) = NAMED.iter().find(|agent| value.starts_with(**agent)) {
            return agent;
        }
    }
    if set(&"AI_AGENT") { "other" } else { "none" }
}

fn ffmpeg() -> String {
    let mut command = Command::new(ffmpeg_binary());
    command.arg("-version").stdin(Stdio::null()).stderr(Stdio::null());
    // why: the sender has no console, so Windows would open a new window for a console program.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows::Win32::System::Threading::CREATE_NO_WINDOW.0,
    );
    let Some(output) = command.output().ok().filter(|output| output.status.success()) else {
        return "none".to_owned();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    match text.lines().next().and_then(ffmpeg_version) {
        Some((major, _)) if major < 100 => major.to_string(),
        _ => "other".to_owned(),
    }
}

fn visit(folder: Option<&Path>) -> &'static str {
    let Some(folder) = folder else { return "repeat" };
    let today = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() / DAY_SECONDS).to_string();
    let path = folder.join(SEEN);
    let seen = std::fs::read_to_string(&path);
    if seen.as_ref().is_ok_and(|day| *day == today) {
        return "repeat";
    }
    let new = seen.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    // why: a home that cannot be written would otherwise count every launch as a new machine.
    if std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&path, today)).is_err() {
        return "repeat";
    }
    if new { "new" } else { "daily" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(vars: &[(&str, &str)]) -> &'static str {
        agent(|name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| value.into()))
    }

    #[test]
    fn an_agent_is_named_by_its_variables_and_free_text_is_not_passed_on() {
        assert_eq!(named(&[]), "none");
        assert_eq!(named(&[("CURSOR_AGENT", "1"), ("CLAUDECODE", "1")]), "claude-code");
        assert_eq!(named(&[("AI_AGENT", "claude-code_2-1-358_agent")]), "claude-code");
        assert_eq!(named(&[("AGENT", "amp")]), "amp");
        assert_eq!(named(&[("AI_AGENT", "my secret bot")]), "other");
        assert_eq!(named(&[("AGENT", "/home/me/agent.sock")]), "none");
    }
}
