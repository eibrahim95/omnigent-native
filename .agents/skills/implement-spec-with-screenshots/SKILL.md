---
name: implement-spec-with-screenshots
description: Run /implement-spec on a spec issue, then put Design, Before and After screenshots of every screen and state the spec adds or changes into the final pull request. Use in this repo instead of /implement-spec. Pass the spec issue number.
disable-model-invocation: true
---
# implement-spec-with-screenshots

`/implement-spec` builds a spec on one integration branch and opens its PR. This skill runs it unchanged, with two additions: implementers record the screen states they touch, and before the PR is marked ready, the PR description gets a **Screenshots** section. Each state shows three images side by side:

- **Design:** the HTML prototype page for that screen and state.
- **Before:** the app on `main` (the merge base) in the same state.
- **After:** the app on the integration branch in the same state.

A screen the spec creates has no Before, so it shows Design and After only. A screen with no prototype page shows Before and After only, and its note says why.

## where things are

| path | what |
|---|---|
| `~/.agents/skills/implement-spec/SKILL.md` | the wrapped skill |
| `../artifacts/html-prototype/` | the prototype. `README.md` has the screen map and URL parameters; `assets/data.js` (`APP.screens`) lists every state slug |
| `scripts/capture_manifest.py` | captures every Before and After image the manifest lists, starting and stopping each shot's stub server |
| `scripts/compare_shots.py` | puts each Design next to its After with the changed pixels in red, and prints how much differs |
| `scripts/capture_app.py` | builds the app at any revision and screenshots it on a private headless sway (or, with `--display hyprland`, a hidden Hyprland workspace), driven by key steps |
| `scripts/stub_server.py` | a local HTTP server that puts the app in a state: replays `tests/fixtures/**/*.http`, hangs, resets or answers every path with one fixture |
| `scripts/attachment_urls.js` | run in the PR page: reads the `user-attachments` URLs GitHub inserted into the open description editor |
| `scripts/render_shots.py` | turns the manifest and the uploaded URLs into the PR's Screenshots section, spliced into the body, as text or as a script that fills the open editor |

Scripts live next to this file: `.agents/skills/implement-spec-with-screenshots/scripts/`. Run the Python ones with `python3 -I`. Prefix `gh` with the owner's token as `docs/agents/issue-tracker.md` says.

## Steps

### 0. Before any code: what "matches the design" needs

Spec #3 shipped a Connect screen that looked nothing like its design, and nobody noticed until the PR's screenshots. Three causes: the groundwork the screen needed (palette, logo) was missing, nobody compared app against design while building, and the orchestrator merged without looking. Steps 0, 1 and 2 prevent each.

1. **List the spec's screens and states** from the spec issue's screen table.
2. **Capture their Design images now**, as in step 2.2 below, into `<shots dir>`, so implementers have them from the start.
3. **Check the groundwork each screen needs** against AGENTS.md "Not built yet, needed to match" and "Open, ask the owner first": the palette, fonts, icons and brand marks the design shows.
   - Ask the owner now about anything that needs a decision. Use one AskUserQuestion with the design image path in the question.
   - For groundwork that is missing and decided, add a ticket that blocks the screen tickets, or put it in the first ticket. Never build a screen on GPUI Kit's default look and log it as a difference.
4. **Find code the spec replaces,** such as bootstrap examples or placeholders the new screens supersede. Their removal goes in a ticket.
5. **Title the PR as a Conventional Commits header** (`feat: …`), since the squash merge makes it the commit on `main`.

### 1. Run implement-spec

Invoke `implement-spec` with the spec issue number: through the Skill tool if it is listed, otherwise read `~/.agents/skills/implement-spec/SKILL.md` and follow it. Change two things:

- **Every implementer prompt for a ticket with a screen** also says:
  - "The design for your states is `<shots dir>/<id>__design__<theme>.png`. Match it:
    - positions and sizes within 2 px at the manifest size;
    - colours from the theme tokens;
    - copy word for word from the design.
  - Run `scripts/capture_app.py` on your branch for each state, then `scripts/compare_shots.py`, and read every `__compare__` image. Iterate until they match.
  - Every remaining difference needs one of three reasons: a spec scope decision, a GPUI limit named in DESIGN.md's GPUI mapping, or an owner decision. Anything else is a bug to fix, not a difference to log.
  - Report the compare images' paths."
- **Merge gate:** before merging a ticket with a screen, the orchestrator reads its `__compare__` images itself and checks each listed difference's reason. If one doesn't hold, send the ticket back; never merge on the implementer's word.
- **Every implementer prompt** also says: "For each screen and state this ticket adds or changes, add a shot entry (the `shots` format in step 2) to `<notes dir>/screens.json` with the steps that reach it in the app, and the stub server it needs. Check the recipe with `scripts/capture_app.py` on your branch."
- **The PR title is a Conventional Commits header**, such as `feat: connect to a local single-user server`, because the squash merge uses it as the commit on `main`. Never use the spec's bare title.
- **Stop before marking the PR ready.** implement-spec's step 8 marks the draft PR ready. Run step 2 here first, then mark it ready.

