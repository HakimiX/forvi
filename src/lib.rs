//! Forvi verifies isolation between Git worktrees: ports, PostgreSQL targets
//! and Docker Compose stacks. See `docs/architecture.md`.
#![deny(unsafe_code)]

pub mod bounded;
pub mod collectors;
pub mod config;
pub mod exec;
pub mod model;
pub mod paths;
pub mod probe;
mod sys;
