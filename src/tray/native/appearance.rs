use super::{
    menu::{self, Entry},
    Paths, TrayState,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum Appearance {
    #[default]
    Native,
    Tweed,
}
use Appearance::*;

struct TweedModel {
    paths: Paths,
    state: Arc<TrayState>,
    toggle_failed: bool,
    notice: String,
    light: &'static str,
}

#[derive(Default)]
struct NativeItems {
    header: Option<MenuItem>,
    #[cfg(target_os = "linux")]
    nodes: Vec<CheckMenuItem>,
}

thread_local! {
    static CURRENT:Cell<Appearance>=const { Cell::new(Native) };
    static MODEL: RefCell<Option<TweedModel>> = const { RefCell::new(None) };
    static NATIVE: RefCell<NativeItems> = RefCell::new(NativeItems::default());
}

pub(super) fn tweed() -> bool {
    CURRENT.get() == Tweed
}
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn load(paths: &Paths) {
    if let Ok(value) = crate::system::tray_mode(paths) {
        CURRENT.set(if value == "tweed" { Tweed } else { Native });
    }
}
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn save(paths: &Paths, value: &str) -> std::io::Result<()> {
    crate::system::set_tray_mode(paths, value)?;
    CURRENT.set(if value == "tweed" { Tweed } else { Native });
    Ok(())
}

fn append_native(handles: &mut NativeItems, entries: Vec<Entry>, append: &dyn Fn(&dyn IsMenuItem)) {
    for entry in entries {
        match entry {
            Entry::Item {
                id,
                title,
                enabled,
                checked: None,
            } => {
                let header = id == "hdr";
                let item = MenuItem::with_id(id, title, enabled, None);
                append(&item);
                if header {
                    handles.header = Some(item);
                }
            }
            Entry::Item {
                id,
                title,
                enabled,
                checked: Some(checked),
            } => {
                #[cfg(target_os = "linux")]
                let node = id.starts_with("node:");
                let item = CheckMenuItem::with_id(id, title, enabled, checked, None);
                append(&item);
                #[cfg(target_os = "linux")]
                if node {
                    handles.nodes.push(item);
                }
            }
            Entry::Separator => append(&PredefinedMenuItem::separator()),
            Entry::Submenu(title, children) => {
                let submenu = Submenu::new(title, true);
                append_native(handles, children, &|item| {
                    let _ = submenu.append(item);
                });
                append(&submenu);
            }
        }
    }
}

pub(super) fn present(
    paths: &Paths,
    state: &Arc<TrayState>,
    toggle_failed: bool,
    notice: &str,
    light: &'static str,
) -> Option<Box<dyn tray_icon::menu::ContextMenu>> {
    if tweed() {
        NATIVE.with(|items| items.take());
        let previous = MODEL.with(|m| {
            m.replace(Some(TweedModel {
                paths: paths.clone(),
                state: state.clone(),
                toggle_failed,
                notice: notice.into(),
                light,
            }))
        });
        if let Some(old) = previous {
            refresh_transition(old.light, light);
        }
        None
    } else {
        if MODEL.with(|m| m.borrow_mut().take()).is_some() {
            #[cfg(target_os = "macos")]
            super::panel::close();
            #[cfg(windows)]
            super::tweed_win::close();
        }
        let native = Menu::new();
        let menu = menu::build_menu(paths, state, toggle_failed, notice);
        let mut handles = NativeItems::default();
        append_native(&mut handles, menu, &|item| {
            let _ = native.append(item);
        });
        NATIVE.with(|items| items.replace(handles));
        Some(Box::new(native))
    }
}
#[derive(Clone, Default, serde::Serialize)]
pub(super) struct Row {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub checked: bool,
    pub children: Vec<Row>,
    pub value: String,
    pub settings: bool,
}
fn rows(items: Vec<Entry>) -> Vec<Row> {
    let settings = items.iter().any(|e| matches!(e, Entry::Item { id, .. } if id.starts_with("section:")));
    items
        .into_iter()
        .map(|item| {
            let mut r = Row { settings, ..Default::default() };
            match item {
                Entry::Item {
                    id,
                    title,
                    enabled,
                    checked,
                } => {
                    r.id = id;
                    r.title = title;
                    r.enabled = enabled;
                    r.checked = checked.unwrap_or(false);
                }
                Entry::Submenu(title, children) => {
                    r.title = title;
                    r.enabled = true;
                    r.children = rows(children);
                }
                Entry::Separator => r.id = "separator".into(),
            }
            if r.id.is_empty() || r.id == "check_update" || r.id.starts_with("tool:preset:") {
                if let Some((title, value)) = r.title.split_once(" · ") {
                    r.value = value.into();
                    r.title = title.into();
                }
            }
            if r.id == "hdr" {
                r.title = r.title.trim_start_matches(['●', '○', ' ']).into();
            }
            if matches!(r.id.as_str(), "vpn_on" | "vpn_off") {
                r.title = "VPN".into();
                r.checked = r.id == "vpn_off";
            }
            r
        })
        .collect()
}
// Refresh only a visible popup when entering or leaving the pending state.
fn refresh_transition(old: &str, new: &str) {
    if (old == "WAIT") == (new == "WAIT") {
        return;
    }
    #[cfg(target_os = "macos")]
    super::panel::refresh_tweed();
    #[cfg(windows)]
    super::tweed_win::refresh();
}

// Only background polls can use this path. User actions reconcile native checkmarks.
pub(super) fn update_poll(old: &TrayState, new: &Arc<TrayState>, light: &'static str) -> bool {
    if tweed() {
        let updated = MODEL.with(|model| {
            let mut model = model.borrow_mut();
            let Some(model) = model.as_mut() else {
                return false;
            };
            model.state = new.clone();
            model.toggle_failed = false;
            true
        });
        set_light(light);
        return updated;
    }
    if !old.api_ok
        || !new.api_ok
        || old.checking
        || new.checking
        || old.subscriptions_modified != new.subscriptions_modified
        || old.running != new.running
        || old.cores != new.cores
        || old.core_error != new.core_error
        || old.process_error != new.process_error
        || old.tun_enabled != new.tun_enabled
        || old.mode != new.mode
        || old.available_update != new.available_update
        || old.group != new.group
        || old.nodes != new.nodes
    {
        return false;
    }
    NATIVE.with(|items| {
        let items = items.borrow();
        let Some(header) = &items.header else {
            return false;
        };
        #[cfg(target_os = "linux")]
        if items.nodes.len() != new.nodes.len() {
            return false;
        }
        if old.server != new.server || old.delays.get(&old.server) != new.delays.get(&new.server) {
            header.set_text(menu::status_label(new));
        }
        #[cfg(target_os = "linux")]
        for (node, item) in new.nodes.iter().zip(&items.nodes) {
            if old.delays.get(node) != new.delays.get(node) {
                item.set_text(menu::node_label(new, node));
            }
            if (node == &old.current) != (node == &new.current) {
                item.set_checked(node == &new.current);
            }
        }
        true
    })
}

pub(super) fn set_light(light: &'static str) {
    let previous = MODEL.with(|m| {
        m.borrow_mut()
            .as_mut()
            .map(|model| std::mem::replace(&mut model.light, light))
    });
    if let Some(old) = previous {
        refresh_transition(old, light);
    }
}
pub(super) fn snapshot() -> Option<Vec<Row>> {
    MODEL.with(|m| {
        let model = m.borrow();
        let model = model.as_ref()?;
        let status = &model.light;
        let mut list = rows(menu::build_menu(
            &model.paths,
            &model.state,
            model.toggle_failed,
            &model.notice,
        ));
        list.first_mut()?.value = status.to_string();
        if *status == "WAIT" {
            list[0].title = "Подключение…".into();
            if let Some(toggle) = list
                .iter_mut()
                .find(|r| matches!(r.id.as_str(), "vpn_on" | "vpn_off"))
            {
                toggle.value = "WAIT".into();
                toggle.checked = true;
                toggle.enabled = false;
            }
        }
        // The subscription dates already end the header with a separator.
        if !list.get(1).is_some_and(|r| r.id == "sub_updated") {
            list.insert(1, Row {
                id: "separator".into(),
                ..Default::default()
            });
        }
        if let Some(i) = list.iter().position(|r| r.id == "vpn_off") {
            if i > 2 && list[i - 1].id.starts_with("mode:") {
                list.swap(i - 1, i);
            }
        }
        list.dedup_by(|a, b| a.id == "separator" && b.id == "separator");
        Some(list)
    })
}
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn appearance_round_trip() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("unused"),
    };
    load(&paths);
    assert!(!tweed());
    std::fs::write(dir.0.join("appearance.txt"), "unknown").unwrap();
    load(&paths);
    assert!(!tweed());
    std::fs::write(dir.0.join("mode.txt"), "direct").unwrap();
    for _ in 0..100 {
        for value in ["tweed", "native"] {
            save(&paths, value).unwrap();
            CURRENT.set(Native);
            load(&paths);
            assert_eq!(tweed(), value == "tweed");
        }
    }
    assert_eq!(
        std::fs::read_to_string(dir.0.join("mode.txt")).unwrap(),
        "direct"
    );
}

