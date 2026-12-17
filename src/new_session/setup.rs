//! The session setup New session starts with, without GPUI: which agents
//! are harnesses and how ready each is on the host, which models a harness
//! offers, when Smart Routing is offered, and what the create asks for
//! (`AgentHarnessPicker`, `NewChatDialog.tsx:1244-2134`;
//! `lib/nativeCodingAgents.ts`, `lib/harnessSetup.ts`,
//! `lib/smartRoutingAvailability.ts`).

use std::collections::HashMap;

use crate::server::wire::{Agent, AgentPage, CreateSetup, HarnessInfo, Host, Info, ModelOption};

use super::model::{AgentChoice, HIDDEN_AGENTS, display_name};

/// A coding CLI the server runs in a terminal (`NATIVE_CODING_AGENTS`,
/// `lib/nativeCodingAgents.ts:112-275`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native {
    pub agent_name: &'static str,
    pub harness: &'static str,
    pub wrapper: &'static str,
    pub display_name: &'static str,
    pub kind: &'static str,
    /// Where the picker lists it among harnesses (`sortRank`).
    pub rank: u8,
}

const NATIVE: [Native; 12] = [
    native(
        "claude-native-ui",
        "claude-native",
        "claude-code-native-ui",
        "Claude Code",
        "claude",
        10,
    ),
    native(
        "codex-native-ui",
        "codex-native",
        "codex-native-ui",
        "Codex",
        "codex",
        20,
    ),
    native(
        "opencode-native-ui",
        "opencode-native",
        "opencode-native-ui",
        "OpenCode",
        "opencode",
        25,
    ),
    native(
        "devin-native-ui",
        "devin-native",
        "devin-native-ui",
        "Devin",
        "devin",
        28,
    ),
    native(
        "cursor-native-ui",
        "cursor-native",
        "cursor-native-ui",
        "Cursor",
        "cursor",
        30,
    ),
    native("pi-native-ui", "pi-native", "pi-native-ui", "Pi", "pi", 40),
    native(
        "kiro-native-ui",
        "kiro-native",
        "kiro-native-ui",
        "Kiro",
        "kiro",
        50,
    ),
    native(
        "antigravity-native-ui",
        "antigravity-native",
        "antigravity-native-ui",
        "Antigravity",
        "antigravity",
        45,
    ),
    native(
        "goose-native-ui",
        "goose-native",
        "goose-native-ui",
        "Goose",
        "goose",
        60,
    ),
    native(
        "qwen-native-ui",
        "qwen-native",
        "qwen-native-ui",
        "Qwen Code",
        "qwen",
        60,
    ),
    native(
        "kimi-native-ui",
        "kimi-native",
        "kimi-native-ui",
        "Kimi",
        "kimi",
        70,
    ),
    native(
        "hermes-native-ui",
        "hermes-native",
        "hermes-native-ui",
        "Hermes",
        "hermes",
        80,
    ),
];

const fn native(
    agent_name: &'static str,
    harness: &'static str,
    wrapper: &'static str,
    display_name: &'static str,
    kind: &'static str,
    rank: u8,
) -> Native {
    Native {
        agent_name,
        harness,
        wrapper,
        display_name,
        kind,
        rank,
    }
}

/// Harnesses that run a CLI through ACP (`isAcpHarnessAgent`).
const ACP_HARNESSES: [&str; 3] = ["devin", "grok", "jcode"];

/// The harness rows the picker lists inline, in order
/// (`PRIMARY_HARNESS_ORDER`, `NewChatDialog.tsx:1200`).
const PRIMARY: [&str; 3] = ["claude", "cursor", "codex"];

/// The order inside Other… (`SECONDARY_HARNESS_ORDER`, `:1202`).
const SECONDARY: [&str; 2] = ["opencode", "pi"];

/// The harnesses whose models are read before launch
/// (`NewChatDialog.tsx:3738-3808`).
const MODEL_HARNESSES: [&str; 4] = ["claude-native", "codex-native", "pi-native", "devin-native"];

/// The two harnesses Smart Routing chooses between
/// (`ROUTING_ARMS`, `lib/smartRoutingAvailability.ts:17`).
const ROUTING_ARMS: [&str; 2] = ["claude-native", "codex-native"];

/// The harness Smart Routing sends as `harness_override`.
pub const AUTO_HARNESS: &str = "auto";

