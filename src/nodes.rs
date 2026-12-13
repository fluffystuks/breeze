//! Keep the complete, validated subscription on disk. Only the small JSON index
//! in the first comment of the active YAML is needed when building the menu.
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_yaml_ng::Value;

use crate::api::{api_get, api_request, percent_encode, reload_mihomo};
use crate::config::{save_config, update_lock};
use crate::paths::Paths;

const HEADER: &str = "# mihomo-lite lazy ";
const AUTO: &str = "⚡ Авто (лучший пинг)";
type Choices = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
struct Index {
    choices: Choices,
    names: Vec<String>,
    digest: String,
}

fn digest(text: &str) -> String {
    use ring::digest::{digest, SHA256};
    digest(&SHA256, text.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn index(paths: &Paths) -> Result<Option<Index>, String> {
    let file = fs::File::open(paths.config_yaml()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(file)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    line.strip_prefix(HEADER)
        .map(|s| serde_json::from_str(s).map_err(|_| "Повреждён индекс серверов".to_owned()))
        .transpose()
}

pub fn extend(paths: &Paths, group: &str, nodes: &mut Vec<String>) -> bool {
    if let Ok(Some(idx)) = index(paths) {
        if idx.choices.contains_key(group) {
            let loaded: HashSet<_> = nodes.iter().cloned().collect();
            nodes.extend(idx.names.into_iter().filter(|n| !loaded.contains(n)));
            return true;
        }
    }
    false
}

fn compact(full: &str, choices: Choices) -> Result<String, String> {
    let mut doc: Value = serde_yaml_ng::from_str(full).map_err(|_| "Некорректный YAML")?;
    doc.apply_merge().map_err(|_| "Некорректные YAML-ссылки")?;
    let root = doc.as_mapping_mut().ok_or("Нет конфигурации")?;
    let groups = root
        .get("proxy-groups")
        .and_then(Value::as_sequence)
        .ok_or("Нет групп")?;
    let selectors: HashSet<_> = groups
        .iter()
        .filter(|g| g["type"] == "select" && g["include-all"] == true)
        .filter_map(|g| g["name"].as_str())
        .collect();
    if selectors.is_empty()
        || selectors.len() != choices.len()
        || !choices.keys().all(|k| selectors.contains(k.as_str()))
    {
        return Err("Изменились группы серверов".into());
    }
    let proxies = root
        .get("proxies")
        .and_then(Value::as_sequence)
        .ok_or("Нужна Clash-подписка с разделом proxies")?;
    let names = proxies
        .iter()
        .map(|p| {
            p["name"]
                .as_str()
                .map(str::to_owned)
                .ok_or("У сервера нет имени")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut keep = HashSet::new();
    for (group, node) in &choices {
        if node == AUTO {
            return Err(
                "Для автоопределения нужен полный список. Сначала выберите конкретный сервер"
                    .into(),
            );
        }
        let fixed = groups
            .iter()
            .find(|g| g["name"].as_str() == Some(group))
            .and_then(|g| g["proxies"].as_sequence());
        if fixed.is_some_and(|v| v.iter().any(|n| n.as_str() == Some(node))) {
            continue;
        }
        let mut current = node.as_str();
        while keep.insert(current) {
            let pos = names
                .iter()
                .position(|name| name == current)
                .ok_or("Для выбранного варианта провайдера нужен полный список")?;
            let Some(next) = proxies[pos]["dialer-proxy"].as_str() else {
                break;
            };
            if next.is_empty() || next == "DIRECT" {
                break;
            }
            current = next;
        }
    }
    if keep.is_empty() {
        return Err("Сначала выберите сервер через vpn use".into());
    }
    let selected = proxies
        .iter()
        .filter(|p| keep.contains(p["name"].as_str().unwrap_or_default()))
        .cloned()
        .collect();
    root.insert("proxies".into(), Value::Sequence(selected));
    root.remove("proxy-providers");
    root.remove("x-anchors");
    let idx = Index {
        choices,
        names,
        digest: digest(full),
    };
    let meta = serde_json::to_string(&idx).map_err(|e| e.to_string())?;
    let yaml = serde_yaml_ng::to_string(root).map_err(|_| "Ошибка сборки YAML")?;
    Ok(format!("{HEADER}{meta}\n{yaml}"))
}

// Stage the catalogue with the same transaction as the subscription.
pub fn refresh(
    paths: &Paths,
    full: &str,
    preset: &str,
    files: &mut Vec<(PathBuf, String)>,
) -> Option<String> {
    if !paths.config_yaml().exists() {
        return None;
    }
    let idx = index(paths).ok()??;
    if preset != "provider" {
        match compact(full, idx.choices) {
            Ok(active) => {
                files.push((paths.full_config(), full.to_owned()));
                return Some(active);
            }
            Err(e) => eprintln!("{e}. Загружаю полный список."),
        }
    }
    files.push((paths.full_config(), String::new()));
    None
}

fn select(paths: &Paths, group: &str, name: &str) -> Result<(), String> {
    let path = format!("/proxies/{}", percent_encode(group));
    api_request(paths, "PUT", &path, Some(&json!({"name":name})), 4).map(|_| ())
}

fn live_choices(paths: &Paths) -> Result<Choices, String> {
    let data = api_get(paths, "/proxies", 4)?;
    let map = data["proxies"].as_object().ok_or("Нет данных о группах")?;
    Ok(["Зарубежные сайты", "PROXY", "AI"]
        .into_iter()
        .filter_map(|key| {
            let info = map.get(key)?;
            if info["type"] != "Selector" {
                return None;
            }
            Some((key.to_owned(), info["now"].as_str()?.to_owned()))
        })
        .collect())
}

enum Action<'a> {
    Lazy,
    All,
    Switch(&'a str, &'a str),
}

fn change(paths: &Paths, action: Action<'_>) -> Result<(), String> {
    let _lock = update_lock(paths)?;
    let idx = index(paths)?;
    if let Action::Switch(group, name) = action {
        if !idx.as_ref().is_some_and(|i| i.choices.contains_key(group)) {
            return select(paths, group, name);
        }
    }
    if matches!(action, Action::All) && idx.is_none() {
        return Ok(());
    }
    if matches!(action, Action::Lazy) && crate::presets::get_preset(paths) == "provider" {
        return Err("Режим lazy недоступен для произвольных групп provider".into());
    }
    let old = fs::read_to_string(paths.config_yaml()).map_err(|e| e.to_string())?;
    let full = if let Some(i) = &idx {
        let text = fs::read_to_string(paths.full_config()).map_err(|e| e.to_string())?;
        if digest(&text) != i.digest {
            return Err("Каталог не соответствует конфигу. Выполните vpn update".into());
        }
        text
    } else {
        old.clone()
    };
    let before = live_choices(paths)?;
    let mut choices = before.clone();
    if let Action::Switch(group, name) = action {
        if choices.get(group).is_some_and(|old| old == name) {
            return Ok(());
        }
        choices.insert(group.into(), name.into());
    }
    let active = match action {
        Action::All => full.clone(),
        Action::Switch(_, _) if choices.values().any(|v| v == AUTO) => full.clone(),
        Action::Switch(_, _)
            if !choices
                .values()
                .any(|v| idx.as_ref().is_some_and(|i| i.names.contains(v))) =>
        {
            full.clone()
        }
        _ => compact(&full, choices.clone())?,
    };
    let mode = api_get(paths, "/configs", 3)?["mode"]
        .as_str()
        .ok_or("Не удалось определить режим")?
        .to_owned();
    crate::config::validate_config(paths, &active, None, std::time::Instant::now(), Some(5))?;
    let mut files = Vec::new();
    if idx.is_none() {
        files.push((paths.full_config(), full));
    }
    files.push((paths.config_yaml(), active.clone()));
    save_config(paths, files)?;
    let apply = |wanted: &Choices| -> Result<(), String> {
        if !reload_mihomo(paths, None) {
            return Err("Не удалось загрузить список в ядро".into());
        }
        if api_get(paths, "/configs", 3)?["mode"] != mode {
            api_request(paths, "PATCH", "/configs", Some(&json!({"mode":mode})), 4)?;
        }
        let current = live_choices(paths)?;
        for (group, node) in wanted {
            if current.get(group) != Some(node) {
                select(paths, group, node)?;
            }
        }
        Ok(())
    };
    if let Err(e) = apply(&choices) {
        save_config(paths, vec![(paths.config_yaml(), old)])?;
        if apply(&before).is_err() {
            return Err(format!("{e}. Конфиг восстановлен, проверьте vpn status"));
        }
        return Err(e);
    }
    if !active.starts_with(HEADER) {
        let _ = fs::remove_file(paths.full_config());
    }
    Ok(())
}

pub fn switch(paths: &Paths, group: &str, name: &str) -> Result<(), String> {
    change(paths, Action::Switch(group, name))?;
    let _ = api_request(paths, "DELETE", "/connections", None, 2);
    Ok(())
}

pub fn cmd_nodes(paths: &Paths, arg: &str) -> i32 {
    let result = match arg {
        "lazy" => change(paths, Action::Lazy),
        "all" => change(paths, Action::All),
        "" | "status" => Ok(()),
        _ => Err("Использование: vpn nodes [lazy|all|status]".into()),
    };
    match result.and_then(|_| index(paths)) {
        Ok(Some(i)) => println!("Серверы: lazy, в каталоге {}", i.names.len()),
        Ok(None) => println!("Серверы: полный список"),
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    const FULL: &str = r#"
proxies:
- {name: First, type: socks5, server: 127.0.0.1, port: 11001}
- {name: Second, type: socks5, server: 127.0.0.1, port: 11002}
- {name: Hop, type: socks5, server: 127.0.0.1, port: 11003, dialer-proxy: First}
proxy-providers:
  copy:
    type: inline
    payload: [{name: Extra, type: socks5, server: 127.0.0.1, port: 11004}]
proxy-groups:
- {name: Зарубежные сайты, type: select, proxies: [DIRECT], include-all: true}
- {name: AI, type: select, proxies: [Зарубежные сайты, DIRECT], include-all: true}
sniffer: {enable: true}
rules: [ 'MATCH,Зарубежные сайты' ]
"#;
    fn choices(node: &str, ai: &str) -> Choices {
        [
            ("Зарубежные сайты".to_owned(), node.to_owned()),
            ("AI".to_owned(), ai.to_owned()),
        ]
        .into()
    }
    #[test]
    fn keeps_separate_selections_and_dependencies() {
        let active = compact(FULL, choices("Hop", "Second")).unwrap();
        let data: Value = serde_yaml_ng::from_str(&active).unwrap();
        assert_eq!(data["proxies"].as_sequence().unwrap().len(), 3);
        assert!(data.get("proxy-providers").is_none());
        assert_eq!(data["sniffer"]["enable"], true);
        assert_eq!(data["rules"][0], "MATCH,Зарубежные сайты");
        assert!(compact(FULL, choices("Extra", "DIRECT")).is_err());
        assert!(compact(FULL, choices(AUTO, "DIRECT")).is_err());
    }
    #[test]
    fn catalogue_survives_refresh_and_missing_selection_restores_all() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: PathBuf::new(),
        };
        let active = compact(FULL, choices("Second", "Зарубежные сайты")).unwrap();
        let data: Value = serde_yaml_ng::from_str(&active).unwrap();
        assert_eq!(data["proxies"].as_sequence().unwrap().len(), 1);
        fs::write(paths.config_yaml(), active).unwrap();
        let mut nodes = vec!["DIRECT".into(), "Second".into()];
        extend(&paths, "Зарубежные сайты", &mut nodes);
        assert_eq!(nodes, ["DIRECT", "Second", "First", "Hop"]);
        extend(&paths, "Telegram", &mut nodes);
        assert_eq!(nodes.len(), 4);
        let mut files = vec![];
        let new = FULL.replace("11002", "11005");
        let updated = refresh(&paths, &new, "smart-ru-lite", &mut files).unwrap();
        assert!(updated.contains("11005"));
        assert_eq!(files, vec![(paths.full_config(), new)]);
        assert!(refresh(
            &paths,
            &FULL.replace("Second", "Retired"),
            "smart-ru-lite",
            &mut vec![]
        )
        .is_none());
        assert!(refresh(&paths, FULL, "provider", &mut vec![]).is_none());
    }
}
