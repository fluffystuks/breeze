use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::time::Duration;

use serde_json::{json, Value};

use crate::paths::{read_trimmed, write_utf8_file, Paths};

pub const API_BASE: &str = "http://127.0.0.1:9090";

pub fn get_secret(paths: &Paths) -> String {
    if let Some(s) = read_trimmed(&paths.api_secret()) {
        return s;
    }
    if let Ok(cfg) = fs::read_to_string(paths.config_yaml()) {
        for line in cfg.lines() {
            if let Some(rest) = line.strip_prefix("secret:") {
                let val = rest.trim().trim_matches('"').trim_matches('\'');
                if !val.is_empty() {
                    return val.to_string();
                }
            }
        }
    }
    String::new()
}

pub fn ensure_secret(paths: &Paths) -> io::Result<String> {
    let existing = get_secret(paths);
    if !existing.is_empty() {
        if !paths.api_secret().exists() {
            write_utf8_file(&paths.api_secret(), &format!("{existing}\n"))?;
        }
        return Ok(existing);
    }
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        hex.push_str(&format!("{b:02x}"));
    }
    write_utf8_file(&paths.api_secret(), &format!("{hex}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(paths.api_secret(), fs::Permissions::from_mode(0o600));
    }
    Ok(hex)
}

fn build_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(timeout_secs.min(5)))
        .timeout_read(Duration::from_secs(timeout_secs))
        .timeout_write(Duration::from_secs(timeout_secs))
        .build()
}

fn local_request(agent: &ureq::Agent, paths: &Paths, method: &str, path: &str) -> ureq::Request {
    let mut req = agent.request(method, &format!("{API_BASE}{path}"));
    let sec = get_secret(paths);
    if !sec.is_empty() {
        req = req.set("Authorization", &format!("Bearer {sec}"));
    }
    req
}

#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
pub fn tray_get<T: serde::de::DeserializeOwned>(paths: &Paths, path: &str) -> Option<T> {
    serde_json::from_reader(tray_reader(paths, path)?).ok()
}

#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
pub(crate) fn tray_reader(paths: &Paths, path: &str) -> Option<impl io::Read> {
    // Reuse connections, but always read the current controller secret.
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| build_agent(2));
    let response = local_request(agent, paths, "GET", path).call().ok()?;
    Some(io::BufReader::new(response.into_reader()))
}

pub fn api_request(
    paths: &Paths,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout_secs: u64,
) -> Result<Option<Value>, String> {
    let req = local_request(&build_agent(timeout_secs), paths, method, path);
    let resp = match body {
        Some(v) => req
            .set("Content-Type", "application/json; charset=utf-8")
            .send_json(v.clone()),
        None => req.call(),
    }
    .map_err(|e| format!("API error ({method} {path}): {e}"))?;

    let text = resp
        .into_string()
        .map_err(|e| format!("API read error: {e}"))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("API JSON parse error: {e}"))?;
    Ok(Some(val))
}

pub fn api_get(paths: &Paths, path: &str, timeout_secs: u64) -> Result<Value, String> {
    api_request(paths, "GET", path, None, timeout_secs)?
        .ok_or_else(|| "Пустой ответ API".to_string())
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn group_alias(action: &str) -> Option<&'static str> {
    Some(match action {
        "yt" | "youtube" => "📺 YouTube",
        "ds" | "discord" => "Discord",
        "tg" | "telegram" => "Telegram",
        "ai" => "AI",
        "games" | "game" => "🎮 Игры",
        "ru" => "Российские сайты",
        "torrent" => "🧲 Торрент",
        _ => return None,
    })
}

pub fn resolve_group_name(proxies: &serde_json::Map<String, Value>, requested: &str) -> String {
    if !requested.is_empty() {
        let alias = group_alias(&requested.to_lowercase()).unwrap_or(requested);
        if proxies.contains_key(alias) {
            return alias.to_string();
        }
    }

    default_group(
        |name| proxies.contains_key(name),
        proxies.iter().filter_map(|(name, val)| {
            let selector = val.get("type").and_then(Value::as_str) == Some("Selector");
            (selector && val.get("all").is_some_and(Value::is_array)).then_some(name.as_str())
        }),
    )
}

