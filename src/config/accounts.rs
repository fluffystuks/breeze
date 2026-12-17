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
        if let Some(t) = self.expire {
            // Gregorian date from days since Unix epoch (civil_from_days).
            let z = t / 86400 + 719468;
            let d = z % 146097;
            let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
            let day = d - (365 * y + y / 4 - y / 100);
            let m = (5 * day + 2) / 153;
            let date = day - (153 * m + 2) / 5 + 1;
            let month = (m + 2) % 12 + 1;
            let year = z / 146097 * 400 + y + u64::from(month <= 2);
            labels.push(format!(
                "До {date:02}.{month:02}.{year} {:02}:{:02} UTC",
                t / 3600 % 24,
                t / 60 % 60
            ));
        }
        labels
    }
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
}
impl Account {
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
    ) -> Result<(PathBuf, String), String> {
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
    let cached = list
        .entries
        .iter()
        .find(|a| a.url == url)
        .and_then(|a| snapshot(paths, a));
    let cached_path = cached.as_ref().and_then(|_| {
        list.entries
            .iter()
            .find(|a| a.url == url)
            .map(|a| a.cache(paths))
    });
    let result = super::update_locked(paths, Some(url), preset, None, true, list, cached);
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
    assert_eq!(u.labels()[1], "До 29.02.2024 00:00 UTC");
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
        list.refreshed(&paths, next, Usage::parse(Some("expire=100")), None)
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
    let (_, _, usage, title) = super::fetch_subscription(url, 8, false).ok()?;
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

fn snapshot(paths: &Paths, account: &Account) -> Option<(String, bool, Usage, Option<String>)> {
    if !account.scheduled() {
        return None;
    }
    let hours = crate::paths::read_trimmed(&paths.autoupdate_hours())?
        .parse::<u64>()
        .ok()?;
    let path = account.cache(paths);
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    if !(1..=168).contains(&hours) || age.as_secs() >= hours * 3600 {
        return None;
    }
    let (body, clash) = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    Some((body, clash, account.usage.clone(), None))
}

pub(crate) fn run_scheduled(paths: &Paths) -> Result<(), String> {
    let list = Accounts::load(paths)?;
    let mut failed = false;
    for account in list.entries.iter().filter(|a| a.scheduled()) {
        if refresh_one(paths, &account.url, super::fetch_subscription).is_err() {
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
    fetch: impl FnOnce(&str, u64, bool) -> Result<(String, bool, Usage, Option<String>), String>,
) -> Result<(), String> {
    let enabled = |list: &Accounts| list.entries.iter().any(|a| a.url == url && a.scheduled());
    {
        let _lock = super::update_lock(paths)?;
        let list = Accounts::load(paths)?;
        if !enabled(&list) {
            return Ok(());
        }
        if list.active.as_deref() == Some(url) {
            return super::update_locked(paths, None, None, None, true, list, None);
        }
    }
    if !url.starts_with("https://") {
        return Err("Требуется HTTPS".into());
    }
    // Avoid holding the update lock while downloading an inactive subscription.
    let (body, clash, usage, title) = fetch(url, 20, false)?;
    let _lock = super::update_lock(paths)?;
    let mut list = Accounts::load(paths)?;
    if !enabled(&list) || list.active.as_deref() == Some(url) {
        return Ok(());
    }
    list.apply_metadata(url, usage, title);
    let cache = list.ensure(url).cache(paths);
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
    list.ensure(active).scheduled = Some(false);
    list.save(&paths).unwrap();
    run_scheduled(&paths).unwrap();
    list.ensure(other).scheduled = Some(true);
    list.save(&paths).unwrap();
    refresh_one(&paths, other, |_, _, _| {
        Ok((
            "candidate".into(),
            true,
            Usage::default(),
            Some("Test".into()),
        ))
    })
    .unwrap();
    let mut list = Accounts::load(&paths).unwrap();
    let account = list.ensure(other);
    assert_eq!(account.name, "Test");
    assert_eq!(snapshot(&paths, account).unwrap().0, "candidate");
    account.scheduled = Some(false);
    assert!(snapshot(&paths, account).is_none());
    assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), "original");
    assert_eq!(
        fs::read_to_string(paths.subscription_url()).unwrap(),
        active
    );
}
