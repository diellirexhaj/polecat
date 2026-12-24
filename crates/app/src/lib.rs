//! Polecat: from a real machine to the code on its controller.

// `!(a < b)` is also true when one of them is not a number, and that is what the checks here are for.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
// Lists of functions and results of background work read better where they are used.
#![allow(clippy::type_complexity)]

pub mod app;
pub mod board;
pub mod charts;
pub mod code;
pub mod dock;
pub mod files;
pub mod kit;
pub mod learn;
pub mod panels;
pub mod plot;
pub mod report;
pub mod scene;
#[cfg(not(target_arch = "wasm32"))]
pub mod shot;
#[cfg(target_arch = "wasm32")]
#[path = "no_shot.rs"]
pub mod shot;
pub mod side;
pub mod state;
pub mod theme;
#[cfg(target_arch = "wasm32")]
pub mod web;
pub mod work;
