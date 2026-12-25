use super::profile::{inject_custom_rules, transform_clash_yaml};
use super::*;
use serde_yaml_ng::Value;

// Exercise the same YAML boundary as the client, including serialization.
fn adapt_fixture(cfg: Value) -> Result<Value, &'static str> {
    let yaml = serde_yaml_ng::to_string(&cfg).unwrap();
    let adapted = meowz::adapt(&yaml)?;
    Ok(serde_yaml_ng::from_str(&adapted).unwrap())
}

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
    let custom = "DOMAIN,override.test,REJECT";
    let yaml = build_profile(
        clash.then(|| profile::clash_document(NODE, None).unwrap()),
        "rule",
        "sample",
        preset,
        Some(custom),
    )
    .unwrap();
    let mut cfg: Value = serde_yaml_ng::from_str(&yaml).unwrap();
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
fn tcp_concurrent_survives_profile_generation_and_breeze_adaptation() {
    for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
        let baseline = transform_clash_yaml(NODE, "rule", "sample", preset).unwrap();
        let base: Value = serde_yaml_ng::from_str(&baseline).unwrap();
        assert!(base.get("tcp-concurrent").is_none());
        let breeze = adapt_fixture(base.clone()).unwrap();
        assert!(breeze.get("tcp-concurrent").is_none());
        for enabled in [true, false] {
            let raw = format!("tcp-concurrent: {enabled}\n{NODE}");
            let yaml = transform_clash_yaml(&raw, "rule", "sample", preset).unwrap();
            let mut cfg: Value = serde_yaml_ng::from_str(&yaml).unwrap();
            let mut adapted = adapt_fixture(cfg.clone()).unwrap();
            for (profile, expected) in [(&mut cfg, &base), (&mut adapted, &breeze)] {
                assert_eq!(profile.as_mapping_mut().unwrap().remove("tcp-concurrent"), Some(enabled.into()));
                assert_eq!(profile, expected, "{preset}");
            }
        }
    }
}

