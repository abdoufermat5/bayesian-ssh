use super::*;

#[test]
fn toast_stack_caps_visible_count_and_deduplicates() {
    let mut stack = ToastStack::new();
    stack.push(ToastLevel::Success, "Connected to prod-api-01");
    stack.push(ToastLevel::Success, "Connected to prod-api-01");
    assert_eq!(stack.items().len(), 1);

    stack.push(ToastLevel::Info, "Switched theme");
    stack.push(ToastLevel::Warning, "Shell exited");
    stack.push(ToastLevel::Error, "Connect failed: timeout");
    assert_eq!(stack.items().len(), MAX_VISIBLE_TOASTS);
    assert_eq!(stack.items().last().unwrap().level, ToastLevel::Error);
    assert_eq!(stack.items().last().unwrap().title, "Connect failed");
    assert_eq!(
        stack.items().last().unwrap().detail.as_deref(),
        Some("timeout")
    );
}

#[test]
fn infer_level_classifies_errors_warnings_and_successes() {
    assert_eq!(
        infer_toast_level("Connect failed (api-01): permission denied"),
        ToastLevel::Error
    );
    assert_eq!(
        infer_toast_level("Host / IP is required"),
        ToastLevel::Error
    );
    assert_eq!(
        infer_toast_level("Shell session exited (status 1)"),
        ToastLevel::Warning
    );
    assert_eq!(
        infer_toast_level("Connected to prod-api-01"),
        ToastLevel::Success
    );
    assert_eq!(
        infer_toast_level("Switched live theme to Aether Night"),
        ToastLevel::Info
    );
}

#[test]
fn hovered_toast_does_not_expire() {
    let mut stack = ToastStack::new();
    stack.push(ToastLevel::Info, "Copied selection");
    let id = stack.items()[0].id;
    stack.set_hovered(id, true);
    stack.items[0].elapsed = Duration::from_secs(10);
    assert!(!stack.items[0].is_expired());

    stack.set_hovered(id, false);
    assert!(stack.items[0].is_expired());
}

#[test]
fn steady_phase_toast_throttles_repaints_to_progress_cadence() {
    let mut stack = ToastStack::new();
    stack.push(ToastLevel::Info, "Saved configuration");
    // Move toast into steady middle phase (past 210ms enter, well before 240ms exit).
    stack.items[0].elapsed = Duration::from_millis(1000);
    stack.since_last_paint = Duration::ZERO;
    stack.last_tick = Instant::now() - Duration::from_millis(16);

    // 16ms tick in steady state should NOT request a full workspace repaint.
    assert!(!stack.tick(false));

    // After >= 100ms accumulated, a progress bar repaint is requested once.
    stack.last_tick = Instant::now() - Duration::from_millis(90);
    assert!(stack.tick(false));
    assert_eq!(stack.since_last_paint, Duration::ZERO);
}
