use super::{
    menu::{check, item, Entry},
    preferences::dialog,
    report::window,
    CoreInfo, Paths,
};
use crate::{api, config, presets, rules, system::core_switch};
use std::{
    io::{Read, Seek, SeekFrom},
    time::Duration,
};

use presets::Preset;

const UNAVAILABLE: &str = "Нет ответа от API ядра";
const FAILED: &str = "Проверьте подписку, правила и совместимость профиля";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn routing(paths: &Paths, enabled: bool) -> Entry {
    let preset = presets::get_preset(paths);
    let rows: Vec<_> = Preset::ALL
        .into_iter()
        .map(|choice| {
            let name = choice.name();
            let description = match choice {
                Preset::SmartRu => "Рекомендуемый",
                Preset::SmartRuLite => "Облегчённый",
                Preset::Custom => "Свои правила",
                Preset::Provider => "Из подписки",
            };
            check(
                format!("tool:preset:{name}"),
                format!("{name} · {description}"),
                enabled && preset != name,
                preset == name,
            )
        })
        .collect();
    Entry::Submenu(format!("Пресет · {preset}"), rows)
}

pub(super) fn rule_menu(enabled: bool) -> Entry {
    Entry::Submenu(
        "Пользовательские правила".into(),
        vec![
            item("tool:direct", "Добавить сайт в исключения…", enabled),
            item("tool:vpn", "Направить через VPN…", enabled),
            item("tool:block", "Заблокировать…", enabled),
            item("tool:rules", "Редактировать правила…", enabled),
        ],
    )
}
pub(super) fn reports(ready: bool) -> Entry {
    Entry::Submenu(
        "Подключение и трафик".into(),
        vec![
            item("tool:ip", "Внешний IP · ipify.org", true),
            item("tool:traffic", "Статистика трафика", ready),
            item("tool:connections", "Активные соединения", ready),
            item("tool:doctor", "Диагностика подключения", true),
            item("tool:logs", "Журнал ядра · 4 с", ready),
            item("tool:updates", "Журнал автообновления", true),
            item("tool:startup", "Журнал запуска трея", true),
        ],
    )
}
pub(super) fn mutating(id: &str) -> bool {
    (cfg!(windows) && id == "install-service")
        || id.starts_with("preset:")
        || id.starts_with("core:")
        || matches!(id, "direct" | "vpn" | "block" | "rules" | "upgrade")
}

fn profile_error(e: String) -> &'static str {
    if e.contains("Откат не завершён")
        || e.contains("не удалось подтвердить")
        || e.contains("Не удалось вернуть Breeze Core")
    {
        "Проверьте профиль и подключение. Не удалось подтвердить откат"
    } else if e.contains("не содержит раздела rules") {
        "В профиле нет раздела rules. Выберите пресет с правилами"
    } else if e.contains("недоступен для Breeze Core") {
        "Пресет недоступен для Breeze Core. Сначала выберите mihomo"
    } else if e.starts_with("Правила изменились") {
        "Правила изменились. Откройте редактор заново"
    } else if e.starts_with("Не найден файл со ссылкой") {
        "Для применения правил добавьте подписку"
    } else if e.starts_with("Не удалось заблокировать") {
        "Профиль обновляется. Повторите действие позже"
    } else if e.starts_with("Не удалось загрузить ")
        || (e.starts_with("Истекло время загрузки ") && e != "Истекло время загрузки подписки")
    {
        "Не удалось загрузить списки правил"
    } else if e.starts_with("Нет локального файла провайдера") {
        "Отсутствует локальный файл провайдера"
    } else if e.starts_with("Ядро отклонило конфигурацию")
        || e.starts_with("При проверке ядро потеряло группу")
    {
        "Профиль Breeze Core не прошёл проверку"
    } else if e.starts_with("Истекло время подготовки Breeze Core")
        || e.starts_with("Не удалось дождаться проверки конфигурации")
    {
        "Истекло время проверки профиля Breeze Core"
    } else if e.contains("Прежний профиль восстановлен") {
        "Breeze Core не применил новый профиль. Прежний профиль восстановлен"
    } else {
        super::subscription_error_reason(&e).unwrap_or(FAILED)
    }
}

