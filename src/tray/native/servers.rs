use super::{appearance, fetch_state, Paths, TrayState, UserEvent};
use crate::{api, paths::write_utf8_file};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tao::event_loop::EventLoopProxy;

#[cfg(windows)]
#[path = "servers_win.rs"]
mod ui;

type Delays = HashMap<String, u64>;
type Favorites = BTreeSet<String>;
thread_local! { static WINDOW: RefCell<Option<Picker>> = const { RefCell::new(None) }; }

#[derive(Clone, PartialEq, serde::Serialize)]
struct Row {
    index: usize,
    favorite: bool,
    probe: bool,
    label: String,
    protocol: String,
    ping: String,
    ms: Option<u64>,
    checking: bool,
    current: bool,
}

#[derive(serde::Serialize)]
struct View {
    rows: Vec<Row>,
    status: String,
    current: String,
    total: usize,
    stars: usize,
    favorites_only: bool,
    selected: Option<usize>,
    choose: String,
    enabled: bool,
    test: bool,
    fastest: bool,
    testing: bool,
    on: bool,
}

struct Picker {
    paths: Paths,
    proxy: EventLoopProxy<UserEvent>,
    state: Arc<TrayState>,
    session: Arc<()>,
    favorites: Favorites,
    can_save: bool,
    keys: Vec<NodeInfo>,
    visible: Vec<usize>,
    query: String,
    sort: i32,
    favorites_only: bool,
    selected: Option<usize>,
    operation: Operation,
    hide_failed: bool,
    delays: Delays,
    status: String,
}

// Localized ISO region names from Foundation. Match whole tokens to avoid
// interpreting fragments of hostnames as country codes.
fn search_key(name: &str) -> String {
    use std::sync::OnceLock;
    static COUNTRIES: OnceLock<Vec<(String, String, Vec<String>)>> = OnceLock::new();
    let countries = COUNTRIES.get_or_init(|| {
        include_str!("countries.txt")
            .lines()
            .map(|line| {
                let mut words: Vec<_> = line.split('|').map(str::to_lowercase).collect();
                let flag = words[0]
                    .bytes()
                    .map(|b| char::from_u32(0x1f1e6 + u32::from(b - b'a')).unwrap())
                    .collect();
                match words[0].as_str() {
                    "us" => words.extend(["сша".into(), "usa".into()]),
                    "gb" => words.push("uk".into()),
                    "tr" => words.push("turkey".into()),
                    _ => {}
                }
                (
                    flag,
                    words.join(" "),
                    words.iter().map(|w| format!(" {w} ")).collect(),
                )
            })
            .collect()
    });
    let mut key = name.to_lowercase();
    let tokens = format!(
        " {} ",
        key.split(|c: char| !c.is_alphabetic())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    for (flag, aliases, words) in countries {
        if name.contains(flag) || words.iter().any(|w| tokens.contains(w)) {
            key.push(' ');
            key.push_str(aliases);
        }
    }
    key
}

fn read_favorites(paths: &Paths) -> Option<Favorites> {
    let file = paths.cfg_dir.join("favorites.json");
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Favorites::new()),
        _ => None,
    }
}

pub(super) fn open(paths: &Paths, state: &Arc<TrayState>, proxy: EventLoopProxy<UserEvent>) {
    if state.nodes.is_empty() {
        return;
    }
    WINDOW.with_borrow_mut(|slot| {
        if slot.is_some() {
            return;
        }
        let favorites = read_favorites(paths);
        let status = if favorites.is_none() {
            "Ошибка чтения избранного"
        } else {
            ""
        };
        *slot = Some(Picker {
            paths: paths.clone(),
            proxy,
            state: state.clone(),
            session: Arc::new(()),
            can_save: favorites.is_some(),
            favorites: favorites.unwrap_or_default(),
            keys: node_info(state),
            visible: vec![],
            query: String::new(),
            sort: 0,
            favorites_only: false,
            selected: state.nodes.iter().position(|n| n == &state.current),
            operation: Operation::Idle,
            hide_failed: true,
            delays: initial_delays(state),
            status: status.into(),
        });
    });
    ui::show(appearance::tweed());
    render();
}

