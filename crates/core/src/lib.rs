//! Finds, checks and applies small edits to React source, and compiles only what changed.
//!
//! Everything here is a pure function of source text. The Vite plugin, the gate and the
//! phone demo all run this same crate, so they cannot disagree about what an edit means.
//! Nothing in this crate knows about a router, a data library or a bundler.

mod changes;
mod classify;
mod cold;
mod desk;
mod edit;
mod flow;
mod instrument;
mod js;
mod links;
mod mark;
mod patch;
mod place;
mod policy;
mod scan;
mod text;
mod trace;
#[cfg(any(target_arch = "wasm32", test))]
mod wasm;

pub use changes::{Change, ChangeSet, Edit, Files, Rendered, Status};
pub use classify::{Diff, Level, classify};
pub use desk::{Build, Desk, Unshown, View};
pub use edit::{EditError, set_look, set_words};
pub use instrument::instrument;
pub use mark::mark;
pub use patch::{Patch, patch};
pub use policy::{Look, LookOption, Policy};
pub use scan::{Element, Loc, Place, Scan, Site, scan};
pub use text::{check_words, plain};
pub use trace::{Inspect, LookState, MarkId, Spot, Tapped, TextState, describe, inspect};

/// Raised whenever the way elements or texts are counted changes, so an older build's marks aren't misread.
pub const SCAN: u32 = 2;

/// The source did not parse. Holds the first parser message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "does not parse: {}", self.0)
    }
}
impl std::error::Error for ParseError {}
