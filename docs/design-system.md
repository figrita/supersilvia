# Design system

## Where it comes from

The palette and the editor's geometry came from a design mockup of silvia's editor, an
HTML and CSS project kept outside this repository. The files in it that mattered:

| Path | Contents |
| --- | --- |
| `colors_and_type.css` | the anchors, saturation ladder, type, radii, spacing |
| `ui_kits/editor/styles.css` | node, port, wire, s-number, s-color, menu, modal geometry |
| `ui_kits/editor/*.jsx` | component structure |
| `design_handoff_silvia/screenshots/**` | rendered reference images |

supersilvia is egui, so markup does not transfer. **The token layer does**, and
`src/ui/theme.rs` is that layer — the only place a color is defined. Two things there do
not derive from the anchors. The three audio band colors are literal red, green and blue,
because a convention is what makes a dot legible without a label —
[media.md](media.md#the-scope-on-the-node) says why. The other is
[the danger color](#one-danger-color).

## Eight anchors

Everything derives from eight HSL anchors plus a lightness ladder. **Neutrals are near gray**: the
theme's hue at 15% of its saturation and never above 5%, so the chrome does not color the eye
judging the picture beside it, and a look is told by its accents and its ports. Setting
`main.s = 0.0` yields a genuinely grayscale theme; a test asserts `r == g == b`.

The default is the canonical **vapor** preset:

| Anchor | HSL | Role |
| --- | --- | --- |
| main | 186, 84%, 58% | UI, cyan |
| number | 277, 84%, 58% | number ports, violet |
| color | 330, 81%, 60% | color ports, magenta |
| event | 45, 91%, 57% | action ports, amber |
| solid | 115.5, 84%, 58% | solid ports, green |
| text | 222, 95%, 72% | text ports, blue |
| sound | 187.9, 86%, 53% | sound ports, cyan |
| notes | 300, 95%, 80% | notes ports, lilac |

A whole re-theme is eight colors. That is the visual expression of the same discipline as the
compiler: one parameter, everything else derived.

**The solid and text anchors are set by hand in every preset.** silvia has neither port, so the
colors are this editor's own. One derived from the other anchors lands on the number port's
color in looks whose anchors are near gray or close together. A test holds each a visible
distance, in OKLab, from every other port's color in its preset.

**A sound has a color of its own**, though it is made of numbers: it goes into no number input without a node
between, and one color says two ports can be cabled. The sound and notes anchors are silvia's audio and MIDI
ports' where those stand apart from the preset's others, and the color furthest from the rest where they do not.

**A cable reads on the canvas in every look**, at 3:1 or better, which a test holds. The
anchors silvia gives `mountain`, `gothic` and `coralreef` were too dark for it, and are lifted.

## Three heights, one light

The chrome is lit from above, and everything in it is at one of three heights. `ui/surface.rs`
draws them and nothing else does.

| Height | What is there | How it is drawn |
| --- | --- | --- |
| lowest | the canvas | `Theme::canvas`, the darkest ground, shaded for 10 px where a bar or a panel meets it |
| raised | bars, panels' headings, nodes, buttons, selects, caps | a shade lighter at the top than at the foot, a 1 px light line along the top edge, a dark outline in `Theme::edge` |
| recessed | numbers, text fields, tick boxes, dials, tracks, pictures | `Theme::well`, shaded for 5 px under the top edge, and for a panel's picture or a fader a light line on the lip below |

**All of it is flat triangles.** A shade is one mesh of a rounded rectangle's own corners with a
color at each, so it covers the pixels the plain fill did and nothing is blurred. The node's
shadow is the only blur on the canvas.

**A menu's entries stay flat on the menu.** They are a list, not buttons.

**A link is the main color, lifted where it is too dark to read.** `Theme::link` raises its
lightness until it is 4.5:1 on a panel, which a test holds in every look. A deck's workspace, a
problem's *go*, a name in the Status box and egui's own links wear it.

**And they are eight colors you can actually reach**, which was not true until the
Preferences window existed.

`Edit ▸ Preferences…` puts the eight colors up as eight `s-color` swatches, with silvia's
sixteen presets under them. The editor re-tints as you drag a picker. See [the Preferences
window](ui.md#the-preferences-window).

Two image snapshots in `tests/ui.rs` hold the claim above: the same graph under two presets.
A color that did not come from one of the eight shows up there as a pixel that refused to
move.

The eight colors above are the default, and the default is a preset — silvia's `vapor`,
rounded when the palette was first ported. silvia's own default look is `vanilla`: green
number ports, orange color ports, violet event ports. It is one click away.

**`UniformNumber` did not get an anchor of its own.** A uniform number is a number the CPU holds
rather than a different kind of quantity, so `src/ui/theme.rs` derives it from the number hue,
the same color exactly, and the diamond is what tells the two apart. A
ninth themeable color would say they are unrelated, and would make a re-theme nine colors to
express a distinction the shape already carries.

**The tokens beat the comments.** The hexes in the design system's CSS comments are the
colors its HSL tokens were rounded *from* — `hsl(186,84%,58%)` is `#3adcee` where the
comment reads `#3adfed`. The tokens are what the theme system interpolates, so the tokens
win. A test pins the six it has.

## One danger color

`Theme::danger` is `#ff5c4d` in every look, and `Theme::danger_ground` is a raised panel's
ground tinted 18% toward it. It says two things and no third: **something failed**, and **the
show is black** — Blackout while it is on. A warning, Freeze, a MIDI binding, a pause, a running
recording and the selection are the accent or the primary.

**It never stands alone.** It is near a port color in some looks, so a triangle (`Icon::Warning`,
or `▲` in the Status box, which is text) or a two-pixel edge comes with it. A field that will not
commit wears it as its border, and a mistake in a formula adds a line saying what is wrong. A test measures it
against every ground it is drawn on in every preset: 4.5:1 or better on the panels, 4:1 on the
lighter of a node's two row bands, and 3:1 on its own tint, where the words are in the ordinary
ink.

## Component rules worth stating

These are things the handoff specified that a reasonable person would guess wrong:

- **Node layout is header, then all inputs, then all outputs, then all options**, each its
  own block with alternating row bands that restart at each one — `.node-inputs` and
  `.node-outputs` are stacked sections in a column-flex node, not a left column beside a
  right one, and the option rows are a third such section under them. **Inputs and outputs
  are not full width.** Each insets 4px (`ROW_BLOCK_INSET`) away from the
  port side — the near edge, where the port hangs off it, stays flush to the node's true edge
  — and rounds that far corner by 3px (`ROW_BLOCK_RADIUS`) on its own first and last row only,
  reading as a slab short of the edge rather than the full row. Options carry neither inset
  nor per-row rounding. `canvas::row_block` is the one function that answers where a row's own
  background sits, so the fill, a label's room and a control's slot cannot disagree about it.
- **Shape carries the type alongside color**, so the distinction survives a grayscale theme and
  a colorblind viewer. Five shapes: an action port is a rounded square, a uniform number port
  is a diamond, a list port is two overlapping diamonds on one level, the second a little to
  the right and edged darker so the pair stays two, a text port is a thick plus, and everything
  else is a circle. An input
  that takes a list is drawn as one even while a single number feeds it — a maths node's, an
  HSLA's — since a single number is a list of one; a field makes it a circle. **An unconnected input is a ring, not a filled
  dot** — the one thing silvia's uniformly filled ports do not say. Its interior is not empty
  canvas: it is a hole, the port's own hue sunk to `Theme::port_hole` (`s * 0.5`, `l = 0.12`),
  filled edge to edge under the stroke rather than a second, smaller dot floating inside a
  transparent ring. **A filled port is flat, not a bead.** silvia's `linear-gradient(140deg,
  ...)` on `.port` was tried as one small offset circle standing in for the gradient's
  highlight — then removed outright, because the shine looked bad. See
  [decisions.md](decisions.md#a-filled-port-is-a-flat-shape-no-highlight).
- **Corners are tight: 5 px on a node, 2–4 px on everything else.** A tab is sharp,
  rounded on its top two corners only, so it reads as joined to the canvas below it — fill and
  border by the one radius, since a border rounded on a corner the fill left square puts the
  fill outside its own line. The active tab's lit top edge is held in at each end by that same
  radius rather than running the full width and squaring the two corners off again.
- **Below half size a node is a tint, an icon and a name**: 38% of its first output's port
  color over `bg_sunken`, with the name in the strong face in `text_primary`. It is the one place
  a port's color fills a node, and the one text on the canvas that does not scale with it. See
  [ui.md](ui.md#a-node-zoomed-out).
- **A title bar is plain gray**, `Theme::title_bar`. What a node makes is said by its ports; a
  bar tinted with it was tried and rejected.
- **A node casts a small shadow**: the window shadow's color, 2 px down and 7 px of blur, laid
  under the body as a real `epaint::Shadow`, scaled by the zoom, behind the `node_shadow` preference. silvia's `box-shadow: 0 0 8px` was
  first tried as three concentric strokes stepping outward with falling alpha, to dodge a true
  blur's per-node tessellation cost, and that approximation was rejected outright. See
  [decisions.md](decisions.md#a-nodes-shadow-is-a-real-one-or-none-never-an-approximation-of-one).
- **A groove marks where a node's sections meet.** Between two non-empty sections — inputs to
  outputs, or either to options — a two-hairline groove (`Theme::edge` above a lighter line)
  stands in for silvia's `<hr>` (`border-top: 2px groove`), which a browser renders as a line
  carved into the surface rather than a flat one. This one is kept: a groove border is two flat
  tones, not a blur, so the same shape a browser paints is the same shape drawn here.
- **A tab says which one it is with the primary anchor and nothing else**: the active tab is
  `Theme::canvas`, with a two-pixel `primary` line along its top edge and no line under it, so
  the canvas opens up through the bar into it. An inactive one lies raised on the bar in
  `bg_secondary`, `bg_hover` under the pointer. Every one of those is a neutral off the
  ladder in `ui/theme.rs`; no color is written anywhere else.
- **A cross-workspace tag is a chip in its cable's color, not a badge of its own.** 18 px
  tall, sharp at `RADIUS_SM`, 6 px of padding, 12 px clear of the port and of the next tag,
  elided past 132 px. Its ground, outline and label are the port's own hue at three
  lightnesses — `tag_fill`, `tag_border`, `tag_text` in `ui/theme.rs` — so it re-tints with
  the eight anchors and reads as the cable it stands in for. A tag naming a closed workspace
  is the same chip multiplied by `TAG_CLOSED`; closed is still in the project, so it is
  quieter rather than absent.
- **A key is a cap.** Wherever a key the hand presses is named — the keyboard shortcuts window
  first — it is drawn as one, `ui/keycap.rs`: a rounded cap at `RADIUS_SM`, its legend in
  `text_primary` on a `bg_interactive` face with a 1 px `border_normal` outline, lifted 2 px
  over a `bg_sunken` base that shows only as the thicker, darker edge along its bottom. **Only
  a key with a legend printed on it is a cap**: a letter, a digit, a symbol, a modifier, Esc,
  Tab, Enter, an arrow, a function key. The space bar carries none, so `Space` stays a word,
  and so does every gesture of the pointer's — *drag* and *click* are not keys. A chord is its
  caps joined by a muted `+`, which a Mac leaves out as it writes `⌃⌥⇧⌘` chords; alternatives
  are joined by a `/` and a run by a `–`. The caps are paint, so a row keeps its keys' text as
  its accessible name.
- **An icon in the chrome is painted, never typed.** The `+` and the chevron at the end of the
  tab bar, an s-number's `−` and `+`, a panel's fold arrow, a submenu's and a category's
  triangle, the Nodes button's, a warning, a fault's `!`, a status line's dot and ring, the
  project tab's frame, a loopback's arrow: each is geometry out of `ui/icon.rs`, centered on
  the rect it is given and sized from it, in the ink egui gives the widget's text, so hover,
  press and a disabled `Ui` read as they do on words. A stroke is a whole number of physical
  pixels at the interface size, centered on a pixel or between two to suit, so a line is crisp
  rather than smeared across two rows. A glyph would sit on its own face's baseline at its own
  advance — a text face's `+` low, a symbol face's `▾` high — and never in the middle of its
  button. The widget keeps a name saying what it does (`add workspace`, `all workspaces`),
  which is what the tree, a test and the agent-driven layer find it by. Words, numbers, a
  key cap's legend, the Status box's character grid and the library's emoji are text, and stay
  text.
- **A select hugs its value.** The handoff's `.node-option select` is a native `<select>`:
  raised in `bg_interactive` with a 1 px `Theme::edge` outline at `RADIUS_SM`, `primary_muted`
  on hover and `primary` plus a ring on focus. Two things follow from *native* that a
  reimplementation drops by default and this one does not. It is **the width of its content**,
  never a fixed box — so a short choice takes the room a short choice needs and a file path
  takes whatever is left of the row, elided at the end that says least. And it has a
  **chevron**, which is the whole of what separates a select from a button; ours is painted
  rather than typed, because a glyph is the one thing a font fallback is allowed to turn into
  `◻`. The row it sits in is `OPTION_ROW_PITCH`, which is **tighter than the handoff's**: an
  option is set once and then read, and a `video` node has four of them.
- **A resolution is a shape and a short side**, not a list of sizes: the [resolution
  picker](ui.md#options-and-the-file-button) is a select's box holding a painted rectangle of
  the picture's shape, and its popover a strip of ratios each painted as a rectangle of its own
  shape — `bg_tertiary` at rest, `bg_hover` under the pointer, a `primary` outline around a
  tint of it when chosen — over one row of short sides.
- **Text is Inter at a 12 px base**, headings Inter Medium. Monospace is kept for what is
  read column by column: a path, a MIDI message, the Status box. See
  [Fonts](#fonts-and-why-five-are-vendored).
- **The canvas is compact.** Every size is the least that holds its text and its target at
  zoom 1: a 180-wide node, a 22-point header, 20-point port and option rows, 26-point control
  rows, and an s-number of 84x20. A screen holds more of the patch, and there is less chrome
  to read past and to draw.
- **The on-node render is a defined component**: 216x122, flush to the node's bottom corners.
  That is why an Output node is 216 wide where others are 180. A handful of other nodes are
  216 too — `NodeDef::width`, for a node whose longest row does not fit 180; see
  [decisions.md](decisions.md#a-node-may-declare-a-wider-body).
- **The pointer says what a press does**: a hand over what clicks, a grab over what carries,
  a resize over what scrubs, a crosshair over what aims. The table is in
  [ui.md](ui.md#interaction-rules).
- Wires are 2.5 px data, 1.5 px dashed action, in a less saturated version of the port color; an
  action's is lighter too.
- The editor background carries a **20 unit** dot grid. `GRID_PITCH` is 20 *world* units, so
  it is 20 px only at zoom 1; the world pitch quadruples whenever the on-screen pitch would
  fall below `MIN_GRID_SCREEN_PITCH` (18), which is below about 0.75 zoom. See
  [ui.md](ui.md) for why the dot count has to stay bounded. The dot is near gray at a
  low alpha — bright enough to read as a grid, because the grid is what says where the plane is
  and how far you have panned, and quiet enough to stay behind the patch.

## Fonts, and why five are vendored

`theme::fonts` builds the stack. **The text face is Inter**, Regular for text and
Medium as the family `theme::STRONG` for headings: `theme::ui_font` and `theme::strong_font`
name them. Monospace is Hack, vendored rather than taken from egui, for what is read column
by column — a path, a MIDI message, the Status box — and nothing else.

Inter is cut by `scripts/text-fonts.py` from the variable face: an instance per weight,
its **digits pointed at the tabular figures its `tnum` feature names** so a live number never
shuffles sideways (egui has no shaper to turn on `tnum`), and the cut **text only** — Latin, π, punctuation and the figure
space. It goes first in the proportional family, and because it carries no arrows, shapes or
symbols, every icon still falls through to the face that drew it before.

`eframe`'s `default_fonts` feature is off, egui's own default feature along with it, so egui
supplies **nothing**: Ubuntu, Hack, its own subset of Noto Emoji and emoji-icon-font, four
faces and about 1 MB, are not in the binary at all. `theme::fonts` carries the whole stack
instead, built from `FontDefinitions::empty`, because the alternative was egui's own Noto
Emoji subset — 887 codepoints against the whole face's 1,496 — and an icon outside it drew
as `◻`, silently, visible only to whoever opens that menu.

Five faces are vendored into `assets/fonts/`:

| | | |
| --- | --- | --- |
| `Inter-Regular.ttf`, `Inter-Medium.ttf` | 38 KB each | the text face, cut and given tabular digits by `scripts/text-fonts.py`. OFL |
| `Hack-Regular.ttf` | 302 KB | the monospace face, taken whole from egui's own crate source (`epaint_default_fonts`), the one file of its four this build still needs. MIT + Bitstream Vera |
| `NotoEmoji-Regular.ttf` | 869 KB | the whole face, where egui carried a subset. Icons in the library fall outside that subset. OFL |
| `NotoSansMath-Subset.ttf` | 87 KB | Noto Sans Math cut to the symbol blocks by `scripts/subset-fonts.py`. `∿` for Sine, and `⬓` — the half-height, worldspace's length unit, on every transform control. OFL |

Vendored rather than read from the system, so an icon that renders here renders everywhere. The one in
`assets/faces/` is for words on a picture and not the interface's
([media.md](media.md#words-as-a-picture)).

**The two symbol faces are appended as the last fallbacks, deliberately.** epaint walks a family in order and
moves on when a face lacks a glyph, so every character that renders today still comes from
the face it comes from now, and these are reached only where the alternative is a box.
Inserting them earlier would silently restyle glyphs that already work.

**A variation selector is not free.** epaint's `invisible_char` list stops at U+206F, so
U+FE0F has no glyph and draws the replacement: `⚖️` renders as the scales *and* a box. Paste
the bare emoji.

`every_character_the_registry_draws_has_a_glyph` in `tests/ui.rs` is what keeps this true —
it walks every icon, label, tooltip, port key, unit and option choice in the registry. Its
oracle is `glyph_width`, not `has_glyph`: `has_glyph` is `resolve_face(c) != replacement_face`
and the replacement face is just the first one carrying `◻`, which is Hack — so it answers
"no" for most symbols Hack itself provides.

### Icons

**A node's icon is in color, from one sheet of [Twemoji](https://github.com/jdecked/twemoji).**
epaint has no COLR, CBDT or sbix support and its text is one coverage atlas, so no font can
bring color. `ui::emoji::paint` draws a quad on `assets/emoji/sheet.png` instead, everywhere a
node's icon stands: its header, the zoomed-out node, the Nodes menu, the browser, the
conversion menu, a cable's tag and the minimap. `scripts/emoji-sheet.py` writes the sheet and
its index (`ui/emoji/cells.rs`) from the icons `src/nodes` names; **run it when a node's icon
changes**.

- **One texture for all of them.** An icon between two runs of text is a draw call of its own
  and splits theirs in two: with 112 nodes on a 3440 by 1440 canvas that is 370 more draws, and
  0.08 ms on an Intel integrated GPU (`examples/editor_bench.rs`, its `Icons` row).
- **Three sizes of each**, 72, 36 and 18, since egui makes no mipmaps. The smallest that covers
  the icon is the one sampled, and the quad is put on whole pixels, so an icon at zoom 1 is the
  art itself.
- **Its darks are lifted.** Twemoji is drawn for a white page, and its near-black is this
  editor's own gray: unlifted, a television is a screen with no case.
- **A symbol stays a glyph** in the text's color: `∑` and `▦` are not emoji, and `➕` and `➰` are
  all one near-black in Twemoji. An icon the sheet does not have falls back to it too, so a new
  node's is drawn in one color rather than missing.

**No two nodes wear the same icon** (`no_two_nodes_share_an_icon`): it is what tells one from
another in a menu or on a zoomed-out canvas. A category may share one with a node.

An icon beside text is `theme::ICON` square, 18 points beside 12-point text: an emoji carries far
more detail than a letter, and at the text's own size it is a smudge. In a menu row the icons
share a center line and the labels an edge (`browse::paint_row`). An icon inside a line of text,
as MIDI's rows name a node, is the font's glyph.
