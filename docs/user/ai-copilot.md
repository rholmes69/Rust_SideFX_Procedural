# AI Copilot

The **AI Copilot** panel on the left builds and edits your network from plain language.
Toggle it with **Ctrl+Space** or the **AI Copilot** menu.

Type a request ("a table with four legs", "make the legs thinner", "twist the tower 90 degrees")
and press **Send**. Nodes appear as the model decides on them. Each command shows a log line
(ok, warning or error), and the whole answer is **one undo step**. **Stop** cancels a running
answer, and **Clear chat** empties the history.

## Choosing a model

Pick a model from the **Model** list at the top of the panel. You can use local models,
cloud models, or both.

### Local models (Ollama)

1. Install [Ollama](https://ollama.com) and pull a model. The recommended one is
   `ollama pull qwen3:8b`.
2. In the Copilot settings, check **Ollama host** (default `http://127.0.0.1:11434`) and press
   **Refresh**.

Local models run on your computer, so nothing leaves it. Answers are constrained to ProcForge's
command format. If a model doesn't fit in memory, the Copilot retries once with the next
smaller model you have installed.

### Cloud models (OpenRouter)

1. Get a key at [openrouter.ai](https://openrouter.ai/keys) and paste it into **OpenRouter key**.
   Press **Test key** to check it.
2. Use the catalogue (**Filter** box) to add the models you want. They're added as
   `openrouter:vendor/model`.

The key is stored only in `%APPDATA%\ProcForge\settings.json`, never in your project folder.
ProcForge sends OpenRouter only the key, the model name and the conversation; it adds no app
name or referrer header.

## Settings

| Setting | What it does |
|---|---|
| **Model** | The builder model that writes the commands |
| **Vision model** | Reads attached pictures. Empty = pick an installed local vision model. |
| **Fast model** | Optional. Used for small edits such as "make it taller"; new builds still use the main model. |
| **Prompt** | *auto* (compact prompts for local models, full for cloud), *compact* or *full*. Compact prompts are about a third of the size, so small local models answer much faster. |
| **Cloud budget** | Stops sending OpenRouter requests once this many US dollars have been spent in the session (0 = no limit; default $1.00). |
| **Ollama host**, **OpenRouter key** | See above |

## Costs

For cloud models, each answer shows its token counts and cost. When a request would go over the
session budget, the Copilot refuses it and tells you how much has been used. Raise the budget in
the settings to continue. Local models cost nothing.

## Instant commands

Simple requests run without any model:
- "undo", "redo"
- "frame" (or "zoom to fit")
- "clear" (start over)
- "delete box1"
- "display OUT"
- "bypass twist1"
- "make it red"

## Check and fix

After an answer, ProcForge cooks the network and checks it: every node must cook, and some
node must have the display flag. If there are problems, it sends them back to the model for
one correction round. Anything still broken is listed in the chat.

## Pictures

Press **Pictures...** or drop 1-9 images on the window. A vision model describes them, then
the builder turns the description into nodes. Local vision models need to be installed (for
example `ollama pull qwen2.5vl:7b`), or you can pick an OpenRouter model that reads images.

## Pictures to model

**Pictures to model...** opens a window that turns several views of one object into a
structured network:

1. **Add pictures...** (or drop them on the window) to add 1-9 views. Tag each one: Front, Back,
   Left, Right, Top, Bottom, Iso or Detail.
2. Fill in **What is it?** and **Scale** (for example "the base is 40 cm wide").
3. Pick a model for each step, then run them in turn:
   1. **Read the pictures:** a vision model describes each view. You can edit the descriptions.
   2. **Plan the parts:** a planner turns them into a **parts table** with name, how to make it,
      size, centre, copies and colour. Edit any cell, **remove** rows or **Add part**.
   3. **Build:** a builder makes each part in its own network. Every part that cooks becomes a
      named **Subnet** merged into an **OUT** node, as one undo step. Parts that fail are listed.

With cloud models, the window shows roughly how many requests a run will make (one per picture,
one plan, one per part) and the session budget. **Stop** cancels the running step.

## Benchmark

**Benchmark models...** runs a fixed set of prompts against a model and scores the results,
so you can compare models on your machine. With a cloud model, it tells you first how many
requests it will send.

## Testing from the command line

```powershell
procforge.exe --copilot "a table with four legs" --copilot-model qwen3:8b
```
