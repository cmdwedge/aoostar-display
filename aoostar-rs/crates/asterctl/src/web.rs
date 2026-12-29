// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge

//! Embedded Web Management Server on Port 8744.
//! Serves the configuration dashboard and live display preview.

use crate::cfg::{Settings, load_settings};
use crate::http::{self, Limits, Request, Response};
use crate::web_assets::INDEX_HTML;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use log::{error, info, warn};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::net::{Ipv6Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

const AOOSTAR_LOGO_PNG: &[u8] = include_bytes!("aoostar_logo.png");
const SCREEN_POWER_FILE: &str = "/tmp/screen_power";
/// Domains which are only resolved in the local network and can't be registered by anyone else.
const LOCAL_DOMAINS: [&str; 6] = [
    ".local",
    ".lan",
    ".home",
    ".home.arpa",
    ".internal",
    ".localdomain",
];

/// Serializes file updates from concurrent requests.
static FILE_WRITE_LOCK: Mutex<()> = Mutex::new(());

pub struct WebServerConfig {
    pub port: u16,
    /// Version of the container image.
    pub version: String,
    pub settings_path: PathBuf,
    /// Optional password for HTTP basic authentication. The username is ignored.
    pub password: Option<String>,
    /// Additional host names for accessing the WebUI without a password.
    pub allowed_hosts: Vec<String>,
    /// Number of defined panels, used to validate the active panel selection.
    pub panel_count: usize,
    pub latest_frame: Arc<Mutex<Option<Vec<u8>>>>,
    pub active_panel_name: Arc<Mutex<String>>,
    pub switch_panel_signal: Arc<AtomicBool>,
    pub is_sleeping: Arc<AtomicBool>,
    pub display_connected: Arc<AtomicBool>,
    pub sensor_values: Arc<RwLock<HashMap<String, String>>>,
}

fn write_file_atomic(target: &Path, contents: &[u8]) -> std::io::Result<()> {
    let _lock = FILE_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("tmpfile");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    fs::write(&tmp_path, contents)?;
    fs::rename(&tmp_path, target)
}

pub fn start_web_server(config: WebServerConfig) {
    thread::spawn(move || {
        let addr = format!("0.0.0.0:{}", config.port);
        let listener = match TcpListener::bind(&addr) {
            Ok(listener) => {
                info!("WebUI server listening at http://{}", addr);
                listener
            }
            Err(e) => {
                error!("Failed to start WebUI server on {}: {}", addr, e);
                return;
            }
        };
        if config.password.is_none() {
            info!("WebUI is not password protected. Set WEB_PASSWORD to require a login.");
        }

        http::serve(listener, Limits::default(), move |request| {
            handle_request(&config, request)
                .with_header("X-Content-Type-Options", "nosniff")
                // the page must not be embedded in other sites (clickjacking)
                .with_header("X-Frame-Options", "DENY")
        });
    });
}

fn json_response(json: impl Into<String>) -> Response {
    Response::new(200, "application/json", json.into()).with_header("Cache-Control", "no-store")
}

fn success_response() -> Response {
    json_response(r#"{"success":true}"#)
}

/// Verify the `Host` header if the WebUI is not password protected.
///
/// Prevents DNS rebinding: a website can point its own domain to an address in the local network, and
/// is then allowed by the browser to access the WebUI. This is not possible with an IP address or a
/// local host name. A password also prevents it: the browser doesn't send it to another domain.
fn is_allowed_host(host: &str, allowed_hosts: &[String]) -> bool {
    // IPv6 addresses are always enclosed in brackets
    if let Some((address, _)) = host.strip_prefix('[').and_then(|h| h.split_once(']')) {
        return address.parse::<Ipv6Addr>().is_ok();
    }
    let name = host.split(':').next().unwrap_or_default();
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    !name.contains('.')
        || name.parse::<std::net::Ipv4Addr>().is_ok()
        || LOCAL_DOMAINS.iter().any(|domain| name.ends_with(domain))
        || allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(&name))
}

/// Verify the password of a HTTP basic `Authorization` header. The username is ignored.
fn is_authorized(authorization: Option<&str>, password: &str) -> bool {
    let Some((scheme, credentials)) = authorization.and_then(|value| value.split_once(' ')) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return false;
    }
    let Ok(credentials) = BASE64_STANDARD.decode(credentials.trim()) else {
        return false;
    };
    let Some(separator) = credentials.iter().position(|&b| b == b':') else {
        return false;
    };
    let given = &credentials[separator + 1..];
    // don't leak the position of the first wrong character
    given.len() == password.len()
        && given
            .iter()
            .zip(password.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// Read the body of a state-changing request.
///
/// Only accepts JSON content: browsers can't send it to another site without permission of the
/// server (CORS preflight request), which is never given. This prevents that any website opened in a
/// browser on the local network is able to change settings (CSRF).
fn read_json_body(request: &Request) -> Result<&str, Response> {
    let is_json = request
        .header("Content-Type")
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(Response::text(415, "Content-Type must be application/json"));
    }

    std::str::from_utf8(&request.body)
        .map_err(|_| Response::text(400, "Request body is not valid UTF-8"))
}

fn handle_request(config: &WebServerConfig, request: &Request) -> Response {
    if let Some(password) = &config.password {
        if !is_authorized(request.header("Authorization"), password) {
            return Response::text(401, "Login required").with_header(
                "WWW-Authenticate",
                r#"Basic realm="aoostar-display", charset="UTF-8""#,
            );
        }
    } else if !request
        .header_values("Host")
        .all(|host| is_allowed_host(host, &config.allowed_hosts))
    {
        // Browsers always send the header, it's only missing in simple scripts
        warn!("WebUI: Rejected request for an unknown host name");
        return Response::text(
            403,
            "Unknown host name. Use the IP address of the server, or set WEB_ALLOWED_HOSTS or \
             WEB_PASSWORD in the container settings.",
        );
    }

    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => Response::new(200, "text/html; charset=utf-8", INDEX_HTML),
        ("GET", "/api/logo.png") => Response::new(200, "image/png", AOOSTAR_LOGO_PNG)
            .with_header("Cache-Control", "max-age=86400"),
        ("GET", "/api/preview") => get_preview(config),
        ("GET", "/api/status") => get_status(config),
        // Always return a valid document, even if the file was manually edited and is invalid
        ("GET", "/api/settings") => {
            match serde_json::to_string(&load_settings(&config.settings_path)) {
                Ok(json) => json_response(json),
                Err(e) => Response::text(500, format!("Error serializing settings: {e}")),
            }
        }
        ("POST", "/api/settings") => match read_json_body(request) {
            Ok(body) => post_settings(config, body),
            Err(response) => response,
        },
        ("POST", "/api/power") => match read_json_body(request) {
            Ok(body) => post_power(body),
            Err(response) => response,
        },
        ("POST", "/api/panel/switch") => match read_json_body(request) {
            Ok(_) => {
                config.switch_panel_signal.store(true, Ordering::Relaxed);
                info!("WebUI: Triggered next panel switch");
                success_response()
            }
            Err(response) => response,
        },
        _ => Response::text(404, "Not Found"),
    }
}

