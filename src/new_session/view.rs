//! New session's landing: the composer with the host, agent and workspace
//! pickers of the official New session page (`NewChatDialog.tsx`, landing
//! mode). Start is wired for creating the session, which comes with #80.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _, Selectable as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    radio::Radio,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, anchored, deferred, div, prelude::FluentBuilder as _,
    px, transparent_black,
};
use rust_i18n::t;

mod cloud;
mod connect_host;
mod harness;
mod sdk;

use super::folder::{FolderPicker, FolderPickerEvent};
use super::launch::Launch;
use super::model::{
    AgentChoice, Blocker, Choices, HostMenu, NoHosts, OFFLINE_HOSTS_STEP, Prefill, Roster,
    basename, blocker, blurb_key, default_host, home_of, home_relative, personal_hosts,
    this_machine,
};
use super::setup::{Catalog, HarnessChoice, HarnessSetting, ModelPick};
use super::store::{self, LastChoice};
use super::worktree::{self, Age, Listing, NewBranch};
use crate::assets;
use crate::composer::{Composer, ComposerEvent, Draft, Landing, Slot, StartBlock};
use crate::db::Db;
use crate::l10n;
use crate::menu;
use crate::server::ServerUrl;
use crate::server::wire::{GitStart, HarnessInfo, Host, HostWorktree, Info, Project};
use crate::sessions::read_state::unix_now;
use crate::sessions::{LoadError, SessionSource, lucide};
use crate::shared;
use crate::sign_in::SignInEnded;
use crate::theme::AppColors;

/// A composer control (`md:h-7`) and the host trigger's width and dot
/// (`w-11`, `size-2`, `ComposerControls.tsx:180-232`).
const CONTROL: f32 = 28.;
const HOST_WIDTH: f32 = 44.;
const DOT: f32 = 8.;
/// The interface text and the menus' small headings (`text-xs leading-4`).
const TEXT: f32 = 14.;
const SMALL_TEXT: f32 = 12.;
const SMALL_LINE: f32 = 16.;
/// The host menu (`min-w-[220px]`, `sideOffset={6}`,
/// `NewChatDialog.tsx:7960-7975`).
const HOST_MENU_WIDTH: f32 = 220.;
const HOST_MENU_OFFSET: f32 = 6.;
/// The agent menu's rows (`h-8`) and its width (`min-w-[17rem]`).
const AGENT_ROW: f32 = 32.;
const AGENT_MENU_WIDTH: f32 = 278.;
/// A strip item (`h-6 px-1 gap-1`, `text-xs leading-4`, a 14 px icon,
/// `ComposerWorkspaceTrigger`).
const STRIP_ITEM: f32 = 24.;
const STRIP_TEXT: f32 = 13.;
const STRIP_LINE: f32 = 16.;
/// The workspace popover (`w-[31rem] p-1.5 gap-1`, `sideOffset={4}`,
/// `NewChatDialog.tsx:7325-7331`) and its compact rows.
const WORKSPACE_MENU_WIDTH: f32 = 496.;
const WORKSPACE_MENU_OFFSET: f32 = 4.;
const WORKSPACE_MENU_PADDING: f32 = 6.;
const WORKSPACE_ROW: f32 = 29.;
/// The folder dialog's outer frame (`max-w-5xl`) and its corners.
/// The worktree popover (`w-[min(20rem,…)] p-2 rounded-xl`), its rows
/// (`h-7`) and fields (`py-2 text-sm`).
const WORKTREE_MENU_WIDTH: f32 = 320.;
const WORKTREE_MENU_PADDING: f32 = 8.;
const WORKTREE_ROW: f32 = 28.;
const WORKTREE_FIELD: f32 = 36.;

const FOLDER_DIALOG_WIDTH: f32 = 1024.;
const FOLDER_DIALOG_RADIUS: f32 = 30.;

pub enum NewSessionEvent {
    /// The server no longer accepts the sign-in New session read it with.
    SignInEnded(Box<SignInEnded>),
    /// Start was pressed with nothing holding it back: the draft, lifted
    /// out of the composer, and what to start it with wait in
    /// [`NewSessionPage::take_launch`].
    Start,
}

/// Something read from the server: on its way, read, or not read.
enum Loaded<T> {
    Loading,
    Ready(T),
    Failed,
}

/// The menu open over New session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Host,
    Agent,
    Workspace,
    Worktree,
    Repo,
}

/// The host and harness a model catalog was read for.
type CatalogKey = (String, String);

/// The host and folder a worktree listing was read for, and whether the
/// host was online then.
type WorktreeKey = (String, String, bool);

