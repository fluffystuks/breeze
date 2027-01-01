use crate::presets::{Preset, PRESET_SMART_RU_YAML};
use serde_yaml_ng::Value;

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
    - "localhost"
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
    - tcp://any:53
  auto-route: true
  auto-detect-interface: true
  strict-route: true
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
    // URI subscriptions carry no provider rules. Keep the existing smart-ru fallback.
    out.push_str(Preset::parse(preset).and_then(Preset::yaml).unwrap_or(PRESET_SMART_RU_YAML));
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

fn append_extra_block(out: &mut String, api_secret: &str, saved_mode: &str, has_sniffer: bool) {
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
    out.push_str(&format!("mode: {saved_mode}\n"));
    if !has_sniffer {
        out.push_str(
            "sniffer:\n  enable: true\n  override-destination: true\n  sniff:\n    TLS:\n      ports: [443, 8443]\n    HTTP:\n      ports: [80, 8080-8880]\n    QUIC:\n      ports: [443, 8443]\n",
        );
    }
}

pub(super) fn clash_document(raw: &str, parsed: Option<Value>) -> Result<Value, String> {
    let norm = normalize_single_yaml_doc(raw)?;
    // Detection reads the original response. Reuse it only for identical parser input.
    if let Some(doc) = parsed {
        if norm == raw {
            return Ok(doc);
        }
    }
    serde_yaml_ng::from_str(&norm).map_err(|_| "Некорректная YAML-подписка".into())
}

#[cfg(test)]
pub(super) fn transform_clash_yaml(
    raw: &str,
    saved_mode: &str,
    api_secret: &str,
    preset: &str,
) -> Result<String, String> {
    transform_clash(clash_document(raw, None)?, saved_mode, api_secret, preset)
}

pub(crate) fn require_rules(rules: Option<&Value>) -> Result<&Value, &'static str> {
    rules.filter(|value| {
        value.as_sequence().is_some_and(|items| {
            !items.is_empty() && items.iter().all(|r| r.as_str().is_some_and(|s| !s.trim().is_empty()))
        })
    }).ok_or("В профиле нет непустого списка правил маршрутизации (rules)")
}

