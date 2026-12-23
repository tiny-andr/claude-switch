//! End-to-end proxy transport tests using only loopback sockets and fake credentials.
//! Covers SOCKS5 + RFC 1929 auth, HTTP forward proxy + Basic auth, both no-auth modes,
//! key checks, model lists, update checks, proxy testing and auth-failure diagnostics.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use claude_switch::model::{AuthMode, Provider};
use claude_switch::netcheck::{self, KeyCheckStatus, ModelListStatus};
use claude_switch::proxy::{self, ProxyConfig, ProxyScheme, ProxyTestStatus};
use claude_switch::tools::{self, ReleaseFailure, ReleaseState};
use claude_switch::update::{self, UpdateStatus};

const FAKE_USER: &str = "fake-proxy-user";
const FAKE_PASS: &str = "fake-proxy-pass-not-real";
const FAKE_API_KEY: &str = "sk-ant-fake-proxy-transport-key";
const RELEASE_URL: &str = "https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9";

#[derive(Clone, Debug)]
struct Captured {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Captured {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn parse_request(raw: &[u8]) -> Option<Captured> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let text = std::str::from_utf8(&raw[..end]).ok()?;
    let mut lines = text.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    Some(Captured { method, target, headers })
}

fn read_http_request(stream: &mut TcpStream) -> Option<Vec<u8>> {
    stream.set_read_timeout(Some(Duration::from_secs(8))).ok()?;
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() > 2 * 1024 * 1024 {
            return None;
        }
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let header_end = end + 4;
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let content_length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= header_end + content_length {
                data.truncate(header_end + content_length);
                return Some(data);
            }
        }
    }
}

fn remove_header(raw: &[u8], name: &str) -> Vec<u8> {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { return raw.to_vec(); };
    let header_end = end + 4;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut out = String::new();
    for (i, line) in head.split("\r\n").enumerate() {
        let lower = line.to_ascii_lowercase();
        if i > 0 && lower.starts_with(&format!("{name}:")) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(&raw[header_end..]);
    bytes
}

fn pipe(mut client: TcpStream, mut upstream: TcpStream) {
    let Ok(mut client_read) = client.try_clone() else { return; };
    let Ok(mut upstream_write) = upstream.try_clone() else { return; };
    let _upload = thread::spawn(move || {
        let _ = io::copy(&mut client_read, &mut upstream_write);
        let _ = upstream_write.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut upstream, &mut client);
    let _ = client.shutdown(Shutdown::Write);
}

fn response(status: u16, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Fake origin server. Serves the same response body on every accepted connection.
fn spawn_upstream(body: &'static str, connections: usize) -> (String, Receiver<Captured>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let Ok((mut stream, _)) = listener.accept() else { break; };
            let Some(raw) = read_http_request(&mut stream) else { continue; };
            if let Some(captured) = parse_request(&raw) {
                let _ = tx.send(captured);
            }
            let _ = stream.write_all(&response(200, body));
            let _ = stream.flush();
            let _ = stream.shutdown(Shutdown::Write);
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), rx, handle)
}

/// Minimal SOCKS5 CONNECT server with optional RFC 1929 username/password.
fn spawn_socks5(credentials: Option<(&'static str, &'static str)>, connections: usize) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let Ok(mut client) = listener.accept().map(|(s, _)| s) else { break; };
            let _ = client.set_read_timeout(Some(Duration::from_secs(8)));
            let mut greeting = [0u8; 2];
            if client.read_exact(&mut greeting).is_err() || greeting[0] != 5 {
                continue;
            }
            let mut methods = vec![0u8; greeting[1] as usize];
            if client.read_exact(&mut methods).is_err() {
                continue;
            }
            if let Some((want_user, want_pass)) = credentials {
                if !methods.contains(&2) {
                    let _ = client.write_all(&[5, 0xFF]);
                    continue;
                }
                if client.write_all(&[5, 2]).is_err() {
                    continue;
                }
                let mut auth_head = [0u8; 2];
                if client.read_exact(&mut auth_head).is_err() || auth_head[0] != 1 {
                    continue;
                }
                let mut user = vec![0u8; auth_head[1] as usize];
                if client.read_exact(&mut user).is_err() {
                    continue;
                }
                let mut plen = [0u8; 1];
                if client.read_exact(&mut plen).is_err() {
                    continue;
                }
                let mut pass = vec![0u8; plen[0] as usize];
                if client.read_exact(&mut pass).is_err() {
                    continue;
                }
                if user != want_user.as_bytes() || pass != want_pass.as_bytes() {
                    let _ = client.write_all(&[1, 1]);
                    continue;
                }
                if client.write_all(&[1, 0]).is_err() {
                    continue;
                }
            } else {
                if !methods.contains(&0) || client.write_all(&[5, 0]).is_err() {
                    continue;
                }
            }
            let mut request = [0u8; 4];
            if client.read_exact(&mut request).is_err() || request[0] != 5 || request[1] != 1 || request[2] != 0 {
                continue;
            }
            let target_host = match request[3] {
                1 => {
                    let mut ip = [0u8; 4];
                    if client.read_exact(&mut ip).is_err() { continue; }
                    std::net::Ipv4Addr::from(ip).to_string()
                }
                3 => {
                    let mut len = [0u8; 1];
                    if client.read_exact(&mut len).is_err() { continue; }
                    let mut name = vec![0u8; len[0] as usize];
                    if client.read_exact(&mut name).is_err() { continue; }
                    String::from_utf8_lossy(&name).into_owned()
                }
                _ => continue,
            };
            let mut p = [0u8; 2];
            if client.read_exact(&mut p).is_err() { continue; }
            let target_port = u16::from_be_bytes(p);
            let Ok(upstream) = TcpStream::connect((target_host.as_str(), target_port)) else {
                let _ = client.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
                continue;
            };
            if client.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).is_err() {
                continue;
            }
            pipe(client, upstream);
        }
    });
    (port, handle)
}

