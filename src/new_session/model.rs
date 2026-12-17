//! New session's rules, without GPUI: which agents the picker offers and in
//! which group, which hosts the host menu lists, which host and workspace
//! start selected, why Start is off, and the folder dialog's path rules.

use crate::server::wire::{Agent, AgentPage, DirectoryEntry, Host};

/// Agents no session-creation picker offers (`NEW_SESSION_HIDDEN_AGENTS`,
/// `lib/agentGrouping.ts:107`).
pub(super) const HIDDEN_AGENTS: [&str; 3] = ["nessie", "kimi", "kimi-code"];

/// The built-ins a server that does not send `builtin` ships
/// (`BUILTIN_AGENTS`, `lib/agentGrouping.ts:14-28`).
const BUILTIN_AGENTS: [&str; 13] = [
    "claude-native-ui",
    "codex-native-ui",
    "opencode-native-ui",
    "pi-native-ui",
    "cursor-native-ui",
    "kiro-native-ui",
    "antigravity-native-ui",
    "goose-native-ui",
    "qwen-native-ui",
    "kimi-native-ui",
    "devin-native-ui",
    "polly",
    "debby",
];

/// The order the official picker gives the agents it knows
/// (`AGENT_DISPLAY_ORDER`, `lib/agentGrouping.ts:61-73`).
const DISPLAY_ORDER: [&str; 2] = ["Polly", "Debby"];

/// The locale key of the short line under Polly and Debby in the picker
/// (`AGENT_PICKER_DESCRIPTIONS`, `NewChatDialog.tsx:460-463`).
pub fn blurb_key(name: &str) -> Option<&'static str> {
    match name {
        "polly" => Some("new_session.agent.polly_blurb"),
        "debby" => Some("new_session.agent.debby_blurb"),
        _ => None,
    }
}

/// An agent the picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentChoice {
    pub id: String,
    pub name: String,
    pub display_name: String,
    /// The harness the agent declares, if any.
    pub harness: Option<String>,
}

impl AgentChoice {
    pub(super) fn from_agent(agent: &Agent) -> Self {
        Self {
            id: agent.id.clone(),
            name: agent.name.clone(),
            display_name: display_name(&agent.name),
            harness: agent.harness.clone(),
        }
    }

    /// Polly and Debby draw the official bundle mark; every other agent the
    /// bot (`ComposerAgentIcon`, `NewChatDialog.tsx:1153-1180`).
    pub fn is_bundle(&self) -> bool {
        matches!(self.name.as_str(), "polly" | "debby")
    }
}

/// The name the picker shows: Polly and Debby as the official app spells
/// them, any other agent with its first letter raised
/// (`displayNameForAgent`, `useAvailableAgents.ts:64-103`).
pub fn display_name(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The agents New session offers, in the picker's Agents group: the
/// server's own composed agents in the main list, and the viewer's custom
/// agents under Other… (`partitionPickerEntries`, `partitionAgentsByKind`,
/// `lib/agentGrouping.ts:135-171`). Harnesses are in [`super::setup`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub inline: Vec<AgentChoice>,
    pub others: Vec<AgentChoice>,
}

