//! New session's harness, model and Smart Routing choices over a controlled
//! v0.24.0 server, what the create asks for, and what is remembered.

mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::new_session::setup::{HarnessSetting, ModelPick};
use omnigent_native::new_session::store;
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";
const AGENTS: &str = "/v1/agents";
const HOSTS: &str = "/v1/hosts";
const INFO: &str = "/v1/info";
const HARNESSES: &str = "/v1/harnesses";
const CREATE: &str = "/v1/sessions";
const CREATED: &str = "1416087220204eeaa035c217528b8919";
const PROMPT: &str = "Summarize the notes folder";

const HOST: &str = "ad3cc3b10fb0407b9e267291f1753715";
const POLLY: &str = "057995d1517418e6839f51d340785dd6";
const CLAUDE: &str = "58a1bc5bf0bba6d31ceeb7661f8d751c";
const CODEX: &str = "16a06503889b0c3034496821afd41b9e";
const CURSOR: &str = "a5fac3a24c1961af2dbb1cafe0a81425";

const TRIGGER: &str = "new-session-agent";
const START: &str = "composer-start";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    _shell: Entity<AppShell>,
    db: Db,
    url: ServerUrl,
}

fn models(harness: &str) -> String {
    format!("/v1/hosts/{HOST}/harnesses/{harness}/model-options")
}

fn row(agent: &str) -> String {
    format!("new-session-harness-{agent}")
}

/// The captured stack, Claude Code's and Codex's models, and `extra`,
/// which replaces any route it names.
fn stack(extra: &[(String, &'static str)]) -> Vec<(String, &'static str)> {
    let mut routes: Vec<(String, &'static str)> = vec![
        (AGENTS.into(), "agents_list.http"),
        (HOSTS.into(), "hosts_list.http"),
        (HARNESSES.into(), "harnesses_list.http"),
        (INFO.into(), "v1_info_single_user.http"),
        (
            format!("/v1/hosts/{HOST}/filesystem?limit=1000"),
            "host_filesystem_home.http",
        ),
        (
            models("claude-native"),
            "synthetic_model_options_claude.http",
        ),
        (models("codex-native"), "synthetic_model_options_codex.http"),
        (CREATE.into(), "create_personal_host_201.http"),
        (
            support::slim_path(CREATED),
            "synthetic_slim_session_snapshot_empty.http",
        ),
        (
            support::newest_page_path(CREATED),
            "synthetic_items_session_snapshot_empty.http",
        ),
        (
            format!("/v1/sessions/{CREATED}/events"),
            "first_message_202.http",
        ),
    ];
    for (path, fixture) in extra {
        routes.retain(|(known, _)| known != path);
        routes.push((path.clone(), fixture));
    }
    routes
}

fn enter(
    extra: &[(String, &'static str)],
    seed: impl FnOnce(&Db, &ServerUrl),
    cx: &mut TestAppContext,
) -> Harness {
    let mut routes: Vec<(String, String)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http".into()),
        (MINE.into(), "sessions_mine_transcripts.http".into()),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http".into(),
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http".into(),
        ),
    ];
    routes.extend(
        stack(extra)
            .into_iter()
            .map(|(path, fixture)| (path, fixture.to_owned())),
    );
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(p, f)| (p.as_str(), f.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    server.streams().serve(
        &format!("/v1/sessions/{CREATED}/stream"),
        "sse_text_turn.http",
    );
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    seed(&db, &url);
    let (kept_db, kept_url) = (db.clone(), url.clone());
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1440.), px(900.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(
                    db,
                    Settings::default(),
                    None,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                shell.enter(EnteredServer::new(url, "local"), window, cx);
                shell
            })
        })
    });
    let (window, shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        _shell: shell,
        db: kept_db,
        url: kept_url,
    };
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).is_some_and(|label| label != "No agents")
    });
    harness
}

/// Lets the server threads run in real time until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::sessions::LIVE_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("did not settle");
}

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_text(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.input(&text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn label(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .filter(|found| found.visible())
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).disabled() == Some(true)
    })
    .unwrap()
}

fn checked(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).checked() == Some(true)
    })
    .unwrap()
}