fn get_preview(config: &WebServerConfig) -> Response {
    let frame = config
        .latest_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    match frame {
        Some(bytes) => Response::new(200, "image/jpeg", bytes)
            .with_header("Cache-Control", "no-cache, no-store, must-revalidate"),
        None => Response::text(503, "No preview available yet"),
    }
}

fn get_status(config: &WebServerConfig) -> Response {
    let power_state = fs::read_to_string(SCREEN_POWER_FILE).unwrap_or_else(|_| "auto".to_string());
    let panel_name = config
        .active_panel_name
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let sensors = config
        .sensor_values
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();

    let status = serde_json::json!({
        "version": config.version,
        "power_state": power_state.trim(),
        "is_sleeping": config.is_sleeping.load(Ordering::Relaxed),
        "display_connected": config.display_connected.load(Ordering::Relaxed),
        "active_panel_name": panel_name,
        "sensors": sensors,
    });
    json_response(status.to_string())
}

fn post_settings(config: &WebServerConfig, body: &str) -> Response {
    let settings = match serde_json::from_str::<Settings>(body) {
        Ok(settings) => settings,
        Err(e) => {
            warn!("WebUI: Invalid settings JSON received: {e}");
            return Response::text(400, format!("Invalid settings: {e}"));
        }
    };
    if let Err(message) = settings.validate(config.panel_count) {
        warn!("WebUI: Invalid settings received: {message}");
        return Response::text(400, format!("Invalid settings: {message}"));
    }

    let json = match serde_json::to_string_pretty(&settings) {
        Ok(json) => json,
        Err(e) => return Response::text(500, format!("Error serializing settings: {e}")),
    };
    if let Err(e) = write_file_atomic(&config.settings_path, json.as_bytes()) {
        error!("WebUI: Failed to write {:?}: {e}", config.settings_path);
        return Response::text(500, format!("Failed to write settings: {e}"));
    }
    info!(
        "WebUI: Updated settings saved to {:?}",
        config.settings_path
    );
    success_response()
}

