# CoCut Layout & Deck (`cocut-layoutdeck`)

Multi-page print publishing, magazine & brand guidelines layout, and interactive presentation deck studio for CoCut.

## Open-Source & Architecture Inspirations

Before implementing `cocut-layoutdeck`, we surveyed permissive (MIT / Apache-2.0) Rust and open-source layout, print preflight, PDF serialization, and shared-element slide transition architectures:

1. **Typst (Apache-2.0, Rust)** — Declarative, deterministic multi-page pagination and fast incremental text layout. Inspired our clean separation between document state (`document.rs`), deterministic multi-frame text reflow (`text_flow.rs`), and headless rendering/serialization.
2. **Krilla (Apache-2.0, Rust)** — High-level Rust vector PDF generation targeting strict print and archival standards (PDF 1.4+, MediaBox/TrimBox/BleedBox, vector paths, typography). Because `cocut-layoutdeck` must remain zero-conflict and ultra-lightweight across all workspace profiles, we implemented a clean, dependency-free pure-Rust **PDF 1.4 vector writer** (`preflight_pdf.rs`) with exact `xref` byte offsets, `MediaBox` / `TrimBox` / `BleedBox`, crop marks, vector Bezier shapes, tables, charts, and text streams.
3. **Scribus (Open-Source DTP)** — Classic desktop publishing workflow concepts: inherited **Master Pages** with dynamic page numbering (`{page}/{total}`), threaded multi-column `TextFrame` overflow indicators, bleed/trim safety guides, and pre-press **Preflight** checks (missing fonts, text overflow, image effective DPI < 300, trim safety, CMYK total ink coverage).
4. **Motion `layoutId` (MIT) & W3C View Transitions / FLIP Technique** — Shared-element object matching across consecutive slides by stable ID or semantic tag, computing smooth cubic-eased bounding-box, rotation, opacity, and fill-color interpolation (`magic_move.rs`) for presentation morphs and video export.

## Modules

- `src/document.rs` — Multi-page document model, Print & Deck presets (A4, Letter, Magazine Spread, Poster A3, 16:9, 9:16), Master Pages with dynamic `{page}` / `{total}` / `{title}` tokens, z-ordered frames (`TextFrame`, `ImageFrame`, `ShapeFrame`, `TableFrame`, `ChartFrame`), and reusable Paragraph/Character Styles.
- `src/text_flow.rs` — Balanced greedy/Knuth-inspired word wrapping and O(N) multi-column threaded story reflow across linked frames and pages with exact overflow reporting.
- `src/magic_move.rs` — Semantic-tag and ID object matching between slides, cubic-eased morph interpolation, and a zero-per-pixel-allocation pure-Rust RGBA software frame renderer with low-spec preview capping.
- `src/preflight_pdf.rs` — Pre-press preflight auditor (missing fonts, text overflow, effective image DPI < 300, bleed/trim safety margins, CMYK total ink coverage > 300%) + pure-Rust vector **PDF 1.4** writer (optional crop marks & bleed box) + standalone **SVG** exporter.
- `src/video_bridge.rs` — 1-click "Turn Deck into Narrated Video" compiler emitting timed slide segments, Magic Move transition segments, speaker-note voiceover cues, and auto-chunked captions JSON directly consumable by CoCut's Edit studio.
- `src/ui.rs` — Pro minimalist Dark Studio `egui` workspace (filmstrip thumbnails, Master Page switcher, canvas with bleed/margin/column guides, Typography/Masters/Preflight/Deck inspector, Presentation Player, Export PDF & Turn into Video controls).
- `src/commands.rs` — Structured JSON command dispatcher and sidecar studio API.

## Command IDs

- `layout.newDocument`
- `layout.applyMaster`
- `layout.flowTextStory`
- `layout.addSlide`
- `layout.renderMagicMove`
- `layout.runPreflight`
- `layout.exportPdf`
- `layout.exportVideoTimelinePlan`
- `layout.exportSvg`
