//! Forvi verifies isolation between Git worktrees: ports, PostgreSQL targets
//! and Docker Compose stacks. See `docs/architecture.md`.
#![deny(unsafe_code)]

pub mod bounded;
pub mod cli;
pub mod collectors;
pub mod config;
pub mod exec;
pub mod model;
pub mod output;
pub mod paths;
pub mod probe;
pub mod report;
pub mod rules;
pub mod scan;
pub mod snapshot;
mod sys;
pub mod tui;

#[cfg(test)]
mod test_support;
