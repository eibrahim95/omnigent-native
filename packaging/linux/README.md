# Omnigent Native for Linux

A native desktop client for Omnigent.

## Install

```sh
./install.sh
```

This copies `omnigent_native` to `~/.local/bin`, the desktop entry to
`~/.local/share/applications` and the icon to
`~/.local/share/icons/hicolor/scalable/apps`. To remove it, delete those three files.

To run it without installing, start `./omnigent_native` from this folder.

## Requirements

A Wayland or X11 session with a working Vulkan driver, plus fontconfig,
libxkbcommon-x11 and libwayland-client from your distribution.

## Data

The app keeps its database in `~/.local/share/io.github.eibrahim95.omnigent_native/`.
Set `APP_DATA_DIR` to use another folder.

## Licenses

Omnigent Native is an independent client licensed under Apache-2.0 (LICENSE).
See THIRD_PARTY_NOTICES.md for the Omnigent assets, Lucide icons and the
Adwaita Sans weights embedded in the Linux binary. Their license texts are
included as LICENSE-OMNIGENT, LICENSE-LUCIDE and LICENSE-ADWAITA-SANS.
