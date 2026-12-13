use std::env;
use std::fs;
#[cfg(not(windows))]
use std::process::Command;
use std::time::{Duration, Instant};
use std::path::PathBuf;

use base64::Engine;

use crate::api::{ensure_secret, reload_mihomo};
use crate::paths::{read_trimmed, write_utf8_file, Paths};
use crate::presets::{get_mode, get_preset, PRESET_CUSTOM_YAML, PRESET_SMART_RU_LITE_YAML, PRESET_SMART_RU_YAML};
use crate::system::{is_mihomo_running, mihomo_ram_mb};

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

fn is_clash_yaml(text: &str) -> bool {
    text.lines()
        .any(|l| l.starts_with("proxies:") || l.starts_with("proxy-providers:"))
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

fn fetch_subscription(url: &str, timeout_secs: u64) -> Result<(String, bool), String> {
    let start = Instant::now();
    let remaining = || Duration::from_secs(timeout_secs).checked_sub(start.elapsed())
        .filter(|t| !t.is_zero()).ok_or("Истекло время загрузки подписки");
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(timeout_secs.min(5)))
        .timeout_read(Duration::from_secs(timeout_secs))
        .timeout_write(Duration::from_secs(timeout_secs))
        .build();

    let (hwid, dev_os, ver_os, model) = detect_device_headers();
    let first = agent
        .get(url)
        .timeout(remaining()?)
        .set(
            "User-Agent",
            "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos",
        )
        .set("x-hwid", &hwid)
        .set("x-device-os", dev_os)
        .set("x-ver-os", &ver_os)
        .set("x-device-model", model)
        .call();

    let mut last_body = String::new();
    match first {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("Ошибка чтения ответа: {e}"))?;
            if is_clash_yaml(&body) {
                return Ok((body, true));
            }
            last_body = body;
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("Не удалось подключиться к серверу подписки: {t}"));
        }
        Err(_) => {}
    }

    for ua in FALLBACK_UAS {
        match agent.get(url).timeout(remaining()?).set("User-Agent", ua).call() {
            Ok(resp) => {
                if let Ok(body) = resp.into_string() {
                    if is_clash_yaml(&body) {
                        return Ok((body, true));
                    }
                    if is_uri_subscription(&body) {
                        return Ok((body, false));
                    }
                    last_body = body;
                }
            }
            Err(ureq::Error::Transport(_)) => break,
            Err(_) => {}
        }
    }

    if is_uri_subscription(&last_body) {
        return Ok((last_body, false));
    }

    Err("Ошибка: сервер не вернул ни Clash YAML, ни V2Ray/base64 подписку.".to_string())
}

const PRESET_DNS_YAML: &str = r#"dns:
  enable: true
  ipv6: false
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  default-nameserver:
    - 77.88.8.8
    - 1.1.1.1
  nameserver:
    - https://cloudflare-dns.com/dns-query
    - 1.1.1.1
    - 8.8.8.8
  nameserver-policy:
    '+.ru': 77.88.8.8
    '+.su': 77.88.8.8
    '+.xn--p1ai': 77.88.8.8
  fake-ip-filter:
    - "*.lan"
    - "*.local"
    - "*.localhost"
    - "*.home.arpa"
    - "time.*.com"
    - "time.*.gov"
    - "ntp.*.com"
    - "*.msftconnecttest.com"
    - "*.msftncsi.com"
    - "localhost.ptlogin2.qq.com"
    - "+.stun.*.*"
    - "+.stun.*.*.*"
    - "+.srv.nintendo.net"
    - "+.stun.playstation.net"
    - "xbox.*.microsoft.com"
"#;

