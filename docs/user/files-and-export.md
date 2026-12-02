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
| **File > Export OBJ...** | The displayed geometry on the current frame as Wavefront OBJ, polygons kept, plus a `.mtl` with its colours |
| **File > Export OBJ sequence...** | One OBJ per frame of the frame range, plus one shared `.mtl` |
| **File > Export glTF (.glb)...** | The displayed geometry on the current frame as one glTF binary file: colours as materials, one object per Voronoi piece |
| **File > Export STL...** | The displayed geometry as binary STL triangles (no colours) |

Watertight meshes (closed primitives, Boolean results) export as closed solids suitable for 3D
printing.

### Taking effects into other 3D programs

- **Colours**: each polygon colour becomes a material (`pf_rrggbb`) in the `.mtl` file next to the
  `.obj`. Keep the two files together.
- **Pieces**: geometry from **Voronoi Fracture** has a `piece` attribute; each piece exports as its
  own object (`piece_0`, `piece_1`...), so it imports as a separate mesh, ready for a rigid-body
  simulation. Everything else merged into the scene (ground, debris) exports as one object named
  `procforge`.
- **Animation**: **Export OBJ sequence...** asks for a folder and writes `name.0001.obj`,
  `name.0002.obj`... for every frame of the timeline's frame range (`name` is the network's file
  name), all sharing `name.mtl`. The window waits until every frame is written. From the command line:

  ```powershell
  procforge.exe my-shot.procforge --export-obj-seq C:\path\to\objs
  ```

  Blender (with an OBJ sequence add-on), Houdini (File node with `$F4` in the name) and most other
  3D programs can load a numbered OBJ sequence as an animation.

### glTF (.glb)

A `.glb` holds everything in one file and opens in Blender, Rust Blender, Unreal, Godot and web
viewers. **Export glTF (.glb)...** writes the current frame:

- **Objects**: each Voronoi piece is its own object, with its origin at the piece's centre (handy
  for rigid-body simulation); everything else is one object named `procforge`.
- **Materials**: one per colour, with flat shading. Some programs, such as Rust Blender, make one
  object per colour, so a fractured piece arrives as its outside and its inside faces.
- **Not exported**: open curves (lines), and animation (use **Export OBJ sequence...** for that).

From the command line (`--frame` defaults to the first frame of the range):

```powershell
procforge.exe my-shot.procforge --export-glb C:\path\to\my-shot.glb --frame 48
```

## Flipbook

**Flipbook...** in the timeline saves every frame in the frame range as a PNG in a folder you
choose. If `ffmpeg` is on your PATH, it also writes `flipbook.mp4`. From the command line:

```powershell
procforge.exe my-anim.procforge --flipbook C:\path\to\frames
```

## Asset library

Saved assets are `.pfasset` files in `%APPDATA%\ProcForge\assets`. Copy them to another
machine's library folder to share them.
