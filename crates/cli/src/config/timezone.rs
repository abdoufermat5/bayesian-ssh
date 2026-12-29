//! User-configurable display timezone supporting Local, UTC, IANA zones, and fixed offsets.
//!
//! All persisted timestamps in SQLite and wire protocols remain UTC RFC 3339;
//! [`DisplayTimezone`] governs human-facing rendering across the CLI and desktop GUI.

use std::fmt;
use std::str::FromStr;

use anyhow::{Result, bail};
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Curated preset timezones offered in quick-picker UI controls.
pub const COMMON_TIMEZONES: &[(&str, &str)] = &[
    ("local", "Local"),
    ("utc", "UTC"),
    ("America/New_York", "New York"),
    ("America/Chicago", "Chicago"),
    ("America/Los_Angeles", "Los Angeles"),
    ("Europe/London", "London"),
    ("Europe/Paris", "Paris"),
    ("Europe/Berlin", "Berlin"),
    ("Africa/Dakar", "Dakar"),
    ("Asia/Dubai", "Dubai"),
    ("Asia/Kolkata", "Kolkata"),
    ("Asia/Singapore", "Singapore"),
    ("Asia/Tokyo", "Tokyo"),
    ("Australia/Sydney", "Sydney"),
];

/// Global display timezone preference.
///
/// Serializes transparently as a plain string: `"local"`, `"utc"`, an IANA
/// zone name such as `"Europe/Paris"`, or a fixed offset such as `"+05:30"`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum DisplayTimezone {
    /// Follow the operating system's local timezone.
    #[default]
    Local,
    /// Coordinated Universal Time (`UTC`).
    Utc,
    /// Validated IANA timezone identifier (e.g. `"Europe/Paris"`).
    Iana(String),
    /// Fixed UTC offset in seconds (e.g. `+3600` for `UTC+01:00`).
    Fixed { offset_secs: i32 },
}

