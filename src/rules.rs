use std::env;
use std::fs;
use std::net::Ipv4Addr;
use std::process::Command;

use crate::api::reload_mihomo;
use crate::config::update_cfg;
use crate::paths::{write_utf8_file, Paths};
use crate::presets::cfg_has_group;
use crate::system::{is_mihomo_running, mihomo_ram_mb};

const RAW_RULE_PREFIXES: &[&str] = &[
    "DOMAIN,",
    "DOMAIN-SUFFIX,",
    "DOMAIN-KEYWORD,",
    "DOMAIN-REGEX,",
    "IP-CIDR,",
    "IP-CIDR6,",
    "SRC-IP-CIDR,",
    "GEOIP,",
    "GEOSITE,",
    "PROCESS-NAME,",
    "PROCESS-NAME-REGEX,",
    "DST-PORT,",
    "SRC-PORT,",
    "RULE-SET,",
    "MATCH,",
    "AND,",
    "OR,",
    "NOT,",
];

pub fn resolve_rule(paths: &Paths, arg1: &str, arg2: Option<&str>) -> Option<String> {
    if arg1.contains('\n') || arg1.contains('\r') {
        return None;
    }
    if let Some(a2) = arg2 {
        if a2.contains('\n') || a2.contains('\r') {
            return None;
        }
    }

    // Raw Clash rule
    if arg2.is_none() || arg2 == Some("") {
        if RAW_RULE_PREFIXES.iter().any(|p| arg1.starts_with(p))
            && !arg1.contains(';')
            && !arg1.contains('#')
        {
            return Some(arg1.to_string());
        }
        return None;
    }

    let arg2 = arg2.unwrap();
    let main_group = if cfg_has_group(paths, "Зарубежные сайты") {
        "Зарубежные сайты"
    } else {
        "PROXY"
    };

    let target = match arg1.to_lowercase().as_str() {
        "direct" | "dir" | "ru" => "DIRECT",
        "vpn" | "proxy" => main_group,
        "block" | "reject" | "ads" => "REJECT",
        "youtube" | "yt" => {
            if cfg_has_group(paths, "📺 YouTube") {
                "📺 YouTube"
            } else {
                main_group
            }
        }
        "discord" | "ds" => {
            if cfg_has_group(paths, "Discord") {
                "Discord"
            } else {
                main_group
            }
        }
        "telegram" | "tg" => {
            if cfg_has_group(paths, "Telegram") {
                "Telegram"
            } else {
                main_group
            }
        }
        "ai" => {
            if cfg_has_group(paths, "AI") {
                "AI"
            } else {
                main_group
            }
        }
        "games" | "game" => {
            if cfg_has_group(paths, "🎮 Игры") {
                "🎮 Игры"
            } else {
                main_group
            }
        }
        "torrent" => {
            if cfg_has_group(paths, "🧲 Торрент") {
                "🧲 Торрент"
            } else {
                "DIRECT"
            }
        }
        _ => {
            if arg1.contains(',') || arg1.contains(';') || arg1.contains('#') {
                return None;
            }
            arg1
        }
    };

    // Check IPv4 / CIDR first
    if let Some(cidr) = parse_ipv4_or_cidr(arg2) {
        return Some(format!("IP-CIDR,{cidr},{target},no-resolve"));
    }

    // Clean URL if user pasted https://example.com/path
    let mut val = arg2
        .strip_prefix("http://")
        .or_else(|| arg2.strip_prefix("https://"))
        .unwrap_or(arg2);
    if let Some(idx) = val.find('/') {
        val = &val[..idx];
    }
    if let Some(idx) = val.find(':') {
        val = &val[..idx];
    }
    val = val.trim_start_matches('.');

    if let Some(cidr) = parse_ipv4_or_cidr(val) {
        return Some(format!("IP-CIDR,{cidr},{target},no-resolve"));
    }

    let ascii_val = if !val.is_ascii() {
        idna::domain_to_ascii(val).unwrap_or_else(|_| val.to_string())
    } else {
        val.to_string()
    };

    // Domain check
    if ascii_val.contains('.') {
        if is_valid_domain(&ascii_val) {
            return Some(format!("DOMAIN-SUFFIX,{ascii_val},{target}"));
        }
        return None;
    }

    // Keyword check
    if (2..=64).contains(&ascii_val.len())
        && ascii_val
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Some(format!("DOMAIN-KEYWORD,{ascii_val},{target}"));
    }

    None
}