pub(crate) fn default_group<'a>(
    contains: impl Fn(&str) -> bool,
    mut selectors: impl Iterator<Item = &'a str>,
) -> String {
    for name in ["Зарубежные сайты", "PROXY"] {
        if contains(name) {
            return name.into();
        }
    }
    selectors.find(|name| *name != "GLOBAL").unwrap_or("GLOBAL").into()
}

pub fn resolve_active_chain(
    proxies: &serde_json::Map<String, Value>,
    start_group: &str,
) -> Vec<String> {
    active_chain(start_group, |name| proxies.get(name)?.get("now")?.as_str())
}

pub(crate) fn active_chain<'a>(
    start_group: &str,
    selection: impl Fn(&str) -> Option<&'a str>,
) -> Vec<String> {
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut cur = start_group;
    while visited.insert(cur) {
        let Some(now) = selection(cur) else { break };
        if now.is_empty() {
            break;
        }
        chain.push(now.to_string());
        cur = now;
    }
    chain
}

pub fn last_delay(proxies: &serde_json::Map<String, Value>, node: &str) -> Option<u64> {
    let hist = proxies.get(node)?.get("history")?.as_array()?;
    let d = hist.last()?.get("delay")?.as_u64()?;
    if d > 0 { Some(d) } else { None }
}

pub fn measure_delay(paths: &Paths, node: &str) -> Result<u64, String> {
    let encoded = percent_encode(node);
    let path = format!("/proxies/{encoded}/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000");
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| build_agent(5));
    let response = local_request(agent, paths, "GET", &path).call().map_err(|e| e.to_string())?;
    let result: Value = response.into_json().map_err(|e| e.to_string())?;
    result["delay"].as_u64().filter(|d| *d > 0)
        .ok_or_else(|| "ядро не вернуло задержку".into())
}

// Keep the original 400 ms checkpoints and probe twice earlier on fast starts.
fn startup_probe_delays() -> impl Iterator<Item = u64> {
    [50, 100, 250].into_iter().chain([400; 9])
}

#[test]
fn startup_probes_preserve_cold_start_window() {
    let mut elapsed = 0;
    let times: Vec<_> = startup_probe_delays().map(|delay| {
        elapsed += delay;
        elapsed
    }).collect();
    assert_eq!(&times[..2], &[50, 150]);
    assert_eq!(&times[2..], &[400, 800, 1200, 1600, 2000, 2400, 2800, 3200, 3600, 4000]);
}

pub fn wait_for_api(paths: &Paths) -> bool {
    probe_api(paths, startup_probe_delays())
}

#[derive(serde::Deserialize)]
pub(crate) struct RuntimeConfig {
    pub mode: Option<String>,
    tun: Option<TunConfig>,
    #[serde(rename = "tun-enable")]
    tun_enable: Option<bool>,
}

#[derive(serde::Deserialize)]
struct TunConfig {
    enable: Option<bool>,
}

impl RuntimeConfig {
    pub fn tun_state(&self) -> Option<bool> {
        let nested = self.tun.as_ref().and_then(|tun| tun.enable);
        match (nested, self.tun_enable) {
            (Some(a), Some(b)) if a != b => None,
            _ => nested.or(self.tun_enable),
        }
    }
}

pub(crate) fn tun_state(cfg: &Value) -> Option<bool> {
    use serde::Deserialize;
    RuntimeConfig::deserialize(cfg).ok()?.tun_state()
}

pub(crate) fn check_tun(paths: &Paths) -> Result<(), String> {
    let cfg = api_get(paths, "/configs", 1)
        .map_err(|_| "API ядра не ответил при проверке TUN")?;
    match tun_state(&cfg) {
        Some(true) => Ok(()),
        Some(false) => Err("Ядро запущено, но TUN выключен".into()),
        None => Err("API ядра не подтвердил состояние TUN".into()),
    }
}

// The controller may answer before the TUN listener has finished starting.
pub(crate) fn wait_for_tun(paths: &Paths) -> Result<(), String> {
    probe_tun(startup_probe_delays(), || check_tun(paths))
}

fn probe_tun(
    delays: impl IntoIterator<Item = u64>,
    mut check: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let mut last = Err("Не подтверждён запуск TUN".into());
    for delay in delays {
        std::thread::sleep(Duration::from_millis(delay));
        last = check();
        if last.is_ok() {
            break;
        }
    }
    last
}

