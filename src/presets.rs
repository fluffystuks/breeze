use std::io;

use crate::paths::{read_trimmed, write_utf8_file, Paths};

pub const PRESET_SMART_RU_YAML: &str = r#"proxy-groups:
  - name: Зарубежные сайты
    type: select
    proxies:
      - ⚡ Авто (лучший пинг)
      - DIRECT
    include-all: true
  - name: ⚡ Авто (лучший пинг)
    type: url-test
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
    include-all: true
  - name: Российские сайты
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
    include-all: true
  - name: 📺 YouTube
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: Discord
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: Telegram
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: AI
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: 🎮 Игры
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
    include-all: true
  - name: 🧲 Торрент
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
    include-all: true
rule-providers:
  private-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geosite@release/mihomo/private.mrs
    path: ./rule-sets/geosite-private.mrs
  private-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geoip@release/mihomo/private.mrs
    path: ./rule-sets/geoip-private.mrs
  torrent-trackers:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-trackers.mrs
    path: ./rule-sets/torrent-trackers.mrs
  torrent-clients:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-clients.yaml
    path: ./rule-sets/torrent-clients.yaml
  games-direct:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/games-direct.yaml
    path: ./rule-sets/games-direct.yaml
  games-proxy:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-games@cn.mrs
    path: ./rule-sets/games-proxy.mrs
  games-intl:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-games.mrs
    path: ./rule-sets/games-intl.mrs
  youtube:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/youtube.mrs
    path: ./rule-sets/youtube.mrs
  discord_domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/discord.mrs
    path: ./rule-sets/discord_domains.mrs
  discord_voiceips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/discord-voice-ip-list.mrs
    path: ./rule-sets/discord_voiceips.mrs
  telegram-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geoip/telegram.mrs
    path: ./rule-sets/telegram-ips.mrs
  telegram-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/telegram.mrs
    path: ./rule-sets/telegram-domains.mrs
  ai:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ai-!cn.mrs
    path: ./rule-sets/ai.mrs
  refilter_domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/re-filter/domain-rule.mrs
    path: ./rule-sets/domain-rule.mrs
  refilter_ipsum:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/re-filter/ip-rule.mrs
    path: ./rule-sets/ip-rule.mrs
  category-ru:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ru.mrs
    path: ./rule-sets/category-ru.mrs
  ru-apps:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/ru-app-list.yaml
    path: ./rule-sets/ru-apps.yaml
  apple:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geosite@release/mihomo/apple.mrs
    path: ./rule-sets/apple.mrs
  direct-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geoip@release/mihomo/direct.mrs
    path: ./rule-sets/direct.mrs
rules:
  - RULE-SET,private-domains,DIRECT
  - RULE-SET,private-ips,DIRECT,no-resolve
  - IP-CIDR,17.0.0.0/8,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - PROCESS-NAME-REGEX,(?i).*(tailscale|wireguard|netbird|anydesk|rustdesk|teamviewer).*,DIRECT
  - RULE-SET,youtube,📺 YouTube
  - DOMAIN-KEYWORD,youtube,📺 YouTube
  - DOMAIN-KEYWORD,googlevideo,📺 YouTube
  - DOMAIN-SUFFIX,youtu.be,📺 YouTube
  - RULE-SET,torrent-clients,🧲 Торрент
  - RULE-SET,torrent-trackers,🧲 Торрент
  - PROCESS-NAME-REGEX,(?i)(torrent|transmission|deluge|aria2|tixati|vuze|bitcomet|frostwire|tribler|libtorrent|webtorrent|bitlord|folx|ktorrent|rtorrent|qbit),🧲 Торрент
  - RULE-SET,games-direct,🎮 Игры
  - RULE-SET,games-proxy,🎮 Игры
  - RULE-SET,games-intl,🎮 Игры
  - DOMAIN-SUFFIX,roblox.com,🎮 Игры
  - DOMAIN-SUFFIX,rbxcdn.com,🎮 Игры
  - DOMAIN-SUFFIX,ea.com,🎮 Игры
  - DOMAIN-SUFFIX,origin.com,🎮 Игры
  - PROCESS-NAME-REGEX,(?i).*(steam|epicgames|battlenet|riot|valorant|leagueoflegends).*,🎮 Игры
  - AND,((NETWORK,udp),(DST-PORT,19200-19500)),Discord
  - AND,((RULE-SET,discord_voiceips),(NETWORK,udp),(DST-PORT,50000-50100)),Discord
  - RULE-SET,discord_domains,Discord
  - PROCESS-NAME-REGEX,(?i).*discord.*,Discord
  - RULE-SET,telegram-ips,Telegram
  - RULE-SET,telegram-domains,Telegram
  - PROCESS-NAME-REGEX,(?i).*(telegram|ayugram).*,Telegram
  - DOMAIN-SUFFIX,gemini.google.com,AI
  - DOMAIN-SUFFIX,gemini.google,AI
  - RULE-SET,ai,AI
  - RULE-SET,refilter_domains,Зарубежные сайты
  - RULE-SET,refilter_ipsum,Зарубежные сайты,no-resolve
  - DOMAIN-SUFFIX,ru,Российские сайты
  - DOMAIN-SUFFIX,su,Российские сайты
  - DOMAIN-SUFFIX,xn--p1ai,Российские сайты
  - RULE-SET,category-ru,Российские сайты
  - RULE-SET,ru-apps,Российские сайты
  - RULE-SET,apple,Российские сайты
  - RULE-SET,direct-ips,Российские сайты,no-resolve
  - MATCH,Зарубежные сайты
