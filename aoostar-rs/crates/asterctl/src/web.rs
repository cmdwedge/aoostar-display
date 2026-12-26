// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge

//! Embedded Web Management Server on Port 8744.
//! Serves the configuration dashboard and live display preview.

use crate::cfg::{Settings, load_settings};
use crate::web_assets::INDEX_HTML;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use log::{error, info, warn};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server};

const AOOSTAR_LOGO_PNG: &[u8] = include_bytes!("aoostar_logo.png");
const SCREEN_POWER_FILE: &str = "/tmp/screen_power";
const MAX_REQUEST_BODY_BYTES: u64 = 65_536;
/// Maximum number of requests handled at the same time.
const MAX_CONCURRENT_REQUESTS: usize = 64;

/// Serializes file updates from concurrent requests.
static FILE_WRITE_LOCK: Mutex<()> = Mutex::new(());

type HttpResponse = Response<Cursor<Vec<u8>>>;

pub struct WebServerConfig {
    pub port: u16,
    pub settings_path: PathBuf,
    /// Optional password for HTTP basic authentication. The username is ignored.
    pub password: Option<String>,
    /// Number of defined panels, used to validate the active panel selection.
    pub panel_count: usize,
    pub latest_frame: Arc<Mutex<Option<Vec<u8>>>>,
    pub active_panel_name: Arc<Mutex<String>>,
    pub switch_panel_signal: Arc<AtomicBool>,
    pub is_sleeping: Arc<AtomicBool>,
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
        let server = match Server::http(&addr) {
            Ok(s) => {
                info!("WebUI server listening at http://{}", addr);
                s
            }
            Err(e) => {
                error!("Failed to start WebUI server on {}: {}", addr, e);
                return;
            }
        };
        if config.password.is_none() {
            info!("WebUI is not password protected. Set WEB_PASSWORD to require a login.");
        }

        let config = Arc::new(config);
        let active_requests = Arc::new(AtomicUsize::new(0));

        // tiny_http has no read timeout: every request needs its own thread, otherwise a single stalled
        // client would block all others.
        for mut request in server.incoming_requests() {
            while active_requests.load(Ordering::Acquire) >= MAX_CONCURRENT_REQUESTS {
                thread::sleep(std::time::Duration::from_millis(50));
            }
            active_requests.fetch_add(1, Ordering::AcqRel);

            let config = config.clone();
            let guard = RequestGuard(active_requests.clone());
            let handler = move || {
                let _guard = guard;
                let response = handle_request(&config, &mut request);
                let _ = request.respond(response);
            };
            if let Err(e) = thread::Builder::new().name("web".into()).spawn(handler) {
                error!("Failed to start WebUI request thread: {e}");
            }
        }
    });
}

/// Decrements the active request counter when dropped, even if the request thread panics.
struct RequestGuard(Arc<AtomicUsize>);

impl Drop for RequestGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid static header")
}

fn data_response(content_type: &str, data: impl Into<Vec<u8>>) -> HttpResponse {
    Response::from_data(data)
        .with_header(header("Content-Type", content_type))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        // the page must not be embedded in other sites (clickjacking)
        .with_header(header("X-Frame-Options", "DENY"))
}

fn json_response(json: impl Into<String>) -> HttpResponse {
    data_response("application/json", json.into()).with_header(header("Cache-Control", "no-store"))
}

fn success_response() -> HttpResponse {
    json_response(r#"{"success":true}"#)
}

fn error_response(status: u16, message: impl Into<String>) -> HttpResponse {
    data_response("text/plain; charset=utf-8", message.into()).with_status_code(status)
}

fn request_header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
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
fn read_json_body(request: &mut Request) -> Result<String, HttpResponse> {
    let is_json = request_header(request, "Content-Type")
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(error_response(415, "Content-Type must be application/json"));
    }

    let mut body = String::new();
    request
        .as_reader()
        .take(MAX_REQUEST_BODY_BYTES + 1)
        .read_to_string(&mut body)
        .map_err(|e| error_response(400, format!("Error reading body: {e}")))?;
    if body.len() as u64 > MAX_REQUEST_BODY_BYTES {
        return Err(error_response(413, "Request body exceeds 64 KB limit"));
    }
    Ok(body)
}