/// Minimal HTTP proxy for plain-HTTP forward requests and CONNECT. With expected credentials,
/// missing/wrong Basic auth gets a real 407 before any upstream connection is attempted.
fn spawn_http_proxy(credentials: Option<(&'static str, &'static str)>, connections: usize) -> (u16, Receiver<Captured>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let expected = credentials.map(|(u, p)| format!("Basic {}", STANDARD.encode(format!("{u}:{p}"))));
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let Ok((mut client, _)) = listener.accept() else { break; };
            let Some(raw) = read_http_request(&mut client) else { continue; };
            let Some(captured) = parse_request(&raw) else { continue; };
            let _ = tx.send(captured.clone());
            if let Some(expected) = expected.as_deref() {
                if captured.header("proxy-authorization") != Some(expected) {
                    let _ = client.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"fake\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
            }
            if captured.method == "CONNECT" {
                let Ok(upstream) = TcpStream::connect(captured.target.as_str()) else { continue; };
                if client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").is_err() { continue; }
                pipe(client, upstream);
                continue;
            }
            let Some(after_scheme) = captured.target.strip_prefix("http://") else { continue; };
            let authority = after_scheme.split('/').next().unwrap_or(after_scheme);
            let Ok(upstream) = TcpStream::connect(authority) else {
                let _ = client.write_all(&response(502, "bad gateway"));
                continue;
            };
            // A real forward proxy consumes Proxy-Authorization and rewrites the absolute-form
            // request target to origin-form before contacting the origin.
            let forwarded = remove_header(&raw, "proxy-authorization");
            let header_end = forwarded.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let head = String::from_utf8_lossy(&forwarded[..header_end]).into_owned();
            let mut lines = head.split("\r\n");
            let first = lines.next().unwrap();
            let (method, rest) = first.split_once(' ').unwrap();
            let version = rest.rsplit_once(' ').map(|(_, v)| v).unwrap_or("HTTP/1.1");
            let origin_form = after_scheme.find('/').map(|i| &after_scheme[i..]).unwrap_or("/");
            let rewritten_head = format!("{method} {origin_form} {version}\r\n{}\r\n\r\n", lines.collect::<Vec<_>>().join("\r\n"));
            let mut rewritten = rewritten_head.into_bytes();
            rewritten.extend_from_slice(&forwarded[header_end + 4..]);
            let forwarded = rewritten;
            let Ok(mut upstream_writer) = upstream.try_clone() else { continue; };
            if upstream_writer.write_all(&forwarded).is_err() { continue; }
            pipe(client, upstream_writer);
        }
    });
    (port, rx, handle)
}