pub(super) fn sync(state: &Arc<TrayState>) {
    let close = WINDOW.with_borrow_mut(|slot| {
        let Some(p) = slot else { return false };
        if !same_group(&p.state, state) {
            return true;
        }
        p.state = state.clone();
        false
    });
    if close {
        ui::close()
    } else {
        render()
    }
}

fn same_group(old: &TrayState, new: &TrayState) -> bool {
    new.api_ok
        && new.process_error.is_none()
        && new.group == old.group
        && new.nodes == old.nodes
        && new.servers == old.servers
        && new.protocols == old.protocols
        && new.subscriptions_modified == old.subscriptions_modified
        && new.cores == old.cores
}

// same_group closes the picker if any of these inputs change.
struct NodeInfo {
    search: String,
    sort: String,
    probe: bool,
    protocol: String,
}

fn node_info(state: &TrayState) -> Vec<NodeInfo> {
    let servers: HashSet<_> = state.servers.iter().collect();
    state
        .nodes
        .iter()
        .map(|name| {
            let mut search = search_key(name);
            let mut protocol = String::new();
            if let Some(kind) = state.protocols.get(name) {
                let lower = kind.to_lowercase();
                search.push(' ');
                search.push_str(&lower);
                if !name.to_lowercase().contains(&lower) {
                    protocol = kind.clone();
                }
            }
            NodeInfo {
                search,
                sort: name
                    .trim_start_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase(),
                probe: servers.contains(name),
                protocol,
            }
        })
        .collect()
}

fn visible(
    names: &[String],
    keys: &[NodeInfo],
    query: &str,
    hide_failed: bool,
    sort: i32,
    delays: &Delays,
    favorites: &Favorites,
) -> Vec<usize> {
    let mut indices: Vec<_> = (0..names.len())
        .filter(|&i| {
            keys[i].search.contains(query) && !(hide_failed && delays.get(&names[i]) == Some(&0))
        })
        .collect();
    indices.sort_by_cached_key(|&i| {
        let n = &names[i];
        let delay = if sort == 1 {
            0
        } else {
            delays
                .get(n)
                .copied()
                .filter(|d| *d > 0)
                .unwrap_or(u64::MAX)
        };
        (
            sort == 2 && !favorites.contains(n),
            delay,
            keys[i].sort.as_str(),
        )
    });
    indices
}

// Group choices (including DIRECT) stay selectable even when filtering
// failed probes. Only individual servers have meaningful probe results.
fn initial_delays(state: &TrayState) -> Delays {
    state
        .servers
        .iter()
        .filter_map(|name| state.delays.get(name).map(|&ms| (name.clone(), ms)))
        .collect()
}

fn render() {
    let view = WINDOW.with_borrow_mut(|slot| {
        let p = slot.as_mut()?;
        let names = &p.state.nodes;
        p.visible = visible(
            names,
            &p.keys,
            &p.query,
            p.hide_failed,
            p.sort,
            &p.delays,
            &p.favorites,
        );
        if p.favorites_only {
            p.visible.retain(|&i| p.favorites.contains(&names[i]));
        }
        let testing = p.operation == Operation::CheckingAll;
        let rows: Vec<_> = p
            .visible
            .iter()
            .map(|&i| {
                let n = &names[i];
                let probe = p.keys[i].probe;
                let checking = probe && (testing || p.operation == Operation::Checking(i));
                let ms = p.delays.get(n).copied();
                let current = n == &p.state.current;
                Row {
                    index: i,
                    probe,
                    checking,
                    current,
                    ms,
                    favorite: p.favorites.contains(n),
                    label: if !current && Some(n) == p.state.endpoint.as_ref() {
                        format!("↳ {n}")
                    } else {
                        n.clone()
                    },
                    protocol: p.keys[i].protocol.clone(),
                    ping: match ms {
                        _ if checking => "…".into(),
                        Some(0) | None => "—".into(),
                        Some(d) => format!("{d} мс"),
                    },
                }
            })
            .collect();
        let selected = rows
            .iter()
            .position(|r| Some(r.index) == p.selected && r.ms != Some(0));
        let choice = selected.map(|i| &rows[i]);
        let endpoint = p.state.endpoint.as_ref().unwrap_or(&p.state.current);
        let mut current = p.state.current.clone();
        if endpoint != &current {
            current.push_str(&format!(" · {endpoint}"));
        }
        if let Some(ms) = p.delays.get(endpoint).filter(|&&ms| ms > 0) {
            current.push_str(&format!(" · {ms} мс"));
        }
        Some(View {
            current,
            selected,
            testing,
            on: p.state.running && p.state.connection_ready(),
            total: names.len(),
            stars: names.iter().filter(|n| p.favorites.contains(*n)).count(),
            favorites_only: p.favorites_only,
            status: if !p.status.is_empty() {
                p.status.clone()
            } else if rows.is_empty() {
                "Серверы не найдены".into()
            } else {
                format!(
                    "{}   ·   Показано {} из {}",
                    p.state.group,
                    rows.len(),
                    names.len()
                )
            },
            choose: match choice {
                Some(r) if r.current => "Уже подключено".into(),
                Some(r) => format!("Выбрать · {}", names[r.index]),
                None => "Выберите сервер".into(),
            },
            enabled: p.operation == Operation::Idle && choice.is_some_and(|r| !r.current),
            test: p.operation == Operation::Idle && !p.state.servers.is_empty(),
            fastest: p.operation == Operation::Idle
                && rows.iter().any(|r| r.probe && r.ms != Some(0)),
            rows,
        })
    });
    if let Some(view) = view {
        ui::update(&view)
    }
}

