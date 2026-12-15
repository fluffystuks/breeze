use super::*;
#[path = "groups.rs"]
mod groups;
use serde_yaml_ng::Value;

const NODE: &str = r#"proxies:
  - {name: second, type: trojan, server: 192.0.2.2, port: 443, password: sample}
  - {name: sample, type: trojan, server: 192.0.2.1, port: 443, password: sample}
proxy-groups:
  - {name: upstream, type: select, proxies: [second, sample, DIRECT]}
dns:
  enable: true
  enhanced-mode: fake-ip
  nameserver: [127.0.0.1]
rules:
  - DOMAIN,provider.test,REJECT
  - MATCH,upstream
"#;

fn fixture(preset: &str, clash: bool) -> Value {
    let yaml = if clash {
        transform_clash_yaml(NODE, "rule", "sample", preset).unwrap()
    } else {
        build_v2ray_config("rule", "sample", preset)
    };
    let custom = "DOMAIN,override.test,REJECT";
    let mut cfg: Value = serde_yaml_ng::from_str(&inject_custom_rules(&yaml, custom)).unwrap();
    assert_eq!(cfg["rules"][0], custom);
    assert_eq!(cfg["tun"]["enable"], true);
    let root = cfg.as_mapping_mut().unwrap();
    root.remove("external-ui-url");
    root.remove("external-ui");
    // Preserve the actual rules and order, replacing only remote list sources.
    if let Some(providers) = root.get_mut("rule-providers") {
        for (_, provider) in providers.as_mapping_mut().unwrap() {
            let item = provider.as_mapping_mut().unwrap();
            item.remove("url");
            item.remove("interval");
            item.insert("type".into(), "file".into());
            let file = match (item["behavior"].as_str(), item["format"].as_str()) {
                (Some("classical"), Some("yaml")) => "classical.yaml",
                (Some("domain"), Some("mrs")) => "domain.mrs",
                (Some("ipcidr"), Some("mrs")) => "ipcidr.mrs",
                other => panic!("missing local fixture for {other:?}"),
            };
            item.insert("path".into(), format!("./{file}").into());
        }
    }
    cfg
}

#[test]
fn preset_matrix() {
    assert_eq!(fixture("provider", false), fixture("smart-ru", false));
    assert_eq!(
        fixture("provider", true)["rules"][1],
        "DOMAIN,provider.test,REJECT"
    );
    for clash in [true, false] {
        for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
            let cfg = fixture(preset, clash);
            let rules = cfg["rules"].as_sequence().unwrap();
            assert!(rules
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("MATCH,"));
        }
    }
}

#[test]
#[ignore = "export synthetic configs for experiments/meow/compare.py"]
fn export_configs() {
    let root = PathBuf::from(env::var_os("MEOW_FIXTURES").unwrap());
    fs::create_dir(&root).unwrap();
    for (kind, clash) in [("clash", true), ("base64", false)] {
        for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
            let cfg = fixture(preset, clash);
            let file = root.join(format!("{kind}-{preset}.yaml"));
            fs::write(
                file.with_extension("json"),
                serde_json::to_vec(&cfg).unwrap(),
            )
            .unwrap();
            fs::write(file, serde_yaml_ng::to_string(&cfg).unwrap()).unwrap();
            if !clash || preset != "provider" {
                let adapted = groups::adapt(cfg.clone()).unwrap();
                assert_eq!(cfg["rules"], adapted["rules"]);
                let file = root.join(format!("adapted-{kind}-{preset}.yaml"));
                fs::write(file, serde_yaml_ng::to_string(&adapted).unwrap()).unwrap();
                fs::write(
                    root.join(format!("adapted-{kind}-{preset}.json")),
                    serde_json::to_vec(&adapted).unwrap(),
                )
                .unwrap();
                if clash {
                    let mut next = cfg;
                    next["proxies"][0]["name"] = "third".into();
                    let next = groups::adapt(next).unwrap();
                    fs::write(
                        root.join(format!("updated-{preset}.json")),
                        serde_json::to_vec(&next).unwrap(),
                    )
                    .unwrap();
                }
            }
        }
    }
    let mut provider = fixture("provider", true);
    let selector = provider["proxy-groups"][0].as_mapping_mut().unwrap();
    selector.remove("proxies");
    selector.insert("include-all".into(), true.into());
    for (name, value) in [
        ("inclusive", provider.clone()),
        (
            "adapted-inclusive",
            groups::adapt(provider.clone()).unwrap(),
        ),
        ("updated-inclusive", {
            provider["proxies"][0]["name"] = "third".into();
            groups::adapt(provider).unwrap()
        }),
    ] {
        fs::write(
            root.join(format!("{name}-provider.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }
    let mut bad = fixture("custom", true);
    bad["rules"][0] = "INVALID-RULE,override.test,REJECT".into();
    fs::write(
        root.join("invalid.yaml"),
        serde_yaml_ng::to_string(&bad).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore = "export smart-ru with upstream list URLs for experiments/meowz/smart_ru_ab.py"]
fn export_full_smart_ru() {
    let root = PathBuf::from(env::var_os("MEOW_FIXTURES").unwrap());
    let rules = fs::read_to_string(env::var_os("MEOW_AB_RULES").unwrap()).unwrap();
    let yaml = transform_clash_yaml(NODE, "rule", "", "smart-ru").unwrap();
    let mut cfg: Value = serde_yaml_ng::from_str(&inject_custom_rules(&yaml, &rules)).unwrap();
    cfg["proxies"]
        .as_sequence_mut()
        .unwrap()
        .retain(|proxy| proxy["name"] == "sample");
    let adapted = groups::adapt(cfg.clone()).unwrap();
    assert_eq!(cfg["rules"], adapted["rules"]);
    fs::create_dir(&root).unwrap();
    for (name, value) in [("mihomo", cfg), ("meowz", adapted)] {
        fs::write(
            root.join(format!("{name}.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn explicit_members_preserve_priority() {
    let cfg = fixture("smart-ru", true);
    let out = groups::adapt(cfg.clone()).unwrap();
    let groups = &out["proxy-groups"];
    assert_eq!(groups[0]["proxies"][0], groups[1]["name"]);
    assert_eq!(groups[0]["proxies"][1], "DIRECT");
    assert_eq!(groups[0]["proxies"][2], "sample");
    assert_eq!(groups[1]["proxies"][1], "second");
    assert_eq!(groups[2], cfg["proxy-groups"][2]);
    assert_eq!(out["rules"], cfg["rules"]);
    let file = groups::adapt(fixture("custom", false)).unwrap();
    assert_eq!(file["proxy-groups"][1]["use"][0], "sub");
    let mut bad = cfg;
    for name in ["DIRECT", "sample", "", "Зарубежные сайты"] {
        bad["proxies"][0]["name"] = name.into();
        assert!(groups::adapt(bad.clone()).is_err());
    }
    bad["proxies"] = Value::Sequence(vec![]);
    assert!(groups::adapt(bad).is_err());
}

#[test]
fn filtered_provider_is_unsupported() {
    let mut provider = fixture("provider", true);
    provider["proxy-groups"][0]["include-all"] = true.into();
    provider["proxy-groups"][0]["filter"] = "^sample$".into();
    assert!(groups::adapt(provider).is_err());
}
