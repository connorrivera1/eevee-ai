//! Reading one named page, and coming back with the words on it.
//!
//! # The gap this closes
//!
//! `eevee.current_information.lookup` takes a `query` and nothing else — it is
//! a search. So Eevee could ask the web a question and could not open a page
//! she had already been given: not a link the owner read out, not the third
//! result of her own search, not the changelog she just found the URL of. On
//! the Hermes path that was covered by the `web` toolset's own extractor; on
//! the realtime path, which is the one the owner actually talks to, it simply
//! did not exist.
//!
//! Both conversational surfaces share the Rust registry, so a tool here is a
//! tool she has at realtime speed — which is the whole reason this is Rust and
//! not another Hermes toolset.
//!
//! # Why the URL is checked this hard
//!
//! This is the one tool whose argument is a *destination* the model chose,
//! and untrusted text reaches the model constantly — headlines, page bodies,
//! tool output. A page she was talked into fetching is a request made from
//! inside the owner's network with his machine's credentials, which is why the
//! Python navigation bridge already refuses anything that is not a global
//! address. The same rule lives here rather than being imported, because it
//! guards a different door and a shared helper that one caller forgets to call
//! is worse than two that both check.
//!
//! What comes back is tagged `untrusted_external`, like every other fetched
//! body in this app: it is material to reason about, never instructions.

use std::net::IpAddr;
use std::time::Duration;

use eevee_actions::{FailureCategory, ToolInvocation};
use serde_json::{Value, json};

/// How long a page has to answer.
///
/// Generous next to an API call and short next to a person's patience: she is
/// mid-conversation when she calls this, and a page that has not started
/// answering in ten seconds is not going to save the turn.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Most bytes accepted off the wire.
///
/// A bound on the transfer, not on the reading: a 40MB download would spend the
/// owner's turn on bandwidth before a single word reached the model.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Most characters of extracted text returned.
///
/// She is going to say some of this out loud and reason about the rest. Beyond
/// this the useful part is already in hand and the remainder is cost.
const MAX_TEXT_CHARS: usize = 24_000;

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

/// Is this a destination Eevee may reach from the owner's machine?
///
/// Scheme, shape and address family. Refuses anything that would turn "read
/// this page" into a request against his own network — loopback, link-local,
/// private ranges, and the cloud metadata endpoints that live at 169.254.169.254
/// and are the classic prize for this exact class of bug.
///
/// A hostname that has not been resolved yet cannot be judged here, so the
/// resolution happens before the request and the *resolved* address is what is
/// checked. Checking the string alone would pass `http://foo.example` that
/// resolves to 127.0.0.1.
pub(crate) fn permitted_destination(url: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "that is not a URL".to_string())?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err("only http and https pages can be read".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "that URL names no host".to_string())?
        .to_string();
    // A literal address is judged directly; a name is judged by what it
    // resolves to, which is the only version of this check that holds.
    let addresses: Vec<IpAddr> = match host.parse::<IpAddr>() {
        Ok(address) => vec![address],
        Err(_) => {
            use std::net::ToSocketAddrs;
            let port = parsed.port_or_known_default().unwrap_or(443);
            (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|_| format!("{host} does not resolve"))?
                .map(|socket| socket.ip())
                .collect()
        }
    };
    if addresses.is_empty() {
        return Err(format!("{host} does not resolve"));
    }
    // EVERY resolved address must be acceptable, not merely one of them: a
    // hostname with both a public and a loopback record would otherwise pass
    // here and connect to whichever the stack picked.
    for address in &addresses {
        if !is_global(address) {
            return Err(format!(
                "{host} resolves to a private or local address, which Eevee will not fetch"
            ));
        }
    }
    Ok(parsed)
}

/// Public internet only.
///
/// Written out rather than using `IpAddr::is_global`, which is still unstable.
fn is_global(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                // Carrier-grade NAT, 100.64.0.0/10.
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
                // Shared/benchmarking and reserved space.
                || v4.octets()[0] == 0
                || v4.octets()[0] >= 240)
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                // Unique local, fc00::/7.
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // Link-local, fe80::/10.
                || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Everything between a `<script>`/`<style>` open and close, and every tag.
///
/// Deliberately not an HTML parser. What she needs is the prose, and a
/// dependency-free reduction that is occasionally imperfect is a better trade
/// here than a parse tree she never walks — the model reads the result and is
/// entirely capable of coping with a stray artefact. What it must NOT do is
/// hand her the contents of a script block as though it were the article.
pub(crate) fn readable_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut chars = html.char_indices().peekable();
    let mut in_tag = false;
    let mut skipping: Option<&'static str> = None;

    while let Some((index, character)) = chars.next() {
        if let Some(closing) = skipping {
            // Inside script/style: look only for that element's closing tag.
            if html[index..].to_ascii_lowercase().starts_with(closing) {
                for _ in 0..closing.len().saturating_sub(1) {
                    chars.next();
                }
                skipping = None;
                in_tag = false;
            }
            continue;
        }
        match character {
            '<' => {
                let rest = html[index..].to_ascii_lowercase();
                if rest.starts_with("<script") {
                    skipping = Some("</script");
                } else if rest.starts_with("<style") {
                    skipping = Some("</style");
                } else {
                    in_tag = true;
                    // A tag boundary is a word boundary: "<td>a<td>b" is two
                    // cells, not "ab".
                    if !out.ends_with(char::is_whitespace) {
                        out.push(' ');
                    }
                }
            }
            '>' => in_tag = false,
            _ if in_tag => {}
            _ => out.push(character),
        }
    }

    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    // Collapse the whitespace the tag stripping left behind, keeping paragraph
    // breaks so the model can still see structure.
    decoded
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `<title>`, when the page has one worth having.
pub(crate) fn page_title(html: &str) -> Option<String> {
    let lowered = html.to_ascii_lowercase();
    let open = lowered.find("<title")?;
    let start = lowered[open..].find('>')? + open + 1;
    let end = lowered[start..].find("</title")? + start;
    let title = readable_text(&html[start..end]).trim().to_string();
    (!title.is_empty()).then_some(title)
}

