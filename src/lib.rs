//! Package a multi-file LaTeX project into a single arXiv-ready directory.
//!
//! Rust port of Steven Atkinson's Python arxiv-converter. The license is MIT;
//! see `LICENSE`.

#![forbid(unsafe_code)]

mod cli;
mod convert;
mod error;
mod scan;
mod toolchain;

pub use cli::{default_dest_dir, help_text, parse_args, Parsed};
pub use convert::{convert, Options, Report};
pub use error::Error;
pub use toolchain::{SystemToolchain, Toolchain};

/// Decimal 10 MB, matching the original tool's `size / 1e6 <= 10` check.
pub const ARXIV_SIZE_LIMIT_BYTES: u64 = 10_000_000;
