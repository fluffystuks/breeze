#[cfg(target_os = "linux")]
use crate::paths::read_trimmed;
use base64::Engine;
use serde_yaml_ng::Value;
#[cfg(windows)]
use std::env;
#[cfg(not(windows))]
use std::process::Command;
use std::time::{Duration, Instant};

use super::accounts::Usage;

pub(super) enum Format {
    // Disk snapshots store the original body and format only.
    Clash(Option<Value>),
    Uri,
}

pub(super) struct Subscription {
    pub body: String,
    pub format: Format,
    pub usage: Usage,
    pub title: Option<String>,
}

impl Subscription {
    fn read(response: ureq::Response, require_nodes: bool) -> Result<Option<Self>, String> {
        let title = super::title::read(&response);
        let usage = Usage::parse(response.header("Subscription-Userinfo"));
        let body = response.into_string().map_err(|e| format!("Ошибка чтения ответа: {e}"))?;
        let format = if let Some(doc) = parse_clash(&body, require_nodes) {
            Format::Clash(Some(doc))
        } else if is_uri_subscription(&body) {
            Format::Uri
        } else {
            return Ok(None);
        };
        Ok(Some(Self { body, format, usage, title }))
    }
}

const URI_PREFIXES: &[&str] = &[
    "vless://",
    "vmess://",
    "trojan://",
    "ss://",
    "ssr://",
    "hy2://",
    "hysteria2://",
    "tuic://",
];

const FALLBACK_UAS: &[&str] = &[
    "clash-verge/v2.0.0",
    "mihomo/1.19.35",
    "Happ/2.0",
    "v2rayN/6.60",
    "HiddifyNext/2.0.5",
];

fn parse_clash(text: &str, require_nodes: bool) -> Option<Value> {
    if !text.contains("proxies") && !text.contains("proxy-providers") {
        return None;
    }
    // An empty fallback must not displace a usable URI subscription.
    serde_yaml_ng::from_str::<Value>(text).ok().filter(|root| {
        root["proxies"].as_sequence().is_some_and(|v| !require_nodes || !v.is_empty())
            || root["proxy-providers"].as_mapping().is_some_and(|v| !require_nodes || !v.is_empty())
    })
}

fn is_uri_subscription(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed
        .lines()
        .any(|l| URI_PREFIXES.iter().any(|p| l.trim_start().starts_with(p)))
    {
        return true;
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    for engine in [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        if let Ok(bytes) = engine.decode(&compact) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                if decoded
                    .lines()
                    .any(|l| URI_PREFIXES.iter().any(|p| l.trim_start().starts_with(p)))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn detect_device_headers() -> (String, &'static str, String, &'static str) {
    #[cfg(target_os = "macos")]
    {
        let hwid = Command::new("ioreg")
            .args(["-rd1", "-c", "IOPlatformExpertDevice"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| {
                s.lines()
                    .find(|l| l.contains("IOPlatformUUID"))
                    .and_then(|l| l.split('"').nth(3))
                    .map(|v| v.to_string())
            })
            .unwrap_or_default();
        let ver = Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "15.0".to_string());
        (hwid, "macOS", ver, "MacBook")
    }

    #[cfg(target_os = "linux")]
    {
        let hwid = read_trimmed(std::path::Path::new("/etc/machine-id"))
            .or_else(|| read_trimmed(std::path::Path::new("/var/lib/dbus/machine-id")))
            .unwrap_or_default();
        let ver = Command::new("uname")
            .arg("-r")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        (hwid, "Linux", ver, "Linux")
    }

    #[cfg(target_os = "windows")]
    {
        let hwid = env::var("COMPUTERNAME").unwrap_or_default();
        (hwid, "Windows", "10.0".to_string(), "PC")
    }
}

pub(super) fn fetch_subscription(url: &str, timeout_secs: u64, local_fixture: bool) -> Result<Subscription, String> {
    let start = Instant::now();
    let remaining = || Duration::from_secs(timeout_secs).checked_sub(start.elapsed())
        .filter(|t| !t.is_zero()).ok_or("Истекло время загрузки подписки");
    let mut builder = ureq::AgentBuilder::new().https_only(!local_fixture);
    if local_fixture {
        builder = builder.redirects(0).try_proxy_from_env(false);
    }
    let agent = builder
        .timeout_connect(Duration::from_secs(timeout_secs.min(5)))
        .timeout_read(Duration::from_secs(timeout_secs))
        .timeout_write(Duration::from_secs(timeout_secs))
        .build();

    if local_fixture {
        let response = agent.get(url).timeout(remaining()?).call()
            .map_err(|e| format!("Локальная подписка: {e}"))?;
        if response.status() == 200 {
            if let Some(data) = Subscription::read(response, false)?.filter(|s| matches!(s.format, Format::Clash(_))) {
                return Ok(data);
            }
        }
        return Err("Локальная подписка должна вернуть Clash YAML с HTTP 200".into());
    }

    let device = detect_device_headers();
    if device.0.trim().is_empty() {
        return Err("Не удалось определить HWID устройства для обновления подписки".into());
    }
    fetch_remote(&agent, url, remaining, device)
}

fn dropped_handshake(t: &ureq::Transport) -> bool {
    t.message() == Some("tls connection init failed")
        && std::error::Error::source(t)
            .and_then(|e| e.downcast_ref::<std::io::Error>())
            .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
}

fn retryable_fetch(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Status(502 | 504, _) => true,
        ureq::Error::Transport(t) => {
            dropped_handshake(t)
                || matches!(t.kind(), ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed)
                || (t.kind() == ureq::ErrorKind::Io
                    && std::error::Error::source(t)
                        .and_then(|e| e.downcast_ref::<std::io::Error>())
                        .is_some_and(|e| {
                            matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionAborted
                                    | std::io::ErrorKind::UnexpectedEof
                            )
                        }))
        }
        _ => false,
    }
}

// Transport's Display includes the complete subscription URL, including its token.
pub(crate) fn transport_reason(t: &ureq::Transport) -> &'static str {
    if dropped_handshake(t) {
        "Соединение оборвалось при согласовании TLS"
    } else if t.message() == Some("tls connection init failed") {
        "Ошибка согласования TLS"
    } else if t.kind() == ureq::ErrorKind::Dns {
        "Ошибка DNS"
    } else if std::error::Error::source(t)
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
    {
        "Истекло время подключения"
    } else {
        "Ошибка сетевого подключения"
    }
}