fn transform_clash(
    mut doc: Value,
    saved_mode: &str,
    api_secret: &str,
    preset: &str,
) -> Result<String, String> {
    let invalid = |_| "Некорректная YAML-подписка";
    doc.apply_merge().map_err(invalid)?;
    let root = doc.as_mapping_mut().ok_or("Ожидается YAML-словарь")?;
    let preset = Preset::parse(preset);
    let strip_sections = preset != Some(Preset::Provider);

    // Only import outbound settings. Never inherit listeners, controller, UI or routes.
    root.retain(|key, _| match key.as_str() {
        Some("proxies" | "proxy-providers" | "proxy-groups" | "rule-providers"
            | "rules" | "sub-rules" | "dns" | "hosts" | "profile" | "sniffer"
            | "unified-delay" | "tcp-concurrent" | "log-level" | "global-client-fingerprint") => true,
        _ => false,
    });
    if strip_sections {
        for key in ["proxy-groups", "rule-providers", "rules", "sub-rules", "dns"] {
            root.remove(key);
        }
    }
    if let Some(dns) = root.get_mut("dns") {
        let dns = dns.as_mapping_mut().ok_or("Некорректный раздел dns")?;
        dns.remove("listen");
        dns.insert("ipv6".into(), false.into());
    }
    if let Some(sniffer) = root.get_mut("sniffer") {
        sniffer.as_mapping_mut().ok_or("Некорректный раздел sniffer")?
            .insert("enable".into(), true.into());
    }
    if let Some(value) = root.get_mut("unified-delay") {
        *value = false.into();
    }
    // Preserve the subscription's dial policy. Leave an omitted key to the core.
    if let Some(value) = root.get_mut("tcp-concurrent") {
        *value = value.as_bool().unwrap_or(false).into();
    }
    root.insert("log-level".into(), "error".into());
    let rules = root.remove("rules");
    // Validate the subscription before adding local or Windows-only rules.
    if preset == Some(Preset::Provider) {
        require_rules(rules.as_ref())?;
    }
    let mut out = String::from("mixed-port: 7890\nallow-lan: false\nbind-address: 127.0.0.1\nipv6: false\nexternal-controller: 127.0.0.1:9090\n");
    append_extra_block(&mut out, api_secret, saved_mode, root.contains_key("sniffer"));
    out.push_str(&serde_yaml_ng::to_string(root).map_err(invalid)?);
    if let Some(mut rules) = rules {
        let list = rules.as_sequence_mut().ok_or("Некорректный раздел rules")?;
        if !list.iter().any(|r| r.as_str().is_some_and(|s| s.starts_with("DOMAIN-SUFFIX,ru,"))) {
            if let Some(i) = list.iter().position(|r| r.as_str().is_some_and(|s| s.starts_with("MATCH,"))) {
                let target = if root.get("proxy-groups").and_then(Value::as_sequence)
                    .is_some_and(|groups| groups.iter().any(|g| g["name"] == "Российские сайты")) {
                    "Российские сайты"
                } else {
                    "DIRECT"
                };
                list.splice(i..i, ["ru", "su", "xn--p1ai"].map(|tld|
                    Value::String(format!("DOMAIN-SUFFIX,{tld},{target}"))));
            }
        }
        out.push_str("rules:\n");
        for line in serde_yaml_ng::to_string(list).map_err(invalid)?.lines() {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("tun:\n  enable: true\n  auto-route: true\n  auto-detect-interface: true\n  strict-route: true\n  dns-hijack: [any:53, tcp://any:53]\n");

    if strip_sections {
        out.push_str(PRESET_DNS_YAML);
    }
    if let Some(yaml) = preset.and_then(Preset::yaml) {
        out.push_str(yaml);
    }

    Ok(out)
}

const WINDOWS_LOOPBACK: &str = "DOMAIN-SUFFIX,localhost,DIRECT
IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
IP-CIDR6,::1/128,DIRECT,no-resolve";

pub(super) fn inject_custom_rules(mut yaml: String, custom: &str, windows: bool) -> String {
    let extra = if windows { WINDOWS_LOOPBACK } else { "" };
    let mut insertion = String::new();
    for line in custom.lines().chain(extra.lines()).map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        insertion.push_str("  ");
        if !line.starts_with("- ") {
            insertion.push_str("- ");
        }
        insertion.push_str(line);
        insertion.push('\n');
    }
    if insertion.is_empty() {
        return yaml;
    }
    let mut offset = 0;
    for line in yaml.split_inclusive('\n') {
        offset += line.len();
        if line.starts_with("rules:") {
            if !line.ends_with('\n') {
                insertion.insert(0, '\n');
            }
            yaml.insert_str(offset, &insertion);
            break;
        }
    }
    yaml
}

#[test]
fn user_rules_precede_windows_loopback() {
    let yaml = "rules:\n  - MATCH,PROXY\n".to_owned();
    let result = inject_custom_rules(yaml, "# note\n- DOMAIN,test.example,DIRECT", true);
    let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(&result).unwrap();
    assert_eq!(doc["rules"][0], "DOMAIN,test.example,DIRECT");
    assert_eq!(doc["rules"][1], "DOMAIN-SUFFIX,localhost,DIRECT");
    assert_eq!(doc["rules"][4], "MATCH,PROXY");
}

#[test]
fn windows_callbacks_precede_preset_rules() {
    for preset in ["smart-ru-lite", "smart-ru"] {
        for profile in [
            build_v2ray_config("rule", "test", preset),
            transform_clash_yaml(
                "proxies: [{name: demo, type: http, server: 127.0.0.1, port: 1}]",
                "rule", "test", preset,
            ).unwrap(),
        ] {
            let yaml = inject_custom_rules(profile, "", true);
            let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(&yaml).unwrap();
            assert_eq!(cfg["rules"][0], "DOMAIN-SUFFIX,localhost,DIRECT");
            assert_eq!(cfg["rules"][1], "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve");
            assert_eq!(cfg["rules"][2], "IP-CIDR6,::1/128,DIRECT,no-resolve");
            assert!(cfg["dns"]["fake-ip-filter"].as_sequence().unwrap().iter().any(|v| v == "localhost"));
            let adapted = crate::config::meowz::adapt(&yaml).unwrap();
            let meowz: serde_yaml_ng::Value = serde_yaml_ng::from_str(&adapted).unwrap();
            for key in ["rules", "rule-providers", "dns"] {
                assert_eq!(cfg[key], meowz[key], "{preset}: {key}");
            }
            assert_eq!(meowz["rule-providers"].get("games-intl").is_some(), preset == "smart-ru");
        }
    }
}

pub(super) fn build_profile(
    clash: Option<Value>,
    mode: &str,
    secret: &str,
    preset: &str,
    custom_rules: Option<&str>,
) -> Result<String, String> {
    let yaml = match clash {
        Some(doc) => transform_clash(doc, mode, secret, preset)?,
        None => build_v2ray_config(mode, secret, preset),
    };
    Ok(inject_custom_rules(yaml, custom_rules.unwrap_or_default(), cfg!(windows)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn provider_preserves_clash_rules_and_uses_smart_ru_for_uri() {
        let raw = "proxies: []\nrules:\n  - MATCH,REJECT\n";
        let clash = build_profile(Some(clash_document(raw, None).unwrap()), "rule", "test", "provider", None).unwrap();
        assert!(clash.contains("MATCH,REJECT"));
        assert!(!clash.contains("MATCH,Зарубежные сайты"));
        let uri = |name| build_profile(None, "rule", "test", name, None).unwrap();
        assert_eq!(uri("provider"), uri("smart-ru"));
        assert_eq!(uri("unknown"), uri("smart-ru"));
        assert_eq!(Preset::parse("unknown"), None);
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

        let provider = input.replace("rules: []", "rules: ['MATCH,REJECT']");
        let out = transform_clash_yaml(&provider, "rule", "test", "provider").unwrap();
        assert!(out.contains("rule-set:category-ru,ru-apps"));
    }

    #[test]
    fn provider_requires_rules_before_injecting_local_overrides() {
        for rules in ["", "rules: []", "rules: null", "rules: ['  ']", "rules: [null]"] {
            let raw = format!("proxies: []\n{rules}\n");
            let doc = clash_document(&raw, None).unwrap();
            let err = build_profile(Some(doc), "rule", "sample", "provider",
                Some("DOMAIN,blocked.test,REJECT")).unwrap_err();
            assert!(err.contains("rules"));
            assert!(transform_clash_yaml(&raw, "rule", "test", "custom").is_ok());
        }
    }

    #[test]
    fn subscription_cannot_publish_services_or_override_tun() {
        let raw = r#"
defaults: &defaults {allow-lan: true, mixed-port: 9999, bind-address: "*"}
<<: *defaults
proxies: []
"external-controller": 0.0.0.0:9091
'secret': remote
listeners: [{type: http, port: 8080}]
tun: {auto-route: false, dns-hijack: []}
dns: {listen: '0.0.0.0:53', ipv6: true}
rules: [MATCH]
"#;
        for preset in ["provider", "smart-ru", "smart-ru-lite", "custom"] {
            let out = transform_clash_yaml(raw, "rule", "local", preset).unwrap();
            let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(&out).unwrap();
            assert_eq!(cfg["external-controller"], "127.0.0.1:9090");
            assert_eq!(cfg["secret"], "local");
            assert_eq!(cfg["mixed-port"], 7890);
            assert_eq!(cfg["allow-lan"], false);
            assert!(cfg["listeners"].is_null() && cfg["dns"]["listen"].is_null());
            assert_eq!(cfg["dns"]["ipv6"], false);
            assert_eq!(cfg["tun"]["auto-route"], true);
            assert_eq!(cfg["tun"]["strict-route"], true);
            assert_eq!(cfg["tun"]["dns-hijack"][1], "tcp://any:53");
        }
        assert!(transform_clash_yaml("proxies: []\nproxies: []", "rule", "s", "provider").is_err());
    }

    #[test]
    fn test_inject_custom_rules() {
        let yaml = "rules:\n  - MATCH,PROXY\n";
        let custom = "# comment\nDOMAIN-SUFFIX,sberbank.ru,DIRECT\n- IP-CIDR,1.2.3.4/32,PROXY,no-resolve\n";
        let out = inject_custom_rules(yaml.into(), custom, false);
        assert!(out.contains("rules:\n  - DOMAIN-SUFFIX,sberbank.ru,DIRECT\n  - IP-CIDR,1.2.3.4/32,PROXY,no-resolve\n  - MATCH,PROXY"));
    }
}

#[test]
#[ignore = "requires TEST_MEOWZ and TEST_MIHOMO binaries, configuration checks only"]
fn check_reality_profiles() {
    use crate::paths::PrivateDir;
    use std::{fs, process::Command};
    let raw = r#"proxies:
  - {name: sample, type: vless, server: example.invalid, port: 443, uuid: 11111111-2222-4333-8444-555555555555, flow: xtls-rprx-vision, network: tcp, tls: true, servername: example.invalid, client-fingerprint: edge, reality-opts: {public-key: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE', short-id: '0123456789abcdef'}}
proxy-groups:
  - {name: select, type: select, proxies: [sample]}
rules: ["MATCH,select"]
"#;
    let mut failures = Vec::new();
    for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
        for input in [Some(raw), None] {
            let profile = build_profile(input.map(|s| clash_document(s, None).unwrap()), "rule", "test", preset, None).unwrap();
            for key in ["TEST_MIHOMO", "TEST_MEOWZ"] {
                let home = PrivateDir::new(&std::env::temp_dir()).unwrap();
                let binary = fs::canonicalize(std::env::var_os(key).unwrap()).unwrap();
                if input.is_none() {
                    fs::write(home.0.join("sub.txt"), "vless://11111111-2222-4333-8444-555555555555@example.invalid:443?security=reality&type=tcp&flow=xtls-rprx-vision&fp=edge&sni=example.invalid&pbk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE&sid=0123456789abcdef#sample").unwrap();
                }
                let yaml = if key == "TEST_MEOWZ" {
                    crate::config::meowz::adapt(&profile).unwrap()
                } else {
                    profile.clone()
                };
                let mut cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(&yaml).unwrap();
                cfg["tun"]["enable"] = false.into();
                let file = home.0.join("config.yaml");
                fs::write(&file, serde_yaml_ng::to_string(&cfg).unwrap()).unwrap();
                let output = Command::new(binary)
                    .current_dir(&home.0)
                    .env("MIHOMO_DIR", &home.0)
                    .args(["-t", "-d"])
                    .arg(&home.0)
                    .arg("-f")
                    .arg(file)
                    .output()
                    .unwrap();
                eprintln!(
                    "{key} {preset} inline={}: {}",
                    input.is_some(),
                    output.status
                );
                if !output.status.success() {
                    failures.push(format!(
                        "{key} {preset}: {} {}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
