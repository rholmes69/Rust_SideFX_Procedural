# ProcForge roadmap

Ten enhancements, each grounded in the code as it is today (v0.1: 23 node types, cached cooker,
network editor, OpenGL viewport, OBJ/STL, undo/redo, AI Copilot with Ollama + OpenRouter).
Sizes: **S** about a day, **M** a few days, **L** a week or more.

## Already done (v0.1)

- Node network with display/bypass flags, Tab menu, wiring by drag, cook cache and error badges
- Generators, modifiers (Subdivide, PolyExtrude, Mountain, Twist...), Scatter / Copy to Points
- AI Copilot: streamed commands, instant rules, pictures via a vision model, one check-and-fix round,
  OpenRouter cost display, low-memory fallback to a smaller local model

---

## F1. Multi-view pictures to a procedural model (L)

Turn 1-9 photos or sketches of an object into an editable network, one subnetwork per part.

- Picture strip with a **view tag** per image (Front / Back / Left / Right / Top / Bottom / Iso / Detail)
  and a **scale** field ("the base is 40 cm wide") so the model gets real units.
- **Separate model per step**, each picked from local Ollama or OpenRouter: a *vision* model reads each
  view, a *planner* merges the views into a parts list, a *builder* writes the nodes.
- An editable **parts table** between planning and building: name, primitive approach, size, position,
  repeat count, colour. Edit, delete or add rows before anything is built.
- Each part is built as a named group of nodes (a Subnet once F6 exists) and merged into `OUT`.
- Builds on: `llm.rs` (`describe_image`, worker, per-request model), `copilot_ui.rs` (picture strip),
  `copilot.rs` (`apply`, `Batch`), F6 subnetworks.

## F2. Attributes and the geometry spreadsheet (M)

- Point and primitive attributes on `Geo`: `Cd` (colour), `N` (normal), `pscale`, `orient`, plus
  user float/vector attributes.
- Scatter writes `pscale`/`N`; Copy to Points uses `pscale` for size and `N`/`orient` to align copies.
- New **Attribute Randomize** and **Attribute Create** nodes.
- A **Spreadsheet** tab next to Parameters listing points / prims of the selected node with their
  attributes, sortable, with the selected row highlighted in the viewport.
- Builds on: `geo.rs` (`Prim::color` becomes the `Cd` attribute), `ops.rs`, `app/params.rs`.

## F3. Parameter expressions and channel references (M)

- Any number field can hold an expression: `sin($F*0.1)*2`, `$PT` inside per-point contexts,
  `ch("../box1/size.y") * 0.5`, `rand($PT)`.
- A small expression parser and evaluator (no new dependency) with clear error messages on the node.
- Expression fields show in a different colour; right-click on a field: *Copy reference* /
  *Paste relative reference*.
- The cooker hashes the evaluated values, so caching keeps working.
- Builds on: `nodes.rs` (parameter structs), `graph.rs` (`Cooker` hash), `app/params.rs`.

## F4. Timeline, animation and flipbook (M)

- A timeline bar under the viewport: frame range, play / stop / step, current frame `$F`.
- Keyframes on any parameter (right-click > *Set key*), linear / smooth interpolation, dope-sheet strip.
- Only nodes whose parameters depend on time re-cook during playback.
- **Flipbook**: render the frame range to a PNG sequence (and MP4 when ffmpeg is installed).
- The Copilot gets `set_key` and `set_frame_range` actions.
- Builds on: F3 expressions, `render.rs` (offscreen capture), `copilot.rs`.

## F5. Boolean, Bevel, Sweep and Revolve nodes (L)

- **Boolean**: union / subtract / intersect of two closed inputs (BSP CSG run on a worker thread with a
  large stack; port of the proven TinkerCad `csg.rs`).
- **PolyBevel**: chamfer or rounded edges with a segment count.
- **Sweep**: a profile curve along a path curve (Line / Circle / new **Curve** node with control points).
- **Revolve**: spin a profile around an axis (vases, wheels, bottles).
- Each node keeps output watertight where its inputs are; tests check volumes against formulas.
- Builds on: `geo.rs` (`fuse`, `is_closed_manifold`, `volume`), `ops.rs`, `prims.rs`.

## F6. Subnetworks and digital assets (L)

- Select nodes and *Collapse into Subnet*; double-click to dive in, a path bar to climb out.
- **Promote parameters**: drag a parameter onto the Subnet's interface; inner nodes reference it.
- Save a Subnet as a **digital asset** (`.pfasset`) in a user library; it appears in the Tab menu under
  *Assets* and updates everywhere when the asset is edited.
- The Copilot can create and use assets ("make this a reusable fence asset").
- Builds on: `graph.rs` (nested graphs), F3 channel references, `app/network.rs`.

## F7. Network editor productivity (M)

- Box select and Ctrl/Shift multi-select, move groups, Delete on a selection.
- Copy / paste / duplicate nodes (Ctrl+C / Ctrl+V / Alt+drag), keeping internal wires.
- Sticky notes, coloured network boxes, node colour override.
- **Layout** command (tidy the selected nodes into columns), wire insert by dropping a node on a wire.
- **Find node** (Ctrl+F) that jumps to and frames a node by name or type.
- Builds on: `app/network.rs`, `graph.rs`.

## F8. Copilot quality: routing, compact prompts, budget and benchmark (M)

