//! The harness half of New session's agent picker: the Harnesses group,
//! each harness's model and Smart Routing flyout, the top-level Smart
//! Routing row, and keeping the setup valid as the host, harness and server
//! change (`AgentHarnessPicker`, `NewChatDialog.tsx:1244-2134`, `:4441-4624`).

use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Toggled, Window, anchored, deferred, div,
    prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::{
    AGENT_ROW, Loaded, NewSessionEvent, NewSessionPage, SMALL_TEXT, menu_heading, menu_row,
};
use crate::l10n;
use crate::menu;
use crate::server::RequestError;
use crate::server::wire::{CreateSetup, Info, ModelOption};
use crate::sessions::{LoadError, lucide};
use crate::shared;

use super::super::setup::{
    self, Catalog, HarnessChoice, HarnessGroup, HarnessSetting, ModelPick, Readiness, model_label,
};
use super::super::store;

/// Where the top-level Smart Routing choice is remembered, beside the
/// harnesses' own picks.
pub(super) const AUTO_KEY: &str = "auto";

const FLYOUT_WIDTH: f32 = 240.;
const OTHERS_WIDTH: f32 = 220.;

impl NewSessionPage {
    pub(super) fn selected_harness(&self) -> Option<&HarnessChoice> {
        let id = self.agent.as_deref()?;
        self.harnesses.iter().find(|row| row.agent.id == id)
    }

    /// The harness the top-level Smart Routing row starts, when the server
    /// offers that row.
    fn auto_agent(&self) -> Option<&HarnessChoice> {
        setup::auto_routing_agent(self.info.as_ref()?, &self.harnesses, self.selected_host())
    }

    /// Whether the top-level Smart Routing row is the choice.
    pub(super) fn auto(&self) -> bool {
        self.auto_wanted
            && self
                .auto_agent()
                .is_some_and(|auto| self.agent.as_deref() == Some(auto.agent.id.as_str()))
    }

    pub(super) fn set_auto(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.auto_wanted == on {
            return;
        }
        self.auto_wanted = on;
        let pick = if on {
            ModelPick::Routing
        } else {
            ModelPick::Default
        };
        let setting = HarnessSetting {
            pick,
            effort: String::new(),
        };
        self.settings.insert(AUTO_KEY.to_owned(), setting.clone());
        self.remember(cx, move |db, server| {
            store::set_harness_setting(db, server, AUTO_KEY, &setting)
        });
    }

    /// Whether the selected harness offers its Smart Routing checkbox.
    fn routing_offered(&self) -> bool {
        match (self.info.as_ref(), self.selected_harness()) {
            (Some(info), Some(harness)) => {
                setup::routes_harness(info, harness, self.selected_host())
            }
            _ => false,
        }
    }

    /// Where the models of `harness` on the selected host are read, when
    /// it offers models and the host can start it.
    fn catalog_key_for(&self, harness: &HarnessChoice) -> Option<(String, String)> {
        let host = self.selected_host()?;
        (harness.offers_models() && Readiness::on(&harness.harness, Some(host)).selectable())
            .then(|| (host.host_id.clone(), harness.harness.clone()))
    }

    fn catalog_key(&self) -> Option<(String, String)> {
        self.catalog_key_for(self.selected_harness()?)
    }

    /// The catalog read for the selected host and harness, never another's.
    fn current_catalog(&self) -> Option<&Catalog> {
        self.catalogs.get(&self.catalog_key()?)
    }

    /// The efforts the selected harness offers for the pick.
    fn effort_options(&self) -> Vec<String> {
        let Some(harness) = self.selected_harness() else {
            return Vec::new();
        };
        let options = self.current_catalog().map_or(&[][..], Catalog::options);
        setup::effort_options(&harness.harness, options, &self.effective_pick())
    }

    /// The effort as it stands: none while Smart Routing picks, and only
    /// one the harness offers for the pick now.
    pub(super) fn effective_effort(&self) -> String {
        if self.effective_pick() == ModelPick::Routing || self.auto() {
            return String::new();
        }
        if self.effort_options().contains(&self.effort) {
            self.effort.clone()
        } else {
            String::new()
        }
    }

