# Extending ProcForge

Run `cargo test -j 1` after each step. Most extension points have a test nearby to copy.

## Add a node type

1. **Geometry:** write the operation as a plain function on `Geo`, in
   [`src/ops.rs`](../../src/ops.rs), [`src/shape_ops.rs`](../../src/shape_ops.rs) or
   [`src/prims.rs`](../../src/prims.rs). Return `Result<Geo, String>` if it can fail. Keep closed
   shapes watertight, with counter-clockwise winding seen from outside, and add a test (closed
   mesh, bounds, volume).
2. **`NodeKind`** in [`src/nodes.rs`](../../src/nodes.rs):
   - Add a variant whose fields are the parameters. Use `[f32; 3]` for vectors and `u32` for
     counts/menus. They serialize into files as-is, so give new fields to existing variants
     `#[serde(default)]`.
   - Add its default to `catalog()`. Its position there sets the Tab menu order.
   - Add it to `type_name()`, and to `category()` (or let it fall through to "Modify").
   - Write a one-line `description()`. The Tab menu filter and the Copilot read it.
   - Declare its `inputs()`: `Inputs::Fixed(&["input"])` or `Inputs::Variadic`.
   - Add a `cook_at` arm that calls your function.
   - If it reads time or files, update `uses_time()` / `hash_external()` so the cache invalidates.
3. **Parameter UI:** add an arm to `kind_ui` in [`src/app/params.rs`](../../src/app/params.rs).
   Use the helpers `vecn_row`, `bool_row`, `text_row`, `color_row` and `expr_field`. Number
   fields made with them get expressions, keys and references for free.
4. **Copilot:** nothing to do. The node reference and the schema's `type` enum come from
   `catalog()`. If models tend to use other names for a parameter, add them to
   `copilot::key_alias`.
5. **MCP:** nothing to do either. `list_node_types` and `add_node` use the catalogue.

## Add a Copilot action

1. Add the name to `copilot::ACTIONS`. The schema's `action` enum is built from it.
2. If the action needs a field that `Command` doesn't have, read it from `c.extra`, or add an
   optional field with `#[serde(default, alias = ...)]`.
3. Handle it in `copilot::apply`:
   - Resolve nodes with `resolve`.
   - Return `ok(...)`, `warn(...)` or `err(...)` log lines.
   - For things only the app can do (view, playback, undo), push an `AppAction` onto the
     batch. The app applies these, and so does the MCP host through `app_actions`.
4. Document it in both `system_prompt` and `system_prompt_compact`. Optionally add an instant
   rule to `parse_simple`.
5. Add a test that applies the command to a small graph.

## Add an MCP tool

1. Add a `tool(name, description, input_schema, required)` entry in `mcp::tools`.
2. Handle it in `mcp::call_tool`, using the `Host` trait (`graph()`, `cooker()`, `log()`,
   `save()`). For edits, prefer building `Command`s and calling `run(host, &cmds)`: that keeps
   undo grouping and the chat log consistent with the Copilot.
3. If it needs the app (like `screenshot`), add a `Host` method with a default implementation
   and implement it in [`src/app/mcp_ui.rs`](../../src/app/mcp_ui.rs).
4. Test it through `mcp::handle` with `mcp::Headless`, as the existing tests do.

## Add a UI panel or window

- `App` lives in [`src/app.rs`](../../src/app.rs). Each area is an `impl App` block in its own
  file under `src/app/`, declared with `mod` in `app.rs`.
- Add your state as a field on `App` (with a `Default`), and call your `..._ui(ctx)` /
  `..._window(ctx)` function from `App::update`. For example, `multiview_window` is called next
  to `bench_window`.
- Menu items go in the `TopBottomPanel::top("menu")` block. Global shortcuts go in the
  `consume_shortcut` section, and area-specific keys in that area's input handling.
- For work that blocks (network, files, heavy geometry), use a thread plus an `mpsc` channel.
  Drain the channel each frame and call `ctx.request_repaint()` from the worker, as
  `llm::Client` does.
- egui's default font lacks some symbols (such as arrows), so use plain text in labels.

## Add an example

Add a builder function and an entry to `EXAMPLES` in [`src/examples.rs`](../../src/examples.rs).
The existing tests cook every example, so a broken one fails the build.
