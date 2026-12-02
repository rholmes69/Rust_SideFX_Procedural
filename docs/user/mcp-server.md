# MCP server

ProcForge can act as a [Model Context Protocol](https://modelcontextprotocol.io) server. An
external agent, such as Claude Code or any other MCP client, can then read and edit the network
in the running app. Every call shows up in the Copilot chat, and each one can be undone.

## Turn it on

1. Open the **AI Copilot** panel and its settings.
2. In the MCP section, tick **Enabled**. The default **port** is 3917.
3. Press **Copy Claude Code command** and paste the copied `claude mcp add ...` line into a terminal.

The server listens on `127.0.0.1` only, so other computers can't reach it. Every request
needs the token, which the copied command includes. Browser pages from other sites are refused.
**New token** makes a fresh token; clients using the old one stop working.

## Without a window

An agent can start ProcForge itself and talk to it over standard input/output:

```powershell
procforge.exe --mcp-stdio my-model.procforge
```

The file is optional. This mode serves the same tools, except **screenshot**, which needs the
viewport.

## Tools

| Tool | What it does |
|---|---|
| `list_nodes` | Every node: name, type, inputs, flags and cook status |
| `get_node` | One node's parameters, expressions, keys, inputs and cooked geometry |
| `add_node` | Add a node with a type, name, parameters, inputs and optional display flag |
| `set_params` | Change a node's parameters |
| `set_expression` | Give a number parameter (`radius`, `size.y`) an expression; empty removes it |
| `connect` | Wire one node's output into an input of another |
| `delete_node` | Delete a node |
| `apply_commands` | Apply a list of Copilot commands as one step |
| `cook` | Cook a node and report points, polygons, bounds, volume or the error |
| `export_obj` | A node's geometry as OBJ text, or written to `path` with a `.mtl` of its colours |
| `export_glb` | A node's geometry on the current frame as glTF binary (`.glb`), written to `path` |
| `export_obj_sequence` | One OBJ per frame (`<base>.0001.obj`...) plus a shared `.mtl`, written into `dir` |
| `list_node_types` | Every node type with its default parameters and inputs |
| `save` | Save the network (to `path`, or the current file) |
| `screenshot` | A PNG of the viewport as you see it (in-app server only) |