fn provider(upstream: &str) -> Provider {
    Provider {
        id: 1,
        name: "Fake Proxy Provider".to_string(),
        base_url: upstream.to_string(),
        models_url: None,
        auth: AuthMode::Bearer,
        api_key: FAKE_API_KEY.to_string(),
        models: vec!["fake-model".to_string()],
        model_context_windows: Default::default(),
        model_output_tokens: Default::default(),
    }
}

fn config(scheme: ProxyScheme, port: u16) -> ProxyConfig {
    ProxyConfig {
        enabled: true,
        scheme,
        host: "127.0.0.1".to_string(),
        port,
        username: String::new(),
        password: String::new(),
    }
}

const MESSAGE_JSON: &str = r#"{"id":"msg_fake","type":"message","role":"assistant","content":[{"type":"text","text":"pong"}],"model":"fake-model","stop_reason":"end_turn"}"#;
const MODELS_JSON: &str = r#"{"data":[{"id":"fake-model-a"},{"id":"fake-model-b"}],"has_more":false}"#;
const RELEASE_JSON: &str = r#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9","draft":false,"prerelease":false}"#;
const NO_PROXY: AtomicBool = AtomicBool::new(false);

#[test]
fn socks5_with_username_password_routes_every_online_action() {
    let (proxy_port, socks) = spawn_socks5(Some((FAKE_USER, FAKE_PASS)), 4);
    let cfg = ProxyConfig { username: FAKE_USER.into(), password: FAKE_PASS.into(), ..config(ProxyScheme::Socks5, proxy_port) };
    let timeout = Duration::from_secs(8);

    let (upstream, _seen, server) = spawn_upstream(MESSAGE_JSON, 1);
    let key = netcheck::check_key_with_proxy(&provider(&upstream), "fake-model", &NO_PROXY, timeout, &cfg);
    assert_eq!(key.status, KeyCheckStatus::Usable, "{}", key.summary);
    server.join().unwrap();

    let (upstream, _seen, server) = spawn_upstream(MODELS_JSON, 1);
    let models = netcheck::fetch_models_with_proxy(&provider(&upstream), &NO_PROXY, timeout, &cfg);
    assert_eq!(models.status, ModelListStatus::Success, "{}", models.summary);
    assert_eq!(models.models, ["fake-model-a", "fake-model-b"]);
    server.join().unwrap();

    let (upstream, seen, server) = spawn_upstream(RELEASE_JSON, 1);
    let endpoint = format!("{upstream}/repos/tiny-andr/claude-switch/releases/latest");
    let update = update::check_latest_at_with_proxy(&endpoint, &cfg, &NO_PROXY, timeout);
    assert_eq!(update.status, UpdateStatus::UpdateAvailable { latest: "9.9.9".into(), url: RELEASE_URL.into() });
    assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap().method, "GET");
    server.join().unwrap();

    let (upstream, seen, server) = spawn_upstream("pong", 1);
    let tested = proxy::test_proxy_at(&cfg, &upstream, &NO_PROXY, timeout);
    assert_eq!(tested.status, ProxyTestStatus::Reachable { http_status: 200 }, "{tested:?}");
    let captured = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(captured.header("proxy-authorization").is_none(), "SOCKS5 credentials stay in the tunnel handshake");
    server.join().unwrap();
    socks.join().unwrap();
}

#[test]
fn socks5_without_credentials_and_http_forward_proxy_without_credentials_work() {
    let timeout = Duration::from_secs(8);
    let (socks_port, socks) = spawn_socks5(None, 1);
    let (upstream, _seen, server) = spawn_upstream(MESSAGE_JSON, 1);
    let cfg = config(ProxyScheme::Socks5, socks_port);
    let key = netcheck::check_key_with_proxy(&provider(&upstream), "fake-model", &NO_PROXY, timeout, &cfg);
    assert_eq!(key.status, KeyCheckStatus::Usable, "{}", key.summary);
    server.join().unwrap();
    socks.join().unwrap();

    let (http_port, seen, http) = spawn_http_proxy(None, 1);
    let (upstream, origin_seen, server) = spawn_upstream(MODELS_JSON, 1);
    let cfg = config(ProxyScheme::Http, http_port);
    let models = netcheck::fetch_models_with_proxy(&provider(&upstream), &NO_PROXY, timeout, &cfg);
    assert_eq!(models.status, ModelListStatus::Success, "{}", models.summary);
    let proxy_request = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(proxy_request.header("proxy-authorization").is_none());
    let origin_request = origin_seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(origin_request.method, "GET");
    assert!(origin_request.target.starts_with("/v1/models"), "forward proxy receives absolute-form, origin receives path");
    server.join().unwrap();
    http.join().unwrap();
}

