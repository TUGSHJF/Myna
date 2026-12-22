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

/// Renders a self-contained UTF-8 HTML error page with a Retry button.
pub fn render_error_page(failed_url: &str, status: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
    let (description, code_name) = describe_web_error(status);
    let escaped_url = escape_html(failed_url);
    let escaped_desc = escape_html(description);
    let escaped_code = escape_html(code_name);

    format!(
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
    )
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
}
