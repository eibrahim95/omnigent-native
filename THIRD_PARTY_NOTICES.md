# Third-party notices

## Omnigent

Copyright 2026 Databricks, Inc. The reference version is
[Omnigent v0.24.0](https://github.com/omnigent-ai/omnigent/tree/v0.24.0)
under Apache-2.0. The license text is in `packaging/linux/LICENSE-OMNIGENT`
in the source tree and `LICENSE-OMNIGENT` in the Linux archive.

The client uses Omnigent interface assets, including the connection logos,
wordmark, agent bundle icon, Otto, and background glow. Otto was converted
from the upstream component to SVG. The glow was rasterized from SVG to PNG.
The palettes are adapted from the upstream setup page and web UI.

Omnigent and its marks belong to Databricks. The Apache license does not
grant general trademark rights. This client is independently maintained.

## GPUI Kit

[GPUI Kit 1.0.0](https://github.com/longbridge/gpui-kit/tree/v1.0.0) is
licensed under Apache-2.0 (see `LICENSE`). The source tree includes its
coding and design guides in `.agents/skills/gpui-kit` and
`.agents/skills/gpui-kit-design-guides`.

## Lucide

The client uses [Lucide](https://lucide.dev/) icons through GPUI Kit
and additional SVG files. The ISC and MIT notices for Lucide and Feather
are in `packaging/linux/LICENSE-LUCIDE` in the source tree and
`LICENSE-LUCIDE` in the Linux archive.

## Adwaita Sans

The Linux binary embeds static SemiBold and Bold instances of Adwaita Sans.
The copyright notices and SIL Open Font License 1.1 are in
`assets/fonts/adwaita-sans/LICENSE` in the source tree and
`LICENSE-ADWAITA-SANS` in the Linux archive.

## Rust dependencies

The locked dependency versions are listed in `Cargo.lock`. Run
`cargo tree --locked --edges normal` to inspect the runtime dependencies
for your platform. Each dependency retains its own license.
