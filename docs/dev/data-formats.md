# Data formats

All formats are JSON via `serde`. Files are written with `io::write_atomic`, which writes a
temporary file and then renames it over the target.

## `.procforge` network file

Defined in [`src/document.rs`](../../src/document.rs): `format`, `version` and `graph`.
`graph` is a serialized [`Graph`](../../src/graph.rs).

```json
{
  "format": "procforge-network",
  "version": 1,
  "graph": {
    "nodes": [
      {
        "id": 0,
        "name": "box1",
        "kind": { "type": "Box", "size": [1.0, 2.0, 1.0], "center": [0.0, 1.0, 0.0], "divisions": 1 },
        "pos": [0.0, 0.0],
        "inputs": [],
        "bypass": false,
        "exprs": { "size.y": "1 + sin($F * 0.1)" }
      },
      {
        "id": 1,
        "name": "twist1",
        "kind": { "type": "Twist", "angle": 90.0 },
        "pos": [0.0, 80.0],
        "inputs": [0],
        "bypass": false,
        "keys": { "angle": [ { "frame": 1.0, "value": 0.0, "interp": "smooth" },
                             { "frame": 120.0, "value": 360.0, "interp": "linear" } ] }
      }
    ],
    "display": 1,
    "next_id": 2,
    "range": [1.0, 120.0]
  }
}
```

| Field | Meaning |
|---|---|
| `nodes[].kind` | `NodeKind` from [`src/nodes.rs`](../../src/nodes.rs). It's tagged by `"type"`; the other fields are that type's parameters. |
| `nodes[].inputs` | Upstream node ids by input slot; `null` = unconnected |
| `nodes[].color` | Optional `[r, g, b]` (0-255) colour for the node box |
| `nodes[].exprs` | Expressions by parameter key (`"radius"`, `"size.y"`); they override the stored value |
| `nodes[].keys` | Keyframes by parameter key; `interp` is `smooth` (Catmull-Rom), `linear` or `constant`. An expression on the same key wins. |
| `display` | Id of the node with the display flag |
| `notes`, `boxes` | Sticky notes (`pos`, `size`, `text`) and network boxes (`pos`, `size`, `title`, `color`); omitted when empty |
| `range` | Timeline start and end; `[0, 0]` means the default 1-120 |

Subnets nest: `{"type": "Subnet", "asset": null, "graph": { ...a Graph... }, "params": {"height": 2.0}}`.
`params` holds the promoted parameters. `asset` names the library asset this subnet is an instance of.

### Loading rules

`document::from_json`:
- rejects files whose `format` differs;
- rejects files whose `version` is newer than the current one;
- clears inputs that point at missing nodes, and normalises the input count for each node type;
- repairs `display` and `next_id`.

## `.pfasset` library asset

Defined in [`src/assets.rs`](../../src/assets.rs). The fields are `format: "procforge-asset"`,
`version`, `name`, `graph` (the subnet's inner graph) and `params` (the default promoted
parameters). Assets live in `%APPDATA%\ProcForge\assets`.

## Clipboard

Ctrl+C writes a `Clip` as JSON text: `{"format": "procforge-clip", "nodes": [...]}`. Ids are
remapped on paste, and wires to nodes outside the clip are dropped.

## Settings

[`src/settings.rs`](../../src/settings.rs) stores `%APPDATA%\ProcForge\settings.json`. The
`PF_SETTINGS` environment variable points it at another file, which tests and MCP runs use.

| Field | Default | Meaning |
|---|---|---|
| `ollama_host` | `http://127.0.0.1:11434` | Ollama server |
| `model` | `""` | Builder model (`qwen3:8b` or `openrouter:vendor/model`); empty = pick automatically |
| `vision_model` | `""` | Picture model; empty = pick an installed local vision model |
| `fast_model` | `""` | Optional model for quick edits |
| `prompt_mode` | `auto` | `auto`, `compact` or `full` |
| `openrouter_key` | `""` | Never committed; the repo's `.gitignore` excludes `settings.json` |
| `remote_models` | `["openrouter:anthropic/claude-haiku-4.5"]` | Cloud models shown in the picker |
| `budget_usd` | `1.0` | OpenRouter spending limit per session (0 = none) |
| `mcp_enabled`, `mcp_port`, `mcp_token` | `false`, `3917`, `""` | In-app MCP server |
| `copilot_open`, `recent_files` | | UI state |

## Autosave files

[`src/autosave.rs`](../../src/autosave.rs) uses `%APPDATA%\ProcForge\autosave`:
- `session-<pid>.lock` is held with an exclusive lock while that ProcForge runs.
- `autosave-<pid>.procforge` is the autosave itself, plus `autosave-<pid>.json` with the
  original path and the save time.

If a lock can be taken at startup, its session crashed, so its autosave is offered for recovery.
Backups sit next to the saved file as `name.procforge.bak1` to `.bak5`.

## Copilot command language

The model answers one JSON object (schema: `copilot::command_schema`):

```json
{
  "reply": "Built a box and twisted it.",
  "commands": [
    {"action": "add_node", "type": "Box", "name": "base", "params": {"size": [2, 1, 2]}},
    {"action": "add_node", "type": "Twist", "name": "tw", "inputs": ["base"], "params": {"angle": 45}, "display": true},
    {"action": "set_expression", "target": "tw", "name": "angle", "expr": "$F * 3"}
  ]
}
```

For `set_expression`, `name` is the parameter key (`param` is accepted too). An empty `expr`
removes the expression.

Actions (`copilot::ACTIONS`):

| Group | Actions |
|---|---|
| Building | `add_node`, `set_params`, `set_expression`, `connect`, `disconnect`, `delete`, `rename` |
| Flags and colour | `display`, `bypass`, `set_color` |
| Animation | `set_key`, `clear_keys`, `set_frame`, `set_frame_range`, `play`, `stop` |
| Subnets and assets | `collapse_subnet`, `add_asset` |
| Whole network | `clear`, `load_example` |
| View and history | `frame`, `undo`, `redo` |

`target` names an existing node. It can also be `selected`, `display` or `last`.

Parsing is lenient, for small models:
- aliases: `node`→`target`, `kind`/`node_type`→`type`, `parameters`→`params`, `expression`→`expr`;
- numbers and booleans may arrive as strings;
- parameters may sit at the top level of the command (`extra`);
- colours can be names, `#rrggbb`, `"r,g,b"` or lists in 0-1 or 0-255 (`copilot::parse_color`).

The MCP `apply_commands` tool accepts the same commands.
