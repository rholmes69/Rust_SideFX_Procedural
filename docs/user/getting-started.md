# Getting started

## Run ProcForge

ProcForge is a single Windows program, `procforge.exe`. To build it from source:

```powershell
cargo build --release
.\target\release\procforge.exe
```

You can also open a network directly: `procforge.exe my-model.procforge`.

There's nothing to install for the AI Copilot. It's optional, and it works with
[Ollama](https://ollama.com) on your machine or an [OpenRouter](https://openrouter.ai) key
(see [AI Copilot](ai-copilot.md)).

## The window

![ProcForge window](../screenshot.png)

| Area | What it does |
|---|---|
| **Menu bar** (top) | **File**, **Edit**, **View**, **Examples**, **AI Copilot**, **Help** |
| **AI Copilot** (left) | Chat panel that builds and edits the network. Toggle it with **Ctrl+Space**. |
| **Viewport** (centre) | The 3D result of the node that has the *display flag*. Its toolbar has **Frame** and **Home**. |
| **Timeline** (under the viewport) | Frame slider, playback buttons, frame range and **Flipbook...** |
| **Parameters / Spreadsheet** (right, top) | The selected node's parameters, or its points and polygons in a table |
| **Network editor** (right, bottom) | The nodes and wires. Wires flow from top to bottom. |
| **Status bar** (bottom) | Messages and the last cook time |

## Your first model in 5 steps

1. **Add a node.** Move the mouse over the network editor and press **Tab**, or right-click
   empty space. Type `box` and press **Enter**. A Box node appears and the viewport shows a cube.
2. **Change it.** With the box selected, drag the **Size** values in the parameter panel.
   The viewport updates as you drag.
3. **Add a modifier.** Drag from the box's bottom port and drop the wire on empty space.
   The Tab menu opens with the new node already wired. Pick **Twist**.
4. **Show the result.** Click the right strip of the Twist node to give it the display flag,
   then set **Angle** to `90`. Click a node's left strip to bypass it.
5. **Save.** Press **Ctrl+S** and pick a name. Networks are saved as `.procforge` files.

Next:
- Try the **Examples** menu. It has six ready-made networks: Scattered spheres on terrain,
  Spiral staircase, Twisted tower, Smooth creature blob, Drilled plate (boolean, bevel),
  and Vase (curve, revolve).
- Or open the **AI Copilot** and type "a table with four legs".

## If ProcForge crashed last time

ProcForge autosaves every 2 minutes. After a crash, the next start offers **Recover**,
**Discard** or **Decide later** for each unsaved session. See [Files and export](files-and-export.md).
