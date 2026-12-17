mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardEntry, ClipboardItem, ExternalPaths,
    FileDropEvent, Image, ImageFormat, InputEvent as _, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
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
const WINDOW: (f32, f32) = (1440., 900.);

/// The sessions of the spec #10 v0.24.0 stack.
const POPULATED: &str = "e47ccd861bde40f4b722586bf3790866";
const EMPTY: &str = "3cd0a81fb99248bb84759c3f3ac3507c";

const ACCEPTED: &str = "send_text_accepted.http";
const RETRY_ACCEPTED: &str = "send_retry_same_stable_id_accepted.http";
const RUNNER_UNAVAILABLE: &str = "send_runner_unavailable_503.http";
const BAD_GATEWAY: &str = "synthetic_502_bad_gateway.http";
const IMAGE_CREATED: &str = "upload_image_created.http";
const TEXT_CREATED: &str = "upload_text_created.http";
const UNREADABLE_IMAGE: &str = "upload_corrupt_image_413.http";
const UNSUPPORTED_TYPE: &str = "upload_unsupported_type_415.http";
const UNKNOWN_SESSION: &str = "upload_unknown_session_404.http";
const ATTACHMENTS_ACCEPTED: &str = "send_attachments_accepted.http";
/// The ids the two upload captures were stored under.
const IMAGE_ID: &str = "30ec26b99cc24bd7b92f482a54b022ba";
const TEXT_ID: &str = "d7560319a4c443df892fefcd16c66881";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

/// The key a session's opening is routed under: its slim snapshot and
/// newest page, both read from the full snapshot fixture given for it.
fn snapshot_path(id: &str) -> String {
    format!("/v1/sessions/{id}")
}

fn events_path(id: &str) -> String {
    format!("/v1/sessions/{id}/events")
}

fn files_path(id: &str) -> String {
    format!("/v1/sessions/{id}/resources/files")
}

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

/// The local single-user server listing the spec #10 sessions, with each
/// snapshot and each session's events answering with the fixtures given.
fn enter(routes: &[(String, &str)], cx: &mut TestAppContext) -> Harness {
    enter_in(ENGLISH, routes, cx)
}

fn enter_in(language: Language, extra: &[(String, &str)], cx: &mut TestAppContext) -> Harness {
    let mut routes: Vec<(String, &str)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http"),
        (MINE.into(), "sessions_mine_transcripts.http"),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (snapshot_path(POPULATED), "session_snapshot_populated.http"),
        (snapshot_path(EMPTY), "session_snapshot_empty.http"),
    ];
    routes.extend(extra.iter().cloned());
    let routes: Vec<(String, String)> = routes
        .into_iter()
        .flat_map(|(path, fixture)| match path.strip_prefix("/v1/sessions/") {
            Some(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                support::session_routes(id, fixture).to_vec()
            }
            _ => vec![(path, fixture.to_owned())],
        })
        .collect();
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(p, f)| (p.as_str(), f.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    for id in [POPULATED, EMPTY] {
        server
            .streams()
            .serve(&stream_path(id), "sse_text_turn.http");
    }
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
    });
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(WINDOW.0), px(WINDOW.1)),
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
    let window = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens")
        .0;
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
    }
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

/// Opens the session `id` and waits until its stream is open.
fn open(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, &format!("session-row-{id}"), cx);
    let path = stream_path(id);
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&path) == 1
    });
}

/// Drops `id`'s stream with the server refusing to open it again (403),
/// so the page gives it up.
fn lose_stream(harness: &Harness, id: &str) {
    let path = stream_path(id);
    harness.server.streams().stop_serving(&path);
    harness
        .server
        .set_route(&path, &["stop_session_not_owner_403.http"]);
    harness.server.streams().end(&path);
}

/// Lets the stream's thread and the stub run in real time until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("did not settle");
}

/// Types `text` where the keyboard is, as a person would.
fn type_text(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.input(&text, cx);
    })
    .unwrap();
}

/// Presses `key` and leaves what it started unfinished.
fn press(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.press(&key, cx);
    })
    .unwrap();
}

/// The message box's text, read from it as assistive technology reads it.
fn draft(harness: &Harness, cx: &mut TestAppContext) -> String {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .find_by_label("Message the agent")
            .value()
            .unwrap_or_default()
            .to_owned()
    })
    .unwrap()
}

fn draft_focused(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label("Message the agent").focused() == Some(true)
    })
    .unwrap()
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
    label(harness, id, cx).is_some() || {
        let id = id.to_owned();
        cx.update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(SharedString::from(id.clone()))
                .is_some_and(|found| found.visible())
        })
        .unwrap()
    }
}

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).disabled() == Some(true)
    })
    .unwrap()
}

fn rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find("transcript-rows") {
            None => Vec::new(),
            Some(_) => window
                .within("transcript-rows")
                .find_all_by_role(Role::ListItem)
                .into_iter()
                .filter_map(|found| found.label().map(str::to_owned))
                .collect(),
        }
    })
    .unwrap()
}

/// The send requests the server received.
fn sends(harness: &Harness, id: &str) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(&events_path(id))
        .into_iter()
        .map(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.header("content-type"), Some("application/json"));
            assert_eq!(
                request.header("x-omnigent-hold-when-host-offline"),
                Some("on")
            );
            serde_json::from_str(&request.body).expect("a JSON event")
        })
        .collect()
}

/// No request other than a send changed anything on the server: in
/// particular, no session was created.
fn only_sends_posted(harness: &Harness, id: &str) {
    for request in harness.server.requests() {
        if request.method != "GET" {
            assert_eq!(request.path, events_path(id), "{request:?}");
        }
    }
}

fn stable_id(event: &serde_json::Value) -> String {
    event["data"]["stable_id"]
        .as_str()
        .expect("a stable id")
        .to_owned()
}

#[gpui_kit::test]
fn the_open_session_shows_the_official_composer(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    assert!(draft_focused(&harness, cx), "the box takes the keyboard");
    assert_eq!(draft(&harness, cx), "");
    assert_eq!(
        label(&harness, "composer-workspace-dir", cx).as_deref(),
        Some("Working directory: /home/user/fixtures/spec10/workspace")
    );
    assert!(
        !shown(&harness, "composer-branch", cx),
        "no worktree branch"
    );
    assert_eq!(
        label(&harness, "composer-host", cx).as_deref(),
        Some("Host d49c9c68436847248bd4c8cdaf2a18ba, online")
    );
    assert_eq!(
        label(&harness, "composer-model", cx).as_deref(),
        Some("Configure session")
    );
    assert!(disabled(&harness, "composer-model", cx), "no models listed");
    assert!(!disabled(&harness, "composer-add", cx), "the add menu");
    assert_eq!(
        label(&harness, "composer-send", cx).as_deref(),
        Some("Send")
    );
    assert!(disabled(&harness, "composer-send", cx), "nothing to send");
    type_text(&harness, "Run the tests", cx);
    assert!(!disabled(&harness, "composer-send", cx));
    type_text(&harness, "   ", cx);
    assert!(!disabled(&harness, "composer-send", cx));
}

