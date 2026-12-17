//! The worktree a new session starts in (`NewChatDialog.tsx:5207-5260,
//! 7382-7565`): none, a linked worktree the host already lists for the
//! picked folder's repository, or a new one on a new or existing branch.

use crate::server::wire::{GitStart, HostWorktree};

/// What the host said of the picked folder's repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Listing {
    /// No folder or host picked: nothing to ask.
    #[default]
    Idle,
    Loading,
    /// The repository's worktrees, the main one among them.
    Git(Vec<HostWorktree>),
    /// The folder is not in a Git repository.
    NotGit,
    /// The host is offline, so nothing was asked.
    Offline,
    /// The host could not list them (gone, or refusing).
    Failed,
}

impl Listing {
    pub fn worktrees(&self) -> &[HostWorktree] {
        match self {
            Self::Git(worktrees) => worktrees,
            _ => &[],
        }
    }

    /// The worktrees other than the main one, which starting "in the main
    /// repo" is just picking.
    pub fn linked(&self) -> impl Iterator<Item = &HostWorktree> {
        self.worktrees().iter().filter(|worktree| !worktree.is_main)
    }

    pub fn main(&self) -> Option<&HostWorktree> {
        self.worktrees().iter().find(|worktree| worktree.is_main)
    }

    /// The linked worktree `workspace` is in, if any.
    pub fn active(&self, workspace: &str) -> Option<&HostWorktree> {
        self.matched(workspace).filter(|worktree| !worktree.is_main)
    }

    /// The worktree `workspace` is in, the main one included
    /// (`matchWorktree`, `hooks/useHostWorktrees.ts:110-128`): the worktree
    /// itself, else the deepest one holding it.
    pub fn matched(&self, workspace: &str) -> Option<&HostWorktree> {
        let workspace = trimmed(workspace);
        let mut best: Option<&HostWorktree> = None;
        for worktree in self.worktrees() {
            let root = trimmed(&worktree.path);
            if workspace == root {
                best = Some(worktree);
                break;
            }
            let holds = workspace
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'));
            if holds && best.is_none_or(|best| trimmed(&best.path).len() < root.len()) {
                best = Some(worktree);
            }
        }
        best
    }
}

fn trimmed(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() { "/" } else { trimmed }
}

/// The worktree's folder name, as the rows and the chip name it
/// (`worktreeDisplayName`, `WorktreeRadioRow.tsx:33-35`).
pub fn display_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(path)
}

/// A new branch name for a throwaway worktree, `worktree-` and 8 hex
/// digits (`generateBranchName`, `NewChatDialog.tsx:3525-3532`).
pub fn generated_name() -> String {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).expect("the system random source works");
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("worktree-{hex}")
}

/// What New field holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewBranch {
    pub name: String,
    pub base: String,
    /// The name is a branch that exists, checked out into a new worktree.
    pub existing: bool,
}

/// What the create sends (`NewChatDialog.tsx:6715-6729`): a named branch
/// is always a request for a new worktree, on a new branch from the base
/// or on the existing branch named; with no name, a linked worktree the
/// workspace sits in is reused under its own branch; otherwise nothing.
/// A detached worktree has no branch to record, so it starts as a plain
/// workspace, as in the official app.
pub fn git_start(listing: &Listing, workspace: &str, new: &NewBranch) -> Option<GitStart> {
    let name = new.name.trim();
    if !name.is_empty() && !matches!(listing, Listing::NotGit) {
        return Some(if new.existing {
            GitStart::ExistingBranch {
                name: name.to_owned(),
            }
        } else {
            GitStart::NewBranch {
                name: name.to_owned(),
                base: Some(new.base.trim().to_owned()).filter(|base| !base.is_empty()),
            }
        });
    }
    let branch = listing.active(workspace)?.branch.clone()?;
    Some(GitStart::ExistingWorktree { branch })
}

/// How long ago a worktree's HEAD moved, in the official short form
/// (`relativeTime`, `lib/relativeTime.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    Now,
    Minutes(i64),
    Hours(i64),
    Days(i64),
    Weeks(i64),
    Months(i64),
    Years(i64),
    Unknown,
}

