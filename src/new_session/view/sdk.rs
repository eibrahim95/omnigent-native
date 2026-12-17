//! The Agent SDK choice of a bundle agent such as Polly or Debby: the
//! brain harness it runs instead of its own, remembered per agent and sent
//! as `harness_override` (`ComposerConfigSections` `sdk`,
//! `NewChatDialog.tsx:4402-4420, 4578-4618`).

use gpui_kit::component::{ActiveTheme as _, Icon, IconName, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px,
};
use rust_i18n::t;

use super::{NewSessionPage, SMALL_TEXT, harness, menu_heading, menu_row};
use crate::{l10n, menu, shared};

use super::super::model::AgentChoice;
use super::super::setup::{self, AUTO_HARNESS, Blocked, Readiness};
use super::super::store;

impl NewSessionPage {
    fn sdk_routable(&self) -> bool {
        self.info
            .as_ref()
            .is_some_and(|info| setup::sdk_routable(info, self.selected_host()))
    }

    /// The Agent SDK choices: Smart Routing first where it may pick, then
    /// the brain harnesses (`useBrainHarnessLabels`,
    /// `lib/agentLabels.ts:170-175`).
    fn sdk_choices(&self) -> Vec<(String, String)> {
        let mut choices = Vec::new();
        if self.sdk_routable() {
            choices.push((
                AUTO_HARNESS.to_owned(),
                t!("new_session.harness.smart_routing").to_string(),
            ));
        }
        choices.extend(setup::sdk_labels(&self.harness_catalog));
        choices
    }

    pub(super) fn offers_sdk(&self, agent: &AgentChoice) -> bool {
        setup::offers_sdk(agent, &setup::sdk_labels(&self.harness_catalog))
    }

    /// The selected agent when it is a bundle agent with an Agent SDK.
    fn sdk_agent(&self) -> Option<&AgentChoice> {
        if self.selected_harness().is_some() || self.auto() {
            return None;
        }
        self.selected_agent().filter(|agent| self.offers_sdk(agent))
    }

    /// The SDK `agent` runs: its remembered pick, else its own. Smart
    /// Routing holds only while it may pick.
    fn active_sdk(&self, agent: &AgentChoice) -> Option<String> {
        self.sdks
            .get(&agent.id)
            .filter(|sdk| sdk.as_str() != AUTO_HARNESS || self.sdk_routable())
            .cloned()
            .or_else(|| agent.harness.clone())
    }

    /// What the create sends as `harness_override` for the selected agent.
    pub(super) fn sdk_override(&self) -> Option<String> {
        let agent = self.sdk_agent()?;
        self.active_sdk(agent)
            .filter(|sdk| Some(sdk) != agent.harness.as_ref())
    }

    /// What an agent row and the trigger say the agent runs
    /// (`pickerEntrySummaries`, `NewChatDialog.tsx:4633-4637`).
    pub(super) fn sdk_summary(&self, agent: &AgentChoice) -> String {
        let Some(sdk) = self.active_sdk(agent) else {
            return t!("new_session.harness.default").to_string();
        };
        self.sdk_choices()
            .into_iter()
            .find(|(id, _)| *id == sdk)
            .map_or(sdk, |(_, label)| label)
    }

    /// The trigger's second text for a bundle agent: its SDK
    /// (`triggerSecondaryText`, `NewChatDialog.tsx:1454-1456`).
    pub(super) fn trigger_sdk(&self) -> Option<String> {
        let agent = self.sdk_agent()?;
        Some(setup::compact_label(&self.sdk_summary(agent)))
    }

    fn pick_sdk(&mut self, agent: &AgentChoice, sdk: String, cx: &mut Context<Self>) {
        let own = agent.harness.as_deref() == Some(sdk.as_str());
        let id = agent.id.clone();
        self.remember(cx, {
            let (id, sdk) = (id.clone(), sdk.clone());
            move |db, server| store::set_agent_sdk(db, server, &id, (!own).then_some(sdk.as_str()))
        });
        if own {
            self.sdks.remove(&id);
        } else {
            self.sdks.insert(id, sdk);
        }
        self.close_menu(cx);
    }

    /// The badge an SDK choice shows when the host cannot run it yet; a
    /// harness the host leaves out of a report it gives counts as not set
    /// up (`harnessUnavailableReasonOnHost`, `lib/harnessSetup.ts:256-300`).
    fn sdk_badge(&self, sdk: &str) -> Option<String> {
        let host = self.selected_host().filter(|host| host.is_online())?;
        if sdk == AUTO_HARNESS || host.configured_harnesses.is_empty() {
            return None;
        }
        let key = match Readiness::on(sdk, Some(host)) {
            Readiness::Unknown => Some(Blocked::NeedsSetup.badge_key()),
            readiness => readiness.badge_key(),
        }?;
        Some(t!(key).to_string())
    }

    /// The flyout of a bundle agent: its Agent SDK choices.
    pub(super) fn render_sdk_flyout(
        &self,
        agent: &AgentChoice,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (muted_fg, warning) = (cx.theme().muted_foreground, cx.theme().warning);
        let hover = menu::highlight(cx);
        let heading = t!("new_session.sdk.heading");
        let active = self.active_sdk(agent);
        let mut rows = vec![
            div()
                .id("new-session-sdks")
                .test_support()
                .role(Role::Group)
                .aria_label(shared(heading.clone()))
                .child(menu_heading(heading.to_string(), cx))
                .into_any_element(),
        ];
        for (sdk, label) in self.sdk_choices() {
            let checked = active.as_deref() == Some(sdk.as_str());
            let badge = self.sdk_badge(&sdk);
            let hint = (sdk == AUTO_HARNESS).then(|| t!("new_session.sdk.auto_hint").to_string());
            let base = format!("new-session-sdk-{sdk}");
            let accessible = match &badge {
                Some(badge) => format!("{label}, {badge}"),
                None => label.clone(),
            };
            let picked = agent.clone();
            rows.push(
                menu_row!(base.clone(), cx)
                    .role(Role::MenuItemCheckBox)
                    .aria_label(shared(accessible))
                    .aria_toggled(harness::toggled(checked))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pick_sdk(&picked, sdk.clone(), cx)),
                    )
                    .child(harness::check(checked, cx))
                    .child(div().flex_shrink_0().child(label))
                    .children(hint.map(|hint| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(SMALL_TEXT))
                            .text_color(muted_fg.opacity(0.7))
                            .child(hint)
                    }))
                    .children(badge.map(|badge| {
                        div()
                            .id(ElementId::Name(SharedString::from(format!("{base}-badge"))))
                            .test_support()
                            .aria_label(shared(badge.clone()))
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.))
                                    .text_color(warning),
                            )
                            .tooltip(move |window, cx| {
                                Tooltip::new(badge.clone()).build(window, cx)
                            })
                    }))
                    .into_any_element(),
            );
        }
        rows
    }
}