fn add_rule(paths: &Paths, old: &str, action: &str, text: &str) -> Result<String> {
    let error = "Введите домен, URL сайта или IPv4 без логина и пароля";
    let input = text.trim();
    if input.contains(char::is_control) || input.contains('@') {
        return Err(error);
    }
    let site = if input.starts_with("https://") || input.starts_with("http://") {
        let authority = input
            .split_once("://")
            .unwrap()
            .1
            .split(['/', '?', '#'])
            .next()
            .ok_or(error)?;
        if let Some((host, port)) = authority.split_once(':') {
            port.parse::<u16>().map_err(|_| error)?;
            host
        } else {
            authority
        }
    } else {
        input
    };
    if site.contains(':')
        || site.contains('/')
            && !site.split_once('/').is_some_and(|(ip, bits)| {
                ip.parse::<std::net::Ipv4Addr>().is_ok()
                    && bits.parse::<u8>().is_ok_and(|n| n <= 32)
            })
    {
        return Err(error);
    }
    let rule = rules::resolve_rule(paths, action, Some(site))
        .filter(|r| r.starts_with("DOMAIN-SUFFIX,") || r.starts_with("IP-CIDR,"))
        .ok_or(error)?;
    if old
        .lines()
        .any(|line| line.trim().trim_start_matches("- ") == rule)
    {
        return Err("Такое правило уже есть");
    }
    Ok(format!("{rule}\n{old}"))
}

fn edit(paths: &Paths, id: &str) -> Result<Option<&'static str>> {
    let old = config::read_rules(paths)
        .map_err(|_| "Не удалось прочитать правила")?
        .unwrap_or_default();
    let next = if id == "rules" {
        let Some(body) = window(
            "Правила · по одному на строку, первое совпадение имеет приоритет",
            &old,
            true,
        )?
        else {
            return Ok(None);
        };
        if body == old {
            return Ok(None);
        }
        if body.lines().any(|line| {
            let line = line.trim().trim_start_matches("- ");
            !line.is_empty() && !line.starts_with('#') && !line.contains(',')
        }) {
            return Err("Ожидается правило Clash или комментарий с #");
        }
        body
    } else {
        let prompt = match id {
            "direct" => "Исключить из VPN",
            "vpn" => "Направить через VPN",
            _ => "Заблокировать",
        };
        let Some(site) = dialog(
            "input",
            &format!("{prompt} — домен с поддоменами, URL или IPv4"),
            "",
        )?
        else {
            return Ok(None);
        };
        let body = add_rule(paths, &old, id, &site)?;
        let rule = body.lines().next().unwrap_or_default();
        if dialog(
            "confirm",
            &format!("Добавить первым правило {rule}? Оно действует в режиме «По правилам»."),
            "",
        )?
        .is_none()
        {
            return Ok(None);
        }
        body
    };
    config::apply_rules(paths, &old, &next).map_err(profile_error)?;
    Ok(Some("Правила сохранены"))
}