fn handle_request(config: &WebServerConfig, request: &mut Request) -> HttpResponse {
    if let Some(password) = &config.password
        && !is_authorized(request_header(request, "Authorization"), password)
    {
        return error_response(401, "Login required").with_header(header(
            "WWW-Authenticate",
            r#"Basic realm="aoostar-display", charset="UTF-8""#,
        ));
    }

    let method = request.method().clone();
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("/");

    match (method, path) {
        (Method::Get, "/") => data_response("text/html; charset=utf-8", INDEX_HTML),
        (Method::Get, "/api/logo.png") => data_response("image/png", AOOSTAR_LOGO_PNG)
            .with_header(header("Cache-Control", "max-age=86400")),
        (Method::Get, "/api/preview") => get_preview(config),
        (Method::Get, "/api/status") => get_status(config),
        // Always return a valid document, even if the file was manually edited and is invalid
        (Method::Get, "/api/settings") => {
            match serde_json::to_string(&load_settings(&config.settings_path)) {
                Ok(json) => json_response(json),
                Err(e) => error_response(500, format!("Error serializing settings: {e}")),
            }
        }
        (Method::Post, "/api/settings") => match read_json_body(request) {
            Ok(body) => post_settings(config, &body),
            Err(response) => response,
        },
        (Method::Post, "/api/power") => match read_json_body(request) {
            Ok(body) => post_power(&body),
            Err(response) => response,
        },
        (Method::Post, "/api/panel/switch") => match read_json_body(request) {
            Ok(_) => {
                config.switch_panel_signal.store(true, Ordering::Relaxed);
                info!("WebUI: Triggered next panel switch");
                success_response()
            }
            Err(response) => response,
        },
        _ => error_response(404, "Not Found"),
    }
}

fn get_preview(config: &WebServerConfig) -> HttpResponse {
    let frame = config
        .latest_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    match frame {
        Some(bytes) => data_response("image/jpeg", bytes).with_header(header(
            "Cache-Control",
            "no-cache, no-store, must-revalidate",
        )),
        None => error_response(503, "No preview available yet"),
    }
}

fn get_status(config: &WebServerConfig) -> HttpResponse {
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
        "power_state": power_state.trim(),
        "is_sleeping": config.is_sleeping.load(Ordering::Relaxed),
        "active_panel_name": panel_name,
        "sensors": sensors,
    });
    json_response(status.to_string())
}

fn post_settings(config: &WebServerConfig, body: &str) -> HttpResponse {
    let settings = match serde_json::from_str::<Settings>(body) {
        Ok(settings) => settings,
        Err(e) => {
            warn!("WebUI: Invalid settings JSON received: {e}");
            return error_response(400, format!("Invalid settings: {e}"));
        }
    };
    if let Err(message) = settings.validate(config.panel_count) {
        warn!("WebUI: Invalid settings received: {message}");
        return error_response(400, format!("Invalid settings: {message}"));
    }

    let json = match serde_json::to_string_pretty(&settings) {
        Ok(json) => json,
        Err(e) => return error_response(500, format!("Error serializing settings: {e}")),
    };
    if let Err(e) = write_file_atomic(&config.settings_path, json.as_bytes()) {
        error!("WebUI: Failed to write {:?}: {e}", config.settings_path);
        return error_response(500, format!("Failed to write settings: {e}"));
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

fn post_power(body: &str) -> HttpResponse {
    let action = match serde_json::from_str::<PowerRequest>(body) {
        Ok(request) if matches!(request.action.as_str(), "on" | "off" | "auto") => request.action,
        _ => return error_response(400, "Invalid power action (expected on, off, or auto)"),
    };
    if let Err(e) = write_file_atomic(Path::new(SCREEN_POWER_FILE), action.as_bytes()) {
        error!("WebUI: Failed to write {SCREEN_POWER_FILE}: {e}");
        return error_response(500, format!("Failed to set screen power: {e}"));
    }
    info!("WebUI: Set screen power to '{action}'");
    success_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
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
                settings_path: dir.join("settings.json"),
                password: password.map(String::from),
                panel_count: 5,
                latest_frame: Arc::new(Mutex::new(Some(vec![1, 2, 3, 4]))),
                active_panel_name: Arc::new(Mutex::new("test_panel".to_string())),
                switch_panel_signal: Arc::new(AtomicBool::new(false)),
                is_sleeping: Arc::new(AtomicBool::new(false)),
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
        for _ in 0..5 {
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
    fn test_oversized_body_is_rejected() {
        let server = TestServer::start(18749, None);
        let response = server.post_json(
            "/api/settings",
            &" ".repeat(MAX_REQUEST_BODY_BYTES as usize + 1),
        );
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
}
