//! Worktree state, env-file sharing, unverified values and coverage gaps.

use std::collections::BTreeMap;

use super::Ctx;
use crate::model::{
    Code, Confidence, EnvFileState, Evidence, FileId, Finding, ResourceId, Unverifiable, Val,
    WorktreeId,
};

pub fn check(ctx: &mut Ctx<'_>) {
    let snap = ctx.snap;
    for w in &snap.worktrees {
        if w.locked.is_some() {
            let mut f = Finding::new(Code::WorktreeLocked, Confidence::Confirmed);
            f.worktree_ids = vec![w.id.clone()];
            f.resource = Some(ResourceId::Worktree(w.id.clone()));
            f.evidence = vec![Evidence::Git {
                path: w.path.clone(),
                state: "locked".into(),
            }];
            f.suggestion = "locked worktrees are kept even when their directory is missing".into();
            ctx.push(f);
        } else if let Some(reason) = &w.prunable {
            let mut f = Finding::new(Code::WorktreeStale, Confidence::Confirmed);
            f.worktree_ids = vec![w.id.clone()];
            f.resource = Some(ResourceId::Worktree(w.id.clone()));
            f.observed = Some(Val::Text {
                text: format!("prunable: {reason}"),
            });
            f.evidence = vec![Evidence::Git {
                path: w.path.clone(),
                state: "prunable".into(),
            }];
            f.suggestion =
                "run `git worktree prune` once you have checked nothing is left running".into();
            ctx.push(f);
        }
    }
    for pin in &snap.config.pins {
        if snap.worktrees.iter().any(|w| w.path == pin.path) {
            continue;
        }
        let mut f = Finding::new(Code::WorktreeStale, Confidence::Confirmed);
        f.observed = Some(Val::Text {
            text: format!(
                "pin path {} is not a registered worktree",
                pin.path.display()
            ),
        });
        f.suggestion = "remove or correct the stale [[pin]] entry".into();
        ctx.push(f);
    }

    // Env files shared across worktrees (same device and inode) or resolving
    // outside their worktree.
    let mut by_id: BTreeMap<FileId, Vec<(WorktreeId, String, EnvFileState)>> = BTreeMap::new();
    let mut outside: Vec<(WorktreeId, String, EnvFileState)> = Vec::new();
    for (w, env) in &snap.env {
        for f in &env.files {
            match &f.state {
                EnvFileState::Read { id } | EnvFileState::Outside { id: Some(id) } => {
                    by_id.entry(*id).or_default().push((
                        w.clone(),
                        f.file.clone(),
                        f.state.clone(),
                    ));
                }
                EnvFileState::Outside { id: None } => {
                    outside.push((w.clone(), f.file.clone(), f.state.clone()))
                }
                _ => {}
            }
        }
    }
    for group in by_id.into_values() {
        let worktrees: std::collections::BTreeSet<&WorktreeId> =
            group.iter().map(|(w, _, _)| w).collect();
        let any_outside = group
            .iter()
            .any(|(_, _, s)| matches!(s, EnvFileState::Outside { .. }));
        if worktrees.len() >= 2 || any_outside {
            let mut f = Finding::new(Code::EnvFileShared, Confidence::Confirmed);
            f.worktree_ids = worktrees.into_iter().cloned().collect();
            let (w0, file0, _) = &group[0];
            f.resource = Some(ResourceId::EnvFile {
                worktree: w0.clone(),
                file: file0.clone(),
            });
            f.observed = Some(Val::Text {
                text: if group.len() >= 2 {
                    "the same file (symlink or hardlink) is used by several worktrees".into()
                } else {
                    "the env file resolves outside its worktree".into()
                },
            });
            f.evidence = group
                .into_iter()
                .map(|(worktree, file, state)| Evidence::EnvFile {
                    worktree,
                    file,
                    state,
                })
                .collect();
            f.suggestion =
                "give each worktree its own env file instead of a link to a shared one".into();
            ctx.push(f);
        }
    }
    for (worktree, file, state) in outside {
        let mut f = Finding::new(Code::EnvFileShared, Confidence::Inferred);
        f.worktree_ids = vec![worktree.clone()];
        f.resource = Some(ResourceId::EnvFile {
            worktree: worktree.clone(),
            file: file.clone(),
        });
        f.observed = Some(Val::Text {
            text: "the env file is a link that resolves nowhere readable".into(),
        });
        f.evidence = vec![Evidence::EnvFile {
            worktree,
            file,
            state,
        }];
        f.suggestion = "replace the link with a regular env file inside the worktree".into();
        ctx.push(f);
    }

    // Values that could not be verified.
    for id in &ctx.res.no_env_files {
        let mut f = Finding::new(Code::ConfigValueUnverified, Confidence::Unknown);
        f.worktree_ids = vec![id.clone()];
        f.resource = Some(ResourceId::Worktree(id.clone()));
        f.observed = Some(Val::Text {
            text: format!("none of {} exists", snap.config.env_files.join(", ")),
        });
        f.suggestion =
            "create the worktree's env file with its own ports, database and project name".into();
        ctx.push_unverified(f, id);
    }
    for u in &ctx.res.unresolved {
        let mut f = Finding::new(Code::ConfigValueUnverified, Confidence::Unknown);
        f.worktree_ids = vec![u.worktree.clone()];
        f.resource = Some(ResourceId::Worktree(u.worktree.clone()));
        f.observed = Some(match u.reason {
            Some(reason) => Val::Unverified { reason },
            None => Val::Text {
                text: format!("{} is not set", u.key),
            },
        });
        if let Some(source) = &u.source {
            f.evidence.push(Evidence::EnvValue {
                worktree: u.worktree.clone(),
                source: source.clone(),
            });
        }
        f.suggestion = match u.reason {
            None => format!("set {} in the worktree's env file", u.key),
            Some(Unverifiable::Interpolation) => format!("write {} as a literal value", u.key),
            Some(Unverifiable::OutsideWorktree) => format!(
                "replace the linked env file with a regular file in this worktree so {} can be verified",
                u.key
            ),
            Some(
                Unverifiable::FileTooLarge
                | Unverifiable::NotRegularFile
                | Unverifiable::Unreadable,
            ) => format!(
                "make the env file holding {} a readable regular file",
                u.key
            ),
            Some(reason) => format!("fix {}: its value {}", u.key, reason.describe()),
        };
        ctx.push_unverified(f, &u.worktree);
    }

    for (name, status) in snap.coverage.all() {
        if status.is_gap() {
            let mut f = Finding::new(Code::CollectorUnavailable, Confidence::Confirmed);
            f.resource = Some(ResourceId::Collector(name));
            f.observed = Some(Val::Text {
                text: status.notes.join("; "),
            });
            f.evidence = vec![Evidence::Collector {
                name: name.to_owned(),
                state: status.state,
                notes: status.notes.clone(),
            }];
            f.suggestion =
                "resolve the collector problem; results that depend on it are unverified".into();
            ctx.push(f);
        }
    }
}