/// Opens the picker and picks the harness row of `agent`.
fn pick_harness(harness: &Harness, agent: &str, cx: &mut TestAppContext) {
    click(harness, TRIGGER, cx);
    click(harness, &row(agent), cx);
}

/// Opens the selected harness's flyout once its models are read.
fn open_flyout(harness: &Harness, agent: &str, cx: &mut TestAppContext) {
    click(harness, TRIGGER, cx);
    click(harness, &format!("{}-edit", row(agent)), cx);
    settle(harness, cx, |harness, cx| {
        !label(harness, "new-session-models-status", cx)
            .is_some_and(|status| status == "Loading models…")
    });
}

fn creates(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(CREATE)
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| serde_json::from_str(&request.body).expect("JSON body"))
        .collect()
}

/// Writes the prompt, starts, and returns the one create's body. The
/// first click closes any open menu.
fn start(harness: &Harness, cx: &mut TestAppContext) -> serde_json::Value {
    click(harness, "composer-input", cx);
    click(harness, "composer-input", cx);
    type_text(harness, PROMPT, cx);
    click(harness, START, cx);
    settle(harness, cx, |harness, _| !creates(harness).is_empty());
    let creates = creates(harness);
    assert_eq!(creates.len(), 1, "{creates:?}");
    creates[0].clone()
}

#[gpui_kit::test]
fn ready_harnesses_lead_and_the_rest_fold_under_other_with_their_reason(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    click(&harness, TRIGGER, cx);
    assert!(shown(&harness, &row(CLAUDE), cx));
    assert!(shown(&harness, &row(CODEX), cx));
    assert!(
        !shown(&harness, &row(CURSOR), cx),
        "needs auth: under Other"
    );
    assert!(shown(&harness, &format!("new-session-agent-{POLLY}"), cx));
    click(&harness, "new-session-harness-other", cx);
    assert_eq!(
        label(&harness, &row(CURSOR), cx).as_deref(),
        Some("Cursor, needs auth")
    );
    assert!(disabled(&harness, &row(CURSOR), cx));
    settle(&harness, cx, |harness, cx| {
        label(
            harness,
            "new-session-harness-faa173dc95dad9c41a2c36b8fcbb9ce2",
            cx,
        )
        .as_deref()
            == Some("Jcode, needs setup")
    });
    assert_eq!(
        harness.server.requests_to(HARNESSES).len(),
        1,
        "read once, on open"
    );
}

#[gpui_kit::test]
fn a_harness_runs_its_default_model_until_one_is_picked_and_the_create_says_which(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[], |_, _| {}, cx);
    pick_harness(&harness, CLAUDE, cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Opus 4.8")
    });
    open_flyout(&harness, CLAUDE, cx);
    assert!(checked(&harness, "new-session-model-opus", cx));
    assert!(!shown(&harness, "new-session-model-default", cx));
    assert!(!shown(&harness, "new-session-harness-routing", cx));
    click(&harness, "new-session-model-sonnet", cx);
    assert_eq!(label(&harness, TRIGGER, cx).as_deref(), Some("Sonnet 4.6"));

    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
    assert_eq!(sent["model_override"], "sonnet");
    assert_eq!(sent["labels"]["omnigent.wrapper"], "claude-code-native-ui");
    assert_eq!(sent["labels"]["omnigent.ui"], "terminal");
    assert!(sent["labels"]["omnigent.client_create_token"].is_string());
    assert!(sent.get("cost_control_mode_override").is_none());
    assert!(sent.get("harness_override").is_none());
}

#[gpui_kit::test]
fn default_sends_no_model_and_an_agent_sends_no_harness_settings(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    pick_harness(&harness, CODEX, cx);
    open_flyout(&harness, CODEX, cx);
    assert!(checked(&harness, "new-session-model-default", cx));
    assert_eq!(label(&harness, TRIGGER, cx).as_deref(), Some("Codex"));
    click(&harness, "new-session-model-default", cx);
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CODEX);
    assert!(sent.get("model_override").is_none());
    assert_eq!(sent["labels"]["omnigent.wrapper"], "codex-native-ui");
}

