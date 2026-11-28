//! Plain-language names for rule codes, shown next to the stable code.

use crate::model::Code;

/// A short title for list rows.
pub fn title(code: Code) -> &'static str {
    match code {
        Code::PortDuplicate => "Port claimed twice",
        Code::PortConfigMismatch => "Port contradicts its pin",
        Code::PortWrongOwner => "Port held by another worktree",
        Code::DbDuplicate => "Database pinned twice",
        Code::DbCrossWorktree => "Database shared across worktrees",
        Code::DbTargetMismatch => "Database contradicts its pin",
        Code::ComposeDuplicate => "Compose project claimed twice",
        Code::ComposeProjectMismatch => "Wrong Compose project running",
        Code::WorktreeStale => "Stale worktree",
        Code::PortOwnerUnknown => "Port held by unknown process",
        Code::PortOwnerSuspected => "Port owner unconfirmed",
        Code::ComposeOwnerUnknown => "Compose stack owner unknown",
        Code::ComposeOwnerSuspected => "Compose stack owner unclear",
        Code::OrphanContainer => "Leftover container",
        Code::OrphanSuspected => "Possible leftover stack",
        Code::OrphanProcess => "Leftover process",
        Code::EnvFileShared => "Env file shared",
        Code::ConfigValueUnverified => "Value not verifiable",
        Code::CollectorUnavailable => "Check unavailable",
        Code::PortIdle => "Port not in use",
        Code::WorktreeLocked => "Worktree locked",
        Code::SharedResource => "Declared shared resource",
    }
}

/// One sentence on what the finding means (docs/rules.md).
pub fn meaning(code: Code) -> &'static str {
    match code {
        Code::PortDuplicate => {
            "Two or more worktrees (or port entries) resolve the same port, so only one of them can run at a time."
        }
        Code::PortConfigMismatch => {
            "The worktree's env file sets a different port than its pin in .forvi.toml."
        }
        Code::PortWrongOwner => {
            "A process or Compose stack from another worktree is listening on this worktree's port."
        }
        Code::DbDuplicate => "Two worktrees pin the same database, so their data is not isolated.",
        Code::DbCrossWorktree => {
            "This worktree's database URL points at a database another worktree uses; migrations and test data will collide."
        }
        Code::DbTargetMismatch => {
            "The worktree's database URL differs from its pin in .forvi.toml."
        }
        Code::ComposeDuplicate => {
            "Two worktrees use the same Compose project name, so `docker compose` in one controls the other's containers."
        }
        Code::ComposeProjectMismatch => {
            "A worktree is running a Compose project that belongs to another worktree or contradicts its pin."
        }
        Code::WorktreeStale => {
            "Git still lists this worktree, but its directory is gone or a pin points at an unregistered path."
        }
        Code::PortOwnerUnknown => {
            "Something outside this repository's worktrees, or a process Forvi may not inspect, holds this port."
        }
        Code::PortOwnerSuspected => {
            "Another worktree probably holds this port, but the evidence is not confirmed."
        }
        Code::ComposeOwnerUnknown => {
            "A container of a claimed project has an inaccessible working directory."
        }
        Code::ComposeOwnerSuspected => {
            "A container of a claimed project runs from outside every worktree, or matches several."
        }
        Code::OrphanContainer => {
            "A container keeps running after the worktree it was started from was deleted."
        }
        Code::OrphanSuspected => {
            "A container without a working directory matches the project of a stale pin."
        }
        Code::OrphanProcess => {
            "A listening process keeps running from a deleted directory of this repository."
        }
        Code::EnvFileShared => {
            "Several worktrees read one env file through a link, so changing one changes all of them."
        }
        Code::ConfigValueUnverified => {
            "An env value is missing, interpolated, malformed or unreadable, so its isolation is not proven."
        }
        Code::CollectorUnavailable => {
            "A required probe failed, timed out or was not permitted; results are incomplete."
        }
        Code::PortIdle => {
            "Nothing listens on this worktree's port. This is expected while its app is stopped."
        }
        Code::WorktreeLocked => "The worktree is locked with `git worktree lock`.",
        Code::SharedResource => "Declared shared in .forvi.toml, so several users are expected.",
    }
}
