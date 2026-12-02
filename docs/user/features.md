# Features

- [Network editor](#network-editor)
- [Nodes](#nodes)
- [Cooking and errors](#cooking-and-errors)
- [Parameters and expressions](#parameters-and-expressions)
- [Attributes and the spreadsheet](#attributes-and-the-spreadsheet)
- [Animation, timeline and flipbook](#animation-timeline-and-flipbook)
- [Subnets and assets](#subnets-and-assets)
- [Viewport](#viewport)
- [AI Copilot, Pictures to model, MCP server](#ai-features)

## Network editor

The network editor is the lower part of the right-hand panel. Nodes are boxes and wires run
from a node's bottom port to another node's input.

- **Add a node:** press **Tab** or right-click empty space, then type to filter
  (`sphere`, `noise`, `copy`...) and press **Enter** or click a name. Saved assets are listed too.
- **Wire nodes:** drag from a node's bottom port to another node's input.
  - Drop a wire on empty space to open the Tab menu; the new node arrives already wired.
  - Drop an unwired node onto a wire to insert it.
- **Flags:** click the **right strip** of a node for the *display flag* (that node is shown in
  the viewport) and the **left strip** to *bypass* it (its first input passes through unchanged).
- **Select:**
  - Click a node to select it; **Ctrl+click** or **Shift+click** adds to the selection.
  - Drag on empty space to box-select. **Ctrl+A** selects everything.
  - Dragging any selected node moves the whole selection.
- **Copy and paste:**
  - **Ctrl+C** puts the selected nodes on the clipboard as text, so they paste into another
    ProcForge window too. Wires inside the selection are kept.
  - **Ctrl+V** pastes at the pointer and **Ctrl+D** duplicates.
- **Organise:**
  - **N** adds a sticky note; edit its text in the parameter panel.
  - **B** puts a network box around the selection. A box has a title, a colour, a resize grip,
    and moves everything inside it when you drag its title bar.
  - **L** lays out the selection (or the whole network) in rows by depth.
- **Node menu:** right-click a node for **Set display flag**, **Colour** and **Delete**.
- **Find:** **Ctrl+F** finds a node by name or type; **Enter** selects the first match and
  centres it.

## Nodes

There are 35 node types, in five categories:

| Category | Nodes |
|---|---|
| Generate | Box, Sphere, Tube (cylinder or cone), Torus, Grid, Circle, Line, Curve, File (OBJ/STL) |
| Modify | Transform, Mountain (fractal noise), Twist, Subdivide (Catmull-Clark), PolyExtrude, PolyBevel, VoronoiFracture, Sweep, Revolve, Color, Mirror, Fuse, Reverse |
| Attribute | Normal, Attribute Create, Attribute Randomize, Point Expression |
| Copy | Scatter, Copy to Points, Copy and Transform |
| Combine | Boolean, Merge, Switch, Null, Subnet, SubnetInput |

Notes on some of them:

- **Curve:** use **Add point** in the parameter panel to add a point. **Closed** joins the
  ends, and **smooth** rounds the curve.
- **File:** loads an OBJ or STL. Use **...** to browse and **Reload** after the file changes on disk.
- **PolyBevel:** chamfers edges, or rounds them with more **segments**.
- **VoronoiFracture:** breaks a closed solid into pieces, like cracked asphalt or shattered glass.
  - With one input it makes **Pieces** random cracks, set by **Seed**.
  - Wire points into input 2 (for example from a Scatter) to get one piece per point, so cracks
    are denser where the points are.
  - New inside faces get the **Inside colour**.
  - Every point gets `piece` (the piece number) and `center` (the piece's centre). In a Point
    Expression, `@center.x` moves a whole piece together; see the [ground impact sample](../../samples/ground-impact.procforge).
- **Sweep:** runs a tube along a curve, with twist, end scale and caps.
- **Revolve:** spins a profile curve around an axis to make a vase or bottle shape.
- **Boolean:** union, subtract or intersect two closed meshes. Results are watertight.
- **Scatter:** places points on a surface and writes their normal `N` and a size `pscale`.
  **Copy to Points** scales copies by `pscale` and, with **Align to N**, turns them to follow `N`.
- **Switch:** passes on one of its inputs, chosen by **index**.

## Cooking and errors

Only nodes whose parameters or inputs changed are re-computed ("cooked"). The status bar shows
the last cook time. A node that fails turns red; hover over it to see the error.

## Parameters and expressions

The parameter panel shows the selected node's parameters. Drag a number to change it, or
click it to type a value.

Right-click a parameter's label for these options:
- **Add expression:** a formula that is worked out when the node cooks. For a vector you can
  give one component its own expression, such as `size.y`.
- **Copy reference** / **Paste reference:** link one parameter to another node's parameter.
- **Set key at frame N**, **Delete key at frame N**, **Clear keys** and **Interpolation**:
  see [Animation](#animation-timeline-and-flipbook).
- **Promote to subnet** (inside a subnet): see [Subnets](#subnets-and-assets).

Expression examples:

```text
2 * sin($F * 0.1)
ch("../box1/size.y") / 2
rand(7) > 0.5 ? 1 : 2
fit($F, 1, 120, 0, 360)
```

- **Variables:** `$F` is the frame, `$T` is the time in seconds, and `$PI` is pi.
- **Functions:** sin, cos, sqrt, abs, min, max, clamp, lerp, fit, rand and noise, among others.
- **Operators:** comparisons and `condition ? a : b`.
- **`ch("path/param")`:** reads another node's parameter. Inside a subnet,
  `ch("../name")` reads a promoted parameter of the subnet.

If an expression is wrong, the parameter shows **Expression error:** with the reason.

## Attributes and the spreadsheet

Points can carry attributes that flow down the network: `N` (normal), `pscale` (size), and your
own float or vector attributes.

- **Attribute Create** sets an attribute to a value.
- **Attribute Randomize** gives each point a random value between a min and a max.
- **Point Expression** runs an expression for every point. It can use `$PT` (the point
  number), `$NPT` (the number of points), `$TX`/`$TY`/`$TZ` (the position) and `@name`
  (an attribute). Its **target** is the position or the attribute to write.

The **Spreadsheet** tab (next to Parameters) lists the selected node's points or polygons.
Click a column header to sort by it. Clicking a row highlights that point or polygon in the
viewport. Subdivide and PolyExtrude rebuild the topology, so they drop point attributes.

## Animation, timeline and flipbook

- **Keys:**
  - Right-click a parameter and choose **Set key at frame N**.
  - Once a parameter has keys, editing it sets a key at the current frame.
  - **Interpolation** makes a key smooth, linear or constant.
- **Timeline** (under the viewport):
  - **Space** plays and stops, and **Left**/**Right** step one frame.
  - Drag the slider to scrub. The slider marks the selected node's keys.
  - Set the first and last frame there; the range is saved with the network.
- **Flipbook...:** pick a folder and ProcForge saves every frame of the range as a PNG. If
  [ffmpeg](https://ffmpeg.org) is on your PATH, it also writes `flipbook.mp4`.

## Subnets and assets

- **Make a subnet:**
  - Select nodes and press **Shift+C** (or **Edit > Collapse into subnet**) to turn them
    into one Subnet node.
  - Double-click the Subnet (or press **I**, or click **Go inside**) to edit what's inside.
  - Press **U** (or use the path bar) to go back up.
- **Inputs:** inside a subnet, **SubnetInput** nodes bring in the geometry wired into the
  subnet's inputs.
- **Promote a parameter:** inside the subnet, right-click a parameter > **Promote to subnet**.
  The parameter then appears on the Subnet node, linked by `ch("../name")`.
- **Assets:**
  - **Save as asset** stores the subnet in your library (`%APPDATA%\ProcForge\assets`).
    Assets appear in the Tab menu.
  - On an instance the button reads **Save asset**. Saving again updates every instance;
    each instance keeps its own parameter values.
  - **Detach** makes an instance independent of its asset.

## Viewport

- **Mouse:** drag to orbit, **Shift+drag** or middle-drag to pan, and the wheel or right-drag
  to zoom.
- **Keys:** **F** frames the geometry and **H** returns to the home view. **W** toggles the
  wireframe overlay, **P** shows points and **G** shows the ground grid (also in the **View** menu).

## AI features

- **AI Copilot:** builds and edits the network from chat or pictures. See [AI Copilot](ai-copilot.md).
- **Pictures to model:** turns several tagged views of one object into one subnet per part.
  See [AI Copilot](ai-copilot.md#pictures-to-model).
- **MCP server:** lets external agents edit the network. See [MCP server](mcp-server.md).
