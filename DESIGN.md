---
name: capta
description: The look of the editor's window and the capture toolbar.
colors:
  bar: "#202020"
  stage: "#2E2E2E"
  menu: "#2B2B2B"
  line: "#3A3A3A"
  edge: "#505050"
  hover: "#383838"
  pressed: "#484848"
  text: "#F2F2F2"
  quiet: "#B8B8B8"
  disabled: "#707070"
  accent: "#FF8C00"
  accent-hover: "#FFA02B"
  on-accent: "#201400"
  chosen: "#4A3210"
  on-chosen: "#FFB04D"
  error: "#FF9C8F"
  mark-red: "#E53935"
typography:
  title:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "20px"
    fontWeight: 400
  action:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "14px"
    fontWeight: 400
  body:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "13px"
    fontWeight: 400
  note:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "12px"
    fontWeight: 400
  label:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "11px"
    fontWeight: 400
rounded:
  mark: "3px"
  control: "4px"
  bar: "10px"
components:
  button-main:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.action}"
    rounded: "{rounded.control}"
    height: "34px"
  button-main-hover:
    backgroundColor: "{colors.accent-hover}"
  tool:
    textColor: "{colors.text}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    width: "50px"
    height: "46px"
  tool-hover:
    backgroundColor: "{colors.hover}"
  tool-chosen:
    backgroundColor: "{colors.chosen}"
    textColor: "{colors.on-chosen}"
  tool-floating:
    textColor: "{colors.text}"
    rounded: "{rounded.control}"
    size: "40px"
  setting:
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.control}"
    height: "28px"
  bar-floating:
    backgroundColor: "{colors.bar}"
    rounded: "{rounded.bar}"
    height: "50px"
  tile:
    backgroundColor: "{colors.stage}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    width: "156px"
    height: "92px"
---

# Design System: capta

The values live in `crates/capta-editor/src/theme.rs`, and the look of marks in
`crates/capta-editor/src/marks.rs`. The capture toolbar in
`crates/capta/src/overlay.rs` draws the look of the window with GDI.

## Capture toolbar

