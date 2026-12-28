use super::*;
use crate::models::{ScheduleKind, SchedulePreset, ScheduleTimezone};
use chrono::{DateTime, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};

fn utc(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, hh, mm, ss).unwrap()
}

fn ndt(y: i32, m: u32, d: u32, hh: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(hh, 0, 0)
        .unwrap()
}

/// Deterministic mock timezone simulating US Eastern DST on 2026-03-08 and 2026-11-01.
#[derive(Debug, Clone, Copy)]
struct MockEasternTz;

impl TimeZone for MockEasternTz {
    type Offset = FixedOffset;

    fn from_offset(_offset: &Self::Offset) -> Self {
        Self
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<Self::Offset> {
        self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<Self::Offset> {
        let edt = FixedOffset::west_opt(4 * 3600).unwrap();
        let est = FixedOffset::west_opt(5 * 3600).unwrap();
        if *local >= ndt(2026, 3, 8, 2) && *local < ndt(2026, 3, 8, 3) {
            return LocalResult::None;
        }
        if *local >= ndt(2026, 11, 1, 1) && *local < ndt(2026, 11, 1, 2) {
            return LocalResult::Ambiguous(edt, est);
        }
        if *local >= ndt(2026, 3, 8, 3) && *local < ndt(2026, 11, 1, 1) {
            LocalResult::Single(edt)
        } else {
            LocalResult::Single(est)
        }
    }

    fn offset_from_utc_date(&self, utc_dt: &NaiveDate) -> Self::Offset {
        self.offset_from_utc_datetime(&utc_dt.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_utc_datetime(&self, utc_dt: &NaiveDateTime) -> Self::Offset {
        let edt = FixedOffset::west_opt(4 * 3600).unwrap();
        let est = FixedOffset::west_opt(5 * 3600).unwrap();
        if *utc_dt >= ndt(2026, 3, 8, 7) && *utc_dt < ndt(2026, 11, 1, 6) {
            edt
        } else {
            est
        }
    }
}

#[test]
fn parses_posix_cron_syntax_variants() {
    let spec = parse_cron("0,15,30-45/5  */6  1-10/3  JAN,mar,DEC  MON-FRI").unwrap();
    for m in [0, 15, 30, 35, 40, 45] {
        assert!(spec.matches_minute(m));
    }
    assert!(!spec.matches_minute(1) && !spec.matches_minute(31));
    for h in [0, 6, 12, 18] {
        assert!(spec.matches_hour(h));
    }
    assert!(!spec.matches_hour(7));
    for mon in [1, 3, 12] {
        assert!(spec.matches_month(mon));
    }
    assert!(!spec.matches_month(2));

    let norm = normalize_schedule_input(
        ScheduleKind::Cron,
        "  */5\t *   * *   * ",
        utc(2026, 1, 1, 0, 0, 0),
    )
    .unwrap();
    assert_eq!(norm, "*/5 * * * *");
}

#[test]
fn supports_sunday_0_and_7_and_named_days_and_months() {
    let sun0 = parse_cron("0 3 * * 0").unwrap();
    let sun7 = parse_cron("0 3 * * 7").unwrap();
    let sun_name = parse_cron("0 3 * * sun").unwrap();
    let sunday = utc(2026, 12, 27, 3, 0, 0).naive_utc();
    assert!(
        sun0.matches_naive(sunday) && sun7.matches_naive(sunday) && sun_name.matches_naive(sunday)
    );
    assert!(
        !parse_cron("0 3 * * sun-sun")
            .unwrap()
            .matches_naive(utc(2026, 12, 28, 3, 0, 0).naive_utc())
    );

    let weekend_num = parse_cron("0 8 * * 5-7").unwrap();
    let weekend_named = parse_cron("0 8 * * fri-sun").unwrap();
    for day in [25, 26, 27] {
        let dt = utc(2026, 12, day, 8, 0, 0).naive_utc();
        assert!(weekend_num.matches_naive(dt) && weekend_named.matches_naive(dt));
    }
    assert!(!weekend_named.matches_naive(utc(2026, 12, 28, 8, 0, 0).naive_utc()));

    let all_months = parse_cron("0 0 1 jan,Feb,MAR,apr,May,jun,jul,aug,sep,oct,nov,DEC *").unwrap();
    assert!((1..=12).all(|m| all_months.matches_month(m)));

    let step_from_val = parse_cron("5/20 * * * *").unwrap();
    assert!(
        step_from_val.matches_minute(5)
            && step_from_val.matches_minute(25)
            && step_from_val.matches_minute(45)
    );
    assert!(!step_from_val.matches_minute(0));
}

#[test]
fn posix_dom_and_dow_or_semantics() {
    let both = next_runs(
        ScheduleKind::Cron,
        "0 9 15 * 1",
        ScheduleTimezone::Utc,
        utc(2026, 6, 7, 0, 0, 0),
        4,
    )
    .unwrap();
    assert_eq!(
        both,
        vec![
            utc(2026, 6, 8, 9, 0, 0),
            utc(2026, 6, 15, 9, 0, 0),
            utc(2026, 6, 22, 9, 0, 0),
            utc(2026, 6, 29, 9, 0, 0)
        ]
    );
    assert_eq!(
        next_run_after(
            ScheduleKind::Cron,
            "0 9 15 * 1",
            ScheduleTimezone::Utc,
            utc(2026, 7, 13, 10, 0, 0)
        )
        .unwrap(),
        Some(utc(2026, 7, 15, 9, 0, 0))
    );

    let dom_only = next_runs(
        ScheduleKind::Cron,
        "0 9 15 * *",
        ScheduleTimezone::Utc,
        utc(2026, 6, 7, 0, 0, 0),
        2,
    )
    .unwrap();
    assert_eq!(
        dom_only,
        vec![utc(2026, 6, 15, 9, 0, 0), utc(2026, 7, 15, 9, 0, 0)]
    );

    let dow_only = next_runs(
        ScheduleKind::Cron,
        "0 9 * * 1",
        ScheduleTimezone::Utc,
        utc(2026, 6, 14, 0, 0, 0),
        2,
    )
    .unwrap();
    assert_eq!(
        dow_only,
        vec![utc(2026, 6, 15, 9, 0, 0), utc(2026, 6, 22, 9, 0, 0)]
    );

    let step_dom = parse_cron("0 9 */2 * 1").unwrap();
    assert!(step_dom.matches_day(NaiveDate::from_ymd_opt(2026, 6, 8).unwrap()));
    assert!(!step_dom.matches_day(NaiveDate::from_ymd_opt(2026, 6, 2).unwrap()));
    assert!(step_dom.matches_day(NaiveDate::from_ymd_opt(2026, 6, 3).unwrap()));
}

#[test]
fn leap_day_and_impossible_dates_handled_cleanly() {
    assert_eq!(
        next_run_after(
            ScheduleKind::Cron,
            "0 0 29 2 *",
            ScheduleTimezone::Utc,
            utc(2024, 3, 1, 0, 0, 0)
        )
        .unwrap(),
        Some(utc(2028, 2, 29, 0, 0, 0))
    );
    assert_eq!(
        next_run_after(
            ScheduleKind::Cron,
            "0 0 29 2 *",
            ScheduleTimezone::Utc,
            utc(2096, 3, 1, 0, 0, 0)
        )
        .unwrap(),
        Some(utc(2104, 2, 29, 0, 0, 0))
    );
    assert_eq!(
        next_run_after(
            ScheduleKind::Cron,
            "0 0 31 2 *",
            ScheduleTimezone::Utc,
            utc(2026, 1, 1, 0, 0, 0)
        )
        .unwrap(),
        None
    );
}

#[test]
fn presets_parse_normalize_and_compute_next_runs() {
    let now = utc(2026, 6, 1, 0, 0, 0);
    for preset in SchedulePreset::ALL {
        validate_schedule(ScheduleKind::Preset, preset.as_str()).unwrap();
        assert_eq!(
            normalize_schedule_input(ScheduleKind::Preset, preset.as_str(), now).unwrap(),
            preset.as_str()
        );
    }
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Preset, "@hourly", now).unwrap(),
        "hourly"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Preset, "@daily", now).unwrap(),
        "daily_0200"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Preset, "@weekly", now).unwrap(),
        "weekly_sun"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Preset, "every-15m", now).unwrap(),
        "every_15m"
    );

    let runs = next_runs(
        ScheduleKind::Preset,
        "every_5m",
        ScheduleTimezone::Utc,
        utc(2026, 6, 1, 12, 0, 0),
        3,
    )
    .unwrap();
    assert_eq!(
        runs,
        vec![
            utc(2026, 6, 1, 12, 5, 0),
            utc(2026, 6, 1, 12, 10, 0),
            utc(2026, 6, 1, 12, 15, 0)
        ]
    );
}

