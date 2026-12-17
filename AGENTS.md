# AGENTS.md

Omnigent Native is a native desktop client for Omnigent, pinned to the Omnigent server **v0.24.0**. It is built in Rust on GPUI Kit, which runs on Zed's GPUI. On screen (window title, launcher, About) the app is called **Omnigent**, as the official app is; "Omnigent Native" is only the project and repo name.

## Keep researching the original Omnigent app

This app rebuilds what the official Omnigent web UI and Electron app do. For every feature you build or change:

- Research the matching functionality in the official Omnigent web UI and Electron app **at v0.24.0**: the source at [omnigent-ai/omnigent](https://github.com/omnigent-ai/omnigent) tag `v0.24.0` (commit `0814a5599d516862ab6e1bfd5e5c09a31f76c559`), and the running web UI against a local v0.24.0 server.
- The reverse-engineered PRD, `research/prd.md` in the planning folder next to this repo (the folder that also holds `spec/spec.md`), is the starting point, not the final word. Its `research/evidence.md` and `research/fixtures/` hold the evidence and wire captures behind it.
- Write what you learn back with evidence: add it to `research/prd.md` and log it in `research/evidence.md`. Tag each claim `[source]` (file and line at the tag), `[ran]` (the command and what it printed) or `[browser]` (a screenshot under `research/screens/`), and cite the finding in the spec issue or PR it changed.
- When the original and the PRD disagree, the original at v0.24.0 wins. Fix the PRD and say so in the PR.

## Match the official app

The app should look and behave like the official Omnigent Electron app at v0.24.0 (the Linux build is the main reference). Any difference needs a strong, written reason.

- **Layout and navigation:** copy the official app's. For example, the sidebar holds New session and Inbox, and servers are reached through the official profile menu and Settings, not through a "Servers" nav item.
- **Scope:** the spec decides what v1 contains. Leave out official features the spec places outside v1 (for example Automations). Add spec features the official app lacks, styled like the official app.
- **Logging differences:** list each difference in the PR with its reason: the spec story it serves, a GPUI limit from the prototype's `DESIGN.md` "GPUI mapping", or an owner decision.
- **Check it, don't assume it:** a screen is done only after a side-by-side capture of the app and the prototype at the same size, in light and dark, has been read and every difference has one of those three reasons. A difference with any other reason (missing groundwork, "close enough", invented copy) is a bug. `.agents/skills/implement-spec-with-screenshots/` has the capture and compare scripts. Use the design's copy word for word.
- **Visual reference:** the HTML prototype in `html-prototype/` in the planning folder ports the official v0.24.0 look screen by screen. It is a reference, not code: never copy its HTML, CSS or JS into the app.
  - `README.md`: the screen map and the states of each screen.
  - `DESIGN.md`: tokens, typography, and the "GPUI mapping", which says how GPUI Kit 0.12 builds each official visual and which visuals it cannot build, with the substitute for each.
  - `compare/<screen>.md`: the differences that remain and why.
  - `reference/`: the official captures and DOM dumps.
- **Not built yet, needed to match:**
  - Icons: the official app imports about 390 Lucide 1.57.0 icons, and GPUI Kit embeds only 101.
  - Fonts: the official UI weights are 450 for text and 500 for labels and buttons. GPUI on Linux cannot pick weights from a variable font (such as Adwaita Sans), so both draw at 400 until static instances are bundled.
- **Deliberate differences, by owner decision:**
  - The app ships several languages, starting with English and Arabic (right to left). The official app is English only.
- **Brand marks, approved by the owner on 2026-12-10:** use the official Omnigent marks where the official app shows them. So far that is the connect-screen logo on the Connect page, light and dark, copied unchanged from `web/platform-assets/logos/` at v0.24.0 into `assets/brand/`; the Omnigent wordmark at the top of the sidebar (`assets/brand/omnigent-wordmark.svg`, copied unchanged from `web/src/assets/`); and Otto, the mascot above the landing heading (`assets/brand/otto.svg`, the official `OttoIcon.tsx` drawing written out as an SVG file, shapes and colours unchanged); and the dark main pane's centre glow (`assets/brand/omnigent-center-glow.png`, the official `web/src/assets/omnigent-center-glow.svg` rasterised by librsvg 2.63.4 at 1120 by 900, because GPUI cannot draw its SVG filter and radial gradient). The marks belong to Databricks, and Apache-2.0 (section 6) grants no trademark rights; using them rests on the owner's decision, not on the licence.
- **Colours:** `themes/omnigent.json` holds the official palettes as GPUI Kit themes, and `src/theme.rs` applies them. The Connect page uses the Electron setup page's tokens (`electron/setup/index.html`), everything after it the web UI's default palette (`themePalettes.generated.css`), as in the official app. Add or change a colour there, never in a view.

## Stack

| part | role |
|---|---|
| Rust 1.100, edition 2024 | pinned in `rust-toolchain.toml` with rustfmt and clippy |
| GPUI Kit `=1.0.0` (`gpui-kit`) | the only UI dependency: GPUI (`gpui_kit::*`), components (`gpui_kit::component`), default Lucide icons (`gpui_kit::assets`) |
| GPUI Kit `test-support` (dev only) | headless UI tests: `#[gpui_kit::test]`, `TestAppContext`, `gpui_kit::test::TestWindowExt` |
| rusqlite 0.43 (`bundled`) + rusqlite_migration 2.9 | one SQLite file in the data folder; SQL migrations embedded in the binary |
| directories 6 | the OS data folder for the app id |
| ureq 3.6 (`rustls` with aws-lc-rs, `platform-verifier`) + url 2.5 + serde_json 1 | the blocking server API client in `src/server/`, called inside `cx.background_spawn`, or on a dedicated thread for the exceptions in Rules |
| rust-i18n 4.2 + sys-locale 0.3 | one strings file per language in `locales/` (`en.yml`, `ar.yml`); OS language as the starting locale |
| just | the commands below |

## Commands

| command | what it does |
|---|---|
| `just dev` | run the app with `APP_DATA_DIR=.data` |
| `just check` | `cargo fmt --check`, clippy with `-D warnings`, `cargo test --locked` (CI runs exactly this) |
| `just test` | tests only |
| `just fmt` | format |
| `just migrate` | apply migrations to `.data/` |
| `just reset` | delete `.data/` |
| `just package` | Linux release tarball in `dist/` |

Zed tasks in `.zed/tasks.json` run `dev`, `test` and `check`, each in its own terminal.

## Layout

```
src/main.rs           collects the arguments and calls omnigent_native::run
src/lib.rs            commands (--version, migrate) and startup order
src/app.rs            main window, the menu bar strip, About Omnigent, sidebar frame (header, New session, Inbox, account footer), Settings and switching servers, landing, keybindings
src/profile_menu.rs   the account footer: the profile menu (Settings, saved servers, Connect to new server…) and the Settings / Home gear
src/menu_bar/         the application menu bar: mod.rs (menus, items, enabled rules, Linux accelerators), view.rs (MenuBar, the strip and its menus)
src/menu.rs           the official dropdown menu look (surface, row highlight, separator, outside-click backdrop) for menus the app draws itself
src/db.rs             data folder, connections (WAL, foreign keys, busy timeout), embedded migrations
src/l10n.rs           the language registry (LANGUAGES), starting locale, direction-aware layout helpers
src/settings.rs       stored theme (System, Light or Dark) and language; src/settings/store.rs reads and writes them; src/settings/view.rs is Settings (Appearance, Servers)
src/theme.rs          applies the official palettes in themes/omnigent.json (Connect page or app shell, light or dark)
src/assets.rs         bundled files (assets/brand/) on top of GPUI Kit's icons
src/connect/          Connect to server: model.rs (entry rules), store.rs (saved server), view.rs (ConnectPage)
src/sessions/         session list: model.rs (grouping and order rules), source.rs (reads through the server or sign-in), store.rs (open project folders), view.rs (SessionSidebar)
src/server/           the v0.24.0 server API client (blocking, no GPUI), ServerUrl and SessionsQuery
migrations/           numbered SQL files, applied in order
locales/<code>.yml    every user-facing string, one file per language; GPUI Kit overrides under gpui_component
tests/                store, startup and headless UI tests; tests/fixtures/v0.24.0 holds wire captures served by tests/support
packaging/linux/      desktop entry, icon, installer and notices for the tarball
.agents/skills/       agent skills (linked from .claude/skills)
```

One folder per feature under `src/` (model, store, view); `src/connect/` is the reference to copy. Name pages and files for what they are to the user, never for a UI mechanism, and never numbered.

## GPUI Kit skills

Read these before writing GPUI code. They are vendored at the pinned release, so they match the API this app compiles against:

- `.agents/skills/gpui-kit/` (Coding Guides, components, GPUI mechanics, testing)
- `.agents/skills/gpui-kit-design-guides/` (layout, hierarchy, copy, interaction states)

## Rules

- Add and remove crates only with `cargo add <crate>@<version>` and `cargo remove`; never edit `[dependencies]` by hand. `gpui-kit` stays pinned with `=`, is the only GPUI crate (never add `gpui`, `gpui-pre` or `gpui-component`), and is upgraded one release at a time in its own commit, with the vendored skills replaced from the same tag.
- Change the schema only by adding a new numbered file in `migrations/`. Never edit an applied migration: progress is tracked by position in `user_version`, so an edited file is skipped on existing databases.
- Server calls run inside `cx.background_spawn`. The exceptions are long-lived streams, the approval verdict and the create: a session's event stream (`transcript::source::follow`), the session-updates socket (`sessions::live`), an approval's resolve POST (`transcript::approval::Sends`) and New session's create POST (`new_session::Creating`) each run on a named `std::thread` that sends its results over a channel. The page takes them on a timer (`STREAM_POLL`, `LIVE_POLL`); the thread never wakes it, because GPUI's test scheduler treats a wake from a thread of its own making as non-determinism. ureq blocks, so a stream on the background executor would hold one of its threads for the stream's whole life. Dropping a stream's handle (`Follow`, `LiveUpdates`) ends its thread.
- Database work lives only in `store` modules, runs inside `cx.background_spawn` on owned data, and never happens in `render`. `rusqlite` is named only in `src/db.rs` and `store` modules.
- Every user-facing string goes through `t!` and has a value in every `locales/<code>.yml`. Never branch on a specific language in code. Right to left is one global setting: `Language::apply` sets GPUI Kit's `LayoutDirection` global, and every kit component (sidebar, title bar, menus, inputs) mirrors from it. Lay out the app's own elements with direction-aware helpers only: `l10n::row(cx)`, `l10n::align_start`, `l10n::forward_icon` / `back_icon`, and GPUI Kit's `LogicalStyledExt` (`ps`/`pe`, `ms`/`me`, `border_s`/`border_e`, `text_start`, `flex_row_dir`). Never use physical sides (`pl`, `left`, `flex_row_reverse`, `Side::Right`) to mirror by hand; `Side::Left` on the sidebar means the start edge. For each language GPUI Kit does not translate itself, add values under `gpui_component` for every GPUI Kit string the app shows, and list new ones in `COMPONENT_KEYS` in `src/l10n.rs`.
- The theme is System (the default, follows the OS), Light or Dark, as in the official app.
- Colours come only from `cx.theme()`; no hex literals in views. Controls come only from `gpui_kit::component`; never hand-roll one it ships.
- Retained state (inputs, subscriptions, tasks) lives in entity fields, created once in the constructor, never in `render`. Keep subscriptions in a `_subscriptions` field; a dropped `Subscription` stops events silently.
- Tests find controls by `ElementId`, use real SQLite files in a `tempfile::TempDir`, never open a real window and never touch the OS data folder.
- After UI changes, run the app and look at it: minimum and large window size, light and dark, `en` and `ar`.
- No comments that narrate the code. Conventional Commits with no trailers. Run `just check` before each commit.
- PR titles are Conventional Commits headers too (`feat: …`, `fix: …`, `docs: …`), because a squash merge turns the title into the commit on `main`. Name the user-facing outcome, not the ticket.

## Add a language

1. Copy `locales/en.yml` to `locales/<code>.yml` (a BCP 47 tag such as `fr` or `pt-BR`) and translate every value.
2. Add one row to `LANGUAGES` in `src/l10n.rs`: `Language::new("<code>", "<its name in that language>", Direction::Ltr)`, or `Direction::Rtl`.
3. GPUI Kit 1.0 translates its own strings only for `ar`, `da`, `en`, `es`, `fr`, `ja`, `pt-BR`, `ru`, `uk`, `zh-CN`, `zh-HK` and `zh-TW`. For any other language, add a `gpui_component:` block like the one in `ar.yml`.
4. Run `just check`. The l10n tests fail on a missing or extra key, a file with no registry row, a duplicate code, or a missing GPUI Kit string. The language menu lists the new language with no other change.
5. Run the app in the new language at the minimum and a large window size, in light and dark.

## Known limits

- GPUI 0.3.15 breaks wrapped Arabic paragraphs after their first letter. Keep Arabic strings short enough to fit on one line until GPUI fixes bidi wrapping.
- On Linux, cosmic-text drops the digits that open a right-to-left line (`"3.5 ث"` draws `ث`). Start such a value with `\u200F`; the l10n tests reject a right-to-left value that opens with a placeholder.
- `KeyBinding::new` does not resolve `secondary-`; pick `cmd-` or `ctrl-` per platform at compile time.
- Only GPUI Kit's 101 default icons are embedded, plus the Lucide icons listed in `icon_assets!` in `src/assets.rs`. Using another Lucide icon means adding it there and drawing it with `sessions::lucide(name)`.

## Agent skills

### Issue tracker

GitHub Issues on `eibrahim95/omnigent-native`, run `gh` as the `eibrahim95` account. Add every new issue to the GitHub Project **Omnigent Native** (project 3). See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

### Implementing a spec

Run `/implement-spec-with-screenshots <spec issue>` instead of `/implement-spec`. It runs `/implement-spec`, then adds Design, Before and After screenshots of every screen state the spec touches to the PR. See `.agents/skills/implement-spec-with-screenshots/SKILL.md`.