#[test]
fn http_proxy_basic_auth_reaches_key_fetch_proxy_test_and_never_leaks_header_to_origin() {
    let (proxy_port, seen, http) = spawn_http_proxy(Some((FAKE_USER, FAKE_PASS)), 3);
    let cfg = ProxyConfig { username: FAKE_USER.into(), password: FAKE_PASS.into(), ..config(ProxyScheme::Http, proxy_port) };
    let timeout = Duration::from_secs(8);

    let (upstream, origin_seen, server) = spawn_upstream(MESSAGE_JSON, 1);
    let key = netcheck::check_key_with_proxy(&provider(&upstream), "fake-model", &NO_PROXY, timeout, &cfg);
    assert_eq!(key.status, KeyCheckStatus::Usable, "{}", key.summary);
    let proxied = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(proxied.header("proxy-authorization"), Some(format!("Basic {}", STANDARD.encode(format!("{FAKE_USER}:{FAKE_PASS}"))).as_str()));
    let origin = origin_seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(origin.header("proxy-authorization").is_none(), "proxy credentials must never reach the provider");
    assert!(origin.header("authorization").is_some(), "provider auth still reaches the provider through the tunneled request");
    server.join().unwrap();

    let (upstream, _origin_seen, server) = spawn_upstream(MODELS_JSON, 1);
    let models = netcheck::fetch_models_with_proxy(&provider(&upstream), &NO_PROXY, timeout, &cfg);
    assert_eq!(models.status, ModelListStatus::Success, "{}", models.summary);
    let _ = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    server.join().unwrap();

    let (upstream, _origin_seen, server) = spawn_upstream("pong", 1);
    let tested = proxy::test_proxy_at(&cfg, &upstream, &NO_PROXY, timeout);
    assert_eq!(tested.status, ProxyTestStatus::Reachable { http_status: 200 }, "{tested:?}");
    let _ = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    server.join().unwrap();
    http.join().unwrap();
}

#[test]
fn passphrases_with_at_and_colon_are_accepted_by_http_basic_proxy() {
    let password: &'static str = "p@ss:with:@-specials";
    let (proxy_port, seen, http) = spawn_http_proxy(Some((FAKE_USER, password)), 1);
    let cfg = ProxyConfig { username: FAKE_USER.into(), password: password.into(), ..config(ProxyScheme::Http, proxy_port) };
    let (upstream, _origin_seen, server) = spawn_upstream(MESSAGE_JSON, 1);
    let key = netcheck::check_key_with_proxy(&provider(&upstream), "fake-model", &NO_PROXY, Duration::from_secs(8), &cfg);
    assert_eq!(key.status, KeyCheckStatus::Usable, "{}", key.summary);
    assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap().header("proxy-authorization"), Some(format!("Basic {}", STANDARD.encode(format!("{FAKE_USER}:{password}"))).as_str()));
    server.join().unwrap();
    http.join().unwrap();
}

