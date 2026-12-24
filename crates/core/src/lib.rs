//! The engine of Polecat: everything between a transfer function on paper and a controller that runs
//! on a small chip. No user interface, no input or output, nothing that would not run in a browser.

// `!(a < b)` is also true when one of them is not a number, and that is what the checks here are for.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod advice;
pub mod codegen;
pub mod controller;
pub mod freq;
pub mod ident;
pub mod locus;
pub mod parse;
pub mod plants;
pub mod poly;
pub mod project;
pub mod sampled;
pub mod sim;
pub mod ss;
pub mod tf;
pub mod tune;

pub use num_complex::Complex64 as C64;
pub use tf::Tf;
