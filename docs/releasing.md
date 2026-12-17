# Releasing Omnigent Native

The [Release workflow](../.github/workflows/release.yml) uses the repository's `GITHUB_TOKEN`. Under **Settings → Actions → General → Workflow permissions**, allow GitHub Actions to create pull requests. No personal access token is needed for publishing.

1. Merge Conventional Commits into `main`. Release Please maintains a release PR with the changelog, Cargo versions and `.release-please-manifest.json`. The initial `0.0.0` means there is no previous release; the Rust strategy starts at `0.1.0`. The client version is independent of the server version.
2. Review the version, release notes and checks before merging. If the bot PR has no CI runs, close and reopen it as a maintainer to trigger `pull_request` checks. To test the packages before publishing, choose **Actions → Release → Run workflow** and select the branch. Manual runs only produce downloadable workflow artifacts and print the checksums.
3. Squash merge the release PR using its generated title and body. Release Please creates a draft. The workflow builds the draft's exact commit on three native runners, checks `--version`, and verifies that package filenames match the tag. It uploads all three packages and `SHA256SUMS` to the draft, then publishes it.

For a transient failure, **Re-run failed jobs** on the original release run, not the entire workflow. This reuses the draft and the successful jobs. If the code needs fixing, leave the broken draft unpublished and release the fix as a new version. Don't move a published tag.

## Build a package locally

Run from the repository root on the matching host with the pinned Rust toolchain. Each command builds with `cargo build --release --locked` and writes to `dist/`.

| Host | Command | Output |
|---|---|---|
| [Linux](../README.md#build-from-source-on-linux) | `just package` | Tarball with installer |
| [Windows x64](windows.md), PowerShell 7.3+ | `./packaging/windows/package.ps1` | Portable ZIP |
| Apple Silicon Mac with Xcode | `bash packaging/macos/package.sh` | DMG with an ad-hoc signed `Omnigent.app` |

## How two Rust projects package binaries

- **[ripgrep 15.1.0](https://github.com/BurntSushi/ripgrep/blob/15.1.0/.github/workflows/release.yml#L202-L285)** bundles `rg`, documentation and licenses under `ripgrep-<version>-<Rust target>`. It creates a ZIP on Windows or a `.tar.gz` on Unix, then uploads the archive and a separate `.sha256` file together with `gh release upload`.
- **[Alacritty v0.15.1](https://github.com/alacritty/alacritty/blob/v0.15.1/.github/workflows/release.yml#L24-L91)** builds a universal macOS DMG and offers Windows users a portable EXE or an MSI installer. Its [release assets](https://github.com/alacritty/alacritty/releases/tag/v0.15.1) include the Linux desktop entry and icon separately, but no Linux binary.

## Attaching assets with release-please

The [official action example](https://github.com/googleapis/release-please-action#attaching-files-to-the-github-release) gates the upload on `steps.release.outputs.release_created`, sets `GITHUB_TOKEN` from `secrets.GITHUB_TOKEN`, and runs `gh release upload ${{ steps.release.outputs.tag_name }}` followed by the asset paths. Gate packaging on the same output so ordinary pushes skip the build.

With the [default `GITHUB_TOKEN`](https://github.com/googleapis/release-please-action/blob/main/README.md#L106-L128), creating a tag or release does not trigger a separate release workflow. Use a later step or dependent job with `contents: write` instead.
