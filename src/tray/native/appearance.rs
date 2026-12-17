use super::{Paths, TrayState};
use std::cell::{Cell, RefCell};
use tray_icon::menu::{Menu, MenuItemKind};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum Appearance {
    #[default]
    Native,
    Tweed,
}
use Appearance::*;

thread_local! {
    static CURRENT:Cell<Appearance>=const { Cell::new(Native) };
    static MODEL:RefCell<Option<(Menu,&'static str)>>=const { RefCell::new(None) };
}

pub(super) fn tweed() -> bool {
    CURRENT.get() == Tweed
}
pub(super) fn load(paths: &Paths) {
    let value = std::fs::read_to_string(paths.cfg_dir.join("appearance.txt")).unwrap_or_default();
    CURRENT.set(if value.trim() == "tweed" {
        Tweed
    } else {
        Native
    });
}
pub(super) fn save(paths: &Paths, value: &str) -> std::io::Result<()> {
    let theme = if value == "tweed" { Tweed } else { Native };
    crate::paths::write_utf8_file(
        &paths.cfg_dir.join("appearance.txt"),
        if theme == Tweed { "tweed" } else { "native" },
    )?;
    CURRENT.set(theme);
    Ok(())
}

// Keep the same menu tree for both presenters. Only flatten it when opening Tweed.
pub(super) fn present(menu: Menu, st: &TrayState) -> Option<Box<dyn tray_icon::menu::ContextMenu>> {
    if tweed() {
        MODEL.with(|m| *m.borrow_mut() = Some((menu, st.light())));
        None
    } else {
        MODEL.with(|m| m.borrow_mut().take());
        Some(Box::new(menu))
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
}
fn rows(items: Vec<MenuItemKind>) -> Vec<Row> {
    items
        .into_iter()
        .map(|item| {
            let mut r = Row::default();
            match item {
                MenuItemKind::MenuItem(i) => {
                    r.id = i.id().0.clone();
                    r.title = i.text();
                    r.enabled = i.is_enabled();
                }
                MenuItemKind::Check(i) => {
                    r.id = i.id().0.clone();
                    r.title = i.text();
                    r.enabled = i.is_enabled();
                    r.checked = i.is_checked();
                }
                MenuItemKind::Submenu(i) => {
                    r.title = i.text();
                    r.enabled = i.is_enabled();
                    r.children = rows(i.items());
                    if let Some((title, value)) = r.title.split_once(" · ") {
                        r.value = value.into();
                        r.title = title.into();
                    }
                }
                _ => r.id = "separator".into(),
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
pub(super) fn set_light(light: &'static str) {
    MODEL.with(|m| {
        if let Some((_, status)) = m.borrow_mut().as_mut() {
            *status = light;
        }
    });
}
pub(super) fn snapshot() -> Option<Vec<Row>> {
    MODEL.with(|m| {
        let model = m.borrow();
        let (menu, status) = model.as_ref()?;
        let mut list = rows(menu.items());
        list.first_mut()?.value = status.to_string();
        list.insert(
            1,
            Row {
                id: "separator".into(),
                ..Default::default()
            },
        );
        if let Some(i) = list.iter().position(|r| r.id == "vpn_off") {
            if i > 2 && list[i - 1].id.starts_with("mode:") {
                list.swap(i - 1, i);
            }
        }
        list.dedup_by(|a, b| a.id == "separator" && b.id == "separator");
        Some(list)
    })
}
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