#[gpui_kit::test]
fn the_polly_create_is_unchanged(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], POLLY);
    for field in [
        "model_override",
        "harness_override",
        "cost_control_mode_override",
        "smart_routing_message",
    ] {
        assert!(sent.get(field).is_none(), "{field}: {sent}");
    }
    assert_eq!(
        sent["labels"].as_object().map(|labels| labels.len()),
        Some(1)
    );
}

#[gpui_kit::test]
fn a_failed_or_empty_model_read_says_why_and_offers_no_model(cx: &mut TestAppContext) {
    let harness = enter(
        &[(
            models("claude-native"),
            "model_options_probe_failed_502.http",
        )],
        |_, _| {},
        cx,
    );
    pick_harness(&harness, CLAUDE, cx);
    open_flyout(&harness, CLAUDE, cx);
    assert_eq!(
        label(&harness, "new-session-models-status", cx).as_deref(),
        Some("the claude model probe failed — see the host log")
    );
    assert!(!shown(&harness, "new-session-model-opus", cx));
    assert_eq!(label(&harness, TRIGGER, cx).as_deref(), Some("Claude Code"));
    let sent = start(&harness, cx);
    assert!(sent.get("model_override").is_none());
    drop(harness);

    let harness = enter(
        &[(models("codex-native"), "model_options_empty.http")],
        |_, _| {},
        cx,
    );
    pick_harness(&harness, CODEX, cx);
    open_flyout(&harness, CODEX, cx);
    assert_eq!(
        label(&harness, "new-session-models-status", cx).as_deref(),
        Some("Models unavailable")
    );
}

#[gpui_kit::test]
fn a_late_answer_for_the_previous_harness_is_dropped(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    let gate = harness.server.hold(&models("claude-native"));
    pick_harness(&harness, CLAUDE, cx);
    settle(&harness, cx, |_, _| gate.waiting());
    pick_harness(&harness, CODEX, cx);
    gate.release();
    open_flyout(&harness, CODEX, cx);
    assert!(shown(&harness, "new-session-model-gpt-5.5", cx));
    assert!(!shown(&harness, "new-session-model-opus", cx));
    assert!(!shown(&harness, "new-session-model-sonnet", cx));
    assert_eq!(label(&harness, TRIGGER, cx).as_deref(), Some("Codex"));
}

#[gpui_kit::test]
fn smart_routing_shows_only_with_the_capability_and_replaces_the_model(cx: &mut TestAppContext) {
    let harness = enter(
        &[(INFO.into(), "synthetic_v1_info_smart_routing_oss.http")],
        |_, _| {},
        cx,
    );
    click(&harness, TRIGGER, cx);
    assert!(
        !shown(&harness, "new-session-smart-routing", cx),
        "the top-level row needs the deployment's router"
    );
    click(&harness, TRIGGER, cx);
    pick_harness(&harness, CLAUDE, cx);
    open_flyout(&harness, CLAUDE, cx);
    click(&harness, "new-session-model-sonnet", cx);
    open_flyout(&harness, CLAUDE, cx);
    click(&harness, "new-session-harness-routing", cx);
    assert!(checked(&harness, "new-session-harness-routing", cx));
    assert!(!checked(&harness, "new-session-model-sonnet", cx));
    assert_eq!(
        label(&harness, TRIGGER, cx).as_deref(),
        Some("Smart Routing")
    );

    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
    assert_eq!(sent["cost_control_mode_override"], "on");
    assert_eq!(sent["smart_routing_message"], PROMPT);
    assert!(sent.get("model_override").is_none());
    assert!(sent.get("harness_override").is_none());
}