fn fetch_remote(
    agent: &ureq::Agent,
    url: &str,
    remaining: impl Fn() -> Result<Duration, &'static str>,
    (hwid, dev_os, ver_os, model): (String, &str, String, &str),
) -> Result<Subscription, String> {
    let request = |ua: &str| {
        agent.get(url)
            .set("User-Agent", ua)
            .set("x-hwid", &hwid)
            .set("x-device-os", dev_os)
            .set("x-ver-os", &ver_os)
            .set("x-device-model", model)
    };
    let ua = format!(
        "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/{}",
        dev_os.to_ascii_lowercase()
    );
    let mut first = request(&ua).timeout(remaining()?).call();
    // Retry a transient failure once within the existing download deadline.
    if first.as_ref().is_err_and(retryable_fetch) {
        if let Ok(timeout) = remaining() {
            first = request(&ua).timeout(timeout).call();
        }
    }

    // Keep the first URI response together with its own account metadata.
    let mut candidate = None;
    match first {
        Ok(resp) => {
            candidate = Subscription::read(resp, false)?;
            if let Some(data @ Subscription { format: Format::Clash(_), .. }) = candidate {
                return Ok(data);
            }
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("Не удалось подключиться к серверу подписки: {}", transport_reason(&t)));
        }
        Err(_) => {}
    }

    for ua in FALLBACK_UAS {
        let timeout = match remaining() {
            // Reserve time for validation when we already have a usable body.
            Ok(timeout) if candidate.is_some() && timeout < Duration::from_secs(1) => break,
            Ok(timeout) if candidate.is_some() => timeout / 2,
            Ok(timeout) => timeout,
            Err(error) => return candidate.ok_or(error.into()),
        };
        match request(ua).timeout(timeout).call() {
            Ok(resp) => {
                if let Ok(Some(data)) = Subscription::read(resp, candidate.is_some()) {
                    return Ok(data);
                }
            }
            Err(ureq::Error::Transport(t)) if candidate.is_none() => {
                return Err(format!("Не удалось подключиться к серверу подписки: {}", transport_reason(&t)));
            }
            Err(ureq::Error::Transport(_)) => break,
            Err(_) => {}
        }
    }

    candidate.ok_or_else(|| "Ошибка: сервер не вернул ни Clash YAML, ни V2Ray/base64 подписку.".to_string())
}

#[test]
fn fallback_preserves_windows_device_headers() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for body in ["unsupported", "proxies: []"] {
            let (mut socket, _) = listener.accept().unwrap();
            let headers = BufReader::new(&socket)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .map(|line| line.to_ascii_lowercase())
                .collect::<Vec<_>>();
            for expected in ["x-hwid: test-pc", "x-device-os: windows", "x-ver-os: 10.0", "x-device-model: pc"] {
                assert!(headers.iter().any(|line| line == expected));
            }
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nProfile-Title: base64:SG9tZQ==\r\nSubscription-Userinfo: upload=1; download=2; total=8\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
    let device = ("TEST-PC".into(), "Windows", "10.0".into(), "PC");
    let result = fetch_remote(&agent, &url, || Ok(Duration::from_secs(3)), device).unwrap();
    server.join().unwrap();
    assert_eq!(result.body, "proxies: []");
    assert!(matches!(result.format, Format::Clash(Some(_))));
    assert_eq!(result.title.as_deref(), Some("Home"));
    assert_eq!(result.usage, super::accounts::Usage::parse(Some("total=5; download=0; upload=0")));
}