fn build_v2ray_config(saved_mode: &str, api_secret: &str, preset: &str) -> String {
    let mut out = format!(
        r#"mixed-port: 7890
allow-lan: false
mode: {saved_mode}
log-level: error
ipv6: false
find-process-mode: off
geodata-loader: memconservative
external-controller: 127.0.0.1:9090
secret: "{api_secret}"
external-controller-cors:
  allow-origins:
    - "http://127.0.0.1:9090"
    - "http://localhost:9090"
  allow-private-network: false
external-ui: ui
external-ui-url: "https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip"
tun:
  enable: true
  stack: mixed
  dns-hijack:
    - any:53
  auto-route: true
  auto-detect-interface: true
  strict-route: false
{PRESET_DNS_YAML}sniffer:
  enable: true
  override-destination: true
  sniff:
    TLS:
      ports: [443, 8443]
    HTTP:
      ports: [80, 8080-8880]
    QUIC:
      ports: [443, 8443]
proxy-providers:
  sub:
    type: file
    path: ./sub.txt
    health-check:
      enable: true
      url: https://www.gstatic.com/generate_204
      interval: 300
      lazy: true
"#
    );
    if preset == "custom" {
        out.push_str(PRESET_CUSTOM_YAML);
    } else if preset == "smart-ru-lite" {
        out.push_str(PRESET_SMART_RU_LITE_YAML);
    } else {
        out.push_str(PRESET_SMART_RU_YAML);
    }
    out
}

