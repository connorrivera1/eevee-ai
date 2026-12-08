use eevee_actions::{AgentId, AgentTaskResult, AgentTaskStatus};
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

use crate::runtime::AgentRuntimeError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HermesStructuredResult {
    status: AgentTaskStatus,
    summary: Option<String>,
    output: Option<String>,
    #[serde(default)]
    artifacts: Vec<String>,
    error: Option<String>,
}

pub(crate) fn parse_structured_result(
    stdout: &[u8],
    task_id: String,
    agent: AgentId,
    started_at_unix_ms: u128,
    completed_at_unix_ms: u128,
    exit_code: i32,
    // Whether this agent was actually given tools. Decides whether reported
    // artifacts are plausible or a fabrication.
    tools_granted: bool,
) -> Result<AgentTaskResult, AgentRuntimeError> {
    let text = std::str::from_utf8(stdout).map_err(|_| {
        AgentRuntimeError::InvalidStructuredResult("stdout was not valid UTF-8".into())
    })?;
    // The result is the LAST line that is one, not the only line there is.
    //
    // # What this cost
    //
    // stdout had to be exactly one JSON line. The moment initiative actually
    // started dispatching work — which it never really did before, being capped
    // at one job per forty-five minutes behind a gate that mostly said no — the
    // first self-started job came back with:
    //
    //     failed: worker returned an invalid structured result:
    //     stdout must contain exactly one JSON line with at most one trailing LF
    //
    // The agent had done the work. It reasoned out loud on its way there, as an
    // agent with a terminal and a browser will, and printed its result at the
    // end. Every one of those runs was discarded at the last step, which makes
    // "she can handle things while I sleep" a feature that starts jobs and
    // never finishes one.
    //
    // # What is NOT relaxed
    //
    // Finding the object is a transport question. Whether it is a truthful
    // result is not, and none of that moves: the line still has to be a whole
    // JSON object on its own, `deny_unknown_fields` still rejects a stray key,
    // and `validate_result` still refuses fabricated artifacts. A fenced block
    // still fails, because the last non-empty line is the fence rather than the
    // object. Pretty-printed JSON still fails, because no single line parses.
    let candidate = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .ok_or_else(|| AgentRuntimeError::InvalidStructuredResult("stdout was empty".into()))?;

    let parsed: HermesStructuredResult = serde_json::from_str(candidate).map_err(|error| {
        AgentRuntimeError::InvalidStructuredResult(format!(
            "the last line of stdout was not a JSON result object ({})",
            sanitize_text(&error.to_string())
        ))
    })?;

    validate_result(&parsed, tools_granted)?;

    Ok(AgentTaskResult {
        task_id,
        agent,
        status: parsed.status,
        summary: parsed.summary.map(|value| sanitize_text(&value)),
        output: parsed.output.map(|value| sanitize_text(&value)),
        artifacts: parsed
            .artifacts
            .into_iter()
            .map(|value| sanitize_text(&value))
            .collect(),
        error: parsed.error.map(|value| sanitize_text(&value)),
        started_at_unix_ms,
        completed_at_unix_ms: Some(completed_at_unix_ms),
        exit_code: Some(exit_code),
    })
}

