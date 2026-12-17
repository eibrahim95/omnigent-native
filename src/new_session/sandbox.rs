//! Managed sandboxes in New session: the providers the server offers, what
//! each row is called, and the repositories a sandbox clones
//! (`lib/capabilities.ts:916-949`, `lib/sandboxRepositories.ts`).

use rust_i18n::t;

use crate::server::wire::Info;

/// The most repositories a sandbox clones, as the server's
/// `_MAX_MANAGED_WORKSPACES` (`sandboxRepositories.ts:159`).
pub const MAX_REPOS: usize = 10;

/// A repository and branch together are at most this many characters
/// (`MAX_SANDBOX_WORKSPACE_LENGTH`).
const MAX_WORKSPACE: usize = 256;

/// What the host id of the sandbox to be is remembered as, for the
/// sticky choice of New session.
const REMEMBERED_PREFIX: &str = "managed-sandbox:";

/// The sandbox rows New session offers, one per provider: none unless the
/// server launches managed sandboxes, and one unnamed row when it names
/// no provider (`sandboxProviderOptions`).
pub fn offers(info: Option<&Info>) -> Vec<Option<String>> {
    match info {
        Some(info) if info.managed_sandboxes_enabled => {
            if info.sandbox_providers.is_empty() {
                vec![info.sandbox_provider.clone()]
            } else {
                info.sandbox_providers.iter().cloned().map(Some).collect()
            }
        }
        _ => Vec::new(),
    }
}

/// A row's name: "<Name> Sandbox", or "New Sandbox" for a server that
/// names no provider (`sandboxOptionLabel`).
pub fn label(provider: Option<&str>) -> String {
    let Some(provider) = provider.filter(|provider| !provider.is_empty()) else {
        return t!("new_session.sandbox.unnamed").to_string();
    };
    let name = match provider {
        "modal" => "Modal".to_owned(),
        "lakebox" => "Databricks".to_owned(),
        "daytona" => "Daytona".to_owned(),
        "e2b" => "E2B".to_owned(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    };
    t!("new_session.sandbox.named", name = name).to_string()
}

/// How many repositories the provider's sandbox clones.
pub fn max_repos(info: Option<&Info>, provider: Option<&str>) -> usize {
    let multi = info
        .zip(provider)
        .and_then(|(info, provider)| info.sandbox_provider_capabilities.get(provider))
        .is_some_and(|capabilities| capabilities.multi_repo);
    if multi { MAX_REPOS } else { 1 }
}

/// What a sandbox choice is remembered as.
pub fn remembered(provider: Option<&str>) -> String {
    format!("{REMEMBERED_PREFIX}{}", provider.unwrap_or_default())
}

/// The sandbox choice a remembered host stands for, if it is one.
pub fn from_remembered(host: &str) -> Option<Option<String>> {
    let provider = host.strip_prefix(REMEMBERED_PREFIX)?;
    Some((!provider.is_empty()).then(|| provider.to_owned()))
}

/// A repository a sandbox clones, and the branch, blank for its default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repo {
    pub url: String,
    pub branch: String,
}

impl Repo {
    /// `<url>[#<branch>]`, as the create names it (`composeSandboxWorkspace`).
    pub fn workspace(&self) -> String {
        let (url, branch) = (self.url.trim(), self.branch.trim());
        if branch.is_empty() {
            url.to_owned()
        } else {
            format!("{url}#{branch}")
        }
    }

    /// Splits a `<url>[#<branch>]` at its first `#`.
    pub fn from_workspace(workspace: &str) -> Self {
        match workspace.split_once('#') {
            Some((url, branch)) => Self {
                url: url.to_owned(),
                branch: branch.to_owned(),
            },
            None => Self {
                url: workspace.to_owned(),
                branch: String::new(),
            },
        }
    }

    /// The name the clone's folder gets (`deriveRepoName`).
    pub fn name(&self) -> String {
        repo_name(&self.url).unwrap_or_else(|| t!("new_session.sandbox.repository").to_string())
    }
}

/// The last segment of a repository URL without `.git`.
pub fn repo_name(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_owned())
}