impl DisplayTimezone {
    /// Parse a user-supplied timezone specifier.
    ///
    /// Accepts `"local"` / `"system"`, `"utc"` / `"z"` / `"gmt"`, fixed offsets
    /// (`"+01:00"`, `"-0500"`, `"UTC+2"`, `"+5:30"`), or any IANA zone present
    /// in the system timezone database.
    ///
    /// # Errors
    ///
    /// Returns an error if the string is empty, out of offset range, or not a
    /// recognized IANA timezone name.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("timezone cannot be empty");
        }
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "local" | "system" | "auto" => return Ok(Self::Local),
            "utc" | "z" | "gmt" | "etc/utc" | "etc/gmt" => return Ok(Self::Utc),
            _ => {}
        }

        if let Some(secs) = parse_fixed_offset(trimmed) {
            return if secs == 0 {
                Ok(Self::Utc)
            } else {
                Ok(Self::Fixed { offset_secs: secs })
            };
        }

        if let Ok(tz) = jiff::tz::TimeZone::get(trimmed) {
            let canonical = tz.iana_name().unwrap_or(trimmed).to_string();
            return Ok(Self::Iana(canonical));
        }

        bail!(
            "unknown timezone '{trimmed}'; use 'local', 'utc', an IANA name (e.g. 'Europe/Paris'), or a UTC offset (e.g. '+01:00')"
        );
    }

    /// Canonical serialized string representation (`"local"`, `"utc"`, IANA name, or `"±HH:MM"`).
    #[must_use]
    pub fn canonical_id(&self) -> String {
        match self {
            Self::Local => "local".to_string(),
            Self::Utc => "utc".to_string(),
            Self::Iana(name) => name.clone(),
            Self::Fixed { offset_secs } => format_signed_hhmm(*offset_secs),
        }
    }

    /// Human-readable label suitable for settings chips and status pills.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Local => "Local".to_string(),
            Self::Utc => "UTC".to_string(),
            Self::Iana(name) => name.clone(),
            Self::Fixed { offset_secs } => format_utc_offset(*offset_secs),
        }
    }

    /// Returns `true` when configured to follow the OS local timezone.
    #[must_use]
    pub const fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    /// Returns `true` when configured to display UTC.
    #[must_use]
    pub const fn is_utc(&self) -> bool {
        matches!(self, Self::Utc)
    }

    /// Computes the active [`FixedOffset`] at instant `ts`.
    #[must_use]
    pub fn fixed_offset_at(&self, ts: DateTime<Utc>) -> FixedOffset {
        match self {
            Self::Local => *ts.with_timezone(&Local).offset(),
            Self::Utc => FixedOffset::east_opt(0).expect("UTC offset 0 is valid"),
            Self::Fixed { offset_secs } => FixedOffset::east_opt(*offset_secs)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset 0 is valid")),
            Self::Iana(name) => {
                if let Ok(tz) = jiff::tz::TimeZone::get(name)
                    && let Ok(jts) = jiff::Timestamp::from_second(ts.timestamp())
                {
                    let secs = tz.to_offset(jts).seconds();
                    if let Some(off) = FixedOffset::east_opt(secs) {
                        return off;
                    }
                }
                FixedOffset::east_opt(0).expect("UTC offset 0 is valid")
            }
        }
    }

    /// Returns a compact timezone abbreviation or offset label at instant `ts`.
    #[must_use]
    pub fn short_label(&self, ts: DateTime<Utc>) -> String {
        match self {
            Self::Utc => "UTC".to_string(),
            Self::Fixed { offset_secs } => format_utc_offset(*offset_secs),
            Self::Local => {
                let abbrev = ts.with_timezone(&Local).format("%Z").to_string();
                let trimmed = abbrev.trim();
                if trimmed.is_empty() || trimmed.len() > 8 {
                    format_utc_offset(ts.with_timezone(&Local).offset().local_minus_utc())
                } else {
                    trimmed.to_string()
                }
            }
            Self::Iana(name) => {
                if let Ok(tz) = jiff::tz::TimeZone::get(name)
                    && let Ok(jts) = jiff::Timestamp::from_second(ts.timestamp())
                {
                    let info = tz.to_offset_info(jts);
                    let abbrev = info.abbreviation();
                    if !abbrev.is_empty() {
                        return abbrev.to_string();
                    }
                    return format_utc_offset(info.offset().seconds());
                }
                "UTC".to_string()
            }
        }
    }

    /// Formats `ts` as `YYYY-MM-DD HH:MM TZ`.
    #[must_use]
    pub fn format_datetime(&self, ts: DateTime<Utc>) -> String {
        let off = self.fixed_offset_at(ts);
        let label = self.short_label(ts);
        format!(
            "{} {label}",
            ts.with_timezone(&off).format("%Y-%m-%d %H:%M")
        )
    }

    /// Formats `ts` as `YYYY-MM-DD HH:MM:SS TZ`.
    #[must_use]
    pub fn format_datetime_secs(&self, ts: DateTime<Utc>) -> String {
        let off = self.fixed_offset_at(ts);
        let label = self.short_label(ts);
        format!(
            "{} {label}",
            ts.with_timezone(&off).format("%Y-%m-%d %H:%M:%S")
        )
    }

    /// Formats `ts` as `HH:MM:SS TZ`.
    #[must_use]
    pub fn format_clock(&self, ts: DateTime<Utc>) -> String {
        let off = self.fixed_offset_at(ts);
        let label = self.short_label(ts);
        format!("{} {label}", ts.with_timezone(&off).format("%H:%M:%S"))
    }

    /// Formats `ts` as `HH:MM TZ`.
    #[must_use]
    pub fn format_clock_hm(&self, ts: DateTime<Utc>) -> String {
        let off = self.fixed_offset_at(ts);
        let label = self.short_label(ts);
        format!("{} {label}", ts.with_timezone(&off).format("%H:%M"))
    }

    /// Formats `ts` relative to `now` (`HH:MM TZ` if same calendar day, else `YYYY-MM-DD HH:MM TZ`).
    #[must_use]
    pub fn format_day_clock(&self, ts: DateTime<Utc>, now: DateTime<Utc>) -> String {
        let off = self.fixed_offset_at(ts);
        let now_off = self.fixed_offset_at(now);
        if ts.with_timezone(&off).date_naive() == now.with_timezone(&now_off).date_naive() {
            self.format_clock_hm(ts)
        } else {
            self.format_datetime(ts)
        }
    }

    /// Returns a live formatted preview including offset (e.g. `"2026-12-28 18:05 CET (UTC+01:00)"`).
    #[must_use]
    pub fn preview_now(&self) -> String {
        let now = Utc::now();
        let off = self.fixed_offset_at(now);
        let abbrev = self.short_label(now);
        let offset_str = format_utc_offset(off.local_minus_utc());
        let dt = now.with_timezone(&off).format("%Y-%m-%d %H:%M:%S");
        if abbrev == offset_str || (self.is_utc() && offset_str == "UTC") {
            format!("{dt} {offset_str}")
        } else {
            format!("{dt} {abbrev} ({offset_str})")
        }
    }

    /// Formats a naive timestamp interpreted as UTC.
    #[must_use]
    pub fn format_naive_utc(&self, naive: NaiveDateTime) -> String {
        self.format_datetime(naive.and_utc())
    }
}

impl fmt::Display for DisplayTimezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical_id())
    }
}

impl FromStr for DisplayTimezone {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl Serialize for DisplayTimezone {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.canonical_id())
    }
}

impl<'de> Deserialize<'de> for DisplayTimezone {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw).unwrap_or(Self::Local))
    }
}

