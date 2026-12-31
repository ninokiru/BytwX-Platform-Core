//! Audio core for BytwX (Phase-4 M4.7 — interim implementation).
//!
//! Interim: uses `pactl` (PulseAudio CLI, which speaks to PipeWire's pipewire-pulse
//! on modern systems) with FIXED argument arrays — never composed shell strings
//! (SECURITY.md §5). Native PipeWire API client is the planned replacement; the
//! D-Bus interface is stable so callers will not change.

use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    pub name: String,
    pub description: String,
    pub volume_percent: u32,
    pub muted: bool,
}

/// Run pactl with fixed args; returns stdout or a typed error.
fn pactl(args: &[&str]) -> Result<String, AudioError> {
    let out = Command::new("pactl")
        .args(args)
        .output()
        .map_err(AudioError::Spawn)?;
    if !out.status.success() {
        return Err(AudioError::Pactl(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[derive(Debug)]
pub enum AudioError {
    Spawn(std::io::Error),
    Pactl(String),
    Parse(String),
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AudioError::Spawn(e) => write!(f, "cannot run pactl: {e}"),
            AudioError::Pactl(s) => write!(f, "pactl error: {s}"),
            AudioError::Parse(s) => write!(f, "parse error: {s}"),
        }
    }
}

/// Extract "NN%" volume from a pactl get-sink-volume line.
pub fn parse_volume_percent(line: &str) -> Result<u32, AudioError> {
    // Sample: "Volume: front-left: 45311 /  69% / -9.29 dB,   front-right: ..."
    for token in line.split_whitespace() {
        if let Some(pct) = token.strip_suffix('%') {
            if let Ok(v) = pct.parse::<u32>() {
                return Ok(v.min(100));
            }
        }
    }
    Err(AudioError::Parse("no percent in volume line".into()))
}

/// Parse muted state from get-sink-mute output ("Mute: yes|no").
pub fn parse_muted(line: &str) -> Result<bool, AudioError> {
    // Match only the "Mute: yes/no" field, not substrings in other output.
    for l in line.lines() {
        let l = l.trim();
        if l.starts_with("Mute:") {
            let val = l.strip_prefix("Mute:").unwrap_or("").trim();
            return match val {
                "yes" => Ok(true),
                "no" => Ok(false),
                _ => Err(AudioError::Parse(format!("unexpected mute value: {val}"))),
            };
        }
    }
    Err(AudioError::Parse("no Mute: line found".into()))
}

/// Default sink volume (0-100).
pub fn default_sink_volume() -> Result<u32, AudioError> {
    let out = pactl(&["get-sink-volume", "@DEFAULT_SINK@"])?;
    out.lines()
        .find(|l| l.contains("Volume:"))
        .map(parse_volume_percent)
        .unwrap_or_else(|| Err(AudioError::Parse("no volume line".into())))
}

pub fn default_sink_muted() -> Result<bool, AudioError> {
    let out = pactl(&["get-sink-mute", "@DEFAULT_SINK@"])?;
    parse_muted(&out)
}

pub fn set_default_sink_volume(percent: u32) -> Result<(), AudioError> {
    let percent = percent.clamp(0, 100);
    pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{percent}%")])?;
    Ok(())
}

pub fn set_default_sink_muted(muted: bool) -> Result<(), AudioError> {
    pactl(&[
        "set-sink-mute",
        "@DEFAULT_SINK@",
        if muted { "1" } else { "0" },
    ])?;
    Ok(())
}

pub fn default_sink_name() -> Result<String, AudioError> {
    let out = pactl(&["get-default-sink"])?;
    Ok(out.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_percent_from_pactl_line() {
        let line =
            "Volume: front-left: 45311 /  69% / -9.29 dB,   front-right: 45311 /  69% / -9.29 dB";
        assert_eq!(parse_volume_percent(line).unwrap(), 69);
        let line2 = "Volume: front-left: 65536 / 100% / 0.00 dB";
        assert_eq!(parse_volume_percent(line2).unwrap(), 100);
    }

    #[test]
    fn muted_parse() {
        assert!(parse_muted("Mute: yes").unwrap());
        assert!(!parse_muted("Mute: no").unwrap());
        assert!(parse_muted("garbage").is_err());
    }

    #[test]
    fn volume_line_missing_is_error() {
        assert!(parse_volume_percent("no numbers here").is_err());
    }
}