#[gpui_kit::test]
fn sending_posts_to_the_open_session_and_clears_the_draft_once_accepted(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), ACCEPTED)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    assert_eq!(
        draft(&harness, cx),
        "Run the tests",
        "the draft stays until the server answers"
    );
    cx.run_until_parked();
    assert_eq!(draft(&harness, cx), "", "cleared once the server took it");
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "message");
    assert_eq!(sent[0]["data"]["role"], "user");
    assert_eq!(
        sent[0]["data"]["content"],
        serde_json::json!([{"type": "input_text", "text": "Run the tests"}])
    );
    let id = stable_id(&sent[0]);
    assert_eq!(id.len(), 32);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    only_sends_posted(&harness, POPULATED);
    assert!(!shown(&harness, "transcript-send-failed-0", cx));
}

#[gpui_kit::test]
fn the_sent_message_shows_when_the_session_takes_it(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(EMPTY), ACCEPTED)], cx);
    open(&harness, EMPTY, cx);
    assert!(shown(&harness, "transcript-empty", cx));
    type_text(&harness, "Hello", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    let id = stable_id(&sends(&harness, EMPTY)[0]);
    let consumed = format!(
        "event: session.input.consumed\ndata: {}\n\n",
        serde_json::json!({
            "type": "session.input.consumed",
            "sequence_number": null,
            "item_id": id,
            "data": {
                "item_id": id,
                "type": "message",
                "response_id": "turn_00000000000000000000000000000001",
                "data": {"role": "user", "content": [{"type": "input_text", "text": "Hello"}], "user_authored": true},
            },
        })
    );
    harness
        .server
        .streams()
        .send(&stream_path(EMPTY), &consumed);
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx) == ["Hello".to_owned()]
    });
    assert!(!shown(&harness, "transcript-empty", cx));
}

#[gpui_kit::test]
fn shift_enter_starts_a_new_line_and_enter_sends_both(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), ACCEPTED)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "First line", cx);
    press(&harness, "shift-enter", cx);
    type_text(&harness, "second line", cx);
    cx.run_until_parked();
    assert_eq!(draft(&harness, cx), "First line\nsecond line");
    assert!(sends(&harness, POPULATED).is_empty());
    press(&harness, "enter", cx);
    cx.run_until_parked();
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["data"]["content"][0]["text"],
        "First line\nsecond line"
    );
}

#[gpui_kit::test]
fn a_blank_draft_sends_nothing(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), ACCEPTED)], cx);
    open(&harness, POPULATED, cx);
    press(&harness, "enter", cx);
    type_text(&harness, "  ", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert!(sends(&harness, POPULATED).is_empty());
}

#[gpui_kit::test]
fn the_send_shows_pending_and_a_second_press_sends_nothing_more(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), ACCEPTED)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let send = window.find("composer-send");
        assert_eq!(send.disabled(), Some(true), "Send waits for the answer");
        assert_eq!(send.label(), Some("Send"));
        window.press("enter", cx);
        window.click("composer-send", cx);
        window.input(" again", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message the agent").value(),
            Some("Run the tests"),
            "the draft cannot change while it is on its way"
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(sends(&harness, POPULATED).len(), 1, "sent once");
    assert_eq!(draft(&harness, cx), "");
    assert!(!disabled(&harness, "composer-send", cx) || draft(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn a_failed_send_keeps_the_draft_and_shows_the_official_error(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), BAD_GATEWAY)], cx);
    open(&harness, POPULATED, cx);
    let before = rows(&harness, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(draft(&harness, cx), "Run the tests", "the draft stays");
    assert_eq!(
        label(&harness, "transcript-send-failed-0", cx).as_deref(),
        Some("Something went wrong")
    );
    assert_eq!(rows(&harness, cx), before, "no message row");
    assert!(!disabled(&harness, "composer-send", cx), "Send tries again");
    click(&harness, "transcript-send-failed-0-toggle", cx);
    let message = label(&harness, "transcript-send-failed-0-message", cx).expect("unfolded");
    assert!(message.contains("502"), "{message}");
    click(&harness, "transcript-send-failed-0-dismiss", cx);
    assert!(!shown(&harness, "transcript-send-failed-0", cx));
    assert_eq!(draft(&harness, cx), "Run the tests");
}

#[gpui_kit::test]
fn retry_sends_the_same_message_again_without_typing_it(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), RUNNER_UNAVAILABLE)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "transcript-send-failed-0", cx).as_deref(),
        Some("The session's runner isn't connected to the server.")
    );
    click(&harness, "transcript-send-failed-0-toggle", cx);
    assert_eq!(
        label(&harness, "transcript-send-failed-0-message", cx).as_deref(),
        Some("The runner didn't come online in time. Please try again.")
    );
    harness
        .server
        .set_route(&events_path(POPULATED), &[RETRY_ACCEPTED]);
    click(&harness, "composer-send", cx);
    assert_eq!(draft(&harness, cx), "", "the retry was taken");
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], sent[0], "the same message, under the same id");
    only_sends_posted(&harness, POPULATED);
}

#[gpui_kit::test]
fn an_edited_draft_after_a_failure_is_a_new_message(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), BAD_GATEWAY)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    type_text(&harness, " now", cx);
    harness
        .server
        .set_route(&events_path(POPULATED), &[ACCEPTED]);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["data"]["content"][0]["text"], "Run the tests now");
    assert_ne!(stable_id(&sent[1]), stable_id(&sent[0]));
    assert_eq!(draft(&harness, cx), "");
}

#[gpui_kit::test]
fn each_session_keeps_its_own_draft(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "For the populated one", cx);
    open(&harness, EMPTY, cx);
    assert_eq!(draft(&harness, cx), "");
    type_text(&harness, "For the empty one", cx);
    click(&harness, &format!("session-row-{POPULATED}"), cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "composer-card", cx)
    });
    assert_eq!(draft(&harness, cx), "For the populated one");
}