- **Compact prompt mode** for CPU-only machines: a short node reference (types and parameter names only)
  and a smaller context, so a 4B model answers in tens of seconds instead of minutes.
- **Routing**: instant rules, then a fast model for small edits ("make it taller"), then the builder for
  new models; the route is shown in the chat.
- **Budget**: a per-session dollar limit for OpenRouter with a warning before an expensive request,
  and a running total in the panel.
- **Benchmark**: a fixed set of prompts run against any model, scoring cook success, node count and
  time; results saved as a table to compare models.
- Builds on: `llm.rs`, `copilot.rs` (`system_prompt`, `parse_simple`), `openrouter.rs` (`Usage`).

## F9. Autosave, crash recovery and recent files (S)

- Autosave every 2 minutes (and before risky operations) to `%APPDATA%\ProcForge\autosave\`.
- On start after a crash: *Recover unsaved network?* with a preview of the node count and time.
- Numbered backups next to the file on save (`name.bak1..bak5`).
- **Recent files** in the File menu; open by drag-and-drop of a `.procforge` file.
- Builds on: `document.rs` (atomic save), `settings.rs`.

## F10. MCP server: let external agents drive ProcForge (M)

- An optional local MCP server (stdio and HTTP on 127.0.0.1, off by default) exposing tools:
  `list_nodes`, `get_node`, `add_node`, `set_params`, `connect`, `cook` (stats and errors),
  `export_obj`, `screenshot`.
- Every tool call goes through the same `copilot::apply` path, so it's undoable and logged in the chat.
- A settings toggle with the port and a token; requests from other machines are refused.
- Builds on: `copilot.rs` (command language), `graph.rs`, `io.rs`.

---

## F11. Export for other 3D programs: colours, pieces and animation (M) - done

Lets ProcForge effects (fractures, debris, impacts) leave the app for shading, simulation and
rendering in Blender, Maya, Houdini or Unreal. Builds on `io::export_obj`, the timeline frame range
and the `piece` attribute from Voronoi Fracture.

- **Colours**: OBJ export writes a `.mtl` next to the `.obj`, with one material per polygon colour
  (named `pf_rrggbb`, the same in every file).
- **Pieces**: when the geometry has a `piece` attribute, each piece is its own OBJ object
  (`o piece_N`), so it imports as a separate mesh ready for rigid bodies.
- **Animation**: **File > Export OBJ sequence...** writes `<name>.<frame>.obj` for every frame of the
  frame range plus one shared `<name>.mtl`. Also `--export-obj-seq <dir>` on the command line and the
  `export_obj_sequence` MCP tool.
- **glTF**: **File > Export glTF (.glb)...**, `--export-glb <file> [--frame n]` and the `export_glb`
  MCP tool write one frame as a single `.glb` (pieces as objects at their centres, materials per
  colour, flat normals) for Rust Blender, Blender, Unreal and Godot (`src/gltf.rs`).
- Later: animated glTF (rigid piece transforms per frame) and Alembic (`.abc`) for one-file
  animation with changing topology.

---

## Suggested order

| # | Feature | Why here |
|---|---|---|
| 1 | **F9** Autosave and recovery | Small, self-contained, and protects work for everything that follows. |
| 2 | **F7** Network editor productivity | Cheap; multi-select and copy/paste are prerequisites for F6 (collapse a selection) and make testing every later node faster. |
| 3 | **F8** Copilot quality | Makes the Copilot usable on this machine (CPU-only, about 2 GB free RAM) via compact prompts, and the benchmark becomes the test harness for the Copilot changes in F4, F5, F6 and F1. |
| 4 | **F2** Attributes and spreadsheet | Foundation: expressions (`$PT`), Copy to Points alignment, and Boolean attribute transfer all need attributes. |
| 5 | **F3** Expressions and channel references | Needed by animation (F4) and by promoted parameters in subnetworks (F6). |
| 6 | **F4** Timeline and animation | High value once expressions exist; mostly UI and caching work. |
| 7 | **F5** Boolean, Bevel, Sweep, Revolve | Heavy geometry; independent of F4 but benefits from attributes (F2). Boolean needs the large-stack worker thread. |
| 8 | **F6** Subnetworks and assets | Needs multi-select (F7) and channel references (F3); a big structural change best done once the node set is stable. |
| 9 | **F10** MCP server | Reuses the command language; best after the feature set settles so the tool surface stays stable. |
| 10 | **F1** Multi-view pictures | The most complex AI feature; builds each part as a subnet (F6) and leans on routing and the benchmark (F8). |

## Machine limits that affect the plan

- **No usable GPU for AI** (integrated Radeon Vega 10, 2 GB) and about 2 GB of free RAM: local models
  run on the CPU and the current full prompt doesn't come back within 5 minutes. F8's compact mode is the
  local fix; until then, live Copilot tests need OpenRouter (a few cents per request at most).
- **F1 needs a vision model**: local ones (`qwen2.5vl:7b`, about 6 GB) won't fit here, so F1 will be
  tested with a cloud vision model, and that needs your OK on cost.
- **Builds**: low RAM means `cargo build -j 1`. A clean build takes 15-25 minutes; incremental builds
  1-2 minutes. Disk has about 9 GB free, enough for debug and release targets.
- **F4 MP4 export** needs ffmpeg on PATH (PNG sequences work without it).
