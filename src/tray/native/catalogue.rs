use super::TrayState;
use crate::api::{active_chain, default_group};
use serde::{
    de::{SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(super) struct Catalogue {
    // Match serde_json::Map's sorted order for fallback selector selection.
    proxies: BTreeMap<String, Proxy>,
}

#[derive(Deserialize)]
struct Proxy {
    #[serde(rename = "type")]
    kind: Option<String>,
    now: Option<String>,
    all: Option<Vec<String>>,
    #[serde(default, rename = "history", deserialize_with = "last_sample")]
    delay: Option<u64>,
}

// Consume samples as they arrive. A failed last probe supersedes earlier successes.
fn last_sample<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    struct Sample {
        delay: Option<u64>,
    }
    struct History;
    impl<'de> Visitor<'de> for History {
        type Value = Option<u64>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("proxy history or null")
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut last = None;
            while let Some(sample) = seq.next_element::<Sample>()? {
                last = sample.delay;
            }
            Ok(last)
        }
    }
    d.deserialize_any(History)
}

#[derive(Deserialize)]
pub(super) struct Providers {
    providers: BTreeMap<String, Provider>,
}

#[derive(Deserialize)]
struct Provider {
    proxies: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    name: String,
    #[serde(flatten)]
    proxy: Proxy,
}

impl Catalogue {
    pub(super) fn apply(mut self, st: &mut TrayState, load: impl FnOnce() -> Option<Providers>) {
        let proxies = &mut self.proxies;
        st.group = default_group(
            |name| proxies.contains_key(name),
            proxies.iter().filter_map(|(name, p)| {
                (p.kind.as_deref() == Some("Selector") && p.all.is_some()).then_some(name.as_str())
            }),
        );
        let chain = active_chain(&st.group, |name| proxies.get(name)?.now.as_deref());
        if let Some(group) = proxies.get_mut(&st.group) {
            st.current = group.now.clone().unwrap_or_default();
            st.nodes = group.all.take().unwrap_or_default();
        }
        // MeowZ lists provider members by name only in /proxies. Match its
        // lookup order: route entries first, then providers sorted by name.
        let missing = |name: &String| !proxies.contains_key(name);
        if st.nodes.iter().any(missing) || chain.last().is_some_and(missing) {
            if let Some(data) = load() {
                for provider in data.providers.into_values() {
                    for member in provider.proxies {
                        proxies.entry(member.name).or_insert(member.proxy);
                    }
                }
            }
            st.catalogue_incomplete = st
                .nodes
                .iter()
                .chain(chain.last())
                .any(|n| !proxies.contains_key(n));
        }
        let leaf = |name: &String| {
            name != &st.group
                && proxies.get(name).is_some_and(|p| {
                    p.all.is_none()
                        && p.now.is_none()
                        && !matches!(
                            p.kind.as_deref(),
                            None | Some("Direct" | "Reject" | "Pass" | "Compatible" | "RejectDrop")
                        )
                })
        };
        st.endpoint = chain.last().filter(|n| leaf(n)).cloned();
        st.servers = st.nodes.iter().filter(|n| leaf(n)).cloned().collect();
        st.protocols = st
            .servers
            .iter()
            .filter_map(|name| {
                let kind = proxies.get(name)?.kind.as_ref()?;
                Some((name.clone(), kind.clone()))
            })
            .collect();
        if !st.nodes.is_empty() && st.nodes.len() == st.servers.len() {
            st.server_count = Some(st.nodes.len());
        }
        for name in st.nodes.iter().chain(st.endpoint.iter()) {
            if let Some(delay) = proxies.get(name).and_then(|p| p.delay) {
                if delay == 0 {
                    st.failed_servers.push(name.clone());
                } else {
                    st.delays.insert(name.clone(), delay);
                }
            }
        }
        st.server = chain.last().cloned().unwrap_or_else(|| st.group.clone());
        st.chain = chain;
    }
}

#[test]
fn nested_selection_and_last_probe() {
    let data = r#"{"proxies":{
        "GLOBAL":{"type":"Selector","all":[]},
        "Work":{"type":"Selector","all":["Auto","B"],"now":"Auto"},
        "Auto":{"type":"URLTest","now":"A","all":["B","A"],"history":null},
        "A":{"type":"Vless","history":[{"delay":99},{"delay":12}],"extra":{"ignored":true}},
        "B":{"type":"Vless","history":[{"delay":88},{"delay":0}]}
    }}"#;
    let mut st = TrayState::default();
    serde_json::from_str::<Catalogue>(data)
        .unwrap()
        .apply(&mut st, || panic!("all members already present"));
    assert_eq!(st.group, "Work");
    assert_eq!(st.current, "Auto");
    assert_eq!(st.nodes, ["Auto", "B"]);
    assert_eq!(st.endpoint.as_deref(), Some("A"));
    assert_eq!(st.server, "A");
    assert_eq!(st.chain, ["Auto", "A"]);
    assert_eq!(st.server_count, None);
    assert_eq!(st.servers, ["B"]);
    assert_eq!(st.failed_servers, ["B"]);
    assert_eq!(st.delays.len(), 1);
    assert_eq!(st.delays["A"], 12);
}

#[test]
fn provider_members_are_probeable_and_inline_entries_win() {
    let data = r#"{"proxies":{
        "PROXY":{"all":["LT","DIRECT"],"now":"LT"},
        "DIRECT":{"type":"Direct"}
    }}"#;
    let providers = r#"{"providers":{"sub":{"proxies":[
        {"name":"LT","type":"Vless","history":[{"delay":42}]},
        {"name":"DIRECT","type":"Vless"}
    ]}}}"#;
    let mut st = TrayState::default();
    serde_json::from_str::<Catalogue>(data)
        .unwrap()
        .apply(&mut st, || Some(serde_json::from_str(providers).unwrap()));
    assert_eq!(st.servers, ["LT"]);
    assert_eq!(st.endpoint.as_deref(), Some("LT"));
    assert_eq!(st.delays["LT"], 42);
    assert!(!st.catalogue_incomplete);
}