At 100% scale the adjustment toolbar is 372 × 56 px, centred 12 px below
the region when there is room. Use a 7 px corner radius, 4 px padding and
2 px gaps between adjacent buttons. The dark grey background (#292B30)
separates the controls from the dimmed desktop.

Capture has a filled camera on orange. Edit uses a blue pencil and Scroll
uses a mint page with a vertical arrow. Each icon sits above a 12 px label
in English or Korean. Keep the width and height fields on one line between
two dividers. Select again and Cancel use icons alone.

## Overview

**Creative North Star: "The lit page"**

The capture is the only bright thing in the window. Around it everything is dark
grey and flat, so a figure on the page is easier to see than any button. The
editor continues the toolbar that is on screen during a capture, so that both
read as one program.

There is no ribbon, no side panel and no window of properties. Settings appear
only for the tool in use or the mark that is selected. The user chooses between
two layouts, and between two styles of marks, in the Display menu.

**Key Characteristics:**

- **Two rows** (the default): one row of tools with their names, one thin row of
  settings, the image, one status line.
- **Floating tools:** the image has the whole window, and small bars of icons lie
  over its edges.
- Orange means chosen, selected, or the thing to press when done.

## Colors

The app icon uses teal capture brackets around a white C with a teal dot on a dark
teal background. Export `assets/capta.svg` to `assets/capta.ico` at 16, 20, 24,
32, 40, 48, 64, 96, 128 and 256 px.

The editor controls use neutral greys and one orange.

### Primary

- **Capture orange** (#FF8C00): the Copy button, the button that carries out a
  crop or cut-out, a switched-on check, and what is selected on the image.
  Text on it is near-black (#201400).
- **Dim orange** (#4A3210 with #FFB04D on it): the chosen tool or setting.

### Neutral

- **Bar** (#202020): both rows, the strip, the status line and floating bars.
- **Stage** (#2E2E2E): behind the image.
- **Line** (#3A3A3A) between parts of the window and around floating bars, which
  nothing else sets apart from a dark image. **Edge** (#505050) around controls
  and menus.
- **Text** (#F2F2F2), **quiet text** (#B8B8B8) for hints and sizes, **disabled**
  (#707070).
- **Error** (#FF9C8F): messages that need the user.

Colours of marks are content and not part of the interface: eight inks, red
(#E53935) first, and five lighter ones for the highlighter.

### Named Rules

**The One Orange Rule.** If something is orange, it is chosen, selected or the
next thing to press. Nothing is orange as decoration.

## Typography

Segoe UI, with Malgun Gothic for Korean. Text on the image uses the same two, in
both styles.

### Hierarchy

- **Title** (20 px): only "Start with an image" in the empty window.
- **Action** (14 px): the Copy button.
- **Body** (13 px): settings, and the text in the empty window.
- **Note** (12 px): the status line, messages, and what a setting means, beside it.
- **Label** (11 px): the words under a tool or a tile.

## Layout

Both layouts hold the same controls in the same order: bring an image in, mark
it, change the image, undo, save, and Copy at the right end. The strip of recent
captures is 118 px high along the bottom when it is open. The window is never
smaller than 820 x 420.

What a control says may change, but its place and width stay, as when Copy reads
"Copied" for 1.5 s.

### Two rows

- Tools 58 px, settings 40 px, status 28 px. The image has the rest.
- From 1050 px on, every button has its name under it. From 928 px on, which is
  half of a 1920-pixel screen, only the tools do. Below that the names are in
  tooltips.

### Floating tools

- Bars are 14 px from the edge and 10 px from each other. Images come in at the
  top left, undo, save and Copy are at the top right, the tools are in the middle
  below, and the zoom and Display at the bottom right.
- The settings of a drawing tool are just over the tools. Beside the mark just
  drawn they would lie where the next one often goes.
- With Select, settings lie beside the selected mark: under it, or over it if there
  is no room or if it points down. On a mark that leaves no room they lie at its
  lower edge, clear of the handles there.
- Settings keep their place and width while the pointer is on them, so that a
  second click never goes to the image.
- All settings hide during a drag.
- News, and how to use the tool that was chosen, are in the middle at the top.
- An image that fits is clear of the bars. While a tool is chosen it also makes
  way for the settings, if it would reach under them.
- There is no status line. The size of the image is in the zoom's tooltip, and
  "Image border" in the Display menu.

## Elevation & Depth

Flat. Parts are told apart by the step from bar to stage. Only what lies over
other things has a shadow: menus, tooltips and floating bars.

## Shapes

Controls have 4 px corners, check boxes 3 px, floating bars 10 px. Icons are
outlines with one stroke of 1.5 on a grid of 20, white, or in the colour of the
text beside them.

## Components

- **Tool:** icon over its name, 50 x 46, or 34 x 46 without the name. In floating
  bars 40 x 40, and 34 x 34 at the top. Hover #383838, pressed #484848, chosen dim
  orange.
- **Main button:** the only filled button in a row. One is Copy, and the settings
  have one while a crop or cut-out waits.
- **Setting:** a word, 28 px high, chosen like a tool. A check box for on and off.
- **Swatch:** a 16 px disc with a thin grey edge. Black, the colour of the bar,
  is a smaller disc in a wide light ring, so it does not look empty. The chosen
  one has an orange ring. A floating bar shows only the colour in use, and a click
  on it opens the others.
- **Tile:** a picture to choose with a caption under it, in the strip and in the
  Display menu. The chosen one has a 2 px orange edge.
- **Settings** uses a gear at the right end of the status line or beside the
  floating language button. Global shortcuts and Capture share one draft.
  Keep the Windows keyboard settings link next to the Print Screen advice.
  Apply and Cancel stay in the same place on both tabs.
- **Language:** a quiet, fixed-width text button names the other language in its
  own script. It sits beside Display in the status line, or to the left of Undo
  in the floating bar. Switching keeps the current tool, document and zoom.
- **Recent:** right-click a capture for actions on that capture. Move to Trash
  comes last, separated from Open and Add. The leftmost button stays put as
  thumbnails scroll. It switches between Recent and Trash. In Trash each
  caption says Restore, and clicking the thumbnail restores it. Ctrl-click
  toggles a thumbnail and Shift-click selects a range without changing the
  canvas. Checked thumbnails get an orange ring and a check in the upper left.
  Right-clicking one offers a group action with the count.
- **Background** sits immediately left of Display. Its square shows the fill
  or a checkerboard. Floating tools use just the square. A check marks the
  current choice in the menu. The canvas checkerboard uses 10 pt squares at
  every zoom level. The paper behind balloon text stays white.
- **Display menu:** opens from the two sliders at the bottom right. The layouts are
  the window in small, and the styles are marks drawn by the same code as the
  image. A choice shows at once and leaves the menu open, to compare.
- **New and add:** a blank page starts a new image, and a plus adds to this one.
- **Focus:** a 2 px white ring inside any control reached with the keyboard.
- **Disabled:** grey, in its place, with its tooltip.

### Marks

An image has one style. Highlight, black-out and the seam of a cut-out look the
same in both.

| | Red pen (the default) | Solid |
| --- | --- | --- |
| Box | One line round it that ends past its start | An even line with 6 px corners |
| Arrow | Bends upwards, with an open head | Straight, with a filled head |
| Number, letter | In a drawn ring, on white | On a filled disc, white or, if the disc is light, dark |
| Check | A tick alone | A tick on the disc |
| Text | Coloured words on opaque white with 4 px corners, no border or blur, and a bent arrow | Dark words on a white card, and a line that ends in a dot |

Lines have a white edge of 1 to 1.75 px, so that they show on dark and on red.
Words have a contrast of at least 4.5 against the white behind them in all eight
colours, and digits at least 3 on their disc.

## Do's and Don'ts

### Do:

- **Do** give a new control a name for its tooltip and for screen readers.
- **Do** say what a drag or a key will do next, in the status line or the message
  that takes its place.
- **Do** put settings that belong to a tool with the other settings, in both
  layouts.
- **Do** check a new row at 960 and at 820 px, and floating bars at 820 x 420.
- **Do** check a change to a mark on white, on black and on a red page.

### Don't:

- **Don't** use orange for something that is neither chosen nor the next step.
- **Don't** add a second filled button to a row.
- **Don't** open a dialog for a setting, or to confirm what undo can take back.
- **Don't** move or resize a control because its text or state changed. In a
  floating bar that would move all the others too.
