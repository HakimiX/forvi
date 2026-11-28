//! Collectors: all I/O-facing parsing. Each parser is total over arbitrary
//! input and returns typed, redacted values.

pub mod docker;
pub mod env;
pub mod git;
pub mod lsof;
pub mod netstat;
pub mod nettop;
pub mod postgres;
