//! Zero-dependency 5-field POSIX cron, preset, and one-shot schedule parser.

use anyhow::{Context, Result, anyhow, bail};
use chrono::{
    DateTime, Datelike, Local, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat, TimeDelta,
    TimeZone, Timelike, Utc,
};

use crate::models::{ScheduleKind, SchedulePreset, ScheduleTimezone};

const MONTH_NAMES: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const DOW_NAMES: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

/// Parsed 5-field POSIX cron specification (`minute hour dom month dow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronSpec {
    minutes: u64,
    hours: u32,
    dom: u32,
    months: u16,
    dow: u8,
    dom_restricted: bool,
    dow_restricted: bool,
    raw_fields: [String; 5],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Numeric,
    Month,
    Dow,
}

type FieldSpec = (&'static str, u32, u32, FieldKind);

const FIELD_SPECS: [FieldSpec; 5] = [
    ("minute", 0, 59, FieldKind::Numeric),
    ("hour", 0, 23, FieldKind::Numeric),
    ("day-of-month", 1, 31, FieldKind::Numeric),
    ("month", 1, 12, FieldKind::Month),
    ("day-of-week", 0, 7, FieldKind::Dow),
];

impl CronSpec {
    /// Parse a 5-field POSIX cron expression (`minute hour dom month dow`).
    pub fn parse(expr: &str) -> Result<Self> {
        parse_cron(expr)
    }

    /// True if `dt` (truncated to minute) satisfies all five cron fields.
    pub fn matches_naive(&self, dt: NaiveDateTime) -> bool {
        self.matches_month(dt.month())
            && self.matches_day(dt.date())
            && self.matches_hour(dt.hour())
            && self.matches_minute(dt.minute())
    }

    pub fn matches_minute(&self, minute: u32) -> bool {
        minute <= 59 && (self.minutes & (1u64 << minute)) != 0
    }

    pub fn matches_hour(&self, hour: u32) -> bool {
        hour <= 23 && (self.hours & (1u32 << hour)) != 0
    }

    pub fn matches_month(&self, month: u32) -> bool {
        (1..=12).contains(&month) && (self.months & (1u16 << month)) != 0
    }

    /// Evaluate day-of-month and day-of-week using standard POSIX OR semantics
    /// when both DOM and DOW are restricted, and AND otherwise.
    pub fn matches_day(&self, date: NaiveDate) -> bool {
        let dom_match = (self.dom & (1u32 << date.day())) != 0;
        let dow_match = (self.dow & (1u8 << date.weekday().num_days_from_sunday())) != 0;
        match (self.dom_restricted, self.dow_restricted) {
            (true, true) => dom_match || dow_match,
            (true, false) => dom_match,
            (false, true) => dow_match,
            (false, false) => true,
        }
    }

    /// Compute the next execution instant strictly after `after_utc`.
    pub fn next_after(
        &self,
        tz: ScheduleTimezone,
        after_utc: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>> {
        match tz {
            ScheduleTimezone::Utc => self.next_after_tz(&Utc, after_utc),
            ScheduleTimezone::Local => self.next_after_tz(&Local, after_utc),
        }
    }

    pub(crate) fn next_after_tz<Tz: TimeZone>(
        &self,
        tz: &Tz,
        after_utc: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>> {
        Ok(self.find_next_in_tz(tz, after_utc))
    }

    fn find_next_in_tz<Tz: TimeZone>(
        &self,
        tz: &Tz,
        after_utc: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let base = after_utc.with_timezone(tz).naive_local();
        let mut cur = base
            .with_second(0)?
            .with_nanosecond(0)?
            .checked_add_signed(TimeDelta::minutes(1))?;
        let max_year = cur.year().saturating_add(8);

        while cur.year() <= max_year {
            if !self.matches_month(cur.month()) {
                let (ny, nm) = match next_bit(u64::from(self.months), 1, 12, cur.month() as i32) {
                    Some(m) => (cur.year(), m),
                    None => (
                        cur.year().saturating_add(1),
                        next_bit(u64::from(self.months), 1, 12, 0)?,
                    ),
                };
                if ny > max_year {
                    return None;
                }
                cur = NaiveDate::from_ymd_opt(ny, nm, 1)?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.matches_day(cur.date()) {
                cur = cur.date().succ_opt()?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.matches_hour(cur.hour()) {
                cur = match next_bit(u64::from(self.hours), 0, 23, cur.hour() as i32) {
                    Some(h) => cur.date().and_hms_opt(h, 0, 0)?,
                    None => cur.date().succ_opt()?.and_hms_opt(0, 0, 0)?,
                };
                continue;
            }
            if !self.matches_minute(cur.minute()) {
                cur = match next_bit(self.minutes, 0, 59, cur.minute() as i32) {
                    Some(m) => cur.date().and_hms_opt(cur.hour(), m, 0)?,
                    None => cur
                        .date()
                        .and_hms_opt(cur.hour(), 0, 0)?
                        .checked_add_signed(TimeDelta::hours(1))?,
                };
                continue;
            }
            match tz.from_local_datetime(&cur) {
                LocalResult::Single(dt) if dt.with_timezone(&Utc) > after_utc => {
                    return Some(dt.with_timezone(&Utc));
                }
                LocalResult::Ambiguous(e, l) => {
                    if let Some(u) = [e, l]
                        .into_iter()
                        .map(|d| d.with_timezone(&Utc))
                        .find(|&u| u > after_utc)
                    {
                        return Some(u);
                    }
                }
                LocalResult::Single(_) | LocalResult::None => {}
            }
            cur = cur.checked_add_signed(TimeDelta::minutes(1))?;
        }
        None
    }
}

fn next_bit(mask: u64, min: u32, max: u32, after_exclusive: i32) -> Option<u32> {
    if after_exclusive >= max as i32 {
        return None;
    }
    let start = (after_exclusive + 1).max(min as i32) as u32;
    let tail = mask >> start;
    (tail != 0)
        .then(|| start + tail.trailing_zeros())
        .filter(|&b| b <= max)
}

/// Parse a 5-field POSIX cron expression (`minute hour dom month dow`).
pub fn parse_cron(expr: &str) -> Result<CronSpec> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        bail!("cron expression must have 5 fields, got {}", parts.len());
    }
    let (minutes, _) = parse_field(parts[0], FIELD_SPECS[0])?;
    let (hours, _) = parse_field(parts[1], FIELD_SPECS[1])?;
    let (dom, dom_star) = parse_field(parts[2], FIELD_SPECS[2])?;
    let (months, _) = parse_field(parts[3], FIELD_SPECS[3])?;
    let (dow, dow_star) = parse_field(parts[4], FIELD_SPECS[4])?;
    Ok(CronSpec {
        minutes,
        hours: hours as u32,
        dom: dom as u32,
        months: months as u16,
        dow: dow as u8,
        dom_restricted: !dom_star,
        dow_restricted: !dow_star,
        raw_fields: std::array::from_fn(|i| parts[i].to_string()),
    })
}

fn parse_field(raw: &str, spec: FieldSpec) -> Result<(u64, bool)> {
    let (name, min, max, kind) = spec;
    if raw == "*" {
        let mask = (min..=max).fold(0u64, |m, v| m | (1u64 << norm_val(v, kind)));
        return Ok((mask, true));
    }
    let mut mask = 0u64;
    for segment in raw.split(',') {
        if segment.is_empty() {
            bail!("empty list item in {name} field '{raw}'");
        }
        parse_segment(segment, spec, &mut mask)?;
    }
    if mask == 0 {
        bail!("{name} field '{raw}' matched no values");
    }
    Ok((mask, false))
}

fn parse_segment(segment: &str, spec: FieldSpec, mask: &mut u64) -> Result<()> {
    let (name, min, max, kind) = spec;
    let (base, step) = match segment.split_once('/') {
        Some((b, s)) => {
            if s.contains('/') {
                bail!("invalid step syntax '{segment}' in {name}");
            }
            let n: u32 = s
                .parse()
                .with_context(|| format!("invalid step '{s}' in {name}"))?;
            if n == 0 {
                bail!("step must be >= 1 in {name} '{segment}'");
            }
            (b, Some(n))
        }
        None => (segment, None),
    };
    let (start, end) = if base == "*" {
        (min, max)
    } else if let Some((a, b)) = base.split_once('-') {
        if a.is_empty() || b.is_empty() || b.contains('-') {
            bail!("invalid range '{segment}' in {name}");
        }
        let s = parse_atom(a, spec, false)?;
        let e = parse_atom(b, spec, s > 0)?;
        if s > e {
            bail!("reversed range {s}-{e} in {name} '{segment}'");
        }
        (s, e)
    } else {
        let v = parse_atom(base, spec, false)?;
        (v, if step.is_some() { max } else { v })
    };
    for v in (start..=end).step_by(step.unwrap_or(1) as usize) {
        *mask |= 1u64 << norm_val(v, kind);
    }
    Ok(())
}

fn parse_atom(token: &str, (name, min, max, kind): FieldSpec, sun_as_seven: bool) -> Result<u32> {
    if let Ok(n) = token.parse::<u32>() {
        if n < min || n > max {
            bail!("value {n} out of range {min}..={max} in {name}");
        }
        return Ok(n);
    }
    match kind {
        FieldKind::Month => MONTH_NAMES
            .iter()
            .position(|m| m.eq_ignore_ascii_case(token))
            .map(|i| (i + 1) as u32)
            .ok_or_else(|| anyhow!("invalid month token '{token}'")),
        FieldKind::Dow => DOW_NAMES
            .iter()
            .position(|d| d.eq_ignore_ascii_case(token))
            .map(|i| if i == 0 && sun_as_seven { 7 } else { i as u32 })
            .ok_or_else(|| anyhow!("invalid day-of-week token '{token}'")),
        FieldKind::Numeric => Err(anyhow!("invalid value '{token}' in {name}")),
    }
}

const fn norm_val(v: u32, kind: FieldKind) -> u32 {
    if matches!(kind, FieldKind::Dow) {
        v % 7
    } else {
        v
    }
}

fn parse_relative_delay(expr: &str) -> Result<TimeDelta> {
    let trimmed = expr.trim();
    let rest = trimmed
        .strip_prefix('+')
        .ok_or_else(|| anyhow!("relative delay must start with '+'"))?;
    if rest.len() < 2 {
        bail!("invalid relative delay '{expr}'");
    }
    let (digits, unit) = rest.split_at(rest.len() - 1);
    let amount: i64 = digits
        .parse()
        .with_context(|| format!("invalid relative delay '{expr}'"))?;
    if amount <= 0 {
        bail!("relative delay must be positive in '{expr}'");
    }
    let mult = match unit.to_ascii_lowercase().as_str() {
        "s" => 1i64,
        "m" => 60i64,
        "h" => 3600i64,
        "d" => 86_400i64,
        _ => bail!("unsupported relative delay unit '{unit}' in '{expr}'"),
    };
    let secs = amount
        .checked_mul(mult)
        .ok_or_else(|| anyhow!("relative delay '{expr}' overflows"))?;
    TimeDelta::try_seconds(secs).ok_or_else(|| anyhow!("relative delay '{expr}' out of range"))
}

fn parse_once_instant(expr: &str, reference_utc: Option<DateTime<Utc>>) -> Result<DateTime<Utc>> {
    let trimmed = expr.trim();
    if trimmed.starts_with('+') {
        let delta = parse_relative_delay(trimmed)?;
        let base = reference_utc
            .ok_or_else(|| anyhow!("relative one-shot '{expr}' requires reference time"))?;
        return base
            .checked_add_signed(delta)
            .ok_or_else(|| anyhow!("timestamp overflow for '{expr}'"));
    }
    let dt = DateTime::parse_from_rfc3339(trimmed)
        .with_context(|| format!("invalid RFC3339 timestamp '{trimmed}'"))?;
    Ok(dt.with_timezone(&Utc))
}

fn resolve_cron_spec(kind: ScheduleKind, expr: &str) -> Result<CronSpec> {
    match kind {
        ScheduleKind::Cron => parse_cron(expr),
        ScheduleKind::Preset => {
            let preset = SchedulePreset::parse(expr)
                .ok_or_else(|| anyhow!("unknown schedule preset '{}'", expr.trim()))?;
            parse_cron(preset.cron_expr())
        }
        ScheduleKind::Once => bail!("expected cron or preset schedule kind"),
    }
}

/// Normalize user-supplied schedule input into canonical stored form.
pub fn normalize_schedule_input(
    kind: ScheduleKind,
    expr: &str,
    now_utc: DateTime<Utc>,
) -> Result<String> {
    match kind {
        ScheduleKind::Cron => Ok(parse_cron(expr)?.raw_fields.join(" ")),
        ScheduleKind::Preset => SchedulePreset::parse(expr)
            .map(|p| p.as_str().to_string())
            .ok_or_else(|| anyhow!("unknown schedule preset '{}'", expr.trim())),
        ScheduleKind::Once => {
            Ok(parse_once_instant(expr, Some(now_utc))?
                .to_rfc3339_opts(SecondsFormat::AutoSi, true))
        }
    }
}

/// Validate a schedule expression for the given `ScheduleKind`.
pub fn validate_schedule(kind: ScheduleKind, expr: &str) -> Result<()> {
    match kind {
        ScheduleKind::Cron | ScheduleKind::Preset => resolve_cron_spec(kind, expr).map(|_| ()),
        ScheduleKind::Once if expr.trim().starts_with('+') => {
            parse_relative_delay(expr).map(|_| ())
        }
        ScheduleKind::Once => parse_once_instant(expr, None).map(|_| ()),
    }
}

/// Compute the next scheduled execution timestamp strictly after `after_utc`.
pub fn next_run_after(
    kind: ScheduleKind,
    expr: &str,
    tz: ScheduleTimezone,
    after_utc: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    match kind {
        ScheduleKind::Cron | ScheduleKind::Preset => {
            resolve_cron_spec(kind, expr)?.next_after(tz, after_utc)
        }
        ScheduleKind::Once => {
            let target = parse_once_instant(expr, Some(after_utc))?;
            Ok((target > after_utc).then_some(target))
        }
    }
}

/// Compute up to `count` upcoming scheduled execution timestamps strictly after `from_utc`.
pub fn next_runs(
    kind: ScheduleKind,
    expr: &str,
    tz: ScheduleTimezone,
    from_utc: DateTime<Utc>,
    count: usize,
) -> Result<Vec<DateTime<Utc>>> {
    if kind == ScheduleKind::Once {
        validate_schedule(kind, expr)?;
        return Ok(if count == 0 {
            Vec::new()
        } else {
            next_run_after(kind, expr, tz, from_utc)?
                .into_iter()
                .collect()
        });
    }
    let spec = resolve_cron_spec(kind, expr)?;
    let mut runs = Vec::with_capacity(count);
    let mut cursor = from_utc;
    for _ in 0..count {
        let Some(next) = spec.next_after(tz, cursor)? else {
            break;
        };
        runs.push(next);
        cursor = next;
    }
    Ok(runs)
}

/// Produce a concise, human-readable description of a schedule expression.
pub fn describe_human(kind: ScheduleKind, expr: &str, tz: ScheduleTimezone) -> String {
    let tz_label = if tz == ScheduleTimezone::Local {
        "local"
    } else {
        "UTC"
    };
    match kind {
        ScheduleKind::Preset => SchedulePreset::parse(expr).map_or_else(
            || format!("Unknown preset '{}' ({tz_label})", expr.trim()),
            |p| format!("{} ({tz_label})", p.label()),
        ),
        ScheduleKind::Cron => parse_cron(expr).map_or_else(
            |_| format!("Invalid cron '{}' ({tz_label})", expr.trim()),
            |s| format!("{} ({tz_label})", describe_cron_spec(&s)),
        ),
        ScheduleKind::Once => {
            let trimmed = expr.trim();
            if let Some(rest) = trimmed.strip_prefix('+') {
                return parse_relative_delay(trimmed).map_or_else(
                    |_| format!("Invalid one-shot schedule '{trimmed}'"),
                    |_| format!("Once in {rest}"),
                );
            }
            match parse_once_instant(trimmed, None) {
                Ok(ts) if tz == ScheduleTimezone::Utc => {
                    format!("Once at {}", ts.to_rfc3339_opts(SecondsFormat::Secs, true))
                }
                Ok(ts) => format!(
                    "Once at {} (local)",
                    ts.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S %:z")
                ),
                Err(_) => format!("Invalid one-shot schedule '{trimmed}'"),
            }
        }
    }
}

fn describe_cron_spec(spec: &CronSpec) -> String {
    let [min, hour, dom, month, dow] = &spec.raw_fields;
    let m_num = min.parse::<u32>().ok();
    let h_num = hour.parse::<u32>().ok();
    match (
        min.as_str(),
        m_num,
        h_num,
        dom.as_str(),
        month.as_str(),
        dow.as_str(),
    ) {
        ("*", _, _, "*", "*", "*") if hour == "*" => "Every minute".to_string(),
        (m, _, _, "*", "*", "*") if hour == "*" && m.starts_with("*/") => {
            format!("Every {} minutes", &m[2..])
        }
        (_, Some(m), _, "*", "*", "*") if hour == "*" => format!("Hourly at :{m:02}"),
        (_, Some(m), Some(h), "*", "*", "*") => format!("Daily at {h:02}:{m:02}"),
        (_, Some(m), Some(h), "*", "*", dw) => format!("At {h:02}:{m:02} on {dw}"),
        (_, Some(m), Some(h), dm, "*", "*") => format!("Monthly on day {dm} at {h:02}:{m:02}"),
        _ => format!("Cron '{}'", spec.raw_fields.join(" ")),
    }
}
