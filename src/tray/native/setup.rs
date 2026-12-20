use super::{appearance, preferences, Paths, UserEvent};
use crate::{config::accounts, paths::write_utf8_file, system};
use std::{cell::RefCell, fs, thread};
use tao::event_loop::EventLoopProxy;

#[cfg(windows)]
#[path = "setup_win.rs"]
mod ui;

use crate::presets::Preset;

fn label(preset: Preset) -> &'static str {
    match preset {
        Preset::SmartRu => "smart-ru · Рекомендуется",
        other => other.name(),
    }
}

fn detail(preset: Preset) -> &'static str {
    match preset {
        Preset::SmartRu => "Российские сайты напрямую, зарубежные через VPN.",
        Preset::SmartRuLite => "Как smart-ru, без игровых списков. Меньше памяти.",
        Preset::Custom => "База для своих правил. Основной трафик через VPN.",
        Preset::Provider => "Группы и правила из Clash-подписки, .ru напрямую.",
    }
}

type Proxy = EventLoopProxy<UserEvent>;
thread_local! { static SENDER: RefCell<Option<Proxy>> = const { RefCell::new(None) }; }

pub(super) enum Event {
    Show,
    Action(i32, usize, bool, bool),
    Pasted(u64, Result<String, &'static str>),
    Saved,
    Done(Result<(), &'static str>),
}

extern "C" fn action(id: i32, index: usize, startup: bool, connect: bool) {
    SENDER.with_borrow(|slot| {
        if let Some(proxy) = slot {
            let _ = proxy.send_event(UserEvent::Setup(Event::Action(id, index, startup, connect)));
        }
    });
}

#[derive(Default)]
pub(super) struct Window {
    visible: bool,
    pasting: bool,
    paste_id: u64,
    connecting: bool,
    saved: bool,
    url: Option<String>,
}

impl Window {
    pub fn new(paths: &Paths, proxy: &Proxy) -> Self {
        SENDER.replace(Some(proxy.clone()));
        let mut window = Self::default();
        window.reopen(paths, proxy);
        window
    }
    pub fn pending(&self) -> bool {
        self.visible
    }
    pub fn connecting(&self) -> bool {
        self.connecting
    }
    pub fn reopen(&mut self, paths: &Paths, proxy: &Proxy) -> bool {
        if !self.visible && !accounts::needs_setup(paths) {
            return false;
        }
        self.visible = true;
        let _ = proxy.send_event(UserEvent::Setup(Event::Show));
        true
    }
    fn render(&self, status: &str) {
        if self.visible {
            ui::update(
                status,
                self.pasting || self.connecting,
                self.url.is_some(),
                self.saved,
            );
        }
    }
    pub fn handle(&mut self, event: Event, paths: &Paths, proxy: &Proxy, busy: bool) {
        match event {
            Event::Show => {
                let index = initial_preset(paths);
                ui::show(appearance::tweed(), index);
            }
            Event::Action(0, ..) => {
                self.visible = false;
                self.pasting = false;
                self.url = None;
                if !self.connecting {
                    self.saved = false;
                }
            }
            Event::Pasted(id, result) => {
                if !self.pasting || id != self.paste_id {
                    return;
                }
                self.pasting = false;
                let status = match result {
                    Ok(url) => {
                        self.url = Some(url);
                        "Ссылка добавлена. Название получим от провайдера."
                    }
                    Err(e) => e,
                };
                self.render(status);
            }
            Event::Saved => {
                self.saved = true;
                self.url = None;
                self.render("Профиль проверен. Подключаем VPN…");
            }
            Event::Done(result) => {
                self.connecting = false;
                if result.is_ok() || !self.visible {
                    if self.visible {
                        ui::close();
                    }
                    self.visible = false;
                    self.saved = false;
                    self.url = None;
                    if let Err(e) = result {
                        let _ = proxy.send_event(UserEvent::Notice(e, true));
                    }
                } else if let Err(e) = result {
                    self.render(e);
                }
            }
            Event::Action(..) if !self.visible || self.pasting || self.connecting => {}
            Event::Action(1, ..) if !self.saved => {
                self.pasting = true;
                self.paste_id += 1;
                let id = self.paste_id;
                self.url = None;
                self.render("Читаем буфер обмена…");
                let reply = proxy.clone();
                thread::spawn(move || {
                    let _ = reply.send_event(UserEvent::Setup(Event::Pasted(
                        id,
                        preferences::clipboard(),
                    )));
                });
            }
            Event::Action(2, index, startup, connect) => {
                if busy {
                    self.render("Дождитесь завершения операции в трее");
                    return;
                }
                let Some(&preset) = Preset::ALL.get(index) else {
                    return;
                };
                if !self.saved && self.url.is_none() {
                    return;
                }
                self.connecting = true;
                self.render(if self.saved {
                    "Подключаем VPN…"
                } else {
                    "Загружаем подписку и проверяем профиль…"
                });
                let url = self.url.clone();
                let paths = paths.clone();
                let reply = proxy.clone();
                thread::spawn(move || {
                    let result = (|| {
                        if let Some(url) = url {
                            accounts::setup(&paths, &url, preset.name())?;
                            let _ = reply.send_event(UserEvent::Setup(Event::Saved));
                        }
                        configure(&paths, startup, connect)?;
                        if system::cmd_on(&paths, true) != 0 {
                            return Err("Не удалось запустить VPN. Проверьте права и службу.");
                        }
                        if !crate::api::wait_for_api(&paths) {
                            return Err("Ядро не ответило. Проверьте статус VPN в трее.");
                        }
                        Ok(())
                    })();
                    let _ = reply.send_event(UserEvent::Setup(Event::Done(result)));
                    let state = super::fetch_state(&paths, &super::cached_update(&paths));
                    let _ = reply.send_event(UserEvent::StateUpdated(state));
                });
            }
            _ => {}
        }
    }
}

fn initial_preset(paths: &Paths) -> usize {
    let preset = crate::paths::read_trimmed(&paths.preset_txt());
    Preset::ALL
        .iter()
        .position(|p| Some(p.name()) == preset.as_deref())
        .unwrap_or(0)
}

fn configure(paths: &Paths, startup: bool, connect: bool) -> Result<(), &'static str> {
    let mode = if startup { "on" } else { "off" };
    let code = system::cmd_tray(paths, &["autostart".into(), mode.into()]);
    #[cfg(windows)]
    preferences::refresh_startup();
    if code != 0 || preferences::startup() != Some(startup) {
        return Err("Не удалось настроить автозапуск. Проверьте права.");
    }
    set_connect(paths, connect).map_err(|_| "Не удалось сохранить автоподключение")
}

fn set_connect(paths: &Paths, enabled: bool) -> std::io::Result<()> {
    let path = paths.cfg_dir.join(preferences::CONNECT);
    if enabled {
        write_utf8_file(&path, "1\n")?;
    } else if path.try_exists()? {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod ui {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn ml_setup_show(
            tweed: bool,
            index: usize,
            labels: *const c_char,
            callback: extern "C" fn(i32, usize, bool, bool),
        );
        fn ml_setup_update(status: *const c_char, busy: bool, ready: bool, saved: bool);
        fn ml_setup_close();
    }
    pub fn show(tweed: bool, index: usize) {
        let options = super::Preset::ALL;
        let data = (options.map(super::label), options.map(super::detail));
        let labels = CString::new(serde_json::to_string(&data).unwrap()).unwrap();
        unsafe { ml_setup_show(tweed, index, labels.as_ptr(), super::action) }
    }
    pub fn update(status: &str, busy: bool, ready: bool, saved: bool) {
        let status = CString::new(status).unwrap();
        unsafe { ml_setup_update(status.as_ptr(), busy, ready, saved) }
    }
    pub fn close() {
        unsafe { ml_setup_close() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (crate::paths::PrivateDir, Paths) {
        let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: home.0.clone(),
            mihomo_bin: home.0.join("missing"),
        };
        (home, paths)
    }
    #[test]
    fn config_without_url_survives_late_setup_submission() {
        let (_home, p) = fixture();
        assert!(accounts::needs_setup(&p));
        fs::write(p.preset_txt(), "custom").unwrap();
        fs::write(p.config_yaml(), "original").unwrap();
        assert!(!accounts::needs_setup(&p));
        assert!(accounts::setup(&p, "https://test.invalid", "smart-ru")
            .unwrap_err()
            .contains("уже настроен"));
        assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), "original");
        assert_eq!(crate::presets::get_preset(&p), "custom");
        assert!(!p.subscription_url().exists());
        assert!(!p.cfg_dir.join("subscriptions.json").exists());
    }
    #[test]
    fn existing_or_unreadable_data_suppresses_setup() {
        let (_home, p) = fixture();
        fs::write(p.subscription_url(), "https://test.invalid").unwrap();
        assert!(!accounts::needs_setup(&p));
        accounts::Accounts::load(&p).unwrap().save(&p).unwrap();
        fs::remove_file(p.subscription_url()).unwrap();
        assert!(!accounts::needs_setup(&p));
        let file = p.cfg_dir.join("subscriptions.json");
        fs::write(&file, "{").unwrap();
        assert!(!accounts::needs_setup(&p));
        fs::write(&file, "[]").unwrap();
        assert!(accounts::needs_setup(&p));
        write_utf8_file(&p.cfg_dir.join("meowz/config.yaml"), "original").unwrap();
        assert!(!accounts::needs_setup(&p));
    }
    #[test]
    fn smart_ru_is_only_a_suggestion_for_a_new_profile() {
        let (_home, p) = fixture();
        assert_eq!(Preset::ALL[initial_preset(&p)], Preset::SmartRu);
        assert!(!p.preset_txt().exists());
        assert_eq!(crate::presets::get_preset(&p), "provider");
        for preset in Preset::ALL {
            fs::write(p.preset_txt(), preset.name()).unwrap();
            assert_eq!(Preset::ALL[initial_preset(&p)], preset);
        }
    }
    #[test]
    fn connection_preference_is_idempotent() {
        let (_home, p) = fixture();
        for enabled in [false, true, true, false, false] {
            set_connect(&p, enabled).unwrap();
            assert_eq!(p.cfg_dir.join(preferences::CONNECT).exists(), enabled);
        }
    }
}
