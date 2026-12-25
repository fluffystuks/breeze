//! One short-lived loopback session per browser tab. The core token stays in Rust.
use crate::{api, config, paths::Paths, presets};
use serde_json::{json, Value};
use std::io::{self, Read};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server};

const PAGE: &str = include_str!("panel/index.html");
const JS: &str = include_str!("panel/app.js");
const CSS: &str = include_str!("panel/style.css");

pub(super) fn start(paths: &Paths) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    #[cfg(windows)]
    let mut command = crate::windows::hidden(exe);
    #[cfg(not(windows))]
    let mut command = std::process::Command::new(exe);
    let mut child = command
        .env("BREEZE_PANEL_CHILD", "1")
        .env("MIHOMO_DIR", &paths.cfg_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn serve(paths: &Paths) -> i32 {
    // Don't propagate the internal entry point to children started during reload.
    std::env::remove_var("BREEZE_PANEL_CHILD");
    let Ok(server) = Server::http("127.0.0.1:0") else {
        return 1;
    };
    let host = server.server_addr().to_string();
    let mut bytes = [0; 32];
    if getrandom::getrandom(&mut bytes).is_err() {
        return 1;
    }
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if super::launch_ui(&format!("http://{host}/#{token}")) != 0 {
        return 1;
    }
    let idle = Duration::from_secs(180);
    let mut last = Instant::now();
    while last.elapsed() < idle {
        let Ok(Some(mut req)) = server.recv_timeout(idle.saturating_sub(last.elapsed())) else {
            break;
        };
        let (status, mime, body) = match (req.method(), req.url()) {
            (&Method::Get, "/") => (200, "text/html", PAGE.to_owned()),
            (&Method::Get, "/app.js") => (200, "text/javascript", JS.to_owned()),
            (&Method::Get, "/style.css") => (200, "text/css", CSS.to_owned()),
            (&Method::Post, "/panel") if authorized(req.headers(), &host, &token) => {
                let mut body = Vec::new();
                let result = if req
                    .as_reader()
                    .take(1_048_577)
                    .read_to_end(&mut body)
                    .is_ok()
                    && body.len() <= 1_048_576
                {
                    serde_json::from_slice(&body)
                        .map_err(|_| "Неверный запрос".to_owned())
                        .and_then(|input| action(paths, &input))
                } else {
                    Err("Слишком большой запрос".into())
                };
                last = Instant::now();
                match result {
                    Ok(v) => (200, "application/json", v.to_string()),
                    Err(e) => (400, "application/json", json!({"error":e}).to_string()),
                }
            }
            _ => (403, "text/plain", String::new()),
        };
        let mut response = Response::from_string(body).with_status_code(status);
        for (k,v) in [
            ("Content-Type",format!("{mime}; charset=utf-8")),
            ("Cache-Control","no-store".into()),
            ("Referrer-Policy","no-referrer".into()),
            ("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".into()),
        ] {
            response=response.with_header(Header::from_bytes(k,v).unwrap());
        }
        let _ = req.respond(response);
    }
    0
}

fn authorized(headers: &[Header], host: &str, token: &str) -> bool {
    let matches = |key: &'static str, value: &str| {
        headers
            .iter()
            .any(|h| h.field.equiv(key) && h.value.as_str() == value)
    };
    matches("Host", host)
        && matches("Origin", &format!("http://{host}"))
        && matches("X-Breeze-Session", token)
}

