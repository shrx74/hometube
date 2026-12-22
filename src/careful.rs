//! Reads what was saved one thing at a time, so that a value that can't be read costs only itself.

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

/// Whether `v` can be read, and would still be readable after being written again: a number that
/// is too large turns into nothing on the way.
fn fits<T: Serialize + DeserializeOwned>(v: &Value) -> Option<T> {
    let read = |v: &Value| T::deserialize(v).ok();
    let again = serde_json::to_value(read(v)?).ok()?;
    read(&again)
}

/// Reads all of `v` that can be read. The rest has its usual value, and is named in the answer,
/// such as "zoom" or "dl.height".
pub fn read<T: Default + Serialize + DeserializeOwned>(v: &Value) -> (T, Vec<String>) {
    if let Some(all) = fits(v) {
        return (all, Vec::new());
    }
    let mut bad = Vec::new();
    let usual = serde_json::to_value(T::default()).unwrap_or_default();
    let kept = sift(v, &usual, &|v| fits::<T>(v).is_some(), "", &mut bad);
    (kept.as_ref().and_then(fits).unwrap_or_default(), bad)
}

/// What is left of `v` when everything is taken out that `fine` refuses. Each value is tried
/// among the usual ones, so that one bad neighbour doesn't spoil it.
fn sift(
    v: &Value,
    usual: &Value,
    fine: &dyn Fn(&Value) -> bool,
    path: &str,
    bad: &mut Vec<String>,
) -> Option<Value> {
    if fine(v) {
        return Some(v.clone());
    }
    let none = Map::new();
    match (v, usual) {
        (Value::Object(all), Value::Object(_) | Value::Null)
            if fine(&Value::Object(usual.as_object().unwrap_or(&none).clone())) =>
        {
            let usual = usual.as_object().unwrap_or(&none);
            let mut out = usual.clone();
            for (key, v) in all {
                let with = |v: &Value| {
                    let mut all = usual.clone();
                    all.insert(key.clone(), v.clone());
                    fine(&Value::Object(all))
                };
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                let was = usual.get(key).unwrap_or(&Value::Null);
                if let Some(v) = sift(v, was, &with, &path, bad) {
                    out.insert(key.clone(), v);
                }
            }
            Some(Value::Object(out))
        }
        (Value::Array(all), _) if fine(&Value::Array(Vec::new())) => {
            let with = |v: &Value| fine(&Value::Array(vec![v.clone()]));
            let out = all
                .iter()
                .filter_map(|v| sift(v, &Value::Null, &with, path, bad))
                .collect();
            Some(Value::Array(out))
        }
        _ => {
            bad.push(path.to_string());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Data;

    #[test]
    fn only_the_bad_values_are_missing() {
        let v = serde_json::json!({
            "liked": [
                { "id": "aaaaaaaaaaa", "title": "One", "views": null },
                { "id": "bbbbbbbbbbb", "title": 5 },
                "nothing like a video",
                { "id": "ccccccccccc", "title": "Three" },
            ],
            "searches": ["a", 1, "b"],
            "notes": { "not": "a list" },
        });
        let (d, bad) = read::<Data>(&v);
        let ids: Vec<_> = d.liked.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"]);
        assert_eq!(d.searches, ["a", "b"]);
        assert_eq!(bad, ["liked.title", "liked", "notes", "searches"]);
        assert_eq!(read::<Data>(&serde_json::json!(7)).1.len(), 1);
    }
}