/// New session: the landing's composer and what it starts a session with.
pub struct NewSessionPage {
    db: Db,
    source: SessionSource,
    composer: Entity<Composer>,
    /// What was picked last on this server, for the defaults.
    remembered: LastChoice,
    agents: Loaded<Roster>,
    /// The selected agent, a harness row's agent included.
    agent: Option<String>,
    /// The harnesses the picker offers (`/v1/agents`, named from
    /// `/v1/harnesses`).
    harnesses: Vec<HarnessChoice>,
    /// What the server can do, for Smart Routing.
    info: Option<Info>,
    /// The models each harness offers on each host, as read.
    catalogs: HashMap<CatalogKey, Catalog>,
    /// The model or Smart Routing picked for the selected harness, its
    /// effort (`""` for the harness's own), and the harness they were read
    /// for.
    pick: ModelPick,
    effort: String,
    pick_for: Option<String>,
    /// Each harness's remembered setting, for the rows' summaries.
    settings: HashMap<String, HarnessSetting>,
    /// The top-level Smart Routing row is chosen; it holds while the server
    /// offers it and its agent is selected.
    auto_wanted: bool,
    /// The harnesses' Other… submenu is open.
    harness_others_open: bool,
    /// The selected harness's settings flyout is open.
    edit_open: bool,
    /// `/v1/harnesses` was read for the rows' names.
    harness_names_read: bool,
    /// The `/v1/harnesses` rows, for the Agent SDK choices.
    harness_catalog: Vec<HarnessInfo>,
    /// Each bundle agent's remembered Agent SDK, by agent.
    sdks: HashMap<String, String>,
    _names_load: Option<Task<()>>,
    _catalog_loads: HashMap<CatalogKey, Task<()>>,
    _pick_load: Option<Task<()>>,
    hosts: Loaded<Vec<Host>>,
    host: Option<String>,
    /// The home folder of each host whose home listing was read.
    homes: HashMap<String, String>,
    workspace: Option<String>,
    /// The selected host's recent workspaces, newest first.
    recents: Vec<String>,
    /// The project New session was opened in, by name, if any.
    project: Option<String>,
    /// The project's defaults still to seed: each field is taken once the
    /// hosts or agents it names are read.
    prefill: Prefill,
    menu: Option<Menu>,
    /// The start Start just made, until the shell takes it.
    launch: Option<Launch>,
    /// The custom agents' Other… submenu is open.
    others_open: bool,
    /// The folded offline hosts are shown, this many of them.
    offline_open: bool,
    offline_shown: usize,
    _agents_load: Option<Task<()>>,
    _hosts_load: Option<Task<()>>,
    _home_load: Option<Task<()>>,
    _recents_load: Option<Task<()>>,
    _recents_write: Option<Task<()>>,
    _project_load: Option<Task<()>>,
    /// The picked folder's worktrees, read for `worktrees_for`.
    worktrees: Listing,
    worktrees_for: Option<WorktreeKey>,
    /// What New holds: a branch for a new worktree.
    new_branch: NewBranch,
    /// The name Generate last filled in.
    generated: Option<String>,
    branch_input: Entity<InputState>,
    base_input: Entity<InputState>,
    _worktrees_load: Option<Task<()>>,
    /// The managed sandbox chosen in place of a host, by provider (`None`
    /// for a server that names none).
    sandbox: Option<Option<String>>,
    /// The repositories the sandbox clones, and the URL being typed.
    repos: Vec<cloud::RepoRow>,
    repo_input: Entity<InputState>,
    repo_typed: String,
    _folder: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NewSessionEvent> for NewSessionPage {}

impl NewSessionPage {
    pub fn new(db: Db, source: SessionSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = cx.entity().downgrade();
        let landing = Landing {
            strip: slot(&page, Self::render_strip),
            host: slot(&page, Self::render_host),
            agent: slot(&page, Self::render_agent),
            blocker: {
                let page = page.clone();
                Rc::new(move |has_draft, cx: &App| {
                    page.upgrade()
                        .map_or(Some(None), |page| page.read(cx).start_block(has_draft, cx))
                })
            },
        };
        let composer = cx.new(|cx| Composer::landing(source.clone(), landing, window, cx));
        let branch_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(shared(t!("new_session.worktree.name_placeholder")))
        });
        let repo_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(shared(t!("new_session.sandbox.url_placeholder")))
        });
        let base_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(shared(t!("new_session.worktree.base_placeholder")))
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &ComposerEvent, window, cx| match event {
                    ComposerEvent::SignInEnded(ended) => {
                        cx.emit(NewSessionEvent::SignInEnded(ended.clone()))
                    }
                    ComposerEvent::Start => this.start(window, cx),
                    ComposerEvent::ModelTaken(_) | ComposerEvent::OpenSession(_) => {}
                },
            ),
            cx.subscribe_in(
                &branch_input,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.new_branch.name = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &base_input,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.new_branch.base = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(&repo_input, window, Self::repo_input_event),
            cx.observe_self(|this, cx| this.sync_worktrees(cx)),
        ];
        let mut page = Self {
            db,
            source,
            composer,
            remembered: LastChoice::default(),
            agents: Loaded::Loading,
            agent: None,
            harnesses: Vec::new(),
            info: None,
            catalogs: HashMap::new(),
            pick: ModelPick::Default,
            effort: String::new(),
            pick_for: None,
            settings: HashMap::new(),
            auto_wanted: false,
            harness_others_open: false,
            edit_open: false,
            harness_names_read: false,
            harness_catalog: Vec::new(),
            sdks: HashMap::new(),
            _names_load: None,
            _catalog_loads: HashMap::new(),
            _pick_load: None,
            hosts: Loaded::Loading,
            host: None,
            homes: HashMap::new(),
            workspace: None,
            recents: Vec::new(),
            project: None,
            prefill: Prefill::default(),
            menu: None,
            launch: None,
            others_open: false,
            offline_open: false,
            offline_shown: OFFLINE_HOSTS_STEP,
            _agents_load: None,
            _hosts_load: None,
            _home_load: None,
            _recents_load: None,
            _recents_write: None,
            _project_load: None,
            worktrees: Listing::Idle,
            worktrees_for: None,
            new_branch: NewBranch::default(),
            generated: None,
            branch_input,
            base_input,
            _worktrees_load: None,
            sandbox: None,
            repos: Vec::new(),
            repo_input,
            repo_typed: String::new(),
            _folder: None,
            _subscriptions: subscriptions,
        };
        page.refresh(cx);
        page
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    /// The selected agent's id, host id and workspace.
    pub fn agent(&self) -> Option<&str> {
        self.selected_agent().map(|agent| agent.id.as_str())
    }

    pub fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    pub fn workspace(&self) -> Option<&str> {
        self.workspace.as_deref()
    }

    /// The project New session is in, by name.
    pub fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Opens plain New session: no project, the plain placeholder.
    pub fn open_plain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project = None;
        self.prefill = Prefill::default();
        self._project_load = None;
        self.composer.update(cx, |composer, cx| {
            composer.set_placeholder(shared(t!("new_session.placeholder")), window, cx)
        });
        self.refresh(cx);
    }

    /// Opens New session in `project` (decision O16-6): its placeholder,
    /// and its stored host, workspace and agent seeded once read
    /// (`/?project=<name>`, `NewChatDialog.tsx:2454-2525`, `:7073-7079`).
    pub fn open_in_project(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = project.name.clone();
        self.project = Some(name.clone());
        self.prefill = Prefill::default();
        self.menu = None;
        self.composer.update(cx, |composer, cx| {
            composer.set_placeholder(
                shared(t!("new_session.placeholder_project", project = name)),
                window,
                cx,
            )
        });
        self._project_load = project.id.clone().map(|id| {
            let source = self.source.clone();
            let read = cx.background_spawn(async move { source.project_config(&id) });
            cx.spawn(async move |this, cx| {
                let result = read.await;
                this.update(cx, |this, cx| {
                    match result {
                        Ok(config) => {
                            this.prefill = Prefill::from_config(&config);
                            this.seed_from_project(cx);
                        }
                        Err(LoadError::Ended(ended)) => {
                            cx.emit(NewSessionEvent::SignInEnded(ended))
                        }
                        // The plain defaults stand.
                        Err(LoadError::Request(_)) => {}
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        self.refresh(cx);
    }

    /// Seeds what the project names once its hosts and agents are read: a
    /// listed host, then the workspace, and an offered agent.
    fn seed_from_project(&mut self, cx: &mut Context<Self>) {
        if let Loaded::Ready(hosts) = &self.hosts {
            if let Some(id) = self.prefill.host.take()
                && hosts.iter().any(|host| host.host_id == id)
                && self.host.as_deref() != Some(id.as_str())
            {
                self.set_host(Some(id), cx);
            }
            if let Some(path) = self.prefill.workspace.take() {
                self.workspace = Some(path);
            }
        }
        if let Loaded::Ready(roster) = &self.agents
            && let Some(id) = self.prefill.agent.take()
            && (roster.find(&id).is_some() || self.harnesses.iter().any(|row| row.agent.id == id))
        {
            self.agent = Some(id);
        }
        cx.notify();
    }

    /// Hook for #80: a session started in `path` on `host`, which puts the
    /// workspace first in that host's Recents. Only a successful create
    /// writes Recents (decision O16-3; the official client also writes one
    /// on folder confirm).
    pub fn record_created_workspace(&mut self, host: &str, path: &str, cx: &mut Context<Self>) {
        let (db, server) = (self.db.clone(), self.source.server().clone());
        let (host, path) = (host.to_string(), path.to_string());
        let write = cx.background_spawn(async move {
            store::add_recent(&db, &server, &host, &path).ok();
            let recents = store::recents(&db, &server, &host).unwrap_or_default();
            (host, recents)
        });
        self._recents_write = Some(cx.spawn(async move |this, cx| {
            let (host, recents) = write.await;
            this.update(cx, |this, cx| {
                if this.host.as_deref() == Some(host.as_str()) {
                    this.recents = recents;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Reads the agents and hosts again, as the official page does each
    /// time it is shown.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.catalogs.clear();
        self._catalog_loads.clear();
        self.load_agents(cx);
        self.load_hosts(cx);
    }

    /// A host connected, disconnected or changed: reads the hosts again.
    pub fn hosts_changed(&mut self, cx: &mut Context<Self>) {
        self.load_hosts(cx);
    }

    /// Puts the keyboard in the message box.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Start with nothing holding it back: lifts the draft out of the
    /// composer and hands it, with the agent, host and workspace, to the
    /// shell, which creates the session (`handleCreate`,
    /// `NewChatDialog.tsx:6287-7062`). The pickers keep their choices.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let label = self.trigger_label();
        if self.sandbox.is_some() {
            let Some(agent) = self.selected_agent().map(|agent| (agent.id.clone(), label)) else {
                return;
            };
            let draft = self
                .composer
                .update(cx, |composer, cx| composer.take_draft(window, cx));
            let setup = self.create_setup(&draft.text);
            let launch = Launch::new(
                agent,
                (String::new(), true),
                String::new(),
                None,
                setup,
                self.project.clone(),
                draft,
            );
            self.launch = Some(self.sandbox_launch(launch, cx));
            cx.emit(NewSessionEvent::Start);
            cx.notify();
            return;
        }
        let (Some(agent), Some(host), Some(workspace)) = (
            self.selected_agent().map(|agent| (agent.id.clone(), label)),
            self.selected_host()
                .map(|host| (host.host_id.clone(), host.is_online())),
            self.workspace.clone(),
        ) else {
            return;
        };
        let git = worktree::git_start(&self.worktrees, &workspace, &self.new_branch);
        let draft = self
            .composer
            .update(cx, |composer, cx| composer.take_draft(window, cx));
        let setup = self.create_setup(&draft.text);
        self.launch = Some(Launch::new(
            agent,
            host,
            workspace,
            git,
            setup,
            self.project.clone(),
            draft,
        ));
        cx.emit(NewSessionEvent::Start);
        cx.notify();
    }

    /// Puts `draft` in the message box, in place of what it held.
    pub fn put_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| {
            composer.put_draft(draft, window, cx);
            composer.focus(window, cx);
        });
    }

    /// The start Start last handed over, once.
    pub fn take_launch(&mut self) -> Option<Launch> {
        self.launch.take()
    }

    /// A start the server refused: puts the draft back into the composer,
    /// with the agent, host and workspace it was started with
    /// (`returnDraftToUser`, `NewChatDialog.tsx:6250-6285`).
    pub fn restore(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        let Launch {
            agent_id,
            host_id,
            workspace,
            git,
            draft,
            sandbox,
            ..
        } = launch;
        if let Some(sandbox) = sandbox {
            self.sandbox = Some(sandbox.provider);
            self.set_repos(sandbox.repos, window, cx);
            self.agent = Some(agent_id);
            self.menu = None;
            self.composer.update(cx, |composer, cx| {
                composer.put_draft(draft, window, cx);
                composer.focus(window, cx);
            });
            cx.notify();
            return;
        }
        self.sandbox = None;
        if self.host.as_deref() != Some(host_id.as_str()) {
            self.set_host(Some(host_id), cx);
        }
        self.workspace = Some(workspace);
        self.new_branch = match git {
            Some(GitStart::NewBranch { name, base }) => NewBranch {
                name,
                base: base.unwrap_or_default(),
                existing: false,
            },
            Some(GitStart::ExistingBranch { name }) => NewBranch {
                name,
                base: String::new(),
                existing: true,
            },
            Some(GitStart::ExistingWorktree { .. }) | None => NewBranch::default(),
        };
        self.agent = Some(agent_id);
        self.menu = None;
        self.composer.update(cx, |composer, cx| {
            composer.put_draft(draft, window, cx);
            composer.focus(window, cx);
        });
        cx.notify();
    }

    fn load_agents(&mut self, cx: &mut Context<Self>) {
        let (source, db) = (self.source.clone(), self.db.clone());
        let read = cx.background_spawn(async move {
            let stored = store::last_choice(&db, source.server()).unwrap_or_default();
            let settings = store::harness_settings(&db, source.server()).unwrap_or_default();
            let sdks = store::agent_sdks(&db, source.server()).unwrap_or_default();
            (source.agents(), stored.agent, settings, sdks)
        });
        self._agents_load = Some(cx.spawn(async move |this, cx| {
            let (result, stored, settings, sdks) = read.await;
            let auto = settings
                .get(harness::AUTO_KEY)
                .is_some_and(|setting| setting.pick == ModelPick::Routing);
            this.update(cx, |this, cx| {
                this.settings = settings;
                this.sdks = sdks;
                if this.remembered.agent.is_none() {
                    this.auto_wanted = auto;
                }
                this.remembered.agent = this.remembered.agent.take().or(stored);
                match result {
                    Ok(page) => {
                        let roster = Roster::from_page(&page);
                        this.harnesses = super::setup::harnesses(&page, &[]);
                        this.harness_names_read = false;
                        let keep = this.agent.clone().or(this.remembered.agent.clone());
                        let harness = keep
                            .clone()
                            .filter(|id| this.harnesses.iter().any(|row| &row.agent.id == id));
                        this.agent = harness.or_else(|| {
                            roster
                                .default_choice(keep.as_deref())
                                .map(|agent| agent.id.clone())
                        });
                        this.agents = Loaded::Ready(roster);
                        this.seed_from_project(cx);
                        this.revalidate(cx);
                    }
                    Err(LoadError::Ended(ended)) => cx.emit(NewSessionEvent::SignInEnded(ended)),
                    Err(LoadError::Request(_)) => {
                        if !matches!(this.agents, Loaded::Ready(_)) {
                            this.agents = Loaded::Failed;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_hosts(&mut self, cx: &mut Context<Self>) {
        let (source, db) = (self.source.clone(), self.db.clone());
        let read = cx.background_spawn(async move {
            let stored = store::last_choice(&db, source.server()).unwrap_or_default();
            (source.hosts(), stored.host)
        });
        self._hosts_load = Some(cx.spawn(async move |this, cx| {
            let (result, stored) = read.await;
            this.update(cx, |this, cx| {
                this.remembered.host = this.remembered.host.take().or(stored);
                match result {
                    Ok(hosts) => {
                        this.hosts_read(personal_hosts(hosts), cx);
                        this.seed_from_project(cx);
                        this.revalidate(cx);
                    }
                    Err(LoadError::Ended(ended)) => cx.emit(NewSessionEvent::SignInEnded(ended)),
                    Err(LoadError::Request(_)) => {
                        if !matches!(this.hosts, Loaded::Ready(_)) {
                            this.hosts = Loaded::Failed;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Takes in the hosts: the selection stays while its host is listed,
    /// else the default is picked again.
    fn hosts_read(&mut self, hosts: Vec<Host>, cx: &mut Context<Self>) {
        let kept = self
            .host
            .clone()
            .filter(|id| hosts.iter().any(|host| &host.host_id == id));
        let next = kept.or_else(|| {
            default_host(&hosts, self.remembered.host.as_deref()).map(|host| host.host_id.clone())
        });
        self.hosts = Loaded::Ready(hosts);
        if next != self.host {
            self.set_host(next, cx);
        } else if self.workspace.is_none() {
            self.seed_workspace(cx);
        }
    }

    fn listed_hosts(&self) -> &[Host] {
        match &self.hosts {
            Loaded::Ready(hosts) => hosts,
            _ => &[],
        }
    }

    fn selected_host(&self) -> Option<&Host> {
        let id = self.host.as_deref()?;
        self.listed_hosts().iter().find(|host| host.host_id == id)
    }

    fn selected_agent(&self) -> Option<&AgentChoice> {
        let id = self.agent.as_deref()?;
        match &self.agents {
            Loaded::Ready(roster) => roster.find(id).or_else(|| {
                self.harnesses
                    .iter()
                    .find(|row| row.agent.id == id)
                    .map(|row| &row.agent)
            }),
            _ => None,
        }
    }

    /// Picks the host `id`: its workspace starts from its newest recent or
    /// its home folder (`selectHost`, `NewChatDialog.tsx:3510-3545`).
    fn set_host(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.host = id;
        self.workspace = None;
        self._home_load = None;
        self.recents = Vec::new();
        self._recents_load = None;
        if let Some(host) = self.host.clone() {
            let (db, server) = (self.db.clone(), self.source.server().clone());
            let read = {
                let host = host.clone();
                cx.background_spawn(async move { store::recents(&db, &server, &host) })
            };
            self._recents_load = Some(cx.spawn(async move |this, cx| {
                let recents = read.await.unwrap_or_default();
                this.update(cx, |this, cx| {
                    if this.host.as_deref() == Some(host.as_str()) {
                        this.recents = recents;
                        if this.workspace.is_none() {
                            this.seed_workspace(cx);
                        }
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
        self.revalidate(cx);
        cx.notify();
    }

    /// The workspace a host starts with: its newest recent, else its home
    /// folder once read, and nothing on a host that is not online.
    fn seed_workspace(&mut self, cx: &mut Context<Self>) {
        if let Some(recent) = self.recents.first() {
            self.workspace = Some(recent.clone());
            self.load_home(cx);
            return;
        }
        let Some(host) = self.selected_host().filter(|host| host.is_online()) else {
            return;
        };
        let id = host.host_id.clone();
        if let Some(home) = self.homes.get(&id) {
            self.workspace = Some(home.clone());
            return;
        }
        self.load_home(cx);
    }

    /// Reads the selected host's home folder, for the seed workspace and
    /// the recents' `~`.
    fn load_home(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.selected_host().filter(|host| host.is_online()) else {
            return;
        };
        let id = host.host_id.clone();
        if self.homes.contains_key(&id) {
            return;
        }
        let source = self.source.clone();
        let read = {
            let id = id.clone();
            cx.background_spawn(async move { source.host_directory(&id, "") })
        };
        self._home_load = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| match result {
                Ok(listing) => {
                    if let Some(home) = home_of(&listing.entries) {
                        this.homes.insert(id.clone(), home.clone());
                        if this.host.as_deref() == Some(id.as_str()) && this.workspace.is_none() {
                            this.workspace = Some(home);
                        }
                    }
                    cx.notify();
                }
                Err(LoadError::Ended(ended)) => cx.emit(NewSessionEvent::SignInEnded(ended)),
                Err(LoadError::Request(_)) => {}
            })
            .ok();
        }));
    }

    fn home(&self) -> Option<&str> {
        self.homes.get(self.host.as_deref()?).map(String::as_str)
    }

    /// Why Start is off (`submitBlocker`, `NewChatDialog.tsx:5831-5921`).
    fn start_block(&self, has_draft: bool, cx: &App) -> StartBlock {
        if self.sandbox.is_some() {
            if let Some(hint) = self.sandbox_block(cx) {
                return Some(Some(shared(hint)));
            }
            if !has_draft {
                return Some(Some(shared(t!("new_session.blocked_enter_message"))));
            }
            return self.selected_agent().is_none().then_some(None);
        }
        let host = self.selected_host();
        let choices = Choices {
            host: host.map(|host| host.host_id.as_str()),
            host_online: host.is_some_and(Host::is_online),
            workspace: self.workspace.as_deref(),
            agent: self.selected_agent().is_some(),
        };
        let hint = match blocker(choices, has_draft)? {
            Blocker::HostUnavailable => t!("new_session.blocked_host_unavailable"),
            Blocker::ChooseHostAndWorkspace => t!("new_session.blocked_choose_host"),
            Blocker::EnterMessage => t!("new_session.blocked_enter_message"),
            Blocker::NoAgent => return Some(None),
        };
        Some(Some(shared(hint)))
    }

    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
        self.others_open = false;
        self.harness_others_open = false;
        self.edit_open = false;
        if self.menu == Some(Menu::Agent) {
            self.load_harness_names(cx);
            self.load_catalogs(cx);
        }
        if self.menu == Some(Menu::Workspace) {
            self.load_home(cx);
        }
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.others_open = false;
        self.harness_others_open = false;
        self.edit_open = false;
        cx.notify();
    }

    fn remember(
        &self,
        cx: &mut Context<Self>,
        write: impl FnOnce(&Db, &ServerUrl) -> anyhow::Result<()> + Send + 'static,
    ) {
        let (db, server) = (self.db.clone(), self.source.server().clone());
        cx.background_spawn(async move { write(&db, &server).ok() })
            .detach();
    }

    fn pick_host(&mut self, id: String, cx: &mut Context<Self>) {
        self.remember(cx, {
            let id = id.clone();
            move |db, server| store::set_last_host(db, server, &id)
        });
        self.remembered.host = Some(id.clone());
        self.menu = None;
        self.sandbox = None;
        if self.host.as_deref() != Some(id.as_str()) {
            self.set_host(Some(id), cx);
        }
        cx.notify();
    }

    fn pick_agent(&mut self, id: String, cx: &mut Context<Self>) {
        self.remember(cx, {
            let id = id.clone();
            move |db, server| store::set_last_agent(db, server, &id)
        });
        self.remembered.agent = Some(id.clone());
        self.agent = Some(id);
        self.set_auto(false, cx);
        self.revalidate(cx);
        self.close_menu(cx);
    }

    /// A workspace picked from Recents or confirmed in the folder dialog.
    /// Recents are left as they are: only a started session writes them
    /// ([`Self::record_created_workspace`], decision O16-3).
    fn pick_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        self.workspace = Some(path);
        self.close_menu(cx);
    }

    /// Open folder: the folder dialog on the selected host, at the
    /// workspace (`WorkspacePicker`).
    fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let Some(host) = self.host.clone() else {
            return;
        };
        let start = self.workspace.clone().unwrap_or_default();
        let home = self.home().map(str::to_owned);
        let source = self.source.clone();
        let picker = cx.new(|cx| FolderPicker::new(source, host, start, home, window, cx));
        self._folder = Some(cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &FolderPickerEvent, window, cx| match event {
                FolderPickerEvent::Confirmed(path) => {
                    window.close_dialog(cx);
                    this.pick_workspace(path.clone(), cx);
                    this.focus(window, cx);
                }
                FolderPickerEvent::Cancelled => window.close_dialog(cx),
                FolderPickerEvent::SignInEnded(ended) => {
                    window.close_dialog(cx);
                    cx.emit(NewSessionEvent::SignInEnded(ended.clone()));
                }
            },
        ));
        let focus = picker.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, _, cx| {
            let colors = AppColors::of(cx);
            dialog
                .w(px(FOLDER_DIALOG_WIDTH))
                .centered()
                .close_button(false)
                // Enter belongs to the search field, which opens what it
                // names; Confirm is the footer's button.
                .on_ok(|_, _, _| false)
                .p_0()
                .rounded(px(FOLDER_DIALOG_RADIUS))
                .bg(colors.menu_surface)
                .border_color(colors.menu_border)
                .child(picker.clone())
        });
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }

    /// Reads the worktrees of the picked folder's repository again when the
    /// host, the folder or the host's being online changed; a listing read
    /// for another folder is never kept (`useHostWorktrees`).
    fn sync_worktrees(&mut self, cx: &mut Context<Self>) {
        let key = self
            .selected_host()
            .zip(self.workspace.as_deref().map(str::trim))
            .filter(|(_, path)| !path.is_empty())
            .map(|(host, path)| (host.host_id.clone(), path.to_owned(), host.is_online()));
        if key == self.worktrees_for {
            return;
        }
        self.worktrees_for = key.clone();
        self._worktrees_load = None;
        self.worktrees = match &key {
            None => Listing::Idle,
            Some((_, _, false)) => Listing::Offline,
            Some(_) => Listing::Loading,
        };
        cx.notify();
        let Some((host, path, true)) = key else {
            return;
        };
        let source = self.source.clone();
        let read = {
            let (host, path) = (host.clone(), path.clone());
            cx.background_spawn(async move { source.host_worktrees(&host, &path) })
        };
        self._worktrees_load = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                if this
                    .worktrees_for
                    .as_ref()
                    .is_none_or(|(for_host, for_path, _)| *for_host != host || *for_path != path)
                {
                    return;
                }
                this.worktrees = match result {
                    Ok(Some(worktrees)) => Listing::Git(worktrees),
                    Ok(None) => Listing::NotGit,
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(NewSessionEvent::SignInEnded(ended));
                        Listing::Failed
                    }
                    Err(LoadError::Request(_)) => Listing::Failed,
                };
                // A folder confirmed outside Git takes no worktree choice.
                if this.worktrees == Listing::NotGit {
                    this.new_branch = NewBranch::default();
                    this.generated = None;
                    if this.menu == Some(Menu::Worktree) {
                        this.menu = None;
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The linked worktree the workspace is in.
    fn active_worktree(&self) -> Option<&HostWorktree> {
        self.worktrees.active(self.workspace.as_deref()?)
    }

    /// Opens the worktree popover with New showing what it holds.
    fn toggle_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, base) = (self.new_branch.name.clone(), self.new_branch.base.clone());
        self.branch_input
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.base_input
            .update(cx, |input, cx| input.set_value(base, window, cx));
        self.toggle_menu(Menu::Worktree, cx);
    }

    /// No worktree: the folder itself, and from a linked worktree back to
    /// the main checkout (`NewChatDialog.tsx:7438-7446`).
    fn pick_no_worktree(&mut self, cx: &mut Context<Self>) {
        if self.active_worktree().is_some()
            && let Some(main) = self.worktrees.main()
        {
            self.workspace = Some(main.path.clone());
        }
        self.new_branch = NewBranch::default();
        self.close_menu(cx);
    }

    /// A linked worktree the host listed: its own path becomes the
    /// workspace, as the host reported it.
    fn pick_worktree(&mut self, path: String, cx: &mut Context<Self>) {
        self.workspace = Some(path);
        self.new_branch = NewBranch::default();
        self.close_menu(cx);
    }

    /// Generate: a fresh `worktree-<8 hex>` name in New, still editable.
    fn generate_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = worktree::generated_name();
        self.generated = Some(name.clone());
        self.new_branch.name = name.clone();
        self.branch_input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn set_existing_branch(&mut self, existing: bool, cx: &mut Context<Self>) {
        self.new_branch.existing = existing;
        cx.notify();
    }

    /// The branch chip's name and description (`composerWorktreeHeaderState`,
    /// `NewChatDialog.tsx:735-801`), and why it is off, if it is.
    fn worktree_state(&self) -> (String, String, Option<String>) {
        let none = t!("new_session.worktree.none").to_string();
        let name = self.new_branch.name.trim();
        let off = match &self.worktrees {
            Listing::Git(_) => None,
            Listing::Loading => Some(t!("new_session.worktree.loading").to_string()),
            Listing::Offline => Some(t!("new_session.worktree.host_offline").to_string()),
            Listing::Failed => Some(t!("new_session.worktree.unavailable").to_string()),
            Listing::Idle | Listing::NotGit => {
                Some(t!("new_session.worktree.unavailable_non_git").to_string())
            }
        };
        if !name.is_empty() {
            let description = if self.new_branch.existing {
                t!("new_session.worktree.existing_branch", branch = name)
            } else if self.generated.as_deref() == Some(name) {
                t!("new_session.worktree.new_generated", branch = name)
            } else {
                t!("new_session.worktree.new_branch", branch = name)
            };
            return (name.to_owned(), description.to_string(), off);
        }
        if let Some(off) = off {
            return (none, off.clone(), Some(off));
        }
        if let Some(active) = self.active_worktree() {
            let label = worktree::display_name(&active.path).to_owned();
            let description = match &active.branch {
                Some(branch) if !active.detached => {
                    t!("new_session.worktree.existing_worktree", branch = branch)
                }
                _ => t!("new_session.worktree.existing_detached", path = active.path),
            };
            return (label, description.to_string(), None);
        }
        let main = self
            .workspace
            .as_deref()
            .and_then(|workspace| self.worktrees.matched(workspace));
        let description = match main {
            Some(main) if main.detached => t!("new_session.worktree.create_from_detached"),
            Some(HostWorktree {
                branch: Some(branch),
                ..
            }) => t!("new_session.worktree.create_from_main", branch = branch),
            Some(_) => t!("new_session.worktree.create_from_main_plain"),
            None => t!("new_session.worktree.create_or_select"),
        };
        (none, description.to_string(), None)
    }

    /// The host trigger and, open, its menu (`ComposerHostTrigger`,
    /// `NewChatDialog.tsx:7940-8160`).
    fn render_host(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let open = self.menu == Some(Menu::Host);
        let host = self.selected_host();
        let cloud = self.sandbox_label();
        let label = match host {
            _ if cloud.is_some() => t!(
                "new_session.sandbox.host_label",
                host = cloud.clone().unwrap_or_default()
            ),
            Some(host) => t!(
                "new_session.host_label",
                host = self.host_name(host),
                status = if host.is_online() {
                    t!("new_session.host_online")
                } else {
                    t!("new_session.host_offline")
                }
            ),
            None => t!("new_session.no_host_selected"),
        };
        let online = host.is_some_and(Host::is_online);
        let (muted, muted_fg) = (theme.muted, theme.muted_foreground);
        let trigger = Button::new("new-session-host")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(muted_fg)
                    .hover(muted)
                    .active(muted),
            )
            .accessibility_label(shared(label))
            .aria_expanded(open)
            .selected(open)
            .w(px(HOST_WIDTH))
            .h(px(CONTROL))
            .p_0()
            .rounded(px(8.))
            .child(
                l10n::row(cx)
                    .size_full()
                    .ps(px(4.), cx)
                    .pe(px(8.), cx)
                    .gap(px(2.))
                    .items_center()
                    .justify_center()
                    .when(cloud.is_none(), |row| {
                        row.child(status_dot(online, muted_fg, theme.success))
                            .child(lucide("laptop").size(px(16.)).text_color(muted_fg))
                    })
                    .when(cloud.is_some(), |row| {
                        row.child(lucide("monitor-cloud").size(px(16.)).text_color(muted_fg))
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Host, cx)));
        let menu = open.then(|| self.render_host_menu(window, cx));
        div()
            .relative()
            .flex_shrink_0()
            .child(trigger)
            .children(menu)
            .into_any_element()
    }

    /// What the host menu calls `host`: This machine for the one online
    /// host of a server on this computer (`HostOption`).
    fn host_name(&self, host: &Host) -> String {
        let loopback = self.source.server().is_loopback_origin();
        if this_machine(self.listed_hosts(), loopback) == Some(host.host_id.as_str()) {
            t!("new_session.this_machine").to_string()
        } else {
            host.name.clone()
        }
    }

    fn render_host_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let listing = HostMenu::new(self.listed_hosts(), self.host.as_deref());
        let failed = matches!(self.hosts, Loaded::Failed);
        let empty = if failed {
            Some(t!("new_session.hosts_failed"))
        } else {
            listing.empty.map(|empty| match empty {
                NoHosts::NoneConnected => t!("new_session.no_hosts_connected"),
                NoHosts::NoneOnline => t!("new_session.no_hosts_online"),
            })
        };
        let rows: Vec<AnyElement> = listing
            .listed
            .iter()
            .map(|host| self.render_host_row(host, cx))
            .collect();
        let offline = (!listing.offline.is_empty()).then(|| {
            let count = listing.offline.len();
            let shown = self.offline_shown.min(count);
            let open = self.offline_open;
            let toggle = menu_row!("new-session-offline-hosts", cx)
                .aria_label(shared(t!("new_session.offline_hosts", count = count)))
                .aria_expanded(open)
                .text_color(muted_fg)
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        l10n::forward_icon(cx)
                    })
                    .size(px(14.))
                    .text_color(muted_fg),
                )
                .child(shared(t!("new_session.offline_hosts", count = count)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.offline_open = !this.offline_open;
                    cx.notify();
                }));
            let more = (open && shown < count).then(|| {
                menu_row!("new-session-offline-more", cx)
                    .text_color(muted_fg)
                    .text_size(px(SMALL_TEXT))
                    .child(shared(t!(
                        "new_session.show_more_hosts",
                        count = count - shown
                    )))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.offline_shown += OFFLINE_HOSTS_STEP;
                        cx.notify();
                    }))
            });
            let hosts: Vec<AnyElement> = if open {
                listing.offline[..shown]
                    .iter()
                    .map(|host| self.render_host_row(host, cx))
                    .collect()
            } else {
                Vec::new()
            };
            v_flex()
                .child(menu::separator(4., 4., cx))
                .child(toggle)
                .children(hosts)
                .children(more)
        });
        let cloud = self.render_sandbox_rows(cx);
        let surface = menu::surface("new-session-host-menu".into(), HOST_MENU_WIDTH, cx)
            .aria_label(shared(t!("new_session.my_machines")))
            .children(cloud)
            .child(menu_heading(t!("new_session.my_machines").to_string(), cx))
            .when_some(empty, |surface, empty| {
                surface.child(
                    div()
                        .id("new-session-no-hosts")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(shared(empty.clone()))
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(SMALL_TEXT))
                        .line_height(px(SMALL_LINE))
                        .text_color(muted_fg)
                        .child(shared(empty)),
                )
            })
            .children(rows)
            .children(offline)
            .child(self.render_connect_host_row(cx));
        below(
            "new-session-host-backdrop",
            surface.into_any_element(),
            CONTROL + HOST_MENU_OFFSET,
            false,
            window,
            cx,
        )
    }

    fn render_host_row(&self, host: &Host, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let selected =
            self.sandbox.is_none() && self.host.as_deref() == Some(host.host_id.as_str());
        let online = host.is_online();
        let name = self.host_name(host);
        let detail = (name != host.name).then(|| format!(" • {}", host.name));
        let id = host.host_id.clone();
        let label = if online {
            name.clone()
        } else {
            t!(
                "new_session.host_offline_title",
                name = name,
                status = t!("new_session.host_offline")
            )
            .to_string()
        };
        menu_row!(format!("new-session-host-{}", host.host_id), cx)
            .aria_label(shared(label))
            .aria_selected(selected)
            .when(selected, |row| row.bg(menu::highlight(cx)))
            .when(!online, |row| row.opacity(0.5))
            .when(online, |row| {
                let hover = menu::highlight(cx);
                row.cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_host(id.clone(), cx)))
            })
            .child(status_dot(online, muted_fg, theme.success))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .items_baseline()
                    .child(div().truncate().child(name))
                    .children(detail.map(|detail| {
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(SMALL_TEXT))
                            .text_color(muted_fg)
                            .child(detail)
                    })),
            )
            .a11y_disabled(!online)
            .into_any_element()
    }

    /// The agent trigger and, open, its menu: the Agents group of the
    /// official picker (`AgentHarnessPicker`, `NewChatDialog.tsx:1430-1900`).
    fn render_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let open = self.menu == Some(Menu::Agent);
        let (muted, muted_fg, fg) = (theme.muted, theme.muted_foreground, theme.foreground);
        let agent = self.selected_agent().cloned();
        let label = self.trigger_label();
        let effort = self.trigger_effort().or_else(|| self.trigger_sdk());
        let routes = self.trigger_routes();
        let harness = self.selected_harness().is_some();
        let icon = agent.as_ref().map(|agent| {
            if routes {
                lucide("wand-sparkles").size(px(16.)).text_color(muted_fg)
            } else if harness {
                Icon::new(IconName::Bot).size(px(16.)).text_color(muted_fg)
            } else {
                agent_icon(agent, cx)
            }
        });
        let trigger = Button::new("new-session-agent")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(fg)
                    .hover(muted)
                    .active(muted),
            )
            .accessibility_label(shared(match &effort {
                Some(effort) => format!("{label} {effort}"),
                None => label.clone(),
            }))
            .aria_expanded(open)
            .selected(open)
            .h(px(CONTROL))
            .min_w_0()
            .px(px(8.))
            .rounded(px(8.))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .children(icon)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(TEXT))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(label),
                    )
                    .children(effort.map(|effort| {
                        div()
                            .id("new-session-agent-effort")
                            .test_support()
                            .aria_label(shared(effort.clone()))
                            .flex_shrink_0()
                            .text_size(px(TEXT))
                            .line_height(px(20.))
                            .text_color(muted_fg)
                            .child(effort)
                    }))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(16.))
                            .text_color(muted_fg.opacity(0.6)),
                    ),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Agent, cx)));
        let menu = open.then(|| self.render_agent_menu(window, cx));
        div()
            .relative()
            .min_w_0()
            .child(trigger)
            .children(menu)
            .into_any_element()
    }

    fn render_agent_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let surface = menu::surface("new-session-agent-menu".into(), AGENT_MENU_WIDTH, cx)
            .aria_label(shared(t!("new_session.agents_heading")));
        let surface = match &self.agents {
            Loaded::Loading => surface.child(
                div()
                    .id("new-session-agents-loading")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(shared(t!("new_session.loading_agents")))
                    .h(px(AGENT_ROW))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .child(
                        Icon::default()
                            .path(assets::LOADER_CIRCLE)
                            .size(px(16.))
                            .text_color(muted_fg),
                    ),
            ),
            Loaded::Failed => surface.child(empty_agents(
                t!("new_session.agents_failed_title").to_string(),
                t!("new_session.agents_failed_detail").to_string(),
                cx,
            )),
            Loaded::Ready(roster) if roster.is_empty() && self.harnesses.is_empty() => surface
                .child(empty_agents(
                    t!("new_session.no_agents_title").to_string(),
                    t!("new_session.no_agents_detail").to_string(),
                    cx,
                )),
            Loaded::Ready(roster) => {
                let rows: Vec<AnyElement> = roster
                    .inline
                    .iter()
                    .map(|agent| self.render_agent_row(agent, cx))
                    .collect();
                let others = (!roster.others.is_empty())
                    .then(|| self.render_other_agents(&roster.others, window, cx));
                let harnesses = self.render_harness_section(window, cx);
                let agents = !roster.is_empty();
                surface
                    .children(harnesses)
                    .when(agents, |surface| {
                        surface.child(menu_heading(
                            t!("new_session.agents_heading").to_string(),
                            cx,
                        ))
                    })
                    .children(rows)
                    .children(others)
            }
        };
        below(
            "new-session-agent-backdrop",
            surface.into_any_element(),
            CONTROL + HOST_MENU_OFFSET,
            true,
            window,
            cx,
        )
    }

    fn render_agent_row(&self, agent: &AgentChoice, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let selected = self.agent.as_deref() == Some(agent.id.as_str());
        let hover = menu::highlight(cx);
        let id = agent.id.clone();
        let blurb = blurb_key(&agent.name).map(|key| t!(key).to_string());
        let base = format!("new-session-agent-{}", agent.id);
        let sdk = self.offers_sdk(agent);
        let summary = sdk.then(|| {
            let summary = self.sdk_summary(agent);
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "{base}-summary"
                ))))
                .test_support()
                .aria_label(shared(summary.clone()))
                .flex_shrink_0()
                .text_size(px(SMALL_TEXT + 1.))
                .text_color(muted_fg)
                .child(summary)
        });
        let edit = sdk.then(|| {
            let id = id.clone();
            div()
                .id(ElementId::Name(SharedString::from(format!("{base}-edit"))))
                .test_support()
                .role(Role::Button)
                .aria_label(shared(t!("new_session.harness.edit")))
                .aria_expanded(selected && self.edit_open)
                .flex_shrink_0()
                .px(px(4.))
                .rounded(px(4.))
                .text_size(px(SMALL_TEXT + 1.))
                .text_color(muted_fg)
                .cursor_pointer()
                .hover(move |edit| edit.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_edit(id.clone(), cx);
                }))
                .child(shared(t!("new_session.harness.edit")))
        });
        let flyout = if sdk && selected && self.edit_open {
            let rows = self.render_sdk_flyout(agent, cx);
            Some(harness::beside(
                "new-session-agent-flyout",
                shared(agent.display_name.clone()),
                rows,
                240.,
                cx,
            ))
        } else {
            None
        };
        let row = menu_row!(base, cx)
            .h(px(AGENT_ROW))
            .px(px(8.))
            .aria_label(shared(agent.display_name.clone()))
            .aria_selected(selected)
            .when(selected, |row| row.bg(hover))
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_agent(id.clone(), cx)))
            .child(agent_icon(agent, cx))
            .child(div().flex_shrink_0().child(agent.display_name.clone()))
            .children(blurb.map(|blurb| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(SMALL_TEXT + 1.))
                    .text_color(muted_fg)
                    .child(blurb)
            }))
            .when(sdk, |row| row.child(div().flex_1()))
            .children(summary)
            .children(edit);
        div()
            .relative()
            .child(row)
            .children(flyout)
            .into_any_element()
    }

    /// Other…: the viewer's custom agents in a submenu beside the menu.
    fn render_other_agents(
        &self,
        others: &[AgentChoice],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let open = self.others_open;
        let rows: Vec<AnyElement> = others
            .iter()
            .map(|agent| self.render_agent_row(agent, cx))
            .collect();
        let _ = window;
        let submenu = open.then(|| {
            harness::beside(
                "new-session-other-agents",
                shared(t!("new_session.other_agents")),
                rows,
                200.,
                cx,
            )
        });
        div()
            .relative()
            .child(
                menu_row!("new-session-agent-other", cx)
                    .h(px(AGENT_ROW))
                    .px(px(8.))
                    .aria_label(shared(t!("new_session.other_agents")))
                    .aria_expanded(open)
                    .justify_between()
                    .when(open, |row| row.bg(hover))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.others_open = !this.others_open;
                        this.harness_others_open = false;
                        this.edit_open = false;
                        cx.notify();
                    }))
                    .child(shared(t!("new_session.other_agents")))
                    .child(
                        Icon::new(l10n::forward_icon(cx))
                            .size(px(16.))
                            .text_color(muted_fg),
                    ),
            )
            .children(submenu)
            .into_any_element()
    }

    /// The workspace strip above the card: the working directory chip and,
    /// open, its popover (`ComposerWorkspaceTrigger`, `NewChatDialog.tsx:7150-7370`),
    /// then the branch chip and its worktree popover (`:7382-7565`).
    fn render_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.sandbox.is_some() {
            let chip = self.render_repo_chip(window, cx);
            let colors = AppColors::of(cx);
            return l10n::row(cx)
                .id("composer-workspace")
                .test_support()
                .role(Role::Group)
                .mx(px(12.))
                .mb(px(-1.))
                .h(px(37.))
                .px(px(8.))
                .gap(px(8.))
                .items_center()
                .rounded_t(px(16.))
                .border_1()
                .border_b_0()
                .border_color(colors.composer_strip_border)
                .bg(colors.composer_strip)
                .child(chip)
                .into_any_element();
        }
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let muted_fg = theme.muted_foreground;
        let open = self.menu == Some(Menu::Workspace);
        let no_host = self.selected_host().is_none();
        let name = self
            .worktrees
            .main()
            .map(|main| basename(&main.path))
            .or_else(|| self.workspace.as_deref().map(basename));
        let label = if no_host {
            t!(
                "new_session.workspace_label",
                path = t!("new_session.no_host_selected")
            )
        } else {
            t!(
                "new_session.workspace_label",
                path = self
                    .workspace
                    .clone()
                    .unwrap_or_else(|| t!("new_session.workspace_not_selected").to_string())
            )
        };
        let tooltip = if no_host {
            t!("new_session.no_host_selected")
        } else if let Some(path) = &self.workspace {
            t!("new_session.workspace_label", path = path)
        } else {
            t!("new_session.workspace_tooltip_none")
        };
        let chip = Button::new("new-session-workspace")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(muted_fg)
                    .hover(theme.muted)
                    .active(theme.muted),
            )
            .accessibility_label(shared(label))
            .tooltip(shared(tooltip))
            .aria_expanded(open)
            .selected(open)
            .disabled(no_host)
            .h(px(STRIP_ITEM))
            .min_w_0()
            .px(px(4.))
            .rounded(px(6.))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .text_size(px(STRIP_TEXT))
                    .line_height(px(STRIP_LINE))
                    .text_color(muted_fg)
                    .child(
                        if matches!(self.worktrees, Listing::Git(_)) {
                            lucide("folder-git-2")
                        } else {
                            Icon::new(IconName::Folder)
                        }
                        .size(px(14.))
                        .text_color(muted_fg)
                        .flex_shrink_0(),
                    )
                    .when(!no_host, |row| {
                        row.children(name.map(|name| div().min_w_0().truncate().child(name)))
                    })
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    ),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Workspace, cx)));
        let popover = open.then(|| self.render_workspace_menu(window, cx));
        l10n::row(cx)
            .id("composer-workspace")
            .test_support()
            .role(Role::Group)
            .mx(px(12.))
            .mb(px(-1.))
            .h(px(37.))
            .px(px(8.))
            .gap(px(8.))
            .items_center()
            .rounded_t(px(16.))
            .border_1()
            .border_b_0()
            .border_color(colors.composer_strip_border)
            .bg(colors.composer_strip)
            .child(div().relative().min_w_0().child(chip).children(popover))
            .child(self.render_branch_chip(window, cx))
            .into_any_element()
    }

    /// The branch chip (`new-chat-landing-branch-chip`): the worktree the
    /// session starts in, or None. Off, rather than hidden as in the
    /// official app, while the folder is outside Git, the host offline or
    /// the listing out of reach, with the reason as its tooltip.
    fn render_branch_chip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let open = self.menu == Some(Menu::Worktree);
        let no_host = self.selected_host().is_none();
        let (name, description, off) = self.worktree_state();
        let (label, tooltip) = if no_host {
            let none = t!("new_session.no_host_selected").to_string();
            (none.clone(), none)
        } else {
            (description.clone(), off.clone().unwrap_or(description))
        };
        let loading = self.worktrees == Listing::Loading;
        let chip = Button::new("new-session-branch")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(muted_fg)
                    .hover(theme.muted)
                    .active(theme.muted),
            )
            .accessibility_label(shared(label))
            .tooltip(shared(tooltip))
            .aria_expanded(open)
            .selected(open)
            .disabled(no_host || off.is_some())
            .when((no_host || off.is_some()) && !loading, |chip| {
                chip.opacity(0.5)
            })
            .h(px(STRIP_ITEM))
            .min_w_0()
            .px(px(4.))
            .rounded(px(6.))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .text_size(px(STRIP_TEXT))
                    .line_height(px(STRIP_LINE))
                    .text_color(muted_fg)
                    .child(
                        lucide("git-fork")
                            .size(px(14.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    )
                    .when(!no_host, |row| {
                        row.child(div().min_w_0().truncate().child(name))
                    })
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    ),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_worktrees(window, cx)));
        let popover = open.then(|| self.render_worktree_menu(window, cx));
        div()
            .relative()
            .min_w_0()
            .child(chip)
            .children(popover)
            .into_any_element()
    }

    /// The worktree popover: No worktree, the linked worktrees the host
    /// listed, and New, a branch for a new worktree with its base or, a
    /// spec addition, an existing branch checked out into one.
    fn render_worktree_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted_fg, border) = (theme.muted_foreground, theme.border);
        let hover = menu::highlight(cx);
        let named = !self.new_branch.name.trim().is_empty();
        let active = self.active_worktree().map(|active| active.path.clone());
        let now = unix_now();
        let separator = || div().my(px(4.)).h(px(1.)).flex_shrink_0().bg(border);
        let none_checked = !named && active.is_none();
        let no_worktree = worktree_row!("new-session-no-worktree", none_checked, hover, cx)
            .on_click(cx.listener(|this, _, _, cx| this.pick_no_worktree(cx)))
            .child(
                Radio::new("new-session-no-worktree-radio")
                    .checked(none_checked)
                    .accessibility_label(shared(t!("new_session.worktree.no_worktree")))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_no_worktree(cx))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.foreground)
                    .child(shared(t!("new_session.worktree.no_worktree"))),
            );
        let linked: Vec<AnyElement> = self
            .worktrees
            .linked()
            .enumerate()
            .map(|(at, worktree)| {
                let checked = !named && active.as_deref() == Some(worktree.path.as_str());
                let display = worktree::display_name(&worktree.path).to_owned();
                let age = age_label(worktree::age(worktree.updated_at, now));
                let tip = [
                    format!("{display} · {age}"),
                    worktree.path.clone(),
                    worktree
                        .branch
                        .clone()
                        .unwrap_or_else(|| t!("new_session.worktree.detached_head").to_string()),
                    if worktree.detached {
                        t!("new_session.worktree.detached").to_string()
                    } else {
                        t!("new_session.worktree.checked_out").to_string()
                    },
                ]
                .join("\n");
                let path = worktree.path.clone();
                let picked = path.clone();
                worktree_row!(format!("new-session-worktree-{at}"), checked, hover, cx)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pick_worktree(path.clone(), cx)),
                    )
                    .child(
                        Radio::new(SharedString::from(format!(
                            "new-session-worktree-{at}-radio"
                        )))
                        .checked(checked)
                        .accessibility_label(shared(t!("new_session.worktree.use", name = display)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.pick_worktree(picked.clone(), cx)
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.foreground)
                            .child(display),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(SMALL_TEXT))
                            .line_height(px(SMALL_LINE))
                            .text_color(muted_fg)
                            .child(age),
                    )
                    .into_any_element()
            })
            .collect();
        let worktrees = (!linked.is_empty()).then(|| {
            v_flex()
                .child(separator())
                .child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(SMALL_TEXT))
                        .line_height(px(SMALL_LINE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .text_start(cx)
                        .child(shared(t!("new_session.worktree.heading"))),
                )
                .child(
                    v_flex()
                        .id("new-session-worktree-list")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .gap(px(1.))
                        .children(linked),
                )
        });
        let generate = Button::new("new-session-branch-generate")
            .ghost()
            .xsmall()
            .icon(lucide("shuffle").size(px(16.)))
            .text_color(muted_fg)
            .accessibility_label(shared(t!("new_session.worktree.generate")))
            .tooltip(shared(t!("new_session.worktree.generate")))
            .on_click(cx.listener(|this, _, window, cx| this.generate_branch(window, cx)));
        let field = |input: &Entity<InputState>, id: &'static str, label: String| {
            Input::new(input)
                .id(id)
                .aria_label(shared(label))
                .h(px(WORKTREE_FIELD))
                .text_size(px(TEXT))
        };
        let existing = self.new_branch.existing;
        let new_fields = v_flex()
            .gap(px(4.))
            .child(
                field(
                    &self.branch_input,
                    "new-session-branch-input",
                    t!("new_session.worktree.new").to_string(),
                )
                .suffix(generate),
            )
            .when(named, |fields| {
                fields
                    .child(
                        div().px(px(2.)).py(px(2.)).child(
                            Checkbox::new("new-session-existing-branch")
                                .checked(existing)
                                .label(shared(t!("new_session.worktree.existing")))
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_existing_branch(*checked, cx)
                                })),
                        ),
                    )
                    .when(!existing, |fields| {
                        fields.child(field(
                            &self.base_input,
                            "new-session-base-input",
                            t!("new_session.worktree.base").to_string(),
                        ))
                    })
            });
        let surface = menu::surface("new-session-worktree-menu".into(), WORKTREE_MENU_WIDTH, cx)
            .w(px(WORKTREE_MENU_WIDTH))
            .p(px(WORKTREE_MENU_PADDING))
            .rounded(px(12.))
            .aria_label(shared(t!("new_session.worktree.choose")))
            .child(
                v_flex()
                    .id("new-session-worktree-choices")
                    .test_support()
                    .role(Role::RadioGroup)
                    .aria_label(shared(t!("new_session.worktree.choose")))
                    .child(no_worktree)
                    .children(worktrees),
            )
            .child(separator())
            .child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(TEXT))
                    .line_height(px(20.))
                    .text_color(muted_fg)
                    .text_start(cx)
                    .child(shared(t!("new_session.worktree.new"))),
            )
            .child(new_fields);
        below(
            "new-session-worktree-backdrop",
            surface.into_any_element(),
            STRIP_ITEM + WORKSPACE_MENU_OFFSET,
            false,
            window,
            cx,
        )
    }

    fn render_workspace_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let home = self.home();
        let rows: Vec<AnyElement> = self
            .recents
            .iter()
            .enumerate()
            .map(|(at, path)| {
                let shown = home_relative(path, home);
                let selected = self.workspace.as_deref() == Some(path.as_str());
                let picked = path.clone();
                workspace_row!(format!("new-session-recent-{at}"), cx)
                    .aria_label(shared(path.clone()))
                    .aria_selected(selected)
                    .when(selected, |row| row.bg(hover))
                    .hover(move |row| row.bg(hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pick_workspace(picked.clone(), cx)),
                    )
                    .child(
                        Icon::new(IconName::Folder)
                            .size(px(16.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    )
                    .child(div().min_w_0().truncate().child(shown))
                    .into_any_element()
            })
            .collect();
        let recents = (!rows.is_empty()).then(|| {
            v_flex()
                .gap(px(4.))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(SMALL_TEXT))
                        .line_height(px(SMALL_LINE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child(shared(t!("new_session.recents"))),
                )
                .child(v_flex().children(rows))
                .child(div().my(px(4.)).h(px(1.)).bg(cx.theme().border))
        });
        let surface = menu::surface(
            "new-session-workspace-menu".into(),
            WORKSPACE_MENU_WIDTH,
            cx,
        )
        .w(px(WORKSPACE_MENU_WIDTH))
        .p(px(WORKSPACE_MENU_PADDING))
        .gap(px(4.))
        .aria_label(shared(t!("new_session.recents")))
        .children(recents)
        .child(
            workspace_row!("new-session-open-folder".to_owned(), cx)
                .aria_label(shared(t!("new_session.open_folder")))
                .hover(move |row| row.bg(hover))
                .on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx)))
                .child(
                    Icon::new(IconName::FolderOpen)
                        .size(px(16.))
                        .text_color(muted_fg)
                        .flex_shrink_0(),
                )
                .child(shared(t!("new_session.open_folder"))),
        );
        below(
            "new-session-workspace-backdrop",
            surface.into_any_element(),
            STRIP_ITEM + WORKSPACE_MENU_OFFSET,
            false,
            window,
            cx,
        )
    }
}

