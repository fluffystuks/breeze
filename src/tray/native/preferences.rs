use crate::config::{
    accounts::{self, Accounts},
    update_lock,
};
use crate::paths::{write_utf8_file, Paths};
use std::fs;

pub const CONNECT: &str = "tray-connect.on";
pub const MUTED: &str = "tray-muted.on";

#[cfg(windows)]
static STARTUP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(windows)]
pub fn refresh_startup() {
    let result = crate::windows::hidden("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            concat!(
                include_str!("../../../windows/tray-startup.ps1"),
                "\nSet-TrayStartup status"
            ),
        ])
        .output();
    let value = match result {
        Ok(o) if o.status.success() => match String::from_utf8_lossy(&o.stdout).trim() {
            "on" => 2,
            "off" => 1,
            _ => 0,
        },
        _ => 0,
    };
    STARTUP.store(value, std::sync::atomic::Ordering::Release);
}
pub fn startup() -> Option<bool> {
    #[cfg(windows)]
    return match STARTUP.load(std::sync::atomic::Ordering::Acquire) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    };
    #[cfg(target_os = "macos")]
    crate::system::macos_launch_agent_path("com.mihomo-lite.tray.plist")
        .try_exists()
        .ok()
}

fn toggle(paths: &Paths, name: &str) -> std::io::Result<()> {
    let file = paths.cfg_dir.join(name);
    if file.try_exists()? {
        fs::remove_file(file)
    } else {
        write_utf8_file(&file, "1\n")
    }
}

type Result<T> = std::result::Result<T, &'static str>;
const FAILED: &str = "Не удалось сохранить настройки";
const DIALOG: &str = "Не удалось открыть диалог или прочитать буфер";
const BUSY: &str = "Подписки изменились или обновляются. Повторите действие";

