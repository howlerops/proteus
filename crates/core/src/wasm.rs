//! A plain interface for WebAssembly: JSON in, JSON out. No binding generator, so there is one file to ship.

use std::{cell::RefCell, collections::BTreeMap};

use serde::Deserialize;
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
    Mark { source: String, path: String, file: u32 },
    Instrument { source: String, path: String, file: u32, runtime: String },
    Policy { json: String },
    Open { demo: Box<Demo> },
    Inspect { tap: Tapped },
    Add { edit: Edit, route: String },
    Undo { id: u32 },
    State,
    Script { have: BTreeMap<u32, Vec<String>>, without: Option<u32> },
    Files { pick: Option<Vec<u32>> },
}

fn run(op: Op) -> Result<Value, String> {
    let s = |e: &dyn std::fmt::Display| e.to_string();
    let op = match op {
        Op::Mark { source, path, file } => return mark(&source, &path, file).map(Value::from).map_err(|e| s(&e)),
        Op::Instrument { source, path, file, runtime } => return instrument(&source, &path, file, &runtime).map(Value::from).map_err(|e| s(&e)),
        Op::Policy { json } => return serde_json::from_str::<Policy>(&json).map(|p| json!(p)).map_err(|e| s(&e)),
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
            Op::Add { edit, route } => d.set.add(edit, &route, &d.files, &d.policy).map(|id| json!(id)).map_err(|e| s(&e)),
            Op::Undo { id } => Ok(d.set.undo(id).into()),
            Op::State => Ok(json!({ "version": d.set.version, "changes": desk.views(&d.set), "looks": d.policy.looks, "set": d.set })),
            Op::Script { have, without } => desk.script(&d.set, &have, without).map(|(code, cold)| json!({ "code": code, "cold": cold })),
            Op::Files { pick } => Ok(json!(d.set.render(&d.files, &d.policy, pick.as_deref()).files)),
            _ => unreachable!("handled above"),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// # Safety
/// `ptr` and `len` must come from [`alloc`], or from the length-prefixed answer of [`call`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Takes ownership of the input. The answer starts with its own length, as four little-endian bytes.
///
/// # Safety
/// `ptr` and `len` must describe a buffer from [`alloc`], fully written.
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
