# AI integration

The Copilot, Pictures to model and the MCP server all edit the network the same way: with
**commands** applied by `copilot::apply` ([`src/copilot.rs`](../../src/copilot.rs)). A model never
touches the graph directly.

## Prompts

`copilot::system_prompt(scene)` and `system_prompt_compact(scene)` contain:

- **The rules:** answer one JSON object; Y is up; the ground is y = 0.
- **The node reference:** `node_reference()` / `node_reference_compact()`, generated from
  `NodeKind::catalog()`. It lists each type's category, description, default parameters and
  inputs, so new node types show up automatically.
- **The current scene:** `scene_summary(graph, status)` gives the nodes, wires, flags and cook
  errors.

`llm::build_messages` adds one worked example (`EXAMPLE_REQUEST`/`EXAMPLE_ANSWER`, or the
compact pair) and then the newest chat turns. It keeps at most 8 turns, within a character
budget of 1,500 (compact) or 6,000 (full). Compact prompts are about a third of the size and
much faster on CPU-only machines. `prompt_mode = auto` uses compact prompts for local models
and full prompts for cloud models.

## Schema and transport

- **Ollama:** `llm::chat_ollama` posts to `/api/chat` with:
  - `stream: true`;
  - `format` = `copilot::command_schema()`, so the output is forced to match the schema;
  - `think: false` (removed and retried if an older Ollama rejects it);
  - `keep_alive: 30m`;
  - `temperature` 0.15 and `num_ctx` 4096 (compact) or 8192.
- **OpenRouter:** `openrouter::stream` posts OpenAI-style SSE requests with
  `usage: {include: true}`, which returns tokens and cost. It sends only the key, the model id
  and the conversation, with no Referer or X-Title header. Models are named
  `openrouter:vendor/model`; `openrouter::is_remote` picks the route.

## Streaming parser

`copilot::StreamParser` receives text deltas and yields each command as soon as its closing
brace arrives. It also extracts the `reply` text as it streams. The UI applies each command
immediately (`app/copilot_ui.rs`), but the whole answer is one undo step: a snapshot is taken
before the first command, and `finish_batch` tidies up afterwards. `parse_ai_content` is the
non-streaming fallback. It strips code fences and `<think>` blocks.

Commands are deserialised leniently (`lenient_f64`, `lenient_bool`, `lenient_names`, key
aliases, parameters at the top level), and `coerce` converts values to each parameter's type.
`apply` returns a `LogLine` per command (ok / warning / error), which the chat shows.

## Routing

| Path | What happens |
|---|---|
| Instant rules | `parse_simple` handles "undo", "frame", "delete box1", "display OUT", "bypass twist1" and "make it red" with no model. |
| Fast model | `is_quick_edit(text, network_empty)` sends short edits on an existing network to `settings.fast_model` when one is set. Build requests ("build", "create", "make a ...", more than 14 words) go to the main model. |
| Low memory | When a local model fails with a memory or stall error (`is_memory_error`), the request is retried once with the next smaller installed builder (`smaller_builders`). |
| Budget | Before an OpenRouter request, the session's spend is compared with `budget_usd`; over budget, the request is refused with a message. |

## Check and fix

After an answer, `App::check_network` cooks the network and collects problems: nodes that fail
to cook, or no display flag. If there are problems, it sends them back as a new user turn
("The network you built has problems: ... Fix them with more commands"). This happens only
once per request (`fix_round`). Anything still broken is reported as an error.

## Pictures

- **Preparing images:** `llm::prepare_image` shrinks images to at most 1024 px on the
  longest side and encodes them as base64 PNG.
- **Choosing a vision model:** local vision models are found through Ollama's `/api/show`
  capabilities (`pick_vision`).
- **Chat with pictures:** `describe_image` turns the pictures into text, and the builder then
  works from that text.

## Pictures to model

Defined in [`src/multiview.rs`](../../src/multiview.rs) and
[`src/app/multiview_ui.rs`](../../src/app/multiview_ui.rs). Each step can use a different model:

1. **Describe** (`Request::Describe` → `describe_all`): one vision call per tagged view, with
   `describe_prompt(view, scale, request)`. Usage is added up across calls (`add_usage`).
2. **Plan** (`Request::Plan` → `plan`): one call that returns `{"parts": [...]}`. On Ollama it
   uses `format = plan_schema()`; on OpenRouter it uses JSON mode. `parse_parts` is lenient
   about fences, think blocks, numbers as strings, `center`/`count` synonyms, and duplicate
   names (made unique).
3. **Build**: for each `Part`, the normal chat path builds into a scratch graph, using
   `part_prompt(part, all)`, which also lists the neighbouring parts' positions. Then
   `assemble` wraps each part that cooked in a named Subnet and merges them into `OUT` as one
   undo step.

## Benchmark

`copilot::BENCHMARK` is a fixed list of prompts, and `copilot::score(graph)` scores each result
(whether it cooks, node count, polygon count and the error). **Benchmark models...** runs them against one
model and can save the results.

## MCP

[`src/mcp.rs`](../../src/mcp.rs) implements `initialize`, `tools/list` and `tools/call` over a
`Host` trait:
- the app implements `Host` in [`src/app/mcp_ui.rs`](../../src/app/mcp_ui.rs);
- `mcp::Headless` implements it for `--mcp-stdio`.

Editing tools build `Command`s and run them through `copilot::apply`, so MCP edits behave
exactly like Copilot answers, including undo grouping and log lines. Over HTTP
([`src/mcp_http.rs`](../../src/mcp_http.rs)), the server binds `127.0.0.1` and checks:
- the peer address (403 if it isn't local);
- the `Origin` header, which must be an exact localhost host (403 otherwise);
- the Bearer token (401 if missing or wrong).

It then hands the request to the UI thread.