"#;

pub const PRESET_SMART_RU_LITE_YAML: &str = r#"proxy-groups:
  - name: Зарубежные сайты
    type: select
    proxies:
      - ⚡ Авто (лучший пинг)
      - DIRECT
    include-all: true
  - name: ⚡ Авто (лучший пинг)
    type: url-test
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
    include-all: true
  - name: Российские сайты
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
    include-all: true
  - name: 📺 YouTube
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: Discord
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: Telegram
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: AI
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: 🧲 Торрент
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
    include-all: true
rule-providers:
  private-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geosite@release/mihomo/private.mrs
    path: ./rule-sets/geosite-private.mrs
  private-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geoip@release/mihomo/private.mrs
    path: ./rule-sets/geoip-private.mrs
  torrent-trackers:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-trackers.mrs
    path: ./rule-sets/torrent-trackers.mrs
  torrent-clients:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-clients.yaml
    path: ./rule-sets/torrent-clients.yaml
  youtube:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/youtube.mrs
    path: ./rule-sets/youtube.mrs
  discord_domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/discord.mrs
    path: ./rule-sets/discord_domains.mrs
  telegram-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geoip/telegram.mrs
    path: ./rule-sets/telegram-ips.mrs
  telegram-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/telegram.mrs
    path: ./rule-sets/telegram-domains.mrs
  ai:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ai-!cn.mrs
    path: ./rule-sets/ai.mrs
  category-ru:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ru.mrs
    path: ./rule-sets/category-ru.mrs
rules:
  - RULE-SET,private-domains,DIRECT
  - RULE-SET,private-ips,DIRECT,no-resolve
  - IP-CIDR,17.0.0.0/8,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - PROCESS-NAME-REGEX,(?i).*(tailscale|wireguard|netbird|anydesk|rustdesk|teamviewer).*,DIRECT
  - RULE-SET,youtube,📺 YouTube
  - DOMAIN-KEYWORD,youtube,📺 YouTube
  - DOMAIN-KEYWORD,googlevideo,📺 YouTube
  - DOMAIN-SUFFIX,youtu.be,📺 YouTube
  - RULE-SET,torrent-clients,🧲 Торрент
  - RULE-SET,torrent-trackers,🧲 Торрент
  - PROCESS-NAME-REGEX,(?i)(torrent|transmission|deluge|aria2|tixati|vuze|bitcomet|frostwire|tribler|libtorrent|webtorrent|bitlord|folx|ktorrent|rtorrent|qbit),🧲 Торрент
  - AND,((NETWORK,udp),(DST-PORT,19200-19500)),Discord
  - RULE-SET,discord_domains,Discord
  - PROCESS-NAME-REGEX,(?i).*discord.*,Discord
  - RULE-SET,telegram-ips,Telegram
  - RULE-SET,telegram-domains,Telegram
  - PROCESS-NAME-REGEX,(?i).*(telegram|ayugram).*,Telegram
  - DOMAIN-SUFFIX,gemini.google.com,AI
  - DOMAIN-SUFFIX,gemini.google,AI
  - RULE-SET,ai,AI
  - DOMAIN-SUFFIX,ru,Российские сайты
  - DOMAIN-SUFFIX,su,Российские сайты
  - DOMAIN-SUFFIX,xn--p1ai,Российские сайты
  - RULE-SET,category-ru,Российские сайты
  - MATCH,Зарубежные сайты
"#;

pub const PRESET_CUSTOM_YAML: &str = r#"proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - ⚡ Авто (лучший пинг)
      - DIRECT
    include-all: true
  - name: ⚡ Авто (лучший пинг)
    type: url-test
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
    include-all: true