pub fn age(updated_at: Option<i64>, now: i64) -> Age {
    let Some(updated_at) = updated_at else {
        return Age::Unknown;
    };
    let diff = (now - updated_at).max(0);
    let (minute, hour, day) = (60, 3600, 86_400);
    match diff {
        d if d < minute => Age::Now,
        d if d < hour => Age::Minutes(d / minute),
        d if d < day => Age::Hours(d / hour),
        d if d < 7 * day => Age::Days(d / day),
        d if d < 30 * day => Age::Weeks(d / (7 * day)),
        d if d < 365 * day => Age::Months(d / (30 * day)),
        d => Age::Years(d / (365 * day)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "/home/dev/repo";
    const LINKED: &str = "/home/dev/repo-worktrees/feature-login";

    fn listing() -> Listing {
        Listing::Git(vec![
            HostWorktree::new(REPO, Some("main"), true),
            HostWorktree::new(LINKED, Some("feature/login"), false),
            HostWorktree::new("/home/dev/repo-worktrees/loose", None, false),
        ])
    }

    fn named(name: &str, base: &str, existing: bool) -> NewBranch {
        NewBranch {
            name: name.into(),
            base: base.into(),
            existing,
        }
    }

    #[test]
    fn a_named_branch_asks_for_a_new_worktree_and_leaves_a_blank_base_out() {
        let new = git_start(&listing(), REPO, &named(" worktree-1a2b3c4d ", "  ", false));
        assert_eq!(
            new,
            Some(GitStart::NewBranch {
                name: "worktree-1a2b3c4d".into(),
                base: None
            })
        );
        assert_eq!(
            new.unwrap().to_json(),
            serde_json::json!({ "branch_name": "worktree-1a2b3c4d" })
        );
        let based = git_start(&listing(), REPO, &named("feat/x", " main ", false)).unwrap();
        assert_eq!(
            based.to_json(),
            serde_json::json!({ "branch_name": "feat/x", "base_branch": "main" })
        );
    }

    #[test]
    fn an_existing_branch_sends_no_base() {
        let start = git_start(&listing(), REPO, &named("release", "main", true)).unwrap();
        assert_eq!(
            start.to_json(),
            serde_json::json!({ "branch_name": "release", "existing_branch": true })
        );
    }

    #[test]
    fn a_linked_worktree_is_reused_under_its_own_branch_and_the_main_one_is_plain() {
        let reuse = git_start(&listing(), LINKED, &NewBranch::default()).unwrap();
        assert_eq!(
            reuse.to_json(),
            serde_json::json!({ "branch_name": "feature/login", "existing_worktree": true })
        );
        assert_eq!(
            git_start(&listing(), &format!("{LINKED}/src/"), &NewBranch::default()),
            Some(reuse),
            "a folder inside the worktree is in it"
        );
        assert_eq!(git_start(&listing(), REPO, &NewBranch::default()), None);
        assert_eq!(
            git_start(
                &listing(),
                "/home/dev/repo-worktrees/loose",
                &NewBranch::default()
            ),
            None,
            "a detached worktree has no branch to record"
        );
    }

    #[test]
    fn a_name_wins_over_the_linked_worktree_the_workspace_sits_in() {
        let start = git_start(&listing(), LINKED, &named("feat/y", "", false)).unwrap();
        assert!(matches!(start, GitStart::NewBranch { .. }));
    }

    #[test]
    fn outside_git_nothing_is_asked_for() {
        assert_eq!(
            git_start(&Listing::NotGit, REPO, &named("feat/x", "", false)),
            None
        );
        assert_eq!(listing().linked().count(), 2);
        assert_eq!(listing().main().map(|main| main.path.as_str()), Some(REPO));
    }

    #[test]
    fn generated_names_are_worktree_and_eight_hex_digits() {
        let name = generated_name();
        let hex = name.strip_prefix("worktree-").expect("prefixed");
        assert_eq!(hex.len(), 8);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(generated_name(), generated_name());
    }

    #[test]
    fn display_names_and_ages_follow_the_official_forms() {
        assert_eq!(display_name(LINKED), "feature-login");
        assert_eq!(display_name("/home/dev/repo/"), "repo");
        assert_eq!(age(None, 100), Age::Unknown);
        assert_eq!(age(Some(100), 130), Age::Now);
        assert_eq!(age(Some(0), 43 * 60), Age::Minutes(43));
        assert_eq!(age(Some(0), 5 * 3600), Age::Hours(5));
        assert_eq!(age(Some(0), 3 * 86_400), Age::Days(3));
        assert_eq!(age(Some(0), 14 * 86_400), Age::Weeks(2));
        assert_eq!(age(Some(0), 60 * 86_400), Age::Months(2));
        assert_eq!(age(Some(0), 800 * 86_400), Age::Years(2));
    }
}