impl Render for NewSessionPage {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("new-session")
            .test_support()
            .w_full()
            .child(self.composer.clone())
    }
}

/// A slot that draws `render` of the page, for the composer.
fn slot(
    page: &WeakEntity<NewSessionPage>,
    render: fn(&mut NewSessionPage, &mut Window, &mut Context<NewSessionPage>) -> AnyElement,
) -> Slot {
    let page = page.clone();
    Rc::new(move |window, cx| {
        page.update(cx, |page, cx| render(page, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    })
}

/// The host's status: a green dot online, a hollow ring otherwise
/// (`HostStatusDot`, `size-2`, `ring-[1.5px]`).
fn status_dot(online: bool, ring: Hsla, fill: Hsla) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(DOT))
                .rounded_full()
                .when(online, |dot| dot.bg(fill))
                .when(!online, |dot| dot.border(px(1.5)).border_color(ring)),
        )
}

/// Polly and Debby's bundle mark, or the bot for any other agent
/// (`ComposerAgentIcon`).
fn agent_icon(agent: &AgentChoice, cx: &App) -> Icon {
    if agent.is_bundle() {
        Icon::default()
            .path(assets::AGENT_BUNDLE)
            .size(px(16.))
            .text_color(AppColors::of(cx).agent_bundle_mark)
    } else {
        lucide("bot")
            .size(px(16.))
            .text_color(cx.theme().muted_foreground)
    }
}