#[test]
fn tun_readiness_requires_a_positive_runtime_signal() {
    for cfg in [json!({"version":"1"}), json!({}), json!({"tun":{"enable":"true"}}),
        json!({"tun":{"enable":false},"tun-enable":true})] {
        assert_eq!(tun_state(&cfg), None);
    }
    assert_eq!(tun_state(&json!({"tun":{"enable":false}})), Some(false));
    assert_eq!(tun_state(&json!({"tun":{"enable":true}})), Some(true));
    assert_eq!(tun_state(&json!({"tun-enable":true})), Some(true));
    let mut responses = [Err("offline".into()), Err("disabled".into()), Ok(())].into_iter();
    assert!(probe_tun([0; 4], || responses.next().unwrap()).is_ok());
    assert_eq!(probe_tun([0; 3], || Err("disabled".into())), Err("disabled".into()));
}

fn probe_api(paths: &Paths, delays_ms: impl IntoIterator<Item = u64>) -> bool {
    for delay in delays_ms {
        std::thread::sleep(Duration::from_millis(delay));
        if api_get(paths, "/version", 1).is_ok_and(|v| v["version"].is_string()) {
            return true;
        }
    }
    false
}

pub fn reload_mihomo(paths: &Paths) -> bool {
    let body = json!({ "path": paths.config_yaml().to_string_lossy() });
    if api_request(paths, "PUT", "/configs?force=true", Some(&body), 5).is_ok() {
        if let Err(error) = wait_for_tun(paths) {
            eprintln!("После обновления mihomo: {error}");
            return false;
        }
        println!("mihomo обновлён без разрыва соединений");
        true
    } else {
        eprintln!("Внимание: mihomo запущен, но API ({API_BASE}) не ответил. Выполните: vpn restart");
        false
    }
}

struct GroupView<'a> {
    proxies: &'a serde_json::Map<String, Value>,
    group: String,
    now: &'a str,
    nodes: Vec<&'a str>,
}

fn group_view<'a>(root: &'a Value, requested: &str) -> Result<GroupView<'a>, String> {
    let proxies = root["proxies"].as_object().ok_or("Некорректный ответ API /proxies")?;
    let group = resolve_group_name(proxies, requested);
    let info = proxies.get(&group).ok_or_else(|| format!("Группа «{group}» не найдена"))?;
    let now = info["now"].as_str().unwrap_or("");
    let nodes = info["all"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Ok(GroupView { proxies, group, now, nodes })
}

pub fn cmd_ping(paths: &Paths, group_arg: &str) -> i32 {
    let root = match api_get(paths, "/proxies", 4) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("Ошибка пинга / API недоступен ({API_BASE})");
            return 1;
        }
    };
    let GroupView { group, now, nodes, .. } = match group_view(&root, group_arg) {
        Ok(view) => view,
        Err(e) => { eprintln!("{e}"); return 1; }
    };

    println!("Пингую группу «{group}» ({} серверов)...", nodes.len());
    let enc = percent_encode(&group);
    let url = "https://www.gstatic.com/generate_204";
    #[cfg(target_os = "macos")]
    let url = if crate::system::core_switch::smoke_profile(paths) {
        "http://127.0.0.1:1/generate_204"
    } else {
        url
    };
    let delay_path = format!(
        "/group/{enc}/delay?url={}&timeout=3000",
        percent_encode(url)
    );
    let delays = api_get(paths, &delay_path, 10).unwrap_or_default();
    let mut rows: Vec<_> = nodes
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let d = delays[n].as_u64().unwrap_or(0);
            let sort = if d > 0 { d } else { 99999 };
            (sort, i + 1, n, d)
        })
        .collect();
    rows.sort_by_key(|r| (r.0, r.1));

    for (_, idx, name, delay) in rows {
        let mark = if name == now { "*" } else { " " };
        let d_str = if delay > 0 {
            format!("{delay:4} ms")
        } else {
            "timeout".to_string()
        };
        println!("{mark} {idx:2}. {d_str}  {name}");
    }
    0
}

pub fn switch_node(paths: &Paths, group: &str, name: &str) -> Result<(), String> {
    let path = format!("/proxies/{}", percent_encode(group));
    api_request(paths, "PUT", &path, Some(&json!({ "name": name })), 4)?;
    let _ = api_request(paths, "DELETE", "/connections", None, 2);
    Ok(())
}