fn normalize_single_yaml_doc(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut started = false;
    let mut ended = false;

    for raw_line in raw.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if line.starts_with("---") && (trimmed == "---" || line[3..].trim_start().starts_with('#'))
        {
            if started || ended {
                return Err("Ошибка: ожидается один YAML-документ с конфигурацией Mihomo.".into());
            }
            started = true;
            continue;
        }
        if line.starts_with("...") && (trimmed == "..." || line[3..].trim_start().starts_with('#'))
        {
            ended = true;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if line.starts_with("---") || line.starts_with("...") || line.starts_with('%') || ended {
            return Err("Ошибка: ожидается один YAML-документ с конфигурацией Mihomo.".into());
        }
        started = true;
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

fn is_yaml_key(line: &str, key: &str) -> bool {
    let (name, _) = match line.split_once(':') {
        Some(parts) => parts,
        None => return false,
    };
    let name = name.trim_end_matches([' ', '\t']);
    name == key
        || name.strip_prefix('"').and_then(|name| name.strip_suffix('"')) == Some(key)
        || name.strip_prefix('\'').and_then(|name| name.strip_suffix('\'')) == Some(key)
}

fn is_tun_key(line: &str) -> bool {
    is_yaml_key(line, "tun")
}

fn append_extra_block(out: &mut String, api_secret: &str, saved_mode: &str, has_mode: bool, has_sniffer: bool) {
    out.push_str(&format!("secret: \"{api_secret}\"\n"));
    out.push_str("external-controller-unix: \"\"\n");
    out.push_str("external-controller-pipe: \"\"\n");
    out.push_str("external-controller-tls: \"\"\n");
    out.push_str("external-controller-cors:\n");
    out.push_str("  allow-origins:\n");
    out.push_str("    - \"http://127.0.0.1:9090\"\n");
    out.push_str("    - \"http://localhost:9090\"\n");
    out.push_str("  allow-private-network: false\n");
    out.push_str("external-ui: ui\n");
    out.push_str("external-ui-url: \"https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip\"\n");
    out.push_str("find-process-mode: off\n");
    out.push_str("geodata-loader: memconservative\n");
    if !has_mode {
        out.push_str(&format!("mode: {saved_mode}\n"));
    }
    if !has_sniffer {
        out.push_str(
            "sniffer:\n  enable: true\n  override-destination: true\n  sniff:\n    TLS:\n      ports: [443, 8443]\n    HTTP:\n      ports: [80, 8080-8880]\n    QUIC:\n      ports: [443, 8443]\n",
        );
    }
}

pub fn transform_clash_yaml(
    raw: &str,
    saved_mode: &str,
    api_secret: &str,
    preset: &str,
) -> Result<String, String> {
    let norm = normalize_single_yaml_doc(raw)?;

    let has_ec = norm.lines().any(|l| l.starts_with("external-controller:"));
    let has_sniffer = norm.lines().any(|l| l.starts_with("sniffer:"));
    let has_mode = norm.lines().any(|l| l.starts_with("mode:"));
    let has_tun = norm.lines().any(is_tun_key);
    let has_ru = norm.contains("DOMAIN-SUFFIX,ru,");
    let ru_target = if norm.contains("name: Российские сайты") {
        "Российские сайты"
    } else {
        "DIRECT"
    };
    let strip_sections = preset == "smart-ru" || preset == "smart-ru-lite" || preset == "custom";

    let mut out = String::with_capacity(norm.len() + 2048);
    if !has_ec {
        out.push_str("external-controller: 127.0.0.1:9090\n");
        append_extra_block(&mut out, api_secret, saved_mode, has_mode, has_sniffer);
    }

    let mut in_sniffer = false;
    let mut in_skip = false;
    let mut in_cors = false;
    let mut sniffer_done = false;
    let mut ec_done = false;
    let mut ru_done = false;

    for line in norm.lines() {
        if strip_sections
            && ["proxy-groups", "rule-providers", "rules", "dns"]
                .iter()
                .any(|key| is_yaml_key(line, key))
        {
            in_skip = true;
            in_cors = false;
            in_sniffer = false;
            continue;
        }
        if line.starts_with("external-controller-cors:")
            || line.starts_with("external-controller-unix:")
            || line.starts_with("external-controller-pipe:")
            || line.starts_with("external-controller-tls:")
        {
            in_cors = true;
            in_skip = false;
            in_sniffer = false;
            continue;
        }

        let is_top_level = !line.is_empty()
            && !line.starts_with(' ')
            && !line.starts_with('\t')
            && !line.starts_with('#')
            && !(line == "-" || line.starts_with("- ") || line.starts_with("-\t"));
        if is_top_level {
            in_skip = false;
            in_cors = false;
            in_sniffer = false;
        }

        if in_skip || in_cors {
            continue;
        }

        if line.starts_with("external-ui:")
            || line.starts_with("external-ui-url:")
            || line.starts_with("find-process-mode:")
            || line.starts_with("geodata-loader:")
            || line.starts_with("secret:")
        {
            continue;
        }

        if line.starts_with("mode:") {
            out.push_str(&format!("mode: {saved_mode}\n"));
            continue;
        }
        if line.starts_with("unified-delay:") {
            out.push_str("unified-delay: false\n");
            continue;
        }
        if line.starts_with("log-level:") {
            out.push_str("log-level: error\n");
            continue;
        }
        if line.starts_with("tcp-concurrent:") {
            out.push_str("tcp-concurrent: false\n");
            continue;
        }
        if line.starts_with("external-controller:") && !ec_done {
            out.push_str("external-controller: 127.0.0.1:9090\n");
            append_extra_block(&mut out, api_secret, saved_mode, has_mode, has_sniffer);
            ec_done = true;
            continue;
        }
        if is_tun_key(line) {
            if let Some(colon) = line.find(':') {
                out.push_str("x-mihomo-lite-subscription-tun: &mihomo_lite_subscription_tun");
                out.push_str(&line[colon + 1..]);
                out.push('\n');
            }
            continue;
        }
        if line.starts_with("sniffer:") {
            in_sniffer = true;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if in_sniffer && !sniffer_done && line.trim_start().starts_with("enable:") {
            let indent_len = line.len() - line.trim_start().len();
            out.push_str(&line[..indent_len]);
            out.push_str("enable: true\n");
            sniffer_done = true;
            continue;
        }
        if !strip_sections
            && !has_ru
            && !ru_done
            && line.trim_start().starts_with("- MATCH,")
        {
            out.push_str(&format!("  - DOMAIN-SUFFIX,ru,{ru_target}\n"));
            out.push_str(&format!("  - DOMAIN-SUFFIX,su,{ru_target}\n"));
            out.push_str(&format!("  - DOMAIN-SUFFIX,xn--p1ai,{ru_target}\n"));
            ru_done = true;
            out.push_str(line);
            out.push('\n');
            continue;
        }

        out.push_str(line);
        out.push('\n');
    }

    out.push_str("tun:\n");
    if has_tun {
        out.push_str("  <<: *mihomo_lite_subscription_tun\n");
    }
    out.push_str("  enable: true\n");
    out.push_str("  auto-route: true\n");
    if !has_tun {
        out.push_str("  auto-detect-interface: true\n");
    }

    if strip_sections {
        out.push_str(PRESET_DNS_YAML);
    }
    if preset == "smart-ru" {
        out.push_str(PRESET_SMART_RU_YAML);
    } else if preset == "smart-ru-lite" {
        out.push_str(PRESET_SMART_RU_LITE_YAML);
    } else if preset == "custom" {
        out.push_str(PRESET_CUSTOM_YAML);
    }

    Ok(out)
}

pub fn inject_custom_rules(yaml: &str, custom_rules_text: &str) -> String {
    let custom_lines: Vec<String> = custom_rules_text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            if l.starts_with("- ") {
                format!("  {l}")
            } else {
                format!("  - {l}")
            }
        })
        .collect();

    if custom_lines.is_empty() {
        return yaml.to_string();
    }

    let mut out = String::with_capacity(yaml.len() + custom_rules_text.len() + 64);
    let mut injected = false;
    for line in yaml.lines() {
        out.push_str(line);
        out.push('\n');
        if !injected && line.starts_with("rules:") {
            for r in &custom_lines {
                out.push_str(r);
                out.push('\n');
            }
            injected = true;
        }
    }
    out
}

fn save_config(paths: &Paths, files: Vec<(PathBuf, String)>) -> Result<(), String> {
    let dir = crate::paths::PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let mut staged = Vec::new();
    for (i, (dest, body)) in files.into_iter().enumerate() {
        let new = dir.0.join(format!("new-{i}"));
        let old = dir.0.join(format!("old-{i}"));
        write_utf8_file(&new, &body).map_err(|e| format!("{}: {e}", dest.display()))?;
        let backup = if dest.try_exists().map_err(|e| e.to_string())? {
            fs::copy(&dest, &old).map_err(|e| format!("{}: {e}", dest.display()))?;
            Some(old)
        } else {
            None
        };
        staged.push((dest, new, backup));
    }
    for (i, (dest, new, _)) in staged.iter().enumerate() {
        if let Err(e) = fs::rename(new, dest) {
            let mut failed = false;
            for (path, _, backup) in staged[..i].iter().rev() {
                let result = match backup {
                    Some(old) => fs::rename(old, path),
                    None => fs::remove_file(path),
                };
                failed |= result.is_err();
            }
            if failed {
                let location = dir.0.display().to_string();
                std::mem::forget(dir);
                return Err(format!("Ошибка записи: {e}. Копии для восстановления: {location}"));
            }
            return Err(format!("Ошибка записи {}: {e}", dest.display()));
        }
    }
    Ok(())
}

pub fn update_cfg(
    paths: &Paths,
    new_url: Option<&str>,
    new_preset: Option<&str>,
    timeout_override: Option<u64>,
) -> Result<(), String> {
    paths
        .ensure_cfg_dir()
        .map_err(|e| format!("Не удалось создать {}: {e}", paths.cfg_dir.display()))?;

    let preset = new_preset
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| get_preset(paths));
    let saved_mode = get_mode(paths);

    let url = match new_url.filter(|s| !s.is_empty()) {
        Some(u) => u.to_string(),
        None => read_trimmed(&paths.subscription_url()).ok_or_else(|| {
            format!(
                "Не найден файл со ссылкой: {}\nДобавьте подписку командой: vpn add <URL>",
                paths.subscription_url().display()
            )
        })?,
    };

    if url.contains('\n') || url.contains('\r') {
        return Err("Ошибка: ссылка должна занимать одну строку".into());
    }
    if !url.starts_with("https://") {
        return Err("Ошибка: подписка требует HTTPS. Укажите HTTPS-ссылку через vpn add".into());
    }

    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true)
        .open(paths.cfg_dir.join("update.lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|e| format!("Не удалось заблокировать обновление: {e}"))?;
    let api_secret = ensure_secret(paths).map_err(|e| format!("Ошибка секрета API: {e}"))?;
    let timeout = timeout_override
        .or_else(|| env::var("VPN_UPDATE_TIMEOUT").ok().and_then(|v| v.parse().ok()))
        .unwrap_or(20);

    println!("Скачиваю свежую подписку (пресет: {preset})...");
    let started = Instant::now();
    let (raw_body, is_clash) = if timeout_override.is_some() {
        // DNS and device discovery can outlive an HTTP timeout. Only the caller writes files.
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let source = url.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_subscription(&source, timeout));
        });
        rx.recv_timeout(Duration::from_secs(timeout))
            .map_err(|_| "Истекло время загрузки подписки")??
    } else {
        fetch_subscription(&url, timeout)?
    };

    let mut cfg_yaml = if is_clash {
        transform_clash_yaml(&raw_body, &saved_mode, &api_secret, &preset)?
    } else {
        println!("Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: {preset})...");
        build_v2ray_config(&saved_mode, &api_secret, &preset)
    };

    if let Ok(custom_text) = fs::read_to_string(paths.custom_rules()) {
        cfg_yaml = inject_custom_rules(&cfg_yaml, &custom_text);
    }

    // Validate via mihomo -t in temp directory
    let work = crate::paths::PrivateDir::new(&env::temp_dir())
        .map_err(|e| format!("Ошибка создания temp dir: {e}"))?;
    let work_dir = &work.0;
    let tmp_cfg = work_dir.join("config.yaml");
    let tmp_sub = work_dir.join("sub.txt");
    let test_cfg = if !is_clash {
        write_utf8_file(&tmp_sub, &raw_body)
            .map_err(|e| format!("Ошибка записи sub.txt: {e}"))?;
        let replaced = cfg_yaml.replace(
            "    path: ./sub.txt",
            &format!("    path: {}", tmp_sub.to_string_lossy()),
        );
        let validate_path = work_dir.join("validate.yaml");
        write_utf8_file(&validate_path, &replaced)
            .map_err(|e| format!("Ошибка записи validate.yaml: {e}"))?;
        validate_path
    } else {
        write_utf8_file(&tmp_cfg, &cfg_yaml)
            .map_err(|e| format!("Ошибка записи config.yaml: {e}"))?;
        tmp_cfg.clone()
    };

    println!("Проверяю конфиг через mihomo -t...");
    #[cfg(windows)]
    let mut cmd = crate::windows::hidden(&paths.mihomo_bin);
    #[cfg(not(windows))]
    let mut cmd = Command::new(&paths.mihomo_bin);
    cmd.args(["-t", "-f"])
        .arg(&test_cfg)
        .arg("-d")
        .arg(&paths.cfg_dir);
    if !is_clash {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing = env::var("SAFE_PATHS").unwrap_or_default();
        let combined = if existing.is_empty() {
            work_dir.to_string_lossy().to_string()
        } else {
            format!("{existing}{sep}{}", work_dir.to_string_lossy())
        };
        cmd.env("SAFE_PATHS", combined);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить {} -t: {e}", paths.mihomo_bin.display()))?;
    let status = if let Some(limit) = timeout_override {
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if started.elapsed() >= Duration::from_secs(limit) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Истекло время проверки подписки".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    } else {
        child.wait().map_err(|e| e.to_string())?
    };
    drop(work);

    if !status.success() {
        return Err("Проверка не прошла! Старый конфиг и ссылка сохранены.".into());
    }

    let mut files = Vec::new();
    if paths.config_yaml().try_exists().map_err(|e| e.to_string())? {
        let old = fs::read_to_string(paths.config_yaml()).map_err(|e| e.to_string())?;
        files.push((paths.cfg_dir.join("config.yaml.bak"), old));
    }
    if !is_clash {
        files.push((paths.sub_txt(), raw_body));
    }
    files.push((paths.subscription_url(), format!("{url}\n")));
    if let Some(p) = new_preset.filter(|s| !s.is_empty()) {
        files.push((paths.preset_txt(), format!("{p}\n")));
    }
    files.push((paths.config_yaml(), cfg_yaml));
    save_config(paths, files)?;

    if new_url.is_some() {
        println!(
            "Ссылка подписки сохранена в {}",
            paths.subscription_url().display()
        );
    }
    println!("Конфиг обновлён успешно!");
    Ok(())
}