#[gpui_kit::test]
fn the_composer_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, &[(events_path(POPULATED), BAD_GATEWAY)], cx);
    open(&harness, POPULATED, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find_by_label("راسل الوكيل").is_some());
        let add = window.find("composer-add").bounds();
        let send = window.find("composer-send").bounds();
        assert!(
            add.left() > send.right(),
            "+ at the start edge, on the right"
        );
        window.input("شغّل الاختبارات", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "transcript-send-failed-0", cx).as_deref(),
        Some("حدث خطأ ما")
    );
}

#[gpui_kit::test]
fn while_the_agent_works_send_turns_into_the_stop_button(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (snapshot_path(POPULATED), "session_snapshot_midturn.http"),
            (events_path(POPULATED), ACCEPTED),
        ],
        cx,
    );
    open(&harness, POPULATED, cx);
    assert!(!shown(&harness, "composer-send", cx));
    assert_eq!(
        label(&harness, "composer-stop", cx).as_deref(),
        Some("Interrupt")
    );
    assert!(!disabled(&harness, "composer-stop", cx));
    type_text(&harness, "Also log it", cx);
    assert!(
        !disabled(&harness, "composer-send", cx),
        "Send steers the turn"
    );
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(sends(&harness, POPULATED).len(), 1);
    assert_eq!(draft(&harness, cx), "");
}

#[gpui_kit::test]
fn the_error_pill_retries_the_failed_message(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), RUNNER_UNAVAILABLE)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "transcript-send-failed-0-retry", cx).as_deref(),
        Some("Retry")
    );
    harness
        .server
        .set_route(&events_path(POPULATED), &[RETRY_ACCEPTED]);
    click(&harness, "transcript-send-failed-0-retry", cx);
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], sent[0], "the same message, under the same id");
    assert_eq!(draft(&harness, cx), "", "the retry was taken");
    assert!(
        !shown(&harness, "transcript-send-failed-0-retry", cx),
        "nothing left to retry"
    );
}

/// The test files of the v0.24.0 captures, copied into a folder of their
/// own: a 157 B PNG and a 42 B text file.
struct Files {
    dir: TempDir,
}

impl Files {
    fn new() -> Self {
        let dir = TempDir::new().expect("temp dir");
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/files");
        for name in ["screenshot.png", "notes.txt"] {
            std::fs::copy(fixtures.join(name), dir.path().join(name)).expect("copy a test file");
        }
        std::fs::write(dir.path().join("blob.bin"), [0u8, 1, 2, 3]).expect("write a binary");
        Self { dir }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }
}

/// Picks `names` through + and "Files and images", as the chooser returns
/// them, and waits until the draft has looked at them.
fn pick(harness: &Harness, files: &Files, names: &[&str], cx: &mut TestAppContext) {
    click(harness, "composer-add", cx);
    click(harness, "composer-add-files", cx);
    assert!(cx.did_prompt_for_paths(), "the file chooser opened");
    let paths: Vec<_> = names.iter().map(|name| files.path(name)).collect();
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.files && options.multiple && !options.directories);
        Some(paths)
    });
    cx.run_until_parked();
}

/// The draft's tiles, by the names assistive technology reads.
fn tiles(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find("composer-attachments") {
            None => Vec::new(),
            Some(_) => window
                .within("composer-attachments")
                .find_all_by_role(Role::ListItem)
                .into_iter()
                .filter_map(|found| found.label().map(str::to_owned))
                .collect(),
        }
    })
    .unwrap()
}

/// What changed the server, in order: each upload's file name and each
/// message.
fn posts(harness: &Harness, id: &str) -> Vec<String> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method != "GET")
        .map(|request| {
            if request.path == files_path(id) {
                let name = request
                    .body
                    .split("filename=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .unwrap_or_default()
                    .to_owned();
                format!("upload {name}")
            } else if request.path == events_path(id) {
                "message".to_owned()
            } else {
                panic!("unexpected {request:?}")
            }
        })
        .collect()
}

#[gpui_kit::test]
fn the_add_menu_offers_files_and_images(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    assert!(!shown(&harness, "composer-add-menu", cx));
    click(&harness, "composer-add", cx);
    assert_eq!(
        label(&harness, "composer-add-menu", cx).as_deref(),
        Some("Add")
    );
    assert_eq!(
        label(&harness, "composer-add-files", cx).as_deref(),
        Some("Files and images")
    );
    click(&harness, "composer-add", cx);
    assert!(!shown(&harness, "composer-add-menu", cx), "+ closes it");
    click(&harness, "composer-add", cx);
    press(&harness, "escape", cx);
    cx.run_until_parked();
    assert!(
        !shown(&harness, "composer-add-menu", cx),
        "Escape closes it"
    );
    assert!(
        draft_focused(&harness, cx),
        "the keyboard goes back to the box"
    );
    click(&harness, "composer-add", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "Enter picks Files and images");
    assert!(!shown(&harness, "composer-add-menu", cx));
}

#[gpui_kit::test]
fn files_upload_in_order_before_the_message_that_names_them(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[IMAGE_CREATED, TEXT_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["screenshot.png", "notes.txt"], cx);
    assert_eq!(tiles(&harness, cx), ["screenshot.png", "notes.txt"]);
    assert_eq!(
        label(&harness, "composer-attachment-1-remove", cx).as_deref(),
        Some("Remove notes.txt")
    );
    assert!(!shown(&harness, "composer-add-menu", cx), "the menu closed");
    type_text(&harness, "Check the build log", cx);
    press(&harness, "enter", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("composer-send").disabled(), Some(true));
        assert_eq!(window.find("composer-add").disabled(), Some(true));
        assert!(
            window.try_find("composer-attachment-0-remove").is_none(),
            "the files stay while they go"
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload screenshot.png", "upload notes.txt", "message"],
        "every upload finished before the message went"
    );
    let uploads = harness.server.requests_to(&files_path(POPULATED));
    let image = &uploads[0];
    let boundary = image
        .header("content-type")
        .and_then(|value| value.strip_prefix("multipart/form-data; boundary="))
        .expect("a multipart body")
        .to_owned();
    assert!(image.header("origin").is_none(), "no Origin header");
    assert!(image.body.starts_with(&format!("--{boundary}\r\n")));
    assert!(image.body.contains(
        "Content-Disposition: form-data; name=\"file\"; filename=\"screenshot.png\"\r\nContent-Type: image/png\r\n\r\n\u{fffd}PNG"
    ));
    assert!(image.body.ends_with(&format!("\r\n--{boundary}--\r\n")));
    assert!(uploads[1].body.contains(
        "filename=\"notes.txt\"\r\nContent-Type: text/plain\r\n\r\nbuild: ok\ntests: 42 passed\nwarnings: none\n\r\n--"
    ));
    let sent = sends(&harness, POPULATED);
    assert_eq!(
        sent[0]["data"]["content"],
        serde_json::json!([
            {"type": "input_image", "file_id": IMAGE_ID, "filename": "screenshot.png"},
            {"type": "input_file", "file_id": TEXT_ID, "filename": "notes.txt"},
            {"type": "input_text", "text": "Check the build log"},
        ])
    );
    assert_eq!(draft(&harness, cx), "");
    assert!(tiles(&harness, cx).is_empty(), "the files went with it");
}

