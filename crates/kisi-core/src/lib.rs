//! kisi-core: facade over the analysis crates.
//!
//! Front ends (CLI, WASM) depend on this crate only, so
//! the paths `kisi_core::rf`, `kisi_core::pi`, … stay stable while the
//! implementation lives in separately versioned crates:
//!
//! * `kisi-board` – board model and parser
//! * `kisi-si`    – signal integrity
//! * `kisi-pi`    – power integrity
//! * `kisi-sparse` – sparse solver (shared with the field-solver WASM module)
//! * `kisi-parasitics` – quasi-static extraction of a board window (cargo feature `parasitics`)

pub use kisi_board::{apply_project, board, geom, load_pcb, num, sexpr, view, Board};
#[cfg(feature = "parasitics")]
pub use kisi_parasitics as parasitics;
pub use kisi_pi::{
    cavity_modal, chain, field_syntax, isolation, losses, pdn, pdn_ic, pi, quantity, series, supply, thermal, tree,
};
pub use kisi_si::{
    accuracy, analytic, analyze, export, extract, eye, lanenet, profile, rf, study, topology, via, via_cavity, via_pbm,
    xsgeom, Analysis, Params,
};

pub mod channel_export;
pub mod commands;
pub mod config;
pub mod form;
pub mod gaps;
pub mod par;
pub mod service;
pub mod stackups;
pub mod variant;
pub mod viacase;