impl Roster {
    pub fn from_page(page: &AgentPage) -> Self {
        let offered = page.data.iter().filter(|agent| {
            !HIDDEN_AGENTS.contains(&agent.name.as_str())
                && !page.suppressed_agent_names.contains(&agent.name)
                && !super::setup::is_harness(agent)
        });
        let (mut inline, others): (Vec<&Agent>, Vec<&Agent>) = offered.partition(|agent| {
            agent
                .builtin
                .unwrap_or_else(|| BUILTIN_AGENTS.contains(&agent.name.as_str()))
        });
        inline.sort_by_key(|agent| {
            let shown = display_name(&agent.name);
            DISPLAY_ORDER
                .iter()
                .position(|name| *name == shown)
                .unwrap_or(DISPLAY_ORDER.len())
        });
        Self {
            inline: inline.into_iter().map(AgentChoice::from_agent).collect(),
            others: others.into_iter().map(AgentChoice::from_agent).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.inline.is_empty() && self.others.is_empty()
    }

    pub fn find(&self, id: &str) -> Option<&AgentChoice> {
        self.inline
            .iter()
            .chain(&self.others)
            .find(|agent| agent.id == id)
    }

    /// The agent New session starts with: the one picked last, while the
    /// server still offers it, else the first the picker lists.
    pub fn default_choice(&self, remembered: Option<&str>) -> Option<&AgentChoice> {
        remembered
            .and_then(|id| self.find(id))
            .or_else(|| self.inline.first())
            .or_else(|| self.others.first())
    }
}

/// The hosts New session can start on: personal hosts only, without managed
/// sandboxes or cloud hosts (`useHosts.ts`; `isCloudHostEntry`,
/// `NewChatDialog.tsx:7080-7081`).
pub fn personal_hosts(hosts: Vec<Host>) -> Vec<Host> {
    hosts
        .into_iter()
        .filter(|host| {
            host.sandbox_provider.is_none() && !host.name.to_lowercase().contains("cloud")
        })
        .collect()
}

/// The host that is this computer: on a server at a loopback address with
/// exactly one online host, that host (`resolveThisMachineHostId`,
/// `NewChatDialog.tsx:559-566`).
pub fn this_machine(hosts: &[Host], loopback: bool) -> Option<&str> {
    let mut online = hosts.iter().filter(|host| host.is_online());
    match (loopback, online.next(), online.next()) {
        (true, Some(host), None) => Some(&host.host_id),
        _ => None,
    }
}

/// The host New session starts on: the one picked last, even offline, as
/// long as the server still lists it; else the first online host
/// (`NewChatDialog.tsx:3440-3483`).
pub fn default_host<'a>(hosts: &'a [Host], remembered: Option<&str>) -> Option<&'a Host> {
    remembered
        .and_then(|id| hosts.iter().find(|host| host.host_id == id))
        .or_else(|| hosts.iter().find(|host| host.is_online()))
}

/// Why My machines lists no host (`NewChatDialog.tsx:7098-7104`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoHosts {
    /// "No hosts connected yet."
    NoneConnected,
    /// "No hosts online."
    NoneOnline,
}

/// What the host menu lists under My machines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostMenu {
    /// Online hosts, and the selected host when it is offline.
    pub listed: Vec<Host>,
    /// The other offline hosts, folded under "Offline hosts (n)".
    pub offline: Vec<Host>,
    pub empty: Option<NoHosts>,
}

impl HostMenu {
    /// `hosts` in the server's order, most recently updated first
    /// (`NewChatDialog.tsx:7086-7104`).
    pub fn new(hosts: &[Host], selected: Option<&str>) -> Self {
        let is_selected = |host: &Host| Some(host.host_id.as_str()) == selected;
        let listed = hosts
            .iter()
            .filter(|host| host.is_online())
            .chain(
                hosts
                    .iter()
                    .filter(|host| !host.is_online() && is_selected(host)),
            )
            .cloned()
            .collect::<Vec<_>>();
        let offline = hosts
            .iter()
            .filter(|host| !host.is_online() && !is_selected(host))
            .cloned()
            .collect();
        let empty = match (listed.is_empty(), hosts.is_empty()) {
            (false, _) => None,
            (true, true) => Some(NoHosts::NoneConnected),
            (true, false) => Some(NoHosts::NoneOnline),
        };
        Self {
            listed,
            offline,
            empty,
        }
    }
}

/// How many folded offline hosts each "Show more" reveals
/// (`NewChatDialog.tsx:8117-8136`).
pub const OFFLINE_HOSTS_STEP: usize = 5;

/// Why Start is off, in the official order (`submitBlocker`,
/// `NewChatDialog.tsx:5831-5921`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// "Selected host is unavailable. Reconnect it or choose another host."
    HostUnavailable,
    /// "Please choose a host and working directory"
    ChooseHostAndWorkspace,
    /// "Enter a message to get started"
    EnterMessage,
    /// No agent to start with: off with no message.
    NoAgent,
}

/// What New session has chosen, for [`blocker`].
#[derive(Clone, Copy, Debug)]
pub struct Choices<'a> {
    pub host: Option<&'a str>,
    pub host_online: bool,
    pub workspace: Option<&'a str>,
    pub agent: bool,
}