// Only static scripts reach the interpreter. Subscription URLs stay out of argv and menu IDs.
pub(super) fn dialog(kind: &str, prompt: &str, initial: &str) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("/usr/bin/osascript");
        c.args(["-e",r#"use framework "Foundation"
use scripting additions
set vars to current application's NSProcessInfo's processInfo()'s environment()
set k to (vars's objectForKey:"ML_KIND") as text
if k is "clipboard" then return (the clipboard as text)
set msg to (vars's objectForKey:"ML_PROMPT") as text
activate
try
    if k is "confirm" then
        display dialog msg with title "mihomo-lite" buttons {"Отмена", "OK"} default button 1 cancel button 1
        return "OK"
    end if
    return text returned of (display dialog msg with title "mihomo-lite" default answer ((vars's objectForKey:"ML_INITIAL") as text) buttons {"Отмена", "OK"} default button 2 cancel button 1)
on error number -128
    return ""
end try"#]);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = crate::windows::hidden("powershell.exe");
        c.args(["-NoProfile","-STA","-Command",r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
switch ($env:ML_KIND) {
 'clipboard' { [Windows.Forms.Clipboard]::GetText() }
 'confirm' { if ([Windows.Forms.MessageBox]::Show($env:ML_PROMPT,'mihomo-lite','OKCancel','Question','Button2') -eq 'OK') { 'OK' } }
 default { Add-Type -AssemblyName Microsoft.VisualBasic
 [Microsoft.VisualBasic.Interaction]::InputBox($env:ML_PROMPT,'mihomo-lite',$env:ML_INITIAL) }
}"#]);
        c
    };
    let out = cmd
        .env("ML_KIND", kind)
        .env("ML_PROMPT", prompt)
        .env("ML_INITIAL", initial)
        .output()
        .map_err(|_| DIALOG)?;
    if !out.status.success() {
        return Err(DIALOG);
    }
    let s = std::str::from_utf8(&out.stdout).map_err(|_| DIALOG)?.trim();
    Ok((!s.is_empty()).then(|| s.to_owned()))
}

pub(super) fn clipboard() -> Result<String> {
    dialog("clipboard", "", "")?
        .filter(|s| valid_subscription(s))
        .ok_or("Скопируйте одну HTTPS-ссылку на подписку")
}

fn valid_subscription(s: &str) -> bool {
    s.starts_with("https://")
        && s.as_bytes()
            .get(8)
            .is_some_and(|c| !matches!(c, b'/' | b'?' | b'#'))
        && ureq::get(s)
            .request_url()
            .is_ok_and(|url| url.as_url().has_host())
        && !s.contains(char::is_whitespace)
        && !s.contains(char::is_control)
}

#[test]
fn clipboard_requires_one_https_url() {
    assert!(valid_subscription("https://example.invalid/sub?token=test"));
    for bad in [
        "http://example.invalid",
        "https://",
        "https:///abc",
        "https://?token",
        "https://x.invalid\nhttps://y.invalid",
        "https://x.invalid bad",
    ] {
        assert!(!valid_subscription(bad));
    }
}

pub fn handle(paths: &Paths, id: &str) -> Result<()> {
    match id {
        "connect" => return toggle(paths, CONNECT).map_err(|_| FAILED),
        "mute" => return toggle(paths, MUTED).map_err(|_| FAILED),
        "startup" => {
            let mode = if startup().ok_or(FAILED)? {
                "off"
            } else {
                "on"
            };
            let code = crate::system::cmd_tray(paths, &["autostart".into(), mode.into()]);
            #[cfg(windows)]
            refresh_startup();
            return if code == 0 && startup() == Some(mode == "on") {
                Ok(())
            } else {
                Err(FAILED)
            };
        }
        _ => {}
    }
    if let Some(hours) = id.strip_prefix("hours:") {
        let hours = if hours == "custom" {
            let Some(s) = dialog("input", "Интервал в часах (1–168)", "2")? else {
                return Ok(());
            };
            if !s.parse::<u64>().is_ok_and(|n| (1..=168).contains(&n)) {
                return Err("Введите целое число от 1 до 168");
            }
            s
        } else {
            hours.into()
        };
        return if crate::system::cmd_autoupdate(paths, &[hours]) == 0 {
            Ok(())
        } else {
            Err("Не удалось изменить расписание")
        };
    }
    let (action, key) = id.split_once(':').ok_or(FAILED)?;
    let old = Accounts::load(paths).map_err(|_| FAILED)?;
    let name = if action == "add" {
        String::new()
    } else {
        old.entries
            .iter()
            .find(|a| a.id() == key)
            .ok_or(BUSY)?
            .name
            .clone()
    };
    let url = if matches!(action, "add" | "replace") {
        Some(clipboard()?)
    } else {
        None
    };
    let new_name = match action {
        "add" | "rename" => {
            let initial = if action == "add" { "Авто" } else { &name };
            let Some(s) = dialog(
                "input",
                "Название подписки («Авто» — получить от провайдера)",
                initial,
            )?
            else {
                return Ok(());
            };
            if s.chars().count() > 48 || s.contains(char::is_control) || s.contains("://") {
                return Err("Введите название до 48 знаков без ссылки");
            }
            Some(s)
        }
        "delete" | "replace" => {
            let prompt = if action == "delete" {
                if old
                    .entries
                    .iter()
                    .any(|a| a.id() == key && old.active.as_ref() == Some(&a.url))
                {
                    format!("Удалить активную ссылку «{name}»? Готовый профиль VPN сохранится. Обновления возобновятся после выбора подписки.")
                } else {
                    format!("Удалить «{name}»?")
                }
            } else {
                format!("Заменить ссылку «{name}» содержимым буфера?")
            };
            if dialog("confirm", &prompt, "")?.is_none() {
                return Ok(());
            }
            None
        }
        "use" | "schedule" => None,
        _ => return Err(FAILED),
    };
    let automatic = new_name
        .as_deref()
        .is_some_and(|s| s.to_lowercase() == "авто");
    let previous = old.entries.iter().find(|a| a.id() == key);
    // Fetch before taking the update lock. Activation already downloads the profile.
    let preview_url = match action {
        "add" if automatic && old.active.is_some() => url.as_deref(),
        "rename" if automatic => previous.map(|a| a.url.as_str()),
        "replace"
            if previous.is_some_and(|a| a.automatic() && Some(&a.url) != old.active.as_ref()) =>
        {
            url.as_deref()
        }
        _ => None,
    };
    let metadata = preview_url.and_then(accounts::preview_metadata);
    paths.ensure_cfg_dir().map_err(|_| FAILED)?;
    let lock = update_lock(paths).map_err(|_| BUSY)?;
    let mut list = Accounts::load(paths).map_err(|_| FAILED)?;
    if !automatic
        && new_name
            .as_ref()
            .is_some_and(|s| list.entries.iter().any(|a| a.name == *s && a.id() != key))
    {
        return Err("Такое название уже используется");
    }
    if url
        .as_ref()
        .is_some_and(|s| list.entries.iter().any(|a| a.url == *s))
    {
        return Err("Эта ссылка уже добавлена");
    }
    let target = if action == "add" {
        let url = url.ok_or(FAILED)?;
        let account = list.ensure(&url);
        if !automatic {
            account.name = new_name.ok_or(FAILED)?;
            account.automatic = Some(false);
        } else if let Some((usage, title)) = metadata {
            list.apply_metadata(&url, usage, title);
        }
        list.active.is_none().then_some(url)
    } else {
        let i = list
            .entries
            .iter()
            .position(|a| a.id() == key && a.name == name)
            .ok_or(BUSY)?;
        let active = list.active.as_ref() == Some(&list.entries[i].url);
        match action {
            "schedule" => {
                // Older launch agents lack the environment flag for scheduled runs.
                #[cfg(target_os = "macos")]
                if let Some(hours) = crate::paths::read_trimmed(&paths.autoupdate_hours()) {
                    let plist =
                        crate::system::macos_launch_agent_path("com.mihomo-lite.autoupdate.plist");
                    if fs::read_to_string(plist).is_ok_and(|s| !s.contains("MIHOMO_SCHEDULED"))
                        && crate::system::cmd_autoupdate(paths, &[hours]) != 0
                    {
                        return Err(FAILED);
                    }
                }
                #[cfg(windows)]
                crate::windows::install_launcher(paths).map_err(|_| FAILED)?;
                let enabled = !list.entries[i].scheduled();
                list.entries[i].scheduled = Some(enabled);
                list.save(paths).map_err(|_| FAILED)?;
                if !enabled {
                    let _ = fs::remove_file(list.entries[i].cache(paths));
                }
                return Ok(());
            }
            "delete" if list.active != old.active => return Err(BUSY),
            "delete" => return list.remove(paths, i).map_err(|_| FAILED),
            "rename" => {
                list.entries[i].automatic = Some(automatic);
                if automatic {
                    let url = list.entries[i].url.clone();
                    let (usage, title) = metadata.ok_or("Не удалось получить название подписки")?;
                    if title.is_none() {
                        return Err("Провайдер не передал название");
                    }
                    list.apply_metadata(&url, usage, title);
                } else {
                    list.entries[i].name = new_name.ok_or(FAILED)?;
                }
                None
            }
            "replace" => {
                let a = &mut list.entries[i];
                let _ = fs::remove_file(a.cache(paths));
                a.url = url.ok_or(FAILED)?;
                a.usage = Default::default();
                a.updated_at = None;
                let url = a.url.clone();
                if let Some((usage, title)) = metadata {
                    list.apply_metadata(&url, usage, title);
                }
                active.then_some(url)
            }
            "use" => Some(list.entries[i].url.clone()),
            _ => return Err(FAILED),
        }
    };
    if let Some(url) = target {
        accounts::activate(paths, list, &url, &lock).map_err(|e| {
            if e.contains("Откат не завершён") || e.contains("не удалось подтвердить")
            {
                "Ошибка отката. Проверьте подключение и профиль"
            } else {
                "Не удалось применить подписку. Проверьте ссылку и доступность сервера"
            }
        })
    } else {
        list.save(paths).map_err(|_| FAILED)
    }
}

#[test]
fn settings_survive_client_replacement() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: home.0.clone(),
        mihomo_bin: home.0.join("missing"),
    };
    for (action, file) in [("connect", CONNECT), ("mute", MUTED)] {
        handle(&paths, action).unwrap();
        let other = Paths {
            cfg_dir: home.0.clone(),
            mihomo_bin: home.0.join("replacement"),
        };
        assert!(other.cfg_dir.join(file).exists());
        handle(&other, action).unwrap();
        assert!(!paths.cfg_dir.join(file).exists());
    }
}