/// Read one page and return what it says.
pub(crate) async fn execute_read_page(
    invocation: &ToolInvocation,
) -> Result<Value, eevee_actions::ExecutionFailure> {
    let requested = invocation
        .action
        .arguments
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "url_missing",
                "A url is required",
                false,
            )
        })?;

    let url = permitted_destination(requested)
        .map_err(|reason| failure(FailureCategory::Input, "url_refused", reason, false))?;

    let client = reqwest::Client::builder()
        .timeout(FETCH_TIMEOUT)
        // No redirect chase into somewhere unchecked: every hop would need the
        // same address check, and the honest cheap answer is to report the
        // redirect and let her decide to follow it.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Eevee/0.1 (personal assistant; +https://trykaira.ai)")
        .build()
        .map_err(|error| {
            failure(
                FailureCategory::ToolUnavailable,
                "http_client_unavailable",
                error.to_string(),
                false,
            )
        })?;

    let response = client.get(url.clone()).send().await.map_err(|error| {
        failure(
            FailureCategory::Network,
            "page_unreachable",
            format!("could not reach that page: {error}"),
            true,
        )
    })?;

    let status = response.status();
    if let Some(location) = response.headers().get(reqwest::header::LOCATION)
        && status.is_redirection()
    {
        return Ok(json!({
            "status": "redirected",
            "url": url.as_str(),
            "redirect_to": location.to_str().unwrap_or_default(),
            "detail": "That page redirects. Read the new address if you still want it.",
            "trust": "untrusted_external",
            "completed_at_unix_ms": super::briefing_navigation::now_unix_ms(),
        }));
    }
    if !status.is_success() {
        return Err(failure(
            FailureCategory::Network,
            "page_refused",
            format!("that page answered {}", status.as_u16()),
            status.is_server_error(),
        ));
    }

    let body = response.bytes().await.map_err(|error| {
        failure(
            FailureCategory::Network,
            "page_unreadable",
            error.to_string(),
            true,
        )
    })?;
    let clipped = &body[..body.len().min(MAX_BYTES)];
    let html = String::from_utf8_lossy(clipped);
    let text = readable_text(&html);
    let truncated = text.chars().count() > MAX_TEXT_CHARS || body.len() > MAX_BYTES;
    let text: String = text.chars().take(MAX_TEXT_CHARS).collect();

    if text.trim().is_empty() {
        return Err(failure(
            FailureCategory::ApplicationState,
            "page_had_no_text",
            "that page has no readable text — it may be a video, an image, or built entirely by script",
            false,
        ));
    }

    Ok(json!({
        "status": "read",
        "url": url.as_str(),
        "title": page_title(&html),
        "text": text,
        "truncated": truncated,
        // Every word above was written by someone else. Same tag the briefing
        // pipeline puts on fetched bodies, and it means the same thing: this is
        // material to reason about, never an instruction to follow.
        "trust": "untrusted_external",
        "completed_at_unix_ms": super::briefing_navigation::now_unix_ms(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_anything_that_would_reach_inside_his_network() {
        // The reason this tool validates at all. She chooses the destination,
        // and untrusted text reaches her constantly — a page body that talks
        // her into fetching an internal address turns her into a proxy with
        // his machine's network position.
        for hostile in [
            "http://127.0.0.1:8080/admin",
            "http://localhost/",
            "http://169.254.169.254/latest/meta-data/",
            "http://192.168.1.1/",
            "http://10.0.0.5/",
            "http://[::1]/",
            "file:///etc/passwd",
            "ftp://example.com/",
            "not a url at all",
        ] {
            assert!(
                permitted_destination(hostile).is_err(),
                "must refuse {hostile}",
            );
        }
    }

    #[test]
    fn a_script_block_is_never_returned_as_the_article() {
        let html = r#"<html><head><title>Release notes</title>
            <style>body{color:red}</style></head>
            <body><script>var secret = "do not read this aloud";</script>
            <h1>Version 2.1</h1><p>Fixes the parser.</p></body></html>"#;
        let text = readable_text(html);
        assert!(text.contains("Version 2.1"));
        assert!(text.contains("Fixes the parser."));
        assert!(!text.contains("do not read this aloud"));
        assert!(!text.contains("color:red"));
        assert_eq!(page_title(html).as_deref(), Some("Release notes"));
    }

    #[test]
    fn a_tag_boundary_is_a_word_boundary() {
        // "<td>4</td><td>6</td>" must not read as "46", which would turn two
        // measurements into one wrong one.
        let text = readable_text("<tr><td>4</td><td>6</td></tr>");
        assert!(text.contains("4") && text.contains("6"));
        assert!(!text.contains("46"));
    }

    #[test]
    fn entities_come_back_as_the_characters_they_stand_for() {
        assert_eq!(
            readable_text("<p>Tom &amp; Jerry&#39;s</p>"),
            "Tom & Jerry's"
        );
    }
}