/// Why Start would not start a session now, or `None` when it would.
/// `has_draft` is a message: non-whitespace text or a supported attachment.
pub fn blocker(choices: Choices<'_>, has_draft: bool) -> Option<Blocker> {
    if choices.host.is_some() && !choices.host_online {
        return Some(Blocker::HostUnavailable);
    }
    if choices.host.is_none() || !choices.workspace.is_some_and(is_absolute) {
        return Some(Blocker::ChooseHostAndWorkspace);
    }
    if !has_draft {
        return Some(Blocker::EnterMessage);
    }
    if !choices.agent {
        return Some(Blocker::NoAgent);
    }
    None
}

/// An absolute host path: POSIX `/…` or a Windows drive path
/// (`isHostAbsolutePath`, `WorkspacePicker.tsx:63-65`).
pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || is_drive_path(path)
}

fn is_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// The parent of an absolute path, `None` at the root or the home view
/// (`parentOf`, `WorkspacePicker.tsx:121-145`).
pub fn parent_of(path: &str) -> Option<String> {
    if path.is_empty() || path == "/" {
        return None;
    }
    let stripped = path.strip_suffix('/').unwrap_or(path);
    let index = stripped.rfind('/')?;
    if index == 0 {
        return Some("/".to_owned());
    }
    Some(stripped[..index].to_owned())
}

/// The last segment of a path: `"/"` for the root, `"~"` for the home view
/// before it resolves (`basename`, `WorkspacePicker.tsx:200-223`).
pub fn basename(path: &str) -> String {
    if path.is_empty() {
        return "~".to_owned();
    }
    if path == "/" {
        return "/".to_owned();
    }
    let stripped = path.strip_suffix('/').unwrap_or(path);
    match stripped.rfind('/') {
        Some(index) => stripped[index + 1..].to_owned(),
        None => stripped.to_owned(),
    }
}

/// The home directory a listing of it shows: the parent of its first entry
/// (`deriveHomeDir`, `useResolvedHostHome`, `WorkspacePicker.tsx:263-267`).
pub fn home_of(entries: &[DirectoryEntry]) -> Option<String> {
    entries.first().and_then(|entry| parent_of(&entry.path))
}

/// A typed path made absolute: `~` against `home`, runs of slashes
/// collapsed and a trailing slash dropped; `None` for anything else
/// (`normalizeTypedPath`, `WorkspacePicker.tsx:163-193`).
pub fn normalize_typed_path(input: &str, home: Option<&str>) -> Option<String> {
    let trimmed = input.trim();
    let absolute = if trimmed == "~" {
        home?.to_owned()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        join(home?, rest)
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        return None;
    };
    let mut collapsed = String::with_capacity(absolute.len());
    for ch in absolute.chars() {
        if !(ch == '/' && collapsed.ends_with('/')) {
            collapsed.push(ch);
        }
    }
    if collapsed.len() > 1 && collapsed.ends_with('/') {
        collapsed.pop();
    }
    Some(collapsed)
}

/// `path` as the workspace menu shows it: under `home` with `~`
/// (`formatWorkspacePath`).
pub fn home_relative(path: &str, home: Option<&str>) -> String {
    match home {
        Some(home) if path == home => "~".to_owned(),
        Some(home) => match path
            .strip_prefix(home)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(rest) => format!("~/{rest}"),
            None => path.to_owned(),
        },
        None => path.to_owned(),
    }
}

/// `name` inside `dir` (`joinPath`, `WorkspacePicker.tsx:95-110`).
pub fn join(dir: &str, name: &str) -> String {
    let name = name.trim();
    if dir == "/" {
        return format!("/{name}");
    }
    format!("{}/{name}", dir.strip_suffix('/').unwrap_or(dir))
}

/// Whether the folder dialog can open `path`: absolute or under `~`
/// (`isNavigablePath`, `WorkspacePicker.tsx:234-242`).
pub fn is_navigable(path: &str) -> bool {
    let trimmed = path.trim();
    is_absolute(trimmed) || trimmed == "~" || trimmed.starts_with("~/")
}

