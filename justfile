default:
    @just --list

# Start the app with its data in .data/
dev:
    APP_DATA_DIR=.data cargo run

fmt:
    cargo fmt

# Formatting, lints and tests, as CI runs them
check:
    cargo fmt --check
    cargo clippy --all-targets --locked -- -D warnings
    cargo test --locked

test:
    cargo test --locked

# Apply migrations to .data/
migrate:
    APP_DATA_DIR=.data cargo run --quiet -- migrate

# Delete the development data in .data/
reset:
    @echo "Deleting $(pwd)/.data"
    rm -rf .data

# Build the Linux release tarball into dist/
package:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release --locked
    version=$(cargo pkgid | sed 's/.*[#@]//')
    arch=$(uname -m)
    name="omnigent-native-${version}"
    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    mkdir -p "$stage/$name" dist
    cp target/release/omnigent_native "$stage/$name/"
    reported=$("$stage/$name/omnigent_native" --version)
    test "$reported" = "omnigent_native $version"
    cp packaging/linux/* "$stage/$name/"
    cp LICENSE THIRD_PARTY_NOTICES.md "$stage/$name/"
    cp assets/fonts/adwaita-sans/LICENSE "$stage/$name/LICENSE-ADWAITA-SANS"
    tar -C "$stage" -czf "dist/${name}-linux-${arch}.tar.gz" "$name"
    echo "dist/${name}-linux-${arch}.tar.gz"
