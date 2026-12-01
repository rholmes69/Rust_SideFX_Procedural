# Troubleshooting

## AI Copilot

| Message | What to do |
|---|---|
| *No model available. Start Ollama and `ollama pull qwen3:8b`, or add an OpenRouter key and a cloud model in the settings.* | Install Ollama and pull a model, or set up OpenRouter (see [AI Copilot](ai-copilot.md)). |
| *Can't reach Ollama. Start the Ollama app or run `ollama serve`.* / *Ollama not reachable at ...* | Start Ollama. Check that **Ollama host** in the settings matches its address. |
| *Ollama has no chat models; run `ollama pull qwen3:8b` or add a cloud model* | Pull a model, then press **Refresh**. |
| *Ollama stopped responding while running ... it may not fit in memory. Try a smaller model.* | The model is too big for your RAM or GPU. Close other programs, or pick a smaller model (for example a 4B instead of an 8B). The Copilot already tries the next smaller installed model once. |
| *pictures need a vision model: install one (e.g. `ollama pull qwen2.5vl:7b`) or pick an OpenRouter vision model* | Install a local vision model or choose a cloud one as **Vision model**. |
| *no OpenRouter API key: add one in the Copilot settings* | Paste a key and press **Test key**. |
| *This session has used $... of its $... OpenRouter budget.* | Raise **Cloud budget** in the Copilot settings, or switch to a local model. |
| *Checking found N problem(s); asking for a fix...* followed by *Still broken: ...* | The model's network still has errors after one fix round. Undo (Ctrl+Z) and rephrase, try a stronger model, or fix the red nodes yourself. |
| Answers are very slow | Set **Prompt** to *compact*, choose a smaller local model, or add a **Fast model** for small edits. |

## Network and nodes

| Symptom | What to do |
|---|---|
| A node is red | Hover over it to read the error. Common causes are a missing input, an expression error or a file that can't be read. |
| *Expression error: ...* on a parameter | Fix the formula. `ch()` paths are relative to the node, like `ch("../box1/size.y")`. |
| *ch(): ... has no number parameter '...'* | The referenced parameter name is wrong. Vectors need a component, like `size.y`. |
| Nothing shows in the viewport | No node has the display flag: click a node's right strip. Press **F** to frame the geometry. |
| Point attributes disappeared | Subdivide and PolyExtrude rebuild the topology and drop point attributes. Create them after those nodes. |

## Files

| Message | What to do |
|---|---|
| *this file was saved by a newer ProcForge (format vN); please update* | Update ProcForge. |
| *not a ProcForge network: ...* | The file isn't a `.procforge` network, or it was damaged. Try a `.bak1`...`.bak5` backup next to it. |
| *could not save ...* / *Could not make a backup of ...* | Check that the folder is writable and the disk isn't full. |
| *Flipbook stopped: could not save ...* | Choose a writable folder with free space. |
| Flipbook made PNGs but no MP4 | Install ffmpeg and put it on your PATH. If ffmpeg ran but failed, its first error line is shown in the status bar. |

## MCP server

| Message | What to do |
|---|---|
| *could not listen on port N* | Another program (or another ProcForge) is using the port. Pick a different **port** in the MCP settings. |
| Client gets 401 / unauthorised | The token changed. Copy the Claude Code command again and re-add the server. |
