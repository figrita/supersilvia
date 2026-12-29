# Sound

**A sound is a number that changes 48,000 times a second.** So it is not a world of its own: it
is a number at one more rate, `Rate::Sound`, and every node that works a number out from numbers
works a sound out from sounds. A Multiply is a volume, an Add is a mixer, a Formula is a
distortion. The nodes under **Sound** are what those cannot say: a pitch, a memory, a file, an ear.

## The port

`SoundNumber` is a number in the numbers' color, with a shape of its own: a triangle pointing the
way it plays. What feeds what follows from the rate:

- **A uniform number feeds a sound input** with nothing in between. It gets there in a straight
  line over the frame, so a knob never steps and never clicks.
- **A sound feeds nothing but a sound.** A frame takes one number and a sound is hundreds, so
  something has to say which: a cable dropped on a number, a list, an action or a picture is offered
  a **Listen** ([ui.md](ui.md#cables)).
- **A dual node takes a sound** where all of it can, and is then worked out at every sample, all of
  its inputs with it ([nodes.md](nodes.md#dual-outputs)). A sound beside a field or a list in one
  node is refused, since the node would have to be both.
- **An action is on its own sample.** An event carries when in the frame it was
  ([cpu.md](cpu.md)), and the sound it starts begins there.

**A number that moved because something fired moves when it did.** A sequencer's gate and the Counter
behind the pitch change at one moment, and a pitch sliding there over a frame would be heard as a
slide. So a number with a node behind it that fired this frame, over any cables that carry on within
the frame, is put where it is at that sample, over 2 ms. Every other goes in its line.

## The nodes

| node | what it is |
| --- | --- |
| **Tone** | Pitch in Hz, one of four waveforms with their corners smoothed, so a high Square is not a harsh ring. **A list at Pitch is a chord**, a voice an item up to 16, together as loud as one by the square root of how many. **A list at Wave is one turn of the sound itself.** |
| **Hiss** | noise: White, Pink or Brown |
| **Filter** | silvia's own biquad, 12 dB an octave: Low Pass, High Pass, Band Pass, Notch |
| **Envelope** | an action into attack, decay, sustain, release, at every sample; no part of it quicker than 3 ms |
| **Echo** | a sound again after Time, and again; what it gives is a sample late, so a cable may go round through it |
| **Reverb** | the room, eight echoes fed by one another |
| **Sound File** | a sound from the project, or a part of it, on every Play: [below](#the-sound-file) |
| **Listen** | a sound as numbers, lists and events: Audio In's ports and tuning, by the same analyzer |
| **Sound Out** | what is cabled in, to the speakers and into any file whose Sound is *What you hear*; or as a clip, [to a timeline](#a-patch-on-a-timeline) |

There is no mixer, volume, ring modulator, shaper or attenuverter among them, because Add, Multiply,
Formula and Reframe Range are those. Last Frame at a sound holds the last *sample*, and `before` in
a Formula is that sample too.

**A cable may go round** through an Echo, a Last Frame or a Listen. An Echo's Time of a millisecond
round a loop is a plucked string. What goes round is worked out one sample at a time.

**A Sound Out gives what comes to it again** at Left and Right, for a row to record.

**Listen and Sound Out hear a frame behind.** A frame's sound is made once its numbers are known, so
what a Listen says of it is said on the next. That is what lets a sound move the picture that moves
the sound.

**A node on a workspace with no tab makes no sound**, as it draws no picture
([architecture.md](architecture.md#open-and-closed-and-what-suspension-means)). Blackout is of the
picture, and the sound goes on. The show's pause fades the sound out over 10 ms and stands it still,
and Play goes on from that sample.

**A file has it where its Sound is *What you hear*.** An Output's Render and Record have a Sound of
their own ([media.md](media.md#monitoring)), and a new Output's is *None*: a render of a patch that
sounds is silent until it is chosen.

### The Sound File

A sound dropped on a canvas makes one, on a workspace of any kind. Its body is the whole file's wave,
with where it is playing and two handles.

- **Start and End are inputs, 0 to 1 along the file, and the handles are the same two numbers.** A
  handle is dragged, answers the keys a number does while the pointer is on it, and goes back with a
  double click. One with a cable in it shows where the cable has it and is not to be dragged.
- **A click on the wave is a preview**: from Start, on the speakers and nowhere else, whatever is
  cabled to the node and whether the show is paused or not. A second click stops it, and so does its
  end. No render or recording has it, and the node's own Sound, Position and Done do not know of it.
- **Mode says what ends it.** *One Shot* plays to End. *Loop* goes round. Both go on after Play is let
  go, until Stop fires. *Gate* follows the hand: it plays to End, and stops when Play is let go.
- **Stop cuts it short in 2 ms**, with whatever waits for its Offset: a closed hat's action into the
  open hat's Stop is a choke. A Play at the same sample starts it again.
- **Offset is seconds after Play**, up to when it begins. It can't be earlier than the Play, which is
  not known before it happens.
- **Position** is how far through the file it is, and **Done** fires each time it reaches its End, at
  each turn of a Loop too and not where it was stopped. Both are said a frame behind, like a Listen.

**Speed is a tape's**: at 2 it is twice as quick and an octave up, and under 0 it runs backwards from
End to Start. It is followed at every sample, so a sound at Speed is a vibrato or a scratch. **Pitch**
moves the pitch in semitones and leaves the speed. **Keep Pitch** holds the pitch still under Speed.

**With Keep Pitch or a Pitch it plays in grains**, pieces of 50 ms laid over one another, each taken
from where the sound goes on most alike: what a timeline's clips are stretched by, found as they are
due. Where it is in the file still moves by Speed at every sample, and a new grain is taken from there
every 25 ms. So a Speed that moves quicker than that is evened out, and the pitch does not waver with
it, which is what Keep Pitch says. A Pitch is followed at every sample.

**Nothing in it clicks.** A Loop's seam is 5 ms of what follows End over what follows Start. A Play
over one that is still going, a Stop and a letting go are each a fade of 2 ms.

It has no filter, envelope or volume shape, since a cable to a Filter or an Envelope is that.

### A timeline in a patch

**A row of sounds cabled into a sound input is that sound**, and into any number it is how loud the row
is. The input says which, so there is one dot and nothing to choose. The row comes in mono, mixed as the
timeline mixes it, on the same samples. It is in the patch with the row off, which is how to hear it
through a Filter and not beside it as well.

A knob that is a sound input, a Level or a Cutoff, takes the sound too, and is then moved by it at every
sample. To move one by how loud a row is, put a number node between: a row into a Slew is its loudness.
An input that is a number until a sound is cabled in, as an Add's and a Formula's are, gets the loudness.
A Filter before it brings the sound.

### A patch on a timeline

**A Sound Out is a clip**, put on a row of sounds from Media's **Patches** as an Output is put on a row of
pictures. The patch plays live, and the clip is how loud the timeline has it: its volume, its fades and
where it is. Two clips of it at once add up, on the one sound, and the limiter holds the sum.

- **Putting it there turns the node's Speakers off**, in the same step, so it is not heard twice. The node
  says where it is heard: *On the speakers*, *On a timeline only*, or *Not heard: Speakers is off* once
  its last clip is gone. Speakers can be on beside a clip. It is then in a file by both.
- **A jump does not move the patch**, which plays on from where it is. A patch that is to sound the
  same at one place every time is played by the rows of that timeline, or is recorded into a file.
- **It is on no dot.** The row's dot and how loud the row is are of its other clips, and the dot says so.
  The patch is cabled from its own nodes. The Main Input's *Timeline* does not have it either.
- **Every patch of a timeline that is awake runs**, whether or not one of its clips is on, since it
  has to have run up to there. That costs what the patch costs: about 2% of one processor core for fifty
  nodes, and 8% for two hundred.

**A Sound File is a clip too**, of what the node plays: its Start, End, Speed, Pitch, Mode and Level, with what
is cabled into them. Each clip is a Play of its own, beside the node's own Play and any other clip, so the
node's Position, Done and Sound do not know of it. **It is played from where the clip is in it**, after a jump, a
trim or a cut. Put down, it is as long as the file takes, and drawn out it goes round where Mode is *Loop*
and is silent where it is not. With a cable at Speed or Start, how far in a place is can only be reckoned
from the number at that moment, so there a jump lands near and not exactly. It is on its row's dot as
any sound is.

**Rows of actions play a patch**: a row into an Envelope's Gate is a drum on the timeline, each hit on
its own sample.

**A Sound workspace** leads the library with these nodes and is born with an Envelope into a Tone
into a Sound Out, silent until its Gate is pressed. Like every kind it orders the library and forbids
nothing.

**A row that is played live keeps to the timeline and not to itself.** A patch's own sounds run on through a
late tick. A row's samples come with the ticks, so where the engine moves nearer to them or further from
them the row is put back in its place, eased over 2 ms. A film never does.

### Recording into a row

**A row of sounds records what is cabled into it**: a Sound Out or any other sound of a patch, an Audio In,
the Main Input's Sound, or another row. How it is chosen and armed is in
[ui.md](ui.md#recording-into-rows).

- **Record plays the timeline and writes down every armed row** (`synth/takes.rs`), from the playhead until
  it is stopped. It goes on past the end of the timeline, and does not loop. Where the timeline has a
  range, it begins 2 seconds before it, or at the playhead where that is before it already, records between
  its two marks alone, and stops half a second after.
- **A take is a sound file in the project's `assets/`** from its first moment (`audio/taking.rs`), 32 bits a
  sample. What is played goes to the disk as it comes, and the file's header is written again each second, so
  what is recorded is there if the app or the computer stops in the middle.
- **Its clips come in one step to undo**, for all the rows. A clip that is there already is not touched: the
  take goes on its row where that has the room, and on the next row that has, or a new one, where it has
  not. Undo takes the clips away and leaves the files.
- **An armed row lets its input be heard, and its own clips are silent.** What is heard some other way, by a
  Sound Out's Speakers, an Audio In's Monitor or a row that is on, is not let through again. In the 2 seconds
  before the range the row's clips are heard, to come in by.
- **A microphone is not let through** unless *Hear the microphone* is on for the row, since speakers go back
  into it and howl.
- **A row is not armed after its take**, so the take is what is heard next.

**What a patch plays is known to the sample, and its take lies on those samples.** Each piece says where on the
timeline it belongs. A tick that comes late moves nothing: at most a few milliseconds at the gap are eased.

**What is played live comes late.** A person hears the timeline after it is made, and the microphone is
heard after that. Both are taken off as far as the system tells them: what the speakers still have waiting,
and how old the microphone's samples are. The middle of all that was measured over the take is where its
clip begins in its file (`Clip::from`). A little of what came before is in the file as well, so the clip can be
slipped both ways. What the system does not tell, a wireless headphone's own delay or a mixing desk's, is
**Recording delay**, a number of the timeline's in milliseconds.

## The engine

`audio/engine/` is one plain call: `Engine::play(n)`, the next `n` samples of the show.

- **A patch is a list of steps** (`Program`), each a node's few lines asked for one sample after
  another, in an order where each comes after what it reads. A step runs up to 64 samples before the
  next has its turn, which is a third to a half quicker than one, and a loop runs one sample at a
  time all the same. It is worked out in `f64`, in plain arithmetic, with no code made for it.
- **A frame says and never plays** (`Said`): the program where the graph has another, where each
  number goes and by when, what fired at which sample, and the samples of the rows of a timeline that
  are cabled in.
- **An edit is a new program.** What a node remembers goes to the same node in the new one and the
  two are faded across in 10 ms, so a held note goes on through it. A turned knob is no edit: the
  program is made again only when a cable, an option, a value or a file is another.
- **The same show gives the same samples to the bit**, however the time is cut. No clock, no
  allocation-order and no system `sin` is in it; Hiss is seeded by its node.

**What plays it** is `synth/sound.rs`, in one of two ways:

- **Live, a thread of its own** follows the ticks 12 ms behind at the least, so what they say is
  there before it is due, and keeps the monitor's channel 10 ms ahead of what the device asks for. A
  late tick finds it playing on with the last numbers it had, and it moves further behind. It runs by the device's clock, and by
  the wall's where there is no device.
- **Where time is stepped**, a render or a test, the tick plays exactly its own samples. A film has
  every sample of its sound however long a frame took to draw.

**A preview is a second engine beside the show's**, of one node and what is cabled into it, whose
samples go to the monitor as belonging to no file.

**No sound costs nothing.** With no node awake that a sound ends in there is no program, no thread
and no device, and a tick asks one question.

### What cannot get out

- **A NaN, or a number past a million**, is 0 instead, and the node it came from starts again with
  every step of the loop it is in.
- **A loop that feeds itself more than it loses** passes 30 dB over full before long. The Sound Out
  is then silent until half a second after it has stopped, and its flag says why.
- **Everything goes through the limiter** the speakers and a file already have
  ([media.md](media.md#monitoring)), so no sum of Sound Outs is over full.
- **A project opens quiet**: a Tone is at 0.3 and a Sound Out at half, and nothing sounds that is
  not cabled to a Sound Out.

## Adding one

1. Copy `nodes/sound/hiss.rs`, the shortest whole one. An input is `knob` where it has a number of
   its own and `input` where it has not; the output is `OUTPUT`.
2. A struct holds what the options say and which inputs it reads. `Unit::step` gives one sample from
   `io.get(input)` and `State`, which is everything it remembers. Blocks, threads, edits, loops and
   renders are not its business.
3. `sound: Some(Role::Makes(|s| unit(...)))`, a line in `REGISTRY`, and one in `words.rs`.
4. Test it on what it sounds like, with `nodes::sound::bench::Bench`: `level`, `peak` and `power_at`
   a pitch.

A step allocates nothing, waits for nothing, and calls the functions in `audio::engine::wave`, which
give the same bits on every machine. A node whose output is a sample late says `delayed: true`.
`cargo run --release --example sound_bench` says what it costs.
