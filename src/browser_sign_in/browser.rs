//! Opening the user's own browser at a server's sign-in page.

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Why the browser could not be opened, with the system's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserError(pub String);

/// Opens a URL in the user's browser. The call blocks until the browser has
/// taken the URL or refused it, or for [`LAUNCH_WAIT`] at most when the
/// launcher keeps running; run it in the background.
pub trait Browser: Send + Sync {
    fn open(&self, url: &str) -> Result<(), BrowserError>;
}

pub type SharedBrowser = Arc<dyn Browser>;

/// The system's default browser, through the platform's launchers
/// (`xdg-open` first on Linux). On Linux and the BSDs a set `$BROWSER`
/// is used instead: a `:`-separated list of commands, each given the URL
/// in place of `%s` or after its last word, tried in turn until one
/// succeeds.
pub struct SystemBrowser;

impl SystemBrowser {
    pub fn shared() -> SharedBrowser {
        Arc::new(Self)
    }
}

/// How long a launcher or `$BROWSER` command may run before it counts as
/// opened. A browser started by its own command keeps running until it is
/// closed, and so does `xdg-open` when it starts the browser itself.
const LAUNCH_WAIT: Duration = Duration::from_secs(3);

impl Browser for SystemBrowser {
    fn open(&self, url: &str) -> Result<(), BrowserError> {
        if cfg!(all(unix, not(target_os = "macos")))
            && let Some(commands) = std::env::var("BROWSER")
                .ok()
                .filter(|v| !v.trim().is_empty())
        {
            return open_with(&commands, url);
        }
        open::that_detached_with_timeout(url, LAUNCH_WAIT)
            .map_err(|error| BrowserError(error.to_string()))
    }
}

fn open_with(commands: &str, url: &str) -> Result<(), BrowserError> {
    let mut failure = BrowserError(String::new());
    for command in commands.split(':').filter(|c| !c.trim().is_empty()) {
        let mut words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();
        if words.iter().any(|word| word.contains("%s")) {
            for word in &mut words {
                *word = word.replace("%s", url);
            }
        } else {
            words.push(url.to_owned());
        }
        let started = Command::new(&words[0])
            .args(&words[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started.map_err(|error| error.to_string()).and_then(settle) {
            Ok(()) => return Ok(()),
            Err(error) => failure = BrowserError(format!("{}: {error}", words[0])),
        }
    }
    Err(failure)
}

/// Waits for a started browser command to exit for up to [`LAUNCH_WAIT`]: a
/// failed exit is a refusal, and a command still running has the URL.
fn settle(mut child: Child) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(status.to_string()),
            Ok(None) if started.elapsed() >= LAUNCH_WAIT => {
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => return Err(error.to_string()),
        }
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::{Browser as _, BrowserError, LAUNCH_WAIT, SystemBrowser, open_with};

    const CHILD: &str = "OMNIGENT_TEST_SYSTEM_BROWSER_URL";

    /// Runs [`system_browser_in_a_child`] in a fresh process whose only
    /// launcher is `xdg-open` running `script`, and returns how long the
    /// browser took to open and what it printed.
    fn open_with_launcher(script: &str) -> (Duration, String) {
        let bin = tempfile::TempDir::new().expect("temp dir");
        let launcher = bin.path().join("xdg-open");
        std::fs::write(&launcher, format!("#!/bin/sh\n{script}\n")).expect("write launcher");
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let started = Instant::now();
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "browser_sign_in::browser::tests::system_browser_in_a_child",
            ])
            .args(["--include-ignored", "--nocapture", "--test-threads=1"])
            .env_clear()
            .env("PATH", bin.path())
            .env(CHILD, "http://127.0.0.1:1/auth/login")
            .output()
            .expect("the test binary runs");
        (
            started.elapsed(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    #[test]
    #[ignore = "run by open_with_launcher in its own process"]
    fn system_browser_in_a_child() {
        let url = std::env::var(CHILD).expect("run by open_with_launcher");
        println!("opened: {:?}", SystemBrowser.open(&url));
    }

    #[test]
    fn a_launcher_that_waits_for_the_browser_to_close_counts_as_opened() {
        let (took, printed) = open_with_launcher("exec /bin/sleep 30");
        assert!(printed.contains("opened: Ok(())"), "{printed}");
        assert!(took < LAUNCH_WAIT + Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn a_launcher_that_fails_is_a_refusal() {
        let (_, printed) = open_with_launcher("exit 3");
        assert!(printed.contains("opened: Err(BrowserError("), "{printed}");
    }

    #[test]
    fn a_browser_command_that_succeeds_has_opened_the_url() {
        assert_eq!(open_with("true", "http://127.0.0.1:1/auth/login"), Ok(()));
    }

    #[test]
    fn a_browser_command_that_fails_is_a_refusal() {
        let Err(BrowserError(detail)) = open_with("false", "http://127.0.0.1:1/") else {
            panic!("false opened the browser");
        };
        assert!(detail.starts_with("false: "), "{detail}");
    }

    #[test]
    fn the_next_browser_command_is_tried_after_a_failure() {
        assert_eq!(open_with("false:/nonexistent/browser:true", "x"), Ok(()));
        assert!(open_with("/nonexistent/browser", "x").is_err());
    }

    #[test]
    fn the_url_replaces_a_placeholder_instead_of_being_appended() {
        assert_eq!(open_with("test %s = expected", "expected"), Ok(()));
        assert!(open_with("test %s = expected", "http://b/").is_err());
    }
}
