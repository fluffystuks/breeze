use serde_yaml_ng::Value;
use std::collections::HashSet;

// Tested only with generated groups and a plain static provider selector.
pub(super) fn adapt(mut cfg: Value) -> Result<Value, &'static str> {
    let mut names = Vec::new();
    let mut reserved = HashSet::from(["DIRECT", "REJECT", "GLOBAL", "PASS", "REJECT-DROP"]);
    for group in cfg["proxy-groups"].as_sequence().ok_or("missing groups")? {
        reserved.insert(group["name"].as_str().ok_or("unnamed group")?);
    }
    if let Some(nodes) = cfg.get("proxies") {
        for node in nodes.as_sequence().ok_or("invalid proxies")? {
            let name = node["name"].as_str().ok_or("unnamed proxy")?;
            if name.trim().is_empty() || !reserved.insert(name) {
                return Err("invalid or conflicting proxy name");
            }
            names.push(Value::from(name));
        }
    }
    // mihomo v1.19.35 expands static include-all in name order.
    names.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    let mut providers = vec![];
    if let Some(map) = cfg.get("proxy-providers") {
        for (name, _) in map.as_mapping().ok_or("invalid providers")? {
            providers.push(name.as_str().ok_or("invalid provider name")?.to_owned());
        }
        providers.sort();
    }
    if names.is_empty() && providers.is_empty() {
        return Err("no proxy sources");
    }
    for group in cfg["proxy-groups"].as_sequence_mut().unwrap() {
        if group["include-all"] != true {
            continue;
        }
        let map = group.as_mapping_mut().ok_or("invalid group")?;
        if ["filter", "exclude-filter", "exclude-type", "use"]
            .iter()
            .any(|k| map.contains_key(*k))
        {
            return Err("unsupported selector");
        }
        map.remove("include-all");
        if !names.is_empty() {
            let members = map
                .entry("proxies".into())
                .or_insert(Value::Sequence(vec![]));
            members
                .as_sequence_mut()
                .ok_or("invalid members")?
                .extend(names.iter().cloned());
        }
        if !providers.is_empty() {
            map.insert(
                "use".into(),
                Value::Sequence(providers.iter().cloned().map(Value::from).collect()),
            );
        }
    }
    Ok(cfg)
}