fn validate_result(
    result: &HermesStructuredResult,
    tools_granted: bool,
) -> Result<(), AgentRuntimeError> {
    if result
        .summary
        .as_deref()
        .is_some_and(|summary| summary.trim().is_empty())
    {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "summary must be null or non-empty".into(),
        ));
    }
    if result
        .output
        .as_deref()
        .is_some_and(|output| output.trim().is_empty())
    {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "output must be null or non-empty".into(),
        ));
    }
    if result.status == AgentTaskStatus::Completed
        && result.summary.is_none()
        && result.output.is_none()
    {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "a completed result requires a summary or output".into(),
        ));
    }
    if result.status == AgentTaskStatus::Completed && result.error.is_some() {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "a completed result must not contain an error".into(),
        ));
    }
    if matches!(
        result.status,
        AgentTaskStatus::Cancelled | AgentTaskStatus::TimedOut
    ) {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "only the host runtime may report cancellation or timeout".into(),
        ));
    }
    // An agent with NO tools that reports artifacts is lying: it had no way to
    // make one. That guarantee is worth keeping and is why this check exists.
    //
    // It stopped being true the moment agents were given tools. A deputy with a
    // terminal writes files, and rejecting its whole result for saying so
    // killed every dispatch — the runtime insisted the agent could not have
    // done the thing it had just been asked to do.
    if !tools_granted && !result.artifacts.is_empty() {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "an agent with no tools cannot have produced artifacts".into(),
        ));
    }
    if matches!(
        result.status,
        AgentTaskStatus::Failed | AgentTaskStatus::Blocked
    ) && result
        .error
        .as_deref()
        .is_none_or(|error| error.trim().is_empty())
    {
        return Err(AgentRuntimeError::InvalidStructuredResult(
            "failed and blocked results require a non-empty error".into(),
        ));
    }
    Ok(())
}

