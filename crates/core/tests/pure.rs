//! The plugin, the gate and the demo share this core, which only works while it touches nothing itself.

use std::{fs, path::Path};

#[test]
fn it_only_works_on_text_it_is_given() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    for f in fs::read_dir(here.join("src")).unwrap() {
        let f = f.unwrap().path();
        let text = fs::read_to_string(&f).unwrap();
        for no in ["std::fs", "std::net", "std::env", "std::process", "std::thread", "std::time", "fs::{", "include_str!"] {
            assert!(!text.contains(no), "{} uses {no}", f.display());
        }
    }
    let needs = fs::read_to_string(here.join("Cargo.toml")).unwrap();
    let needs = needs.split("[dependencies]").nth(1).unwrap().lines().filter(|l| l.contains('='));
    let others: Vec<_> = needs.filter(|l| !l.starts_with("oxc_") && !l.starts_with("serde")).collect();
    assert!(others.is_empty(), "a person decides what else goes in: {others:?}");
}