#[gpui_kit::test]
fn picking_a_model_turns_smart_routing_off(cx: &mut TestAppContext) {
    let harness = enter(
        &[(INFO.into(), "synthetic_v1_info_smart_routing_oss.http")],
        |db, server| {
            store::set_last_agent(db, server, CLAUDE).expect("stored");
            store::set_harness_setting(
                db,
                server,
                "claude-native",
                &HarnessSetting {
                    pick: ModelPick::Routing,
                    effort: String::new(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Smart Routing")
    });
    open_flyout(&harness, CLAUDE, cx);
    click(&harness, "new-session-model-sonnet", cx);
    let sent = start(&harness, cx);
    assert_eq!(sent["model_override"], "sonnet");
    assert!(sent.get("cost_control_mode_override").is_none());
    assert!(sent.get("smart_routing_message").is_none());
}

#[gpui_kit::test]
fn without_the_capability_a_remembered_routing_is_not_sent(cx: &mut TestAppContext) {
    let harness = enter(
        &[],
        |db, server| {
            store::set_last_agent(db, server, CLAUDE).expect("stored");
            store::set_harness_setting(
                db,
                server,
                "claude-native",
                &HarnessSetting {
                    pick: ModelPick::Routing,
                    effort: String::new(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Opus 4.8")
    });
    open_flyout(&harness, CLAUDE, cx);
    assert!(!shown(&harness, "new-session-harness-routing", cx));
    let sent = start(&harness, cx);
    assert!(sent.get("cost_control_mode_override").is_none());
    assert!(sent.get("smart_routing_message").is_none());
}

#[gpui_kit::test]
fn top_level_smart_routing_sends_auto_with_the_prompt(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (INFO.into(), "synthetic_v1_info_smart_routing_external.http"),
            (HOSTS.into(), "synthetic_hosts_gateway.http"),
        ],
        |_, _| {},
        cx,
    );
    click(&harness, TRIGGER, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session-smart-routing", cx)
    });
    click(&harness, "new-session-smart-routing", cx);
    assert_eq!(
        label(&harness, TRIGGER, cx).as_deref(),
        Some("Smart Routing")
    );
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
    assert_eq!(sent["harness_override"], "auto");
    assert_eq!(sent["cost_control_mode_override"], "on");
    assert_eq!(sent["smart_routing_message"], PROMPT);
    assert!(sent.get("model_override").is_none());
    assert_eq!(
        sent["labels"].as_object().map(|labels| labels.len()),
        Some(1)
    );
}

#[gpui_kit::test]
fn the_last_setup_comes_back_on_its_server_and_what_is_gone_is_dropped(cx: &mut TestAppContext) {
    let harness = enter(
        &[],
        |db, server| {
            store::set_last_agent(db, server, CLAUDE).expect("stored");
            store::set_harness_setting(
                db,
                server,
                "claude-native",
                &HarnessSetting {
                    pick: ModelPick::Model("sonnet".into()),
                    effort: String::new(),
                },
            )
            .expect("stored");
            let other = ServerUrl::parse("http://127.0.0.1:1").expect("server URL");
            store::set_harness_setting(
                db,
                &other,
                "codex-native",
                &HarnessSetting {
                    pick: ModelPick::Model("gpt-5.5".into()),
                    effort: String::new(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Sonnet 4.6")
    });
    pick_harness(&harness, CODEX, cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Codex")
    });
    drop(harness);

    let harness = enter(
        &[],
        |db, server| {
            store::set_last_agent(db, server, CLAUDE).expect("stored");
            store::set_harness_setting(
                db,
                server,
                "claude-native",
                &HarnessSetting {
                    pick: ModelPick::Model("haiku".into()),
                    effort: String::new(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Opus 4.8")
    });
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
    assert!(sent.get("model_override").is_none(), "{sent}");
}

#[gpui_kit::test]
fn a_remembered_harness_the_host_cannot_start_gives_way(cx: &mut TestAppContext) {
    let harness = enter(
        &[],
        |db, server| {
            store::set_last_agent(db, server, CURSOR).expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, TRIGGER, cx).as_deref() == Some("Opus 4.8")
    });
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
}

const CODEX_EFFORTS: &str = "synthetic_model_options_codex_efforts.http";

#[gpui_kit::test]
fn claude_offers_its_effort_ladder_and_the_create_sends_the_pick(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    pick_harness(&harness, CLAUDE, cx);
    open_flyout(&harness, CLAUDE, cx);
    assert_eq!(
        label(&harness, "new-session-efforts", cx).as_deref(),
        Some("Effort")
    );
    assert!(checked(&harness, "new-session-effort-default", cx));
    for rung in ["low", "medium", "high", "xhigh", "max"] {
        assert!(shown(&harness, &format!("new-session-effort-{rung}"), cx));
    }
    assert_eq!(
        label(&harness, "new-session-effort-xhigh", cx).as_deref(),
        Some("xHigh")
    );
    click(&harness, "new-session-effort-high", cx);
    assert_eq!(
        label(&harness, "new-session-agent-effort", cx).as_deref(),
        Some("High")
    );
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], CLAUDE);
    assert_eq!(sent["reasoning_effort"], "high");
}

#[gpui_kit::test]
fn a_remembered_effort_comes_back_and_default_sends_none(cx: &mut TestAppContext) {
    let harness = enter(
        &[],
        |db, server| {
            store::set_last_agent(db, server, CLAUDE).expect("stored");
            store::set_harness_setting(
                db,
                server,
                "claude-native",
                &HarnessSetting {
                    pick: ModelPick::Default,
                    effort: "max".into(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, "new-session-agent-effort", cx).as_deref() == Some("Max")
    });
    open_flyout(&harness, CLAUDE, cx);
    assert!(checked(&harness, "new-session-effort-max", cx));
    click(&harness, "new-session-effort-default", cx);
    assert!(!shown(&harness, "new-session-agent-effort", cx));
    let sent = start(&harness, cx);
    assert!(sent.get("reasoning_effort").is_none(), "{sent}");
}

#[gpui_kit::test]
fn smart_routing_disables_effort_and_sends_none(cx: &mut TestAppContext) {
    let harness = enter(
        &[(INFO.into(), "synthetic_v1_info_smart_routing_oss.http")],
        |_, _| {},
        cx,
    );
    pick_harness(&harness, CLAUDE, cx);
    open_flyout(&harness, CLAUDE, cx);
    click(&harness, "new-session-effort-low", cx);
    open_flyout(&harness, CLAUDE, cx);
    click(&harness, "new-session-harness-routing", cx);
    for rung in ["default", "low", "high"] {
        let id = format!("new-session-effort-{rung}");
        assert!(disabled(&harness, &id, cx), "{id}");
        assert!(!checked(&harness, &id, cx), "{id}");
    }
    assert!(!shown(&harness, "new-session-agent-effort", cx));
    let sent = start(&harness, cx);
    assert_eq!(sent["cost_control_mode_override"], "on");
    assert!(sent.get("reasoning_effort").is_none(), "{sent}");
}

#[gpui_kit::test]
fn codex_offers_its_models_efforts_and_a_model_without_the_effort_clears_it(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[(models("codex-native"), CODEX_EFFORTS)], |_, _| {}, cx);
    pick_harness(&harness, CODEX, cx);
    open_flyout(&harness, CODEX, cx);
    assert!(shown(&harness, "new-session-effort-xhigh", cx));
    assert!(!shown(&harness, "new-session-effort-max", cx));
    click(&harness, "new-session-effort-high", cx);
    open_flyout(&harness, CODEX, cx);
    click(&harness, "new-session-model-gpt-5.5-mini", cx);
    open_flyout(&harness, CODEX, cx);
    assert!(!shown(&harness, "new-session-effort-high", cx));
    assert!(checked(&harness, "new-session-effort-default", cx));
    click(&harness, "new-session-effort-medium", cx);
    let sent = start(&harness, cx);
    assert_eq!(sent["model_override"], "gpt-5.5-mini");
    assert_eq!(sent["reasoning_effort"], "medium");
}

#[gpui_kit::test]
fn a_harness_row_not_chosen_says_what_it_would_run(cx: &mut TestAppContext) {
    let harness = enter(
        &[(models("codex-native"), CODEX_EFFORTS)],
        |db, server| {
            store::set_harness_setting(
                db,
                server,
                "codex-native",
                &HarnessSetting {
                    pick: ModelPick::Model("gpt-5.5-mini".into()),
                    effort: "low".into(),
                },
            )
            .expect("stored");
        },
        cx,
    );
    click(&harness, TRIGGER, cx);
    let summary = format!("{}-summary", row(CODEX));
    settle(&harness, cx, |harness, cx| {
        label(harness, &summary, cx).as_deref() == Some("GPT-5.5 mini Low")
    });
    assert_eq!(
        label(&harness, &format!("{}-summary", row(CLAUDE)), cx).as_deref(),
        Some("Opus 4.8"),
        "a harness with nothing remembered runs its default"
    );
}

fn polly_row() -> String {
    format!("new-session-agent-{POLLY}")
}

/// Opens Polly's Agent SDK flyout.
fn open_sdk(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, TRIGGER, cx);
    click(harness, &format!("{}-edit", polly_row()), cx);
}

#[gpui_kit::test]
fn polly_offers_its_agent_sdk_and_the_create_sends_the_pick(cx: &mut TestAppContext) {
    let harness = enter(&[], |_, _| {}, cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, "new-session-agent-effort", cx).as_deref() == Some("Claude SDK")
    });
    open_sdk(&harness, cx);
    assert_eq!(
        label(&harness, &format!("{}-summary", polly_row()), cx).as_deref(),
        Some("Claude SDK")
    );
    assert_eq!(
        label(&harness, "new-session-sdks", cx).as_deref(),
        Some("Agent SDK")
    );
    assert!(checked(&harness, "new-session-sdk-claude-sdk", cx));
    assert!(!checked(&harness, "new-session-sdk-codex", cx));
    assert!(!shown(&harness, "new-session-sdk-auto", cx));
    assert_eq!(
        label(&harness, "new-session-sdk-claude-sdk-badge", cx).as_deref(),
        Some("needs auth")
    );
    assert_eq!(
        label(&harness, "new-session-sdk-cursor-badge", cx).as_deref(),
        Some("needs setup")
    );
    assert!(!shown(&harness, "new-session-sdk-codex-badge", cx));
    click(&harness, "new-session-sdk-codex", cx);
    assert_eq!(
        label(&harness, "new-session-agent-effort", cx).as_deref(),
        Some("Codex")
    );
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], POLLY);
    assert_eq!(sent["harness_override"], "codex");
    assert!(sent.get("cost_control_mode_override").is_none(), "{sent}");
    assert!(sent.get("smart_routing_message").is_none(), "{sent}");
}

#[gpui_kit::test]
fn a_remembered_agent_sdk_comes_back_and_its_own_sends_none(cx: &mut TestAppContext) {
    let harness = enter(
        &[],
        |db, server| store::set_agent_sdk(db, server, POLLY, Some("pi")).expect("stored"),
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, "new-session-agent-effort", cx).as_deref() == Some("Pi")
    });
    open_sdk(&harness, cx);
    assert!(checked(&harness, "new-session-sdk-pi", cx));
    click(&harness, "new-session-sdk-claude-sdk", cx);
    assert_eq!(
        label(&harness, "new-session-agent-effort", cx).as_deref(),
        Some("Claude SDK")
    );
    let sent = start(&harness, cx);
    assert!(sent.get("harness_override").is_none(), "{sent}");
    let db = harness.db.clone();
    let server = harness.url.clone();
    let sdks = store::agent_sdks(&db, &server).expect("read");
    assert!(!sdks.contains_key(POLLY), "{sdks:?}");
}

#[gpui_kit::test]
fn smart_routing_leads_the_agent_sdks_where_it_may_pick(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (INFO.into(), "synthetic_v1_info_smart_routing_external.http"),
            (HOSTS.into(), "synthetic_hosts_gateway.http"),
        ],
        |_, _| {},
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        label(harness, "new-session-agent-effort", cx).as_deref() == Some("Claude SDK")
    });
    open_sdk(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session-sdk-auto", cx)
    });
    assert_eq!(
        label(&harness, "new-session-sdk-auto", cx).as_deref(),
        Some("Smart Routing")
    );
    click(&harness, "new-session-sdk-auto", cx);
    let sent = start(&harness, cx);
    assert_eq!(sent["agent_id"], POLLY);
    assert_eq!(sent["harness_override"], "auto");
    assert_eq!(sent["cost_control_mode_override"], "on");
    assert!(sent.get("smart_routing_message").is_none(), "{sent}");
}