#[gpui_kit::test]
fn files_alone_are_a_message(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[TEXT_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt"], cx);
    assert!(!disabled(&harness, "composer-send", cx));
    click(&harness, "composer-send", cx);
    let sent = sends(&harness, POPULATED);
    assert_eq!(
        sent[0]["data"]["content"],
        serde_json::json!([{"type": "input_file", "file_id": TEXT_ID, "filename": "notes.txt"}]),
        "no empty text block"
    );
}

#[gpui_kit::test]
fn a_removed_file_is_not_sent(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[TEXT_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["screenshot.png", "notes.txt"], cx);
    click(&harness, "composer-attachment-0-remove", cx);
    assert_eq!(tiles(&harness, cx), ["notes.txt"]);
    type_text(&harness, "Only the log", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(posts(&harness, POPULATED), ["upload notes.txt", "message"]);
}

#[gpui_kit::test]
fn dropped_files_join_the_draft(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    let paths = ExternalPaths(vec![files.path("notes.txt"), files.path("screenshot.png")].into());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        let position = window.find("composer-card").bounds().center();
        window.dispatch_event(
            FileDropEvent::Entered { position, paths }.to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(FileDropEvent::Pending { position }.to_platform_input(), cx);
        window.render_frame(cx);
        window.dispatch_event(FileDropEvent::Submit { position }.to_platform_input(), cx);
        window.dispatch_event(FileDropEvent::Ended.to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(tiles(&harness, cx), ["notes.txt", "screenshot.png"]);
}

#[gpui_kit::test]
fn a_pasted_image_joins_the_draft_as_image_png(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[IMAGE_CREATED]);
    open(&harness, POPULATED, cx);
    let png = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/files/screenshot.png"),
    )
    .expect("the test image");
    cx.write_to_clipboard(ClipboardItem {
        entries: vec![ClipboardEntry::Image(Image::from_bytes(
            ImageFormat::Png,
            png,
        ))],
    });
    press(&harness, "ctrl-v", cx);
    cx.run_until_parked();
    assert_eq!(tiles(&harness, cx), ["image.png"]);
    assert_eq!(draft(&harness, cx), "", "nothing went into the text");
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(posts(&harness, POPULATED), ["upload image.png", "message"]);
    let upload = &harness.server.requests_to(&files_path(POPULATED))[0];
    assert!(upload.body.contains("Content-Type: image/png"));
}

#[gpui_kit::test]
fn a_refused_file_is_named_with_the_official_words(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt", "blob.bin"], cx);
    assert_eq!(
        tiles(&harness, cx),
        ["notes.txt"],
        "only what can be attached"
    );
    assert_eq!(
        label(&harness, "composer-rejected", cx).as_deref(),
        Some(
            "\"blob.bin\" can't be attached: only images, PDF, text/code, archives, office documents, databases, and MP4, MOV, and WebM videos are supported."
        )
    );
    type_text(&harness, "x", cx);
    assert!(
        !shown(&harness, "composer-rejected", cx),
        "typing clears it, as the official composer does"
    );
}

/// Clicks `id` and leaves what it started unfinished.
fn click_only(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_upload_keeps_the_whole_draft_and_its_retry_uploads_only_what_is_missing(
    cx: &mut TestAppContext,
) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[TEXT_CREATED, UNREADABLE_IMAGE]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt", "screenshot.png"], cx);
    type_text(&harness, "Check the build log", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload notes.txt", "upload screenshot.png"],
        "no message without every file"
    );
    assert_eq!(draft(&harness, cx), "Check the build log");
    assert_eq!(tiles(&harness, cx), ["notes.txt", "screenshot.png"]);
    assert_eq!(
        label(&harness, "composer-attachment-1-reason", cx).as_deref(),
        Some("the file is not a readable image"),
        "the server's reason on the failed file"
    );
    assert!(
        !shown(&harness, "composer-attachment-0-reason", cx),
        "the uploaded file is not failed"
    );
    assert_eq!(
        label(&harness, "composer-attachment-1-retry", cx).as_deref(),
        Some("Retry upload of screenshot.png")
    );
    assert_eq!(
        label(&harness, "composer-attachment-1-remove", cx).as_deref(),
        Some("Remove failed upload of screenshot.png")
    );
    assert!(
        !shown(&harness, "transcript-send-failed-0", cx),
        "the failed file says what happened, as the official parked upload does"
    );
    harness
        .server
        .set_route(&files_path(POPULATED), &[IMAGE_CREATED]);
    click_only(&harness, "composer-attachment-1-retry", cx);
    assert_eq!(
        draft(&harness, cx),
        "Check the build log",
        "the draft stays until the server takes it"
    );
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        [
            "upload notes.txt",
            "upload screenshot.png",
            "upload screenshot.png",
            "message"
        ],
        "notes.txt was not uploaded again"
    );
    let sent = sends(&harness, POPULATED);
    assert_eq!(
        sent[0]["data"]["content"],
        serde_json::json!([
            {"type": "input_file", "file_id": TEXT_ID, "filename": "notes.txt"},
            {"type": "input_image", "file_id": IMAGE_ID, "filename": "screenshot.png"},
            {"type": "input_text", "text": "Check the build log"},
        ])
    );
    assert_eq!(draft(&harness, cx), "");
    assert!(tiles(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn send_retries_a_failed_upload_too(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[UNREADABLE_IMAGE, IMAGE_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["screenshot.png"], cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert!(shown(&harness, "composer-attachment-0-reason", cx));
    assert!(!disabled(&harness, "composer-send", cx), "Send tries again");
    click(&harness, "composer-send", cx);
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload screenshot.png", "upload screenshot.png", "message"]
    );
    assert!(tiles(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn remove_on_a_failed_file_drops_only_that_file(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[TEXT_CREATED, UNSUPPORTED_TYPE]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt", "screenshot.png"], cx);
    type_text(&harness, "Check the build log", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "composer-attachment-1-reason", cx).as_deref(),
        Some(
            "Unsupported attachment type 'application/octet-stream'. Attach images, PDF, or text/code files, or use a supported native coding agent for archives, Office documents, databases, and MP4, MOV, and WebM videos."
        ),
        "a FastAPI detail"
    );
    click(&harness, "composer-attachment-1-remove", cx);
    assert_eq!(tiles(&harness, cx), ["notes.txt"]);
    assert_eq!(draft(&harness, cx), "Check the build log", "the text stays");
    assert!(
        draft_focused(&harness, cx),
        "the keyboard goes back to the box"
    );
    assert!(
        sends(&harness, POPULATED).is_empty(),
        "Remove sends nothing"
    );
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload notes.txt", "upload screenshot.png", "message"],
        "the uploaded file keeps its id"
    );
    assert_eq!(
        sends(&harness, POPULATED)[0]["data"]["content"],
        serde_json::json!([
            {"type": "input_file", "file_id": TEXT_ID, "filename": "notes.txt"},
            {"type": "input_text", "text": "Check the build log"},
        ])
    );
}

#[gpui_kit::test]
fn a_failed_upload_reads_a_coded_error_too(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[UNKNOWN_SESSION]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt"], cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "composer-attachment-0-reason", cx).as_deref(),
        Some("Session not found")
    );
    assert!(sends(&harness, POPULATED).is_empty());
}

#[gpui_kit::test]
fn a_send_failure_after_uploads_keeps_the_files_and_retries_without_uploading_again(
    cx: &mut TestAppContext,
) {
    let files = Files::new();
    let harness = enter(
        &[
            (
                snapshot_path(POPULATED),
                "synthetic_design_transcript_middle.http",
            ),
            (events_path(POPULATED), RUNNER_UNAVAILABLE),
        ],
        cx,
    );
    harness
        .server
        .set_route(&files_path(POPULATED), &[IMAGE_CREATED, TEXT_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["screenshot.png", "notes.txt"], cx);
    type_text(&harness, "Check the build log", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload screenshot.png", "upload notes.txt", "message"]
    );
    assert_eq!(draft(&harness, cx), "Check the build log");
    assert_eq!(tiles(&harness, cx), ["screenshot.png", "notes.txt"]);
    assert!(!shown(&harness, "composer-attachment-0-reason", cx));
    assert!(!shown(&harness, "composer-attachment-1-reason", cx));
    assert_eq!(
        label(&harness, "transcript-send-failed-0", cx).as_deref(),
        Some("The session's runner isn't connected to the server.")
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let pill = window.find("transcript-send-failed-0").bounds();
        let composer = window.find("composer").bounds();
        assert!(
            pill.bottom() <= composer.top(),
            "the card lands in view although the files made the box taller: {pill:?} over {composer:?}"
        );
    })
    .unwrap();
    harness
        .server
        .set_route(&events_path(POPULATED), &[ATTACHMENTS_ACCEPTED]);
    click_only(&harness, "transcript-send-failed-0-retry", cx);
    assert_eq!(draft(&harness, cx), "Check the build log");
    assert_eq!(tiles(&harness, cx), ["screenshot.png", "notes.txt"]);
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        [
            "upload screenshot.png",
            "upload notes.txt",
            "message",
            "message"
        ],
        "no upload again"
    );
    let sent = sends(&harness, POPULATED);
    assert_eq!(sent[1], sent[0], "the same message, under the same id");
    assert_eq!(
        sent[1]["data"]["content"][1],
        serde_json::json!({"type": "input_file", "file_id": TEXT_ID, "filename": "notes.txt"})
    );
    assert_eq!(draft(&harness, cx), "");
    assert!(tiles(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn the_failed_file_reads_in_arabic_from_the_start_edge(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter_in(ARABIC, &[], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[UNREADABLE_IMAGE]);
    open(&harness, POPULATED, cx);
    click(&harness, "composer-add", cx);
    click(&harness, "composer-add-files", cx);
    let paths = vec![files.path("screenshot.png")];
    cx.simulate_path_prompt_response(move |_| Some(paths));
    cx.run_until_parked();
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "composer-attachment-0-retry", cx).as_deref(),
        Some("أعد رفع screenshot.png")
    );
    assert_eq!(
        label(&harness, "composer-attachment-0-remove", cx).as_deref(),
        Some("أزل الرفع الفاشل screenshot.png")
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let tile = window.find("composer-attachment-0").bounds();
        let retry = window.find("composer-attachment-0-retry").bounds();
        let remove = window.find("composer-attachment-0-remove").bounds();
        assert!(
            retry.center().x < tile.center().x,
            "Retry at the end edge, on the left"
        );
        assert!(remove.right() < retry.left(), "Remove after Retry");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_attachments_read_in_arabic(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter_in(ARABIC, &[], cx);
    open(&harness, POPULATED, cx);
    click(&harness, "composer-add", cx);
    assert_eq!(
        label(&harness, "composer-add-files", cx).as_deref(),
        Some("ملفات وصور")
    );
    click(&harness, "composer-add-files", cx);
    let paths = vec![files.path("notes.txt"), files.path("blob.bin")];
    cx.simulate_path_prompt_response(move |_| Some(paths));
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "composer-attachment-0-remove", cx).as_deref(),
        Some("إزالة notes.txt")
    );
    assert_eq!(
        label(&harness, "composer-rejected", cx).as_deref(),
        Some("\u{200F}\"blob.bin\" غير مدعوم كمرفق.")
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let tile = window.find("composer-attachment-0").bounds();
        let card = window.find("composer-card").bounds();
        assert!(
            card.right() - tile.right() < tile.left() - card.left(),
            "the first tile sits at the start edge, on the right"
        );
    })
    .unwrap();
}

const SEND_200: &str = "synthetic_send_accepted_200.http";
const SEND_UNREADABLE_202: &str = "synthetic_send_accepted_unreadable_202.http";
const UPLOAD_EMPTY_ID: &str = "synthetic_upload_empty_id_201.http";
const STREAM_ENDED: &str = "transcript-stream-ended";

/// The `session.input.consumed` the server sends once it has taken the
/// message `id` with the text `text`.
fn consumed(id: &str, text: &str) -> String {
    format!(
        "event: session.input.consumed\ndata: {}\n\n",
        serde_json::json!({
            "type": "session.input.consumed",
            "sequence_number": null,
            "item_id": id,
            "data": {
                "item_id": id,
                "type": "message",
                "response_id": "turn_00000000000000000000000000000001",
                "data": {"role": "user", "content": [{"type": "input_text", "text": text}], "user_authored": true},
            },
        })
    )
}

#[gpui_kit::test]
fn a_lost_stream_while_the_agent_works_frees_the_queue(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (snapshot_path(POPULATED), "session_snapshot_midturn.http"),
            (events_path(POPULATED), ACCEPTED),
        ],
        cx,
    );
    open(&harness, POPULATED, cx);
    type_text(&harness, "Are you still there?", cx);
    press(&harness, "ctrl-enter", cx);
    assert!(
        sends(&harness, POPULATED).is_empty(),
        "it waits for the turn"
    );
    lose_stream(&harness, POPULATED);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "transcript-turn-failed", cx)
    });
    cx.run_until_parked();
    assert_eq!(
        sends(&harness, POPULATED).len(),
        1,
        "a lost stream frees the queue"
    );
}

