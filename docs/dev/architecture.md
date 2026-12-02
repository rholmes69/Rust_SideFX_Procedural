# Architecture

ProcForge is a single Rust binary built on `eframe`/`egui` 0.31 with the **glow** (OpenGL)
renderer. The 3D viewport is drawn inside an egui paint callback (`egui_glow::CallbackFn`).
There's no async runtime: background work runs on plain threads that talk to the UI over
`std::sync::mpsc` channels.

## Module map

### Core (no UI)

| Module | Responsibility |
|---|---|
| [`src/geo.rs`](../../src/geo.rs) | `Geo`: points, polygon/polyline primitives with colours, point attributes (`BTreeMap<String, AttrData>`), normals, volume, fuse. Y is up; closed polygons wind counter-clockwise seen from outside. |
| [`src/prims.rs`](../../src/prims.rs) | Generators: box, sphere, tube, torus, grid, circle, line. Closed shapes come out watertight. |
| [`src/ops.rs`](../../src/ops.rs) | Modify/Copy operators: subdivide, extrude, mountain, twist, scatter, copy-to-points, attribute ops, point expressions |
| [`src/shape_ops.rs`](../../src/shape_ops.rs) | PolyBevel, Sweep (parallel transport frames), Revolve, Curve |
| [`src/csg.rs`](../../src/csg.rs) | BSP-tree booleans in f64, then welding and T-junction splitting for watertight output. Non-planar polygons are triangulated first. Also `voronoi_fracture`: convex Voronoi cells (a box clipped by bisector planes) intersected with the mesh. |
| [`src/nodes.rs`](../../src/nodes.rs) | `NodeKind` (serde-tagged by `"type"`): parameters, inputs, category, description and `cook_at` |
| [`src/graph.rs`](../../src/graph.rs) | `Graph` (nodes, display flag, notes, boxes, frame range), `Cooker` (cache), expressions/keys on parameters, collapse, copy/paste, layout |
| [`src/expr.rs`](../../src/expr.rs) | The expression language: parser and evaluator, `ch()`, `$F`/`$T`, per-point variables |
| [`src/document.rs`](../../src/document.rs), [`src/io.rs`](../../src/io.rs) | `.procforge` files; OBJ/STL import and export (OBJ with `.mtl` materials, piece objects and frame sequences); `write_atomic` |
| [`src/gltf.rs`](../../src/gltf.rs) | glTF binary (`.glb`) export: one node per Voronoi piece, a material per colour, flat normals |
| [`src/autosave.rs`](../../src/autosave.rs) | Autosave, crash recovery via lock files, numbered backups, recent files |
| [`src/assets.rs`](../../src/assets.rs) | `.pfasset` library: save, list, load, refresh instances |
| [`src/settings.rs`](../../src/settings.rs) | `%APPDATA%\ProcForge\settings.json` (overridable with `PF_SETTINGS`) |
| [`src/examples.rs`](../../src/examples.rs) | The six built-in example networks (also test fixtures) |

### AI and automation

| Module | Responsibility |
|---|---|
| [`src/copilot.rs`](../../src/copilot.rs) | Command language: `ACTIONS`, JSON schema, prompts, lenient `Command` parsing, `StreamParser`, `apply`, instant rules (`parse_simple`), quick-edit routing, benchmark scoring |
| [`src/llm.rs`](../../src/llm.rs) | Model worker thread: Ollama chat (streaming, schema-constrained), picture description, multi-view describe/plan, low-memory fallback |
| [`src/openrouter.rs`](../../src/openrouter.rs) | OpenRouter client: SSE streaming, `complete`, model catalogue, key check, usage/cost |
| [`src/multiview.rs`](../../src/multiview.rs) | Pictures to model: prompts, planner schema, lenient `parse_parts`, per-part prompts, `assemble` |
| [`src/mcp.rs`](../../src/mcp.rs) | MCP core: tool list, JSON-RPC handling over a `Host` trait, headless stdio server |
| [`src/mcp_http.rs`](../../src/mcp_http.rs) | MCP over HTTP on 127.0.0.1 with a Bearer token and origin check |

