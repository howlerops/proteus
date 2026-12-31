//! Finds, checks and applies small edits to React source, and compiles only what changed.
//!
//! Everything here is a pure function of source text. The Vite plugin, the gate and the
//! phone demo all run this same crate, so they cannot disagree about what an edit means.
//! Nothing in this crate knows about a router, a data library or a bundler.

mod changes;
mod classify;
mod desk;
mod edit;
mod instrument;
mod js;
mod mark;
mod patch;
mod policy;
mod scan;
mod trace;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use changes::{Change, ChangeSet, Edit, Files, Rendered, Status};
pub use classify::{Diff, Level, classify};
pub use desk::{Build, Desk, Unshown, View};
pub use edit::{EditError, check_words, set_look, set_words};
pub use instrument::instrument;
pub use mark::mark;
pub use patch::{Patch, patch};
pub use policy::{Look, LookOption, Policy};
pub use scan::{Element, Loc, Place, Scan, Site, scan};
pub use trace::{Inspect, LookState, MarkId, Spot, Tapped, TextState, describe, inspect};

/// The source did not parse. Holds the first parser message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "does not parse: {}", self.0)
    }
}
impl std::error::Error for ParseError {}
