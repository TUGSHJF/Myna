use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use shipup::manifest::Manifest;
use shipup::provider::ReleaseProvider;
use shipup::{DownloadedUpdate, RestartContext, Update, UpdateError, UpdateEvent, Updater};
use url::Url;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::util::to_wide;

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/TUGSHJF/Myna/releases/latest/download/latest.json";

const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
}

#[derive(Clone)]
pub struct AvailableUpdate {
    pub info: UpdateInfo,
    inner: Update,
}

impl AvailableUpdate {
    pub fn download_with_progress<F: FnMut(UpdateEvent)>(
        &self,
        callback: F,
    ) -> Result<DownloadedUpdate> {
        self.inner
            .download(callback)
            .map_err(|err| anyhow!("Download failed: {err}"))
    }

    pub fn install_with_progress<F: FnMut(UpdateEvent)>(
        downloaded: &DownloadedUpdate,
        callback: F,
    ) -> Result<()> {
        downloaded
            .install(callback)
            .map_err(|err| anyhow!("Install failed: {err}"))
    }

    pub fn restart<F: FnOnce(&mut RestartContext)>(&self, before_exit: F) -> Result<Infallible> {
        self.inner
            .restart_with(before_exit)
            .map_err(|err| anyhow!("Restart failed: {err}"))
    }
}

/// Checks for an available update synchronously (10s timeout), returning `None` silently if
/// already up to date or on any network/manifest failure.
pub fn check_for_updates() -> Option<AvailableUpdate> {
    let url = resolve_manifest_url();
    check_for_updates_at(env!("CARGO_PKG_VERSION"), &url)
}

pub fn check_for_updates_at(current_version: &str, manifest_url: &str) -> Option<AvailableUpdate> {
    let allow_insecure_local = is_local_http_url(manifest_url);
    let updater = Updater::builder()
        .current_version(current_version)
        .ok()?
        .provider(MynaReleaseProvider {
            url: manifest_url.to_string(),
            timeout: CHECK_TIMEOUT,
        })
        .timeout(CHECK_TIMEOUT)
        .require_signature(false)
        .dangerous_insecure_transport_protocol(allow_insecure_local)
        .build()
        .ok()?;

    let update = updater.check().ok().flatten()?;
    let notes = update
        .notes()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(AvailableUpdate {
        info: UpdateInfo {
            version: update.version().to_string(),
            current_version: update.current_version().to_string(),
            notes,
        },
        inner: update,
    })
}

fn resolve_manifest_url() -> String {
    std::env::var("MYNA_UPDATE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string())
}

fn is_local_http_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
}

struct MynaReleaseProvider {
    url: String,
    timeout: Duration,
}

impl ReleaseProvider for MynaReleaseProvider {
    fn fetch_manifest_blocking(&self) -> shipup::Result<Manifest> {
        let raw = http_get_string(&self.url, self.timeout)
            .map_err(|e| UpdateError::Network(e.to_string()))?;
        parse_manifest_str(&raw)
    }

    fn fetch_manifest_async<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = shipup::Result<Manifest>> + Send + 'a>> {
        Box::pin(std::future::ready(self.fetch_manifest_blocking()))
    }
}

#[derive(Deserialize)]
struct SimpleReleaseManifest {
    version: String,
    download_url: String,
    #[serde(default)]
    notes: Option<String>,
}

/// Parses either Myna's compact `latest.json` (`version`, `download_url`, `notes`) or a full
/// `shipup` manifest (`packages`).
pub(crate) fn parse_manifest_str(raw: &str) -> shipup::Result<Manifest> {
    let value: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| UpdateError::ManifestParse(format!("Invalid manifest JSON: {e}")))?;

    if value
        .get("packages")
        .and_then(|v| v.as_object())
        .is_some_and(|m| !m.is_empty())
    {
        return Manifest::from_json_str(raw);
    }

    let simple: SimpleReleaseManifest = serde_json::from_value(value)
        .map_err(|e| UpdateError::ManifestParse(format!("Invalid latest.json format: {e}")))?;
    let ver = simple.version.trim();
    let dl = simple.download_url.trim();
    if dl.is_empty() {
        return Err(UpdateError::ManifestParse(
            "Missing download_url in latest.json".to_string(),
        ));
    }

    let notes = simple
        .notes
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let target = shipup::current_target_triple();
    let normalized = serde_json::json!({
        "version": ver,
        "notes": notes,
        "packages": {
            target: {
                "url": dl,
                "package_type": "binary"
            }
        }
    });
    Manifest::from_json_str(&normalized.to_string())
}