/// The brain harnesses a bundle agent may run instead of its own, in the
/// official menu order (`BRAIN_HARNESS_LABELS`, `lib/agentLabels.ts:20-28`).
const BRAIN_HARNESSES: [(&str, &str); 6] = [
    ("claude-sdk", "Claude SDK"),
    ("codex", "Codex"),
    ("cursor", "Cursor"),
    ("pi", "Pi"),
    ("antigravity", "Antigravity"),
    ("copilot", "Copilot"),
];

/// The Agent SDK choices by id and label: the built-in brain harnesses,
/// renamed and followed by every other `/v1/harnesses` row
/// (`fetchHarnessCatalog`, `lib/agentLabels.ts:89-111`).
pub fn sdk_labels(catalog: &[HarnessInfo]) -> Vec<(String, String)> {
    let mut labels: Vec<(String, String)> = BRAIN_HARNESSES
        .iter()
        .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
        .collect();
    for info in catalog {
        let Some(label) = &info.label else {
            continue;
        };
        match labels.iter_mut().find(|(id, _)| *id == info.id) {
            Some(known) => known.1 = label.clone(),
            None => labels.push((info.id.clone(), label.clone())),
        }
    }
    labels
}

/// Whether `agent` offers the Agent SDK choice: it declares a brain
/// harness (`agentHasAdvancedSettings`, `NewChatDialog.tsx:1206-1219`).
pub fn offers_sdk(agent: &AgentChoice, labels: &[(String, String)]) -> bool {
    agent
        .harness
        .as_deref()
        .is_some_and(|harness| labels.iter().any(|(id, _)| id == harness))
}

/// Whether Smart Routing may pick a bundle agent's SDK: both routing arms
/// have a router (`brainRoutable`, `NewChatDialog.tsx:3965-3977`).
pub fn sdk_routable(info: &Info, host: Option<&Host>) -> bool {
    ROUTING_ARMS.iter().all(|arm| router_for(info, arm, host))
}

/// The wrapper labels a native harness's session carries.
const UI_MODE_LABEL: &str = "omnigent.ui";
const WRAPPER_LABEL: &str = "omnigent.wrapper";

fn native_by_harness(harness: &str) -> Option<&'static Native> {
    let harness = match harness {
        "native-claude" => "claude-native",
        "native-codex" => "codex-native",
        "native-opencode" => "opencode-native",
        "native-devin" => "devin-native",
        "native-cursor" => "cursor-native",
        "native-pi" => "pi-native",
        "native-kiro" => "kiro-native",
        "native-antigravity" | "native-agy" | "agy-native" => "antigravity-native",
        "native-goose" => "goose-native",
        "native-qwen" => "qwen-native",
        "native-kimi" => "kimi-native",
        "native-hermes" => "hermes-native",
        other => other,
    };
    NATIVE.iter().find(|native| native.harness == harness)
}

/// The native CLI `agent` runs, by its harness, else by its name.
pub fn native_for(agent: &Agent) -> Option<&'static Native> {
    agent
        .harness
        .as_deref()
        .and_then(native_by_harness)
        .or_else(|| NATIVE.iter().find(|native| native.agent_name == agent.name))
}

/// Whether the official picker files `agent` under Harnesses: a native
/// coding CLI, or a CLI run through ACP.
pub fn is_harness(agent: &Agent) -> bool {
    let harness = agent.harness.as_deref().unwrap_or_default();
    native_for(agent).is_some()
        || agent.name.ends_with("-native-ui")
        || harness.ends_with("-native")
        || harness.starts_with("native-")
        || harness.starts_with("acp:")
        || ACP_HARNESSES.contains(&harness)
}

/// A harness the picker offers: an agent that runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessChoice {
    pub agent: AgentChoice,
    /// The harness the agent runs, as the host reports its readiness.
    pub harness: String,
    pub native: Option<&'static Native>,
}

impl HarnessChoice {
    fn new(agent: &Agent, labels: &HashMap<String, String>) -> Self {
        let native = native_for(agent);
        let harness = native
            .map(|native| native.harness.to_owned())
            .or_else(|| agent.harness.clone())
            .unwrap_or_default();
        let shown = native
            .map(|native| native.display_name.to_owned())
            .or_else(|| labels.get(&harness).cloned())
            .unwrap_or_else(|| display_name(&agent.name));
        let mut choice = AgentChoice::from_agent(agent);
        choice.display_name = shown;
        Self {
            agent: choice,
            harness,
            native,
        }
    }

    fn kind(&self) -> &str {
        self.native.map_or("", |native| native.kind)
    }

