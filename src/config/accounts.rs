use super::{Format, Subscription, UpdateRequest};
use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
pub(crate) struct Usage {
    remaining: Option<u64>,
    expire: Option<u64>,
}

impl Usage {
    pub(super) fn parse(header: Option<&str>) -> Self {
        let field = |key| {
            header?
                .split(';')
                .filter_map(|s| s.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))?
                .1
                .trim()
                .parse::<u64>()
                .ok()
        };
        let remaining = field("total").filter(|n| *n > 0).and_then(|total| {
            Some(
                total
                    .saturating_sub(field("upload")?)
                    .saturating_sub(field("download")?),
            )
        });
        Self {
            remaining,
            expire: field("expire").filter(|n| (1..=253402300799).contains(n)),
        }
    }

    pub fn labels(&self) -> Vec<String> {
        let mut labels = vec![];
        if let Some(n) = self.remaining {
            labels.push(if n < 1 << 30 {
                format!("Осталось {:.1} МиБ", n as f64 / 1048576.)
            } else {
                format!("Осталось {:.2} ГиБ", n as f64 / 1073741824.)
            });
        }
        if let Some(date) = self.expire.and_then(local_date) {
            labels.push(format!("До {date}"));
        }
        labels
    }
}

// Keep Unix seconds in the catalogue. Format in the user's time zone
// only when constructing the menu, including DST on the expiry date.
fn local_date(seconds: u64) -> Option<String> {
    if !(1..=253402300799).contains(&seconds) {
        return None;
    }
    #[cfg(unix)]
    {
        let timestamp: libc::time_t = seconds.try_into().ok()?;
        let mut out = std::mem::MaybeUninit::uninit();
        // localtime_r writes a complete tm on success.
        let t = unsafe {
            if libc::localtime_r(&timestamp, out.as_mut_ptr()).is_null() {
                return None;
            }
            out.assume_init()
        };
        Some(format!(
            "{:02}.{:02}.{} {:02}:{:02}",
            t.tm_mday,
            t.tm_mon + 1,
            t.tm_year + 1900,
            t.tm_hour,
            t.tm_min
        ))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
        };
        let ticks = (seconds + 11_644_473_600) * 10_000_000;
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = std::mem::MaybeUninit::uninit();
        let mut out = std::mem::MaybeUninit::uninit();
        // A null time zone selects the system's current dynamic time zone.
        let t = unsafe {
            if FileTimeToSystemTime(&file, utc.as_mut_ptr()) == 0
                || SystemTimeToTzSpecificLocalTimeEx(
                    std::ptr::null(),
                    utc.as_ptr(),
                    out.as_mut_ptr(),
                ) == 0
            {
                return None;
            }
            out.assume_init()
        };
        Some(format!(
            "{:02}.{:02}.{} {:02}:{:02}",
            t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute
        ))
    }
}

fn now() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Account {
    pub name: String,
    #[serde(default)]
    pub automatic: Option<bool>,
    #[serde(default)]
    pub scheduled: Option<bool>,
    pub url: String,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}
impl Account {
    #[cfg(any(windows, target_os = "macos"))]
    pub fn dates(&self) -> [String; 2] {
        let updated = self
            .updated_at
            .and_then(local_date)
            .unwrap_or_else(|| "нет данных".into());
        let expiry = self.usage.expire.and_then(local_date);
        [
            format!("Подписка обновлена · {updated}"),
            match expiry {
                Some(date) => format!("Окончание подписки · {date}"),
                None => "Срок · не указан".into(),
            },
        ]
    }

