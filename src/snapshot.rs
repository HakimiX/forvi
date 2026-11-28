//! The immutable result of one collection pass, consumed by pure rules.

use std::collections::BTreeMap;

use crate::config::Config;
use crate::model::{Container, Coverage, EngineProxy, Listener, Worktree, WorktreeEnv, WorktreeId};

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub config: Config,
    /// Non-bare worktrees, primary first.
    pub worktrees: Vec<Worktree>,
    /// Env observations for live, non-excluded worktrees.
    pub env: BTreeMap<WorktreeId, WorktreeEnv>,
    pub listeners: Vec<Listener>,
    pub containers: Vec<Container>,
    /// Processes serving local Docker endpoints (the inspected engine and
    /// any other running local engine).
    pub engine_proxies: Vec<EngineProxy>,
    pub coverage: Coverage,
}

impl Snapshot {
    pub fn worktree(&self, id: &WorktreeId) -> Option<&Worktree> {
        self.worktrees.iter().find(|w| &w.id == id)
    }
}