fn parse_ipv4_or_cidr(s: &str) -> Option<String> {
    if let Some((ip_part, prefix_part)) = s.split_once('/') {
        let ip: Ipv4Addr = ip_part.parse().ok()?;
        let prefix: u8 = prefix_part.parse().ok()?;
        if prefix <= 32 {
            return Some(format!("{ip}/{prefix}"));
        }
        return None;
    }
    let ip: Ipv4Addr = s.parse().ok()?;
    Some(format!("{ip}/32"))
}

fn is_valid_domain(s: &str) -> bool {
    let labels: Vec<&str> = s.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for (i, label) in labels.iter().enumerate() {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if i == labels.len() - 1 && label.len() < 2 {
            return false;
        }
        let bytes = label.as_bytes();
        if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return false;
        }
    }
    true
}

pub fn cmd_rule(paths: &Paths, args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    let rf = paths.custom_rules();

    match sub {
        "add" => {
            let Some(arg1) = args.get(1) else {
                println!("Примеры:");
                println!("  vpn rule add direct sberbank.ru");
                println!("  vpn rule add vpn chatgpt.com");
                println!("  vpn rule add block ads.example.com");
                println!("  vpn rule add \"DOMAIN-SUFFIX,example.com,DIRECT\"");
                return 1;
            };
            let arg2 = args.get(2).map(|s| s.as_str());
            let Some(resolved) = resolve_rule(paths, arg1, arg2) else {
                eprintln!("Ошибка: некорректный домен, IP/CIDR или формат правила.");
                eprintln!("Примеры: vpn rule add direct sberbank.ru | vpn rule add vpn 1.2.3.4");
                return 1;
            };

            let old_content = fs::read_to_string(&rf).ok();
            let mut new_content = old_content.clone().unwrap_or_default();
            if !new_content.is_empty() && !new_content.ends_with('\n') {
                new_content.push('\n');
            }
            new_content.push_str(&resolved);
            new_content.push('\n');

            if let Err(e) = write_utf8_file(&rf, &new_content) {
                eprintln!("Ошибка записи {}: {e}", rf.display());
                return 1;
            }

            println!("Проверяю правило: {resolved}");
            if let Err(e) = update_cfg(paths, None, None, None) {
                eprintln!("{e}");
                match old_content {
                    Some(old) => {
                        let _ = write_utf8_file(&rf, &old);
                    }
                    None => {
                        let _ = fs::remove_file(&rf);
                    }
                }
                eprintln!("Правило откачено из {}", rf.display());
                return 1;
            }
            println!("Правило добавлено: {resolved}");
            if is_mihomo_running() && !reload_mihomo(paths, mihomo_ram_mb()) {
                return 1;
            }
            0
        }
        "rm" | "remove" | "del" => {
            let Some(target) = args.get(1) else {
                eprintln!("Использование: vpn rule rm <номер_строки|подстрока>");
                return 1;
            };
            let Ok(content) = fs::read_to_string(&rf) else {
                eprintln!("Кастомных правил нет ({})", rf.display());
                return 1;
            };
            let lines: Vec<&str> = content.lines().collect();
            let filtered: Vec<&str> = if let Ok(num) = target.parse::<usize>() {
                lines
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i + 1 != num)
                    .map(|(_, l)| *l)
                    .collect()
            } else {
                lines
                    .iter()
                    .filter(|l| !l.contains(target.as_str()))
                    .copied()
                    .collect()
            };
            if filtered.len() == lines.len() {
                eprintln!("Совпадений не найдено: {target}");
                return 1;
            }
            let out = if filtered.is_empty() {
                String::new()
            } else {
                format!("{}\n", filtered.join("\n"))
            };
            if let Err(e) = write_utf8_file(&rf, &out) {
                eprintln!("Ошибка записи {}: {e}", rf.display());
                return 1;
            }
            if let Err(e) = update_cfg(paths, None, None, None) {
                eprintln!("{e}");
                if let Err(restore) = write_utf8_file(&rf, &content) {
                    eprintln!("Не удалось вернуть прежние правила: {restore}");
                }
                return 1;
            }
            println!("Правило удалено");
            if is_mihomo_running() && !reload_mihomo(paths, mihomo_ram_mb()) {
                return 1;
            }
            0
        }
        "edit" => {
            let _ = paths.ensure_cfg_dir();
            let before = fs::read_to_string(&rf).ok();
            if before.is_none() && !rf.exists() {
                let _ = write_utf8_file(&rf, "");
            }
            #[cfg(target_os = "windows")]
            let editor = env::var("EDITOR").unwrap_or_else(|_| "notepad.exe".to_string());
            #[cfg(not(target_os = "windows"))]
            let editor = env::var("EDITOR").unwrap_or_else(|_| "nano".to_string());

            let _ = Command::new(&editor).arg(&rf).status();
            let after = fs::read_to_string(&rf).ok();
            if before != after {
                println!("Применяю изменения из {}...", rf.display());
                if let Err(e) = update_cfg(paths, None, None, None) {
                    eprintln!("{e}");
                    let restore = match before {
                        Some(old) => write_utf8_file(&rf, &old),
                        None if rf.exists() => fs::remove_file(&rf),
                        None => Ok(()),
                    };
                    if let Err(restore) = restore {
                        eprintln!("Не удалось вернуть прежние правила: {restore}");
                    }
                    return 1;
                }
                if is_mihomo_running() && !reload_mihomo(paths, mihomo_ram_mb()) {
                    return 1;
                }
            }
            0
        }
        "apply" => {
            if let Err(e) = update_cfg(paths, None, None, None) {
                eprintln!("{e}");
                return 1;
            }
            if is_mihomo_running() && !reload_mihomo(paths, mihomo_ram_mb()) {
                return 1;
            }
            0
        }
        "list" => {
            let Ok(content) = fs::read_to_string(&rf) else {
                println!("Кастомных правил пока нет ({})", rf.display());
                return 0;
            };
            if content.trim().is_empty() {
                println!("Кастомных правил пока нет ({})", rf.display());
                return 0;
            }
            for (i, line) in content.lines().enumerate() {
                println!("{:4}  {line}", i + 1);
            }
            0
        }
        other => {
            eprintln!("Неизвестная подкоманда: vpn rule {other}");
            eprintln!("Доступно: list, add, rm, edit, apply");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dummy_paths() -> Paths {
        Paths {
            cfg_dir: PathBuf::from("/nonexistent-mihomo-test"),
            mihomo_bin: PathBuf::from("mihomo"),
        }
    }

    #[test]
    fn test_resolve_domain_and_url() {
        let p = dummy_paths();
        assert_eq!(
            resolve_rule(&p, "direct", Some("https://sberbank.ru/path")).as_deref(),
            Some("DOMAIN-SUFFIX,sberbank.ru,DIRECT")
        );
        assert_eq!(
            resolve_rule(&p, "vpn", Some("1.2.3.4")).as_deref(),
            Some("IP-CIDR,1.2.3.4/32,PROXY,no-resolve")
        );
        assert_eq!(
            resolve_rule(&p, "block", Some("10.0.0.0/8")).as_deref(),
            Some("IP-CIDR,10.0.0.0/8,REJECT,no-resolve")
        );
        assert_eq!(
            resolve_rule(&p, "DOMAIN-SUFFIX,example.com,DIRECT", None).as_deref(),
            Some("DOMAIN-SUFFIX,example.com,DIRECT")
        );
    }

    #[test]
    fn test_resolve_idn_domain() {
        let p = dummy_paths();
        assert_eq!(
            resolve_rule(&p, "direct", Some("президент.рф")).as_deref(),
            Some("DOMAIN-SUFFIX,xn--d1abbgf6aiiy.xn--p1ai,DIRECT")
        );
    }
}