### UI

| Module | Responsibility |
|---|---|
| [`src/app.rs`](../../src/app.rs) | `App`: menus, layout, shortcuts, undo/redo (snapshots of `Graph`, 200 steps), file actions, status bar |
| [`src/app/network.rs`](../../src/app/network.rs) | Network editor: drawing, wiring, flags, selection, Tab menu, find, notes, boxes |
| [`src/app/params.rs`](../../src/app/params.rs) | Parameter panel per `NodeKind`, expression/key/reference/promote menus |
| [`src/app/sheet.rs`](../../src/app/sheet.rs) | Geometry spreadsheet |
| [`src/app/viewport.rs`](../../src/app/viewport.rs), [`src/render.rs`](../../src/render.rs), [`src/camera.rs`](../../src/camera.rs) | Viewport: CPU mesh building (testable), the GL renderer, orbit camera |
| [`src/app/timeline.rs`](../../src/app/timeline.rs) | Timeline, playback, flipbook (PNG capture plus optional ffmpeg) |
| [`src/app/subnet.rs`](../../src/app/subnet.rs) | Diving into/out of subnets, promoted parameters, asset saving |
| [`src/app/copilot_ui.rs`](../../src/app/copilot_ui.rs) | Copilot panel, settings, applying streamed commands, check-and-fix, benchmark window |
| [`src/app/multiview_ui.rs`](../../src/app/multiview_ui.rs) | Pictures to model window |
| [`src/app/mcp_ui.rs`](../../src/app/mcp_ui.rs) | The app as an MCP `Host`, MCP settings, screenshots |

## Threads

```mermaid
flowchart LR
    subgraph UI["UI thread (egui)"]
        App["App: Graph + Cooker + undo"]
        GL["glow paint callback"]
    end
    W["llm worker thread"] -- "Event (Delta, Done, Note, DescribedAll, Planned, Error)" --> App
    App -- "Request (Chat, Describe, Plan, ListModels, CheckKey)" --> W
    W <-- HTTP --> O[("Ollama")]
    W <-- HTTPS --> R[("OpenRouter")]
    H["MCP HTTP thread (tiny_http)"] -- "Job + reply channel" --> App
    C["MCP client"] <-- "POST /mcp" --> H
    App -- "Boolean: thread with a 256 MB stack" --> B["csg"]
    App --> GL
```

- **UI thread:** owns the `Graph`, `Cooker` and undo stack. Cooking runs here, synchronously,
  and the per-node cache keeps it cheap.
- **Model worker:** `llm::Client` spawns one worker. Requests go in on a channel and events come
  out on another. The worker calls `request_repaint` after each event so the UI wakes up.
  Cancelling sets an `AtomicBool`.
- **MCP HTTP:** `mcp_http` accepts requests on its own thread and hands each one to the UI
  thread with a reply channel. The network is only ever touched on the UI thread.
- **Booleans:** BSP recursion can be deep, so `csg` runs it on a short-lived thread with a large stack.

## From an edit to the screen

1. An edit (UI, Copilot command or MCP call) changes `App.graph`. Undo snapshots are pushed
   before edits; a Copilot answer or MCP call is grouped into one step.
2. Each frame, `Cooker::cook(&graph, display)` walks upstream from the display node.
3. For each node, `Graph::effective_kind` applies expressions and keys at the current frame.
   The node's cache key is a hash of the effective parameters plus the input hashes, so only
   changed nodes cook. Errors are cached as `Err(String)` and shown as red nodes.
4. `render.rs` turns the resulting `Geo` into vertex buffers, and the GL callback draws them.

## Subnets

A Subnet's `NodeKind::Subnet` holds a whole `Graph`. When you dive in, `app/subnet.rs` swaps
the inner graph into `App.graph` and pushes the outer one onto a `levels` stack; climbing out
swaps it back. While cooking or editing inside, `Graph.parent_params` carries the subnet's
promoted parameters, so `ch("../name")` resolves. `SubnetInput { index }` reads the
subnet's inputs from `Cooker.subnet_inputs`.
