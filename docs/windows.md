# Windows

Windows is best-effort: the client builds from source and connects to an Omnigent server running in WSL or on a remote host. Running the server natively on Windows is not supported.

Prerequisites, on x64 Windows:

- Rust from [rustup](https://rustup.rs) with the MSVC host `x86_64-pc-windows-msvc`, then `rustup toolchain install` in this folder for the pinned Rust 1.100.
- Visual Studio 2022 Build Tools with the "Desktop development with C++" workload (the MSVC compiler and the Windows SDK).
- CMake.

Build and start it in PowerShell:

```powershell
cargo build --locked
$env:APP_DATA_DIR = ".data"; cargo run --locked
```

`just dev` works only where `just` can find a POSIX `sh`, such as the one Git for Windows installs: its recipes are `sh` command lines like `APP_DATA_DIR=.data cargo run`. Without `sh` on `PATH`, `just` stops with "could not find the shell `sh`". The binary is a console program, so started outside a terminal it can open an empty console window next to the app (seen on Windows Server 2022).

To try it against a server in WSL, start one there with `omnigent server --host 127.0.0.1 --port 6767`, then enter `http://127.0.0.1:6767` on the Connect page.

Windows status:

- Verified by the [Windows workflow](../.github/workflows/windows.yml) on GitHub's x64 Windows Server VMs with Rust 1.100.1 `x86_64-pc-windows-msvc`: on Windows Server 2022 (Visual Studio 2022 17.14, CMake 3.31) and Windows Server 2025 (Visual Studio 2026 18.12, CMake 4.5), `cargo build --locked`, `cargo fmt --check`, clippy with `-D warnings` and `cargo test --locked` pass. On Windows Server 2025 the built app, launched with its own data folder, connects through the Connect page to an Omnigent v0.24.0 server in WSL 1 (Ubuntu 24.04), shows the app shell for that server and saves it. The same connection also passed on Windows Server 2022, but the workflow no longer runs it there because that runner hangs after the WSL server starts.
- Observed on the Windows client: the console window above, and `just` needing `sh`.
- Unverified: signing in to an accounts or OIDC server, the browser sign-in, keeping a sign-in in the Windows Credential Manager, a server on a remote host, the tests that use `127.0.0.2` or `$BROWSER` (they run only on Linux), notifications, packaging and installers, ARM64, and Windows 10 and 11 desktop editions.

Terminal support is degraded on Omnigent servers hosted on Windows and can be unavailable without terminal wrappers. A smoke test against a server in WSL or on a remote host does not verify terminal support on a native Windows server.