fn catalogue(paths: &Paths) -> Result<Value, String> {
    let mut root = api::api_get(paths, "/proxies", 5)
        .map_err(|_| "Нет связи с ядром. Проверьте, включён ли VPN.")?;
    let proxies = root["proxies"].as_object_mut().ok_or("Нет списка групп")?;
    if proxies
        .values()
        .filter_map(|v| v["all"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .any(|n| !proxies.contains_key(n))
    {
        if let Ok(data) = api::api_get(paths, "/providers/proxies", 5) {
            for provider in data["providers"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
            {
                for node in provider["proxies"].as_array().into_iter().flatten() {
                    if let Some(name) = node["name"].as_str() {
                        proxies.entry(name).or_insert_with(|| node.clone());
                    }
                }
            }
        }
    }
    let mut nodes = Vec::with_capacity(proxies.len());
    for (name, node) in proxies.iter() {
        nodes.push(json!({
            "name":name, "type":node["type"], "all":node["all"],
            "now":node["now"], "ping":api::last_delay(proxies,name)
        }));
    }
    let mode = api::api_get(paths, "/configs", 4)
        .ok()
        .and_then(|v| v["mode"].as_str().map(str::to_lowercase))
        .unwrap_or_else(|| presets::get_mode(paths));
    Ok(json!({
        "nodes":nodes,"group":api::resolve_group_name(proxies,""),"mode":mode,
        "preset":presets::get_preset(paths),"rules":config::read_rules(paths)?.unwrap_or_default()
    }))
}

fn action(paths: &Paths, input: &Value) -> Result<Value, String> {
    let field = |key: &str| {
        input[key]
            .as_str()
            .ok_or_else(|| "Не хватает данных".to_owned())
    };
    let op = field("op")?;
    let result = match op {
        "keep" => Ok(Value::Null),
        "state" => catalogue(paths),
        "legacy" => {
            super::launch_ui(&super::web_ui_url(&api::get_secret(paths)));
            Ok(Value::Null)
        }
        "mode" => {
            let mode = field("mode")?;
            if !matches!(mode, "rule" | "global" | "direct") {
                return Err("Неизвестный режим".into());
            }
            presets::set_mode(paths, mode).map_err(|_| "Не удалось изменить режим")?;
            Ok(Value::Null)
        }
        "rules" => {
            let before = field("before")?;
            let after = field("after")?;
            validate_rules(paths, before, after)?;
            config::apply_rules(paths, before, after).map_err(|_| {
                "Не удалось применить правила. Обновите список и проверьте профиль и подписку."
            })?;
            Ok(Value::Null)
        }
        "select" | "ping" | "batch" => {
            let group = field("group")?;
            if matches!(group, "" | "." | "..") {
                return Err("Недопустимая группа".into());
            }
            let enc = api::percent_encode(group);
            if op == "batch" {
                let url = api::percent_encode("https://www.gstatic.com/generate_204");
                let path = format!("/group/{enc}/delay?url={url}&timeout=3000");
                return api::api_get(paths, &path, 15)
                    .map_err(|_| "Не удалось проверить группу".into());
            }
            let name = field("name")?;
            if op == "ping" {
                if matches!(name, "" | "." | "..") {
                    return Err("Недопустимое имя".into());
                }
                return Ok(json!(api::measure_delay(paths, name).ok()));
            }
            api::api_request(
                paths,
                "PUT",
                &format!("/proxies/{enc}"),
                Some(&json!({"name":name})),
                5,
            )
            .map_err(|_| "Ядро не приняло выбор. Обновите список маршрутов.")?;
            Ok(Value::Null)
        }
        _ => Err("Неизвестное действие".into()),
    };
    #[cfg(any(windows, target_os = "macos"))]
    if result.is_ok() && matches!(op, "mode" | "select" | "rules") {
        crate::tray::signal(paths);
    }
    result
}

fn validate_rules(paths: &Paths, before: &str, after: &str) -> Result<(), String> {
    let existing: std::collections::HashSet<_> = before.lines().collect();
    for line in after.lines().filter(|l| !l.trim().is_empty()) {
        if existing.contains(line) {
            continue;
        }
        let rule = line.trim();
        if crate::rules::resolve_rule(paths, rule, None).is_none()
            || !matches!(serde_yaml_ng::from_str::<serde_yaml_ng::Value>(rule),Ok(serde_yaml_ng::Value::String(s)) if s==rule)
        {
            return Err("Проверьте синтаксис правила и название маршрута".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_requires_loopback_host_origin_and_token() {
        let headers = [
            Header::from_bytes("Host", "127.0.0.1:3210").unwrap(),
            Header::from_bytes("Origin", "http://127.0.0.1:3210").unwrap(),
            Header::from_bytes("X-Breeze-Session", "session").unwrap(),
        ];
        let host = "127.0.0.1:3210";
        assert!(authorized(&headers, host, "session"));
        assert!(!authorized(&headers, host, "different"));
        assert!(!authorized(&headers, "127.0.0.1:1234", "session"));
        for missing in 0..3 {
            let mut partial = headers.to_vec();
            partial.remove(missing);
            assert!(!authorized(&partial, host, "session"));
        }
    }

    #[test]
    fn rule_changes_preserve_existing_lines_and_reject_non_rules() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("missing"),
        };
        let before = "# existing\n- DOMAIN,site.example,DIRECT\n";
        let after = format!(
            "DOMAIN-SUFFIX,example.org,Telegram\n{before}IP-CIDR,192.0.2.0/24,REJECT,no-resolve\n"
        );
        assert!(validate_rules(&paths, before, &after).is_ok());
        for invalid in [
            "port: 8000",
            "DOMAIN,example.org,foo: bar",
            "DOMAIN,example.org,DIRECT\nsecret: x",
        ] {
            assert!(validate_rules(&paths, before, invalid).is_err());
        }
        std::fs::write(paths.custom_rules(), before).unwrap();
        assert!(action(
            &paths,
            &json!({"op":"rules","before":"","after":"MATCH,DIRECT"})
        )
        .is_err());
        assert_eq!(config::read_rules(&paths).unwrap().as_deref(), Some(before));
    }
}