/// A menu's small heading (`px-2 py-1 text-xs text-muted-foreground`).
fn menu_heading(text: String, cx: &App) -> impl IntoElement {
    div()
        .px(px(8.))
        .py(px(4.))
        .text_size(px(SMALL_TEXT))
        .line_height(px(SMALL_LINE))
        .text_color(cx.theme().muted_foreground)
        .text_start(cx)
        .child(text)
}

/// A menu row of the official menus (`MenuItem`).
macro_rules! menu_row {
    ($id:expr, $cx:expr) => {
        l10n::row($cx)
            .id(ElementId::Name(SharedString::from($id)))
            .test_support()
            .role(Role::MenuItem)
            .min_h(px(menu::ROW_HEIGHT))
            .px(px(menu::ROW_INSET))
            .gap(px(menu::ICON_GAP))
            .items_center()
            .rounded(px(menu::ROW_RADIUS))
            .text_size(px($crate::new_session::view::TEXT))
            .line_height(px(20.))
    };
}
use menu_row;

/// A row of the workspace popover (`MenuItem density="compact"`,
/// `px-2 py-[3px] text-ui leading-4`).
macro_rules! workspace_row {
    ($id:expr, $cx:expr) => {
        l10n::row($cx)
            .id(ElementId::Name(SharedString::from($id)))
            .test_support()
            .role(Role::MenuItem)
            .h(px(WORKSPACE_ROW))
            .px(px(8.))
            .gap(px(8.))
            .items_center()
            .rounded(px(menu::ROW_RADIUS))
            .cursor_pointer()
            .text_size(px(TEXT))
            .line_height(px(16.))
    };
}
use workspace_row;

