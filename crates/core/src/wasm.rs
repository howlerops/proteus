//! A plain interface for WebAssembly: JSON in, JSON out. No binding generator, so there is one file to ship.

use std::{cell::RefCell, collections::BTreeMap};

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::*;

/// Everything the phone demo keeps in memory in place of a gate.
#[derive(Deserialize)]
struct Demo {
    build: Build,
    files: BTreeMap<String, String>,
    #[serde(default)]
    policy: Policy,
    #[serde(default)]
    set: ChangeSet,
}

thread_local! {
    static DEMO: RefCell<Option<Demo>> = const { RefCell::new(None) };
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Op {
    Mark {
        source: String,
        path: String,
        file: u32,
    },
    Instrument {
        source: String,
        path: String,
        file: u32,
        runtime: String,
    },
    Policy {
        json: String,
    },
    Version,
    Open {
        demo: Box<Demo>,
    },
    Inspect {
        tap: Tapped,
    },
    Add {
        edit: Edit,
        route: String,
        label: Option<String>,
    },
    Undo {
        id: u32,
    },
    State,
    Script {
        #[serde(deserialize_with = "numbered")]
        have: BTreeMap<u32, Vec<String>>,
        without: Option<u32>,
    },
    Start,
    Files {
        pick: Option<Vec<u32>>,
    },
}

/// Reads a map whose numbers arrive as text, as all keys do in JSON. Inside a tagged message serde won't do it itself.
fn numbered<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<u32, Vec<String>>, D::Error> {
    let by_text = BTreeMap::<String, Vec<String>>::deserialize(d)?;
    by_text.into_iter().map(|(k, v)| k.parse().map(|k| (k, v)).map_err(serde::de::Error::custom)).collect()
}

fn run(op: Op) -> Result<Value, String> {
    let s = |e: &dyn std::fmt::Display| e.to_string();
    let op = match op {
        Op::Mark { source, path, file } => return mark(&source, &path, file).map(Value::from).map_err(|e| s(&e)),
        Op::Instrument { source, path, file, runtime } => return instrument(&source, &path, file, &runtime).map(Value::from).map_err(|e| s(&e)),
        Op::Policy { json } => return serde_json::from_str::<Policy>(&json).map(|p| json!(p)).map_err(|e| s(&e)),
        Op::Version => return Ok(json!({ "scan": SCAN })),
        Op::Open { demo } => {
            DEMO.set(Some(*demo));
            return Ok(Value::Null);
        }
        op => op,
    };
    DEMO.with_borrow_mut(|d| {
        let d = d.as_mut().ok_or("nothing is open")?;
        let desk = Desk { build: &d.build, base: &d.files, policy: &d.policy };
        match op {
            Op::Inspect { tap } => desk.inspect(&d.set, &tap),
            Op::Add { edit, route, label } => {
                let id = d.set.add(edit, &route, &d.files, &d.policy).map_err(|e| s(&e))?;
                if let (Some(id), Some(label)) = (id, label) {
                    d.set.label(id, &label);
                }
                desk.settle(&mut d.set);
                Ok(json!(id))
            }
            Op::Start => Ok(desk.start().into()),
            Op::Undo { id } => Ok(d.set.undo(id).into()),
            Op::State => Ok(json!({ "version": d.set.version, "changes": desk.views(&d.set), "looks": d.policy.looks, "set": d.set })),
            Op::Script { have, without } => desk.script(&d.set, &have, without).map(|(code, cold)| json!({ "code": code, "cold": cold })),
            Op::Files { pick } => Ok(json!(d.set.render(&d.files, &d.policy, pick.as_deref()).files)),
            _ => unreachable!("handled above"),
        }
    })
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// # Safety
/// `ptr` and `len` must come from [`alloc`], or from the length-prefixed answer of [`call`].
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Takes ownership of the input. The answer starts with its own length, as four little-endian bytes.
///
/// # Safety
/// `ptr` and `len` must describe a buffer from [`alloc`], fully written.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn call(ptr: *mut u8, len: usize) -> *mut u8 {
    let input = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) };
    let out = match serde_json::from_slice::<Op>(&input).map_err(|e| e.to_string()).and_then(run) {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    }
    .to_string();
    let mut buf = Vec::with_capacity(out.len() + 4);
    buf.extend_from_slice(&(out.len() as u32).to_le_bytes());
    buf.extend_from_slice(out.as_bytes());
    Box::into_raw(buf.into_boxed_slice()).cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(op: Value) -> Result<Value, String> {
        serde_json::from_str::<Op>(&op.to_string()).map_err(|e| e.to_string()).and_then(run)
    }

    #[test]
    fn a_second_change_and_an_undo_with_no_gate() {
        assert_eq!(ask(json!({ "op": "version" })).unwrap(), json!({ "scan": SCAN }));
        let nav = "export const tabs = [{ label: 'Jobs' }, { label: 'Custmers' }]\n";
        ask(json!({ "op": "open", "demo": { "build": { "id": "b", "commit": "c", "app": "", "files": ["nav.ts"], "near": [[]] }, "files": { "nav.ts": nav } } })).unwrap();
        let add = |slot: u32, from: &str, to: &str| {
            let at = json!({ "path": "nav.ts", "ord": null, "tag": null, "place": { "in": "prop", "key": "label" }, "slot": slot });
            ask(json!({ "op": "add", "route": "/", "edit": { "kind": "words", "at": at, "from": from, "to": to } })).unwrap()
        };
        let script = |have: Value| ask(json!({ "op": "script", "have": have, "without": null })).unwrap()["code"].as_str().unwrap().to_string();
        assert_eq!(add(0, "Jobs", "Repairs"), 1);
        assert!(script(json!({})).contains("Repairs"));
        assert_eq!(add(1, "Custmers", "Customers"), 2);
        let code = script(json!({ "0": ["tabs"] }));
        assert!(code.contains("Repairs") && code.contains("Customers"));
        // A label is for a style, and asking without one works as before.
        let at = json!({ "path": "nav.ts", "ord": null, "tag": null, "place": { "in": "prop", "key": "label" }, "slot": 0 });
        let named = json!({ "op": "add", "route": "/", "label": "x", "edit": { "kind": "words", "at": at, "from": "Repairs", "to": "Repair" } });
        assert_eq!(ask(named).unwrap(), 1);
        assert!(!ask(json!({ "op": "state" })).unwrap()["changes"].to_string().contains("\"label\""));
        assert_eq!(add(0, "Repair", "Repairs"), 1);
        ask(json!({ "op": "undo", "id": 1 })).unwrap();
        ask(json!({ "op": "undo", "id": 2 })).unwrap();
        // The page still shows them, so what was there is put back.
        let code = script(json!({ "0": ["tabs"] }));
        assert!(code.contains("Jobs") && code.contains("Custmers"));
        assert!(ask(json!({ "op": "script", "have": { "x": [] }, "without": null })).is_err());
    }
}