#[test]
fn oneshot_relative_and_absolute_normalization_and_runs() {
    let now = utc(2026, 12, 28, 12, 0, 0);
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Once, "+90s", now).unwrap(),
        "2026-12-28T12:01:30Z"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Once, "+30m", now).unwrap(),
        "2026-12-28T12:30:00Z"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Once, "+2h", now).unwrap(),
        "2026-12-28T14:00:00Z"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Once, "+1d", now).unwrap(),
        "2026-12-29T12:00:00Z"
    );
    assert_eq!(
        normalize_schedule_input(ScheduleKind::Once, "2026-12-28T15:30:00+02:00", now).unwrap(),
        "2026-12-28T13:30:00Z"
    );

    validate_schedule(ScheduleKind::Once, "+30m").unwrap();
    validate_schedule(ScheduleKind::Once, "2026-12-28T15:30:00Z").unwrap();

    let future = "2026-12-28T12:30:00Z";
    assert_eq!(
        next_run_after(ScheduleKind::Once, future, ScheduleTimezone::Utc, now).unwrap(),
        Some(utc(2026, 12, 28, 12, 30, 0))
    );
    assert_eq!(
        next_runs(ScheduleKind::Once, future, ScheduleTimezone::Utc, now, 5).unwrap(),
        vec![utc(2026, 12, 28, 12, 30, 0)]
    );
    assert_eq!(
        next_run_after(
            ScheduleKind::Once,
            future,
            ScheduleTimezone::Utc,
            utc(2026, 12, 28, 12, 30, 0)
        )
        .unwrap(),
        None
    );
    assert!(
        next_runs(
            ScheduleKind::Once,
            future,
            ScheduleTimezone::Utc,
            utc(2026, 12, 28, 13, 0, 0),
            5
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn next_runs_respects_count_and_strict_ordering() {
    let from = utc(2026, 6, 1, 10, 0, 15);
    assert!(
        next_runs(
            ScheduleKind::Cron,
            "*/10 * * * *",
            ScheduleTimezone::Utc,
            from,
            0
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(
        next_runs(
            ScheduleKind::Cron,
            "*/10 * * * *",
            ScheduleTimezone::Utc,
            from,
            4
        )
        .unwrap(),
        vec![
            utc(2026, 6, 1, 10, 10, 0),
            utc(2026, 6, 1, 10, 20, 0),
            utc(2026, 6, 1, 10, 30, 0),
            utc(2026, 6, 1, 10, 40, 0)
        ]
    );
}

#[test]
fn dst_spring_forward_and_fall_back_handled_safely() {
    let before_gap = utc(2026, 3, 8, 6, 55, 0); // 01:55 EST
    assert_eq!(
        parse_cron("30 2 * * *")
            .unwrap()
            .next_after_tz(&MockEasternTz, before_gap)
            .unwrap(),
        Some(utc(2026, 3, 9, 6, 30, 0))
    );
    assert_eq!(
        parse_cron("*/15 * * * *")
            .unwrap()
            .next_after_tz(&MockEasternTz, before_gap)
            .unwrap(),
        Some(utc(2026, 3, 8, 7, 0, 0))
    );

    let before_ambig = utc(2026, 11, 1, 4, 30, 0); // 00:30 EDT
    let daily_0130 = parse_cron("30 1 * * *").unwrap();
    let first_0130 = daily_0130
        .next_after_tz(&MockEasternTz, before_ambig)
        .unwrap();
    assert_eq!(first_0130, Some(utc(2026, 11, 1, 5, 30, 0))); // earliest()
    assert_eq!(
        daily_0130
            .next_after_tz(&MockEasternTz, first_0130.unwrap())
            .unwrap(),
        Some(utc(2026, 11, 2, 6, 30, 0))
    );

    let in_second_pass = utc(2026, 11, 1, 6, 10, 0); // 01:10 EST
    assert_eq!(
        parse_cron("45 1 * * *")
            .unwrap()
            .next_after_tz(&MockEasternTz, in_second_pass)
            .unwrap(),
        Some(utc(2026, 11, 1, 6, 45, 0))
    );

    let now = utc(2026, 6, 1, 12, 0, 0);
    assert_eq!(
        next_run_after(ScheduleKind::Cron, "0 12 * * *", ScheduleTimezone::Utc, now).unwrap(),
        Some(utc(2026, 6, 2, 12, 0, 0))
    );
    assert!(
        next_run_after(
            ScheduleKind::Cron,
            "0 12 * * *",
            ScheduleTimezone::Local,
            now
        )
        .unwrap()
        .is_some_and(|dt| dt > now)
    );
}

#[test]
fn describe_human_formats_all_schedule_kinds() {
    assert_eq!(
        describe_human(ScheduleKind::Preset, "every_5m", ScheduleTimezone::Utc),
        "Every 5 minutes (UTC)"
    );
    assert_eq!(
        describe_human(ScheduleKind::Preset, "@daily", ScheduleTimezone::Local),
        "Daily at 02:00 (local)"
    );
    assert_eq!(
        describe_human(ScheduleKind::Cron, "*/10 * * * *", ScheduleTimezone::Utc),
        "Every 10 minutes (UTC)"
    );
    assert_eq!(
        describe_human(ScheduleKind::Cron, "30 14 * * *", ScheduleTimezone::Local),
        "Daily at 14:30 (local)"
    );
    assert_eq!(
        describe_human(ScheduleKind::Cron, "15 * * * *", ScheduleTimezone::Utc),
        "Hourly at :15 (UTC)"
    );
    assert_eq!(
        describe_human(ScheduleKind::Once, "+30m", ScheduleTimezone::Utc),
        "Once in 30m"
    );
    assert_eq!(
        describe_human(
            ScheduleKind::Once,
            "2026-12-28T15:00:00Z",
            ScheduleTimezone::Utc
        ),
        "Once at 2026-12-28T15:00:00Z"
    );
    assert!(describe_human(ScheduleKind::Cron, "bad", ScheduleTimezone::Utc).contains("Invalid"));
}

#[test]
fn rejects_invalid_inputs() {
    let invalid_crons = [
        "",
        "* * * *",
        "* * * * * *",
        "@daily",
        "60 * * * *",
        "* 24 * * *",
        "* * 0 * *",
        "* * 32 * *",
        "* * * 0 *",
        "* * * 13 *",
        "* * * * 8",
        "*/0 * * * *",
        "10-5 * * * *",
        "1,,2 * * * *",
        ",1 * * * *",
        "1, * * * *",
        "1/2/3 * * * *",
        "* * * JANU *",
        "* * * * FUNDAY",
        "-1 * * * *",
    ];
    for expr in invalid_crons {
        assert!(parse_cron(expr).is_err(), "expected error for '{expr}'");
        assert!(validate_schedule(ScheduleKind::Cron, expr).is_err());
    }
    assert!(validate_schedule(ScheduleKind::Preset, "every_7m").is_err());
    for bad_once in ["not-a-date", "+0s", "+-5m", "+5w", "30m", "+"] {
        assert!(
            validate_schedule(ScheduleKind::Once, bad_once).is_err(),
            "expected err for '{bad_once}'"
        );
    }
    assert!(
        next_runs(
            ScheduleKind::Cron,
            "bad",
            ScheduleTimezone::Utc,
            utc(2026, 1, 1, 0, 0, 0),
            0
        )
        .is_err()
    );
}
