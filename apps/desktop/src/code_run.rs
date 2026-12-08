//! Running a snippet, to work something out rather than guess at it.
//!
//! # The gap this closes
//!
//! `machine__run_shell` is an allowlist of *observing* commands — `cargo test`,
//! `git log`, `ls`, `cat`. Everything else raises an approval, which is right
//! for `rm` and absurd for arithmetic. So on the realtime path, the one the
//! owner actually talks to, Eevee could not multiply two numbers she was unsure
//! of, parse a date, or check whether a regex matched. On the Hermes path she
//! has had unrestricted `code_execution` all along.
//!
//! That asymmetry is the bug. A capability she holds in one conversation and
//! not the other is worse than not having it, because her prompt is shared and
//! she will offer it in both.
//!
//! # Why this does not go through the shell allowlist
//!
//! The allowlist exists because "an arbitrary shell command is not reversible
//! by any mechanism". That reasoning is about the OWNER'S MACHINE — his files,
//! his processes, his repositories. A snippet in a scratch directory is a
//! different proposition: it computes, prints, and the directory is removed.
//! Conflating the two is what left her unable to do long division.
//!
//! The bound is the sandbox, not a list of blessed programs: a fresh temp
//! directory as the working directory, a hard timeout, a cap on output, and no
//! inherited environment beyond what an interpreter needs to start. It is not a
//! jail — Python can still reach the filesystem, and pretending otherwise would
//! be the dishonest kind of safety. It is the same trust she already has
//! through Hermes, made available where she actually talks.

use std::time::Duration;

use eevee_actions::{FailureCategory, ToolInvocation};
use serde_json::{Value, json};

/// How long a snippet may run.
///
/// She is mid-conversation. Something that has not finished in fifteen seconds
/// is not the quick check she reached for, and the owner is listening to
/// silence while it runs.
const RUN_TIMEOUT: Duration = Duration::from_secs(15);

/// Most output characters returned, per stream.
///
/// Enough for a table or a stack trace; short of a log file she would then read
/// aloud. Truncation is reported rather than hidden.
const MAX_OUTPUT_CHARS: usize = 8_000;

/// Longest snippet accepted.
const MAX_SOURCE_CHARS: usize = 20_000;

fn failure(
    category: FailureCategory,
    code: &str,
    message: impl Into<String>,
    retryable: bool,
) -> eevee_actions::ExecutionFailure {
    eevee_actions::ExecutionFailure {
        category,
        code: code.to_string(),
        message: message.into(),
        retryable,
    }
}

/// The interpreters she may reach for, and the file each snippet lands in.
///
/// A closed set, because the point is "work something out", not "run anything
/// that happens to be installed". Adding one is a line; the absence of a
/// general escape hatch is deliberate.
pub(crate) fn interpreter(language: &str) -> Option<(&'static str, &'static str)> {
    match language.trim().to_ascii_lowercase().as_str() {
        "python" | "python3" | "py" => Some(("python3", "snippet.py")),
        "javascript" | "node" | "js" => Some(("node", "snippet.js")),
        _ => None,
    }
}

/// Cut a stream to something speakable, and say so when it was cut.
pub(crate) fn clip(stream: &[u8]) -> (String, bool) {
    let text = String::from_utf8_lossy(stream);
    let truncated = text.chars().count() > MAX_OUTPUT_CHARS;
    (text.chars().take(MAX_OUTPUT_CHARS).collect(), truncated)
}