/// Formats an offset in seconds as `UTC` (for 0) or `UTC+HH:MM` / `UTC-HH:MM`.
#[must_use]
pub fn format_utc_offset(offset_secs: i32) -> String {
    if offset_secs == 0 {
        return "UTC".to_string();
    }
    format!("UTC{}", format_signed_hhmm(offset_secs))
}

fn format_signed_hhmm(offset_secs: i32) -> String {
    let sign = if offset_secs >= 0 { '+' } else { '-' };
    let abs = offset_secs.unsigned_abs();
    let hours = abs / 3600;
    let mins = (abs % 3600) / 60;
    format!("{sign}{hours:02}:{mins:02}")
}

/// Parses fixed offset strings like `"+01:00"`, `"-0500"`, `"UTC+2"`, `"GMT-03:30"`, `"+05:30"`.
fn parse_fixed_offset(raw: &str) -> Option<i32> {
    let s = raw.trim();
    let body = s
        .strip_prefix("UTC")
        .or_else(|| s.strip_prefix("utc"))
        .or_else(|| s.strip_prefix("GMT"))
        .or_else(|| s.strip_prefix("gmt"))
        .unwrap_or(s)
        .trim();

    let (sign, rest) = if let Some(r) = body.strip_prefix('+') {
        (1i32, r)
    } else {
        (-1i32, body.strip_prefix('-')?)
    };

    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }

    let (hours, mins): (i32, i32) = if let Some((h, m)) = rest.split_once(':') {
        if m.len() != 2 || m.contains(':') {
            return None;
        }
        (h.parse().ok()?, m.parse().ok()?)
    } else if rest.len() <= 2 {
        (rest.parse().ok()?, 0)
    } else if rest.len() == 4 {
        (rest[..2].parse().ok()?, rest[2..].parse().ok()?)
    } else {
        return None;
    };

    if hours > 14 || mins >= 60 || (hours == 14 && mins > 0) {
        return None;
    }
    Some(sign * (hours * 3600 + mins * 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parses_local_utc_fixed_and_iana() {
        assert_eq!(
            DisplayTimezone::parse("local").unwrap(),
            DisplayTimezone::Local
        );
        assert_eq!(DisplayTimezone::parse("UTC").unwrap(), DisplayTimezone::Utc);
        assert_eq!(
            DisplayTimezone::parse("+00:00").unwrap(),
            DisplayTimezone::Utc
        );
        assert_eq!(
            DisplayTimezone::parse("+05:30").unwrap(),
            DisplayTimezone::Fixed {
                offset_secs: 19_800
            }
        );
        assert_eq!(
            DisplayTimezone::parse("UTC-4").unwrap(),
            DisplayTimezone::Fixed {
                offset_secs: -14_400
            }
        );
        assert_eq!(
            DisplayTimezone::parse("-0500").unwrap(),
            DisplayTimezone::Fixed {
                offset_secs: -18_000
            }
        );
        assert!(DisplayTimezone::parse("Invalid/Zone_Nope").is_err());
        assert!(DisplayTimezone::parse("+25:00").is_err());
        assert!(DisplayTimezone::parse("").is_err());
    }

    #[test]
    fn formats_fixed_offset_and_utc_consistently() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 28, 16, 30, 45).unwrap();
        assert_eq!(
            DisplayTimezone::Utc.format_datetime(ts),
            "2026-12-28 16:30 UTC"
        );
        assert_eq!(
            DisplayTimezone::Utc.format_datetime_secs(ts),
            "2026-12-28 16:30:45 UTC"
        );
        let tz = DisplayTimezone::Fixed { offset_secs: 3600 };
        assert_eq!(tz.format_datetime(ts), "2026-12-28 17:30 UTC+01:00");
        assert_eq!(tz.format_clock_hm(ts), "17:30 UTC+01:00");
    }

    #[test]
    fn iana_handles_summer_and_winter_dst() {
        let Ok(ny) = DisplayTimezone::parse("America/New_York") else {
            return; // skip on tzdb-less minimal containers
        };
        let winter = Utc.with_ymd_and_hms(2026, 1, 15, 17, 0, 0).unwrap();
        let summer = Utc.with_ymd_and_hms(2026, 7, 15, 17, 0, 0).unwrap();
        assert_eq!(ny.fixed_offset_at(winter).local_minus_utc(), -5 * 3600);
        assert_eq!(ny.fixed_offset_at(summer).local_minus_utc(), -4 * 3600);
    }

    #[test]
    fn serde_round_trips_as_string() {
        let tz = DisplayTimezone::Fixed { offset_secs: 7200 };
        let json = serde_json::to_string(&tz).unwrap();
        assert_eq!(json, "\"+02:00\"");
        let parsed: DisplayTimezone = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, tz);
        let fallback: DisplayTimezone = serde_json::from_str("\"Not/Real\"").unwrap();
        assert_eq!(fallback, DisplayTimezone::Local);
    }
}
