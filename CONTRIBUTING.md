# Contributing to Omnigent Native

Bug reports, translations, and focused pull requests are welcome. For a new
feature or a change to the interaction design, open an issue first so we can
agree on scope and compare it with Omnigent v0.24.0.

## Report a bug

Search [existing issues](https://github.com/eibrahim95/omnigent-native/issues)
first. Include the client commit, server version, operating system, steps to
reproduce, and expected and actual behavior. For display problems, include
your language, theme, and window size. Use sample data in screenshots and
remove credentials, private prompts, and filesystem paths from logs.
Follow [SECURITY.md](SECURITY.md) for vulnerabilities.

## Make a change

1. Fork the repository, clone your fork, and create a branch from `main`.
2. Follow the [Linux setup](README.md#build-from-source-on-linux) or
   [Windows guide](docs/windows.md). Use `just dev` for a separate development
   database in `.data/`. Use a disposable server for manual tests.
3. Keep the change focused. Add a regression test for a fix. Tests use local
   fixtures, temporary databases, and headless GPUI windows. Never commit
   live credentials or captures of personal sessions.
4. Run `just fmt` and `just check` before committing. The latter runs
   formatting checks, Clippy, and the locked test suite. On Windows without
   a POSIX shell, run the individual commands in the [justfile](justfile).
5. Use a [Conventional Commits](https://www.conventionalcommits.org/) title
   for both your commit and pull request, for example
   `fix: preserve the selected session after reconnecting`. Link the issue,
   describe the user-visible change, and list the checks you ran.

## UI and translation changes

Compare behavior and copy with the [upstream v0.24.0 source](https://github.com/omnigent-ai/omnigent/tree/v0.24.0).
Include before and after screenshots at matching sizes for UI changes.
Check small and large windows, light and dark themes, and English and Arabic.
Explain any differences from upstream. If a referenced design or fixture
is unavailable, ask for a sanitized example in the issue.

Keep visible strings in the locale files, use direction-aware layout, and
use theme colors. For a new language, follow the [language checklist](AGENTS.md#add-a-language).
The [project conventions](AGENTS.md) also cover dependency changes,
database migrations, and how the UI handles blocking work.
