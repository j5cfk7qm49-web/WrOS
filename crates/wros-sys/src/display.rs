//! Display warmth and the writer's Wayland display controls.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Warmth {
    pub enabled: bool,
    pub kelvin: u16,
    pub strength: u8,
}
impl Default for Warmth {
    fn default() -> Self {
        Self {
            enabled: true,
            kelvin: 2200,
            strength: 100,
        }
    }
}
impl Warmth {
    pub fn validate(self) -> Result<()> {
        if !(1000..=6500).contains(&self.kelvin) || self.strength > 100 {
            bail!("warmth requires 1000..6500 K and 0..100 percent strength");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    #[serde(flatten)]
    pub warmth: Warmth,
    pub available: bool,
    pub applied: bool,
    pub message: String,
}
impl Status {
    pub fn validate(&self) -> Result<()> {
        self.warmth.validate()?;
        if self.message.len() > 2048 || (!self.available && self.applied) {
            bail!("invalid display status reply");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NightLight {
    pub enabled: bool,
    pub day_kelvin: u16,
    pub night_kelvin: u16,
    pub strength: u8,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            enabled: true,
            day_kelvin: 6500,
            night_kelvin: 3300,
            strength: 100,
        }
    }
}

impl NightLight {
    pub fn validate(self) -> Result<()> {
        for kelvin in [self.day_kelvin, self.night_kelvin] {
            Warmth {
                enabled: self.enabled,
                kelvin,
                strength: self.strength,
            }
            .validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NightStatus {
    pub night: NightLight,
    pub available: bool,
    pub automatic: bool,
    pub webcam: bool,
    pub paused: bool,
    pub brightness_available: bool,
    pub message: String,
}

#[cfg(target_os = "linux")]
pub struct Wayland<B>(pub B);

#[cfg(target_os = "linux")]
impl<B: crate::Backend> crate::Backend for Wayland<B> {
    fn request(&mut self, request: crate::Request) -> Result<crate::Reply> {
        use crate::{Reply, Request};
        use serde_json::json;
        let call = match &request {
            Request::NightLightStatus => json!(["status"]),
            Request::NightLightPreview(choice) => {
                choice.validate()?;
                json!(["preview", choice])
            }
            Request::DisplayConfirm(token) | Request::DisplayCancel(token) => {
                validate_token(token)?;
                let verb = if matches!(request, Request::DisplayConfirm(_)) {
                    "keep"
                } else {
                    "cancel"
                };
                json!([verb, token])
            }
            Request::AutomaticBrightness { enabled, webcam } => {
                json!(["automatic", enabled, webcam])
            }
            Request::Brightness(percent) => json!(["brightness", format!("{percent}%")]),
            Request::DisplayStatus | Request::DisplayPreview(_) => {
                bail!("Use Night light settings in this writing session.")
            }
            _ => return self.0.request(request),
        };
        let output = match wayland_display_call(&call)? {
            Some(output) => output,
            None if matches!(request, Request::Brightness(_)) => return self.0.request(request),
            None => bail!("Night light service is unavailable."),
        };
        match request {
            Request::NightLightStatus | Request::AutomaticBrightness { .. } => {
                let status: NightStatus = serde_json::from_value(output)?;
                status.night.validate()?;
                if status.message.len() > 2048 || status.webcam && !status.automatic {
                    bail!("Invalid night-light status.");
                }
                Ok(Reply::NightLightStatus(status))
            }
            Request::NightLightPreview(_) => {
                let token = output["token"].as_str().unwrap_or_default();
                validate_token(token)?;
                let Some(seconds @ 1..=15) = output["seconds"].as_u64() else {
                    bail!("Display preview expired or invalid.");
                };
                Ok(Reply::DisplayPreview {
                    token: token.into(),
                    seconds,
                })
            }
            Request::Brightness(_) => Ok(Reply::Message("Brightness set by hand.".into())),
            Request::DisplayConfirm(_) => Ok(Reply::Message("Night light settings kept.".into())),
            _ => Ok(Reply::Message(
                "Previous night light settings restored.".into(),
            )),
        }
    }
}

#[cfg(target_os = "linux")]
fn wayland_display_call(call: &serde_json::Value) -> Result<Option<serde_json::Value>> {
    use anyhow::Context;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::net::UnixStream,
        path::PathBuf,
        time::Duration,
    };
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return Ok(None);
    };
    let output = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    if !runtime.is_absolute()
        || !output
            .strip_prefix("wayland-")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Ok(None);
    }
    let mut stream =
        match UnixStream::connect(runtime.join(format!("wros-night-light-{output}.sock"))) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error).context("Opening the night light service"),
        };
    let timeout = Some(Duration::from_secs(5));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    writeln!(stream, "{call}")?;
    let mut line = String::new();
    BufReader::new(stream).take(4097).read_line(&mut line)?;
    if line.len() > 4096 || !line.ends_with('\n') {
        bail!("Invalid reply from the night light service.");
    }
    let value: serde_json::Value = serde_json::from_str(&line)?;
    if let Some(error) = value["error"].as_str() {
        bail!("{error}");
    }
    Ok(Some(value))
}

pub fn validate_token(token: &str) -> Result<()> {
    if token.len() != 32
        || !token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        bail!("invalid display preview token");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_choices_and_strict_status() {
        assert!(Warmth::default().validate().is_ok());
        assert!(
            Warmth {
                kelvin: 999,
                ..Warmth::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Warmth {
                strength: 101,
                ..Warmth::default()
            }
            .validate()
            .is_err()
        );
        let parsed: Status = serde_json::from_str(r#"{"enabled":false,"kelvin":2200,"strength":100,"available":false,"applied":false,"message":"unsupported"}"#).unwrap();
        parsed.validate().unwrap();
        assert!(validate_token(";reboot").is_err());
        assert!(validate_token(&"A".repeat(32)).is_err());
    }
}