#[gpui_kit::test]
fn a_message_taken_after_the_stream_ended_shows(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(EMPTY), ACCEPTED)], cx);
    open(&harness, EMPTY, cx);
    lose_stream(&harness, EMPTY);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    let path = stream_path(EMPTY);
    harness.server.streams().serve(&path, "sse_text_turn.http");
    type_text(&harness, "Hello", cx);
    press(&harness, "enter", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.streams().requests(&path).len() == 2
            && harness.server.streams().open(&path) == 1
    });
    assert_eq!(draft(&harness, cx), "", "the server took it");
    let id = stable_id(&sends(&harness, EMPTY)[0]);
    harness
        .server
        .streams()
        .send(&path, &consumed(&id, "Hello"));
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx) == ["Hello".to_owned()]
    });
    assert!(
        !shown(&harness, STREAM_ENDED, cx),
        "the stream is followed again"
    );
}

#[gpui_kit::test]
fn retry_is_not_offered_once_the_draft_is_gone(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), RUNNER_UNAVAILABLE)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert!(shown(&harness, "transcript-send-failed-0-retry", cx));
    press(&harness, "ctrl-a", cx);
    press(&harness, "backspace", cx);
    cx.run_until_parked();
    assert_eq!(draft(&harness, cx), "");
    assert!(
        !shown(&harness, "transcript-send-failed-0-retry", cx),
        "nothing to send"
    );
    assert!(shown(&harness, "transcript-send-failed-0", cx));
}