rules:
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,172.16.0.0/12,DIRECT,no-resolve
  - IP-CIDR,192.168.0.0/16,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - MATCH,PROXY
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preset {
    SmartRu,
    SmartRuLite,
    Custom,
    Provider,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::SmartRu, Self::SmartRuLite, Self::Custom, Self::Provider];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::SmartRu => "smart-ru",
            Self::SmartRuLite => "smart-ru-lite",
            Self::Custom => "custom",
            Self::Provider => "provider",
        }
    }

    pub fn yaml(self) -> Option<&'static str> {
        match self {
            Self::SmartRu => Some(PRESET_SMART_RU_YAML),
            Self::SmartRuLite => Some(PRESET_SMART_RU_LITE_YAML),
            Self::Custom => Some(PRESET_CUSTOM_YAML),
            Self::Provider => None,
        }
    }
}

pub fn get_preset(paths: &Paths) -> String {
    read_trimmed(&paths.preset_txt()).unwrap_or_else(|| "provider".to_string())
}

pub fn save_preset(paths: &Paths, preset: &str) -> io::Result<()> {
    let _lock = {
        paths.ensure_cfg_dir()?;
        let lock = crate::config::update_lock(paths).map_err(io::Error::other)?;
        if crate::system::core_switch::managed(paths).map_err(io::Error::other)?
            == crate::core::Core::MeowZ
            && get_preset(paths) != preset
        {
            return Err(io::Error::other("Для смены пресета без подписки сначала выполните vpn core mihomo"));
        }
        lock
    };
    write_utf8_file(&paths.preset_txt(), &format!("{preset}\n"))
}

pub fn get_mode(paths: &Paths) -> String {
    match read_trimmed(&paths.mode_txt()).as_deref() {
        Some("rule") => "rule".to_string(),
        Some("global") => "global".to_string(),
        Some("direct") => "direct".to_string(),
        _ => "rule".to_string(),
    }
}

pub fn set_mode(paths: &Paths, mode: &str) -> Result<bool, String> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    // Profile generation reads mode.txt under the same lock.
    let _lock = crate::config::update_lock(paths)?;
    let running = crate::system::managed_core_running(paths)
        .map_err(|e| format!("Не удалось подтвердить ядро для смены режима: {e}"))?;
    apply_mode(paths, mode, running, |method, path, body| {
        crate::api::api_request(paths, method, path, body, 4).map(|_| ())
    })?;
    Ok(running)
}

#[test]
fn mode_change_respects_profile_update_lock() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths { cfg_dir: dir.0.clone(), mihomo_bin: dir.0.join("missing") };
    let _update = crate::config::update_lock(&paths).unwrap();
    assert!(set_mode(&paths, "direct").unwrap_err().contains("заблокировать обновление"));
    assert!(!paths.mode_txt().exists());
}

fn apply_mode(
    paths: &Paths,
    mode: &str,
    running: bool,
    mut request: impl FnMut(&str, &str, Option<&serde_json::Value>) -> Result<(), String>,
) -> Result<(), String> {
    crate::config::save_mode(paths, mode, || {
        if running {
            request("PATCH", "/configs", Some(&serde_json::json!({ "mode": mode })))
                .map_err(|e| format!("Не удалось переключить режим через API: {e}"))?;
            let _ = request("DELETE", "/connections", None);
        }
        Ok(())
    })
}

#[test]
fn mode_changes_only_after_successful_patch() {
    use std::fs;
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths { cfg_dir: dir.0.clone(), mihomo_bin: dir.0.join("missing") };
    fs::write(dir.0.join("managed-core.txt"), "meowz").unwrap();
    fs::create_dir(dir.0.join("meowz")).unwrap();
    let profiles = [paths.config_yaml(), dir.0.join("meowz/config.yaml")];
    let profile = |mode: &str| format!(
        "mode: {mode}\ntun: {{enable: true}}\n# keep this\ndns:\n  mode: rule\nrules: ['MATCH,REJECT']\n"
    );
    for path in &profiles {
        fs::write(path, profile("rule")).unwrap();
    }
    let assert_saved = |mode: &str| {
        assert_eq!(get_mode(&paths), mode);
        for path in &profiles {
            assert_eq!(fs::read_to_string(path).unwrap(), profile(mode));
        }
    };
    apply_mode(&paths, "global", false, |_, _, _| panic!()).unwrap();
    assert_saved("global");
    assert!(apply_mode(&paths, "direct", true, |method, _, _| {
        assert_eq!(method, "PATCH");
        Err("offline".into())
    }).is_err());
    assert_saved("global");
    let mut calls = Vec::new();
    apply_mode(&paths, "direct", true, |method, _, _| {
        calls.push(method.to_owned());
        Ok(())
    }).unwrap();
    assert_eq!(calls, ["PATCH", "DELETE"]);
    assert_saved("direct");
    fs::write(&profiles[1], "mode: [").unwrap();
    assert!(apply_mode(&paths, "rule", true, |_, _, _| panic!()).is_err());
    assert_eq!(get_mode(&paths), "direct");
    assert_eq!(fs::read_to_string(&profiles[0]).unwrap(), profile("direct"));
}
