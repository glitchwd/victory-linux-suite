//! Clipboard helpers for the TUI.
//!
//! The console never captures the mouse, so the terminal's own text selection
//! keeps working. This module adds an explicit "copy everything" path for the
//! log stream: it pipes text into the first clipboard tool it finds (Wayland,
//! then X11) and, as a last resort, emits the OSC 52 escape sequence so the
//! copy still lands when running over SSH or without a helper installed.

use std::io::Write;
use std::process::{Command, Stdio};

/// Ordered clipboard backends. Missing binaries fail fast and we move on.
const CANDIDATES: &[(&str, &[&str])] = &[
    ("wl-copy", &["--type", "text/plain"]),
    ("xclip", &["-selection", "clipboard"]),
    ("xsel", &["--clipboard", "--input"]),
];

/// Copy `text` to the system clipboard.
pub fn copy(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("nothing to copy".into());
    }

    let mut attempts = Vec::new();
    for (program, args) in CANDIDATES {
        match pipe(program, args, text) {
            Ok(()) => return Ok(()),
            Err(error) => attempts.push(error),
        }
    }

    // Terminal escape fallback: works in most modern terminals, including over SSH.
    if osc52(text) {
        return Ok(());
    }

    Err(format!(
        "no clipboard tool worked ({})",
        attempts.join("; ")
    ))
}

fn pipe(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("{program}: no stdin"))?;
        stdin
            .write_all(text.as_bytes())
            .map_err(|error| format!("{program}: {error}"))?;
    }
    let status = child
        .wait()
        .map_err(|error| format!("{program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program}: exited with {status}"))
    }
}

fn osc52(text: &str) -> bool {
    let payload = base64(text.as_bytes());
    let sequence = format!("\x1b]52;c;{payload}\x07");
    let mut stdout = std::io::stdout();
    stdout.write_all(sequence.as_bytes()).is_ok() && stdout.flush().is_ok()
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
