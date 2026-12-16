//! Convert a complete mihomo configuration in memory. Never edit the original.
use serde_yaml_ng::Value;
use std::collections::HashSet;

pub(crate) fn adapt_profile(paths: &crate::paths::Paths, yaml: &str) -> Result<String, &'static str> {
    if cfg!(windows) {
        match std::fs::read_to_string(paths.cfg_dir.join("meowz-muxcool.txt")) {
            Ok(names) => return adapt_selected(yaml, names.trim_start_matches('\u{feff}')),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("не удалось прочитать meowz-muxcool.txt"),
        }
    }
    adapt(yaml)
}

pub(crate) fn adapt(yaml: &str) -> Result<String, &'static str> {
    adapt_selected(yaml, "")
}

fn adapt_selected(yaml: &str, names: &str) -> Result<String, &'static str> {
    // Parser diagnostics may contain subscription credentials.
    let cfg = serde_yaml_ng::from_str(yaml).map_err(|_| "некорректный YAML")?;
    let mut adapted = expand_groups(cfg)?;
    let selected: HashSet<_> = names
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !selected.is_empty() {
        apply_muxcool(adapted.get_mut("proxies"), &selected);
        if let Some(providers) = adapted.get_mut("proxy-providers").and_then(Value::as_mapping_mut) {
            for (_, provider) in providers.iter_mut() {
                apply_muxcool(provider.get_mut("payload"), &selected);
            }
        }
    }
    // MeowZ runs in a child directory of the mihomo profile.
    if adapted["external-ui"] == "ui" {
        adapted["external-ui"] = "../ui".into();
    }
    serde_yaml_ng::to_string(&adapted).map_err(|_| "ошибка сериализации YAML")
}

fn apply_muxcool(nodes: Option<&mut Value>, selected: &HashSet<&str>) {
    let Some(nodes) = nodes.and_then(Value::as_sequence_mut) else {
        return;
    };
    for node in nodes {
        if node["type"] != "vless"
            || node["packet-encoding"] != "xudp"
            || !node["name"].as_str().is_some_and(|name| selected.contains(name))
        {
            continue;
        }
        if let Some(smux) = node.get_mut("smux") {
            if smux["enabled"].as_bool() == Some(true) && smux["protocol"] == "smux" {
                smux["protocol"] = "muxcool".into();
                smux["padding"] = Value::Bool(false);
            }
        }
    }
}

fn expand_groups(mut cfg: Value) -> Result<Value, &'static str> {
    let groups = cfg["proxy-groups"]
        .as_sequence()
        .ok_or("ожидается список proxy-groups")?;
    if groups.is_empty() {
        return Err("нет групп прокси");
    }
    let mut reserved = HashSet::from(["DIRECT", "REJECT", "GLOBAL", "PASS", "REJECT-DROP"]);
    for group in groups {
        let name = group["name"].as_str().ok_or("группа без имени")?;
        if name.trim().is_empty() || !reserved.insert(name) {
            return Err("пустое, повторяющееся или зарезервированное имя группы");
        }
    }

    let mut names = Vec::new();
    if let Some(nodes) = cfg.get("proxies") {
        for node in nodes.as_sequence().ok_or("ожидается список proxies")? {
            let name = node["name"].as_str().ok_or("прокси без имени")?;
            if name.trim().is_empty() || !reserved.insert(name) {
                return Err("пустое или конфликтующее имя прокси");
            }
            names.push(name.to_owned());
        }
    }
    // mihomo 1.19.35 appends static nodes in name order after explicit members.
    names.sort();
    let mut providers = Vec::new();
    if let Some(map) = cfg.get("proxy-providers") {
        for (name, spec) in map
            .as_mapping()
            .ok_or("ожидается словарь proxy-providers")?
        {
            let name = name.as_str().ok_or("некорректное имя провайдера")?;
            if name.trim().is_empty() || !spec.is_mapping() {
                return Err("некорректный провайдер прокси");
            }
            providers.push(name.to_owned());
        }
        providers.sort();
    }
    if names.is_empty() && providers.is_empty() {
        return Err("нет источников прокси");
    }

    for group in cfg["proxy-groups"].as_sequence_mut().unwrap() {
        let map = group.as_mapping_mut().ok_or("некорректная группа")?;
        if map.contains_key("include-all-proxies") || map.contains_key("include-all-providers") {
            return Err("раздельные include-all-proxies и include-all-providers не поддерживаются");
        }
        match map.get("include-all").map(Value::as_bool) {
            None | Some(Some(false)) => continue,
            Some(None) => return Err("include-all должен быть true или false"),
            Some(Some(true)) => {}
        }
        if !matches!(
            map.get("type").and_then(Value::as_str),
            Some("select" | "url-test")
        ) {
            return Err("include-all поддерживается только для select и url-test");
        }
        if ["filter", "exclude-filter", "exclude-type", "use"]
            .iter()
            .any(|k| map.contains_key(*k))
        {
            return Err("include-all с фильтрами или явным use не поддерживается");
        }
        map.remove("include-all");
        if !names.is_empty() || map.contains_key("proxies") {
            let members = map
                .entry("proxies".into())
                .or_insert(Value::Sequence(vec![]));
            let members = members
                .as_sequence_mut()
                .ok_or("ожидается список участников группы")?;
            for member in members.iter() {
                let name = member.as_str().ok_or("некорректный участник группы")?;
                if names.binary_search_by(|n| n.as_str().cmp(name)).is_ok() {
                    return Err("явный участник группы дублирует прокси из include-all");
                }
            }
            members.extend(names.iter().cloned().map(Value::String));
        }
        if !providers.is_empty() {
            map.insert(
                "use".into(),
                Value::Sequence(providers.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    Ok(cfg)
}

#[test]
fn muxcool_only_changes_selected_vless_entries() {
    let yaml = r#"
proxies:
  - &nl {name: NL, type: vless, packet-encoding: xudp, smux: {enabled: true, protocol: smux, padding: true}}
  - {name: NL2, type: vless, packet-encoding: xudp, smux: {enabled: true, protocol: smux}}
proxy-providers:
  pool: {type: inline, payload: [*nl]}
proxy-groups:
  - {name: Discord, type: select, proxies: [NL, NL2]}
rules: ['MATCH,Discord']
dns: {enable: false}
"#;
    let original = adapt(yaml).unwrap();
    let changed = adapt_selected(yaml, "NL\r\n").unwrap();
    let mut expected: Value = serde_yaml_ng::from_str(&original).unwrap();
    let actual: Value = serde_yaml_ng::from_str(&changed).unwrap();
    let mux: Value = serde_yaml_ng::from_str("{enabled: true, protocol: muxcool, padding: false}").unwrap();
    expected["proxies"][0]["smux"] = mux.clone();
    expected["proxy-providers"]["pool"]["payload"][0]["smux"] = mux;
    assert_eq!(actual, expected);
    assert_eq!(adapt_selected(&changed, "NL").unwrap(), changed);
    assert_eq!(adapt_selected(yaml, "other").unwrap(), original);
}