    /// Whether New session reads this harness's models before launch.
    pub fn offers_models(&self) -> bool {
        MODEL_HARNESSES.contains(&self.harness.as_str())
    }

    /// Whether Smart Routing can choose for this harness.
    pub fn is_routing_arm(&self) -> bool {
        ROUTING_ARMS.contains(&self.harness.as_str())
    }
}

/// Every harness agent the server offers, by the name the picker shows.
pub fn harnesses(page: &AgentPage, labels: &[HarnessInfo]) -> Vec<HarnessChoice> {
    let labels: HashMap<String, String> = labels
        .iter()
        .filter_map(|info| Some((info.id.clone(), info.label.clone()?)))
        .collect();
    let mut rows = page
        .data
        .iter()
        .filter(|agent| {
            !HIDDEN_AGENTS.contains(&agent.name.as_str())
                && !page.suppressed_agent_names.contains(&agent.name)
                && agent.builtin != Some(false)
                && is_harness(agent)
        })
        .map(|agent| HarnessChoice::new(agent, &labels))
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.native.map_or(u8::MAX, |native| native.rank));
    rows
}

/// Names each harness the native table does not know by its
/// `/v1/harnesses` label.
pub fn name_harnesses(rows: &mut [HarnessChoice], labels: &[HarnessInfo]) {
    for row in rows.iter_mut().filter(|row| row.native.is_none()) {
        if let Some(label) = labels
            .iter()
            .find(|info| info.id == row.harness)
            .and_then(|info| info.label.clone())
        {
            row.agent.display_name = label;
        }
    }
}

/// How ready a harness is on a host (`harnessReadinessOnHost`,
/// `lib/harnessSetup.ts:118-200`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// The host does not say; the harness may be picked.
    Unknown,
    /// The CLI did not answer its version check; it may still be picked.
    Unresponsive,
    /// The host has no credentials for an in-process SDK; it may be picked.
    MayNeedAuth,
    Blocked(Blocked),
}

/// Why a harness cannot start on the host, with the badge the row shows
/// (`harnessWarningBadgeText`, `lib/harnessSetup.ts:322-329`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    HostUnavailable,
    NotInstalled,
    NeedsAuth,
    Outdated,
    NeedsTmux,
    NeedsSetup,
}

impl Blocked {
    pub fn badge_key(self) -> &'static str {
        match self {
            Self::NotInstalled => "new_session.harness.badge_binary_missing",
            Self::NeedsAuth => "new_session.harness.badge_needs_auth",
            Self::Outdated => "new_session.harness.badge_outdated",
            Self::NeedsTmux => "new_session.harness.badge_needs_tmux",
            Self::HostUnavailable | Self::NeedsSetup => "new_session.harness.badge_needs_setup",
        }
    }
}

impl Readiness {
    pub fn on(harness: &str, host: Option<&Host>) -> Self {
        let Some(host) = host.filter(|host| host.is_online()) else {
            return Self::Blocked(Blocked::HostUnavailable);
        };
        let Some(state) = host.configured_harnesses.get(harness) else {
            return Self::Unknown;
        };
        match (state.as_bool(), state.as_str()) {
            (Some(true), _) => Self::Ready,
            (Some(false), _) => Self::Blocked(Blocked::NeedsSetup),
            (_, Some("cli-unresponsive")) => Self::Unresponsive,
            (_, Some("needs-auth")) if is_sdk(harness) => Self::MayNeedAuth,
            (_, Some("needs-auth")) => Self::Blocked(Blocked::NeedsAuth),
            (_, Some("binary-missing")) => Self::Blocked(Blocked::NotInstalled),
            (_, Some("version-too-low")) => Self::Blocked(Blocked::Outdated),
            (_, Some("tmux-unavailable")) => Self::Blocked(Blocked::NeedsTmux),
            _ => Self::Blocked(Blocked::NeedsSetup),
        }
    }

    pub fn selectable(self) -> bool {
        !matches!(self, Self::Blocked(_))
    }

    /// The badge a row shows beside its name, if any.
    pub fn badge_key(self) -> Option<&'static str> {
        match self {
            Self::Ready | Self::Unknown => None,
            Self::Unresponsive => Some("new_session.harness.badge_not_responding"),
            Self::MayNeedAuth => Some("new_session.harness.badge_needs_auth"),
            Self::Blocked(blocked) => Some(blocked.badge_key()),
        }
    }
}

