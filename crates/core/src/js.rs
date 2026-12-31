//! Shared compile steps.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::Program;
use oxc_codegen::Codegen;
use oxc_semantic::SemanticBuilder;
use oxc_transformer::{JsxOptions, ReactRefreshOptions, TransformOptions, Transformer};

use crate::ParseError;

pub enum Step {
    /// TypeScript and JSX to plain JavaScript.
    Lower,
    /// React's own hot-swap bookkeeping, on plain JavaScript. Kept apart from lowering so the
    /// editor build and a later patch work out the same signature for the same hooks.
    Refresh,
}

pub fn transform<'a>(alloc: &'a Allocator, program: &mut Program<'a>, path: &str, step: Step) -> Result<(), ParseError> {
    let jsx = match step {
        Step::Lower => JsxOptions { pure: false, display_name_plugin: false, ..JsxOptions::enable() },
        Step::Refresh => JsxOptions {
            refresh: Some(ReactRefreshOptions { refresh_reg: "$RefreshReg$".into(), refresh_sig: "$RefreshSig$".into(), emit_full_signatures: false }),
            ..JsxOptions::disable()
        },
    };
    let options = TransformOptions { jsx, ..TransformOptions::default() };
    let scoping = SemanticBuilder::new().with_enum_eval(true).build(program).semantic.into_scoping();
    let ret = Transformer::new(alloc, Path::new(path), &options).build_with_scoping(scoping, program);
    match ret.diagnostics.iter().next() {
        Some(e) => Err(ParseError(e.to_string())),
        None => Ok(()),
    }
}

pub fn print(program: &Program) -> String {
    Codegen::new().build(program).code
}
