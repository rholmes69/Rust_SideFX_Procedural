# Files and export

## Network files

A network is saved as a `.procforge` file. It's JSON text that holds the nodes, wires, flags,
expressions, keys, notes, boxes and frame range. Saves are atomic: ProcForge writes a
temporary file and then swaps it in, so a crash mid-save can't damage the file.

- **File > New / Open... / Save / Save As...** (Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S).
- **File > Open Recent** lists the last 10 files. **Clear list** empties it.
- Files saved by a newer ProcForge won't open in an older one. You'll see a message asking
  you to update.

## Backups

Each time you save over a file, ProcForge first keeps the previous version as `name.procforge.bak1`.
Older versions move to `.bak2` and so on, up to `.bak5`. To go back, rename a backup to
`.procforge` and open it.

## Autosave and crash recovery

- **Autosave:** ProcForge autosaves your work every 2 minutes, to a private folder under
  `%APPDATA%\ProcForge`.
- **Clean exit:** when you close ProcForge normally, the autosave is deleted.
- **After a crash:** the next start lists each unsaved session with how old it is. Choose:
  - **Recover** to open it.
  - **Discard** to delete it.
  - **Decide later** to keep it and ask again next time.
- **Several windows:** each running ProcForge has its own autosave, so they don't overwrite
  each other.

## Import and export

| Menu | Format |
|---|---|
| **File > Import OBJ / STL...** | Adds a **File** node that loads the mesh (polygons kept for OBJ; STL binary or ASCII) |
| **File > Export OBJ...** | The displayed geometry as Wavefront OBJ, polygons kept |
| **File > Export STL...** | The displayed geometry as binary STL triangles |

Watertight meshes (closed primitives, Boolean results) export as closed solids suitable for 3D
printing.

## Flipbook

**Flipbook...** in the timeline saves every frame in the frame range as a PNG in a folder you
choose. If `ffmpeg` is on your PATH, it also writes `flipbook.mp4`. From the command line:

```powershell
procforge.exe my-anim.procforge --flipbook C:\path\to\frames
```

## Asset library

Saved assets are `.pfasset` files in `%APPDATA%\ProcForge\assets`. Copy them to another
machine's library folder to share them.
