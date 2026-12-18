//! "Report a problem": a new GitHub issue for Prisjam, opened in the browser with a template and
//! what the person would otherwise have to look up (versions, system, chip, where models run)
//! already filled in. Nothing is sent: they read it, add to it and submit it themselves.

use crate::gpu_pack;
use std::path::Path;
use std::process::Command;

const NEW_ISSUE: &str = "https://github.com/beyond009/prisjam/issues/new";
/// GitHub refuses very long addresses; an error message is cut well before that.
const MAX_ERROR: usize = 1500;

/// What the app knows about where it runs, one fact a line, in English (for whoever reads the issue).
pub fn environment(data: &Path, device: &str, lang: &str) -> String {
    let gpu = gpu_pack::status(data);
    let mut lines = vec![
        format!("Prisjam {}", env!("CARGO_PKG_VERSION")),
        format!("{} ({})", os_version(), std::env::consts::ARCH),
    ];
    if let Some(chip) = chip() {
        lines.push(chip);
    }
    let mut run = format!("Split on: {device}, auto runs on {:?}", gpu.auto_device);
    if !gpu.failed.is_empty() {
        run += &format!(", failed this run: {:?}", gpu.failed);
    }
    lines.push(run);
    if gpu.nvidia {
        lines.push(format!("NVIDIA driver; CUDA pack {:?}", gpu.pack));
    }
    lines.push(format!("Language: {lang}"));
    lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
}

/// The new-issue address: the template in the person's language, the error if there was one, and
/// the environment.
pub fn issue_url(zh: bool, error: Option<&str>, environment: &str) -> String {
    let mut body = String::new();
    let (happened, steps, expected, err, env) = if zh {
        ("发生了什么", "怎样能重现（哪首歌、点了什么）", "你期望的结果", "错误信息", "环境（自动填写）")
    } else {
        (
            "What happened",
            "How to make it happen again (which song, what you clicked)",
            "What you expected",
            "Error message",
            "Environment (filled in by Prisjam)",
        )
    };
    for h in [happened, steps, expected] {
        body += &format!("### {h}\n\n\n\n");
    }
    if let Some(e) = error.map(str::trim).filter(|e| !e.is_empty()) {
        let e: String = e.chars().take(MAX_ERROR).collect();
        body += &format!("### {err}\n\n```\n{}\n```\n\n", e.replace("```", "'''"));
    }
    body += &format!("### {env}\n\n{environment}\n");
    let title = match error {
        Some(e) if !e.trim().is_empty() => e.trim().lines().next().unwrap_or("").chars().take(80).collect(),
        _ => String::new(),
    };
    format!("{NEW_ISSUE}?labels=bug&title={}&body={}", encode(&title), encode(&body))
}

/// Percent-encodes everything but the unreserved characters: the address carries no character a
/// shell or the Windows URL handler could read more into.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// The first line a command prints, if it runs.
fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
    }
    let out = c.output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let line = s.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.to_string())
}

#[cfg(target_os = "macos")]
fn os_version() -> String {
    output("sw_vers", &["-productVersion"]).map_or("macOS".into(), |v| format!("macOS {v}"))
}

/// "Microsoft Windows [Version 10.0.22631.4602]"
#[cfg(windows)]
fn os_version() -> String {
    output("cmd", &["/c", "ver"]).unwrap_or_else(|| "Windows".into())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn os_version() -> String {
    std::env::consts::OS.to_string()
}

#[cfg(target_os = "macos")]
fn chip() -> Option<String> {
    output("sysctl", &["-n", "machdep.cpu.brand_string"])
}

#[cfg(not(target_os = "macos"))]
fn chip() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_encoded_whole() {
        let url = issue_url(false, Some("Could not add a&b.mp3: \"bad\"\nsecond line"), "- Prisjam 0.1.7");
        assert!(url.starts_with(
            "https://github.com/beyond009/prisjam/issues/new?labels=bug&title=Could%20not%20add%20a%26b.mp3"
        ));
        let query = &url[NEW_ISSUE.len() + 1..];
        // the only & and = are the query's own
        assert_eq!(query.matches('&').count(), 2);
        assert_eq!(query.matches('=').count(), 3);
        assert!(!url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\' || c.is_control()));
        assert!(url.contains("second%20line"));
    }

    #[test]
    fn no_error_no_title_and_a_long_one_is_cut() {
        let url = issue_url(true, None, "- x");
        assert!(url.contains("&title=&body="));
        assert!(!url.contains(&encode("错误信息")));
        let long = "e".repeat(5000);
        assert!(issue_url(false, Some(&long), "- x").len() < 2500);
    }
}