    pub fn scheduled(&self) -> bool {
        self.scheduled.unwrap_or(false)
    }
    pub fn cache(&self, paths: &Paths) -> PathBuf {
        paths
            .cfg_dir
            .join(format!("subscription-{}.cache", self.id()))
    }
    pub fn automatic(&self) -> bool {
        self.automatic.unwrap_or_else(|| {
            self.name
                .strip_prefix("Подписка ")
                .is_some_and(|s| s.parse::<usize>().is_ok())
        })
    }
    pub fn id(&self) -> String {
        let hash = ring::digest::digest(&ring::digest::SHA256, self.url.as_bytes());
        hash.as_ref()[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Accounts {
    pub entries: Vec<Account>,
    pub active: Option<String>,
}
impl Accounts {
    pub fn load(paths: &Paths) -> Result<Self, String> {
        let entries = match fs::read(paths.cfg_dir.join("subscriptions.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.to_string()),
        };
        let active = match fs::read_to_string(paths.subscription_url()) {
            Ok(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let mut list = Self { entries, active };
        if let Some(url) = list.active.clone() {
            list.ensure(&url);
        }
        for entry in &mut list.entries {
            entry
                .scheduled
                .get_or_insert(list.active.as_ref() == Some(&entry.url));
        }
        Ok(list)
    }
    pub fn ensure(&mut self, url: &str) -> &mut Account {
        let i = self
            .entries
            .iter()
            .position(|a| a.url == url)
            .unwrap_or_else(|| {
                let mut n = self.entries.len() + 1;
                while self
                    .entries
                    .iter()
                    .any(|a| a.name == format!("Подписка {n}"))
                {
                    n += 1;
                }
                self.entries.push(Account {
                    name: format!("Подписка {n}"),
                    automatic: Some(true),
                    scheduled: Some(self.active.is_none() || self.active.as_deref() == Some(url)),
                    url: url.into(),
                    usage: Usage::default(),
                    updated_at: None,
                });
                self.entries.len() - 1
            });
        &mut self.entries[i]
    }
    pub fn apply_metadata(&mut self, url: &str, usage: Usage, title: Option<String>) {
        let account = self.ensure(url);
        account.usage = usage;
        if !account.automatic() {
            return;
        }
        account.automatic = Some(true);
        if let Some(base) = title {
            let mut candidate = base.clone();
            let mut n = 2;
            while self
                .entries
                .iter()
                .any(|a| a.url != url && a.name == candidate)
            {
                let suffix = format!(" ({n})");
                candidate = base.chars().take(48 - suffix.len()).collect::<String>() + &suffix;
                n += 1;
            }
            self.ensure(url).name = candidate;
        }
    }

    pub(super) fn refreshed(
        mut self,
        paths: &Paths,
        url: &str,
        usage: Usage,
        title: Option<String>,
        from_cache: bool,
    ) -> Result<(PathBuf, String), String> {
        if !from_cache {
            self.ensure(url).updated_at = now();
        }
        self.apply_metadata(url, usage, title);
        self.file(paths)
    }
    fn file(&self, paths: &Paths) -> Result<(PathBuf, String), String> {
        Ok((
            paths.cfg_dir.join("subscriptions.json"),
            serde_json::to_string(&self.entries).map_err(|e| e.to_string())?,
        ))
    }
    // Save the catalogue first. If removing the URL fails, load() will still
    // recognise the active subscription. Restore its original name as well.
    pub fn remove(&mut self, paths: &Paths, index: usize) -> Result<(), String> {
        let entry = self.entries.remove(index);
        let active = self.active.as_ref() == Some(&entry.url);
        self.save(paths)?;
        if active {
            if let Err(e) = fs::remove_file(paths.subscription_url()) {
                self.entries.insert(index, entry);
                self.save(paths)?;
                return Err(e.to_string());
            }
            self.active = None;
        }
        let _ = fs::remove_file(entry.cache(paths));
        Ok(())
    }

    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        super::save_config(paths, vec![self.file(paths)?])
    }
}

pub(crate) fn activate(
    paths: &Paths,
    list: Accounts,
    url: &str,
    _lock: &fs::File,
) -> Result<(), String> {
    let preset =
        (list.active.is_none() && !paths.preset_txt().exists() && !paths.config_yaml().exists())
            .then_some("smart-ru");
    let account = list.entries.iter().find(|a| a.url == url);
    let cached = account.and_then(|a| snapshot(paths, a));
    let cached_path = account.filter(|_| cached.is_some()).map(|a| a.cache(paths));
    let result = super::update_locked(paths, list, UpdateRequest {
        url: Some(url), preset, cached, ..Default::default()
    });
    // Retry from the provider on the next attempt if a snapshot fails validation.
    if result.is_err() {
        if let Some(path) = cached_path {
            let _ = fs::remove_file(path);
        }
    }
    result
}

#[test]
fn usage_headers() {
    let u = Usage::parse(Some("upload=2; download=4; total=5; expire=1709164800"));
    assert_eq!(u.remaining, Some(0));
    assert_eq!(u.expire, Some(1709164800));
    assert_eq!(
        u.labels()[1],
        format!("До {}", local_date(1709164800).unwrap())
    );
    assert!(local_date(u64::MAX).is_none());
    assert!(Usage::parse(Some("total=10; expire=0")).labels().is_empty());
}

#[test]
fn legacy_switch_rollback_and_removal() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: home.0.clone(),
        mihomo_bin: home.0.join("missing"),
    };
    let old = "https://old.invalid/token";
    let next = "https://next.invalid/token";
    fs::write(paths.subscription_url(), old).unwrap();
    fs::write(paths.config_yaml(), "original").unwrap();
    let mut list = Accounts::load(&paths).unwrap();
    list.entries[0].name = "Старый".into();
    list.ensure(next).name = "Новый".into();
    list.save(&paths).unwrap();
    let files = vec![
        list.refreshed(&paths, next, Usage::parse(Some("expire=100")), None, false)
            .unwrap(),
        (paths.subscription_url(), next.into()),
        (paths.config_yaml(), "candidate".into()),
    ];
    let result = super::save_checked(&paths, files, || {
        assert_eq!(
            Accounts::load(&paths).unwrap().active.as_deref(),
            Some(next)
        );
        Err("profile rejected".into())
    });
    assert!(result.is_err());
    let mut restored = Accounts::load(&paths).unwrap();
    assert_eq!(restored.active.as_deref(), Some(old));
    assert_eq!(restored.entries[0].name, "Старый");
    assert_eq!(restored.entries[1].usage, Usage::default());
    assert_eq!(restored.entries[1].updated_at, None);
    restored.remove(&paths, 1).unwrap();
    assert_eq!(Accounts::load(&paths).unwrap().active.as_deref(), Some(old));
    restored.remove(&paths, 0).unwrap();
    assert!(Accounts::load(&paths).unwrap().entries.is_empty());
    assert!(!paths.subscription_url().exists());
    assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), "original");
}

pub(crate) fn preview_metadata(url: &str) -> Option<(Usage, Option<String>)> {
    if !url.starts_with("https://") {
        return None;
    }
    let Subscription { usage, title, .. } = super::fetch_subscription(url, 8, false).ok()?;
    Some((usage, title))
}

#[test]
fn automatic_names_preserve_custom_and_avoid_collisions() {
    let mut list = Accounts::default();
    let a = list.ensure("a");
    a.name = "Home".into();
    a.automatic = Some(false);
    list.apply_metadata("a", Usage::default(), Some("Provider".into()));
    list.apply_metadata("b", Usage::default(), Some("Home".into()));
    assert_eq!(list.entries[0].name, "Home");
    assert_eq!(list.entries[1].name, "Home (2)");
    list.apply_metadata("b", Usage::default(), None);
    assert_eq!(list.entries[1].name, "Home (2)");
    list.apply_metadata("b", Usage::default(), Some("New".into()));
    assert_eq!(list.entries[1].name, "New");
}

fn snapshot(paths: &Paths, account: &Account) -> Option<Subscription> {
    if !account.scheduled() {
        return None;
    }
    let interval = crate::paths::read_trimmed(&paths.autoupdate_hours())?;
    let hours = crate::system::update_hours(&interval)?;
    let path = account.cache(paths);
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    if age.as_secs() >= hours * 3600 {
        return None;
    }
    let (body, clash) = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    Some(Subscription {
        body,
        format: if clash { Format::Clash(None) } else { Format::Uri },
        usage: account.usage.clone(),
        title: None,
    })
}

pub(crate) fn run_scheduled(paths: &Paths) -> Result<(), String> {
    refresh_marked(paths, false)
}

pub(crate) fn refresh_marked(paths: &Paths, skip_active: bool) -> Result<(), String> {
    let list = Accounts::load(paths)?;
    let mut failed = false;
    for account in list.entries.iter().filter(|a| a.scheduled()) {
        if skip_active && list.active.as_ref() == Some(&account.url) {
            continue;
        }
        if refresh_one(paths, &account.url, skip_active, super::fetch_subscription).is_err() {
            failed = true;
        }
    }
    if failed {
        Err("Не удалось обновить одну или несколько подписок".into())
    } else {
        Ok(())
    }
}

fn refresh_one(
    paths: &Paths,
    url: &str,
    skip_active: bool,
    fetch: impl FnOnce(&str, u64, bool) -> Result<Subscription, String>,
) -> Result<(), String> {
    let enabled = |list: &Accounts| list.entries.iter().any(|a| a.url == url && a.scheduled());
    if !skip_active {
        let _lock = super::update_lock(paths)?;
        let list = Accounts::load(paths)?;
        if !enabled(&list) {
            return Ok(());
        }
        if list.active.as_deref() == Some(url) {
            return super::update_locked(paths, list, UpdateRequest::default());
        }
    }
    if !url.starts_with("https://") {
        return Err("Требуется HTTPS".into());
    }
    // Avoid holding the update lock while downloading an inactive subscription.
    let Subscription { body, format, usage, title } = fetch(url, 20, false)?;
    let clash = matches!(format, Format::Clash(_));
    drop(format);
    let _lock = super::acquire_update_lock(paths, std::time::Duration::from_secs(10))?;
    let mut list = Accounts::load(paths)?;
    if !enabled(&list) || list.active.as_deref() == Some(url) {
        return Ok(());
    }
    list.apply_metadata(url, usage, title);
    let account = list.ensure(url);
    account.updated_at = now();
    let cache = account.cache(paths);
    let data = serde_json::to_string(&(body, clash)).map_err(|e| e.to_string())?;
    super::save_config(paths, vec![(cache, data), list.file(paths)?])
}

#[test]
fn scheduled_selection_keeps_active_profile_untouched() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: home.0.clone(),
        mihomo_bin: home.0.join("missing"),
    };
    let active = "https://active.invalid";
    let other = "https://other.invalid";
    fs::write(paths.subscription_url(), active).unwrap();
    fs::write(paths.config_yaml(), "original").unwrap();
    fs::write(paths.autoupdate_hours(), "2").unwrap();
    let mut list = Accounts::load(&paths).unwrap();
    assert!(list.ensure(active).scheduled());
    assert!(!list.ensure(other).scheduled());
    refresh_marked(&paths, true).unwrap();
    list.ensure(active).scheduled = Some(false);
    list.save(&paths).unwrap();
    run_scheduled(&paths).unwrap();
    list.ensure(other).scheduled = Some(true);
    list.save(&paths).unwrap();
    refresh_one(&paths, other, false, |_, _, _| {
        Ok(Subscription {
            body: "candidate".into(),
            format: Format::Clash(None),
            usage: Usage::default(),
            title: Some("Test".into()),
        })
    })
    .unwrap();
    let mut list = Accounts::load(&paths).unwrap();
    let account = list.ensure(other);
    assert_eq!(account.name, "Test");
    assert!(account.updated_at.is_some());
    let cached = snapshot(&paths, account).unwrap();
    assert_eq!(cached.body, "candidate");
    assert!(matches!(cached.format, Format::Clash(None)));
    assert_eq!(fs::read_to_string(account.cache(&paths)).unwrap(), r#"["candidate",true]"#);
    account.scheduled = Some(false);
    assert!(snapshot(&paths, account).is_none());
    assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), "original");
    assert_eq!(
        fs::read_to_string(paths.subscription_url()).unwrap(),
        active
    );
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn needs_setup(paths: &Paths) -> bool {
    // Treat unreadable profiles and catalogues as existing user data.
    [paths.config_yaml(), paths.cfg_dir.join("meowz/config.yaml")]
        .iter().all(|p| matches!(fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound))
        && Accounts::load(paths).is_ok_and(|a| a.entries.is_empty())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn setup(paths: &Paths, url: &str, preset: &str) -> Result<(), &'static str> {
    paths
        .ensure_cfg_dir()
        .map_err(|_| "Нет доступа к каталогу настроек")?;
    let _lock =
        super::update_lock(paths).map_err(|_| "Идёт обновление. Повторите попытку позже")?;
    if !needs_setup(paths) {
        return Err("Профиль уже настроен. Закройте окно и откройте меню трея");
    }
    let list = Accounts::load(paths).map_err(|_| "Не удалось прочитать подписки")?;
    super::update_locked(paths, list, UpdateRequest {
        url: Some(url),
        preset: Some(preset),
        apply: super::Apply::SaveOnly { timeout: 60 },
        ..Default::default()
    })
    .map_err(|error| {
        // Network and validator diagnostics can contain the subscription URL.
        if error.starts_with("Истекло") || error.starts_with("Не удалось подключиться")
        {
            "Сервер не отвечает. Проверьте сеть и повторите попытку"
        } else if error.starts_with("Не удалось запустить") {
            "Не удалось запустить mihomo для проверки. Проверьте установку"
        } else {
            "Не удалось применить подписку. Проверьте ссылку и пресет"
        }
    })
}

#[test]
fn only_successful_downloads_advance_subscription_time() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("missing"),
    };
    let url = "https://example.invalid/sub";
    let mut list = Accounts::default();
    list.ensure(url).updated_at = Some(42);
    list.apply_metadata(url, Usage::default(), Some("Renamed".into()));
    assert_eq!(list.entries[0].updated_at, Some(42));
    for cached in [true, false] {
        let file = list
            .refreshed(&paths, url, Usage::default(), None, cached)
            .unwrap();
        super::save_config(&paths, vec![file]).unwrap();
        list = Accounts::load(&paths).unwrap();
        let updated = list.entries[0].updated_at.unwrap();
        if cached {
            assert_eq!(updated, 42);
        } else {
            assert!(updated > 42);
        }
    }
}
