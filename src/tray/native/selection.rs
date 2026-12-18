// Compare controller strings while serde_json still owns the decoding buffer.
// Never build a second list of nodes for a routine selection check.
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

pub(super) fn matches(reader: impl std::io::Read, current: &str, nodes: &[String]) -> bool {
    let mut json = serde_json::Deserializer::from_reader(reader);
    json.deserialize_map(Group { current, nodes })
        .unwrap_or(false)
        && json.end().is_ok()
}

struct Group<'a> {
    current: &'a str,
    nodes: &'a [String],
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum Field {
    Now,
    All,
    #[serde(other)]
    Other,
}

impl<'de> Visitor<'de> for Group<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a proxy group")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<bool, M::Error> {
        let (mut now, mut all) = (None, None);
        while let Some(field) = map.next_key()? {
            match field {
                Field::Now if now.is_none() => {
                    now = Some(map.next_value_seed(Name(Some(self.current)))?)
                }
                Field::All if all.is_none() => all = Some(map.next_value_seed(Nodes(self.nodes))?),
                Field::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => return Err(serde::de::Error::custom("duplicate group field")),
            }
        }
        Ok(now == Some(true) && all == Some(true))
    }
}

struct Nodes<'a>(&'a [String]);
impl<'de> DeserializeSeed<'de> for Nodes<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        d.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Nodes<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list of proxy names")
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<bool, S::Error> {
        let mut i = 0;
        let mut same = true;
        // Consume even a changed list so the HTTP connection can be reused.
        while let Some(equal) = seq.next_element_seed(Name(self.0.get(i).map(String::as_str)))? {
            same &= equal;
            i += 1;
        }
        Ok(same && i == self.0.len())
    }
}

struct Name<'a>(Option<&'a str>);
impl<'de> DeserializeSeed<'de> for Name<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        d.deserialize_str(self)
    }
}
impl Visitor<'_> for Name<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a proxy name")
    }
    fn visit_str<E>(self, name: &str) -> Result<bool, E> {
        Ok(self.0 == Some(name))
    }
}

#[test]
fn exact_group_match() {
    let nodes = ["A".into(), "Б".into()];
    let check = |s: &str| matches(s.as_bytes(), "A", &nodes);
    assert!(check(
        r#"{"history":[{"delay":1}],"all":["A","\u0411"],"now":"A"}"#
    ));
    assert!(matches(br#"{"now":"","all":[]}"#.as_slice(), "", &[]));
    for data in [
        r#"{"now":"Б","all":["A","Б"]}"#,
        r#"{"now":"A","all":["Б","A"]}"#,
        r#"{"now":"A","all":["A"]}"#,
        r#"{"now":"A","all":["A","Б",""]}"#,
        r#"{"now":"A","all":["A",null]}"#,
        r#"{"now":"A","all":["A","Б"],"now":"A"}"#,
        r#"{"now":"A","all":["A","Б"]}x"#,
        r#"{"now":"A"}"#,
        r#"{"all":["A","Б"]}"#,
        r#"{"now":"A","all":["A","Б"]"#,
    ] {
        assert!(!check(data), "{data}");
    }
}
