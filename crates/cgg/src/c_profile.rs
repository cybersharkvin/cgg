//! Explicit C macro facts, scoped by the same root-relative path used for file IDs.
use std::collections::{BTreeMap, HashMap, btree_map::Entry};
use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, de};

use crate::stable_ids::{IdRoot, id_path};

type Macros = BTreeMap<String, Option<i64>>;

// JSON objects with duplicate keys are ambiguous, not a last-writer-wins
// configuration: changing key order must never change which targets disappear.
#[derive(Deserialize)]
#[serde(transparent, bound(deserialize = "V: Deserialize<'de>"))]
struct Unique<V>(#[serde(deserialize_with = "unique")] BTreeMap<String, V>);

fn unique<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Map<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> de::Visitor<'de> for Map<V> {
        type Value = BTreeMap<String, V>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object with unique keys")
        }
        fn visit_map<A: de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some(key) = map.next_key::<String>()? {
                match result.entry(key) {
                    Entry::Vacant(e) => {
                        e.insert(map.next_value()?);
                    }
                    Entry::Occupied(e) => {
                        return Err(de::Error::custom(format!(
                            "duplicate key {:?}",
                            e.key()
                        )));
                    }
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(Map(std::marker::PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    units: Unique<Unique<Option<i64>>>,
}

pub(crate) fn load<'a>(
    profile: &Path,
    roots: &[IdRoot],
    files: impl Iterator<Item = &'a Path>,
) -> Result<HashMap<&'a Path, Macros>> {
    let bytes = std::fs::read(profile)
        .with_context(|| format!("reading --c-profile {}", profile.display()))?;
    let Profile {
        units: Unique(mut units),
    } = serde_json::from_slice(&bytes)
        .with_context(|| format!("parsing --c-profile {}", profile.display()))?;
    for (key, macros) in &units {
        ensure!(
            !key.contains('\\') && key.split('/').all(|p| !matches!(p, "" | "." | "..")),
            "invalid --c-profile unit {key:?}: expected a normalized root-relative path"
        );
        for name in macros.0.keys() {
            ensure!(
                name.bytes()
                    .next()
                    .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
                    && name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()),
                "invalid --c-profile macro {name:?} for {key}"
            );
        }
    }
    let mut result = HashMap::with_capacity(units.len());
    // More than one root may yield the same relative name. Never apply a
    // TU's build configuration to another file just because the names match.
    let mut matched = HashMap::new();
    for file in files {
        let key = id_path(file, roots);
        if let Some(Unique(macros)) = units.remove(&key) {
            matched.insert(key, file);
            result.insert(file, macros);
        } else if let Some(other) = matched.get(&key) {
            ensure!(*other == file, "ambiguous --c-profile unit {key:?}");
        }
    }
    if let Some((key, _)) = units.first_key_value() {
        anyhow::bail!(
            "--c-profile unit {key:?} does not match any discovered input path"
        );
    }
    Ok(result)
}