#[test]
fn preset_matrix() {
    assert_eq!(fixture("provider", false), fixture("smart-ru", false));
    assert_eq!(
        fixture("provider", true)["rules"][if cfg!(windows) { 4 } else { 1 }],
        "DOMAIN,provider.test,REJECT"
    );
    for clash in [true, false] {
        for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
            let cfg = fixture(preset, clash);
            let adapted = adapt_fixture(cfg.clone()).unwrap();
            for key in ["rules", "rule-providers", "dns"] {
                assert_eq!(cfg[key], adapted[key], "{preset}: {key}");
            }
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
#[ignore = "export synthetic configs for routing comparisons"]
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
            let adapted = adapt_fixture(cfg.clone()).unwrap();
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
                let next = adapt_fixture(next).unwrap();
                fs::write(
                    root.join(format!("updated-{preset}.json")),
                    serde_json::to_vec(&next).unwrap(),
                )
                .unwrap();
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
            adapt_fixture(provider.clone()).unwrap(),
        ),
        ("updated-inclusive", {
            provider["proxies"][0]["name"] = "third".into();
            adapt_fixture(provider).unwrap()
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
#[ignore = "export smart-ru with upstream list URLs for core comparisons"]
fn export_full_smart_ru() {
    let root = PathBuf::from(env::var_os("MEOW_FIXTURES").unwrap());
    let rules = fs::read_to_string(env::var_os("MEOW_AB_RULES").unwrap()).unwrap();
    let preset = env::var("MEOW_AB_PRESET").unwrap_or_else(|_| "smart-ru".into());
    assert!(matches!(preset.as_str(), "smart-ru" | "smart-ru-lite"));
    let yaml = transform_clash_yaml(NODE, "rule", "", &preset).unwrap();
    let mut cfg: Value = serde_yaml_ng::from_str(&inject_custom_rules(yaml, &rules, false)).unwrap();
    cfg["proxies"]
        .as_sequence_mut()
        .unwrap()
        .retain(|proxy| proxy["name"] == "sample");
    let adapted = adapt_fixture(cfg.clone()).unwrap();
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
    let out = adapt_fixture(cfg.clone()).unwrap();
    let groups = &out["proxy-groups"];
    assert_eq!(groups[0]["proxies"][0], groups[1]["name"]);
    assert_eq!(groups[0]["proxies"][1], "DIRECT");
    assert_eq!(groups[0]["proxies"][2], "sample");
    assert_eq!(groups[1]["proxies"][1], "second");
    assert_eq!(groups[2], cfg["proxy-groups"][2]);
    assert_eq!(out["rules"], cfg["rules"]);
    let file = adapt_fixture(fixture("custom", false)).unwrap();
    assert_eq!(file["proxy-groups"][1]["use"][0], "sub");
    let mut bad = cfg;
    for name in ["DIRECT", "sample", "", "Зарубежные сайты"] {
        bad["proxies"][0]["name"] = name.into();
        assert!(adapt_fixture(bad.clone()).is_err());
    }
    bad["proxies"] = Value::Sequence(vec![]);
    assert!(adapt_fixture(bad).is_err());
}

#[test]
fn filtered_provider_is_unsupported() {
    let mut provider = fixture("provider", true);
    provider["proxy-groups"][0]["include-all"] = true.into();
    provider["proxy-groups"][0]["filter"] = "^sample$".into();
    assert!(adapt_fixture(provider).is_err());
}

#[test]
fn adapter_shares_dashboard_and_preserves_return_to_mihomo() {
    for source in [Some(NODE), None] {
        for preset in ["smart-ru", "smart-ru-lite", "custom", "provider"] {
            let build = || {
                build_profile(
                    source.map(|s| profile::clash_document(s, None).unwrap()),
                    "rule",
                    "sample",
                    preset,
                    Some("DOMAIN,override.test,REJECT"),
                )
                .unwrap()
            };
            let original = build();
            let mut reference: Value = serde_yaml_ng::from_str(&original).unwrap();
            let adapted = meowz::adapt(&original).unwrap();
            let candidate: Value = serde_yaml_ng::from_str(&adapted).unwrap();
            assert_eq!(candidate["rules"][0], "DOMAIN,override.test,REJECT");
            for (before, after) in reference["proxy-groups"]
                .as_sequence_mut()
                .unwrap()
                .iter_mut()
                .zip(candidate["proxy-groups"].as_sequence().unwrap())
            {
                if before["include-all"] == true {
                    let group = before.as_mapping_mut().unwrap();
                    group.remove("include-all");
                    if source.is_some() {
                        let members = group
                            .entry("proxies".into())
                            .or_insert(Value::Sequence(vec![]));
                        members
                            .as_sequence_mut()
                            .unwrap()
                            .extend([Value::from("sample"), Value::from("second")]);
                    } else {
                        group.insert("use".into(), Value::Sequence(vec![Value::from("sub")]));
                    }
                }
                assert_eq!(before, after);
            }
            assert_eq!(reference["external-ui"], "ui");
            reference["external-ui"] = "../ui".into();
            assert_eq!(reference, candidate);
            assert_eq!(meowz::adapt(&adapted).unwrap(), adapted);
            assert_eq!(build(), original);
        }
    }
}

#[test]
fn ambiguous_expansion_is_rejected() {
    let cfg = fixture("smart-ru", true);
    for (field, value) in [
        ("type", Value::from("fallback")),
        ("include-all", Value::from("true")),
        ("include-all-providers", true.into()),
        ("include-all-proxies", true.into()),
        ("exclude-filter", Value::from("sample")),
        ("exclude-type", Value::from("trojan")),
        ("use", Value::Sequence(vec![])),
        ("proxies", Value::Sequence(vec![Value::from("sample")])),
        ("name", cfg["proxy-groups"][1]["name"].clone()),
    ] {
        let mut bad = cfg.clone();
        bad["proxy-groups"][0][field] = value;
        assert!(adapt_fixture(bad).is_err(), "{field}");
    }
}
