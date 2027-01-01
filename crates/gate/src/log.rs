//! Lines in the log that a stranger can cause. They come at no cost to them, so there is a limit for each kind,
//! or one visitor could fill the disk and bury what matters. Nothing in them can pass for a line of ours.

use std::{collections::BTreeMap, sync::Mutex};

use proteus_core::plain;

use crate::auth::now;

const A_MINUTE: u32 = 20;

/// `what` is ours and says which kind it is. `why` may hold anything.
pub fn limited(what: &'static str, why: &str) {
    static TOLD: Mutex<BTreeMap<&str, (u64, u32)>> = Mutex::new(BTreeMap::new());
    let (fine, left) = count(&mut TOLD.lock().unwrap_or_else(|e| e.into_inner()), what, now() / 60);
    if left > 0 {
        eprintln!("{what}: {left} more lines like this were left out");
    }
    if fine {
        eprintln!("{what}: {}", plain(why, 700));
    }
}

/// Whether there's still room for one this minute, and how many there was no room for in the last.
fn count(told: &mut BTreeMap<&'static str, (u64, u32)>, what: &'static str, minute: u64) -> (bool, u32) {
    let (last, n) = told.entry(what).or_default();
    let left = if *last == minute { 0 } else { std::mem::take(n).saturating_sub(A_MINUTE) };
    *last = minute;
    *n += 1;
    (*n <= A_MINUTE, left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_has_room_for_so_many_lines_a_minute() {
        let mut told = BTreeMap::new();
        let fine = (0..50).filter(|_| count(&mut told, "a", 1).0).count();
        assert_eq!(fine, 20);
        assert_eq!(count(&mut told, "b", 1), (true, 0), "one kind doesn't bury another");
        assert_eq!(count(&mut told, "a", 2), (true, 30));
        assert_eq!(count(&mut told, "a", 2), (true, 0));
    }
}