    /// The trigger's second text: the effort picked, if any
    /// (`triggerSecondaryText`, `NewChatDialog.tsx:1454-1456`).
    pub(super) fn trigger_effort(&self) -> Option<String> {
        self.selected_harness()?;
        Some(self.effective_effort())
            .filter(|effort| !effort.is_empty())
            .map(|effort| setup::effort_label(&effort))
    }

    /// The pick as it stands against what the server offers now.
    pub(super) fn effective_pick(&self) -> ModelPick {
        let fallback = Catalog::Failed(None);
        let catalog = self.current_catalog().unwrap_or(&fallback);
        self.pick.revalidated(catalog, self.routing_offered())
    }

    /// The trigger's text: Smart Routing, the model the harness will run,
    /// else the agent (`ComposerHarnessTrigger`, `NewChatDialog.tsx:1430-1456`).
    pub(super) fn trigger_label(&self) -> String {
        if self.auto() {
            return t!("new_session.harness.smart_routing").to_string();
        }
        let Some(agent) = self.selected_agent() else {
            return t!("new_session.no_agents").to_string();
        };
        if self.selected_harness().is_none() {
            return agent.display_name.clone();
        }
        let model = match self.effective_pick() {
            ModelPick::Routing => return t!("new_session.harness.smart_routing").to_string(),
            ModelPick::Model(id) => self
                .current_catalog()
                .and_then(|catalog| catalog.options().iter().find(|option| option.id == id))
                .map_or(id, model_label),
            ModelPick::Default => self
                .current_catalog()
                .and_then(Catalog::default_option)
                .map_or_else(|| agent.display_name.clone(), model_label),
        };
        setup::compact_label(&model)
    }

    /// Whether the trigger draws Smart Routing's wand.
    pub(super) fn trigger_routes(&self) -> bool {
        self.auto()
            || (self.selected_harness().is_some() && self.effective_pick() == ModelPick::Routing)
    }

    pub(super) fn create_setup(&self, prompt: &str) -> CreateSetup {
        setup::create_setup(
            self.selected_harness(),
            (&self.effective_pick(), &self.effective_effort()),
            (self.auto(), self.sdk_override().as_deref()),
            prompt,
        )
    }

    /// Keeps the setup valid after the agent, host, harnesses or server
    /// changed: a harness the online host cannot start gives way to the
    /// first one it can (else the first agent), the harness's remembered
    /// pick is read, and its models are read for the host.
    pub(super) fn revalidate(&mut self, cx: &mut Context<Self>) {
        let host = self
            .selected_host()
            .filter(|host| host.is_online())
            .cloned();
        if let (Some(host), Some(harness)) = (host.as_ref(), self.selected_harness())
            && !Readiness::on(&harness.harness, Some(host)).selectable()
        {
            let group = HarnessGroup::split(&self.harnesses, Some(host), None);
            let ready = group
                .inline
                .iter()
                .chain(&group.others)
                .find(|row| Readiness::on(&row.harness, Some(host)).selectable())
                .map(|row| row.agent.id.clone());
            self.agent = ready.or_else(|| match &self.agents {
                Loaded::Ready(roster) => roster.default_choice(None).map(|agent| agent.id.clone()),
                _ => None,
            });
        }
        let harness = self.selected_harness().map(|row| row.harness.clone());
        if harness != self.pick_for {
            self.pick_for = harness.clone();
            self.pick = ModelPick::Default;
            self.effort = String::new();
            self._pick_load = harness.map(|harness| self.load_pick(harness, cx));
        }
        self.sync_catalog(cx);
        cx.notify();
    }

