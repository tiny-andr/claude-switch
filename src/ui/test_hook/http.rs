//! Minimal loopback-only HTTP/1.1 control endpoint for the test-hooks surface.
//!
//! Design rules: one request per connection, no chunked decoding, bounded request line,
//! header section and body, strict Host/Origin checks, constant-time bearer token comparison,
//! and zero logging of request bodies or credentials. Responses never carry CORS headers.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use zeroize::Zeroizing;

pub const MAX_REQUEST_LINE: usize = 8 * 1024;
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

pub struct HttpContext {
    pub token: Zeroizing<String>,
    pub port: u16,
    pub pid: u32,
}

struct RawRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

#[derive(Debug)]
struct RequestError {
    status: u16,
    code: &'static str,
    message: &'static str,
    detail: Option<&'static str>,
}

impl RequestError {
    fn bad(detail: Option<&'static str>) -> Self {
        Self { status: 400, code: "E_BAD_REQUEST", message: "bad request", detail }
    }
    fn too_large() -> Self {
        Self { status: 413, code: "E_TOO_LARGE", message: "request too large", detail: None }
    }
    fn envelope(&self) -> Value {
        error_envelope(self.code, self.message, self.detail)
    }
}

fn error_envelope(code: &'static str, message: &'static str, detail: Option<&'static str>) -> Value {
    let mut err = serde_json::Map::new();
    err.insert("code".into(), Value::String(code.into()));
    err.insert("message".into(), Value::String(message.into()));
    if let Some(d) = detail {
        err.insert("detail".into(), Value::String(d.into()));
    }
    json!({ "ok": false, "schema": 1, "error": Value::Object(err) })
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

pub fn serve(listener: TcpListener, ctx: Arc<HttpContext>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                // Each connection gets its own short-lived worker so parallel clients are not
                // serialized by the accept loop; all state/action work still runs serially on
                // the UI thread through the bridge.
                let ctx = Arc::clone(&ctx);
                let _ = std::thread::Builder::new()
                    .name("claude-test-http-conn".to_string())
                    .spawn(move || handle_connection(stream, &ctx));
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn handle_connection(mut stream: TcpStream, ctx: &HttpContext) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    match read_request(&mut stream) {
        Ok(req) => {
            let (status, body) = route(&req, ctx);
            write_json(&mut stream, status, &body);
            if req.method == "POST" && req.path == "/v1/shutdown" && status == 200 {
                if let Some(hwnd) = super::bridge::main_hwnd() {
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                            hwnd,
                            super::WM_TEST_SHUTDOWN,
                            0,
                            0,
                        );
                    }
                }
            }
        }
        Err(err) => {
            write_json(&mut stream, err.status, &err.envelope());
        }
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn read_request(stream: &mut TcpStream) -> Result<RawRequest, RequestError> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if let Some(line_end) = find_subsequence(&buf, b"\r\n") {
            if line_end > MAX_REQUEST_LINE {
                return Err(RequestError::too_large());
            }
            if buf.len().saturating_sub(line_end + 2) > MAX_HEADER_BYTES + 4 {
                return Err(RequestError::too_large());
            }
        } else if buf.len() > MAX_REQUEST_LINE {
            return Err(RequestError::too_large());
        }
        if buf.len() > MAX_REQUEST_LINE + 2 + MAX_HEADER_BYTES + 4 {
            return Err(RequestError::too_large());
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(RequestError::bad(Some("empty"))),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Err(RequestError::bad(Some("read"))),
        }
    };
    // Re-check exact section limits.
    let first_crlf = find_subsequence(&buf[..header_end], b"\r\n")
        .ok_or_else(|| RequestError::bad(None))?;
    if first_crlf > MAX_REQUEST_LINE {
        return Err(RequestError::too_large());
    }
    let headers_len = header_end - 4 - (first_crlf + 2);
    if headers_len > MAX_HEADER_BYTES {
        return Err(RequestError::too_large());
    }
    let head_bytes = &buf[..header_end - 4];
    let head_text = std::str::from_utf8(head_bytes)
        .map_err(|_| RequestError::bad(None))?;
    let mut lines = head_text.split("\r\n");
    let request_line = lines.next().ok_or_else(|| RequestError::bad(None))?;
    if request_line.len() > MAX_REQUEST_LINE {
        return Err(RequestError::too_large());
    }
    let mut parts = request_line.split(' ');
    let method = parts.next().ok_or_else(|| RequestError::bad(None))?;
    let target = parts.next().ok_or_else(|| RequestError::bad(None))?;
    let version = parts.next().ok_or_else(|| RequestError::bad(None))?;
    if parts.next().is_some()
        || method.is_empty()
        || target.is_empty()
        || version != "HTTP/1.1"
        || !target.starts_with('/')
    {
        return Err(RequestError::bad(None));
    }
    if !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(RequestError::bad(None));
    }
    let path = target.split('?').next().unwrap_or(target).to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() || line.starts_with(' ') || line.starts_with('\t') {
            return Err(RequestError::bad(None));
        }
        let (name, value) = line.split_once(':').ok_or_else(|| RequestError::bad(None))?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(RequestError::bad(None));
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
        if headers.len() > 128 {
            return Err(RequestError::bad(None));
        }
    }
    let mut content_length: usize = 0;
    let mut saw_cl = false;
    for (name, value) in &headers {
        if name == "transfer-encoding" {
            return Err(RequestError::bad(None));
        }
        if name == "content-length" {
            if saw_cl || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(RequestError::bad(None));
            }
            saw_cl = true;
            let len: u64 = value.parse().map_err(|_| RequestError::bad(None))?;
            if len > MAX_BODY_BYTES as u64 {
                return Err(RequestError::too_large());
            }
            content_length = len as usize;
        }
    }
    let mut body: Vec<u8> = Vec::with_capacity(content_length);
    let leftover = &buf[header_end..];
    let take = leftover.len().min(content_length);
    body.extend_from_slice(&leftover[..take]);
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let mut tmp = vec![0u8; remaining.min(8192)];
        match stream.read(&mut tmp) {
            Ok(0) => return Err(RequestError::bad(Some("body"))),
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => return Err(RequestError::bad(Some("body"))),
        }
    }
    Ok(RawRequest { method: method.to_string(), path, headers, body })
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let max = a.len().max(b.len());
    let mut diff: u8 = 0;
    for i in 0..max {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        diff |= x ^ y;
    }
    diff == 0 && a.len() == b.len()
}