/// An `https://host/path` or `git@host:path` URL that names a repository
/// (`isValidSandboxRepoUrl`).
pub fn valid_url(url: &str) -> bool {
    let url = url.trim();
    let forbidden = |c: char| c.is_whitespace() || c == '#' || c == '@';
    let form = if let Some(rest) = url.strip_prefix("https://") {
        rest.split_once('/').is_some_and(|(host, path)| {
            let path = path.trim_start_matches('/');
            !host.is_empty()
                && !host.chars().any(forbidden)
                && path.chars().next().is_some_and(|first| first != '/')
                && !path.chars().any(forbidden)
        })
    } else if let Some(rest) = url.strip_prefix("git@") {
        rest.split_once(':').is_some_and(|(host, path)| {
            !host.is_empty()
                && !host.chars().any(|c| forbidden(c) || c == ':')
                && !path.is_empty()
                && !path.chars().any(forbidden)
        })
    } else {
        false
    };
    form && repo_name(url).is_some_and(|name| {
        name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    })
}

/// A branch name Git would take, or blank (`isValidSandboxBranch`).
pub fn valid_branch(branch: &str) -> bool {
    let value = branch.trim();
    if value.is_empty() {
        return true;
    }
    let commit = value.len() == 40 && value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    !commit
        && !value
            .chars()
            .any(|c| (c as u32) < 0x20 || c.is_whitespace() || "~^:?*[\\#".contains(c))
        && !value.starts_with('-')
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.ends_with('.')
        && !value.contains("..")
        && !value.contains("@{")
}

fn fits(repo: &Repo) -> bool {
    repo.workspace().chars().count() <= MAX_WORKSPACE
}

/// Two URLs for the same repository.
fn same_repo(a: &str, b: &str) -> bool {
    let key = |url: &str| {
        let url = url.trim().trim_end_matches('/').to_lowercase();
        url.strip_suffix(".git").map(str::to_owned).unwrap_or(url)
    };
    key(a) == key(b)
}

/// Why the URL typed in the repository field cannot be added, as a
/// strings key; `None` when blank or addable.
pub fn url_problem(input: &str, repos: &[Repo]) -> Option<&'static str> {
    if input.trim().is_empty() {
        return None;
    }
    if repos.iter().any(|repo| same_repo(&repo.url, input)) {
        return Some("new_session.sandbox.duplicate");
    }
    if !fits(&Repo::from_workspace(input.trim())) {
        return Some("new_session.sandbox.too_long");
    }
    if !valid_url(input) {
        return Some("new_session.sandbox.invalid_url");
    }
    None
}

/// Why Start cannot start a sandbox with these repositories, as a strings
/// key, in the official order (`submitBlocker`, `NewChatDialog.tsx:5872-5898`).
pub fn blocker(repos: &[Repo], typed: &str, max: usize) -> Option<&'static str> {
    if repos.len() > max {
        return Some(if max == 1 {
            "new_session.sandbox.blocked_too_many_one"
        } else {
            "new_session.sandbox.blocked_too_many"
        });
    }
    if !typed.trim().is_empty() {
        return Some("new_session.sandbox.blocked_pending");
    }
    if !repos.iter().all(fits) {
        return Some("new_session.sandbox.too_long");
    }
    if !repos.iter().all(|repo| valid_branch(&repo.branch)) {
        return Some("new_session.sandbox.blocked_branch");
    }
    if !repos.iter().all(|repo| valid_url(&repo.url)) {
        return Some("new_session.sandbox.blocked_url");
    }
    None
}

