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
| **Drum Sampler** | sixteen pads, each a sound with an envelope, a filter and a level of its own: [below](#the-drum-sampler) |
| **Listen** | a sound as numbers, lists and events: Audio In's ports and tuning, by the same analyzer |
| **Sound Out** | what is cabled in, to the speakers and into any file whose Sound is *What you hear* |

There is no mixer, volume, ring modulator, shaper or attenuverter among them, because Add, Multiply,
Formula and Reframe Range are those. Last Frame at a sound holds the last *sample*, and `before` in
a Formula is that sample too.

**A cable may go round** through an Echo, a Last Frame or a Listen. An Echo's Time of a millisecond
round a loop is a plucked string. What goes round is worked out one sample at a time.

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

### The Drum Sampler

Pads, each played by an action of its own: eight, and eight more under *Pads 9 to 16*. A sound goes on a
pad by being dropped there, several at once on that pad and the ones after it, or by its file button.
**Starting Kit**, on a node with no sound yet, puts eight pads of drums into the project.

- **Pressing a pad plays it and picks it.** It is the pad's input that is pressed, so it is heard where
  the node is cabled to. With no cable out of the node it is a preview on the speakers, as a click on
  the wave always is. `Alt` and a click learns a MIDI note, as on any button. The
  inputs over the pads are a line each with the name of the sound and no button, since the pad is
  that.
- **What the picked pad is set to is under the pads**, always in the same places: its part of the file,
  *Pitch*, *Bend* (a pitch it starts at and falls from in *Bend Time*), *Drive*, *Level*, *Pan*, an
  envelope, a filter with a *Sweep* in octaves that falls away in *Sweep Time*. None of them has a port.
  Each is saved, undone and bound to MIDI like any number. Which pad is picked is not saved.
- **A cable moves the whole kit.** *Level*, *Pitch*, *Cutoff* and *Decay* are over every pad's own:
  they multiply it, add semitones, add octaves, multiply. **A list there gives item 3 to pad 3**, and a pad
  past its end has what the knob starts at. Decay is heard on a pad whose Sustain is under 1.
- **Choke** cuts short what sounds, in 2 ms: a pad that is hit stops every other pad with its number.
  Pads hit at one sample all start. A pad with no file chokes too.
- **Out** takes a pad out of the mix to **A**, **B** or **C**, and nowhere else: a snare on A, and A into a
  Reverb, is a reverb on the snare alone. Left and Right are the mix. Pan is between those two and has no part
  in the others, and in the middle both sides have all of a pad, so Left alone is the whole kit.
- **One Shot** plays to End. **Gate** goes out over *Release* once the action is let go.

A pad's sound is its file, then filter, drive, envelope, level. A pad on which nothing was touched is its file
to the sample, a hit starts on its own sample, and two hits are alike to the bit. One hit again while it
sounds starts again over the last, which fades in 2 ms. A pad's numbers and the kit's Cutoff and Decay are
read 3000 times a second and go in a straight line between; the kit's Level and Pitch are read at every
sample.

There is no reverb and no echo in it, since those are nodes. The starting kit is seven files made from
the app's own nodes by `examples/starting_kit.rs`, 180 KB in all.

### A timeline in a patch

**A row of sounds cabled into a sound input is that sound**, and into any number it is how loud the row
is. The input says which, so there is one dot and nothing to choose. The row comes in mono, mixed as the
timeline mixes it, on the same samples. It is in the patch with the row off, which is how to hear it
through a Filter and not beside it as well.

A knob that is a sound input, a Level or a Cutoff, takes the sound too, and is then moved by it at every
sample. To move one by how loud a row is, put a number node between: a row into a Slew is its loudness.
An input that is a number until a sound is cabled in, as an Add's and a Formula's are, gets the loudness.
A Filter before it brings the sound.

**Rows of actions play a patch**: a row into an Envelope's Gate is a drum on the timeline, each hit on
its own sample.

**A Sound workspace** leads the library with these nodes and is born with an Envelope into a Tone
into a Sound Out, silent until its Gate is pressed. Like every kind it orders the library and forbids
nothing.

**A row that is played live keeps to the timeline and not to itself.** A patch's own sounds run on through a
late tick. A row's samples come with the ticks, so where the engine moves nearer to them or further from
them the row is put back in its place, eased over 2 ms. A film never does.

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
  late tick finds it playing on with the last numbers it had. It runs by the device's clock, and by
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
   its own and `input` where it has not; the output is `OUTPUT`. A node with several outputs is a unit
   for each, which asks `Setup::output`, and `Setup::hidden` finds a number that has no port.
2. A struct holds what the options say and which inputs it reads. `Unit::step` gives one sample from
   `io.get(input)` and `State`, which is everything it remembers. Blocks, threads, edits, loops and
   renders are not its business.
3. `sound: Some(Role::Makes(|s| unit(...)))`, a line in `REGISTRY`, and one in `words.rs`.
4. Test it on what it sounds like, with `nodes::sound::bench::Bench`: `level`, `peak` and `power_at`
   a pitch.

A step allocates nothing, waits for nothing, and calls the functions in `audio::engine::wave`, which
give the same bits on every machine. A node whose output is a sample late says `delayed: true`.
`cargo run --release --example sound_bench` says what it costs.