// Manual checks allow a retry after a failed or declined update.
pub(super) fn offer_meowz(paths: &Paths) {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = BUSY.try_lock() else { return };
    let result = (|| -> std::result::Result<(), String> {
        if !crate::system::pending_meowz(paths)? {
            return Ok(());
        }
        let prompt = "Обновить Breeze Core из релиза клиента? Работающий Breeze Core перейдёт на новую версию при следующем запуске. Собственная сборка будет заменена.";
        if dialog("confirm", prompt, "")?.is_some() && crate::system::pending_meowz(paths)? {
            let message = if crate::system::checked_install(paths)? {
                "Установлена сборка Breeze Core из текущего релиза Breeze."
            } else {
                "Обновление готово. Новая версия Breeze Core запустится при следующем включении VPN."
            };
            window("Обновление Breeze Core", message, false)?;
        }
        Ok(())
    })();
    if let Err(message) = result {
        let _ = window("Обновление Breeze Core", &message, false);
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct SwitchRequest {
    pub target: super::Core,
    pub preset: String,
    info: CoreInfo,
}

impl SwitchRequest {
    pub fn new(paths: &Paths, target: super::Core) -> Self {
        Self { target, preset: presets::get_preset(paths), info: CoreInfo::read(paths) }
    }

    pub fn apply(self, paths: &Paths) -> Result<Option<&'static str>> {
        if self != Self::new(paths, self.target) || self.info.managed.is_err() {
            return Err("Ядро или пресет изменились. Повторите выбор");
        }
        apply_core(paths, self.target.name())
    }
}

fn core(paths: &Paths, id: &str) -> Result<Option<&'static str>> {
    let info = CoreInfo::read(paths);
    let managed = info
        .managed
        .as_ref()
        .map_err(|_| "Проверьте managed-core.txt")?
        .name();
    if id == "upgrade" && info.managed != Ok(crate::core::Core::Mihomo) {
        return Err("Для Breeze Core выберите «Проверить обновления»");
    }
    let question = match id {
        "upgrade" => format!("Обновить ядро {managed}? VPN может ненадолго отключиться."),
        "core:install" => "Установить Breeze Core из релиза Breeze? Выбор ядра сохранится.".into(),
        _ => return Err("Неизвестное действие"),
    };
    if dialog("confirm", &question, "")?.is_none() {
        return Ok(None);
    }
    if info != CoreInfo::read(paths) {
        return Err("Состояние ядра изменилось. Повторите действие");
    }
    if id == "upgrade" {
        let status = crate::system::cmd_upgrade(paths, &["core".into()]);
        return if status == 0 {
            Ok(Some("Обновление ядра завершено"))
        } else {
            Err("Не удалось обновить ядро. Проверьте права и подключение")
        };
    }
    apply_core(paths, "install")
}

fn apply_core(paths: &Paths, target: &str) -> Result<Option<&'static str>> {
    if let Err(e) = super::select_core(paths, target) {
        window(
            "Не удалось изменить ядро",
            &format!("{}\n\n{}", CoreInfo::read(paths).summary(), redact(&e)),
            false,
        )?;
        return Ok(None);
    }
    if target == "install" {
        return Ok(Some("Breeze Core установлен"));
    }
    if CoreInfo::read(paths).managed.as_ref().map(|c| c.name()) == Ok(target) {
        Ok(Some(if target == "mihomo" {
            "Выбрано mihomo"
        } else {
            "Выбрано Breeze Core"
        }))
    } else {
        window("Сохранено только предпочтение", &core_info(paths), false)?;
        Ok(None)
    }
}
fn core_info(paths: &Paths) -> String {
    let info = CoreInfo::read(paths);
    let status = match core_switch::observed(paths).and_then(|p| info.running(p)) {
        Ok(Some(core)) => core.name().to_owned(),
        Ok(None) => "VPN выключен".into(),
        Err(e) => e,
    };
    let installed = if info.installed {
        "установлен"
    } else {
        "не установлен"
    };
    format!("{}\nПроцесс: {status}\nПресет: {}\nBreeze Core: {installed}\nПресеты Breeze Core с TUN: {}\n\nДля возврата выберите mihomo в меню ядра.",info.summary(), presets::get_preset(paths), core_switch::MEOWZ_PRESETS)
}