#[gpui_kit::test]
fn while_the_agent_works_a_draft_of_files_shows_send_not_stop(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(
        &[(snapshot_path(POPULATED), "session_snapshot_midturn.http")],
        cx,
    );
    open(&harness, POPULATED, cx);
    assert!(shown(&harness, "composer-stop", cx));
    pick(&harness, &files, &["notes.txt"], cx);
    assert!(!shown(&harness, "composer-stop", cx));
    assert!(
        !disabled(&harness, "composer-send", cx),
        "Send steers the turn"
    );
}

#[gpui_kit::test]
fn any_2xx_answer_to_a_send_counts_as_taken(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), SEND_200)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        draft(&harness, cx),
        "",
        "a 200 is taken, as the official res.ok"
    );
    assert!(!shown(&harness, "transcript-send-failed-0", cx));
}

#[gpui_kit::test]
fn a_send_answer_that_cannot_be_read_fails_as_the_official_one(cx: &mut TestAppContext) {
    let harness = enter(&[(events_path(POPULATED), SEND_UNREADABLE_202)], cx);
    open(&harness, POPULATED, cx);
    type_text(&harness, "Run the tests", cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(draft(&harness, cx), "Run the tests", "the draft stays");
    assert!(shown(&harness, "transcript-send-failed-0", cx));
}

#[gpui_kit::test]
fn an_upload_answered_without_a_file_id_fails(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[UPLOAD_EMPTY_ID]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt"], cx);
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        posts(&harness, POPULATED),
        ["upload notes.txt"],
        "no message names a file without an id"
    );
    assert!(shown(&harness, "composer-attachment-0-reason", cx));
    assert_eq!(tiles(&harness, cx), ["notes.txt"]);
}

#[gpui_kit::test]
fn a_file_that_cannot_be_read_says_so_in_the_app_language(cx: &mut TestAppContext) {
    let files = Files::new();
    let harness = enter(&[(events_path(POPULATED), ATTACHMENTS_ACCEPTED)], cx);
    harness
        .server
        .set_route(&files_path(POPULATED), &[TEXT_CREATED]);
    open(&harness, POPULATED, cx);
    pick(&harness, &files, &["notes.txt"], cx);
    std::fs::remove_file(files.path("notes.txt")).expect("remove the file");
    press(&harness, "enter", cx);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "composer-attachment-0-reason", cx).as_deref(),
        Some("Couldn't read notes.txt")
    );
    assert!(posts(&harness, POPULATED).is_empty(), "nothing uploaded");
}

const MODEL_CHOICE: &str = "synthetic_slim_model_choice.http";
const MODEL_TAKEN: &str = "synthetic_model_patch_accepted.http";
const MODEL_REFUSED: &str = "model_patch_invalid_400.http";

/// The events of the live turn after a model change, by type, in order.
fn model_turn(kind: &str) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0/sse_model_change_turn.sse");
    let raw = std::fs::read_to_string(path).expect("the capture");
    raw.split("\n\n")
        .map(|event| {
            event
                .lines()
                .filter(|line| !line.starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|event| event.starts_with(&format!("event: {kind}\n")))
        .map(|event| format!("{event}\n\n"))
        .collect()
}

/// The populated session, opened with the models a native harness lists.
fn open_with_models(cx: &mut TestAppContext) -> Harness {
    let harness = enter(&[], cx);
    harness
        .server
        .set_route(&support::slim_path(POPULATED), &[MODEL_CHOICE]);
    open(&harness, POPULATED, cx);
    harness
}

fn model_patches(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(&snapshot_path(POPULATED))
        .into_iter()
        .filter(|request| request.method == "PATCH")
        .map(|request| serde_json::from_str(&request.body).expect("a JSON body"))
        .collect()
}

fn checked(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).checked() == Some(true)
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_model_menu_lists_only_the_servers_models(cx: &mut TestAppContext) {
    let harness = open_with_models(cx);
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("GPT-4o mini")
    );
    assert!(!disabled(&harness, "composer-model", cx));
    assert!(!shown(&harness, "composer-model-pending", cx));
    click(&harness, "composer-model", cx);
    assert!(shown(&harness, "composer-model-menu", cx));
    let options: Vec<Option<String>> = (0..3)
        .map(|at| label(&harness, &format!("composer-model-option-{at}"), cx))
        .collect();
    assert_eq!(
        options,
        [Some("GPT-4o mini"), Some("GPT-4o"), Some("o3")].map(|o| o.map(str::to_owned))
    );
    assert!(!shown(&harness, "composer-model-option-3", cx));
    assert!(!shown(&harness, "composer-model-current", cx));
    assert!(checked(&harness, "composer-model-option-0", cx));
    assert!(!checked(&harness, "composer-model-option-1", cx));
    press(&harness, "escape", cx);
    cx.run_until_parked();
    assert!(!shown(&harness, "composer-model-menu", cx));
    assert!(model_patches(&harness).is_empty());
}