pub fn update_and_reload(
    paths: &Paths,
    new_url: Option<&str>,
    new_preset: Option<&str>,
) -> i32 {
    if let Err(e) = update_cfg(paths, new_url, new_preset, None) {
        eprintln!("{e}");
        return 1;
    }
    if is_mihomo_running() && !reload_mihomo(paths, mihomo_ram_mb()) {
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_commit_restores_subscription() {
        let work = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: work.0.clone(), mihomo_bin: work.0.join("missing") };
        let url = paths.subscription_url();
        fs::write(&url, "old").unwrap();
        let files = vec![
            (url.clone(), "new".into()),
            (paths.sub_txt(), "data".into()),
            (work.0.join("missing/config.yaml"), "cfg".into()),
        ];
        assert!(save_config(&paths, files).is_err());
        assert_eq!(fs::read_to_string(url).unwrap(), "old");
        assert!(!paths.sub_txt().exists());
        assert!(update_cfg(&paths, Some("http://example.org"), None, None)
            .unwrap_err().contains("HTTPS"));
        assert!(!paths.api_secret().exists());
    }

    #[test]
    fn test_transform_clash_yaml_injects_tun_and_secret() {
        let input = "proxies:\n  - name: test\nmode: global\nlog-level: info\nrules:\n  - MATCH,PROXY\n";
        let out = transform_clash_yaml(input, "rule", "abc123", "provider").unwrap();
        assert!(out.contains("external-controller: 127.0.0.1:9090"));
        assert!(out.contains("secret: \"abc123\""));
        assert!(out.contains("mode: rule"));
        assert!(out.contains("log-level: error"));
        assert!(out.contains("DOMAIN-SUFFIX,ru,DIRECT"));
        assert!(out.contains("tun:\n  enable: true\n  auto-route: true"));
    }

    #[test]
    fn managed_presets_replace_subscription_dns_with_builtin_dns() {
        let input = "proxies: []\n'dns':\n  nameserver-policy:\n    rule-set:category-ru,ru-apps: system\nrule-providers: {}\nrules: []\n";

        for preset in ["smart-ru", "smart-ru-lite", "custom"] {
            let out = transform_clash_yaml(input, "rule", "test", preset).unwrap();
            assert!(out.contains(PRESET_DNS_YAML));
            assert!(!out.contains("rule-set:category-ru,ru-apps"));
            assert!(!out.contains("'dns':"));
        }

        let out = transform_clash_yaml(input, "rule", "test", "provider").unwrap();
        assert!(out.contains("rule-set:category-ru,ru-apps"));
    }

    #[test]
    fn test_inject_custom_rules() {
        let yaml = "rules:\n  - MATCH,PROXY\n";
        let custom = "# comment\nDOMAIN-SUFFIX,sberbank.ru,DIRECT\n- IP-CIDR,1.2.3.4/32,PROXY,no-resolve\n";
        let out = inject_custom_rules(yaml, custom);
        assert!(out.contains("rules:\n  - DOMAIN-SUFFIX,sberbank.ru,DIRECT\n  - IP-CIDR,1.2.3.4/32,PROXY,no-resolve\n  - MATCH,PROXY"));
    }
}