/// The repository chip's label: "Repository", the one repository and its
/// branch, or how many there are.
pub fn chip_label(repos: &[Repo]) -> String {
    match repos {
        [] => t!("new_session.sandbox.repository").to_string(),
        [only] => match only.branch.trim() {
            "" => only.name(),
            branch => format!("{}#{branch}", only.name()),
        },
        many => t!("new_session.sandbox.repositories", count = many.len()).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(json: &str) -> Info {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn rows_come_only_from_the_server() {
        let off = info(
            r#"{"single_user":true,"accounts_enabled":false,"managed_sandboxes_enabled":false,"sandbox_providers":["local"]}"#,
        );
        assert!(offers(Some(&off)).is_empty());
        assert!(offers(None).is_empty());
        let one = info(
            r#"{"single_user":true,"accounts_enabled":false,"managed_sandboxes_enabled":true,"sandbox_provider":"local","sandbox_providers":["local"],"sandbox_provider_capabilities":{"local":{"multi_repo":false}}}"#,
        );
        assert_eq!(offers(Some(&one)), vec![Some("local".to_owned())]);
        assert_eq!(max_repos(Some(&one), Some("local")), 1);
        let unnamed = info(
            r#"{"single_user":true,"accounts_enabled":false,"managed_sandboxes_enabled":true,"sandbox_provider":null,"sandbox_providers":[]}"#,
        );
        assert_eq!(offers(Some(&unnamed)), vec![None]);
        let many = info(
            r#"{"single_user":true,"accounts_enabled":false,"managed_sandboxes_enabled":true,"sandbox_providers":["modal","e2b"],"sandbox_provider_capabilities":{"modal":{"multi_repo":true}}}"#,
        );
        assert_eq!(offers(Some(&many)).len(), 2);
        assert_eq!(max_repos(Some(&many), Some("modal")), MAX_REPOS);
    }

    #[test]
    fn rows_are_named_for_their_provider() {
        assert_eq!(label(Some("local")), "Local Sandbox");
        assert_eq!(label(Some("lakebox")), "Databricks Sandbox");
        assert_eq!(label(None), "New Sandbox");
    }

    #[test]
    fn repository_urls_follow_the_official_rules() {
        assert!(valid_url("https://github.com/org/repo"));
        assert!(valid_url("https://git.example.test/demo.git"));
        assert!(valid_url("git@github.com:org/repo.git"));
        assert!(!valid_url("http://github.com/org/repo"));
        assert!(!valid_url("https://github.com"));
        assert!(!valid_url("https://user@github.com/org/repo"));
        assert!(!valid_url("https://github.com/org/re po"));
        assert!(!valid_url("ftp://x/y"));
        assert_eq!(
            repo_name("https://github.com/org/repo.git/"),
            Some("repo".to_owned())
        );
        assert_eq!(repo_name("git@h:org/tool"), Some("tool".to_owned()));
    }

    #[test]
    fn branches_follow_git_rules() {
        assert!(valid_branch(""));
        assert!(valid_branch("feature/one"));
        assert!(!valid_branch("bad branch"));
        assert!(!valid_branch("a..b"));
        assert!(!valid_branch("-x"));
        assert!(!valid_branch("x."));
        assert!(!valid_branch(&"a".repeat(40)));
        assert!(!valid_branch(&"0".repeat(40)));
    }

    #[test]
    fn a_repository_is_sent_with_its_branch() {
        let repo = Repo::from_workspace("https://h/o/r#main");
        assert_eq!(repo.url, "https://h/o/r");
        assert_eq!(repo.branch, "main");
        assert_eq!(repo.workspace(), "https://h/o/r#main");
        assert_eq!(chip_label(std::slice::from_ref(&repo)), "r#main");
        assert_eq!(chip_label(&[]), "Repository");
        assert_eq!(chip_label(&[repo.clone(), repo]), "2 repositories");
    }

    #[test]
    fn start_waits_for_a_typed_url_and_valid_repositories() {
        let repo = Repo::from_workspace("https://h/o/r");
        assert_eq!(blocker(&[], "", 1), None);
        assert_eq!(
            blocker(&[], "https://h/o/x", 1),
            Some("new_session.sandbox.blocked_pending")
        );
        assert_eq!(
            blocker(&[repo.clone(), repo.clone()], "", 1),
            Some("new_session.sandbox.blocked_too_many_one")
        );
        let bad = Repo {
            branch: "a b".into(),
            ..repo.clone()
        };
        assert_eq!(
            blocker(&[bad], "", 1),
            Some("new_session.sandbox.blocked_branch")
        );
        assert_eq!(
            url_problem("https://h/o/r.git", &[repo]),
            Some("new_session.sandbox.duplicate")
        );
        assert_eq!(
            url_problem("nope", &[]),
            Some("new_session.sandbox.invalid_url")
        );
    }

    #[test]
    fn a_sandbox_choice_is_remembered_by_its_provider() {
        assert_eq!(
            from_remembered(&remembered(Some("local"))),
            Some(Some("local".to_owned()))
        );
        assert_eq!(from_remembered(&remembered(None)), Some(None));
        assert_eq!(from_remembered("host-1"), None);
    }
}