#[gpui_kit::test]
fn a_harness_with_no_model_choice_shows_the_model_without_a_menu(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("gpt-4o-mini")
    );
    assert!(disabled(&harness, "composer-model", cx));
    click(&harness, "composer-model", cx);
    assert!(!shown(&harness, "composer-model-menu", cx));
}

#[gpui_kit::test]
fn a_taken_choice_is_pending_until_a_turn_runs_on_it(cx: &mut TestAppContext) {
    let harness = open_with_models(cx);
    harness
        .server
        .set_route(&snapshot_path(POPULATED), &[MODEL_TAKEN]);
    let before = rows(&harness, cx);
    click(&harness, "composer-model", cx);
    click(&harness, "composer-model-option-1", cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "composer-model-pending", cx) && !disabled(harness, "composer-model", cx)
    });
    assert_eq!(
        model_patches(&harness),
        [serde_json::json!({"model_override": "gpt-4o"})]
    );
    assert_eq!(
        label(&harness, "composer-model-pending", cx).as_deref(),
        Some("Model change pending")
    );
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("GPT-4o")
    );
    assert_eq!(rows(&harness, cx), before, "no note of the app's own");
    click(&harness, "composer-model", cx);
    assert!(checked(&harness, "composer-model-option-1", cx));
    press(&harness, "escape", cx);
    cx.run_until_parked();

    harness
        .server
        .set_route(&support::slim_path(POPULATED), &[MODEL_TAKEN]);
    let path = stream_path(POPULATED);
    let note = model_turn("session.input.consumed")
        .into_iter()
        .next()
        .expect("the server's note");
    harness.server.streams().send(&path, &note);
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx).len() == before.len() + 1
    });
    assert!(shown(&harness, "composer-model-pending", cx));

    for event in model_turn("session.model") {
        harness.server.streams().send(&path, &event);
    }
    settle(&harness, cx, |harness, cx| {
        !shown(harness, "composer-model-pending", cx)
    });
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("GPT-4o")
    );
    assert_eq!(model_patches(&harness).len(), 1);
}

#[gpui_kit::test]
fn another_clients_choice_shows_in_the_composer(cx: &mut TestAppContext) {
    let harness = open_with_models(cx);
    harness
        .server
        .set_route(&support::slim_path(POPULATED), &[MODEL_TAKEN]);
    let note = model_turn("session.input.consumed")
        .into_iter()
        .next()
        .expect("the server's note");
    harness
        .server
        .streams()
        .send(&stream_path(POPULATED), &note);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "composer-model-pending", cx)
    });
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("GPT-4o")
    );
    assert!(model_patches(&harness).is_empty());
}

#[gpui_kit::test]
fn a_refused_choice_keeps_the_model_and_says_why(cx: &mut TestAppContext) {
    let harness = open_with_models(cx);
    harness
        .server
        .set_route(&snapshot_path(POPULATED), &[MODEL_REFUSED]);
    click(&harness, "composer-model", cx);
    click(&harness, "composer-model-option-2", cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "composer-model-refused", cx)
    });
    assert_eq!(
        label(&harness, "composer-model-refused", cx).as_deref(),
        Some(
            "invalid model_override: model must start with a letter or digit and contain only letters, digits, and the characters . _ : / [ ] -"
        )
    );
    assert_eq!(
        label(&harness, "composer-model-value", cx).as_deref(),
        Some("GPT-4o mini")
    );
    assert!(!shown(&harness, "composer-model-pending", cx));
    type_text(&harness, "x", cx);
    cx.run_until_parked();
    assert!(!shown(&harness, "composer-model-refused", cx));
}

/// The listed row of `id` as a session-updates `changed` frame, with its
/// host connected or not.
fn host_frame(id: &str, online: bool) -> String {
    let body = std::fs::read_to_string("tests/fixtures/v0.24.0/sessions_mine_transcripts.http")
        .expect("the list fixture");
    let json = body
        .split_once("\n\n")
        .or_else(|| body.split_once("\r\n\r\n"));
    let list: serde_json::Value =
        serde_json::from_str(json.expect("a body").1.trim()).expect("the list");
    let mut row = list["data"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"] == id)
        .expect("the row")
        .clone();
    row["host_online"] = online.into();
    serde_json::json!({"type": "changed", "items": [row]}).to_string()
}

fn host_label(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    label(harness, "composer-host", cx)
}

const ONLINE: &str = "Host d49c9c68436847248bd4c8cdaf2a18ba, online";
const OFFLINE: &str = "Host d49c9c68436847248bd4c8cdaf2a18ba, offline";

#[gpui_kit::test]
fn the_host_dot_follows_the_host_going_down_and_coming_back(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    settle(&harness, cx, |harness, _| {
        let updates = harness.server.updates();
        updates.open() == 1
            && updates
                .watches()
                .iter()
                .any(|(_, ids)| ids.iter().any(|id| id == POPULATED))
    });
    assert_eq!(host_label(&harness, cx).as_deref(), Some(ONLINE));
    harness.server.updates().send(&host_frame(POPULATED, false));
    settle(&harness, cx, |harness, cx| {
        host_label(harness, cx).as_deref() == Some(OFFLINE)
    });
    harness.server.updates().send(&host_frame(POPULATED, true));
    settle(&harness, cx, |harness, cx| {
        host_label(harness, cx).as_deref() == Some(ONLINE)
    });
}

#[gpui_kit::test]
fn while_the_socket_is_down_the_host_dot_follows_the_health_poll(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    open(&harness, POPULATED, cx);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1
    });
    let health = format!("/health?session_ids={POPULATED}");
    harness.server.set_json(
        &health,
        &format!(
            r#"{{"status":"ok","sessions":{{"{POPULATED}":{{"runner_online":false,"host_online":false,"host_version":null}}}}}}"#
        ),
    );
    harness.server.updates().refuse(503);
    harness.server.updates().close(1012);
    settle(&harness, cx, |harness, cx| {
        cx.executor()
            .advance_clock(omnigent_native::sessions::HEALTH_POLL);
        !harness.server.requests_to(&health).is_empty()
            && host_label(harness, cx).as_deref() == Some(OFFLINE)
    });
}