#[test]
fn temporary_gateway_failure_retries_the_same_subscription_request() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut user_agents = Vec::new();
        for (status, body) in [("502 Bad Gateway", ""), ("200 OK", "proxies: []")] {
            let (mut socket, _) = listener.accept().unwrap();
            let agent = BufReader::new(&socket)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("user-agent: ")
                        .map(str::to_owned)
                })
                .unwrap();
            user_agents.push(agent);
            write!(
                socket,
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ).unwrap();
        }
        assert_eq!(user_agents[0], user_agents[1]);
    });
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
    let result = fetch_remote(
        &agent,
        &url,
        || Ok(Duration::from_secs(2)),
        ("test".into(), "macOS", "15".into(), "MacBook"),
    ).unwrap();
    server.join().unwrap();
    assert!(matches!(result.format, Format::Clash(Some(_))));
}

#[test]
fn dropped_tls_handshake_retries_once_without_disclosing_url() {
    use std::io::Read;
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/private-token", listener.local_addr().unwrap());
    let (sent, received) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut hello = [0; 8192];
            assert!(socket.read(&mut hello).unwrap() > 0);
            sent.send(()).unwrap();
        }
    });
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
    let error = fetch_remote(
        &agent,
        &url,
        || Ok(Duration::from_secs(2)),
        ("test".into(), "macOS", "test".into(), "test"),
    )
    .err()
    .unwrap();
    assert!(error.contains("оборвалось"), "{error}");
    assert!(!error.contains("private-token"));
    assert_eq!(received.try_iter().count(), 2);
    server.join().unwrap();
}

#[test]
fn fallback_keeps_uri_and_metadata_on_unsupported_response_or_deadline() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    for attempts in [1, 1 + FALLBACK_UAS.len()] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for i in 0..attempts {
                let (mut socket, _) = listener.accept().unwrap();
                for line in BufReader::new(&socket).lines() {
                    if line.unwrap().is_empty() { break; }
                }
                let (body, title) = if i == 0 {
                    ("vless://test@example.invalid:443", "First")
                } else if i == 1 {
                    ("proxies: []", "Empty")
                } else {
                    (r#"{"outbounds":[]}"#, "Other")
                };
                write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nProfile-Title: {title}\r\nSubscription-Userinfo: total=10; download={i}; upload=0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
        let calls = std::cell::Cell::new(0);
        let result = fetch_remote(&agent, &url, || {
            calls.set(calls.get() + 1);
            (calls.get() <= attempts).then_some(Duration::from_secs(2)).ok_or_else(|| "deadline".into())
        }, ("test".into(), "Windows", "10".into(), "PC")).unwrap();
        server.join().unwrap();
        assert_eq!(result.body, "vless://test@example.invalid:443");
        assert!(matches!(result.format, Format::Uri));
        assert_eq!(result.usage, super::accounts::Usage::parse(Some("total=10; download=0; upload=0")));
        assert_eq!(result.title.as_deref(), Some("First"));
    }
}

#[test]
fn fresh_and_cached_clash_profiles_match_after_merge_and_filtering() {
    use super::profile::{build_profile, clash_document};
    let raw = "base: &base {type: http, server: 127.0.0.1, port: 1}
proxies:
  - {<<: *base, name: test}
listeners: [{name: unwanted}]
rules: ['MATCH,test']
";
    for body in [raw.to_string(), format!("---\r\n{}...\r\n", raw.replace('\n', "\r\n"))] {
        let response = ureq::Response::new(200, "OK", &body).unwrap();
        let fresh = Subscription::read(response, true).unwrap().unwrap();
        let Format::Clash(Some(parsed)) = fresh.format else { panic!("expected Clash") };
        let nodes = parsed["proxies"].as_sequence().unwrap().as_ptr();
        let doc = clash_document(&fresh.body, Some(parsed)).unwrap();
        if body == raw {
            assert_eq!(doc["proxies"].as_sequence().unwrap().as_ptr(), nodes);
        }
        let build = |value| build_profile(Some(value), "rule", "test", "provider", None).unwrap();
        let yaml = build(doc);
        assert_eq!(yaml, build(clash_document(&body, None).unwrap()));
        let result: Value = serde_yaml_ng::from_str(&yaml).unwrap();
        assert_eq!(result["proxies"][0]["server"], "127.0.0.1");
        assert!(result.get("base").is_none() && result.get("listeners").is_none());
    }
}

#[test]
fn clash_detection_does_not_bypass_document_checks() {
    use super::profile::clash_document;
    let raw = "--- {proxies: []}\n";
    let parsed = parse_clash(raw, false).unwrap();
    assert!(clash_document(raw, Some(parsed)).is_err());
    assert!(parse_clash("proxies: []\n---\nproxies: []", false).is_none());
    assert!(parse_clash("proxies: []\nproxies: []", false).is_none());
}

#[test]
fn clash_detection_checks_root_keys() {
    let is_clash_yaml = |s: &str, required| parse_clash(s, required).is_some();
    assert!(!is_clash_yaml("proxies: []", true));
    assert!(is_clash_yaml("proxies: [{name: A}]", true));
    assert!(is_clash_yaml("'proxies': []", false));
    assert!(is_clash_yaml(r#"{"proxy-providers":{"sub":{"type":"file"}}}"#, false));
    assert!(!is_clash_yaml(r#"{"outbounds":[{"settings":{"proxies":[]}}]}"#, false));
    assert!(!is_clash_yaml("proxies: invalid", false));
}
