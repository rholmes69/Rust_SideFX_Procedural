# Building and testing

## Toolchain

- **Rust:** stable (tested with 1.99) on Windows. `build.rs` uses `winresource` to embed the
  `.ico` in the exe; the window icon comes from `assets/icons/procforge-256.png`.
- **Main crates:** `eframe`/`egui` 0.31 (glow renderer), `glam`, `serde`/`serde_json`, `rfd`
  (file dialogs), `ureq` 3 (HTTP), `image`, `base64` and `tiny_http` (MCP server).
- **Profiles:** dev builds use `opt-level = 1` for the crate and `3` for dependencies, so
  geometry stays fast in debug.

```powershell
cargo run --release            # build and run
cargo build --release          # target\release\procforge.exe
python tools/make_icons.py     # regenerate assets/icons
```

## Low-memory machines

With little free RAM, build one job at a time and
skip the incremental cache (which saves about 700 MB of disk):

```powershell
$env:CARGO_INCREMENTAL = '0'
cargo build --release -j 1
```

Stop local Ollama models first (`ollama stop <model>`), because they hold several GB of RAM.
Don't change profile settings mid-project: doing so rebuilds every dependency.

## Unit tests

```powershell
cargo test -j 1
```

There are about 120 tests next to the code they cover (`#[cfg(test)] mod tests`):

- **Geometry:** closed meshes, volumes and bounds for primitives, booleans, bevel, sweep and revolve.
- **Graph and cooker:** caching, expressions, keys, subnets, copy/paste, layout, collapse.
- **Files:** round trips for documents, OBJ/STL, autosave locks and backups, assets.
- **Copilot:** schema, stream parser, lenient parsing, every action, instant rules, routing.
- **Fake servers:** OpenRouter (SSE, usage, errors) and Ollama (multi-view describe and plan),
  both served by `tiny_http` on `127.0.0.1:0`.
- **MCP:** JSON-RPC handling, tools, the stdio server, and the HTTP server's token and
  origin checks.
- **Examples:** each one cooks without errors.

Tests never touch the real settings file: they use `PF_SETTINGS` or in-memory settings.

## Live tests (ignored by default)

`llm::tests::live_model` sends one real request to a model:

```powershell
$env:PF_TEST_MODEL = 'qwen3:8b'                         # or openrouter:vendor/model
$env:PF_TEST_PROMPT = 'build a table with four legs'    # optional
$env:PF_OLLAMA_HOST = 'http://127.0.0.1:11434'          # optional
$env:PF_TEST_COMPACT = '1'                              # optional: compact prompt
cargo test -j 1 live_model -- --ignored --nocapture
```

For OpenRouter models, set `OPENROUTER_API_KEY`. That costs money, so prefer a cheap model.
`PF_OPENROUTER_URL` points the client at another OpenRouter-compatible endpoint; the tests use
it for the fake server.

## Running the app for checks

| Command | Purpose |
|---|---|
| `procforge.exe file.procforge` | Open a network |
| `procforge.exe --copilot "<prompt>" --copilot-model <model>` | Send a Copilot request at startup |
| `procforge.exe file.procforge --flipbook <dir>` | Render the frame range to PNGs (and MP4 with ffmpeg) |
| `procforge.exe file.procforge --export-obj-seq <dir>` | Write one OBJ per frame of the frame range plus a shared `.mtl`, without a window |
| `procforge.exe file.procforge --export-glb <file.glb> [--frame <n>]` | Write one frame as glTF binary, without a window |
| `procforge.exe --mcp-stdio [file]` | Headless MCP server over stdio |
| `$env:PF_SETTINGS = '<path>'` | Use a separate settings file (for example a test MCP token) |

Release builds use the Windows GUI subsystem, so they print nothing to a console. Use a debug
build (`cargo run -- ...`) to see `eprintln!` output.