const SENT_ITEM: &str = "78033b3db0d242e2b073baa93ce79832";
const SENT_IMAGE: &str = "583db89112a74da8b7d5e1f5651bb551";
const SENT_FILE: &str = "d73c666f4df3437db94793e2e084e843";

fn file_content_path(id: &str, file: &str) -> String {
    format!("/v1/sessions/{id}/resources/files/{file}/content")
}

fn serve_sent_image(harness: &Harness, id: &str) {
    let png = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/files/screenshot.png"),
    )
    .unwrap();
    harness
        .server
        .set_bytes(&file_content_path(id, SENT_IMAGE), "image/png", &png);
}

#[gpui_kit::test]
fn a_reopened_message_shows_the_image_and_file_it_was_sent_with(cx: &mut TestAppContext) {
    let harness = enter(
        &[(
            snapshot_path(EMPTY),
            "synthetic_session_snapshot_sent_attachments.http",
        )],
        cx,
    );
    serve_sent_image(&harness, EMPTY);
    open(&harness, EMPTY, cx);
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx) == ["Look at these".to_owned()]
    });
    assert_eq!(
        label(&harness, &format!("transcript-image-{SENT_ITEM}-0"), cx).as_deref(),
        Some("sunset.png")
    );
    assert_eq!(
        label(&harness, &format!("transcript-file-{SENT_ITEM}-1"), cx).as_deref(),
        Some("notes.txt")
    );
    let content = file_content_path(EMPTY, SENT_IMAGE);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&content).len() == 1
    });
    assert!(
        harness
            .server
            .requests_to(&file_content_path(EMPTY, SENT_FILE))
            .is_empty(),
        "a file is named, not read"
    );
    for _ in 0..3 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        assert!(shown(
            &harness,
            &format!("transcript-image-{SENT_ITEM}-0"),
            cx
        ));
    }
    assert_eq!(
        harness.server.requests_to(&content).len(),
        1,
        "the image is read once"
    );
}

#[gpui_kit::test]
fn a_message_taken_live_shows_its_attachments(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    serve_sent_image(&harness, EMPTY);
    open(&harness, EMPTY, cx);
    let id = "6692c07469b54410b2927561684a9c30";
    let consumed = format!(
        "event: session.input.consumed\ndata: {}\n\n",
        serde_json::json!({
            "type": "session.input.consumed",
            "sequence_number": null,
            "data": {
                "item_id": id,
                "type": "message",
                "data": {"role": "user", "content": [
                    {"type": "input_image", "file_id": SENT_IMAGE, "filename": "sunset.png"},
                    {"type": "input_file", "file_id": SENT_FILE, "filename": "notes.txt"},
                ], "user_authored": true},
            },
        })
    );
    harness
        .server
        .streams()
        .send(&stream_path(EMPTY), &consumed);
    settle(&harness, cx, |harness, cx| {
        shown(harness, &format!("transcript-file-{id}-1"), cx)
    });
    assert!(shown(&harness, &format!("transcript-image-{id}-0"), cx));
    assert_eq!(
        rows(&harness, cx),
        [String::new()],
        "files alone still draw the bubble, with no text"
    );
}

// ---- Open a sent image full size (#230) ----

/// Reopens the message sent with an image and opens the image full size.
fn open_sent_image(cx: &mut TestAppContext) -> Harness {
    let harness = enter(
        &[(
            snapshot_path(EMPTY),
            "synthetic_session_snapshot_sent_attachments.http",
        )],
        cx,
    );
    serve_sent_image(&harness, EMPTY);
    open(&harness, EMPTY, cx);
    let thumbnail = format!("transcript-image-{SENT_ITEM}-0-zoom");
    settle(&harness, cx, |harness, cx| shown(harness, &thumbnail, cx));
    assert_eq!(
        label(&harness, &thumbnail, cx).as_deref(),
        Some("Zoom image: sunset.png")
    );
    click(&harness, &thumbnail, cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, "transcript-lightbox-image", cx).as_deref() == Some("sunset.png")
    });
    harness
}

#[gpui_kit::test]
fn a_sent_image_opens_full_size_zooms_and_closes_with_escape(cx: &mut TestAppContext) {
    let harness = open_sent_image(cx);
    assert_eq!(
        label(&harness, "transcript-lightbox", cx).as_deref(),
        Some("sunset.png")
    );
    assert!(disabled(&harness, "transcript-lightbox-zoom-out", cx));
    click(&harness, "transcript-lightbox-zoom-in", cx);
    assert!(!disabled(&harness, "transcript-lightbox-zoom-out", cx));
    click(&harness, "transcript-lightbox-reset", cx);
    assert!(disabled(&harness, "transcript-lightbox-zoom-out", cx));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(SharedString::from("transcript-lightbox-image"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        !disabled(&harness, "transcript-lightbox-zoom-out", cx),
        "a double click zooms in"
    );
    press(&harness, "escape", cx);
    cx.run_until_parked();
    assert!(!shown(&harness, "transcript-lightbox", cx));
    assert!(shown(
        &harness,
        &format!("transcript-image-{SENT_ITEM}-0"),
        cx
    ));
}

#[gpui_kit::test]
fn a_click_around_the_open_image_closes_it_and_a_click_on_it_does_not(cx: &mut TestAppContext) {
    let harness = open_sent_image(cx);
    click(&harness, "transcript-lightbox-image", cx);
    assert!(shown(&harness, "transcript-lightbox", cx));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click_at(
            SharedString::from("transcript-lightbox-stage"),
            Point::new(px(8.), px(8.)),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!shown(&harness, "transcript-lightbox", cx));
}

#[gpui_kit::test]
fn download_saves_the_sent_image_where_the_viewer_picks(cx: &mut TestAppContext) {
    let harness = open_sent_image(cx);
    let target = harness._dir.path().join("saved.png");
    click(&harness, "transcript-lightbox-download", cx);
    assert!(cx.did_prompt_for_new_path());
    let picked = target.clone();
    cx.simulate_new_path_selection(move |_| Some(picked));
    settle(&harness, cx, |_, _| target.exists());
    let png = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/files/screenshot.png"),
    )
    .unwrap();
    settle(&harness, cx, |_, _| {
        std::fs::read(&target).is_ok_and(|saved| saved == png)
    });
    assert!(shown(&harness, "transcript-lightbox", cx));
}