#[derive(Deserialize)]
struct PowerRequest {
    action: String,
}

fn post_power(body: &str) -> Response {
    let action = match serde_json::from_str::<PowerRequest>(body) {
        Ok(request) if matches!(request.action.as_str(), "on" | "off" | "auto") => request.action,
        _ => return Response::text(400, "Invalid power action (expected on, off, or auto)"),
    };
    if let Err(e) = write_file_atomic(Path::new(SCREEN_POWER_FILE), action.as_bytes()) {
        error!("WebUI: Failed to write {SCREEN_POWER_FILE}: {e}");
        return Response::text(500, format!("Failed to set screen power: {e}"));
    }
    info!("WebUI: Set screen power to '{action}'");
    success_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    struct TestServer {
        port: u16,
        dir: PathBuf,
    }

    impl TestServer {
        /// Every test requires its own port, since tests run in parallel.
        fn start(port: u16, password: Option<&str>) -> Self {
            let dir =
                std::env::temp_dir().join(format!("asterctl-web-{}-{port}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            start_web_server(WebServerConfig {
                port,
                version: "1.2.3".to_string(),
                settings_path: dir.join("settings.json"),
                password: password.map(String::from),
                allowed_hosts: vec!["nas.example.com".to_string()],
                panel_count: 5,
                latest_frame: Arc::new(Mutex::new(Some(vec![1, 2, 3, 4]))),
                active_panel_name: Arc::new(Mutex::new("test_panel".to_string())),
                switch_panel_signal: Arc::new(AtomicBool::new(false)),
                is_sleeping: Arc::new(AtomicBool::new(false)),
                display_connected: Arc::new(AtomicBool::new(false)),
                sensor_values: Arc::new(RwLock::new(HashMap::new())),
            });
            Self { port, dir }
        }

        fn connect(&self) -> TcpStream {
            for _ in 0..100 {
                if let Ok(stream) = TcpStream::connect(("127.0.0.1", self.port)) {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    return stream;
                }
                thread::sleep(Duration::from_millis(20));
            }
            panic!("web server not reachable");
        }

        fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> String {
            let mut stream = self.connect();
            write!(
                stream,
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        }

        fn post_json(&self, path: &str, body: &str) -> String {
            self.request("POST", path, "Content-Type: application/json\r\n", body)
        }

        fn stored_settings(&self) -> Option<Settings> {
            crate::cfg::read_settings(self.dir.join("settings.json")).ok()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn test_web_server_startup_and_get() {
        let server = TestServer::start(18744, None);
        let response = server.request("GET", "/", "", "");
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("AOOSTAR WTR Max"));
        assert!(
            server
                .request("GET", "/foo", "", "")
                .starts_with("HTTP/1.1 404")
        );
    }

    #[test]
    fn test_settings_round_trip_and_validation() {
        let server = TestServer::start(18745, None);
        let mut settings = Settings::default();
        settings.general.active_panels = vec![2, 5];
        settings.power.standby_delay_seconds = 120;
        settings.docker.pinned_containers = vec!["plex".into()];
        let response =
            server.post_json("/api/settings", &serde_json::to_string(&settings).unwrap());
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        let expected = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            serde_json::to_value(server.stored_settings()).unwrap(),
            expected
        );

        for invalid in [
            r#"{"general":{"activePanels":[99]}}"#,
            "{",
            r#"{"general":{"switchTime":-1}}"#,
        ] {
            let response = server.post_json("/api/settings", invalid);
            assert!(response.starts_with("HTTP/1.1 400"), "{response}");
        }
        assert_eq!(
            serde_json::to_value(server.stored_settings()).unwrap(),
            expected
        );
    }

    #[test]
    fn test_invalid_settings_file_returns_valid_json() {
        let server = TestServer::start(18746, None);
        fs::write(server.dir.join("settings.json"), r#"{"general": True"#).unwrap();
        let response = server.request("GET", "/api/settings", "", "");
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(serde_json::from_str::<Settings>(body).is_ok(), "{response}");
    }

    #[test]
    fn test_cross_site_request_is_rejected() {
        let server = TestServer::start(18747, None);
        // content types which can be sent by any website
        for content_type in [
            "text/plain",
            "application/x-www-form-urlencoded",
            "multipart/form-data",
        ] {
            let headers =
                format!("Origin: https://evil.example\r\nContent-Type: {content_type}\r\n");
            for path in ["/api/settings", "/api/power", "/api/panel/switch"] {
                let response = server.request("POST", path, &headers, "{}");
                assert!(response.starts_with("HTTP/1.1 415"), "{response}");
            }
        }
        // preflight request must not be permitted
        let response = server.request(
            "OPTIONS",
            "/api/settings",
            "Origin: https://evil.example\r\n",
            "",
        );
        assert!(
            !response.to_lowercase().contains("access-control-allow"),
            "{response}"
        );
        assert!(server.stored_settings().is_none());
    }

    #[test]
    fn test_stalled_client_does_not_block_others() {
        let server = TestServer::start(18748, None);
        let mut stalled = Vec::new();
        for _ in 0..20 {
            let mut stream = server.connect();
            stream
                .write_all(b"POST /api/power HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: 5000\r\n\r\n{")
                .unwrap();
            stalled.push(stream);
        }
        thread::sleep(Duration::from_millis(100));
        assert!(
            server
                .request("GET", "/api/status", "", "")
                .starts_with("HTTP/1.1 200")
        );
    }

    #[test]
    fn test_status_without_display() {
        let server = TestServer::start(18754, None);
        let response = server.request("GET", "/api/status", "", "");
        assert!(
            response.contains(r#""display_connected":false"#),
            "{response}"
        );
        assert!(response.contains(r#""version":"1.2.3""#), "{response}");
    }

    #[test]
    fn test_oversized_body_is_rejected() {
        let server = TestServer::start(18749, None);
        let response = server.post_json("/api/settings", &" ".repeat(http::MAX_BODY_BYTES + 1));
        assert!(response.starts_with("HTTP/1.1 413"), "{response}");
    }

    #[test]
    fn test_password_protection() {
        let server = TestServer::start(18750, Some("se:cret"));
        let response = server.request("GET", "/api/status", "", "");
        assert!(response.starts_with("HTTP/1.1 401"), "{response}");
        assert!(response.contains("WWW-Authenticate"));

        let auth = |credentials: &str| {
            let headers = format!(
                "Authorization: Basic {}\r\n",
                BASE64_STANDARD.encode(credentials)
            );
            server.request("GET", "/api/status", &headers, "")
        };
        assert!(auth("admin:se:cret").starts_with("HTTP/1.1 200"));
        assert!(auth("admin:wrong!!").starts_with("HTTP/1.1 401"));
        assert!(auth("admin:").starts_with("HTTP/1.1 401"));
        assert!(auth("se:cret").starts_with("HTTP/1.1 401"));
    }

    #[test]
    fn test_allowed_hosts() {
        let allowed = |host: &str| is_allowed_host(host, &["nas.example.com".to_string()]);
        for host in [
            "192.168.1.10:8744",
            "192.168.1.10",
            "[fd00::1]:8744",
            "localhost:8744",
            "Tower:8744",
            "tower.local:8744",
            "tower.home.arpa",
            "NAS.example.com:8744",
        ] {
            assert!(allowed(host), "{host}");
        }
        for host in [
            "",
            ":8744",
            "evil.example",
            "evil.example.:8744",
            "192.168.1.10.evil.example",
            "evil.nas.example.com",
            "local.evil.example:8744",
            "[evil.example]:8744",
        ] {
            assert!(!allowed(host), "{host}");
        }
    }

    #[test]
    fn test_dns_rebinding_is_rejected() {
        let request = |server: &TestServer, headers: &str| {
            let mut stream = server.connect();
            write!(stream, "GET /api/status HTTP/1.1\r\n{headers}\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        let server = TestServer::start(18751, None);
        let rejected = request(&server, "Host: evil.example:18751\r\n");
        assert!(rejected.starts_with("HTTP/1.1 403"), "{rejected}");
        let rejected = request(&server, "Host: localhost\r\nHost: evil.example\r\n");
        assert!(rejected.starts_with("HTTP/1.1 403"), "{rejected}");
        assert!(request(&server, "Host: 127.0.0.1:18751\r\n").starts_with("HTTP/1.1 200"));
        assert!(request(&server, "").starts_with("HTTP/1.1 200"));

        // any host name can be used with a password, e.g. for a reverse proxy
        let server = TestServer::start(18752, Some("secret"));
        let auth = BASE64_STANDARD.encode("admin:secret");
        let headers = format!("Host: evil.example\r\nAuthorization: Basic {auth}\r\n");
        assert!(request(&server, &headers).starts_with("HTTP/1.1 200"));
        assert!(request(&server, "Host: evil.example\r\n").starts_with("HTTP/1.1 401"));
    }
}
