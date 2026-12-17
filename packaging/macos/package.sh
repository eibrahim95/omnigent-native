#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

if ! grep -qx 'host: aarch64-apple-darwin' <<< "$(rustc -vV)"; then
    echo "Expected an Apple Silicon macOS toolchain" >&2
    exit 1
fi
cargo build --release --locked
version=$(cargo pkgid | sed 's/.*[#@]//')
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/Omnigent.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" dist
cp target/release/omnigent_native "$contents/MacOS/"
cp LICENSE THIRD_PARTY_NOTICES.md packaging/linux/LICENSE-* "$contents/Resources/"
cp assets/fonts/adwaita-sans/LICENSE "$contents/Resources/LICENSE-ADWAITA-SANS"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
reported=$("$contents/MacOS/omnigent_native" --version)
test "$reported" = "omnigent_native $version"

ln -s /Applications "$stage/Applications"
archive="dist/omnigent-native-$version-macos-aarch64.dmg"
hdiutil create -ov -volname Omnigent -srcfolder "$stage" -format UDZO "$archive"
hdiutil verify "$archive"