#[test]
fn wrong_credentials_are_reported_as_proxy_auth_failures_for_both_schemes() {
    let timeout = Duration::from_secs(8);
    let (socks_port, socks) = spawn_socks5(Some((FAKE_USER, FAKE_PASS)), 1);
    let mut cfg = ProxyConfig { username: FAKE_USER.into(), password: "wrong-fake-password".into(), ..config(ProxyScheme::Socks5, socks_port) };
    let tested = proxy::test_proxy_at(&cfg, "http://127.0.0.1:9/never", &NO_PROXY, timeout);
    assert_eq!(tested.status, ProxyTestStatus::AuthFailed, "{tested:?}");
    socks.join().unwrap();

    let (http_port, _seen, http) = spawn_http_proxy(Some((FAKE_USER, FAKE_PASS)), 4);
    cfg.scheme = ProxyScheme::Http;
    cfg.port = http_port;
    cfg.password = "wrong-fake-password".into();
    let tested = proxy::test_proxy_at(&cfg, "http://127.0.0.1:9/never", &NO_PROXY, timeout);
    assert_eq!(tested.status, ProxyTestStatus::AuthFailed, "{tested:?}");

    let key = netcheck::check_key_with_proxy(&provider("http://127.0.0.1:9"), "fake-model", &NO_PROXY, timeout, &cfg);
    assert_eq!(key.status, KeyCheckStatus::NetworkError);
    assert!(key.summary.contains("代理认证失败"), "{}", key.summary);
    assert!(!key.summary.contains("wrong-fake-password"));

    let models = netcheck::fetch_models_with_proxy(&provider("http://127.0.0.1:9"), &NO_PROXY, timeout, &cfg);
    assert_eq!(models.status, ModelListStatus::NetworkError);
    assert!(models.summary.contains("代理认证失败"), "{}", models.summary);

    let update = update::check_latest_at_with_proxy("http://127.0.0.1:9/releases/latest", &cfg, &NO_PROXY, timeout);
    assert_eq!(update.status, UpdateStatus::ProxyAuth);
    http.join().unwrap();
}

#[test]
fn refused_and_silent_proxies_are_reported_as_unreachable_and_timeout() {
    // Nothing listening on this port: both schemes fail at the TCP connect stage.
    let refused = TcpListener::bind("127.0.0.1:0").unwrap();
    let refused_port = refused.local_addr().unwrap().port();
    drop(refused);
    for scheme in [ProxyScheme::Socks5, ProxyScheme::Http] {
        let cfg = config(scheme, refused_port);
        let result = proxy::test_proxy_at(&cfg, "https://api.github.com/zen", &NO_PROXY, Duration::from_secs(3));
        assert_eq!(result.status, ProxyTestStatus::Unreachable, "{scheme:?}: {result:?}");
    }

    // A listener that accepts TCP but never completes the SOCKS greeting or HTTP response must
    // time out instead of being misreported as unreachable or as bad credentials.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    let holder = thread::spawn(move || {
        let mut held = Vec::new();
        for _ in 0..2 {
            if let Ok((stream, _)) = silent.accept() {
                held.push(stream);
            }
        }
        thread::sleep(Duration::from_millis(900));
        drop(held);
    });
    for scheme in [ProxyScheme::Socks5, ProxyScheme::Http] {
        let cfg = config(scheme, silent_port);
        let started = std::time::Instant::now();
        let result = proxy::test_proxy_at(&cfg, "https://api.github.com/zen", &NO_PROXY, Duration::from_millis(450));
        assert_eq!(result.status, ProxyTestStatus::Timeout, "{scheme:?}: {result:?}");
        assert!(started.elapsed() < Duration::from_secs(2), "bounded by the caller's timeout budget");
    }
    holder.join().unwrap();
}

#[test]
fn invalid_config_is_rejected_before_any_request_and_disabled_means_direct() {
    let timeout = Duration::from_secs(8);
    let bad = ProxyConfig { enabled: true, host: "http://not-a-host".into(), ..ProxyConfig::default() };
    let key = netcheck::check_key_with_proxy(&provider("http://127.0.0.1:9"), "fake-model", &NO_PROXY, timeout, &bad);
    assert_eq!(key.status, KeyCheckStatus::InvalidInput);
    assert!(key.summary.contains("代理设置无效"));
    let models = netcheck::fetch_models_with_proxy(&provider("http://127.0.0.1:9"), &NO_PROXY, timeout, &bad);
    assert_eq!(models.status, ModelListStatus::InvalidInput);
    let update = update::check_latest_at_with_proxy("http://127.0.0.1:9/x", &bad, &NO_PROXY, timeout);
    assert_eq!(update.status, UpdateStatus::ProxyInvalid);

    // Disabled ignores even nonsensical proxy fields and talks directly to the loopback origin.
    let disabled = ProxyConfig { enabled: false, host: String::new(), port: 0, ..ProxyConfig::default() };
    let (upstream, _seen, server) = spawn_upstream(MESSAGE_JSON, 1);
    let key = netcheck::check_key_with_proxy(&provider(&upstream), "fake-model", &NO_PROXY, timeout, &disabled);
    assert_eq!(key.status, KeyCheckStatus::Usable, "{}", key.summary);
    server.join().unwrap();
}