### 2. Screenshots

Do this after the code-review fixes are merged, on the final integration tip.

1. **Write the manifest** at `<shots dir>/manifest.json`. Start from the implementers' `screens.json` entries and the screen table in the spec issue, and drop duplicates:

   ```json
   {
     "pr": 149,
     "base": "<merge-base sha with origin/main>",
     "head": "<integration branch sha>",
     "size": "1440x900",
     "langs": ["en", "ar"],
     "themes": ["light", "dark"],
     "shots": [
       {
         "id": "connect-502",
         "title": "Connect to server: 502",
         "design": {"page": "screens/connect-and-sign-in/cs-s01.html", "state": "server-unreachable-502"},
         "before": false,
         "server": "47811 --all tests/fixtures/v0.24.0/synthetic_502_bad_gateway.http",
         "steps": ["key ctrl+a", "type http://127.0.0.1:47811", "key Return", "wait 2"],
         "note": "Optional. Why a column is missing, or what differs on purpose."
       }
     ]
   }
   ```

   - `before` is `true` only when the screen exists at `base` and the state can be reached there. Check by building `base` and looking at it, not by reading the diff. If the base needs other steps, add `"before_steps"`.
   - `design` is `false` when the prototype has no page for the screen, for example a placeholder. Say so in `note`.
   - A state reached at launch from saved data can add `"sql"` (statements run on the app's fresh database), `"env"` (`["NAME=value"]` on the app process, e.g. `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent` to make the OS keychain unavailable) and `"keychain"` (`{"service", "username", "secret"}`, stored with `secret-tool` before each capture and cleared after it). Use a dummy secret, never a real grant. A state that needs files chosen in the platform file chooser adds `"portal"` (`["tests/fixtures/files/a.txt", ...]`): `file_chooser_portal.py` serves a private D-Bus session whose file chooser answers at once with those files, so the app's own menu flow attaches them without a dialog (repo paths are read from the captured revision).
   - `server` is `"<port> <stub_server.py args>"`. Pick a port no one uses (check with `ss -ltn`). The stub server needs no `server` when nothing must answer, for example a refused port or a warning shown before any request.

2. **Capture Design** with the chrome-devtools MCP on the user's Chromium at 127.0.0.1:9222, never a new browser.
   - Open one tab with `new_page` (`isolatedContext: "omnishots"`), then for each theme call `emulate` with `viewport: "1440x900x1"` and `colorScheme: "<theme>"`. Pass both every time, because each `emulate` call replaces the last. The Electron setup pages follow the colour scheme, not `theme=`.
   - For each shot, `navigate_page` to `file://<artifacts>/html-prototype/<page>?state=<state>&theme=<theme>&shell=linux&subs=on&menubar=off&stepper=off&controls=off`. `stepper=off&controls=off` hide the prototype's own chrome.
   - `take_screenshot` with `filePath` under the repo's ignored `target/design-shots/`; the MCP refuses paths outside its workspace roots. Name each file `<id>__design__<theme>.png`, then move them into the shots dir.
   - `close_page` on the tab when done.

   If port 9222 is down, ask the user to open their Chromium.

3. **Capture Before and After** with `python3 -I scripts/capture_manifest.py <shots dir>/manifest.json`.
   - It runs `capture_app.py` once per shot, language and theme: After for every language, Before only for shots with `"before": true`, in the first language.
   - It starts each shot's stub server and stops it afterwards. Fixture paths are read from `head`.
   - Use `--only <id>` to recapture one shot.
   - The first build of a revision takes minutes; binaries are cached per commit.
   - In Arabic the text field is right to left, so arrow keys move the other way. Prefer `key ctrl+a` then `type`.
   - By default the app runs on a private headless sway with no output on any screen. With `--display hyprland` (a hidden special workspace, where `grim -T` hangs once the window stops redrawing) the script refuses to capture a window that lands on a visible workspace.
   - To try one recipe by hand, run `capture_app.py --rev <sha> --out x.png --step 'key ctrl+a' --step 'type http://127.0.0.1:47811' --step 'key Return' --step 'wait 2'` with `stub_server.py` running.

4. **Compare:** run `python3 -I scripts/compare_shots.py <shots dir>/manifest.json`, then read every `__compare__` image: Design, After, and the changed pixels in red.
   - The printed share only ranks the pairs to look at first. A white light theme hides layout shifts: spec #3's broken screen scored 0.9% light and 4.5% dark, and the fixed one about 0.4%.
   - A difference without one of the three reasons from step 1 goes back to an implementer before the PR is marked ready.
   - List every remaining difference, with its reason, in the PR.

   **Look at every PNG** with the Read tool before publishing. Recapture any image that shows the wrong state, a blank or half-drawn window, or a stray notification. Design, Before and After for one state must show the same state.

5. **Upload through the PR page.** The images never go into git: no branch, no commit, no `gh pr edit` for them. GitHub hosts them as `https://github.com/user-attachments/assets/...` once they are attached in the PR's description editor.
   - **Browser:** "Chromium (AI, Omnigent)", DevTools on 127.0.0.1:9223, signed in to GitHub as the repo owner. Its toggle is SUPER+ALT+O, and it runs hidden on `special:aiomni`. The other Chromium on 9222 is signed in to a GitHub account that cannot see this repo.
     - If 9223 is down, ask the user to start it from the launcher. If GitHub is signed out there, ask them to sign in.
     - Never fall back to a branch.
   - **What the login is for:** the browser's GitHub login is for attaching screenshots to a PR description and nothing else. No reading, commenting, reviewing, merging, settings or any other action through it; everything else goes through `gh`. Put this sentence word for word in any brief to a subagent that uploads.
   - **Steps,** with the `chrome-devtools` CLI. It runs only under mise's node 26.12.0, and every call needs the same `--sessionId`:

     ```sh
     SID=$(uuidgen); CD="mise exec node@26.12.0 -- chrome-devtools"
     $CD start --browserUrl http://127.0.0.1:9223 --sessionId $SID
     gh pr view <pr> --json body --jq .body > <shots dir>/body-before.md
     $CD new_page https://github.com/<owner>/<repo>/pull/<pr> --sessionId $SID
     $CD take_snapshot <pageId> --sessionId $SID   # <pageId> is the number new_page printed
     ```

     1. Click the description's **Edit description** button (`click <pageId> <uid>`). The editor opens with the body in a textarea.
     2. Find the editor's attach control in a fresh snapshot ("Paste, drop, or click to add files"). For each PNG the manifest uses, run `upload_file <pageId> <uid> <png>`, one at a time.
     3. After each upload, run `$CD evaluate_script --sourcePath <abs path>/attachment_urls.js --pageId <pageId> --sessionId $SID` until the new name appears (allow up to 40 s), so you never start the next upload before GitHub has finished the last. `evaluate_script` fails without `--pageId`, so check its output for "Script ran" before treating a missing name as a slow upload. GitHub inserts each upload as `<img ... alt="<file name>" src="https://github.com/user-attachments/assets/..." />`.
     4. Save the final `attachment_urls.js` output as `<shots dir>/urls.json`. It maps each file name to its URL and should have one entry per PNG.
     5. Write the new body: `python3 -I scripts/render_shots.py <shots dir>/manifest.json <shots dir>/urls.json --splice --js < <shots dir>/body-before.md > <shots dir>/set_body.js`, then `$CD evaluate_script --sourcePath <shots dir>/set_body.js --pageId <pageId> --sessionId $SID`; it returns the new length. Check the editor holds one `user-attachments` link per image and no `<img ` upload lines left, then click Save. Run every `gh` call from inside the repo checkout.
     6. Click **Save** in that editor (`click <pageId> <uid>` from a fresh snapshot).
     7. When done, `close_page` the tab you opened and run `$CD stop --sessionId $SID`.
   - The section sits between `<!-- screenshots:start -->` and `<!-- screenshots:end -->`, so a rerun (new uploads, new `urls.json`) replaces it.

6. **Check the result.**
   - `gh pr view <pr> --json body` contains the section, with one `user-attachments/assets` link per image and no `blob/` or `raw=true` links.
   - Reload the PR page in the 9223 browser, then run `evaluate_script` (with `--pageId`) on this function. It opens every `<details>`, loads every uploaded image eagerly, scrolls to the section, and returns `[images, broken]`. Expect `[<number of images>, 0]`:
     `async () => { document.querySelectorAll("details").forEach((d) => (d.open = true)); const imgs = [...document.querySelectorAll("img")].filter((i) => /user-attachments|private-user-images/.test(i.src + " " + (i.closest("a")?.href || ""))); imgs.forEach((i) => (i.loading = "eager")); await Promise.all(imgs.map((i) => i.complete ? 0 : new Promise((r) => { i.onload = i.onerror = r; setTimeout(r, 15000); }))); [...document.querySelectorAll("h2")].find((h) => h.textContent.trim() === "Screenshots")?.scrollIntoView(); return [imgs.length, imgs.filter((i) => i.naturalWidth === 0).length]; }` Then `$CD take_screenshot <pageId> --filePath <abs png> --sessionId $SID` and look at it.

### 3. Finish implement-spec

Mark the PR ready (implement-spec step 8) and clean up (step 9). In the final report, give the PR link and the number of shots per column.

## Rules

- "Matches the design" is checked with `compare_shots.py` and by reading the images. An implementer's report that it matches is not a check.
- Missing groundwork (palette, fonts, icons, marks) is settled in step 0, not discovered in the PR.
- Screenshots never land on the user's visible workspace. Use `capture_app.py` or the hidden-workspace method it uses.
- Images are attached through the PR page in the 9223 browser. They never go into a branch, a commit or the repo.
- Never fake a column: an image that cannot be captured stays out, and the shot's `note` says why.
- The 9223 browser's GitHub login is for attaching screenshots to a PR description and nothing else.