fn http_get_string(raw_url: &str, timeout: Duration) -> Result<String> {
    let parsed = Url::parse(raw_url)?;
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        other => anyhow::bail!("Unsupported URL scheme: {other}"),
    };
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("Missing host in manifest URL"))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| anyhow!("Missing port in manifest URL"))?;
    let mut path_and_query = parsed.path().to_string();
    if path_and_query.is_empty() {
        path_and_query.push('/');
    }
    if let Some(q) = parsed.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }

    let agent_w = to_wide(concat!("Myna/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(host);
    let verb_w = to_wide("GET");
    let path_w = to_wide(&path_and_query);
    let timeout_ms = timeout.as_millis().min(i32::MAX as u128) as i32;

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            anyhow::bail!("WinHttpOpen failed");
        }
        let _guard_session = HandleGuard(session);
        let _ = WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if connect.is_null() {
            anyhow::bail!("WinHttpConnect failed");
        }
        let _guard_connect = HandleGuard(connect);

        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            anyhow::bail!("WinHttpOpenRequest failed");
        }
        let _guard_req = HandleGuard(request);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            Some(request),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy.to_ne_bytes()),
        );

        WinHttpSendRequest(request, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request, std::ptr::null_mut())?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )?;
        if !(200..300).contains(&status) {
            anyhow::bail!("HTTP status {status}");
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut read: u32 = 0;
            WinHttpReadData(
                request,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }

        String::from_utf8(body).map_err(|e| anyhow!("Invalid UTF-8 manifest: {e}"))
    }
}

struct HandleGuard(*mut core::ffi::c_void);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn parses_compact_latest_json_and_rejects_v_prefix() {
        let valid = r#"{"version":"0.6.5","download_url":"https://github.com/TUGSHJF/Myna/releases/download/v0.6.5/myna.exe","notes":"Bug fixes"}"#;
        let m = parse_manifest_str(valid).expect("parse latest.json");
        assert_eq!(m.version.to_string(), "0.6.5");
        assert_eq!(m.notes.as_deref(), Some("Bug fixes"));
        let pkg = m
            .packages
            .get(shipup::current_target_triple())
            .expect("target package");
        assert_eq!(
            pkg.url,
            "https://github.com/TUGSHJF/Myna/releases/download/v0.6.5/myna.exe"
        );
        assert_eq!(pkg.package_type, shipup::PackageType::Binary);

        let bad_v = r#"{"version":"v0.6.5","download_url":"https://example.com/myna.exe"}"#;
        assert!(parse_manifest_str(bad_v).is_err());
    }

    #[test]
    fn check_for_updates_detects_newer_same_and_404_against_local_server() {
        fn serve_once(status_line: &str, body: &'static str) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
            let port = listener.local_addr().expect("addr").port();
            let status = status_line.to_string();
            std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req_buf = [0u8; 1024];
                    let _ = stream.read(&mut req_buf);
                    let resp = format!(
                        "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
            format!("http://127.0.0.1:{port}/latest.json")
        }

        // 1. Newer version available
        let url_newer = serve_once(
            "HTTP/1.1 200 OK",
            r#"{"version":"0.6.5","download_url":"http://127.0.0.1:1/myna.exe","notes":"Release 0.6.5"}"#,
        );
        let found = check_for_updates_at("0.6.4", &url_newer).expect("update available");
        assert_eq!(found.info.version, "0.6.5");
        assert_eq!(found.info.current_version, "0.6.4");
        assert_eq!(found.info.notes.as_deref(), Some("Release 0.6.5"));

        // 2. Same version -> None
        let url_same = serve_once(
            "HTTP/1.1 200 OK",
            r#"{"version":"0.6.4","download_url":"http://127.0.0.1:1/myna.exe","notes":"Same"}"#,
        );
        assert!(check_for_updates_at("0.6.4", &url_same).is_none());

        // 3. 404 -> None silently
        let url_404 = serve_once("HTTP/1.1 404 Not Found", "Not Found");
        assert!(check_for_updates_at("0.6.4", &url_404).is_none());
    }
}