#[test]
fn tools_release_metadata_check_uses_explicit_proxy_and_disabled_means_direct() {
    // Merged behavior: the Tools "latest" metadata request is ClaudeSwitch's own online action,
    // so an enabled proxy routes it (SOCKS5 and HTTP forward, with credentials) and a disabled
    // proxy connects directly. Only loopback sockets and fake credentials are used here.
    let timeout = Duration::from_secs(8);
    let latest = "2.1.354\n";

    let (http_port, seen, http) = spawn_http_proxy(Some((FAKE_USER, FAKE_PASS)), 1);
    let (upstream, origin_seen, server) = spawn_upstream(latest, 1);
    let cfg = ProxyConfig { username: FAKE_USER.into(), password: FAKE_PASS.into(), ..config(ProxyScheme::Http, http_port) };
    let endpoint = format!("{upstream}/claude-code-releases/latest");
    let result = tools::check_latest_for_at_with_proxy(&endpoint, &cfg, "2.1.353", &NO_PROXY, timeout);
    assert_eq!(result.state, ReleaseState::UpdateAvailable { latest: "2.1.354".into() }, "{result:?}");
    assert_eq!(result.http_status, Some(200));
    let proxy_request = seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(proxy_request.method, "GET");
    assert!(proxy_request.target.starts_with("http://127.0.0.1:"), "HTTP forward proxy receives an absolute-form target");
    assert!(proxy_request.header("proxy-authorization").is_some(), "proxy credentials authenticate only to the proxy");
    let origin_request = origin_seen.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(origin_request.target, "/claude-code-releases/latest");
    assert!(origin_request.header("proxy-authorization").is_none(), "the origin never sees proxy credentials");
    assert!(origin_request.header("authorization").is_none(), "no Claude/provider credentials are attached");
    server.join().unwrap();
    http.join().unwrap();

    let (socks_port, socks) = spawn_socks5(Some((FAKE_USER, FAKE_PASS)), 1);
    let (upstream, _seen, server) = spawn_upstream(latest, 1);
    let cfg = ProxyConfig { username: FAKE_USER.into(), password: FAKE_PASS.into(), ..config(ProxyScheme::Socks5, socks_port) };
    let endpoint = format!("{upstream}/claude-code-releases/latest");
    let result = tools::check_latest_for_at_with_proxy(&endpoint, &cfg, "2.1.353", &NO_PROXY, timeout);
    assert_eq!(result.state, ReleaseState::UpdateAvailable { latest: "2.1.354".into() }, "{result:?}");
    server.join().unwrap();
    socks.join().unwrap();

    // Invalid enabled configuration is rejected before any socket is opened.
    let bad = ProxyConfig { enabled: true, host: "http://not-a-host".into(), ..ProxyConfig::default() };
    let rejected = tools::check_latest_for_at_with_proxy(&endpoint, &bad, "2.1.353", &NO_PROXY, timeout);
    assert!(matches!(rejected.state, ReleaseState::Unknown { reason: ReleaseFailure::Network }), "{rejected:?}");
    assert_eq!(rejected.http_status, None);

    // Disabled ignores leftover fields and talks directly to the loopback test origin.
    let disabled = ProxyConfig { enabled: false, host: "127.0.0.1".into(), port: socks_port, username: FAKE_USER.into(), password: FAKE_PASS.into(), ..ProxyConfig::default() };
    let (upstream, _seen, server) = spawn_upstream(latest, 1);
    let endpoint = format!("{upstream}/claude-code-releases/latest");
    let result = tools::check_latest_for_at_with_proxy(&endpoint, &disabled, "2.1.353", &NO_PROXY, timeout);
    assert_eq!(result.state, ReleaseState::UpdateAvailable { latest: "2.1.354".into() }, "{result:?}");
    server.join().unwrap();
}
