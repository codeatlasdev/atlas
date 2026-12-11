//! RFC 6902 JSON Patch over a `serde_json::Value`, for the `STATE_DELTA` events of a remote agent. Atomic: the
//! patch applies to a copy, and a patch any of whose operations fails changes nothing (the spec: a well-formed patch
//! that fails is skipped with a warning). No dependency: six operations and a pointer.

use serde_json::Value;

/// `base` with `ops` applied in order, or why the patch cannot be applied.
pub(crate) fn apply(base: &Value, ops: &[Value]) -> Result<Value, String> {
    let mut doc = base.clone();
    for (i, op) in ops.iter().enumerate() {
        step(&mut doc, op).map_err(|e| format!("operation {i}: {e}"))?;
    }
    Ok(doc)
}

fn step(doc: &mut Value, op: &Value) -> Result<(), String> {
    let name = op["op"].as_str().ok_or("no `op`")?;
    let path = op["path"].as_str().ok_or("no `path`")?;
    match name {
        "add" => add(doc, path, op.get("value").cloned().ok_or("no `value`")?),
        "remove" => remove(doc, path).map(|_| ()),
        "replace" => {
            let v = op.get("value").cloned().ok_or("no `value`")?;
            if path.is_empty() {
                *doc = v;
                return Ok(());
            }
            *target(doc, path)? = v;
            Ok(())
        }
        "move" => {
            let from = op["from"].as_str().ok_or("no `from`")?;
            if path.starts_with(&format!("{from}/")) {
                return Err("cannot move a value into itself".into());
            }
            let v = remove(doc, from)?;
            add(doc, path, v)
        }
        "copy" => {
            let from = op["from"].as_str().ok_or("no `from`")?;
            let v = target(doc, from)?.clone();
            add(doc, path, v)
        }
        "test" => {
            let want = op.get("value").ok_or("no `value`")?;
            if target(doc, path)? == want {
                Ok(())
            } else {
                Err(format!("test failed at {path}"))
            }
        }
        other => Err(format!("unknown op {other}")),
    }
}

fn unescape(seg: &str) -> String {
    seg.replace("~1", "/").replace("~0", "~")
}

fn segments(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() {
        return Ok(vec![]);
    }
    let rest = path
        .strip_prefix('/')
        .ok_or_else(|| format!("bad pointer {path}"))?;
    Ok(rest.split('/').map(unescape).collect())
}

/// The value a pointer names, mutable.
fn target<'a>(doc: &'a mut Value, path: &str) -> Result<&'a mut Value, String> {
    let mut cur = doc;
    for seg in segments(path)? {
        cur = match cur {
            Value::Object(m) => m.get_mut(&seg).ok_or_else(|| format!("{path} not found"))?,
            Value::Array(a) => {
                let i: usize = seg.parse().map_err(|_| format!("bad index in {path}"))?;
                a.get_mut(i).ok_or_else(|| format!("{path} not found"))?
            }
            _ => return Err(format!("{path} not found")),
        };
    }
    Ok(cur)
}

fn add(doc: &mut Value, path: &str, v: Value) -> Result<(), String> {
    let mut segs = segments(path)?;
    let Some(last) = segs.pop() else {
        *doc = v;
        return Ok(());
    };
    let parent_path: String = segs
        .iter()
        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
        .collect();
    match target(doc, &parent_path)? {
        Value::Object(m) => {
            m.insert(last, v);
            Ok(())
        }
        Value::Array(a) => {
            if last == "-" {
                a.push(v);
                return Ok(());
            }
            let i: usize = last.parse().map_err(|_| format!("bad index in {path}"))?;
            if i > a.len() {
                return Err(format!("index past the end in {path}"));
            }
            a.insert(i, v);
            Ok(())
        }
        _ => Err(format!("{path} has no container")),
    }
}

fn remove(doc: &mut Value, path: &str) -> Result<Value, String> {
    let mut segs = segments(path)?;
    let last = segs
        .pop()
        .ok_or_else(|| "cannot remove the document".to_string())?;
    let parent_path: String = segs
        .iter()
        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
        .collect();
    match target(doc, &parent_path)? {
        Value::Object(m) => m.remove(&last).ok_or_else(|| format!("{path} not found")),
        Value::Array(a) => {
            let i: usize = last.parse().map_err(|_| format!("bad index in {path}"))?;
            if i >= a.len() {
                return Err(format!("{path} not found"));
            }
            Ok(a.remove(i))
        }
        _ => Err(format!("{path} not found")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_six_operations_apply_in_order() {
        let doc = json!({"plan": {"status": "open", "steps": ["a"]}, "n": 1});
        let ops = vec![
            json!({"op": "add", "path": "/plan/steps/-", "value": "b"}),
            json!({"op": "add", "path": "/plan/steps/0", "value": "z"}),
            json!({"op": "replace", "path": "/plan/status", "value": "closed"}),
            json!({"op": "copy", "from": "/n", "path": "/m"}),
            json!({"op": "move", "from": "/n", "path": "/plan/n"}),
            json!({"op": "test", "path": "/m", "value": 1}),
            json!({"op": "remove", "path": "/plan/steps/1"}),
        ];
        assert_eq!(
            apply(&doc, &ops).unwrap(),
            json!({"plan": {"status": "closed", "steps": ["z", "b"], "n": 1}, "m": 1})
        );
    }

    #[test]
    fn a_patch_that_fails_changes_nothing_and_says_where() {
        let doc = json!({"a": 1});
        let ops = vec![
            json!({"op": "replace", "path": "/a", "value": 2}),
            json!({"op": "replace", "path": "/absent/deeper", "value": 1}),
        ];
        let err = apply(&doc, &ops).unwrap_err();
        assert!(err.contains("operation 1"), "{err}");
        assert_eq!(doc, json!({"a": 1}));
    }

    #[test]
    fn pointers_unescape_and_a_failed_test_is_an_error() {
        let doc = json!({"a/b": {"c~d": 1}});
        let ok = apply(
            &doc,
            &[json!({"op": "test", "path": "/a~1b/c~0d", "value": 1})],
        );
        assert!(ok.is_ok());
        let bad = apply(
            &doc,
            &[json!({"op": "test", "path": "/a~1b/c~0d", "value": 2})],
        );
        assert!(bad.is_err());
    }
}