/// Removes common credential forms before any child output reaches callers,
/// logs, persistence, or the UI. This deliberately favors over-redaction.
pub(crate) fn sanitize_text(input: &str) -> String {
    static AUTHORIZATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\bauthorization["']?\s*[:=]\s*(?:bearer\s+)?[^\s,;}\]]+"#)
            .expect("authorization redaction regex")
    });
    static BEARER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bbearer\s+[^\s,;}\]]+").expect("bearer redaction regex")
    });
    static LABELLED_SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)["']?(api[_-]?key|apikey|password|secret|token)["']?\s*[:=]\s*(?:["'][^"']*["']|[^\s,;}\]]+)"#,
        )
        .expect("labelled secret redaction regex")
    });
    static PREFIXED_SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:sk-|sk_|hf_|nra_|ghp_|github_pat_)[a-z0-9._-]{6,}")
            .expect("prefixed secret redaction regex")
    });

    let sanitized = AUTHORIZATION.replace_all(input, "authorization=[REDACTED]");
    let sanitized = BEARER.replace_all(&sanitized, "Bearer [REDACTED]");
    let sanitized = LABELLED_SECRET.replace_all(&sanitized, "$1=[REDACTED]");
    PREFIXED_SECRET
        .replace_all(&sanitized, "[REDACTED]")
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_with_tools_may_report_what_it_made() {
        // The rule used to be absolute, and it killed every deputy dispatch:
        // an agent with a terminal writes files, says so, and had its entire
        // result rejected on the grounds that it could not have.
        let stdout = br#"{"status":"completed","summary":"wrote it","output":"done","artifacts":["/tmp/report.md"],"error":null}"#;

        let with_tools = parse_structured_result(
            stdout,
            "task-1".into(),
            AgentId("deputy".into()),
            10,
            20,
            0,
            true,
        )
        .expect("an agent with tools may report artifacts");
        assert_eq!(with_tools.artifacts, vec!["/tmp/report.md".to_string()]);

        // And the guarantee that made the rule worth having is kept: an agent
        // granted no tools claiming an artifact is fabricating one.
        assert!(
            parse_structured_result(
                stdout,
                "task-1".into(),
                AgentId("eevee-connectivity".into()),
                10,
                20,
                0,
                false,
            )
            .is_err(),
            "a tool-free agent must not be believed about artifacts"
        );
    }

    #[test]
    fn parses_one_strict_result_object() {
        let result = parse_structured_result(
            br#"{"status":"completed","summary":"connected","output":"ok","artifacts":[],"error":null}"#,
            "task-1".into(),
            AgentId("eevee-connectivity".into()),
            10,
            20,
            0,
            false,
        )
        .expect("valid result");

        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(result.summary.as_deref(), Some("connected"));
        assert_eq!(result.exit_code, Some(0));
    }

    #[test]
    fn an_agent_that_reasoned_out_loud_still_reports_its_result() {
        // The failure that made this a bug rather than a preference. Her first
        // self-started job — dispatched the moment initiative stopped being
        // capped — did the work, narrated its way there, printed the result at
        // the end, and was thrown away for having more than one line of stdout.
        let stdout = b"Reading the connectivity log.\nRan the probe: hermes answered in 0.6s.\nThe earlier refusal was a cold-start race, not a missing capability.\n{\"status\":\"completed\",\"summary\":\"The tool was reachable all along.\",\"output\":null,\"artifacts\":[],\"error\":null}\n";
        let result = parse_structured_result(
            stdout,
            "task-1".into(),
            AgentId("eevee-connectivity".into()),
            10,
            20,
            0,
            false,
        )
        .expect("the result is the last line, not the only line");
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(
            result.summary.as_deref(),
            Some("The tool was reachable all along."),
        );
    }

    #[test]
    fn rejects_fences_trailing_text_and_unknown_fields() {
        for stdout in [
            br#"```json
{"status":"completed","summary":"ok","output":null,"artifacts":[],"error":null}
```"#
                .as_slice(),
            br#"{"status":"completed","summary":"ok","output":null,"artifacts":[],"error":null} trailing"#,
            br#"{"status":"completed","summary":"ok","output":null,"artifacts":[],"error":null,"provider":"forbidden"}"#,
        ] {
            assert!(
                parse_structured_result(
                    stdout,
                    "task-1".into(),
                    AgentId("eevee-connectivity".into()),
                    10,
                    20,
                    0,
                    false,
                )
                .is_err()
            );
        }
    }

    #[test]
    fn rejects_pretty_printed_stdout_but_tolerates_harmless_whitespace() {
        // Indentation and a spare blank line are not lies.
        //
        // Both used to be rejected, and the rejection was the same
        // over-strictness that discarded every self-started job the moment
        // initiative began dispatching them: the worker had done the work and
        // the transport was fractionally untidy. `parse_structured_result` now
        // reads the last non-empty line, trimmed.
        //
        // Pretty-printed JSON is still refused, because no single line of it is
        // a whole object — which is the property that actually matters.
        for tolerated in [
            br#" {"status":"completed","summary":"ok","output":null,"artifacts":[],"error":null}"#
                .as_slice(),
            b"{\"status\":\"completed\",\"summary\":\"ok\",\"output\":null,\"artifacts\":[],\"error\":null}\n\n",
        ] {
            assert!(
                parse_structured_result(
                    tolerated,
                    "task-1".into(),
                    AgentId("eevee-connectivity".into()),
                    10,
                    20,
                    0,
                    false,
                )
                .is_ok(),
                "{}",
                String::from_utf8_lossy(tolerated),
            );
        }

        // Still refused: no single line of it is a whole object.
        {
            let stdout =
                b"{\"status\":\"completed\",\n\"summary\":\"ok\",\"output\":null,\"artifacts\":[],\"error\":null}\n"
                    .as_slice();
            assert!(
                parse_structured_result(
                    stdout,
                    "task-1".into(),
                    AgentId("eevee-connectivity".into()),
                    10,
                    20,
                    0,
                    false,
                )
                .is_err()
            );
        }
    }

    #[test]
    fn redacts_common_secret_shapes() {
        let sanitized = sanitize_text(
            "token=private api_key=secret sk-live-secret-value ordinary-output\nnext line",
        );
        assert_eq!(
            sanitized,
            "token=[REDACTED] api_key=[REDACTED] [REDACTED] ordinary-output\nnext line"
        );
    }

    #[test]
    fn redacts_authorization_headers_and_json_secrets() {
        let sanitized = sanitize_text(
            r#"Authorization: Bearer private-value
{"token":"also-private","message":"keep me"}"#,
        );
        assert!(!sanitized.contains("private-value"));
        assert!(!sanitized.contains("also-private"));
        assert!(sanitized.contains("keep me"));
    }
}