/// A row of the worktree popover (`MenuItem density="compact"`, `h-7
/// px-2 py-[3px] text-ui leading-4`), highlighted while chosen.
macro_rules! worktree_row {
    ($id:expr, $checked:expr, $hover:expr, $cx:expr) => {{
        let hover = $hover;
        l10n::row($cx)
            .id(ElementId::Name(SharedString::from($id)))
            .test_support()
            .h(px(WORKTREE_ROW))
            .flex_shrink_0()
            .px(px(8.))
            .gap(px(8.))
            .items_center()
            .rounded(px(menu::ROW_RADIUS))
            .cursor_pointer()
            .text_size(px(TEXT))
            .line_height(px(16.))
            .when($checked, |row| row.bg(hover))
            .hover(move |row| row.bg(hover))
    }};
}
use worktree_row;

/// A worktree's age in the official short form (`relativeTime`).
pub(crate) fn age_label(age: Age) -> String {
    match age {
        Age::Now => t!("new_session.worktree.age_now"),
        Age::Minutes(count) => t!("new_session.worktree.age_minutes", count = count),
        Age::Hours(count) => t!("new_session.worktree.age_hours", count = count),
        Age::Days(count) => t!("new_session.worktree.age_days", count = count),
        Age::Weeks(count) => t!("new_session.worktree.age_weeks", count = count),
        Age::Months(count) => t!("new_session.worktree.age_months", count = count),
        Age::Years(count) => t!("new_session.worktree.age_years", count = count),
        Age::Unknown => t!("new_session.worktree.age_unknown"),
    }
    .to_string()
}