/// The in-process SDK harnesses, whose credentials the host cannot see.
fn is_sdk(harness: &str) -> bool {
    matches!(
        harness,
        "claude-sdk" | "claude_sdk" | "openai-agents" | "openai-agents-sdk" | "agents_sdk"
    )
}

/// The Harnesses group as the menu shows it: the main rows and the rows
/// under Other… (`NewChatDialog.tsx:1623-1676`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HarnessGroup {
    pub inline: Vec<HarnessChoice>,
    pub others: Vec<HarnessChoice>,
}

impl HarnessGroup {
    /// Splits `harnesses` for `host`: Claude Code, Cursor and Codex lead
    /// while they can start (the selected one always keeps its place), the
    /// rest go under Other…, and when none leads, the first three that can
    /// start are brought up.
    pub fn split(harnesses: &[HarnessChoice], host: Option<&Host>, selected: Option<&str>) -> Self {
        let rank = |choice: &HarnessChoice, order: &[&str]| {
            order
                .iter()
                .position(|kind| *kind == choice.kind())
                .unwrap_or(order.len())
        };
        let mut group = Self::default();
        let mut blocked = Vec::new();
        for choice in harnesses {
            let is_selected = selected == Some(choice.agent.id.as_str());
            let ready = Readiness::on(&choice.harness, host).selectable();
            if !ready {
                blocked.push(choice.agent.id.clone());
            }
            if PRIMARY.contains(&choice.kind()) && (is_selected || ready) {
                group.inline.push(choice.clone());
            } else {
                group.others.push(choice.clone());
            }
        }
        group.inline.sort_by_key(|choice| rank(choice, &PRIMARY));
        group.others.sort_by_key(|choice| rank(choice, &SECONDARY));
        if group.inline.is_empty() {
            let promoted: Vec<HarnessChoice> = group
                .others
                .iter()
                .filter(|choice| !blocked.contains(&choice.agent.id))
                .take(PRIMARY.len())
                .cloned()
                .collect();
            group
                .others
                .retain(|choice| !promoted.iter().any(|up| up.agent.id == choice.agent.id));
            group.inline = promoted;
        }
        group
    }

    pub fn is_empty(&self) -> bool {
        self.inline.is_empty() && self.others.is_empty()
    }
}

/// Which router can answer for `harness` on `host`
/// (`smartRoutingSourceFor`, `lib/smartRoutingAvailability.ts:57-65`).
fn router_for(info: &Info, harness: &str, host: Option<&Host>) -> bool {
    if !info.smart_routing_enabled {
        return false;
    }
    let sources = info.smart_routing_sources;
    let gateway = host
        .and_then(|host| host.gateway_inference.get(harness))
        .and_then(serde_json::Value::as_bool)
        != Some(false);
    (sources.external && gateway) || sources.oss
}

/// Whether the selected harness offers its Smart Routing checkbox
/// (`NewChatDialog.tsx:3947-3956`).
pub fn routes_harness(info: &Info, choice: &HarnessChoice, host: Option<&Host>) -> bool {
    choice.is_routing_arm() && router_for(info, &choice.harness, host)
}

/// The agent the top-level Smart Routing row starts with, when the server
/// offers that row: the deployment's router, both arms registered, ready on
/// the host and reaching the gateway (`NewChatDialog.tsx:5071-5095`).
pub fn auto_routing_agent<'a>(
    info: &Info,
    harnesses: &'a [HarnessChoice],
    host: Option<&Host>,
) -> Option<&'a HarnessChoice> {
    if !info.smart_routing_enabled || !info.smart_routing_sources.external {
        return None;
    }
    let arms_ready = ROUTING_ARMS.iter().all(|arm| {
        let registered = harnesses.iter().any(|choice| choice.harness == *arm);
        let ready = Readiness::on(arm, host).selectable();
        let gateway = host
            .and_then(|host| host.gateway_inference.get(*arm))
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        registered && ready && gateway
    });
    arms_ready
        .then(|| {
            harnesses
                .iter()
                .find(|choice| choice.harness == ROUTING_ARMS[0])
        })
        .flatten()
}

/// The models a harness offers on a host, as read for that pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Catalog {
    Loading,
    Ready(Vec<ModelOption>),
    /// The read failed; the reason the server gave, if it gave one.
    Failed(Option<String>),
}

impl Catalog {
    pub fn options(&self) -> &[ModelOption] {
        match self {
            Self::Ready(options) => options,
            _ => &[],
        }
    }