    fn load_pick(&mut self, harness: String, cx: &mut Context<Self>) -> gpui_kit::Task<()> {
        let (db, server) = (self.db.clone(), self.source.server().clone());
        let read = {
            let harness = harness.clone();
            cx.background_spawn(async move { store::harness_setting(&db, &server, &harness) })
        };
        cx.spawn(async move |this, cx| {
            let stored = read.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.pick_for.as_deref() == Some(harness.as_str())
                    && this.pick == ModelPick::Default
                    && this.effort.is_empty()
                {
                    this.pick = stored.pick;
                    this.effort = stored.effort;
                    this.drop_unlisted_pick();
                    cx.notify();
                }
            })
            .ok();
        })
    }

    /// Takes what the server can do, as the session list read it.
    pub fn set_info(&mut self, info: Option<Info>, cx: &mut Context<Self>) {
        if info.is_none() || self.info == info {
            return;
        }
        self.info = info;
        self.seed_sandbox(cx);
        self.revalidate(cx);
    }

    /// Reads the harnesses' names the first time the picker opens.
    pub(super) fn load_harness_names(&mut self, cx: &mut Context<Self>) {
        if self.harness_names_read || self.harnesses.is_empty() {
            return;
        }
        self.harness_names_read = true;
        let source = self.source.clone();
        let read = cx.background_spawn(async move { source.harnesses() });
        self._names_load = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(labels) => {
                        setup::name_harnesses(&mut this.harnesses, &labels);
                        this.harness_catalog = labels;
                    }
                    Err(LoadError::Ended(ended)) => cx.emit(NewSessionEvent::SignInEnded(ended)),
                    Err(LoadError::Request(_)) => this.harness_names_read = false,
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads the selected harness's models on the selected host, once.
    fn sync_catalog(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.catalog_key() {
            self.load_catalog(key, cx);
        }
    }

    /// Reads the models of every harness the selected host can start, for
    /// the rows' summaries, as the official picker reads each host catalog
    /// (`hostModelCatalogs`, `NewChatDialog.tsx:4625-4630`).
    pub(super) fn load_catalogs(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self
            .harnesses
            .iter()
            .filter_map(|harness| self.catalog_key_for(harness))
            .collect();
        for key in keys {
            self.load_catalog(key, cx);
        }
    }

    fn load_catalog(&mut self, key: (String, String), cx: &mut Context<Self>) {
        if self.catalogs.contains_key(&key) {
            return;
        }
        self.catalogs.insert(key.clone(), Catalog::Loading);
        let source = self.source.clone();
        let read = {
            let (host, harness) = key.clone();
            cx.background_spawn(async move { source.host_model_options(&host, &harness) })
        };
        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let result = read.await;
                this.update(cx, |this, cx| {
                    if !matches!(this.catalogs.get(&key), Some(Catalog::Loading)) {
                        return;
                    }
                    let catalog = match result {
                        Ok(options) => Catalog::Ready(options),
                        Err(LoadError::Ended(ended)) => {
                            cx.emit(NewSessionEvent::SignInEnded(ended));
                            Catalog::Failed(None)
                        }
                        Err(LoadError::Request(RequestError::Api(api))) => {
                            Catalog::Failed(Some(api.message))
                        }
                        Err(LoadError::Request(_)) => Catalog::Failed(None),
                    };
                    this.catalogs.insert(key.clone(), catalog);
                    this._catalog_loads.remove(&key);
                    this.drop_unlisted_pick();
                    cx.notify();
                })
                .ok();
            }
        });
        self._catalog_loads.insert(key, task);
    }

    /// A model the read catalog no longer lists is cleared for good.
    fn drop_unlisted_pick(&mut self) {
        if let (ModelPick::Model(id), Some(Catalog::Ready(_))) =
            (&self.pick, self.current_catalog())
            && !self
                .current_catalog()
                .is_some_and(|catalog| catalog.has(id))
        {
            self.pick = ModelPick::Default;
        }
    }

    /// Picks a model or Smart Routing: Smart Routing clears the effort, and
    /// so does a model that does not offer it (`selectPickerModel`,
    /// `NewChatDialog.tsx:4335-4381`).
    fn set_pick(&mut self, pick: ModelPick, cx: &mut Context<Self>) {
        self.pick = pick;
        if self.pick == ModelPick::Routing || !self.effort_options().contains(&self.effort) {
            self.effort.clear();
        }
        self.remember_setting(cx);
        cx.notify();
    }

    fn pick_effort(&mut self, effort: String, cx: &mut Context<Self>) {
        self.effort = effort;
        self.remember_setting(cx);
        self.close_menu(cx);
    }

    fn remember_setting(&mut self, cx: &mut Context<Self>) {
        let Some(harness) = self.pick_for.clone() else {
            return;
        };
        let setting = HarnessSetting {
            pick: self.pick.clone(),
            effort: self.effort.clone(),
        };
        self.settings.insert(harness.clone(), setting.clone());
        self.remember(cx, move |db, server| {
            store::set_harness_setting(db, server, &harness, &setting)
        });
    }

    fn pick_model(&mut self, pick: ModelPick, cx: &mut Context<Self>) {
        self.set_pick(pick, cx);
        self.close_menu(cx);
    }

    fn toggle_routing(&mut self, cx: &mut Context<Self>) {
        let next = if self.effective_pick() == ModelPick::Routing {
            ModelPick::Default
        } else {
            ModelPick::Routing
        };
        self.set_pick(next, cx);
    }

    fn pick_auto(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.auto_agent().map(|auto| auto.agent.id.clone()) else {
            return;
        };
        self.remember(cx, {
            let id = id.clone();
            move |db, server| store::set_last_agent(db, server, &id)
        });
        self.remembered.agent = Some(id.clone());
        self.agent = Some(id);
        self.set_auto(true, cx);
        self.revalidate(cx);
        self.close_menu(cx);
    }

    pub(super) fn open_edit(&mut self, id: String, cx: &mut Context<Self>) {
        if self.agent.as_deref() != Some(id.as_str()) || self.auto() {
            self.remember(cx, {
                let id = id.clone();
                move |db, server| store::set_last_agent(db, server, &id)
            });
            self.remembered.agent = Some(id.clone());
            self.agent = Some(id);
            self.set_auto(false, cx);
            self.revalidate(cx);
        }
        self.edit_open = !self.edit_open;
        self.harness_others_open = false;
        cx.notify();
    }

    /// The Smart Routing row and the Harnesses group, ahead of the agents.
    pub(super) fn render_harness_section(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut section = Vec::new();
        if self.auto_agent().is_some() {
            section.push(self.render_auto_row(cx));
            section.push(menu::separator(4., 4., cx).into_any_element());
        }
        let group = HarnessGroup::split(
            &self.harnesses,
            self.selected_host(),
            (!self.auto()).then_some(self.agent.as_deref()).flatten(),
        );
        if group.is_empty() {
            return section;
        }
        section.push(
            menu_heading(t!("new_session.harness.heading").to_string(), cx).into_any_element(),
        );
        for row in &group.inline {
            section.push(self.render_harness_row(row, window, cx));
        }
        if !group.others.is_empty() {
            section.push(self.render_other_harnesses(&group.others, window, cx));
        }
        section.push(menu::separator(4., 4., cx).into_any_element());
        section
    }

    fn render_auto_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let selected = self.auto();
        menu_row!("new-session-smart-routing", cx)
            .h(px(AGENT_ROW))
            .px(px(8.))
            .aria_label(shared(t!("new_session.harness.smart_routing")))
            .aria_selected(selected)
            .when(selected, |row| row.bg(hover))
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| this.pick_auto(cx)))
            .child(lucide("wand-sparkles").size(px(16.)).text_color(muted_fg))
            .child(
                div()
                    .flex_1()
                    .child(shared(t!("new_session.harness.smart_routing"))),
            )
            .child(
                div()
                    .text_size(px(SMALL_TEXT + 1.))
                    .text_color(muted_fg)
                    .child(shared(t!("new_session.harness.smart_routing_hint"))),
            )
            .into_any_element()
    }

    /// What a harness row says it will run: its model, compacted, and its
    /// effort; the selected row as picked, any other as remembered
    /// (`renderEntry` and `pickerEntrySummaries`,
    /// `NewChatDialog.tsx:1541-1551, 4631-4670`).
    fn summary(&self, row: &HarnessChoice) -> String {
        let selected = !self.auto() && self.agent.as_deref() == Some(row.agent.id.as_str());
        let (pick, effort, catalog) = if selected {
            (
                self.effective_pick(),
                self.effective_effort(),
                self.current_catalog(),
            )
        } else {
            let setting = self.settings.get(&row.harness).cloned().unwrap_or_default();
            let catalog = self
                .catalog_key_for(row)
                .and_then(|key| self.catalogs.get(&key));
            let ladder = setup::effort_options(
                &row.harness,
                catalog.map_or(&[][..], Catalog::options),
                &setting.pick,
            );
            let codex = matches!(row.harness.as_str(), "codex-native" | "devin-native");
            let effort = if codex || ladder.contains(&setting.effort) {
                setting.effort
            } else {
                String::new()
            };
            (setting.pick, effort, catalog)
        };
        let model = match pick {
            ModelPick::Routing => return t!("new_session.harness.smart_routing").to_string(),
            ModelPick::Model(id) => catalog
                .and_then(|catalog| catalog.options().iter().find(|option| option.id == id))
                .map_or(id, model_label),
            ModelPick::Default => catalog.and_then(Catalog::default_option).map_or_else(
                || t!("new_session.harness.default").to_string(),
                model_label,
            ),
        };
        let mut summary = setup::compact_label(&model);
        if !effort.is_empty() {
            summary = format!("{summary} {}", setup::effort_label(&effort));
        }
        summary
    }

    fn render_harness_row(
        &self,
        row: &HarnessChoice,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted_fg, warning) = (theme.muted_foreground, theme.warning);
        let hover = menu::highlight(cx);
        let readiness = Readiness::on(&row.harness, self.selected_host());
        let selectable = readiness.selectable();
        let selected = !self.auto() && self.agent.as_deref() == Some(row.agent.id.as_str());
        let editable = selectable && (row.offers_models() || row.is_routing_arm());
        let badge = readiness.badge_key().map(|key| t!(key).to_string());
        let id = row.agent.id.clone();
        let label = match &badge {
            Some(badge) => format!("{}, {badge}", row.agent.display_name),
            None => row.agent.display_name.clone(),
        };
        let base = format!("new-session-harness-{}", row.agent.id);
        let edit = editable.then(|| {
            let id = id.clone();
            div()
                .id(ElementId::Name(SharedString::from(format!("{base}-edit"))))
                .test_support()
                .role(Role::Button)
                .aria_label(shared(t!("new_session.harness.edit")))
                .aria_expanded(selected && self.edit_open)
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
        let flyout = if selected && self.edit_open {
            let rows = self.render_flyout(cx);
            Some(beside(
                "new-session-harness-flyout",
                shared(row.agent.display_name.clone()),
                rows,
                FLYOUT_WIDTH,
                cx,
            ))
        } else {
            None
        };
        let _ = window;
        div()
            .relative()
            .child(
                menu_row!(base.clone(), cx)
                    .h(px(AGENT_ROW))
                    .px(px(8.))
                    .aria_label(shared(label))
                    .aria_selected(selected)
                    .when(selected, |row| row.bg(hover))
                    .when(!selectable, |row| row.opacity(0.5))
                    .when(selectable, |element| {
                        element
                            .cursor_pointer()
                            .hover(move |row| row.bg(hover))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.pick_agent(id.clone(), cx)),
                            )
                    })
                    .child(Icon::new(IconName::Bot).size(px(16.)).text_color(muted_fg))
                    .child(div().flex_shrink_0().child(row.agent.display_name.clone()))
                    .children(badge.map(|badge| {
                        div()
                            .id(ElementId::Name(SharedString::from(format!("{base}-badge"))))
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.))
                                    .text_color(warning),
                            )
                            .tooltip(move |window, cx| {
                                Tooltip::new(badge.clone()).build(window, cx)
                            })
                    }))
                    .child(div().flex_1())
                    .when(selectable, |element| {
                        element.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "{base}-summary"
                                ))))
                                .test_support()
                                .aria_label(shared(self.summary(row)))
                                .min_w_0()
                                .truncate()
                                .text_size(px(SMALL_TEXT + 1.))
                                .text_color(muted_fg)
                                .child(self.summary(row)),
                        )
                    })
                    .children(edit)
                    .a11y_disabled(!selectable),
            )
            .children(flyout)
            .into_any_element()
    }

    /// The selected harness's settings: Smart Routing where offered, then
    /// its models (`selectedConfigContent`, `NewChatDialog.tsx:4556-4624`).
    fn render_flyout(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let pick = self.effective_pick();
        let mut rows = Vec::new();
        if self.routing_offered() {
            let on = pick == ModelPick::Routing;
            rows.push(
                menu_row!("new-session-harness-routing", cx)
                    .role(Role::MenuItemCheckBox)
                    .aria_label(shared(t!("new_session.harness.smart_routing")))
                    .aria_toggled(toggled(on))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_routing(cx)))
                    .child(check(on, cx))
                    .child(shared(t!("new_session.harness.smart_routing")))
                    .into_any_element(),
            );
            rows.push(menu::separator(4., 4., cx).into_any_element());
        }
        let offers_models = self
            .selected_harness()
            .is_some_and(HarnessChoice::offers_models);
        if !offers_models {
            return rows;
        }
        rows.push(
            menu_heading(t!("new_session.harness.models").to_string(), cx).into_any_element(),
        );
        let status = |text: String| {
            div()
                .id("new-session-models-status")
                .test_support()
                .role(Role::Status)
                .aria_label(shared(text.clone()))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(SMALL_TEXT + 1.))
                .text_color(muted_fg)
                .child(text)
                .into_any_element()
        };
        match self.current_catalog() {
            None | Some(Catalog::Loading) => {
                rows.push(status(t!("new_session.harness.loading_models").to_string()))
            }
            Some(Catalog::Failed(reason)) => {
                rows.push(status(reason.clone().unwrap_or_else(|| {
                    t!("new_session.harness.models_unavailable").to_string()
                })))
            }
            Some(Catalog::Ready(options)) if options.is_empty() => rows.push(status(
                t!("new_session.harness.models_unavailable").to_string(),
            )),
            Some(Catalog::Ready(options)) => {
                let has_default = options.iter().any(|option| option.is_default);
                if !has_default {
                    rows.push(model_row(
                        "new-session-model-default".to_owned(),
                        t!("new_session.harness.default").to_string(),
                        pick == ModelPick::Default,
                        ModelPick::Default,
                        cx,
                    ));
                }
                for option in options {
                    let checked = match &pick {
                        ModelPick::Model(id) => *id == option.id,
                        ModelPick::Default => option.is_default,
                        ModelPick::Routing => false,
                    };
                    rows.push(model_row(
                        format!("new-session-model-{}", option.id),
                        model_label(option),
                        checked,
                        pick_for(option),
                        cx,
                    ));
                }
            }
        }
        rows.extend(self.render_efforts(cx));
        rows
    }

    /// The Effort section, "Thinking level" for Pi: Default, then the
    /// efforts offered for the pick, none of them choosable while Smart
    /// Routing picks (`effortSection`, `NewChatDialog.tsx:4513-4537`).
    fn render_efforts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let options = self.effort_options();
        let Some(harness) = self.selected_harness().map(|row| row.harness.clone()) else {
            return Vec::new();
        };
        if options.is_empty() {
            return Vec::new();
        }
        let routing = self.effective_pick() == ModelPick::Routing;
        let effort = self.effective_effort();
        let heading = if setup::thinking_level(&harness) {
            t!("new_session.harness.thinking_level")
        } else {
            t!("new_session.harness.effort_heading")
        };
        let mut rows = vec![
            menu::separator(4., 4., cx).into_any_element(),
            div()
                .id("new-session-efforts")
                .test_support()
                .role(Role::Group)
                .aria_label(shared(heading.clone()))
                .child(menu_heading(heading.to_string(), cx))
                .into_any_element(),
        ];
        rows.push(effort_row(
            "new-session-effort-default".to_owned(),
            t!("new_session.harness.default").to_string(),
            !routing && effort.is_empty(),
            (!routing).then(String::new),
            cx,
        ));
        for option in options {
            rows.push(effort_row(
                format!("new-session-effort-{option}"),
                setup::effort_label(&option),
                !routing && effort == option,
                (!routing).then(|| option.clone()),
                cx,
            ));
        }
        rows
    }

    fn render_other_harnesses(
        &self,
        others: &[HarnessChoice],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let open = self.harness_others_open;
        let selected = others
            .iter()
            .find(|row| !self.auto() && self.agent.as_deref() == Some(row.agent.id.as_str()));
        let label = match selected {
            Some(row) => t!(
                "new_session.harness.other_named",
                name = row.agent.display_name.clone()
            )
            .to_string(),
            None => t!("new_session.other_agents").to_string(),
        };
        let submenu = if open {
            let rows = others
                .iter()
                .map(|row| self.render_harness_row(row, window, cx))
                .collect();
            Some(beside(
                "new-session-other-harnesses",
                shared(label.clone()),
                rows,
                OTHERS_WIDTH,
                cx,
            ))
        } else {
            None
        };
        div()
            .relative()
            .child(
                menu_row!("new-session-harness-other", cx)
                    .h(px(AGENT_ROW))
                    .px(px(8.))
                    .aria_label(shared(label.clone()))
                    .aria_expanded(open)
                    .justify_between()
                    .when(open, |row| row.bg(hover))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.harness_others_open = !this.harness_others_open;
                        this.edit_open = false;
                        this.others_open = false;
                        cx.notify();
                    }))
                    .child(label)
                    .child(
                        Icon::new(l10n::forward_icon(cx))
                            .size(px(16.))
                            .text_color(muted_fg),
                    ),
            )
            .children(submenu)
            .into_any_element()
    }
}