fn has_valid_bearer(req: &RawRequest, token: &str) -> bool {
    let auths: Vec<&str> = req
        .headers
        .iter()
        .filter(|(n, _)| n == "authorization")
        .map(|(_, v)| v.as_str())
        .collect();
    if auths.len() != 1 {
        return false;
    }
    match auths[0].strip_prefix("Bearer ") {
        Some(presented) => ct_eq(presented.as_bytes(), token.as_bytes()),
        None => false,
    }
}

fn ui_post(command: super::bridge::TestCommand) -> (u16, Value) {
    let Some(bridge) = super::bridge::global() else {
        let err = super::semantic::TestError::ui_timeout();
        return (err.status, err.envelope());
    };
    match bridge.post(command) {
        Ok(value) => (200, value),
        Err(err) => (err.status, err.envelope()),
    }
}

fn route(req: &RawRequest, ctx: &HttpContext) -> (u16, Value) {
    // Host must be the exact loopback authority of this listener.
    let expected_host = format!("127.0.0.1:{}", ctx.port);
    let hosts: Vec<&str> = req
        .headers
        .iter()
        .filter(|(n, _)| n == "host")
        .map(|(_, v)| v.as_str())
        .collect();
    if hosts.len() != 1 || !hosts[0].eq_ignore_ascii_case(&expected_host) {
        return (
            403,
            error_envelope("E_FORBIDDEN", "forbidden", None),
        );
    }
    if req.headers.iter().any(|(n, _)| n == "origin") {
        return (
            403,
            error_envelope("E_FORBIDDEN", "forbidden", None),
        );
    }
    if !has_valid_bearer(req, ctx.token.as_str()) {
        return (
            401,
            error_envelope("E_UNAUTHORIZED", "unauthorized", None),
        );
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/health") => (
            200,
            json!({
                "ok": true,
                "schema": 1,
                "mode": "test",
                "pid": ctx.pid,
                "version": env!("CARGO_PKG_VERSION"),
            }),
        ),
        (_, "/v1/health") => (
            405,
            error_envelope("E_METHOD_NOT_ALLOWED", "method not allowed", None),
        ),
        ("GET", "/v1/state") => ui_post(super::bridge::TestCommand::State),
        (_, "/v1/state") => (
            405,
            error_envelope("E_METHOD_NOT_ALLOWED", "method not allowed", None),
        ),
        ("POST", "/v1/actions") => match serde_json::from_slice::<Value>(&req.body) {
            Ok(value) => ui_post(super::bridge::TestCommand::Action(value)),
            Err(_) => (400, error_envelope("E_BAD_REQUEST", "bad request", None)),
        },
        (_, "/v1/actions") => (
            405,
            error_envelope("E_METHOD_NOT_ALLOWED", "method not allowed", None),
        ),
        ("POST", "/v1/shutdown") => {
            if valid_shutdown_body(&req.body) {
                (
                    200,
                    json!({ "ok": true, "schema": 1, "shutting_down": true }),
                )
            } else {
                (400, error_envelope("E_BAD_REQUEST", "bad request", None))
            }
        }
        (_, "/v1/shutdown") => (
            405,
            error_envelope("E_METHOD_NOT_ALLOWED", "method not allowed", None),
        ),
        _ => (404, error_envelope("E_NOT_FOUND", "not found", None)),
    }
}

fn valid_shutdown_body(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    if text.trim().is_empty() {
        return true;
    }
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(Value::Object(map)) => match map.get("schema") {
            None => true,
            Some(Value::Number(n)) if n.as_u64() == Some(1) => true,
            _ => false,
        },
        _ => false,
    }
}

fn write_json(stream: &mut TcpStream, status: u16, body: &Value) {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| {
        br#"{"ok":false,"schema":1,"error":{"code":"E_INTERNAL","message":"internal error"}}"#.to_vec()
    });
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status_reason(status),
        bytes.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_compare_matches_exact_bytes_only() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"abcd"));
        assert!(!ct_eq(b"", b"a"));
    }

    #[test]
    fn error_envelope_carries_schema_and_optional_detail() {
        let v = error_envelope("E_TEST_BLOCKED", "blocked in test mode", Some("autostart"));
        assert_eq!(v["ok"], false);
        assert_eq!(v["schema"], 1);
        assert_eq!(v["error"]["code"], "E_TEST_BLOCKED");
        assert_eq!(v["error"]["detail"], "autostart");
        let v2 = error_envelope("E_NOT_FOUND", "not found", None);
        assert!(v2["error"].get("detail").is_none());
    }
}