    /// The option the harness runs when no model is picked.
    pub fn default_option(&self) -> Option<&ModelOption> {
        self.options().iter().find(|option| option.is_default)
    }

    pub fn has(&self, id: &str) -> bool {
        self.options().iter().any(|option| option.id == id)
    }
}

/// A model label as a trigger or row shows it: a context size in
/// parentheses folds into the name, `Opus (1M context)` as `Opus 1M`
/// (`compactModelTriggerLabel`, `lib/composerModelLabel.ts:54-57`).
pub fn compact_label(label: &str) -> String {
    let mut out = String::new();
    let mut rest = label;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let folded = after.split_once(')').and_then(|(inside, tail)| {
            let size = inside
                .strip_suffix(" context")
                .or_else(|| inside.strip_suffix(" Context"))?;
            let (number, unit) = size.split_at(size.len().checked_sub(1)?);
            let numeric = !number.is_empty()
                && number.chars().all(|c| c.is_ascii_digit() || c == '.')
                && number.chars().next().is_some_and(|c| c.is_ascii_digit());
            (numeric && matches!(unit, "K" | "M" | "G" | "k" | "m" | "g"))
                .then(|| (size.to_owned(), tail))
        });
        match folded {
            Some((size, tail)) => {
                out.push_str(rest[..open].trim_end());
                out.push(' ');
                out.push_str(&size);
                rest = tail;
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The model label without the gateway's prefixes
/// (`compactModelLabel`, `lib/composerModelLabel.ts:24-37`).
pub fn model_label(option: &ModelOption) -> String {
    let label = option.label();
    let label = label.strip_prefix("databricks-").unwrap_or(label);
    let label = label.strip_prefix("system.ai.").unwrap_or(label);
    label.to_owned()
}

/// What the selected harness runs: a model, the harness's own choice, or
/// Smart Routing's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ModelPick {
    #[default]
    Default,
    Model(String),
    Routing,
}

impl ModelPick {
    /// The pick that still fits `catalog`: a model it no longer lists falls
    /// back to Default, and Routing only while the harness offers it. A
    /// catalog still loading keeps the model until it is read.
    pub fn revalidated(&self, catalog: &Catalog, routing_offered: bool) -> Self {
        match self {
            Self::Model(id) if matches!(catalog, Catalog::Loading) || catalog.has(id) => {
                self.clone()
            }
            Self::Routing if routing_offered => Self::Routing,
            _ => Self::Default,
        }
    }

    pub fn from_stored(model: Option<String>, routing: bool) -> Self {
        match (routing, model) {
            (true, _) => Self::Routing,
            (false, Some(model)) if !model.is_empty() => Self::Model(model),
            _ => Self::Default,
        }
    }
}

/// What a harness was last set to: its model and its effort, `""` for the
/// harness's own (`readHarnessOptions`, `lib/modePreferences.ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HarnessSetting {
    pub pick: ModelPick,
    pub effort: String,
}

/// Claude Code's effort ladder, also Devin's rungs
/// (`CLAUDE_NATIVE_EFFORTS`, `HarnessConfigControls.tsx:156-162`).
const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Pi's thinking levels (`PI_NATIVE_EFFORTS`, `HarnessConfigControls.tsx:165-173`).
const PI_EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The efforts a harness can start with: Claude Code's and Pi's fixed
/// ladders, and for Codex and Devin those the picked model, else the
/// catalog's default, lists (`nativeEffortOptions`,
/// `HarnessConfigControls.tsx:179-192`). None for any other harness.
pub fn effort_options(harness: &str, options: &[ModelOption], pick: &ModelPick) -> Vec<String> {
    match harness {
        "claude-native" => CLAUDE_EFFORTS.map(str::to_owned).to_vec(),
        "pi-native" => PI_EFFORTS.map(str::to_owned).to_vec(),
        "codex-native" | "devin-native" => {
            let model = match pick {
                ModelPick::Model(id) => Some(id.as_str()),
                _ => options
                    .iter()
                    .find(|option| option.is_default)
                    .map(|option| option.id.as_str()),
            };
            let mut efforts: Vec<String> = Vec::new();
            for effort in options
                .iter()
                .find(|option| Some(option.id.as_str()) == model)
                .map_or(&[][..], |option| &option.efforts)
            {
                if !efforts.contains(effort) {
                    efforts.push(effort.clone());
                }
            }
            efforts
        }
        _ => Vec::new(),
    }
}

/// Whether the harness calls its effort a thinking level, as Pi does.
pub fn thinking_level(harness: &str) -> bool {
    harness == "pi-native"
}

/// An effort's name: `xhigh` is xHigh and any other is capitalised
/// (`normalizeEffortLabel`, `lib/composerModelLabel.ts:95-98`), in the
/// viewer's language for the ladders' own rungs.
pub fn effort_label(effort: &str) -> String {
    if PI_EFFORTS.contains(&effort) {
        return rust_i18n::t!(format!("new_session.effort.{effort}")).to_string();
    }
    if effort.eq_ignore_ascii_case("xhigh") {
        return "xHigh".to_owned();
    }
    let mut chars = effort.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// What the create asks for besides the agent, host and workspace
/// (`NewChatDialog.tsx:6731-6772`). `prompt` is the first message, which a
/// routed create gives the router.
pub fn create_setup(
    harness: Option<&HarnessChoice>,
    (pick, effort): (&ModelPick, &str),
    (auto, sdk): (bool, Option<&str>),
    prompt: &str,
) -> CreateSetup {
    let mut setup = CreateSetup::default();
    if auto {
        setup.harness_override = Some(AUTO_HARNESS.to_owned());
        setup.routing = true;
        setup.smart_routing_message = Some(prompt.to_owned());
        return setup;
    }
    let Some(harness) = harness else {
        if let Some(sdk) = sdk {
            setup.harness_override = Some(sdk.to_owned());
            setup.routing = sdk == AUTO_HARNESS;
        }
        return setup;
    };
    if let Some(native) = harness.native {
        setup.labels = vec![
            (UI_MODE_LABEL.to_owned(), "terminal".to_owned()),
            (WRAPPER_LABEL.to_owned(), native.wrapper.to_owned()),
        ];
    }
    match pick {
        ModelPick::Default => {}
        ModelPick::Model(id) => setup.model_override = Some(id.clone()),
        ModelPick::Routing => {
            setup.routing = true;
            setup.smart_routing_message = Some(prompt.to_owned());
        }
    }
    if *pick != ModelPick::Routing && !effort.is_empty() {
        setup.reasoning_effort = Some(effort.to_owned());
    }
    setup
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::wire::RoutingSources;

    fn agent(id: &str, name: &str, harness: &str) -> Agent {
        Agent::new(id, name, Some(harness), Some(true))
    }

    fn page() -> AgentPage {
        AgentPage {
            data: vec![
                agent("polly", "polly", "claude-sdk"),
                agent("cc", "claude-native-ui", "claude-native"),
                agent("cx", "codex-native-ui", "codex-native"),
                agent("cu", "cursor-native-ui", "cursor-native"),
                agent("oc", "opencode-native-ui", "opencode-native"),
                agent("pi", "pi-native-ui", "pi-native"),
                agent("jc", "jcode", "jcode"),
                Agent::new("mine", "my-cli", Some("claude-native"), Some(false)),
            ],
            ..AgentPage::default()
        }
    }

    fn host(states: &[(&str, serde_json::Value)]) -> Host {
        let mut host = Host::new("h1", "vm", true);
        for (harness, state) in states {
            host.configured_harnesses
                .insert((*harness).to_owned(), state.clone());
        }
        host
    }

    fn ids(choices: &[HarnessChoice]) -> Vec<&str> {
        choices
            .iter()
            .map(|choice| choice.agent.id.as_str())
            .collect()
    }

    #[test]
    fn harness_rows_are_the_servers_native_and_acp_agents_by_their_product_names() {
        let labels = [HarnessInfo::new("jcode", "Jcode")];
        let rows = harnesses(&page(), &labels);
        assert_eq!(ids(&rows), ["cc", "cx", "oc", "cu", "pi", "jc"]);
        assert_eq!(rows[0].agent.display_name, "Claude Code");
        assert_eq!(rows[5].agent.display_name, "Jcode");
    }

    #[test]
    fn ready_leaders_stay_inline_and_the_rest_fold_under_other() {
        let rows = harnesses(&page(), &[]);
        let ready = serde_json::Value::Bool(true);
        let missing = serde_json::Value::from("binary-missing");
        let host = host(&[
            ("claude-native", ready.clone()),
            ("codex-native", missing.clone()),
            ("cursor-native", ready.clone()),
        ]);
        let group = HarnessGroup::split(&rows, Some(&host), None);
        assert_eq!(ids(&group.inline), ["cc", "cu"]);
        assert_eq!(ids(&group.others), ["oc", "pi", "cx", "jc"]);
        let group = HarnessGroup::split(&rows, Some(&host), Some("cx"));
        assert_eq!(ids(&group.inline), ["cc", "cu", "cx"]);
    }

    #[test]
    fn with_no_leader_ready_the_first_ready_rows_are_brought_up() {
        let rows = harnesses(&page(), &[]);
        let missing = serde_json::Value::from("binary-missing");
        let host = host(&[
            ("claude-native", missing.clone()),
            ("codex-native", missing.clone()),
            ("cursor-native", missing.clone()),
            ("opencode-native", missing.clone()),
        ]);
        let group = HarnessGroup::split(&rows, Some(&host), None);
        assert_eq!(ids(&group.inline), ["pi", "jc"]);
    }

    #[test]
    fn readiness_follows_the_hosts_report() {
        let host = host(&[
            ("a", true.into()),
            ("b", false.into()),
            ("c", "needs-auth".into()),
            ("claude-sdk", "needs-auth".into()),
            ("d", "cli-unresponsive".into()),
            ("e", "tmux-unavailable".into()),
        ]);
        let on = |harness| Readiness::on(harness, Some(&host));
        assert_eq!(on("a"), Readiness::Ready);
        assert_eq!(on("b"), Readiness::Blocked(Blocked::NeedsSetup));
        assert_eq!(on("c"), Readiness::Blocked(Blocked::NeedsAuth));
        assert_eq!(on("claude-sdk"), Readiness::MayNeedAuth);
        assert_eq!(on("d"), Readiness::Unresponsive);
        assert_eq!(on("e"), Readiness::Blocked(Blocked::NeedsTmux));
        assert_eq!(on("unlisted"), Readiness::Unknown);
        let offline = Host::new("h2", "off", false);
        assert_eq!(
            Readiness::on("a", Some(&offline)),
            Readiness::Blocked(Blocked::HostUnavailable)
        );
    }

    #[test]
    fn a_pick_keeps_only_what_the_fresh_catalog_offers() {
        let catalog = Catalog::Ready(vec![ModelOption::new("opus", Some("Opus"))]);
        let opus = ModelPick::Model("opus".into());
        let gone = ModelPick::Model("haiku".into());
        assert_eq!(opus.revalidated(&catalog, false), opus);
        assert_eq!(gone.revalidated(&catalog, false), ModelPick::Default);
        assert_eq!(gone.revalidated(&Catalog::Loading, false), gone);
        assert_eq!(
            gone.revalidated(&Catalog::Failed(None), false),
            ModelPick::Default
        );
        assert_eq!(
            ModelPick::Routing.revalidated(&catalog, false),
            ModelPick::Default
        );
        assert_eq!(
            ModelPick::Routing.revalidated(&catalog, true),
            ModelPick::Routing
        );
    }

    #[test]
    fn routing_needs_the_capability_a_router_and_an_arm() {
        let rows = harnesses(&page(), &[]);
        let mut info = Info::default();
        let host = host(&[]);
        assert!(!routes_harness(&info, &rows[0], Some(&host)));
        info.smart_routing_enabled = true;
        assert!(!routes_harness(&info, &rows[0], Some(&host)));
        info.smart_routing_sources = RoutingSources::new(false, true);
        assert!(routes_harness(&info, &rows[0], Some(&host)));
        assert!(!routes_harness(&info, &rows[2], Some(&host)));
        assert!(auto_routing_agent(&info, &rows, Some(&host)).is_none());
        info.smart_routing_sources = RoutingSources::new(true, false);
        let mut gateway = host.clone();
        for arm in ROUTING_ARMS {
            gateway
                .configured_harnesses
                .insert(arm.to_owned(), true.into());
            gateway
                .gateway_inference
                .insert(arm.to_owned(), true.into());
        }
        assert_eq!(
            auto_routing_agent(&info, &rows, Some(&gateway)).map(|choice| choice.agent.id.as_str()),
            Some("cc")
        );
    }

    #[test]
    fn the_create_carries_the_wrapper_and_the_pick_but_never_both_model_and_routing() {
        let rows = harnesses(&page(), &[]);
        let plain = create_setup(
            Some(&rows[0]),
            (&ModelPick::Default, ""),
            (false, None),
            "hi",
        );
        assert_eq!(plain.model_override, None);
        assert_eq!(plain.reasoning_effort, None, "Default effort sends nothing");
        assert!(!plain.routing);
        assert!(plain.labels.contains(&(
            "omnigent.wrapper".to_owned(),
            "claude-code-native-ui".to_owned()
        )));
        let model = create_setup(
            Some(&rows[0]),
            (&ModelPick::Model("opus".into()), "high"),
            (false, None),
            "hi",
        );
        assert_eq!(model.model_override.as_deref(), Some("opus"));
        assert_eq!(model.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(model.smart_routing_message, None);
        let routed = create_setup(
            Some(&rows[0]),
            (&ModelPick::Routing, "high"),
            (false, None),
            "hi",
        );
        assert_eq!(routed.model_override, None);
        assert_eq!(routed.reasoning_effort, None, "routing picks the effort");
        assert!(routed.routing);
        assert_eq!(routed.smart_routing_message.as_deref(), Some("hi"));
        let auto = create_setup(
            Some(&rows[0]),
            (&ModelPick::Model("opus".into()), "high"),
            (true, None),
            "hi",
        );
        assert_eq!(auto.harness_override.as_deref(), Some(AUTO_HARNESS));
        assert_eq!(auto.model_override, None);
        assert_eq!(auto.reasoning_effort, None);
        assert!(auto.labels.is_empty());
        assert_eq!(
            create_setup(None, (&ModelPick::Default, ""), (false, None), "hi"),
            CreateSetup::default()
        );
    }

    #[test]
    fn a_bundle_agents_sdk_pick_is_sent_as_its_harness_override() {
        let none = (&ModelPick::Default, "");
        let codex = create_setup(None, none, (false, Some("codex")), "hi");
        assert_eq!(codex.harness_override.as_deref(), Some("codex"));
        assert!(!codex.routing);
        assert_eq!(codex.smart_routing_message, None);
        let auto = create_setup(None, none, (false, Some(AUTO_HARNESS)), "hi");
        assert_eq!(auto.harness_override.as_deref(), Some(AUTO_HARNESS));
        assert!(auto.routing, "Smart Routing turns cost control on");
        assert_eq!(auto.smart_routing_message, None);
    }

    #[test]
    fn sdk_choices_follow_the_official_order_then_the_servers_other_harnesses() {
        let labels = sdk_labels(&[
            HarnessInfo::new("grok", "Grok Build"),
            HarnessInfo::new("codex", "Codex CLI"),
        ]);
        let ids: Vec<&str> = labels.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "claude-sdk",
                "codex",
                "cursor",
                "pi",
                "antigravity",
                "copilot",
                "grok"
            ]
        );
        assert_eq!(labels[1].1, "Codex CLI");
        let polly = AgentChoice::from_agent(&Agent::new("p", "polly", Some("claude-sdk"), None));
        let reviewer =
            AgentChoice::from_agent(&Agent::new("r", "reviewer", Some("openai-agents"), None));
        assert!(offers_sdk(&polly, &labels));
        assert!(!offers_sdk(&reviewer, &labels));
    }

    #[test]
    fn codex_offers_the_efforts_of_the_picked_model_else_the_default_one() {
        let mut fast = ModelOption::new("fast", None);
        fast.efforts = vec!["low".into(), "medium".into(), "low".into()];
        let mut deep = ModelOption::new("deep", None);
        deep.is_default = true;
        deep.efforts = vec!["high".into(), "xhigh".into()];
        let catalog = [fast, deep];
        assert_eq!(
            effort_options("codex-native", &catalog, &ModelPick::Model("fast".into())),
            ["low", "medium"]
        );
        assert_eq!(
            effort_options("codex-native", &catalog, &ModelPick::Default),
            ["high", "xhigh"]
        );
        assert_eq!(
            effort_options("claude-native", &[], &ModelPick::Default),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            effort_options("pi-native", &[], &ModelPick::Default).len(),
            7
        );
        assert!(effort_options("cursor-native", &catalog, &ModelPick::Default).is_empty());
    }

    #[test]
    fn a_context_size_folds_into_the_model_name() {
        assert_eq!(compact_label("Opus 4.7 (1M context)"), "Opus 4.7 1M");
        assert_eq!(compact_label("Sonnet (200k context)"), "Sonnet 200k");
        assert_eq!(compact_label("Haiku (fast)"), "Haiku (fast)");
        assert_eq!(compact_label("Default"), "Default");
    }

    #[test]
    fn an_effort_outside_the_ladders_is_capitalised() {
        assert_eq!(effort_label("xhigh"), "xHigh");
        assert_eq!(effort_label("medium"), "Medium");
        assert_eq!(effort_label("turbo"), "Turbo");
    }
}