/// Run one snippet and report exactly what it printed.
pub(crate) async fn execute_run_code(
    invocation: &ToolInvocation,
) -> Result<Value, eevee_actions::ExecutionFailure> {
    let arguments = &invocation.action.arguments;
    let language = arguments
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("python");
    let (program, filename) = interpreter(language).ok_or_else(|| {
        failure(
            FailureCategory::Input,
            "language_unsupported",
            format!("'{language}' is not one she can run — use python or javascript"),
            false,
        )
    })?;
    let source = arguments
        .get("source")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "source_missing",
                "There is no code to run",
                false,
            )
        })?;
    if source.chars().count() > MAX_SOURCE_CHARS {
        return Err(failure(
            FailureCategory::Input,
            "source_too_long",
            format!("a snippet must be under {MAX_SOURCE_CHARS} characters"),
            false,
        ));
    }

    // A fresh directory per run, removed on every exit path. It is the working
    // directory, so a snippet that writes a file writes it here and it goes.
    let directory = std::env::temp_dir().join(format!(
        "eevee-run-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));
    std::fs::create_dir_all(&directory).map_err(|error| {
        failure(
            FailureCategory::Environment,
            "scratch_unavailable",
            error.to_string(),
            true,
        )
    })?;
    let script = directory.join(filename);
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&directory);
    };
    if let Err(error) = std::fs::write(&script, source) {
        cleanup();
        return Err(failure(
            FailureCategory::Environment,
            "scratch_unwritable",
            error.to_string(),
            true,
        ));
    }

    let started = std::time::Instant::now();
    let output = tokio::time::timeout(
        RUN_TIMEOUT,
        tokio::process::Command::new(program)
            .arg(&script)
            .current_dir(&directory)
            // Not the owner's environment. An interpreter needs a PATH and a
            // HOME to start; it does not need his API keys, and a snippet that
            // printed `os.environ` would otherwise read them out loud.
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", directory.to_string_lossy().to_string())
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await;
    cleanup();

    let output = match output {
        Err(_) => {
            return Err(failure(
                FailureCategory::Timeout,
                "code_timed_out",
                format!(
                    "that snippet was still running after {}s",
                    RUN_TIMEOUT.as_secs()
                ),
                false,
            ));
        }
        Ok(Err(error)) => {
            return Err(failure(
                FailureCategory::ToolUnavailable,
                "interpreter_unavailable",
                format!("{program} could not be run: {error}"),
                false,
            ));
        }
        Ok(Ok(output)) => output,
    };

    let (stdout, stdout_cut) = clip(&output.stdout);
    let (stderr, stderr_cut) = clip(&output.stderr);
    let exit_code = output.status.code().unwrap_or(-1);

    // A snippet that failed is reported as a completed run with a non-zero
    // exit, not as a tool failure. She asked a question and got an answer —
    // "it raised a KeyError" is the answer, and turning it into a tool error
    // would hide the traceback she needs to read.
    Ok(json!({
        "status": if exit_code == 0 { "ran" } else { "failed" },
        "language": language,
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "truncated": stdout_cut || stderr_cut,
        "duration_ms": started.elapsed().as_millis() as u64,
        "completed_at_unix_ms": super::briefing_navigation::now_unix_ms(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One real invocation, built from the shipping descriptor.
    fn probe(arguments: Value) -> ToolInvocation {
        use eevee_actions::{AttemptId, GoalId, InvocationId, StepId, ToolAction};
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let descriptor = registry.descriptor("eevee.code.run").unwrap();
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new("step-1").unwrap(),
            attempt_id: AttemptId::new("attempt-1").unwrap(),
            action: ToolAction::from_descriptor(descriptor, arguments, None).unwrap(),
            context_fingerprint: "context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }

    #[test]
    fn only_the_interpreters_she_is_meant_to_have() {
        assert!(interpreter("python").is_some());
        assert!(interpreter("Python3").is_some());
        assert!(interpreter("node").is_some());
        assert!(interpreter("js").is_some());
        // No general escape hatch: the point is working something out, not
        // running whatever happens to be installed.
        for refused in ["bash", "sh", "ruby", "perl", "zsh", "osascript", ""] {
            assert!(interpreter(refused).is_none(), "must refuse {refused}");
        }
    }

    #[test]
    fn output_is_cut_to_something_speakable_and_says_so() {
        let long = "x".repeat(MAX_OUTPUT_CHARS + 500);
        let (text, truncated) = clip(long.as_bytes());
        assert_eq!(text.chars().count(), MAX_OUTPUT_CHARS);
        assert!(truncated);

        let (short, untruncated) = clip(b"42\n");
        assert_eq!(short, "42\n");
        assert!(!untruncated);
    }

    #[tokio::test]
    async fn she_can_work_something_out_and_read_back_the_answer() {
        let invocation = probe(json!({"language": "python", "source": "print(2 ** 32 - 1)"}));
        let output = execute_run_code(&invocation).await.expect("python runs");
        assert_eq!(output["status"], "ran");
        assert_eq!(output["exit_code"], 0);
        assert_eq!(output["stdout"].as_str().unwrap().trim(), "4294967295");
    }

    #[tokio::test]
    async fn a_snippet_that_raises_is_an_answer_and_not_a_tool_failure() {
        // She asked a question and the traceback IS the answer. Reporting this
        // as a tool error would hide the one line she needs to read.
        let invocation = probe(json!({"language": "python", "source": "raise KeyError('nope')"}));
        let output = execute_run_code(&invocation)
            .await
            .expect("a completed run");
        assert_eq!(output["status"], "failed");
        assert_ne!(output["exit_code"], 0);
        assert!(output["stderr"].as_str().unwrap().contains("KeyError"));
    }

    #[tokio::test]
    async fn his_environment_does_not_travel_into_the_snippet() {
        // A snippet that printed os.environ would otherwise read his API keys
        // out loud.
        unsafe { std::env::set_var("EEVEE_SECRET_CANARY", "do-not-leak") };
        let invocation = probe(json!({
            "language": "python",
            "source": "import os; print(os.environ.get('EEVEE_SECRET_CANARY', 'absent'))"
        }));
        let output = execute_run_code(&invocation).await.expect("python runs");
        assert_eq!(output["stdout"].as_str().unwrap().trim(), "absent");
    }
}