pub(super) fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

fn pick_for(option: &ModelOption) -> ModelPick {
    if option.is_default {
        ModelPick::Default
    } else {
        ModelPick::Model(option.id.clone())
    }
}

pub(super) fn check(on: bool, cx: &App) -> Div {
    let fg = cx.theme().foreground;
    div()
        .size(px(16.))
        .flex_shrink_0()
        .children(on.then(|| Icon::new(IconName::Check).size(px(16.)).text_color(fg)))
}

fn model_row(
    id: String,
    label: String,
    checked: bool,
    pick: ModelPick,
    cx: &mut Context<NewSessionPage>,
) -> AnyElement {
    let hover = menu::highlight(cx);
    menu_row!(id, cx)
        .role(Role::MenuItemCheckBox)
        .aria_label(shared(label.clone()))
        .aria_toggled(toggled(checked))
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| this.pick_model(pick.clone(), cx)))
        .child(check(checked, cx))
        .child(div().min_w_0().truncate().child(label))
        .into_any_element()
}

/// An effort's row; `effort` is what choosing it picks, none while it
/// cannot be chosen.
fn effort_row(
    id: String,
    label: String,
    checked: bool,
    effort: Option<String>,
    cx: &mut Context<NewSessionPage>,
) -> AnyElement {
    let hover = menu::highlight(cx);
    let enabled = effort.is_some();
    menu_row!(id, cx)
        .role(Role::MenuItemCheckBox)
        .aria_label(shared(label.clone()))
        .aria_toggled(toggled(checked))
        .when(!enabled, |row| row.opacity(0.5))
        .when_some(effort, |row, effort| {
            row.cursor_pointer()
                .hover(move |row| row.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_effort(effort.clone(), cx)))
        })
        .child(check(checked, cx))
        .child(div().min_w_0().truncate().child(label))
        .a11y_disabled(!enabled)
        .into_any_element()
}

/// A submenu opened beside its menu on the start side, its top level with
/// its row and kept inside the window, as the official submenus open from a
/// menu at the composer's end.
pub(super) fn beside(
    id: &'static str,
    label: SharedString,
    rows: Vec<AnyElement>,
    width: f32,
    cx: &App,
) -> impl IntoElement {
    let rtl = l10n::is_rtl(cx);
    let surface = menu::surface(id.into(), width, cx)
        .aria_label(label)
        .children(rows);
    div()
        .absolute()
        .top(px(-menu::PADDING - 1.))
        .when(rtl, |holder| holder.right(px(-menu::PADDING)))
        .when(!rtl, |holder| holder.left(px(-menu::PADDING)))
        .size_0()
        .child(
            deferred(
                anchored()
                    .anchor(if rtl {
                        gpui_kit::Anchor::TopLeft
                    } else {
                        gpui_kit::Anchor::TopRight
                    })
                    .snap_to_window_with_margin(px(8.))
                    .child(div().px(px(menu::PADDING)).child(surface)),
            )
            .with_priority(3),
        )
}
