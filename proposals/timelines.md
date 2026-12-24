# Proposal: timelines

**Status: steps 1 to 4 are built**, but for cycles and for lanes on a patch's knobs, which are open.
A timeline is a video editor inside the
project: clips, pictures, sound, words and live patches on rows, cut together and saved as a
finished video. [timelines-mockups.html](timelines-mockups.html) is what it looks like.

What it stands on is agreed and stays in
[docs/decisions.md](../docs/decisions.md#a-timeline-and-a-viewport-over-one-parameter-address-space):
one address space with four writers, keyframes are document and values are derived, connection >
lane > manual, Read/Off/Write. What is built is described in `docs/`.

## What it is for

In the order they matter:

1. **A finished video.** A music video, a visualizer, a cut of last night's recording.
2. **Short upright video**, with words on it, for a phone.
3. **A looping GIF** or a loop of video.
4. **A set**, automated and jumped through live. It is the same object, and it is last.

An ordinary editor does the first three with footage alone. What only this one has is that **a
live patch is a clip**: it sits on a row beside the footage, is trimmed and faded like it, hears
the soundtrack, and is drawn at the size of the export and not at the size it was recorded.

## What it weighs

The program stays about the size it is and starts as fast as it does.

| | already in the program | to add |
| --- | --- | --- |
| reading and seeking video | GStreamer, all-intra copies, any frame at one cost | nothing |
| pictures and GIFs | the decoders the nodes use | nothing |
| words | the Text node's rasterizer | nothing |
| layering, fades, wipes | the renderer, the mixer's blends | shaders |
| writing MP4, WebM and GIF | the render job and its encoders | nothing |
| sound in the file | the render and the recording have it, from the one mix | nothing |
| hearing several sounds at once | the monitor mixes any number, in stereo | nothing |

The sound encoder is libav's own, in the library every package carries. What is left is this repository's own code, so the budget is **one megabyte on each
package**, checked by the release build. For scale, the last release's downloads were 11 MB on
Linux, 32 to 35 MB on macOS and 43 MB on Windows, and the Linux one is 27 MB with its GStreamer
inside.

A project without a timeline pays nothing. Opening one reads its list of clips; the strips of
frames and the waveforms come from the project's `cache/`, off the frame thread, and a clip shows
its name until they do.

**What would break this is left out**: speech recognition for automatic captions (a model is 75 MB
and up), stock music and effects, frame interpolation, and anything that needs an account.

## The tab

`WorkspaceKind::Timeline`, made from the `+` on the tab bar beside a new workspace. The whole tab is
the timeline. It has four parts, and the first is the one already there:

- **Media**, at the left, as under the Main Input today, with the project's Outputs in it as well.
- **The viewer**, in the middle: the picture at the playhead, with handles on the clip selected.
- **The clip**, at the right: what the selected clip has to set, as rows with the same number
  element every node has. With no clip selected it is **the timeline**: its frame and rate, and
  the Output's own buttons and sections, as [below](#a-timeline-is-an-output).
- **The rows**, along the bottom, with the ruler, the transport and **Export…**. The line above them
  is dragged, and the picture folds away so the rows have the whole tab.

In the document a timeline is one node, an Output whose one value is its clips, alone on a workspace
with no canvas. Nobody sees it as a node; it is what makes it an output, saved, undone and duplicated
with no code of its own. It holds references into the one graph and the project's media, so it is
exported with the patches it plays and the files on it.

## Rows and clips

```rust
pub struct Timeline {
    pub frame: (u32, u32),      // 1920×1080, 1080×1920, 1080×1080 or typed
    pub fps: Fps,               // 30, or 30000/1001
    pub rows: Vec<Row>,         // front first; sound under pictures
    pub marks: Vec<Mark>,
    pub looping: bool,
    pub range: Option<(Frames, Frames)>, // what plays and is exported; all of it where none
}

pub struct Row {
    pub id: RowId,
    pub kind: RowKind,          // Picture or Sound
    pub name: String,
    pub clips: Vec<Clip>,       // in order, by their start
    pub off: bool,
}

pub struct Clip {
    pub id: ClipId,
    pub source: Source,         // Video, Picture, Sound or Output: a file, or a patch, live
    pub start: Frames,          // on the timeline
    pub length: Frames,
    pub from: f64,              // seconds into the source
    pub speed: f64,             // negative plays backwards, 0 holds a frame
    pub fade: (Frames, Frames), // in and out
    pub link: Option<u32>,      // a video and its own sound share one
    pub enter: Method,          // how it comes in over the clip before, where they overlap
    pub fit: Fit,
    pub blend: Blend,
    pub mirror: bool,
    pub knobs: BTreeMap<Knob, f64>, // position, scale, turn, opacity, crop, feather, round, volume
}
```

**Time on a timeline is counted in frames**, so a cut lies on a frame and two clips that meet leave
no gap of a rounding error. The end of a timeline is the end of its last clip.

**There is no media track beside the clips.** A file dropped on a row is a clip. The earlier shape
of this proposal had an Output as the only clip and brought files in last, through tracks bound to
inputs; for cutting video that is backwards.

**A clip stays where it is put.** Taking one out leaves a gap, and moving one moves no other. What
moves the rest of a row is a command a hand gives each time: closing a gap, freezing a frame.

**Unless Ripple is on**, a switch beside the magnet: then every edit pushes or pulls what comes after
it, and leaves no gap and no overlap. It is off to begin with. Two things keep it small:

- **An edit names every clip it changes.** `Command::EditTimeline` carries each clip as it will be,
  and applies them as one step or not at all. A plain move carries one clip, a rippled one carries
  the rest of the row, and nothing else tells them apart.
- What a gesture changes is worked out by one function from the timeline and the gesture, with the
  switch on or off. The picture under the pointer while dragging is drawn from the same answer.

Everything on the other rows goes with the picture it begins over, and what is linked to a clip goes
with it.

**A row holds one clip at a time**, but two neighbors may overlap, and **the overlap is the
transition**. Drag one clip's edge over the next and they cross-fade; click the overlap to make
it one of the mixer's wipes, a push, a cover, a dip or a zoom through. Choosing one for a clip that
only touches the one before makes the overlap, about the cut and moving nothing else. A new clip
never makes one: it goes after the clip it is dropped on. There is no transition object to add, lose
or line up. A clip on its own comes in and goes over its fades the same way: it fades, slides, rises,
pops, zooms or spins.

**A picture of another shape than the frame** fits inside it, fills it, or is its own size, by the
clip's **Fit**. **Blurred behind** fits it inside and fills the frame behind it with the same
picture, blurred and a little darker, as a wide video is shown on an upright phone. The two are
one picture: they fade, cross and come in together. The handles, Scale and Turn are for the one in
front.

### The gestures

| | |
| --- | --- |
| drag from Media, or from a file manager | a clip where it is dropped, or after the clip it is dropped on; a file from outside is imported on the way. Of a file with a part marked on its card (`I`, `O`), that part |
| the same with `Alt`, onto a clip | the clip shows that file instead, and keeps all else |
| drag its middle, its end | moves it, trims it |
| `S` | cuts what is under the playhead, on the selected clips or on every row |
| `[` and `]` | bring the start or the end of the same clips to the playhead |
| `Delete` | takes it out and leaves the gap |
| `Shift`+`Delete` | takes it out and closes the gap |
| `B` | Ripple on or off: with it on, what comes after an edit moves with it |
| *Freeze frame* | cuts at the playhead and puts two seconds of its frame between the halves |
| *Transition* | how a clip comes in from the one it meets: a cut, a cross-fade, a wipe, a push |
| *Cut to the beat* | the selected pictures one after another, each for one, two, four or eight beats of the music |
| *Select from here on* | every clip from there on, on every row, to move together |
| right-click a gap | closes it: what is after it on the row, and its sound, comes back |
| drag a corner at its top | a fade |
| drag the line on a sound | its volume, at the playhead where it moves |
| `Alt` and drag its end | stretches it: the speed changes and not the part played |
| `Ctrl` and drag its middle | slips it: another part of the file, in the same place |
| `Ctrl` and drag a cut | rolls it: both edges together |
| `Alt` and click a row's eye or speaker | only that row of its kind, and again for the others back |
| drag the line under a row's name | makes the row taller or shorter; double-click puts it back |
| `Space` | plays and stops, while a timeline is in front |
| `J`, `K`, `L` | back, stop and on; again the same way is twice as fast, to eight times |
| Left and Right, `Home`, `End` | the playhead a frame, to the start, to the end |
| Up and Down | the playhead to the cut or the mark before or after |
| `Alt` with Left and Right | the selected clips a frame, up to a neighbor |
| `M` | a mark at the playhead |

Edges catch on other edges, the playhead, marks and **the beats of the soundtrack**, which the
analyzer already finds. Every gesture is one command and one undo step. All of this is an ordinary
editor's, on purpose: a hand that knows one knows this one.

### Dropping a file in

A file is converted once, on import, to a copy in which any frame can be reached at one cost. That
is what makes scrubbing exact, and it takes a while and some disk: twelve seconds of 1080p is about
25 MB. **The clip can be used while that happens.** Its length and its first frame are known at
once, so it is placed, trimmed and cut straight away, and it shows a still with a bar on it until
its copy is ready. An export waits for the copies it needs and says so.

## A patch on a row

An Output is dragged on from Media like a file. Its clip has no length of its own, so it is as long
as it is made.

**The playhead is the time.** Everything in a patch that moves reads the one clock, and the
timeline drives it, so a patch at ten seconds looks the same wherever its clip begins, and trimming
a clip never shifts what is in it. A soundtrack reaches the patch as the Main Input's file does
now, so what reacted live reacts in the render, to the sample.

**An Output that no clip shows at the playhead is not drawn**, so a timeline of forty patches costs
what the two on screen cost. One that remembers earlier frames is started
a second before its clip, or as long as its render warm-up says.

**An Output may be on a timeline as often as wanted**, so a patch can be cut into pieces. The
pieces are one patch at different moments and not copies of it.

### Make a patch of a clip

Right-click a clip, **Make a patch of it**: a workspace opens with that clip in it, cabled
into an Output, and the clip on the row is shown **through** that Output. Put anything between the
two. The node is **Clip**, a Source that gives whatever part of the file the timeline is showing, at the
file's own size and before the clip is placed, cropped or faded. The
clip stays the clip: its trims, its cuts, its speed and its place are the timeline's, and taking the
patch off leaves it as it was.

**Words come on the whole frame**, transparent, with the words in the middle at their own size: every
line of them is another size, and an Output has one. So a patch can put something round them. The
handles and the crop are the frame's then.

A patch with a Clip in it is an effect. Dropped on a clip it goes on that one too, and a clip that is
cut or copied keeps its own. Clips that cross-fade through one patch are each their own picture on
every frame of the crossing, and one number in the patch turns it for all of them.

**The timeline is in front while a patch of it is.** Play and `Space` play it there, so the clip runs
through what is being built, and the show has its own place back on any other tab. The same goes for
a patch with a Lens. Off its clip, a patch has the nearest frame of the nearest clip through it.

This is the effects panel. There is no second list of effects to build and learn, since every node
that takes a picture and gives one is an effect, and a chain saved as a preset goes on the next clip
in one step.

**A patch need not be opened to be made.** *Add an effect…* on a clip puts a node into its patch, and
makes the patch where there is none; the panel shows the nodes of the patch under the clip's own
rows, each with its own, and takes them off. Clips given one effect together share a patch, and so do
the copies of a clip.

### Lens: a patch that changes what is beneath it

**Lens** is a Source node whose picture is everything the compositor has laid down under
its clip this frame. Cabled through any chain into an Output, it makes that Output's clip an
adjustment layer: an `invert` between `Lens` and the Output inverts what is beneath, a blur
blurs it, a Rotozoom spins it. There is no adjustment flag on a clip and no second kind of
layer. **Putting `Lens` in the graph is what makes a clip one.** *Add an effect to what is below…* on an empty
place of a picture row does that, with the effect after it.

The clip's own controls then mean what they mean on an adjustment layer elsewhere, with
nothing added. Opacity at 0.5 is half of the adjusted picture and half of the untouched one, and so is
a feathered edge half way in. A blend mode blends the adjusted picture into what it came from. A Mask
in the patch leaves what is outside it untouched. A clip scaled down and turned
adjusts the region it covers and leaves the rest alone.

**`Lens` is what its own clip covers.** What is beneath is drawn into the node's picture through
the clip's placing, so after the compositor places the Output every pixel lands where it was taken
from. A turned adjustment clip lines up with what it adjusts, and one that fills the frame gets the
frame texel for texel. Frame outside every clip under it is transparent.

**It is premultiplied**, as every color in the graph is: the composite so far is premultiplied
already, and `Lens` hands it over unconverted.

Four rulings settle what `Lens` means everywhere it could be ambiguous:

1. **It is this frame's composite, not the last one.** A `Lens` one frame late would show
   the picture under a clip at partial opacity twice, a frame apart, on anything moving, and
   the edge of a partly covering clip would tear the same way. So the compositor stops for it:
   what is beneath is drawn, the Output is drawn from it, and the walk goes on.
2. **An Output is drawn once a frame for each clip that shows it**, up to eight, one with `Lens` in
   it from what is beneath that clip. Everything else sees the one in front: the patch's preview, its
   window, another graph. A trail is each clip's own. A simulation, a measurement and a node on the
   CPU are one for the patch, and of the clip in front.
3. **Off a timeline, `Lens` is transparent.** An Output on none, or whose clip is
   not under the playhead, still previews in the graph, and the chain has nothing to work on.
4. **Another graph sampling that Output gets the adjusted picture of the last frame.**

`Lens` costs no reproducibility. It is made only from other clips, so a render is the same
twice when they are, and it carries nothing across a loop's wrap that they do not.

## Words

A **text clip** has the Text node's face, size and alignment, with a fill, an outline and a ground
behind it, and is placed by the same handles as a picture, sharp at any Scale. A few **styles** come with it and a
person's own are saved beside them.

A **color clip** is one color over the whole frame, or a gradient from one to another: behind a title,
cut down to a bar behind a name, or a flash. It is placed, cut, faded and patched as a picture is.

**Captions** are text clips on a row of their own in front of the pictures, one style for all of
them, typed in a list with their times beside them. A `.srt` file is read and written. A style can light each word in
turn, spread over the line's time by the length of the words. Nothing listens and writes them down:
see [what it weighs](#what-it-weighs).

A text port's words can fill a text clip, so a patch can write on the video.

## Sound

A video brings its sound with it as a second clip on a Sound row, linked so the two move and trim
together, and unlinked with one click. A sound clip has a volume, two fades and a waveform, and a
row has a switch that silences it. Rows add up and the sum is held under full by a limiter.

**Played at another speed, a clip keeps its pitch.** A switch on it lets the pitch go up and down
with the speed as tape does, which is what a scrub sounds like either way. At any speed it stays in
its place, and is as long as the clips beside it leave room for.

**The mix is built** ([docs/media.md](../docs/media.md#monitoring)): stereo, one for the speakers
and a file, every source dating what it plays by the clock. A clip is one more source on it, and
an export is one more file listening.

**A voice is recorded onto it while it plays**
([docs/ui.md](../docs/ui.md#recording-a-voice)): from the playhead, on a row of its own, where it was
said against the picture. There is no count before it starts, no level to set first, and no going
over the same stretch again and again to choose the best of them.

## Moving things over time

**A clip's own numbers have keyframes**, and those are first. Beside each number of the clip panel is
a diamond: it puts a key at the playhead, and from then on turning the number there puts another. The
curve moves with its clip and is cut with it. A slow zoom or pan is one click, and is keys too, which
stay over the whole of a clip that is trimmed. Several clips share a frame in one click as well, by
their places, their scales and their crops alone.

How the timeline moves a knob in a patch is open, and waits for the editor to have been used. What
follows is the shape agreed before there was one.

Any number on a clip, and any knob in any patch, can have a **lane**: a curve under the row or
under the node's name, with a point added by turning the knob while the playhead is somewhere.
Lanes are the agreed address space, so nothing about them is particular to clips.

```rust
pub struct Lane { pub writes: Vec<Address>, pub curve: Curve, pub mode: LaneMode }

pub enum Curve {
    Points(Vec<Point>),         // time, value and how it leaves: held, straight or eased
    Cycle { rest: f32, peak: f32, turn: f32, times: u32, phase: f32 },
}
```

- **Connection > lane > manual.** A knob a lane drives shows a tag that names the timeline, and a
  click goes there. Read, Off and Write are on the tag.
- **A cycle always closes.** It ends where it began and goes round a whole number of times, so a
  timeline that loops and moves only by cycles has no seam. A curve of points may close or not.
- A lane may write several inputs, on any nodes, which is what the earlier free track was.
- To the compiler a lane is one more source of a uniform. A clip or a point moving rebuilds
  nothing.

## Loops

**Loop** on the ruler plays the timeline round, and an export of it is exactly its frames with the
first not repeated at the end. Patches with a memory are run through once before the first frame is
kept, or through their last ten seconds where the loop is longer. A Master Gear can take its length from the timeline,
so a patch built on one closes with it. As for a render, nothing is measured or promised about the
seam: see
[docs/decisions.md](../docs/decisions.md#one-transport-over-the-one-clock-and-every-rate-integrates-it).

## A timeline is an output

A timeline needs no Output node. Its picture is offered wherever an Output's is, and what an Output
can do a timeline can do, with the same rows and the same code behind them:

- **Show on A** and **Show on B**, so a finished piece is played in a set beside patches; pop it
  out; **Snap**.
- **Render**, which is the export. It is the [render job](../docs/rendering.md#the-render-job):
  every frame in its turn, nothing dropped, the same twice. Its Duration is the timeline's own
  length until someone says otherwise, and its FPS is the timeline's.
- **Record**, a live take of it.
- **Send**, over NDI, Syphon or Spout.

**Export…** at the ruler opens the Render section with four choices that fill the rest in, all
of them editable: **Video** (MP4), **Upright video** (MP4), **GIF**, and **Transparent** (WebM or
PNGs). It says how large the file will be, roughly, before it is made. The result lands in Media,
under Renders.

**An Output node stays what a patch's picture is**, and is what is dragged onto a row. A
timeline is not offered on its own rows: a picture cannot be made of itself.

A jump while live moves the playhead and leaves trails and slews as they are; an export starts from
nothing. **Cues**, a mark that jumps, stops or fires an action, come with the last step.

## How it is drawn

A pass in `render/composite.rs`, after the tick's Outputs: for each picture row from the back,
the clip's texture placed by its transform, faded and blended into the frame. A cut or a move
changes the list it walks and no shader. It reads this tick's Outputs and not the last's, so
an export is right to the frame. A clip whose Output has a Lens in it splits the pass, as above.

**Decoders are the limit, not layers.** A clip needs one while it is under the playhead, and the
next clip's is opened a second ahead so a cut does not wait. Clips past the third playing at once
on one machine may drop to a smaller copy while live; an export never does.

## What changes elsewhere

| where | change |
| --- | --- |
| `timeline/` | new: the document and what each gesture does to it, pure data |
| `command.rs` | one edit; the playhead is app state, as a pan is |
| `audio/` | a clip's volume and fades on what it plays |
| `video/` | a player owned by a clip, the same type; strips of frames for the cache |
| `render/composite.rs` | new |
| `nodes/` | the timeline's own; Clip and Lens, two Sources; the text rasterizer's outline and ground |
| `synth/`, `app/` | what is shown, rendered, recorded and sent is an Output or a timeline |
| `ui/timeline/` | new: the rows, the viewer, the clip panel; they return actions and change nothing |

## Order of work

Each step is something to use. The first four are built, and `docs/` says how each is.

1. **Sound in a file.** Built: stereo, in the render and the recording
   ([docs/rendering.md](../docs/rendering.md#live-recording)).
2. **Cut.** The tab, the rows, drag from Media, move, trim, cut, catch, undo. The
   viewer with handles. Outputs as clips. Fades and cross-fades. Volumes. The frame shapes. The
   timeline as an output: A and B, a window, Render, Record and Send. *A finished video.*
3. **Short form.** Words, captions and `.srt`. Speed, reverse and hold. The wipes. Marks and beats
   to catch on. Loop and GIF. *A post, and a loop.*
4. **Patches.** Make a patch of it, and Lens. Keyframes on clips. *What no other editor does.*
   Not built: cycles, and lanes on knobs.
5. **Live.** Jumps and cues. Not built.

## Tests

- A timeline survives a save, a load and an undo. Every gesture is one step.
- A row's clips are in order and none lies wholly over another, after any sequence of edits, with
  Ripple off and on: a property test over random ones.
- A cut in the middle of a clip exports to the same frames and samples as the clip whole.
- The mix the device is given and the mix the file is given are the same samples.
- A picture row over another at a known place, opacity and blend reads back as worked out by hand.
- An export of a counting clip has the frames the cuts say, in order, and its sound ends within
  one frame of its picture. A click on beat *n* lies on frame *n*'s first sample.
- A hundred clips on ten rows hold the frame rate with three of them playing.

## Settled

- Nothing closes a gap by itself unless Ripple is on, and it is off to begin with.
- `Space` plays and stops while a timeline is in front.
- A patch's time is the timeline's.
- A timeline is its own output. Output nodes stay in patches.
- The node that gives what is beneath a clip is **Lens**.
- Steps 1 to 4 come out together.

## Left out

A timeline on a timeline. Several cameras cut by their sound. Curved speed ramps. Tracking, keying
beyond what the nodes do, and color scopes. Each can come later without changing what is above.
