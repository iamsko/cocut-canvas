# CoCut Canvas

Standalone still-image, vector illustration, and RAW develop studio built in pure Rust (`#![forbid(unsafe_code)]`) on `egui 0.37` and `wgpu`.

## Included Studios

- **Photo** (`photocraft-ui-egui` / `PhotoHost`) — layered raster editing, masks, adjustments, brushes, and GPU canvas rendering.
- **Illustration** (`vectorcraft-ui-egui` / `VectorHost`) — vector paths, artboards, typography, tracing, and SVG/PDF export.
- **Develop RAW** (`lightcraft-ui-egui` / `LightHost`) — non-destructive RAW catalog, tone/color grading, local masks, and presets.
- **Still Tools Drawer** — built-in collapsible side drawer for **TypeForge**, **Layout & Deck**, **CreatorPack**, **AssetVault**, and **Whiteboard**.

## Workspace Features

- **Lazy studio initialization** — unused tabs consume zero canvas RAM or GPU memory until opened.
- **Split View** — toggle side-by-side rendering of any two studios with a draggable `4 px` divider.
- **Quiet-Luxury Obsidian shell** — `42 px` `#0E1014` header bar, `#20242E` hairline borders, `#3B82F6` cobalt active indicators, and live Dark / Light theme sync across all instantiated hosts.
- **Built-in MCP server** — JSON-RPC 2.0 over stdio for AI-driven inspection and command dispatch.

## Sister Apps

- **CoCut Video** — non-linear video editing, audio, and motion graphics.
- **CoCut 3D** — 3D modeling, sculpting, and scene rendering.

## Build & Run

```bash
cargo build --release -p cocut-canvas
cargo run -p cocut-canvas
```

For size-optimized release builds with full hot-path speed:

```bash
cargo build --profile featherweight -p cocut-canvas
```

## MCP Server

Launch the dependency-free stdio MCP server with either `mcp` or `--mcp`:

```json
{
  "mcpServers": {
    "cocut-canvas": {
      "command": "CoCut-Canvas",
      "args": ["--mcp"]
    }
  }
}
```

### Exposed Tools

| Tool | Purpose |
| --- | --- |
| `canvas_status` | Return active app version, studios, and command counts |
| `photo_execute` | Execute a Photo engine command (`id`, `params`) |
| `photo_commands` | List all Photo engine commands |
| `vector_execute` | Execute a Vector engine command (`id`, `params`) |
| `vector_commands` | List all Vector engine commands |
| `light_execute` | Execute a Develop RAW engine command (`id`, `params`) |
| `light_commands` | List all Develop RAW engine commands |
| `still_studio_run` | Run a command on `typeforge`, `layoutdeck`, `creatorpack`, `assetvault`, or `whiteboard` |

## Legal & Security

- [ATTRIBUTION.md](ATTRIBUTION.md)
- [DISCLAIMER.md](DISCLAIMER.md)
- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)
- [NOTICE](NOTICE)
- [SECURITY.md](SECURITY.md)
