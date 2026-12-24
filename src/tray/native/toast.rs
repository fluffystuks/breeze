use super::{UserEvent, VERSION};
#[path = "drift.rs"]
mod drift;
use drift::{timing, Drift, Frame};
use std::time::{Duration, Instant};
use tao::event_loop::{ControlFlow, EventLoopProxy};

#[cfg(target_os = "macos")]
#[path = "toast_mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "toast_win.rs"]
mod platform;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Success,
    UpToDate,
    Inactive,
    Available,
    #[cfg(any(windows, target_os = "macos"))]
    Switch,
    Warning,
    Error,
    Pending,
}
#[cfg(windows)]
pub(super) use platform::draw_lamp;
use Kind::*;

#[derive(PartialEq, Debug)]
pub(super) enum Action {
    Upgrade,
    #[cfg(any(windows, target_os = "macos"))]
    Switch(Box<super::tools::SwitchRequest>),
}

#[derive(PartialEq, Debug)]
pub(super) struct Toast {
    action: Option<Action>,
    kind: Kind,
    title: &'static str,
    detail: String,
    status: &'static str,
}

impl Toast {
    fn new(
        kind: Kind,
        title: &'static str,
        detail: impl Into<String>,
        status: &'static str,
    ) -> Self {
        Self {
            action: None,
            kind,
            title,
            detail: detail.into(),
            status,
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn visible_in(&self, mode: super::preferences::Notifications) -> bool {
        use super::preferences::Notifications::*;
        match self.kind {
            Error | Pending | Switch | UpToDate => true,
            Available | Warning => mode != Errors,
            Success | Inactive => mode == All,
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn settings_error(reason: &str) -> Self {
        Self::new(Error, "Не удалось выполнить действие", reason, "ERR")
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn completed(message: &'static str) -> Self {
        Self::new(Success, message, "", "OK")
    }
    fn colors(&self) -> (u32, u32) {
        match self.kind {
            Success | UpToDate => (drift::GREEN, 0x9ABA7A),
            Inactive => (drift::OFF, 0xA19884),
            #[cfg(any(windows, target_os = "macos"))]
            Switch => (0xCC9547, 0xDBB276),
            Available | Warning | Pending => (0xCC9547, 0xDBB276),
            Error => (0xB44E39, 0xD47C66),
        }
    }
    fn duration(&self) -> Option<Duration> {
        Some(match self.kind {
            Success => timing::SUCCESS,
            UpToDate => timing::UP_TO_DATE,
            Inactive => timing::DISCONNECTED,
            Available => timing::UPDATE,
            Warning => timing::WARNING,
            Error => timing::ERROR,
            #[cfg(any(windows, target_os = "macos"))]
            Switch => return None,
            Pending => return None,
        })
    }
    pub(super) fn connected(server: &str, delay: Option<u64>) -> Self {
        let mut detail = String::new();
        // Only short display names. Exclude addresses, credentials and opaque identifiers.
        if !matches!(server, "DIRECT" | "REJECT" | "GLOBAL" | "PASS")
            && server.chars().any(|c| c.is_alphabetic())
            && server.chars().count() <= 64
            && server
                .chars()
                .all(|c| c.is_alphabetic() || c.is_ascii_digit() || " -_()".contains(c))
            && server
                .split_whitespace()
                .all(|p| p.chars().count() <= 24 && !p.to_ascii_lowercase().contains("token"))
        {
            detail.push_str(server.trim());
        }
        if let Some(ms) = delay.filter(|d| *d > 0) {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            detail.push_str(&format!("{ms} мс"));
        }
        Self::new(Success, "Подключено", detail, "ON")
    }
    pub(super) fn off() -> Self {
        Self::new(Inactive, "Отключено", "", "OFF")
    }
    pub(super) fn subscription(n: Option<usize>) -> Self {
        Self::new(
            Success,
            "Подписка обновлена",
            n.map(|v| format!("Доступно серверов: {v}"))
                .unwrap_or_default(),
            "OK",
        )
    }
    pub(super) fn subscription_error(reason: &'static str) -> Self {
        Self::new(Error, "Не удалось обновить подписку", reason, "ERR")
    }
    pub(super) fn connection_error(reason: &'static str) -> Self {
        Self::new(Error, "Не удалось подключиться", reason, "ERR")
    }
    pub(super) fn updated() -> Self {
        Self::new(
            Success,
            "Клиент обновлён",
            format!("Версия {VERSION}"),
            "OK",
        )
    }
    pub(super) fn upgrade_failed(message: &'static str) -> Self {
        Self::new(Error, message, "", "ERR")
    }
    fn checking() -> Self {
        Self::new(
            Pending,
            "Проверяем обновления…",
            format!("Версия {VERSION}"),
            "WAIT",
        )
    }
    pub(super) fn current() -> Self {
        Self::new(
            UpToDate,
            "Установлен актуальный клиент",
            format!("Версия {VERSION}"),
            "OK",
        )
    }
    pub(super) fn available(version: &str) -> Self {
        let mut toast = Self::new(
            Available,
            "Доступна новая версия",
            format!("{VERSION} → {version}"),
            "NEW",
        );
        toast.action = Some(Action::Upgrade);
        toast
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn switch(request: super::tools::SwitchRequest) -> Self {
        let (title, detail) = match request.target {
            super::Core::MeowZ => ("Переключиться на Breeze Core?", format!(
                "Экспериментальное ядро · {}. Связь может прерваться. Если запуск недоступен, сохранится только выбор ядра.", request.preset)),
            super::Core::Mihomo => ("Вернуться к mihomo?", "VPN может ненадолго отключиться.".into()),
        };
        let mut toast = Self::new(Switch, title, detail, "VPN");
        toast.action = Some(Action::Switch(Box::new(request)));
        toast
    }
    fn check_error() -> Self {
        Self::new(
            Warning,
            "Не удалось проверить обновления",
            "Не удалось получить версию с GitHub",
            "ERR",
        )
    }
    fn priority(&self) -> u8 {
        match (self.kind, self.status) {
            #[cfg(any(windows, target_os = "macos"))]
            (Switch, _) => 3,
            (Error, _) => 3,
            (_, "ERR") => 2,
            (Available | Warning, _) => 1,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Enter,
    Leave,
    Close,
    Upgrade,
    #[cfg(any(windows, target_os = "macos"))]
    Switch(super::Core),
}

thread_local! {
    static EVENTS: std::cell::OnceCell<EventLoopProxy<UserEvent>> = const { std::cell::OnceCell::new() };
}
fn input(value: Input) {
    EVENTS.with(|slot| {
        if let Some(proxy) = slot.get() {
            let _ = proxy.send_event(UserEvent::ToastInput(value));
        }
    });
}

#[derive(Default)]
pub(super) struct Center {
    active: Option<Toast>,
    animation: Option<Drift>,
    hovered: bool,
    #[cfg(test)]
    animate: bool,
    close: Option<Instant>,
    paused: Option<Duration>,
    check: Option<(u64, Instant)>,
    serial: u64,
    shown_pending: bool,
}

impl Center {
    pub(super) fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        EVENTS.with(|slot| {
            let _ = slot.set(proxy);
        });
        Self::default()
    }
    fn accept(&self, next: &Toast) -> bool {
        self.active
            .as_ref()
            .is_none_or(|old| old != next && old.priority() <= next.priority())
    }
    fn motion_enabled(&self) -> bool {
        #[cfg(test)]
        return self.animate;
        #[cfg(all(not(test), any(windows, target_os = "macos")))]
        return platform::motion_enabled();
        #[cfg(all(not(test), target_os = "linux"))]
        false
    }
    fn frame(&self, now: Instant) -> Option<Frame> {
        self.active.as_ref().map(|t| {
            self.animation
                .as_ref()
                .map_or_else(|| Frame::steady(t.colors().0), |a| a.sample(now))
        })
    }
    pub(super) fn show(&mut self, next: Toast) {
        if !self.accept(&next) {
            return;
        }
        let now = Instant::now();
        self.close = None;
        self.paused = None;
        self.animation = self.motion_enabled().then(|| match &self.animation {
            Some(a) => a.replace(now, next.colors().0),
            None => Drift::show(now, self.frame(now), next.colors().0),
        });
        if !cfg!(test) {
            #[cfg(any(windows, target_os = "macos"))]
            platform::show(
                &next,
                self.animation
                    .as_ref()
                    .map_or_else(|| Frame::steady(next.colors().0), |a| a.sample(now)),
            );
            #[cfg(target_os = "linux")]
            platform::show(&next);
        }
        self.active = Some(next);
        if self.animation.is_none() {
            self.start_hold(now);
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn restyle(&self) {
        if let (Some(t), Some(frame)) = (&self.active, self.frame(Instant::now())) {
            platform::show(t, frame);
        }
    }
    fn start_hold(&mut self, now: Instant) {
        let Some(duration) = self.active.as_ref().and_then(Toast::duration) else {
            return;
        };
        if self.hovered {
            self.paused = Some(duration)
        } else {
            self.close = Some(now + duration)
        }
    }
    fn dismiss(&mut self, now: Instant) {
        if self.animation.as_ref().is_some_and(|a| a.closing) {
            return;
        }
        let Some(frame) = self.frame(now) else { return };
        if !self.motion_enabled() {
            self.hide();
            return;
        }
        self.close = None;
        self.paused = None;
        self.animation = Some(Drift::exit(now, frame));
    }
    pub(super) fn hide(&mut self) {
        if self.active.take().is_some() && !cfg!(test) {
            platform::hide();
        }
        self.animation = None;
        self.hovered = false;
        self.close = None;
        self.paused = None;
    }
    pub(super) fn handle(&mut self, input: Input) -> Option<Action> {
        let active = self.active.as_mut()?;
        let now = Instant::now();
        let confirmed = match (&active.action, input) {
            (Some(Action::Upgrade), Input::Upgrade) => true,
            #[cfg(any(windows, target_os = "macos"))]
            (Some(Action::Switch(request)), Input::Switch(target)) => request.target == target,
            _ => false,
        };
        if confirmed && !self.animation.as_ref().is_some_and(|a| a.closing) {
            let action = active.action.take();
            self.hide();
            return action;
        }
        match input {
            Input::Close => self.dismiss(now),
            Input::Enter => {
                self.hovered = true;
                if let Some(t) = self.close.take() {
                    self.paused = Some(t.saturating_duration_since(now))
                }
            }
            Input::Leave => {
                self.hovered = false;
                if let Some(d) = self.paused.take() {
                    self.close = Some(now + d.max(timing::RESUME_MIN))
                }
            }
            _ => {}
        }
        None
    }
    fn advance(&mut self, now: Instant) {
        let Some(a) = self.animation.as_mut() else {
            return;
        };
        if now < a.next {
            return;
        }
        if now >= a.end && a.closing {
            self.hide();
            return;
        }
        #[cfg(any(windows, target_os = "macos"))]
        if !cfg!(test) {
            platform::apply(a.sample(now));
        }
        if now >= a.end {
            self.animation = None;
            self.start_hold(now);
        } else {
            a.next = (now + timing::FRAME).min(a.end);
        }
    }
    pub(super) fn begin(&mut self) -> Option<u64> {
        if self.check.is_some() {
            return None;
        }
        self.serial += 1;
        self.check = Some((self.serial, Instant::now()));
        self.shown_pending = false;
        Some(self.serial)
    }
    pub(super) fn finish(&mut self, id: u64, found: Option<&str>) -> bool {
        if self.check.map(|c| c.0) != Some(id) {
            return false;
        }
        self.check = None;
        match found {
            None => self.show(Toast::check_error()),
            Some("") => self.show(Toast::current()),
            Some(_) => {
                if self.active.as_ref().is_some_and(|t| t.kind == Pending) {
                    self.dismiss(Instant::now());
                }
                return true;
            }
        }
        false
    }
    // Use the existing event loop's next wakeup, never a polling thread.
    pub(super) fn schedule(&mut self, flow: &mut ControlFlow) {
        self.schedule_at(flow, Instant::now());
    }
    fn schedule_at(&mut self, flow: &mut ControlFlow, now: Instant) {
        self.advance(now);
        if self.close.is_some_and(|t| t <= now) {
            self.dismiss(now);
        }
        if let Some((id, start)) = self.check {
            if now >= start + timing::CHECK_TIMEOUT {
                self.finish(id, None);
            } else if !self.shown_pending && now >= start + timing::CHECK_DELAY {
                self.shown_pending = true;
                self.show(Toast::checking());
            }
        }
        let check = self.check.map(|(_, start)| {
            start
                + if self.shown_pending {
                    timing::CHECK_TIMEOUT
                } else {
                    timing::CHECK_DELAY
                }
        });
        *flow = self
            .close
            .into_iter()
            .chain(check)
            .chain(self.animation.as_ref().map(|a| a.next))
            .min()
            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
    }
}

#[cfg(target_os = "linux")]
mod platform {
    pub(super) fn show(t: &super::Toast) {
        super::super::notify::show(t.title);
    }
    pub(super) fn hide() {}
}

pub(super) enum Dialog {
    Upgrade(String),
    Startup,
}
impl Dialog {
    pub(super) fn ask(&self, tweed: bool) -> bool {
        #[cfg(target_os = "linux")]
        let _ = tweed;
        match self {
            Self::Upgrade(v) => {
                let text = format!("{VERSION} → {v}\nОбновить Breeze сейчас?");
                #[cfg(target_os = "linux")]
                return super::notify::confirm_upgrade(&text);
                #[cfg(not(target_os = "linux"))]
                super::notify::dialog(tweed, false, &text)
            }
            Self::Startup => {
                #[cfg(target_os = "linux")]
                return false;
                #[cfg(not(target_os = "linux"))]
                super::notify::dialog(
                    tweed,
                    true,
                    "Служба mihomo не запустилась. Проверьте конфигурацию и права запуска службы.",
                )
            }
        }
    }
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
pub(crate) fn preview(example: &str) {
    use tao::event::{Event, StartCause};
    super::appearance::load(&crate::paths::Paths::detect());
    let event_loop = super::tray_loop();
    let proxy = event_loop.create_proxy();
    let mut center = Center::new(proxy.clone());
    let mut example = Some(example.to_owned());
    let mut complete = None;
    let mut asking = false;
    event_loop.run(move |event, _, flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                let sample = example.take().unwrap();
                let t = match sample.as_str() {
                    "on" => Toast::connected("NL-01", Some(32)),
                    "minimal" => Toast::connected("", None),
                    "off" => Toast::off(),
                    "sub" => Toast::subscription(Some(12)),
                    "new" => Toast::available("9.9.9"),
                    "current" => Toast::current(),
                    "error" => {
                        Toast::connection_error("Проверьте конфигурацию и права запуска службы VPN")
                    }
                    "sub-error" => {
                        Toast::subscription_error("Проверьте подключение и профиль подписки")
                    }
                    "check-error" => Toast::check_error(),
                    "check" | "fast" => {
                        let id = center.begin().unwrap();
                        let delay = if sample == "fast" {
                            timing::PREVIEW_FAST
                        } else {
                            timing::PREVIEW_CHECK
                        };
                        complete = Some((id, Instant::now() + delay));
                        center.schedule(flow);
                        if delay < timing::CHECK_DELAY {
                            *flow = ControlFlow::WaitUntil(complete.unwrap().1);
                        }
                        return;
                    }
                    "startup" | "upgrade" => {
                        asking = true;
                        let tweed = super::appearance::tweed();
                        let proxy = proxy.clone();
                        std::thread::spawn(move || {
                            let dialog = if sample == "startup" {
                                Dialog::Startup
                            } else {
                                Dialog::Upgrade("9.9.9".into())
                            };
                            dialog.ask(tweed);
                            let _ = proxy.send_event(UserEvent::Answer(None));
                        });
                        *flow = ControlFlow::Wait;
                        return;
                    }
                    _ => {
                        eprintln!("Unknown MIHOMO_TOAST_PREVIEW");
                        *flow = ControlFlow::Exit;
                        return;
                    }
                };
                center.show(t);
            }
            Event::UserEvent(UserEvent::ToastInput(i)) => { center.handle(i); }
            Event::UserEvent(UserEvent::Answer(_)) => asking = false,
            Event::LoopDestroyed => {
                center.hide();
                return;
            }
            _ => {}
        }
        if let Some((id, when)) = complete {
            if Instant::now() >= when {
                center.finish(id, Some(""));
                complete = None;
            }
        }
        center.schedule(flow);
        if let Some((_, when)) = complete {
            if !matches!(*flow,ControlFlow::WaitUntil(t) if t<when) {
                *flow = ControlFlow::WaitUntil(when);
            }
        } else if !asking && center.active.is_none() {
            *flow = ControlFlow::Exit;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn switch_requires_matching_confirmation_and_unchanged_settings() {
        use super::super::{tools::SwitchRequest, Core, Paths};
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("mihomo"),
        };
        let prompt = || Toast::switch(SwitchRequest::new(&paths, Core::MeowZ));
        let mut c = Center::default();
        c.show(prompt());
        c.show(Toast::available("9.9.9"));
        assert!(c.close.is_none());
        assert!(c.handle(Input::Upgrade).is_none());
        assert!(c.handle(Input::Switch(Core::Mihomo)).is_none());
        assert!(c.handle(Input::Close).is_none());
        assert!(c.handle(Input::Switch(Core::MeowZ)).is_none());

        c.show(prompt());
        let Some(Action::Switch(request)) = c.handle(Input::Switch(Core::MeowZ)) else {
            panic!("expected confirmation");
        };
        assert!(c.handle(Input::Switch(Core::MeowZ)).is_none());
        std::fs::write(paths.preset_txt(), "custom").unwrap();
        assert_eq!(request.apply(&paths), Err("Ядро или пресет изменились. Повторите выбор"));
    }

    #[test]
    fn update_actions_and_timeout() {
        let mut c = Center::default();
        c.show(Toast::available("9.9.9"));
        assert!(c.handle(Input::Enter).is_none());
        assert_eq!(c.active.as_ref().unwrap().duration(), Some(Duration::from_secs(15)));
        assert!(c.close.is_none() && c.paused.is_some());
        assert!(c.handle(Input::Close).is_none());
        assert!(c.active.is_none());
        c.show(Toast::available("9.9.9"));
        assert_eq!(c.handle(Input::Upgrade), Some(Action::Upgrade));
        assert!(c.handle(Input::Upgrade).is_none());
        c.show(Toast::check_error());
        assert!(c.handle(Input::Upgrade).is_none());
        assert_eq!(c.active.unwrap().duration(), Some(timing::WARNING));
    }

    #[test]
    fn optional_and_private_details() {
        assert_eq!(Toast::connected("NL-01", Some(32)).detail, "NL-01 · 32 мс");
        for name in [
            "",
            "DIRECT",
            "10.0.0.2",
            "fd00::1",
            "https://example.com/token",
            "token abc",
            "abc@host",
            "1234567890",
            "key\nvalue",
        ] {
            assert_eq!(Toast::connected(name, Some(0)).detail, "");
        }
        assert_eq!(Toast::connected("", Some(50)).detail, "50 мс");
        assert!(Toast::subscription(None).detail.is_empty());
        assert_eq!(Toast::subscription(Some(5)).detail, "Доступно серверов: 5");
        let err = super::super::subscription_result(Err("https://example.com/secret".into()), None);
        assert!(!err.detail.contains("secret"));
    }
    #[test]
    fn check_deadlines_and_replacement() {
        let mut c = Center::default();
        let mut flow = ControlFlow::Wait;
        let id = c.begin().unwrap();
        assert!(c.begin().is_none());
        let start = c.check.unwrap().1;
        c.schedule_at(&mut flow, start + Duration::from_millis(399));
        assert!(c.active.is_none());
        c.schedule_at(&mut flow, start + timing::CHECK_DELAY);
        assert_eq!(c.active, Some(Toast::checking()));
        c.handle(Input::Enter);
        assert!(!c.finish(id, Some("")));
        assert_eq!(c.active, Some(Toast::current()));
        assert_eq!(c.paused, Some(timing::UP_TO_DATE));
        c.handle(Input::Leave);
        let end = c.close.unwrap();
        c.schedule_at(&mut flow, end);
        assert!(matches!(flow, ControlFlow::Wait));
        assert!(c.active.is_none());
    }
    #[test]
    fn fast_check_timeout_and_dialog() {
        let mut c = Center::default();
        let mut flow = ControlFlow::Wait;
        let id = c.begin().unwrap();
        assert!(c.finish(id, Some("2.0.0")));
        c.schedule(&mut flow);
        assert!(matches!(flow, ControlFlow::Wait));
        assert!(c.active.is_none());
        let id = c.begin().unwrap();
        let start = c.check.unwrap().1;
        c.schedule_at(&mut flow, start + timing::CHECK_TIMEOUT);
        assert!(!c.finish(id, Some("2.0.0")));
        assert_eq!(c.active, Some(Toast::check_error()));
        assert_eq!(c.active.unwrap().duration(), Some(timing::WARNING));
    }
    #[test]
    fn burst_deduplication_priority_and_click() {
        let mut c = Center::default();
        c.show(Toast::off());
        let deadline = c.close;
        c.show(Toast::off());
        assert_eq!(c.close, deadline);
        c.show(Toast::connection_error("Ошибка"));
        c.show(Toast::off());
        c.show(Toast::check_error());
        assert_eq!(c.active, Some(Toast::connection_error("Ошибка")));
        c.handle(Input::Enter);
        c.handle(Input::Close);
        c.handle(Input::Leave);
        let mut flow = ControlFlow::Poll;
        c.schedule(&mut flow);
        assert!(matches!(flow, ControlFlow::Wait));
        assert!(c.active.is_none());
    }

    #[test]
    fn drift_keyframes_and_interrupted_entrance() {
        let start = Instant::now();
        let show = Drift::show(start, None, drift::GREEN);
        assert_eq!(
            show.sample(start),
            Frame {
                opacity: 0.,
                y: 8.,
                lamp: drift::OFF
            }
        );
        let ignition = start + timing::IGNITION_DELAY;
        let f = show.sample(ignition);
        assert_eq!(f.lamp, drift::OFF);
        assert!(f.opacity > 0.9 && f.opacity < 1. && f.y > 0.);
        let replace = show.replace(ignition, 0xCC9547);
        assert_eq!(replace.sample(ignition), f);
        assert_eq!(replace.sample(replace.end), Frame::steady(0xCC9547));
        assert_eq!(show.sample(start + timing::ENTER).opacity, 1.);
        assert_ne!(show.sample(start + timing::ENTER).lamp, drift::GREEN);
        assert_eq!(show.sample(show.end), Frame::steady(drift::GREEN));
        let off = Drift::show(start, None, drift::OFF);
        assert_eq!(off.sample(ignition).lamp, drift::GREEN);
        assert_eq!(off.sample(off.end), Frame::steady(drift::OFF));
        let exit = Drift::exit(start, Frame::steady(drift::GREEN));
        assert_eq!(
            exit.sample(exit.end),
            Frame {
                opacity: 0.,
                y: 5.,
                lamp: drift::OFF
            }
        );
    }
    #[test]
    fn hold_starts_after_lamp_then_only_one_deadline_remains() {
        let mut c = Center {
            animate: true,
            ..Default::default()
        };
        let mut flow = ControlFlow::Wait;
        c.show(Toast::connected("", None));
        assert!(c.close.is_none());
        let end = c.animation.as_ref().unwrap().end;
        c.schedule_at(&mut flow, end);
        assert!(c.animation.is_none());
        assert_eq!(c.close, Some(end + timing::SUCCESS));
        assert!(matches!(flow,ControlFlow::WaitUntil(t) if Some(t)==c.close));
        c.schedule_at(&mut flow, end + timing::SUCCESS);
        let exit = c.animation.as_ref().unwrap();
        assert_eq!(exit.end, end + timing::SUCCESS + timing::EXIT);
        let done = exit.end;
        c.schedule_at(&mut flow, done);
        assert!(c.active.is_none() && c.animation.is_none());
        assert!(matches!(flow, ControlFlow::Wait));
    }
    #[test]
    fn replacement_hover_and_click() {
        let mut c = Center {
            animate: true,
            ..Default::default()
        };
        let mut flow = ControlFlow::Wait;
        c.show(Toast::checking());
        c.advance(c.animation.as_ref().unwrap().end);
        assert!(c.close.is_none());
        c.handle(Input::Enter);
        let before = Instant::now();
        c.show(Toast::current());
        let a = c.animation.as_ref().unwrap();
        assert_eq!(a.sample(before).opacity, 1.);
        assert_eq!(a.sample(before).y, 0.);
        assert!(a.end <= Instant::now() + timing::LAMP);
        c.schedule_at(&mut flow, a.end);
        assert!(matches!(flow, ControlFlow::Wait));
        assert_eq!(c.paused, Some(timing::UP_TO_DATE));
        c.paused = Some(Duration::ZERO);
        let resume = Instant::now();
        c.handle(Input::Leave);
        assert!(c.close.unwrap() >= resume + timing::RESUME_MIN);
        c.handle(Input::Close);
        assert!(c.animation.as_ref().unwrap().closing);
        assert!(c.close.is_none());
    }
    #[test]
    fn reduced_motion_preserves_hold() {
        let mut c = Center::default();
        for (t, hold) in [
            (Toast::off(), timing::DISCONNECTED),
            (Toast::subscription(None), timing::SUCCESS),
            (Toast::current(), timing::UP_TO_DATE),
            (Toast::check_error(), timing::WARNING),
            (Toast::connection_error(""), timing::ERROR),
        ] {
            let start = Instant::now();
            c.show(t);
            assert!(c.animation.is_none());
            assert!(c.close.unwrap() >= start + hold && c.close.unwrap() <= Instant::now() + hold);
            c.handle(Input::Close);
            assert!(c.active.is_none());
        }
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn notification_modes_filter_routine_messages() {
    use super::preferences::Notifications::*;
    for mode in [All, Quiet, Errors] {
        assert!(Toast::current().visible_in(mode));
        assert!(Toast::connection_error("error").visible_in(mode));
        assert_eq!(Toast::available("2").visible_in(mode), mode != Errors);
        assert_eq!(Toast::off().visible_in(mode), mode == All);
        assert_eq!(Toast::connected("", None).visible_in(mode), mode == All);
        assert_eq!(Toast::subscription(None).visible_in(mode), mode == All);
    }
}