pub(super) struct ResultEvent(Arc<()>, Outcome);
enum Outcome {
    Progress(usize, usize),
    Probe(Delays, usize, bool),
    Switch(bool),
}

fn best_visible(names: &[String], visible: &[usize], delays: &Delays) -> Option<usize> {
    visible
        .iter()
        .copied()
        .filter_map(|i| delays.get(&names[i]).filter(|&&d| d > 0).map(|d| (*d, i)))
        .min()
        .map(|(_, i)| i)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Idle,
    Switching,
    Checking(usize),
    CheckingAll,
}

enum Action {
    Switch(String),
    One(usize),
    All { auto: bool },
}

fn probe_workers(windows_meowz: bool) -> usize {
    if windows_meowz { 160 } else { 64 }
}

// Do not join stalled HTTP workers on the result path. Late replies go
// only to this run's private channel, which is dropped at the deadline.
fn probe(
    names: Vec<String>,
    timeout: Duration,
    workers: usize,
    session: &Arc<()>,
    measure: impl Fn(&str) -> u64 + Send + Sync + 'static,
    mut progress: impl FnMut(usize),
) -> Delays {
    let deadline = Instant::now() + timeout;
    let total = names.len();
    let work = Arc::new((names, AtomicUsize::new(0), measure));
    let (tx, rx) = mpsc::channel();
    for _ in 0..total.min(workers) {
        let work = work.clone();
        let tx = tx.clone();
        let window = Arc::downgrade(session);
        thread::spawn(move || {
            let (names, next, measure) = &*work;
            while Instant::now() < deadline && window.strong_count() > 1 {
                let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    break;
                };
                if tx.send((name.clone(), measure(name))).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut map = Delays::new();
    let mut last = Instant::now();
    while Instant::now() < deadline && Arc::strong_count(session) > 1 {
        let Ok((name, delay)) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        else {
            break;
        };
        map.insert(name, delay);
        if last.elapsed() >= Duration::from_millis(200) && map.len() < total {
            progress(map.len());
            last = Instant::now();
        }
    }
    map
}

impl Picker {
    fn select_fastest(&mut self, delays: &Delays) {
        if let Some(i) = best_visible(&self.state.nodes, &self.visible, delays) {
            self.selected = Some(i);
        } else {
            self.status = "Нет ответивших серверов в списке".into();
        }
    }

    fn start(&mut self, action: Action) {
        if self.operation != Operation::Idle {
            return;
        }
        (self.operation, self.status) = match &action {
            Action::Switch(_) => (Operation::Switching, "Переключение…".into()),
            Action::One(i) => (
                Operation::Checking(*i),
                format!("Проверка задержки · {}", self.state.nodes[*i]),
            ),
            Action::All { .. } => (
                Operation::CheckingAll,
                format!("Проверка задержки · 0 из {}", self.state.servers.len()),
            ),
        };
        let (paths, state, proxy, session) = (
            self.paths.clone(),
            self.state.clone(),
            self.proxy.clone(),
            self.session.clone(),
        );
        thread::spawn(move || {
            let outcome = if let Action::Switch(name) = action {
                let fresh = fetch_state(&paths, &state.available_update);
                let ok = Arc::strong_count(&session) > 1
                    && same_group(&state, &fresh)
                    && fresh.current == state.current
                    && (fresh.current == name
                        || api::switch_node(&paths, &state.group, &name).is_ok());
                let _ = proxy.send_event(UserEvent::StateUpdated(fetch_state(
                    &paths,
                    &state.available_update,
                )));
                Outcome::Switch(ok)
            } else {
                // Group probes can reset a pinned URLTest selection. Probe
                // only concrete members, with bounded parallelism.
                let auto = matches!(action, Action::All { auto: true });
                let names = match action {
                    Action::One(i) => vec![state.nodes[i].clone()],
                    _ => state.servers.clone(),
                };
                let total = names.len();
                let windows_meowz = cfg!(windows)
                    && state.cores.as_ref().is_some_and(|info| {
                        info.managed == Ok(crate::core::Core::MeowZ)
                    });
                let map = probe(
                    names,
                    // The controller gets 3 seconds, plus one for local API overhead.
                    Duration::from_secs(4),
                    probe_workers(windows_meowz),
                    &session,
                    move |name| api::measure_delay(&paths, name).unwrap_or(0),
                    |done| {
                        let _ = proxy.send_event(UserEvent::Servers(ResultEvent(
                            session.clone(),
                            Outcome::Progress(done, total),
                        )));
                    },
                );
                Outcome::Probe(map, total, auto)
            };
            let _ = proxy.send_event(UserEvent::Servers(ResultEvent(session, outcome)));
        });
    }
}
pub(super) fn finish(ResultEvent(session, outcome): ResultEvent) {
    let redraw = WINDOW.with_borrow_mut(|slot| {
        let Some(p) = slot.as_mut().filter(|p| Arc::ptr_eq(&p.session, &session)) else {
            return false;
        };
        p.status.clear();
        match outcome {
            Outcome::Progress(done, total) => {
                p.status = format!("Проверка задержки · {done} из {total}");
                ui::progress(&p.status);
                return false;
            }
            Outcome::Switch(false) => p.status = "Не удалось переключить сервер".into(),
            Outcome::Switch(true) => {}
            Outcome::Probe(map, total, auto) => {
                let done = map.len();
                if auto {
                    p.select_fastest(&map);
                } else if p.operation == Operation::CheckingAll {
                    let available = map.values().filter(|&&ms| ms > 0).count();
                    p.status = format!("Проверено {done} из {total} · доступно {available}");
                    if done < total {
                        p.status.push_str(" · время вышло");
                    }
                } else if done < total {
                    p.status = format!("Время вышло · проверено {done} из {total}");
                } else if total == 1 {
                    p.status = match map.iter().next() {
                        Some((name, delay)) if *delay > 0 => format!("{delay} мс · {name}"),
                        _ => "Сервер не ответил".into(),
                    };
                }
                p.delays.extend(map);
            }
        }
        p.operation = Operation::Idle;
        true
    });
    if redraw {
        render()
    }
}

fn action(id: i32, row: i32, text: &str) {
    WINDOW.with_borrow_mut(|slot| {
        if id == 0 {
            *slot = None;
            return;
        }
        let Some(p) = slot else { return };
        if p.operation == Operation::Idle {
            p.status.clear()
        }
        match id {
            1 => p.query = text.trim().to_lowercase(),
            2 => p.sort = row,
            3 => p.hide_failed = row == 1,
            11 | 12 => p.favorites_only = id == 12,
            4 | 5 | 8 | 10 => {
                let Some(&i) = p.visible.get(row as usize) else {
                    p.status = "Выберите строку сервера".into();
                    return;
                };
                if id == 10 {
                    if p.keys[i].probe {
                        p.start(Action::One(i));
                    }
                    return;
                }
                let name = p.state.nodes[i].clone();
                if id == 8 || id == 5 {
                    if p.delays.get(&name) == Some(&0) {
                        return;
                    }
                    p.selected = Some(i);
                    if id == 8 || name == p.state.current {
                        return;
                    }

                    p.start(Action::Switch(name));
                    return;
                }
                if !p.can_save {
                    p.status = "Ошибка чтения избранного".into();
                    return;
                }
                let mut next = p.favorites.clone();
                if !next.remove(&name) {
                    next.insert(name);
                }
                if write_utf8_file(
                    &p.paths.cfg_dir.join("favorites.json"),
                    &serde_json::to_string(&next).unwrap(),
                )
                .is_ok()
                {
                    p.favorites = next
                } else {
                    p.status = "Не удалось сохранить избранное".into()
                }
            }
            6 | 7 if p.operation == Operation::Idle && !p.state.servers.is_empty() => {
                if id == 7 {
                    if let Some(i) = best_visible(&p.state.nodes, &p.visible, &p.delays) {
                        p.selected = Some(i);
                        return;
                    }
                }
                p.start(Action::All { auto: id == 7 });
            }
            _ => {}
        }
    });
    render()
}

#[cfg(target_os = "macos")]
mod ui {
    use std::ffi::{c_char, CStr, CString};
    extern "C" {
        fn ml_servers_show(tweed: bool, callback: extern "C" fn(i32, i32, *const c_char));
        fn ml_servers_progress(status: *const c_char);
        fn ml_servers_update(data: *const c_char);
        fn ml_servers_close();
    }
    extern "C" fn callback(id: i32, row: i32, s: *const c_char) {
        super::action(
            id,
            row,
            unsafe { CStr::from_ptr(s) }.to_str().unwrap_or_default(),
        )
    }
    pub(super) fn show(tweed: bool) {
        unsafe { ml_servers_show(tweed, callback) }
    }
    pub(super) fn close() {
        unsafe { ml_servers_close() }
    }
    pub(super) fn progress(status: &str) {
        let text = CString::new(status).unwrap();
        unsafe { ml_servers_progress(text.as_ptr()) }
    }
    pub(super) fn update(view: &super::View) {
        let data = CString::new(serde_json::to_string(view).unwrap()).unwrap();
        unsafe { ml_servers_update(data.as_ptr()) }
    }
}

#[test]
fn country_and_fastest() {
    assert!(search_key("🇩🇪 Berlin").contains("германия"));
    assert!(search_key("FI-02").contains("финляндия"));
    assert!(search_key("Netherlands").contains("нидерланды"));
    let names = ["A".into(), "B".into(), "C".into()];
    assert_eq!(best_visible(&names, &[0, 1, 2], &Delays::new()), None);
    let delays = Delays::from([
        ("A".into(), 0),
        ("B".into(), 42),
        ("C".into(), 24),
        ("DIRECT".into(), 1),
    ]);
    assert_eq!(best_visible(&names, &[0, 1, 2], &delays), Some(2));
}

#[test]
fn filters_keep_unknown_and_pin_favorites() {
    let names = vec![
        "🇩🇪 Berlin".into(),
        "Alpha".into(),
        "Zurich".into(),
        "Gamma".into(),
    ];
    let keys = node_info(&TrayState {
        nodes: names.clone(),
        ..Default::default()
    });
    let delays = Delays::from([
        (names[0].clone(), 10),
        (names[1].clone(), 0),
        (names[2].clone(), 32),
    ]);
    let favorites = Favorites::from([names[2].clone()]);
    let rows = |q, hide, alpha| visible(&names, &keys, q, hide, alpha, &delays, &favorites);
    assert_eq!(rows("", true, 0), [0, 2, 3]);
    assert_eq!(best_visible(&names, &[1, 2, 3], &delays), Some(2));
    assert_eq!(best_visible(&names, &[1, 3], &delays), None);
    assert_eq!(rows("", true, 2), [2, 0, 3]);
    assert_eq!(rows("", false, 1), [1, 0, 3, 2]);
    assert_eq!(rows("герм", true, 1), [0]);
    assert!(rows("alpha", true, 1).is_empty());
}

#[test]
fn favorites_round_trip_and_corrupt_file() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("unused"),
    };
    let file = paths.cfg_dir.join("favorites.json");
    assert_eq!(read_favorites(&paths), Some(Favorites::new()));
    let names = Favorites::from(["🇫🇮 A&B".into(), "B: 2".into()]);
    write_utf8_file(&file, &serde_json::to_string(&names).unwrap()).unwrap();
    assert_eq!(read_favorites(&paths), Some(names));
    write_utf8_file(&file, "[").unwrap();
    assert_eq!(read_favorites(&paths), None);
}

#[test]
fn failed_and_untested_servers_remain_distinct() {
    let state = TrayState {
        servers: vec!["slow".into(), "new".into()],
        delays: Delays::from([("slow".into(), 0)]),
        ..Default::default()
    };
    let delays = initial_delays(&state);
    assert_eq!(delays.get("slow"), Some(&0));
    assert_eq!(delays.get("new"), None);
}

#[test]
fn mixed_choices_keep_groups_selectable_but_never_probe_them() {
    let state = TrayState {
        api_ok: true,
        group: "PROXY".into(),
        nodes: vec!["Auto".into(), "DIRECT".into(), "Berlin".into()],
        servers: vec!["Berlin".into()],
        protocols: HashMap::from([("Berlin".into(), "VLESS".into())]),
        delays: Delays::from([
            ("DIRECT".into(), 1),
            ("Berlin".into(), 35),
            ("Auto".into(), 0),
        ]),
        ..Default::default()
    };
    let delays = initial_delays(&state);
    assert_eq!(delays, Delays::from([("Berlin".into(), 35)]));
    let keys = node_info(&state);
    assert!(!keys[0].probe && !keys[1].probe && keys[2].probe);
    assert_eq!(keys[2].protocol, "VLESS");
    for (query, expected) in [("auto", 0), ("direct", 1), ("berlin", 2), ("vless", 2)] {
        assert_eq!(
            visible(
                &state.nodes,
                &keys,
                query,
                true,
                0,
                &delays,
                &Favorites::new()
            ),
            [expected]
        );
    }
    let mut changed = state.clone();
    changed.nodes.swap(0, 1);
    assert!(!same_group(&state, &changed));
}

#[test]
fn windows_meowz_large_probe_finishes_within_shared_deadline() {
    let window = Arc::new(());
    let session = window.clone();
    let results = probe(
        (0..457).map(|i| i.to_string()).collect(),
        Duration::from_secs(4),
        probe_workers(true),
        &session,
        |name| {
            thread::sleep(Duration::from_millis(900));
            if name.parse::<usize>().unwrap() < 7 { 0 } else { 50 }
        },
        |_| {},
    );
    assert_eq!(results.len(), 457);
    assert_eq!(results.values().filter(|&&ms| ms > 0).count(), 450);
    assert_eq!(results["456"], 50);
}

#[test]
fn stalled_probe_keeps_completed_results() {
    let window = Arc::new(());
    let session = window.clone();
    let (release, stalled) = mpsc::channel::<()>();
    let stalled = std::sync::Mutex::new(stalled);
    let results = probe(
        vec!["slow".into(), "fast".into(), "offline".into()],
        Duration::from_millis(300),
        probe_workers(false),
        &session,
        move |name| match name {
            "slow" => {
                let _ = stalled.lock().unwrap().recv_timeout(Duration::from_secs(3));
                50
            }
            "fast" => 12,
            _ => 0,
        },
        |_| {},
    );
    drop(release);
    let servers = ["slow", "fast", "offline"].map(String::from);
    assert_eq!(best_visible(&servers, &[0, 1, 2], &results), servers.iter().position(|name| name == "fast"));
    assert_eq!(
        results,
        Delays::from([("fast".into(), 12), ("offline".into(), 0)])
    );
}

#[test]
fn single_probe_only_updates_requested_server() {
    let window = Arc::new(());
    let session = window.clone();
    let mut delays = Delays::from([("A".into(), 9), ("B".into(), 0)]);
    delays.extend(probe(
        vec!["B".into()],
        Duration::from_secs(1),
        probe_workers(false),
        &session,
        |name| {
            assert_eq!(name, "B");
            22
        },
        |_| {},
    ));
    assert_eq!(delays, Delays::from([("A".into(), 9), ("B".into(), 22)]));
}
