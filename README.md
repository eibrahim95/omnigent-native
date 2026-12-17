# Omnigent Native

An unofficial desktop client for [Omnigent v0.24.0](https://github.com/omnigent-ai/omnigent/tree/v0.24.0), built in Rust with [GPUI Kit](https://github.com/longbridge/gpui-kit). Start a coding session, follow the agent’s work, and review changes in a native window.

![A session showing Markdown notes and a table alongside projects in the dark theme](docs/screenshots/session.png)

## What you can do

- Connect to a server, sign in, and switch between saved servers.
- Start sessions, send follow-ups, and follow streaming responses.
- Find unread sessions and pending requests in the Inbox. Approve or reject requests from the transcript.
- Inspect file changes and switch to the agent terminal when the server provides one.
- Choose the system, light, or dark theme and use English or right-to-left Arabic.

<details>
<summary>New session in Arabic with the light theme</summary>

![New session with the project sidebar on the right and a draft prompt](docs/screenshots/new-session-ar.png)

</details>

The screenshots use sample sessions from development builds.

## Getting started

This client is under active development. Linux is the primary platform. [Windows](docs/windows.md) is best-effort, and macOS is experimental.

Look for packaged builds on [GitHub Releases](https://github.com/eibrahim95/omnigent-native/releases). Download the asset for your platform, not GitHub's source archive:

| Platform | Asset | Install |
|---|---|---|
| Linux x86_64 | `linux-x86_64.tar.gz` | Extract and run `./install.sh` inside the extracted folder. |
| Windows x64 | `windows-x86_64.zip` | Extract and run `omnigent_native.exe`. |
| macOS Apple Silicon | `macos-aarch64.dmg` | Open the disk image and drag Omnigent to Applications. |

Each release includes `SHA256SUMS`. Windows builds are unsigned. macOS builds are ad-hoc signed, not Developer ID signed or notarized. SmartScreen or Gatekeeper may block them.

You’ll need a separate Omnigent server. The client targets **v0.24.0**. If you already have that version installed, start a local server in a separate terminal.

```sh
omnigent server --host 127.0.0.1 --port 6767
```

### Build from source on Linux

```sh
git clone https://github.com/eibrahim95/omnigent-native.git
cd omnigent-native
```

1. Install Rust with [rustup](https://rustup.rs), then run `rustup toolchain install` in this folder to get the Rust 1.100 that `rust-toolchain.toml` pins.
2. Install [just](https://just.systems) and GPUI's native libraries:
   - Ubuntu 24.04:
     ```sh
     sudo apt install -y gcc g++ clang libfontconfig-dev libwayland-dev libwebkit2gtk-4.1-dev \
       libxkbcommon-x11-dev libx11-xcb-dev libssl-dev libzstd-dev vulkan-validationlayers libvulkan1
     ```
   - Arch: `sudo pacman -S --needed gcc clang fontconfig wayland libxkbcommon-x11 libx11 webkit2gtk-4.1 openssl zstd vulkan-icd-loader`
3. Run `just dev` in a Wayland or X11 session with a working Vulkan driver. The first build can take several minutes.
4. In **Connect to server**, enter `http://127.0.0.1:6767` or your server’s HTTPS URL. Sign in if prompted, then choose **New session**.

## Where the data lives

One SQLite file, `omnigent_native.sqlite3`, in:

- `APP_DATA_DIR` when it is set. `just dev` and `just migrate` set it to `.data/` in this folder.
- Otherwise the OS data folder for the app id `io.github.eibrahim95.omnigent_native`, for example `~/.local/share/io.github.eibrahim95.omnigent_native/` on Linux.

Migrations are compiled into the binary and applied at every start.

## Commands

| command | what it does |
|---|---|
| `just dev` | run the app with data in `.data/` |
| `just check` | formatting, clippy with warnings as errors, and every test, as CI runs them |
| `just test` | the tests only |
| `just migrate` | apply migrations to `.data/` |
| `just reset` | delete `.data/` |
| `just package` | build the Linux release tarball into `dist/` |

## Linux package

```sh
just package
tar -xzf dist/omnigent-native-*-linux-*.tar.gz
./omnigent-native-*/install.sh
```

`install.sh` copies the binary to `~/.local/bin` and the desktop entry and icon to `~/.local/share`. See [Releasing](docs/releasing.md) for the other packaging commands and the release process.

## Contributing

See the [contributor guide](CONTRIBUTING.md) for the development workflow, tests, and UI review. Please [report security issues privately](SECURITY.md).

## License and acknowledgements

Omnigent Native is an independent project. It is not affiliated with or endorsed by Databricks. The desktop window and launcher display **Omnigent**.

The project code is licensed under [Apache-2.0](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md) for Omnigent assets, GPUI Kit, Lucide icons, and Adwaita Sans. The Omnigent name and marks belong to Databricks.
