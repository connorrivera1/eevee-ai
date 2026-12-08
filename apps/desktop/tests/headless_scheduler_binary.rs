use std::process::Command;

#[test]
fn dedicated_scheduler_binary_has_no_gui_fallback() {
    let output = Command::new(env!("CARGO_BIN_EXE_eevee-scheduler"))
        .output()
        .expect("run dedicated scheduler binary");

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("only accepts --scheduler-tick [--preflight]")
    );
}