/// Why the agent menu lists nothing: a title and its detail
/// (`curatedEmptyState`, `NewChatDialog.tsx:1688-1703`).
fn empty_agents(title: String, detail: String, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .id("new-session-no-agents")
        .test_support()
        .role(Role::Status)
        .aria_label(shared(title.clone()))
        .px(px(8.))
        .py(px(6.))
        .gap(px(2.))
        .whitespace_normal()
        .child(
            div()
                .text_size(px(TEXT))
                .line_height(px(20.))
                .text_color(theme.foreground)
                .child(title),
        )
        .child(
            div()
                .text_size(px(SMALL_TEXT))
                .line_height(px(SMALL_LINE))
                .text_color(theme.muted_foreground)
                .child(detail),
        )
}

/// `menu` opened `offset` below its trigger, from its start edge or, with
/// `end`, its end edge, over a backdrop that closes it.
fn below(
    backdrop: &'static str,
    menu: AnyElement,
    offset: f32,
    end: bool,
    window: &Window,
    cx: &mut Context<NewSessionPage>,
) -> AnyElement {
    let rtl = l10n::is_rtl(cx);
    let right = end != rtl;
    div()
        .absolute()
        .inset_0()
        .child(menu::backdrop(
            backdrop,
            window,
            cx.listener(|this, _, _, cx| this.close_menu(cx)),
        ))
        .child(
            div()
                .absolute()
                .top(px(offset))
                .when(right, |holder| holder.right_0())
                .when(!right, |holder| holder.left_0())
                .size_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(if right {
                                gpui_kit::Anchor::TopRight
                            } else {
                                gpui_kit::Anchor::TopLeft
                            })
                            .child(menu),
                    )
                    .with_priority(2),
                ),
        )
        .into_any_element()
}
