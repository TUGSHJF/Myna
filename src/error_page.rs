use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET, COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_ERROR_HTTP_INVALID_SERVER_RESPONSE,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED,
    COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNEXPECTED_ERROR,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED,
};

/// Returns human-readable text for a WebView2 `COREWEBVIEW2_WEB_ERROR_STATUS`.
pub fn describe_web_error(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> (&'static str, &'static str) {
    match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT => (
            "The site's security certificate does not match its domain name.",
            "CERTIFICATE_COMMON_NAME_IS_INCORRECT",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED => (
            "The site's security certificate has expired.",
            "CERTIFICATE_EXPIRED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => (
            "Your client certificate contains errors.",
            "CLIENT_CERTIFICATE_CONTAINS_ERRORS",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED => (
            "The site's security certificate has been revoked.",
            "CERTIFICATE_REVOKED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID => (
            "The site's security certificate is invalid or untrusted.",
            "CERTIFICATE_IS_INVALID",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE => {
            ("The server is unreachable.", "SERVER_UNREACHABLE")
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => ("The connection timed out.", "TIMEOUT"),
        COREWEBVIEW2_WEB_ERROR_STATUS_ERROR_HTTP_INVALID_SERVER_RESPONSE => (
            "The server returned an invalid HTTP response.",
            "ERROR_HTTP_INVALID_SERVER_RESPONSE",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED => {
            ("The network connection was aborted.", "CONNECTION_ABORTED")
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET => (
            "The connection was reset by the server.",
            "CONNECTION_RESET",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => (
            "You appear to be disconnected from the internet.",
            "DISCONNECTED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT => (
            "Could not establish a connection to the server.",
            "CANNOT_CONNECT",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => (
            "The server's DNS address could not be found.",
            "HOST_NAME_NOT_RESOLVED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED => {
            ("The navigation was canceled.", "OPERATION_CANCELED")
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED => (
            "Too many redirects or an invalid redirect occurred.",
            "REDIRECT_FAILED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_UNEXPECTED_ERROR => {
            ("An unexpected network error occurred.", "UNEXPECTED_ERROR")
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED => (
            "Valid authentication credentials are required.",
            "VALID_AUTHENTICATION_CREDENTIALS_REQUIRED",
        ),
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED => (
            "Valid proxy authentication credentials are required.",
            "VALID_PROXY_AUTHENTICATION_REQUIRED",
        ),
        _ => ("An unknown connection error occurred.", "UNKNOWN"),
    }
}

/// Maximum byte length allowed for HTML passed to `ICoreWebView2::NavigateToString`.
pub const MAX_ERROR_PAGE_BYTES: usize = 512 * 1024;
const MAX_DISPLAY_URL_CHARS: usize = 4096;

/// Minimal guaranteed-valid fallback HTML if error-page validation ever fails.
pub const MINIMAL_ERROR_HTML: &str = "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Can't reach this page</title></head><body style=\"font-family:Segoe UI,sans-serif;padding:32px\"><h1>Can't reach this page</h1><p>This page could not be loaded.</p><button type=\"button\" onclick=\"window.chrome.webview.postMessage('retry')\">Retry</button></body></html>";

/// Validates that generated error HTML is valid UTF-8 (enforced by `&str`), non-empty,
/// contains no interior null bytes (`\0`), and fits within `MAX_ERROR_PAGE_BYTES`.
pub fn validate_error_html(html: &str) -> Result<&str, &'static str> {
    if html.trim().is_empty() {
        return Err("error HTML is empty");
    }
    if html.as_bytes().contains(&0) {
        return Err("error HTML contains null bytes");
    }
    if html.len() > MAX_ERROR_PAGE_BYTES {
        return Err("error HTML exceeds 512 KB limit");
    }
    Ok(html)
}

/// Renders a self-contained UTF-8 HTML error page with a Retry button.
pub fn render_error_page(failed_url: &str, status: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
    let (description, code_name) = describe_web_error(status);
    let sanitized_url: String = failed_url
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DISPLAY_URL_CHARS)
        .collect();
    let display_url = if sanitized_url.is_empty() {
        "(unknown URL)".to_string()
    } else if failed_url.chars().count() > MAX_DISPLAY_URL_CHARS {
        format!("{sanitized_url}...")
    } else {
        sanitized_url
    };
    let escaped_url = escape_html(&display_url);
    let escaped_desc = escape_html(description);
    let escaped_code = escape_html(code_name);

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Can't reach this page</title>
<style>
  :root {{
    color-scheme: light dark;
    --bg: #f6f7f9;
    --card: #ffffff;
    --text: #1b1f23;
    --muted: #57606a;
    --border: #d0d7de;
    --accent: #0969da;
    --accent-hover: #0550ae;
  }}
  @media (prefers-color-scheme: dark) {{
    :root {{
      --bg: #181a1f;
      --card: #22252b;
      --text: #e6edf3;
      --muted: #9da7b3;
      --border: #363b44;
      --accent: #3b82f6;
      --accent-hover: #2563eb;
    }}
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: var(--bg);
    color: var(--text);
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
  }}
  .card {{
    width: 100%;
    max-width: 560px;
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 28px 32px;
  }}
  h1 {{
    margin: 0 0 10px;
    font-size: 22px;
    font-weight: 600;
  }}
  p {{
    margin: 0 0 14px;
    line-height: 1.5;
    color: var(--muted);
  }}
  .url {{
    padding: 10px 12px;
    margin: 14px 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    font-family: Consolas, "Cascadia Mono", monospace;
    font-size: 13px;
    word-break: break-all;
    color: var(--text);
  }}
  .code {{
    font-size: 12px;
    color: var(--muted);
    margin-bottom: 20px;
  }}
  button {{
    border: 0;
    border-radius: 6px;
    padding: 9px 18px;
    font-size: 14px;
    font-weight: 600;
    color: #ffffff;
    background: var(--accent);
    cursor: pointer;
  }}
  button:hover {{ background: var(--accent-hover); }}
</style>
</head>
<body>
  <main class="card">
    <h1>Can't reach this page</h1>
    <p>{escaped_desc}</p>
    <div class="url">{escaped_url}</div>
    <div class="code">Error: {escaped_code}</div>
    <button type="button" onclick="window.chrome.webview.postMessage('retry')">Retry</button>
  </main>
</body>
</html>"#
    );
    if validate_error_html(&html).is_ok() {
        html
    } else {
        MINIMAL_ERROR_HTML.to_string()
    }
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_page_escapes_url_and_includes_retry_message() {
        let html = render_error_page(
            "https://example.invalid/<script>alert(\"x\")</script>",
            COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
        );
        assert!(html.contains("Can't reach this page"));
        assert!(html.contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;"));
        assert!(html.contains("HOST_NAME_NOT_RESOLVED"));
        assert!(html.contains("window.chrome.webview.postMessage('retry')"));
    }

    #[test]
    fn validates_error_html_and_truncates_oversized_or_null_urls() {
        assert!(validate_error_html("").is_err());
        assert!(validate_error_html("<html>\0</html>").is_err());
        let huge = "a".repeat(MAX_ERROR_PAGE_BYTES + 1);
        assert!(validate_error_html(&huge).is_err());
        assert!(validate_error_html(MINIMAL_ERROR_HTML).is_ok());

        let dirty_url = format!("https://bad\0.invalid/{}", "x".repeat(6000));
        let rendered = render_error_page(&dirty_url, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT);
        assert!(validate_error_html(&rendered).is_ok());
        assert!(rendered.contains("..."));
    }
}