/// The name fragment a search filters the current folder by: a bare word,
/// or the part after the last slash of a path into the current folder
/// (`listingFilter`, `WorkspacePicker.tsx:284-303`).
pub fn listing_filter(search: &str, current: &str, home: Option<&str>) -> Option<String> {
    let trimmed = search.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Some(slash) = trimmed.rfind('/') else {
        return Some(trimmed.to_owned());
    };
    let partial = &trimmed[slash + 1..];
    if partial.is_empty() {
        return None;
    }
    let dir = if slash == 0 { "/" } else { &trimmed[..slash] };
    let dir = normalize_typed_path(dir, home)?;
    (dir == current).then(|| partial.to_owned())
}

/// The folder dialog's listing: hidden entries only when asked for or
/// searched for, then the search's prefix, folders before files, by name or
/// newest first (`WorkspacePicker.tsx:620-640`).
pub fn listing(
    entries: &[DirectoryEntry],
    filter: Option<&str>,
    show_hidden: bool,
    by_modified: bool,
) -> Vec<DirectoryEntry> {
    let hidden = show_hidden || filter.is_some_and(|filter| filter.starts_with('.'));
    let filter = filter.map(str::to_lowercase);
    let mut shown: Vec<DirectoryEntry> = entries
        .iter()
        .filter(|entry| hidden || !entry.name.starts_with('.'))
        .filter(|entry| {
            filter
                .as_ref()
                .is_none_or(|filter| entry.name.to_lowercase().starts_with(filter))
        })
        .cloned()
        .collect();
    shown.sort_by(|a, b| {
        b.is_directory()
            .cmp(&a.is_directory())
            .then_with(|| {
                if by_modified {
                    b.modified_at.total_cmp(&a.modified_at)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    shown
}

/// One step of the folder dialog's breadcrumb: what it shows and where it
/// goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

/// The breadcrumb of `current`: from the home folder's name when `current`
/// is under it, else from the root (`WorkspacePicker.tsx:654-683`).
pub fn breadcrumbs(current: &str, home: Option<&str>) -> Vec<Crumb> {
    let crumb = |label: &str, path: &str| Crumb {
        label: label.to_owned(),
        path: path.to_owned(),
    };
    if current.is_empty() {
        return vec![crumb("~", "")];
    }
    if current == "/" {
        return vec![crumb("/", "/")];
    }
    if let Some(home) = home
        && (current == home || current.starts_with(&format!("{home}/")))
    {
        let mut crumbs = vec![crumb(&basename(home), home)];
        let mut path = home.to_owned();
        for part in current[home.len()..]
            .split('/')
            .filter(|part| !part.is_empty())
        {
            path = format!("{path}/{part}");
            crumbs.push(crumb(part, &path));
        }
        return crumbs;
    }
    let mut crumbs = vec![crumb("/", "/")];
    let mut path = String::new();
    for part in current.split('/').filter(|part| !part.is_empty()) {
        path = format!("{path}/{part}");
        crumbs.push(crumb(part, &path));
    }
    crumbs
}

/// The most recent workspaces kept per host (`MAX_RECENTS`,
/// `hooks/useRecentWorkspaces.ts:6-7`).
pub const RECENTS_PER_HOST: usize = 8;

/// A project's stored session defaults, as New session in a project seeds
/// them (`ProjectPrefillConfig`, `projectPrefill.ts`; read from `host_id`,
/// `workspace` and `agent_id`, `NewChatDialog.tsx:2500-2519`). A field
/// left unset falls through to the plain defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefill {
    pub host: Option<String>,
    pub workspace: Option<String>,
    pub agent: Option<String>,
}

impl Prefill {
    pub fn from_config(config: &serde_json::Map<String, serde_json::Value>) -> Self {
        let text = |key: &str| {
            config
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Self {
            host: text("host_id"),
            workspace: text("workspace").filter(|path| is_absolute(path)),
            agent: text("agent_id"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(agents: Vec<Agent>) -> AgentPage {
        AgentPage {
            data: agents,
            ..AgentPage::default()
        }
    }

    #[test]
    fn the_picker_offers_composed_agents_inline_and_custom_ones_under_other() {
        let fixture = include_str!("../../tests/fixtures/v0.24.0/agents_list.http");
        let body = &fixture[fixture.find("\n{").expect("a JSON body") + 1..];
        let catalog: AgentPage = serde_json::from_str(body).expect("an agent page");
        let roster = Roster::from_page(&catalog);
        let names = |agents: &[AgentChoice]| {
            agents
                .iter()
                .map(|agent| agent.display_name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&roster.inline), ["Polly", "Debby"]);
        assert_eq!(names(&roster.others), ["Reviewer", "Hello_world"]);
        assert_eq!(
            roster.default_choice(None).map(|agent| agent.name.as_str()),
            Some("polly")
        );
        assert_eq!(
            roster
                .default_choice(Some("12f3aa5213c344c9aa2ee7671f03e410"))
                .map(|agent| agent.name.as_str()),
            Some("hello_world")
        );
        assert_eq!(
            roster
                .default_choice(Some("gone"))
                .map(|agent| agent.name.as_str()),
            Some("polly")
        );
    }

    #[test]
    fn hidden_suppressed_and_harness_agents_are_not_offered() {
        let mut catalog = page(vec![
            Agent::new("1", "nessie", Some("claude-sdk"), Some(true)),
            Agent::new("2", "debby", Some("claude-sdk"), Some(true)),
            Agent::new("3", "claude-native-ui", Some("claude-native"), Some(true)),
            Agent::new("4", "kilo", Some("acp:kilocode"), Some(false)),
            Agent::new("5", "mine", Some("openai-agents"), None),
        ]);
        catalog.suppressed_agent_names = vec!["debby".into()];
        let roster = Roster::from_page(&catalog);
        assert!(roster.inline.is_empty());
        assert_eq!(roster.others.len(), 1);
        assert_eq!(roster.others[0].display_name, "Mine");
        assert!(Roster::from_page(&page(Vec::new())).is_empty());
    }

    #[test]
    fn the_host_menu_lists_online_hosts_and_folds_offline_ones() {
        let a = Host::new("a", "alpha", true);
        let b = Host::new("b", "beta", false);
        let c = Host::new("c", "gamma", false);
        let menu = HostMenu::new(&[a.clone(), b.clone(), c.clone()], Some("b"));
        assert_eq!(menu.listed, [a.clone(), b.clone()]);
        assert_eq!(menu.offline, std::slice::from_ref(&c));
        assert_eq!(menu.empty, None);
        let none_online = HostMenu::new(std::slice::from_ref(&b), None);
        assert!(none_online.listed.is_empty());
        assert_eq!(none_online.offline, std::slice::from_ref(&b));
        assert_eq!(none_online.empty, Some(NoHosts::NoneOnline));
        assert_eq!(HostMenu::new(&[], None).empty, Some(NoHosts::NoneConnected));
    }

    #[test]
    fn the_last_host_is_kept_even_offline_else_the_first_online() {
        let hosts = [Host::new("a", "alpha", false), Host::new("b", "beta", true)];
        assert_eq!(
            default_host(&hosts, Some("a")).map(|h| &*h.host_id),
            Some("a")
        );
        assert_eq!(default_host(&hosts, None).map(|h| &*h.host_id), Some("b"));
        assert_eq!(
            default_host(&hosts, Some("gone")).map(|h| &*h.host_id),
            Some("b")
        );
        assert_eq!(this_machine(&hosts, true), Some("b"));
        assert_eq!(this_machine(&hosts, false), None);
        let two = [Host::new("a", "alpha", true), Host::new("b", "beta", true)];
        assert_eq!(this_machine(&two, true), None);
    }

    #[test]
    fn start_waits_for_a_host_a_workspace_a_message_and_an_agent() {
        let ready = Choices {
            host: Some("a"),
            host_online: true,
            workspace: Some("/work"),
            agent: true,
        };
        assert_eq!(blocker(ready, true), None);
        assert_eq!(blocker(ready, false), Some(Blocker::EnterMessage));
        let offline = Choices {
            host_online: false,
            ..ready
        };
        assert_eq!(blocker(offline, true), Some(Blocker::HostUnavailable));
        let no_host = Choices {
            host: None,
            host_online: false,
            ..ready
        };
        assert_eq!(
            blocker(no_host, true),
            Some(Blocker::ChooseHostAndWorkspace)
        );
        let relative = Choices {
            workspace: Some("work"),
            ..ready
        };
        assert_eq!(
            blocker(relative, true),
            Some(Blocker::ChooseHostAndWorkspace)
        );
        let no_agent = Choices {
            agent: false,
            ..ready
        };
        assert_eq!(blocker(no_agent, false), Some(Blocker::EnterMessage));
        assert_eq!(blocker(no_agent, true), Some(Blocker::NoAgent));
    }

    #[test]
    fn paths_move_up_name_themselves_and_normalize_as_typed() {
        assert_eq!(parent_of("/a/b/"), Some("/a".into()));
        assert_eq!(parent_of("/a"), Some("/".into()));
        assert_eq!(parent_of("/"), None);
        assert_eq!(parent_of(""), None);
        assert_eq!(basename("/a/b"), "b");
        assert_eq!(basename("/"), "/");
        assert_eq!(basename(""), "~");
        assert_eq!(
            normalize_typed_path(" ~/code//x/ ", Some("/home/me")),
            Some("/home/me/code/x".into())
        );
        assert_eq!(normalize_typed_path("~", None), None);
        assert_eq!(normalize_typed_path("rel", Some("/h")), None);
        assert_eq!(normalize_typed_path("/", None), Some("/".into()));
        assert!(is_navigable("~/x") && is_navigable("/x") && !is_navigable("x"));
    }

    #[test]
    fn a_search_filters_the_folder_it_names() {
        assert_eq!(listing_filter("doc", "/a", None), Some("doc".into()));
        assert_eq!(listing_filter("/a/do", "/a", None), Some("do".into()));
        assert_eq!(listing_filter("/b/do", "/a", None), None);
        assert_eq!(listing_filter("/a/", "/a", None), None);
        assert_eq!(listing_filter("~/x", "/h", Some("/h")), Some("x".into()));
    }

    #[test]
    fn the_listing_shows_folders_first_and_hides_dot_entries() {
        let entries = [
            DirectoryEntry::new("b.txt", "/a/b.txt", false, 3.),
            DirectoryEntry::new(".git", "/a/.git", true, 9.),
            DirectoryEntry::new("zeta", "/a/zeta", true, 1.),
            DirectoryEntry::new("alpha", "/a/alpha", true, 2.),
        ];
        let names = |shown: Vec<DirectoryEntry>| {
            shown
                .into_iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(listing(&entries, None, false, false)),
            ["alpha", "zeta", "b.txt"]
        );
        assert_eq!(
            names(listing(&entries, None, true, true)),
            [".git", "alpha", "zeta", "b.txt"]
        );
        assert_eq!(names(listing(&entries, Some(".g"), false, false)), [".git"]);
        assert_eq!(names(listing(&entries, Some("Z"), false, false)), ["zeta"]);
    }

    #[test]
    fn the_breadcrumb_starts_at_home_or_the_root() {
        let labels = |crumbs: Vec<Crumb>| {
            crumbs
                .into_iter()
                .map(|crumb| crumb.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(breadcrumbs("/tmp/omnigent-ref/code", Some("/home/me"))),
            ["/", "tmp", "omnigent-ref", "code"]
        );
        assert_eq!(
            labels(breadcrumbs("/home/me/code", Some("/home/me"))),
            ["me", "code"]
        );
        assert_eq!(
            breadcrumbs("/home/me/code", Some("/home/me"))[1].path,
            "/home/me/code"
        );
        assert_eq!(labels(breadcrumbs("", None)), ["~"]);
    }

    #[test]
    fn a_projects_config_seeds_its_host_workspace_and_agent() {
        let config = serde_json::json!({
            "host_id": "h1",
            "workspace": "/home/me/code/app",
            "agent_id": "polly",
            "muted": true,
        });
        let prefill = Prefill::from_config(config.as_object().unwrap());
        assert_eq!(
            prefill,
            Prefill {
                host: Some("h1".into()),
                workspace: Some("/home/me/code/app".into()),
                agent: Some("polly".into()),
            }
        );
        let partial = serde_json::json!({"workspace": "relative/path", "host_id": " "});
        assert_eq!(
            Prefill::from_config(partial.as_object().unwrap()),
            Prefill::default()
        );
    }
}