#[test]
fn tweed_preserves_actions_nodes_and_wait_state() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = crate::paths::Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("unused"),
    };
    let mut st = TrayState {
        running: true,
        api_ok: true,
        mode: "rule".into(),
        group: "PROXY".into(),
        nodes: vec!["A&B".into(), "B".into()],
        servers: vec!["A&B".into(), "B".into()],
        current: "A&B".into(),
        server: "A&B".into(),
        ..Default::default()
    };
    st.delays.insert("A&B".into(), 15);
    CURRENT.set(Tweed);
    let st = Arc::new(st);
    assert!(present(&paths, &st, false, "", "WAIT").is_none());
    let list = snapshot().unwrap();
    #[cfg(any(windows, target_os = "macos"))]
    {
        assert_eq!(list.iter().filter(|row| row.id == "servers").count(), 1);
        assert!(list.iter().any(|row| row.id == "servers" && row.title == "Выбор сервера…" && row.children.is_empty()));
        assert!(!list.iter().any(|row| row.title == "Сменить сервер"));
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mode = list.iter().position(|r| r.title == "Режим").unwrap();
        let preset = &list[mode + 1];
        assert_eq!(preset.title, "Пресет");
        assert_eq!(preset.value, "provider");
        assert_eq!(preset.children.len(), 4);
    }
    assert_eq!(list[0].title, "Подключение…");
    assert_eq!(list[2].id, "vpn_off");
    assert!(!list[2].enabled);
    assert_eq!(list[3].id, "mode:direct");
    #[cfg(any(windows, target_os = "macos"))]
    {
        std::fs::write(paths.subscription_url(), "https://example.invalid/test").unwrap();
        let with_dates = snapshot().unwrap();
        let ids: Vec<_> = with_dates.iter().take(6).map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["hdr", "sub_updated", "sub_expiry", "separator", "vpn_off", "mode:direct"]);
    }
    #[cfg(target_os = "linux")]
    {
        let nodes = &list
            .iter()
            .find(|row| row.title == "Сменить сервер")
            .unwrap()
            .children;
        assert_eq!(nodes[3].title, "A&B · 15 мс");
        assert_eq!(nodes[3].id, "node:A&B");
        assert!(nodes[3].checked && !nodes[4].checked);
    }
    assert!(list
        .iter()
        .any(|r| r.title == "Режим" && r.value == "По правилам"));
    let mut next = (*st).clone();
    next.delays.insert("A&B".into(), 42);
    next.current = "B".into();
    let next = Arc::new(next);
    assert!(update_poll(&st, &next, "WAIT"));
    #[cfg(target_os = "linux")]
    let updated = snapshot().unwrap();
    #[cfg(target_os = "linux")]
    {
        let nodes = &updated
            .iter()
            .find(|r| r.title == "Сменить сервер")
            .unwrap()
            .children;
        assert_eq!(nodes[3].title, "A&B · 42 мс");
        assert!(!nodes[3].checked && nodes[4].checked);
    }
    CURRENT.set(Native);
    MODEL.with(|m| m.borrow_mut().take());
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn grouped_settings_show_current_values() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("missing"),
    };
    std::fs::write(paths.autoupdate_hours(), "2").unwrap();
    save(&paths, "tweed").unwrap();
    load(&paths);
    let state = TrayState {
        cores: Some(super::CoreInfo::read(&paths)),
        ..Default::default()
    };
    let menu = rows(menu::build_menu(&paths, &state, false, ""));
    let list = &menu.iter().find(|r| r.title == "Настройки").unwrap().children;
    assert!(list.iter().all(|r| r.settings));
    let titles: Vec<_> = list.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, [
        "Пользовательские правила", "Подключение и трафик", "",
        "ОСНОВНЫЕ",
        "Включать трей при запуске",
        "Подключать VPN при запуске",
        "Уведомления", "Оформление", "", "ПОДКЛЮЧЕНИЕ", "Ядро VPN",
        "Обновление подписок", "", "ОБНОВЛЕНИЯ КЛИЕНТА",
        "Проверить обновления", "Проверять автоматически",
    ]);
    assert!(list.iter().filter(|r| r.id.starts_with("section:")).all(|r| !r.enabled));
    assert_eq!(list[7].value, "Tweed");
    assert_eq!(list[10].value, "mihomo");
    assert_eq!(list[11].value, "2 ч");
    assert_eq!(list[14].value, format!("v{}", crate::paths::VERSION));
    assert!(list[10].children.iter().any(|r| r.id == "tool:upgrade"));

    let mut state = state;
    let info = state.cores.as_mut().unwrap();
    info.managed = Ok(crate::core::Core::MeowZ);
    info.installed = true;
    let menu = rows(menu::build_menu(&paths, &state, false, ""));
    let list = &menu.iter().find(|r| r.title == "Настройки").unwrap().children;
    let core = list.iter().find(|r| r.title == "Ядро VPN").unwrap();
    assert!(!core.children.iter().any(|r| r.id == "tool:upgrade"));
    assert!(list.iter().any(|r| r.id == "check_update"));
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn preset_descriptions_preserve_actions_and_selection() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("missing"),
    };
    std::fs::write(paths.cfg_dir.join("preset.txt"), "smart-ru-lite").unwrap();
    let menu = rows(vec![super::tools::routing(&paths, true)]);
    let options = &menu[0].children;
    let expected = [
        ("smart-ru", "Рекомендуемый"),
        ("smart-ru-lite", "Облегчённый"),
        ("custom", "Свои правила"),
        ("provider", "Из подписки"),
    ];
    assert_eq!(options.len(), expected.len());
    for (row, (name, description)) in options.iter().zip(expected) {
        assert_eq!(row.id, format!("tool:preset:{name}"));
        assert_eq!(row.title, name);
        assert_eq!(row.value, description);
        assert_eq!(row.checked, name == "smart-ru-lite");
        assert_eq!(row.enabled, !row.checked);
    }
}
