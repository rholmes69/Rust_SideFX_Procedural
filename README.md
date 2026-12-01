# ProcForge

<img src="assets/icons/procforge-256.png" width="96" align="right" alt="ProcForge icon">

A node-based **procedural 3D modeling** app written in Rust. You build geometry by
wiring nodes into a network: every change upstream re-cooks everything downstream,
so a model stays fully editable. The workflow is inspired by procedural VFX tools;
ProcForge is an independent, original project.

![ProcForge: viewport, parameters and network editor](docs/screenshot.png)

**Documentation:** [User guide](docs/user/README.md) · [Developer docs](docs/dev/README.md) ·
[Roadmap](docs/ROADMAP.md)

## Features

- **Network editor**: press **Tab** (or right-click) to add nodes, drag from a node's
  bottom port to another node's input to wire them, and drop a wire on empty space to
  add a node that's already connected. Click the **right strip** of a node to set the
  display flag and the **left strip** to bypass it.
- **35 node types**
  - Generate: Box, Sphere, Tube (cylinder/cone), Torus, Grid, Circle, Line, Curve, File (OBJ/STL)
  - Modify: Transform, Mountain (fractal noise), Twist, Subdivide (Catmull-Clark),
    PolyExtrude, PolyBevel (chamfer or rounded), Voronoi Fracture, Sweep, Revolve, Color, Mirror, Fuse, Reverse
  - Attribute: Normal, Attribute Create, Attribute Randomize, Point Expression
  - Copy: Scatter (writes `N` and `pscale`), Copy to Points (scales by `pscale`, aligns to `N`), Copy and Transform
  - Combine: Boolean (union / subtract / intersect, watertight results), Merge, Switch, Null, Subnet, SubnetInput
- **Cooking with a cache**: only nodes whose parameters or inputs changed re-cook. Errors
  show up as red nodes with a tooltip.
- **Attributes and spreadsheet**: point attributes (`N`, `pscale` and your own float or vector
  attributes) flow through the network; the **Spreadsheet** tab lists the selected node's points or
  primitives, sorts by any column and highlights the clicked row in the viewport. (Subdivide and
  PolyExtrude rebuild topology and drop point attributes.)
- **Expressions**: right-click a parameter label to give it (or one component, like `size.y`)
  an expression: `2 * sin($F * 0.1)`, `ch("../box1/size.y") / 2`, `rand(7) > 0.5 ? 1 : 2`.
  Functions include sin, cos, sqrt, abs, min, max, clamp, lerp, fit, rand and noise; `$F` is the
  frame and `$T` seconds. *Copy reference* / *Paste reference* link parameters across nodes. The
  **PointExpression** node evaluates per point with `$PT`, `$NPT`, `$TX/$TY/$TZ` and `@attr`.
- **Animation**: right-click a parameter for *Set key at frame*; editing a keyed parameter keys it
  at the current frame, and keys can be smooth, linear or constant. The timeline under the viewport
  plays (Space), steps (Left / Right), scrubs and shows the selected node's keys; the frame range is
  saved with the network. **Flipbook...** saves every frame as PNG, plus `flipbook.mp4` when ffmpeg
  is installed.
- **Subnets and assets**: select nodes and press **Shift+C** to collapse them into a Subnet;
  double-click it (or press **I**) to go inside and **U** (or the path bar) to come back. Inside,
  right-click a parameter > *Promote to subnet* to expose it on the subnet. *Save as asset* puts the
  subnet in your library (`%APPDATA%\ProcForge\assets`); assets appear in the Tab menu, and saving an
  asset again updates every instance (instances keep their own parameter values).
- **MCP server**: turn it on in Copilot > Settings to let other agents (Claude Code, any MCP
  client) list, add, wire and edit nodes, set expressions, cook, export OBJ and take viewport
  screenshots in the running app. It listens on `127.0.0.1` only, needs a Bearer token, and
  *Copy Claude Code command* gives you the `claude mcp add ...` line. Every call shows in the chat
  and is undoable. Headless: `procforge --mcp-stdio network.procforge` serves the same tools over
  stdio without a window.
- **Viewport**: shaded OpenGL view with smooth/hard edges, wireframe and point overlays,
  a ground grid, frame (F) and home (H).
- **Files**: `.procforge` network files (versioned JSON, saved atomically), OBJ/STL import
  and export, unlimited-ish undo/redo (200 steps), and four built-in examples.

## AI Copilot

The **AI Copilot** panel (left; toggle with Ctrl+Space) builds and edits the network from chat.

- **Local models** via [Ollama](https://ollama.com) (e.g. `ollama pull qwen3:8b`); answers are
  constrained to ProcForge's command schema and stream in, so nodes appear as they are decided.
- **Cloud models** via [OpenRouter](https://openrouter.ai): add a key and pick models in the
  Copilot settings. Token counts and cost are shown per answer. The key is stored only in
  `%APPDATA%\ProcForge\settings.json`, never in the project.
- **Pictures**: drop 1-9 images (or use *Pictures...*); a vision model describes them and the
  builder model turns the description into nodes.
- **Pictures to model** (Copilot panel): add 1-9 views of one object, tag each (Front, Back,
  Left, Right, Top, Bottom, Iso, Detail), give a scale ("the base is 40 cm wide"), and pick a model
  for each step: a vision model reads every view, a planner merges them into an editable parts
  table (name, how to make it, size, centre, copies, colour), and a builder makes each part as its
  own Subnet, merged into OUT as one undo step.
- **Check and fix**: after each answer the network is cooked; errors go back to the model for
  one correction round. Each answer is a single undo step.
- **Instant commands** need no model: "undo", "frame", "delete box1", "display OUT",
  "bypass twist1", "make it red".
- Testing: `procforge --copilot "a table with four legs" --copilot-model qwen3:8b`.

## Controls

| Where | Action |
|---|---|
| Network | Tab / right-click: add node · drag a node: move (all selected) · drag empty space: box select · Alt+drag or middle drag: pan · wheel: zoom · Ctrl/Shift+click: add to selection · Del: delete · F: frame · L: layout · N: sticky note · B: network box · Ctrl+C / Ctrl+V / Ctrl+D: copy, paste, duplicate · Ctrl+F: find · drop an unwired node on a wire to insert it |
| Viewport | drag: orbit · Shift+drag or middle-drag: pan · wheel or right-drag: zoom · F frame · H home · W wire · P points · G grid |
| Anywhere | Ctrl+N new · Ctrl+O open · Ctrl+S save · Ctrl+Shift+S save as · Ctrl+Z undo · Ctrl+Y redo |

## Build

Requires a stable Rust toolchain (tested with 1.99).

```powershell
cargo run --release
cargo test
```

On a low-memory machine, build with `cargo build -j 1`.

To regenerate the icons: `python tools/make_icons.py`.

## Layout

| Path | What it holds |
|---|---|
| `src/geo.rs` | Geometry: points, polygons and polylines, plus normals, volume and fuse |
| `src/prims.rs`, `src/ops.rs` | Primitive generators and geometry operators |
| `src/nodes.rs` | Node types, their parameters and cook functions |
| `src/graph.rs` | The network and the caching cooker |
| `src/document.rs`, `src/io.rs` | Network files, OBJ/STL |
| `src/render.rs`, `src/camera.rs` | OpenGL viewport |
| `src/copilot.rs`, `src/llm.rs`, `src/openrouter.rs` | AI Copilot: command language, model worker, cloud client |
| `src/app*.rs` | UI: menu, network editor, parameters, viewport, Copilot panel |