pub fn cmd_use(paths: &Paths, pick_arg: &str, group_arg: &str) -> i32 {
    let root = match api_get(paths, "/proxies", 4) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("API недоступен ({API_BASE})");
            return 1;
        }
    };
    let GroupView { group, now, nodes, proxies } = match group_view(&root, group_arg) {
        Ok(view) => view,
        Err(e) => { eprintln!("{e}"); return 1; }
    };

    let pick = if pick_arg.is_empty() {
        println!("Группа: {group}");
        for (i, &n) in nodes.iter().enumerate() {
            let mark = if n == now { "*" } else { " " };
            let d_str = match last_delay(proxies, n) {
                Some(d) => format!("{d:4} ms"),
                None => "      —".to_string(),
            };
            println!("{mark} {:2}. {d_str}  {n}", i + 1);
        }
        print!("Выберите номер или имя (Enter — отмена): ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() {
            return 0;
        }
        let trimmed = line.trim().to_string();
        if trimmed.is_empty() {
            return 0;
        }
        trimmed
    } else {
        pick_arg.to_string()
    };

    let chosen = if let Ok(idx) = pick.parse::<usize>() {
        if idx >= 1 && idx <= nodes.len() {
            Some(nodes[idx - 1])
        } else {
            None
        }
    } else {
        let lower = pick.to_lowercase();
        nodes
            .iter()
            .find(|n| **n == pick)
            .or_else(|| nodes.iter().find(|n| n.to_lowercase().contains(&lower)))
            .cloned()
    };

    let Some(chosen) = chosen else {
        eprintln!("Сервер не найден: {pick}");
        return 1;
    };

    if let Err(e) = switch_node(paths, &group, chosen) {
        eprintln!("Не удалось переключить сервер: {e}");
        return 1;
    }
    println!("Переключено ({group}): {chosen}");
    0
}

fn trace_port(meta: Option<&Value>) -> String {
    match meta.and_then(|m| m.get("destinationPort")) {
        Some(Value::String(port)) => port.clone(),
        Some(Value::Number(port)) => port.to_string(),
        _ => String::new(),
    }
}

#[test]
fn trace_port_handles_both_cores() {
    for port in [json!("19300"), json!(19300)] {
        assert_eq!(trace_port(Some(&json!({"destinationPort": port}))), "19300");
    }
    assert_eq!(trace_port(Some(&json!({"destinationPort": null}))), "");
    assert_eq!(trace_port(None), "");
}

pub fn cmd_trace(paths: &Paths, limit: usize) -> i32 {
    let root = match api_get(paths, "/connections", 4) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("API недоступен ({API_BASE})");
            return 1;
        }
    };
    let Some(conns) = root.get("connections").and_then(|v| v.as_array()) else {
        println!("Активных соединений нет.");
        return 0;
    };
    if conns.is_empty() {
        println!("Активных соединений нет.");
        return 0;
    }
    let start = conns.len().saturating_sub(limit);
    for c in &conns[start..] {
        let meta = c.get("metadata");
        let host = meta
            .and_then(|m| m.get("host").and_then(|v| v.as_str()))
            .filter(|s| !s.is_empty())
            .or_else(|| meta.and_then(|m| m.get("destinationIP").and_then(|v| v.as_str())))
            .unwrap_or("?");
        let port = trace_port(meta);
        let rule = c.get("rule").and_then(|v| v.as_str()).unwrap_or("");
        let payload = c.get("rulePayload").and_then(|v| v.as_str()).unwrap_or("");
        let chains: Vec<&str> = c
            .get("chains")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().rev().filter_map(|x| x.as_str()).collect())
            .unwrap_or_default();
        let rule_str = if payload.is_empty() {
            rule.to_string()
        } else {
            format!("{rule}({payload})")
        };
        println!("{host}:{port}  [{rule_str}]  ->  {}", chains.join(" -> "));
    }
    0
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn log_sample(paths: &Paths) -> Option<String> {
    use std::io::{BufRead, Read};
    let response = local_request(&build_agent(4), paths, "GET", "/logs?level=info")
        .timeout(Duration::from_secs(4)).call().ok()?;
    let stream = io::BufReader::new(response.into_reader().take(128 * 1024));
    let mut lines = Vec::new();
    for line in stream.lines().take(200).map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(message) = value["payload"].as_str() {
            let level = value["type"].as_str().unwrap_or("info");
            lines.push(format!("[{level}] {message}"));
        }
    }
    Some(lines.join("\n"))
}