pub(super) fn change(paths: &Paths, id: &str) -> Result<Option<&'static str>> {
    if let Some(name) = id.strip_prefix("preset:").filter(|p| Preset::parse(p).is_some()) {
        let old = presets::get_preset(paths);
        if dialog(
            "confirm",
            &format!(
                "Сменить пресет {old} на {name}? Правила маршрутизации и DNS могут измениться."
            ),
            "",
        )?
        .is_none()
        {
            return Ok(None);
        }
        if paths.subscription_url().try_exists().map_err(|_| FAILED)? {
            config::try_update_and_reload(paths, None, Some(name)).map_err(profile_error)?;
            return Ok(Some("Пресет применён"));
        }
        presets::save_preset(paths, name).map_err(|_| FAILED)?;
        return Ok(Some("Пресет сохранён для следующей подписки"));
    }
    match id {
        "direct" | "vpn" | "block" | "rules" => edit(paths, id),
        #[cfg(windows)]
        "install-service" => {
            let prompt = "Установить службу VPN? После подтверждения Windows подключение и отключение VPN не потребуют прав администратора.\n\nСлужба запускает установленные ядра от имени LocalSystem. Используйте только доверенные профили и подписки.";
            if dialog("confirm", prompt, "")?.is_none() {
                return Ok(None);
            }
            if let Err(error) = core_switch::windows_backend::install_service(paths) {
                window("Не удалось установить службу VPN", &redact(&error), false)?;
                return Ok(None);
            }
            Ok(Some("Служба VPN установлена"))
        }
        _ => core(paths, id),
    }
}

fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ"] {
        if value < 1024.0 || unit == "ТиБ" {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}

fn traffic(root: &serde_json::Value) -> Result<String> {
    let down = bytes(root["downloadTotal"].as_u64().ok_or(UNAVAILABLE)?);
    let up = bytes(root["uploadTotal"].as_u64().ok_or(UNAVAILABLE)?);
    let count = root["connections"].as_array().map_or(0, Vec::len);
    Ok(format!("Счётчики ядра на момент запроса\n\nПолучено: {down}\nОтправлено: {up}\nАктивных соединений: {count}"))
}

fn ip() -> Result<String> {
    let error = "Не удалось получить IP от api.ipify.org";
    let response = ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(0)
        .timeout(Duration::from_secs(8))
        .build()
        .get("https://api.ipify.org")
        .call()
        .map_err(|_| error)?;
    let mut body = String::new();
    response
        .into_reader()
        .take(65)
        .read_to_string(&mut body)
        .map_err(|_| error)?;
    let addr = body.trim().parse::<std::net::IpAddr>().map_err(|_| error)?;
    Ok(format!("{addr}\n\nАдрес, который видит api.ipify.org по текущему маршруту. Для других сайтов маршрут может отличаться."))
}

fn log_tail(path: &std::path::Path) -> Result<String> {
    let error = "Не удалось прочитать журнал";
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("Записей пока нет".into()),
        Err(_) => return Err(error),
    };
    let start = file
        .metadata()
        .map_err(|_| error)?
        .len()
        .saturating_sub(65536);
    file.seek(SeekFrom::Start(start)).map_err(|_| error)?;
    let mut buf = Vec::new();
    file.take(65536).read_to_end(&mut buf).map_err(|_| error)?;
    let body = String::from_utf8_lossy(&buf);
    let mut lines: Vec<_> = body.lines().rev().take(200).collect();
    lines.reverse();
    Ok(lines.join("\n"))
}

fn redact(text: &str) -> String {
    text.lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "://",
                "authorization",
                "bearer ",
                "secret",
                "token=",
                "password",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                "[строка со ссылкой или ключом скрыта]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn cli(paths: &Paths, args: &[&str]) -> Result<String> {
    let output = super::tray_command()
        .and_then(|mut cmd| {
            cmd.env("MIHOMO_DIR", &paths.cfg_dir)
                .args(args)
                .stdout(std::process::Stdio::piped())
                .output()
        })
        .map_err(|_| "Не удалось запустить диагностику")?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err(UNAVAILABLE);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(super) fn report(paths: &Paths, id: &str) -> Result<()> {
    let (title, body) = match id {
        "core-info" => ("Ядра VPN", core_info(paths)),
        "ip" => ("Внешний IP", ip()?),
        "traffic" => (
            "Статистика трафика",
            traffic(&api::api_get(paths, "/connections", 4).map_err(|_| UNAVAILABLE)?)?,
        ),
        "connections" => (
            "Активные соединения · до 200",
            cli(paths, &["trace", "200"])?,
        ),
        "doctor" => ("Диагностика подключения", cli(paths, &["doctor"])?),
        "logs" => (
            "Журнал ядра · до 200 событий",
            redact(&api::log_sample(paths).ok_or(UNAVAILABLE)?),
        ),
        "updates" => (
            "Автообновление подписки",
            redact(&log_tail(&paths.autoupdate_log())?),
        ),
        "startup" => (
            "Запуск трея",
            redact(&log_tail(&paths.cfg_dir.join("tray-startup.log"))?),
        ),
        _ => return Err("Неизвестный отчёт"),
    };
    window(
        title,
        if body.trim().is_empty() {
            "Нет событий за время наблюдения"
        } else {
            &body
        },
        false,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PrivateDir;
    fn paths(home: &PrivateDir) -> Paths {
        Paths {
            cfg_dir: home.0.clone(),
            mihomo_bin: home.0.join("missing"),
        }
    }
    #[test]
    fn exceptions_are_specific_and_precede_existing_rules() {
        let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
        let p = paths(&dir);
        let old = "DOMAIN-SUFFIX,example.org,REJECT\n";
        let result = add_rule(&p, old, "direct", "https://пример.рф:443/page?key=value").unwrap();
        assert_eq!(
            result,
            format!("DOMAIN-SUFFIX,xn--e1afmkfd.xn--p1ai,DIRECT\n{old}")
        );
        assert!(add_rule(&p, &result, "direct", "пример.рф").is_err());
        for invalid in [
            "bank",
            "https://user:pass@example.org",
            "file:///etc/hosts",
            "example.org\nMATCH,DIRECT",
            "192.0.2.1/99",
        ] {
            assert!(add_rule(&p, old, "direct", invalid).is_err(), "{invalid}");
        }
        assert_eq!(
            add_rule(&p, "", "block", "192.0.2.1").unwrap(),
            "IP-CIDR,192.0.2.1/32,REJECT,no-resolve\n"
        );
    }
    #[test]
    fn traffic_and_private_log_lines() {
        let json =
            serde_json::json!({"uploadTotal":1024,"downloadTotal":1048576,"connections":[{},{}]});
        let report = traffic(&json).unwrap();
        assert!(report.contains("1.0 МиБ") && report.contains("1.0 КиБ") && report.ends_with("2"));
        assert!(traffic(&serde_json::json!({})).is_err());
        let safe = redact(
            "ok\nhttps://example.org/private\nAuthorization: Bearer private\nsecret: private",
        );
        assert!(safe.starts_with("ok\n") && !safe.contains("private"));
    }

    #[test]
    fn preset_next_to_mode_and_tools_under_settings() {
        let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
        let p = paths(&dir);
        std::fs::write(p.preset_txt(), "smart-ru-lite\n").unwrap();
        let state = super::super::TrayState {
            running: true,
            api_ok: true,
            tun_enabled: Some(true),
            mode: "rule".into(),
            ..Default::default()
        };
        let menu = super::super::menu::build_menu(&p, &state, false, "");
        let mode = menu
            .iter()
            .position(|row| matches!(row,Entry::Submenu(title,_) if title.starts_with("Режим ·")))
            .unwrap();
        let Entry::Submenu(title, options) = &menu[mode + 1] else {
            panic!()
        };
        assert_eq!(title, "Пресет · smart-ru-lite");
        assert_eq!(options.len(), 4);
        assert!(
            matches!(&options[1],Entry::Item{id,checked:Some(true),..} if id=="tool:preset:smart-ru-lite")
        );
        let settings = menu
            .iter()
            .find_map(|row| match row {
                Entry::Submenu(title, items) if title == "Настройки" => Some(items),
                _ => None,
            })
            .unwrap();
        for name in ["Пользовательские правила", "Подключение и трафик"]
        {
            assert!(!menu
                .iter()
                .any(|row| matches!(row,Entry::Submenu(title,_) if title==name)));
            assert!(settings
                .iter()
                .any(|row| matches!(row,Entry::Submenu(title,_) if title==name)));
        }
    }
}
