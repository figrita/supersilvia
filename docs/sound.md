# Sound

**A sound is a number that changes 48,000 times a second.** So it is not a world of its own: it
is a number at one more rate, `Rate::Sound`, and every node that works a number out from numbers
works a sound out from sounds. A Multiply is a volume, an Add is a mixer, a Formula is a
distortion. The nodes under **Sound** are what those cannot say: a pitch, a memory, a file, an ear.

## The port

`SoundNumber` is a number in the numbers' color, with [a shape of its own](ui.md#ports): an upright bar. What
feeds what follows from the rate:

- **A uniform number feeds a knob that a sound can move** with nothing in between. It gets there in a straight
  line over the frame, so a knob never steps and never clicks.
- **A sound feeds nothing but a sound.** A frame takes one number and a sound is hundreds, so
  something has to say which: a cable dropped on a number, a list, an action or a picture is offered
  a **Listen** ([ui.md](ui.md#cables)).
- **A dual node takes a sound** where all of it can, and is then worked out at every sample, all of
  its inputs with it ([nodes.md](nodes.md#dual-outputs)). A sound beside a field in one node is
  refused, since the node would have to be both.
- **A knob takes a sound only where that is worth hearing**: how loud, how high, how bright or how fast a
  sound is, and how late an echo is. Every other knob is a number: a stage of an envelope, a mix, a place in
  a file. It gets where it goes in the same line, and a list on it is an item a voice.
  `a_sound_moves_only_what_is_worth_moving` names every one that takes a sound.
- **An input that has no knob is for sound alone**: a Filter's, an Echo's, a Sound Out's. A number there would be a
  sound that holds still, so none goes in.
- **A list feeds such a knob**, and makes it [several sounds](#voices), an item each.
- **An action is on its own sample.** An event carries when in the frame it was
  ([cpu.md](cpu.md)), and the sound it starts begins there.

**A number that moved because something fired moves when it did.** A sequencer's gate and the Counter
behind the pitch change at one moment, and a pitch sliding there over a frame would be heard as a
slide. So a number with a node behind it that fired this frame, over any cables that carry on within
the frame, is put where it is at that sample, over 2 ms. Every other goes in its line.

## Voices

**One cable may carry several sounds**, up to 16, so a patch is played with several notes at once and
is still the patch of one. How many is worked out from what is cabled in, and is never chosen on a
node or a cable.

- **A list at a knob is a sound an item.** Three pitches at a Tone are three Tones. A list
  longer than 16 counts for its first 16. An input that asks for a list, a Tone's Wave, has the whole
  list, in every voice.
- **A node has as many voices as its widest input**, and each voice remembers for itself: an Envelope
  or a Filter of 8 voices is 8 of them. What goes round a loop is as wide as the widest node in it.
- **An input with one sound is shared** by every voice. One with fewer than its node goes over them as a
  short list goes over a long one ([nodes.md](nodes.md#lists)).
- **A list beside a sound goes voice by voice**: Velocity in a Multiply is how loud each note is.
- **Echo, Reverb, Listen and Sound Out add the voices up**, and one sound leaves them. **Cozy Tones** and
  a **Drawbar Organ** play their notes themselves (`Role::Plays`), since they share a speaker or the wheels, and one sound leaves those too. **A key is as loud
  however many others sound**, but on that organ, and a chord is louder than a note, as on a piano. Nothing is lost inside a patch,
  however loud: Level on the Sound Out is what brings it under full, and the limiter on the speakers and
  on a file holds what is still over.
- **A list of another length is an edit**: faded over 10 ms, with the notes that are held going on.

**An action may be a list too**: each event says which item it is of, and an Envelope with that list at
its Gate starts the voice of that item alone. An event with no item, a button or a sequencer's, is
every voice's. A node that has one action and not a voice each hears any item's
([cpu.md](cpu.md#the-event-half)).

A sound that is several has two thin bars for one at its ports, and a doubled cable. It is only known of a
patch that is heard.

**Mono is one voice of them all** (`sound::MONO`): a node in Mono goes by the note that was struck last of
those that are held, and by that one's item of every list. A new note takes over and is struck. As it is let
go of, the one before it that is held still is gone back to, and is not struck again. The [Poly
Mini](#the-poly-mini), the [FM Synth](#the-fm-synth), [Cozy Tones](#cozy-tones) and [Notes to Gates](#notes-to-gates) have the choice, and a
[Computer Bass](#the-computer-bass) is always so. The engine makes it (`Several::Last`), so a node's own step knows
nothing of it, but in Cozy Tones, which plays its notes itself. Turned while notes are held, the last of them sounds on and none hangs.

Every voice costs what the patch costs, whether or not it sounds.

## The nodes

| node | what it is |
| --- | --- |
| **Tone** | Pitch in Hz, one of four waveforms with their corners smoothed, so a high Square is not a harsh ring. **A list at Pitch is a chord**, [a voice](#voices) an item. **A list at Wave is one turn of the sound itself.** A Tone at another's **Phase** is [FM](#fm) |
| **Notes** | a MIDI keyboard, a voice a note: [below](#a-keyboard) |
| **Notes to Gates** | notes taken apart into Pitch, Note, Velocity and Gate, for a synth of your own: [below](#notes-to-gates) |
| **Last Note** | the note struck last, as plain numbers and its name: [below](#last-note) |
| **Gates to Notes** | notes out of gates and pitches, for a synth: [below](#gates-to-notes) |
| **Piano Roll** | a short piece of music drawn on the node, played round and round or by a trigger: [below](#the-piano-roll) |
| **Chord** | a chord by its name, *Am7* or *F/A*, typed or from a timeline: [below](#chords-by-name) |
| **Harmonize** | more notes with each note, so one key is a chord: [below](#notes-into-notes) |
| **Key Snap** | every note moved into a key and scale, and along it: [below](#notes-into-notes) |
| **Mirror Notes** | harmony upside down, major for minor: [below](#notes-into-notes) |
| **Chord Walk** | a chord that goes on to its neighbors, one note at a time: [below](#notes-into-notes) |
| **Arpeggiator** | the notes that are held, one after another, in time: [below](#notes-into-notes) |
| **Strum** | a chord spread out, as a hand does over strings: [below](#notes-into-notes) |
| **Hiss** | noise: White, Pink or Brown, another in each voice |
| **Filter** | 12 dB an octave: Low Pass, High Pass, Band Pass, Notch, as silvia's are. A sound may move Cutoff at every sample, in any of them. And **Ladder**, a Moog's low pass: [below](#the-ladder) |
| **Envelope** | an action into attack, decay, sustain, release, at every sample; no part of it quicker than 3 ms |
| **Echo** | a sound again after Time, and again; what it gives is a sample late, so a cable may go round through it |
| **Reverb** | the room, eight echoes fed by one another; or a guitar amplifier's **Spring**: [below](#pedals) |
| **Chorus** | one sound as several that are never quite together; one singer and all Mix is a vibrato: [below](#pedals) |
| **Flanger** | a sound beside itself a moment late, by more and less: the jet going over: [below](#pedals) |
| **Phaser** | notches that wander through a sound: [below](#pedals) |
| **Tremolo** | quieter and louder, by itself: [below](#pedals) |
| **Slicer** | a sound chopped in a pattern of steps, each with a pitch and a filter of its own, and that pattern as an envelope: [below](#slicer) |
| **Rotary** | a speaker that spins, slow or fast, on two microphones: [below](#rotary) |
| **Auto Wah** | a filter that opens as far as the sound is loud: [below](#pedals) |
| **Dirt** | five distortion pedals, worked out from their circuits: [below](#dirt) |
| **Amp** | a tube amplifier and its speaker, in four voicings: [below](#amp) |
| **Compressor** | a sound turned down while it, or a kick at its Sidechain, is loud: [below](#compressor) |
| **Limiter** | nothing louder than its Ceiling comes out: [below](#limiter) |
| **Graphic EQ** | ten bands of a sound turned up and down, drawn with one stroke: [below](#graphic-eq) |
| **Bitcrusher** | a sound as an old sampler or game console had it: [below](#bitcrusher) |
| **Pitch Shifter** | anything higher or lower, chords and drums too: [below](#pedals) |
| **Pitch Snap** | a voice pulled to the nearest note of a scale, or to one cabled in: [below](#pitch-snap) |
| **Tape** | records what is cabled into it, or has a sound from the project, and plays it or a part of it on every Play: [below](#the-tape) |
| **Four-Track** | four recordings one over another, mixed: [below](#the-four-track) |
| **Vocoder** | a synth that says what a voice says: [below](#vocoder) |
| **Tuner** | which note a guitar or a voice is on, and that note for a synth to play: [below](#tuner) |
| **Drum Sampler** | sixteen pads, each a sound with an envelope, a filter and a level of its own: [below](#the-drum-sampler) |
| **Analog Kit** | a drum machine whose sixteen drums are worked out from the circuits of 1980, with a bar of steps: [below](#analog-kit) |
| **Poly Mini** | an analog synth, three oscillators, a ladder and two envelopes, a voice a note: [below](#the-poly-mini) |
| **Computer Bass** | a squelchy acid bass and the sixteen steps it plays, with dice that write them: [below](#the-computer-bass) |
| **FM Synth** | six sines that bend one another, as in a DX7, with eighteen presets to start from: [below](#the-fm-synth) |
| **Cozy Tones** | a small home keyboard of 1981, its twenty tones and its age: [below](#cozy-tones) |
| **Drawbar Organ** | nine drawbars for three kinds of organ, with percussion and vibrato: [below](#drawbar-organ) |
| **Listen** | a sound as numbers, lists and events: Audio In's ports and tuning, by the same analyzer |
| **Sound Out** | what is cabled in, to the speakers and into any file whose Sound is *What you hear*; or as a clip, [to a timeline](#a-patch-on-a-timeline) |

There is no mixer, volume, ring modulator, shaper or attenuverter among them, because Add, Multiply,
Formula and Reframe Range are those. Last Frame at a sound holds the last *sample*, and `before` in
a Formula is that sample too.

**A cable may go round** through an Echo, a Last Frame or a Listen. An Echo's Time of a millisecond
round a loop is a plucked string. What goes round is worked out one sample at a time.

**A Sound Out gives what comes to it again** at Left and Right, for a row to record.

**Listen, Tuner and Sound Out hear a frame behind.** A frame's sound is made once its numbers are known, so
what a Listen says of it is said on the next. That is what lets a sound move the picture that moves
the sound.

**A node on a workspace with no tab makes no sound**, as it draws no picture
([architecture.md](architecture.md#open-and-closed-and-what-suspension-means)). Blackout is of the
picture, and the sound goes on. The show's pause fades the sound out over 10 ms and stands it still,
and Play goes on from that sample.

**A file has it where its Sound is *What you hear*.** An Output's Render and Record have a Sound of
their own ([media.md](media.md#monitoring)), and a new Output's is *None*: a render of a patch that
sounds is silent until it is chosen.

### A keyboard

**Notes** gives what a keyboard plays down one cable, which a [Poly Mini](#the-poly-mini), an [FM
Synth](#the-fm-synth) or a [Cozy Tones](#cozy-tones) takes as it is. A synth of your own has it through a [Notes to Gates](#notes-to-gates). The
cable is all the node has, and so it is of a [Piano Roll](#the-piano-roll) and of a row of notes on a timeline.

- **A note has a voice until that is needed again**, so it rings on through its Release. The next note
  takes the voice that was let go of the longest ago. Where all are held, one that the pedal alone holds
  goes before one with a finger on it, and the one held the longest first.
- **The sustain pedal** (controller 64, down from 64 up) keeps the Gate of a key that is let go of down
  until the pedal comes up. The same key again under the pedal begins again.
- **The pitch wheel** moves the pitch of every voice, those that ring on too, by 2 semitones at each
  end. It is heard as a glide: a number goes into a sound in a line, frame to frame.
- **There are 16 voices**, the most a cable carries, and nobody sets them. A 17th note takes the place of one.
- **The same key again is a new note**, however quickly, and each note is as far from the one before as
  it was struck, though both came between two frames.
- **A voice that has played nothing waits at the last note's pitch**, so a glide to its first note
  begins there.
- **Channel** picks one MIDI channel, or *All*, and the pedal and the wheel of that channel alone.
- **Nothing hangs.** A keyboard that is unplugged, the MIDI window's **Release all** and a keyboard's own All
  Notes Off (controller 123) let go of what they held, under the pedal too. So does a cable that is taken
  out while a note is held, by a hand, an undo or another cable in its place, and a node that is deleted, for
  every Gate there is: it is held by what else has it down and by nothing more. A key or a pedal that is
  bound to a control still plays.
- **A render hears no keyboard**, since a film is made without a hand in it. A recording has what was
  played.

Which note gets which voice is `nodes/voices.rs`, plain bookkeeping that anything that plays notes may
use.

### Notes to Gates

**It takes a cable of notes apart**, from a keyboard, a [Piano Roll](#the-piano-roll) or a row of a timeline, into the
lists it is made of, which go side by side, an item a voice: Pitch in Hz, **Note**, which is the key's number with 69
the A at 440 Hz, Velocity from 0 to 1, and Gate, a list of actions. Pitch into a Tone, Gate into an Envelope and
the Envelope into the Tone's Level is an instrument. So a synth of any nodes is played by the same one cable a
[Poly Mini](#the-poly-mini) is. A cable of notes let go of over a number of a sound, a list or a button offers it.

- **Mono makes each a list of one**, the note [that was struck last](#voices), which makes the whole patch after it a bass
  or a lead, at a sixteenth of the cost.
- **Nothing hangs**: with its cable taken out, what was down comes up and rings on at its pitch.

### Last Note

**It is for what takes one number and not a list**: a hue that follows a tune, a size that follows how hard a key is
struck. Pitch in Hz, Note, Velocity and **Name**, as *C#4*, are of the note that was struck last of those that are
held, as [Mono](#voices) has it, and stay as they are once it is let go of. Gate is down while any note is.

### Gates to Notes

**It is the way back**: Gate, Pitch in Hz and Velocity, lists or not, into one cable of notes. An item is a voice,
so the third gate plays the third pitch, and a shorter list goes round again. A gate of no item, as a button's
is, plays every pitch there is, which is a chord under one finger. A pitch that moves bends its note. A step sequencer
and a list of pitches are a tune for any synth.

### Notes into notes

Six nodes take a cable of notes and give one, so they go between a keyboard, a [Piano Roll](#the-piano-roll) or a row
of a timeline and a synth, one after another in any order.

- **Harmonize** adds up to three notes to each, so far over it, or under it below 0. In *Scale Steps* 2 and 4 are the
  triad of the key on whatever is played, major or minor as the scale has it, and a note that is not of the scale
  keeps as far off it. In *Semitones* it is the same chord everywhere. A list at an Add is a note for each item.
- **Key Snap** moves each note to the nearest of the Key and Scale, the lower of two that are as near. *Transpose*, in
  semitones, comes before that and *Steps*, along the scale, after. *Drop* leaves out what is not in the scale.
- **Mirror Notes** turns each round the middle of the key, half way from its minor third to its major. So the key
  note and its fifth change places and C major is C minor, which is called negative harmony. *Near* mirrors
  round the same place in the octave that is played, and *Flip* round the one by middle C, so low is high.
- **Chord Walk** goes from a major or minor triad to one that shares two of its notes. From C major, *Parallel* is
  C minor, *Relative* A minor and *Leading* E minor, and the same again is the way back. A walk is kept as the way and
  not the chord, so the next triad of the same kind has gone as far, and a minor one goes the same buttons
  its own way. It turns a chord over before it climbs away. What is not a triad goes through as it came.
- **Arpeggiator** plays what is held one at a time, on the steps of its own Time, so it is together with every
  sequencer there. A new chord begins at its first note, on the next step. An event into *Step* plays a note
  instead of the clock, for as long as the event is down.
- **Strum** spreads what is struck within 0.04 s, by *Time* from note to note. Each is let go of as much later as it
  came, so a short chord loses none.

**A held note follows.** Where a note goes is worked out on every tick, so a number that moves at Steps climbs the
scale under a held chord, a press of Chord Walk moves one note of it, and the pitch wheel goes through. None of them
is struck again.

**There are 16 voices here too**: five fingers with three notes added are twenty, and the ones held the longest go.
**Nothing hangs**: a cable that is taken out lets go of all that was made of it.

**A list of pitches at Chord is the scale**, on Key Snap and on Harmonize, in place of the Key and Scale, and the
notes of it count in every octave. Key Snap then plays nothing but notes of that chord. On Harmonize a step is the next of them over
the note that is played, or under it, whether that is of the chord or not: 1 and 2 are the two voices a singer
would take over a tune. With nothing in the list it is the key again.

The scales are twenty, from Chromatic and the seven modes to Hirajoshi and Diminished (`nodes/sound/harmony/`).

### Chords by name

**Chord** (`nodes/sound/harmony/chord.rs`) plays what a chart says. Its name is typed, or comes from any text: a
timeline's [event row](ui.md#event-rows) says the name of the event it is at, so a row of events called *Am*, *F* and *C/E* is the
chords of a song, and *Find* and *Chords* in a clip's menu makes that row out of a recording.

| Port | What it is |
|---|---|
| Name | the chord. Its root is a letter, with `#` or `b`; then `m`, `maj`, `dim`, `aug`, `ø`; 5, 6, 6/9, 7, 9, 11 or 13; `sus2`, `sus4`, `add9`, `no3`, `b5`, `#9` and the like; then `/` and a bass |
| Play | the notes are down while this is, and struck again with each press. With no cable they are down until the name is another |
| Octave, Velocity | 4 is the octave from middle C; how hard it is struck |
| Notes | for a synth |
| Pitches | the same as a list in Hz: a Tone's chord, or the scale at Chord on Key Snap and Harmonize |
| Bass | the note under it, in Hz, two octaves under the C it is about |

- *Near* puts every note between the G under that C and the next G, so one chord leads to another by small steps,
  and goes by nothing that was played before. *Root First* is as it is spelled, and *Open* has the second note
  from the top an octave lower.
- *Bass Note* adds the note after a slash under it all, or always the root, or none.
- **What is not a chord's name is silence**, *N.C.* and *Verse 2* among it, and the node says so.

For a voice in harmony, a [Tuner](#tuner)'s Notes go through Harmonize, with a Chord's Pitches at its Chord, into a
synth, and that into a Vocoder that has the same voice.

### The Piano Roll

A short piece of music on the canvas, from 1 beat to 64. **One cable from Notes plays a synth**, and a new one
has two bars on it, so it is heard as soon as it is cabled.

- **Mode is what starts it.** *Loop* goes round and round by itself, and Play begins it again. *Once* plays it to
  its end at each press of Play. *Hold* goes round for as long as Play is down. Play is a button and takes any
  event cable, and the notes begin at the event's own moment, between two frames.
- **Its tempo is its Time.** A cycle is a bar of four beats, as a sequencer's is, so Speed 1 is 120 beats a minute
  and a Master Gear a bar long in Time is the tempo of all that it is cabled into. There is no number of beats a
  minute beside that, since a clock in Time would make it untrue; the face says what it comes to.
- **Rolls and sequencers on one clock stay together**, whatever the Length of each: they read Time by the same
  code, `sequencer::Clock`. A loop that nothing has triggered is where the clock's own count of beats says.
  A gear's Reset takes them all back to the start.
- **Length** is where it comes round. What is held over the end is let go of there, and what is past it stays on
  the node and is not played. As a loop it comes back in that many beats, which is what a render's loop goes by.
- **On a clock that runs backwards the notes do too**, each held for as long.
- **Nothing hangs.** Whatever sounds is let go of where it comes round, is begun again, stops or has its Mode changed,
  where the clock stands or jumps, and where a hand takes the note away. *Hold* goes on until all that has Play
  down has let go of it, and what is no longer cabled in has.
- **A hand draws on it as on [a row of notes](ui.md#the-piano-roll-on-its-node)**, and a MIDI file let go of over
  it is its notes, those of all its tracks together. One of more than 200 000 notes is refused.

### The Tape

A sound dropped on a canvas makes one, on a workspace of any kind. Its body is the whole file's wave,
with where it is playing and two handles. It is heard by itself, as a Sound Out is: **Speakers** off is
for one whose cable goes on into something else, which is then all that is heard of it. It is held in memory, up to its first ten minutes, and so is a pad's
of a Drum Sampler: the node's status says so of a file that is longer.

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

**The search for a grain is what it costs**, and Tapes that begin together do not do it together:
each begins its first grain part way in, by the number its node has and by its voice
(`stretch::apart`), which is not heard and is the same in every render. Sixteen of them on Keep Pitch
take about 6% of a processor core, and the dearest 64 samples of theirs a fifth of the time those
samples last.

**Nothing in it clicks.** A Loop's seam is 5 ms of what follows End over what follows Start. A Play
over one that is still going, a Stop and a letting go are each a fade of 2 ms.

It has no filter, envelope or volume shape, since a cable to a Filter or an Envelope is that.

**Rec records what is cabled into Sound In**, until Rec again, and is an action like any other: a row, a
button or a key can press it. Several sounds in the cable, as a chord is, are recorded as one.

- **In *Loop* it goes round at once.** The second press ends the take and is the first sample of its next
  turn, so a loop is as long as it was played.
- **Record says what becomes of what is there.** *New Take* is a sound of its own. *On Top* lays more over
  what plays, at each turn for as long as it is recorded.
- **Hear Input** is whether what comes in is heard as it does. *Not a Microphone*, which it is at first,
  lets a synth of the patch through and keeps a microphone out of the speakers beside it. *Always* is for
  headphones.
- **What a microphone brings is put where it was played.** It comes in late by what the devices take, and
  is laid earlier by as much.
- **Each take is a file of the project's**, written once it is over, and the node then
  names it. So undo brings back the take before, the media has every one, and nothing is lost that was
  recorded over.
- **One Tape plays into another** by a cable, and so does one into itself through an Echo.

**A take is played out of memory while it is recorded** (`audio/reel.rs`): a *reel* lies over the file the
node names, and has what was recorded since. The sound's own thread writes it and plays it, so the loop
closes on its sample with no file in between, and the tick makes room ahead of it. A take is ten minutes at
most. A render has reels of its own and leaves those of the show, and its project, as they are.

**It goes onto a timeline by its wave.** Drag the wave onto the rows, or right-click it and choose the
timeline or a new one: that is a clip of the file. The Tape itself, as it is set, is a clip too:
[below](#a-patch-on-a-timeline).

#### Find Loops

**Find Loops… under the wave** opens a window over the Tape that says what its sound is, its tempo, key and
chords, and which 1, 2, 4 or 8 bars of it go round by themselves ([how](media.md#a-whole-song)).

- **A row is the Tape's own Start and End.** A click moves them there, sets Mode to Loop and plays it, as
  one step of undo. The marked row is the one the Tape plays, so the window has nothing to apply. With a
  cable in Start or End it says so and moves nothing.
- **Play** is the click on the wave: on the speakers alone, round and round.
- **Match** is how much what comes after the loop's end sounds like what comes after its start.
- **Seconds a bar** are what a Master Gear's Length takes to run with it.
- **What it got wrong is corrected at the top**: half or double the tempo, the beats to a bar, and *A Beat
  Later*, until the bars begin where they do.
- **Save as a File** cuts the loop out as a WAV in the project's media, both sides of it.

### The Four-Track

Four tracks that run together, each with a cable, a wave, a button to arm it (`●`), **M**ute and **S**olo,
and a Level, a Pan, a Low and a High. Level and Pan are inputs, folded away under *Levels and Pans*, and
Low and High are 12 dB either way under 250 Hz and over 3 kHz. It gives the mix at Left and Right, and is heard
by itself like a Tape.

- **Rec records every armed track that has a cable**, and starts the tape where it stands still. Rec again
  ends it, and the tape goes on. Play is from the beginning, and Stop goes back to it.
- **With Loop, the first recording is how long the tape is.** It comes round on the sample Rec was pressed
  at, and whatever is recorded after goes round in that length, over its end too. Without, the tape gets as
  long as what is recorded and stops at its end.
- **Record is *Replace* or *On Top***, and either comes in and goes out over 20 ms, so a few bars in the
  middle of a track are put in with no click.
- **Hear Input**, a microphone's lateness, the files and undo are as a Tape's. What was recorded together on
  several tracks is one step of undo.
- **A track's wave is dragged** onto a timeline, or anywhere a sound goes, and a right click on it has the
  timelines, *Choose a file…* and *Clear*. A file from the media is dropped on a track.

**Left records and Right only reads**, since each output is worked out by itself
([the engine](#the-engine)) and two that recorded would lay every sound down twice. `NodeDef::speaks` has
the first output of such a node made whenever any is, and before the others.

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
  they multiply it, add semitones, add octaves, multiply. **A list there gives item 3 to pad 3**, as
  does a sound of several voices, and a pad past its end has what the knob starts at. A list of one is
  every pad's. Decay is heard on a pad whose Sustain is under 1.
- **Choke** cuts short what sounds, in 2 ms: a pad that is hit stops every other pad with its number.
  Pads hit at one sample all start. A pad with no file chokes too.
- **Out** takes a pad out of the mix to **A**, **B** or **C**, and nowhere else: a snare on A, and A into a
  Reverb, is a reverb on the snare alone. Left and Right are the mix. Pan is between those two and has no part
  in the others, and in the middle both sides have all of a pad, so Left alone is the whole kit.
- **One Shot** plays to End. **Gate** goes out over *Release* once the action is let go.

A pad's sound is its file, then filter, drive, envelope, level. A filter that still rings at the end of the file
dies away after it. A pad on which nothing was touched is its file to the sample, a hit starts on its own sample, and two hits are alike to the bit. One hit again while it
sounds starts again over the last, which fades in 2 ms. A pad's numbers and the kit's Cutoff and Decay are
read 3000 times a second and go in a straight line between; the kit's Level and Pitch are read at every
sample.

There is no reverb and no echo in it, since those are nodes. The starting kit is seven files made from
the app's own nodes by `examples/starting_kit.rs`, 180 KB in all.

### Analog Kit

A drum machine that needs nothing else: sixteen drums and a bar of sixteen steps on one node. **A new one plays**, so it
is heard as soon as *Mix* is cabled to a Sound Out.

- **No drum is a recording.** Each is the circuit the Rhythm Composer of 1980 had for it, worked out at every sample:
  a pulse of 1 ms into a network that rings, for the bass drum, the toms, the congas, the rim shot and the
  claves; noise through a filter for the clap and the maracas, and both for the snare; and six square waves that never stop
  for the cowbell, the cymbal and the hats. The pitches, lengths and loudnesses are its service notes', and
  the bass drum's and the cymbal's equations are Werner, Abel and Smith's of 2014. What nobody has published is by
  ear, and `analogkit/circuits.rs` says which that is.
- **A drum that is hit while it rings goes on from where it is**, so no two hits of a roll are quite alike. They are
  the same in every render.
- **The steps are a line a drum**, with the accents over them. A click turns one over. The name of the pattern opens the list
  of eight, picking one writes its cells in one step of undo, and once a cell is changed it says *Edited*. *Stop*
  leaves the drums to what is cabled in.
- **Pressing a drum's name plays it and picks it**, and its Tune, Decay and the rest are then at the foot. `Alt` and a
  press learns a MIDI note. Decay is the time until the drum is down to a tenth.
- **Accent** is how hard a hit is and not only how loud, since the circuits bend. *Accent Amount* at 1 is what the machine
  had with its own turned up. Its input accents what is hit while it is down.
- **Every drum has an action input too**, under *Drum Inputs*, for a sequencer, a tracker or a button. The pattern plays those
  same inputs, so both may at once.
- **A step is where the Step Sequencer has it**: a cycle of Time is a bar, Speed 1 is 120 beats a minute, and a
  Master Gear a bar long in Time keeps the two together. **Swing** is where between its neighbors every second step
  falls, 50 % being halfway and 66 % a triplet.
- **The closed hat shuts the open one**, in the 43 ms the circuit takes, whatever output either is on.
- **Level, Pitch and Decay are over every drum's own**, and a list there is an item a drum, from the bass drum down.
  **Drive** bends the whole mix.
- **Out** takes a drum out of the mix, to A, B or C and nowhere else, as a [Drum Sampler's](#the-drum-sampler) does.

### The Poly Mini

A whole analog synth, a voice of it for every note. **One cable of [notes](#a-keyboard) plays it**, as it does
an [FM Synth](#the-fm-synth), with the same three inputs under a heading. It is one node and not a patch because its thirty parts are wired one way.

- **Its face reads as the sound goes**: three oscillators and a noise with a level each, the filter, the
  envelopes. The filter and the two envelopes are drawn, and their handles are Cutoff with Resonance,
  Attack, and Decay with Sustain. A drag is one step of undo, `Shift` is finer, `Escape` puts it back, and a
  double click is what a new node has. Between two handles that are near, each has its own half. Of two in one
  place the Filter's is taken from above and Loudness' from below, and an envelope's Attack from the left and
  its Decay from the right.
- **A click on the preset's name opens the list** of sixteen, over the face. One that is picked writes every
  number and choice but Mono in one step of undo, and is the node's own from there.
- **Range is an organ's feet**: 8 is as it is played, 16 an octave under. *Lo* is seven octaves under, for
  a wobble.
- **Oscillator 3 moves the others**, with *Mod Pitch* and *Mod Filter*, whether or not its Level lets it be
  heard. *Mod Mix* goes from it to the noise. *Free* is that one at middle C whatever is played, so a
  vibrato is as quick on every key. Slower than hearing it is followed 3000 times a second, and at its own rate
  above that, which is FM.
- **Drive** is how hard the mixer goes into the [ladder](#the-ladder), and so how much that bends it.
- **Cutoff, the port, is octaves over the preset's own**, so a cable opens any preset alike. *Key Track* at 1
  moves the filter as the note moves, from middle C.
- **Release** is *Decay*, the time an envelope falls in once more as the key is let go of, or *Off*, out in
  30 ms.
- **Drift** puts each oscillator of each voice a little out of tune, up to about 10 cents, and lets it wander.
  Which way is the node's and the voice's own, the same in every render.
- **Velocity** under each envelope is how much a key's own moves the filter's contour, or how loud it is.

A voice that has gone out is not worked out, so those that are silent cost next to nothing.

### The Computer Bass

A bass synth and the sixteen steps it plays, after the bass line machine of 1981. **It plays itself**: cabled to a
Sound Out it is heard at once. A cable into Notes is instead of its line, which then rests. Notes that overlap slide,
and one struck at 0.85 or harder is an accent. It plays one note at a time.

- **Its knobs are the machine's**, with Drive beside them, and its presets set those and leave the line alone. A click
  on the name opens the list. The filter's picture has a handle, Cutoff across and Resonance up. Cutoff, the port, is
  octaves over that.
- **The Square is the saw through a transistor**, as it was: 71 % wide on the lowest C and 45 % four octaves up, one
  edge round and the other sharp.
- **The filter is a diode ladder**, which is not [the ladder](#the-ladder) of the others: its four poles lean on one
  another, so it bends down more gently. Resonance takes the bass away as it comes up and never quite sings by itself. Every
  capacitor between the parts is in it.
- **An accent is shorter, louder and brighter.** What it adds to the filter goes through a capacitor that has not
  emptied by the next, so accents one after another climb.
- **A step is a note of thirteen, an octave up or down, an accent, a slide, and whether it sounds.** Drag over the notes
  to draw them; a click on a switch turns it over, and `Shift` with one on Gate ties the step to the one before.
  Each click is a step of undo and so is a whole drag, which `Escape` puts back.
- **A gate is 3½ sixths of a step**, and a slide holds it until the next, whose pitch it goes to in 22 ms to within a
  third, whatever the interval.
- **Roll writes a new line**, in the Root and Scale beside it, with as many notes, accents, slides and jumps of an
  octave as the numbers say. It leans on the root, comes back to a few notes and slides into its accents. What it
  wrote are steps like any other, in one step of undo, so a render plays the line it was given.
- **Steps** is how many of the sixteen it goes round. It reads Time as [the Piano Roll](#the-piano-roll) does, sixteen
  steps to a bar, forwards and back. It comes back after the shortest run of steps that repeats.
- **Notes, the output**, is the line for another synth: two notes overlap where it slides, and an accent is at 1 and
  any other at 0.6.

What is published of the machine, and what was set by ear, is in the source: `nodes/sound/computerbass/voice.rs`,
`waves.rs` and `diode.rs`.

### The FM Synth

Six operators, each a sine with an envelope of its own, wired one of thirty-two ways. **One cable
of [notes](#a-keyboard) plays it**, from a row of a timeline's piano roll or a Notes node, with up to
16 at once. Pitch, Gate and Velocity are inputs of their own under a heading, for a patch that works them out,
and one with a cable in it takes that and not what the notes bring.

- **Its numbers are a DX7's**, 0 to 99 for the most part, and mean what they were measured to mean there: a
  Level is 0.75 dB a step, a Rate is how quick, and 99 on an operator that bends another moves that one two
  whole turns. So a sound written down for that instrument can be copied in by hand. The LFO's level is
  the exception: how deep it goes is this node's own.
- **A preset is settings.** The arrows go from one to the next and its name opens the list. Picking one writes
  every number, in one step to undo, and nothing holds them to it after.
- **The wiring is the picture of what plays.** What is heard is at the foot and what bends it is over it, and
  each fills as loud as it is, over 48 dB, by the loudest of the notes. A press picks an operator, there or
  in the tabs.
- **An envelope is dragged by its corners**, across for a Rate and up for a Level. It goes through the
  first three while the key is held, stays at the third, and goes to the fourth once it is let go of. A drag is
  one step of undo, and `Escape` puts it back.
- **Tuned by** is a Ratio of the key's pitch, Coarse times and Fine hundredths more, or Hz, the same for every key.
- **Break, Left and Right** make an operator louder or softer away from a key: Break is 39 near middle C, and the
  curves are how steeply. Rate Key makes the envelope quicker up the keyboard.
- **Brightness** multiplies how far the operators bend one another. At 0 what is left is sines.
- **Vibrato** is how much the pitch listens to the LFO's *To pitch*, and an operator's Tremolo how much its level
  listens to *To level*.

A note is on its own sample, and a key struck again while it sounds goes over in 2 ms. Its numbers are read
1500 times a second and go in a straight line between, so a sound at Pitch is a vibrato and not FM.
A voice that is over costs next to nothing.

### Cozy Tones

A small home keyboard of 1981. **One cable of [notes](#a-keyboard) plays it**, as it does an FM Synth, with the
same three inputs under a heading.

- **A tone is two waves, A and B**, of sixteen steps each, and how one gives way to the other: B is the
  consonant and A the vowel. The picture on the left is both over the four turns they repeat after, and the one
  on the right is how loud each is from when a key goes down to after it goes up.
- **Mod** is the four settings that each tone had. *No Mod* is the tone. In *I* B is struck and A comes in
  after it. *II* comes in slowly, for most, and *I + II* is both.
- **Vibrato** goes up and down 6.3 times a second, for every note together. The chip has no multiplier, so it adds a
  number of three bits to how fast the note goes: *Wide* is 12 to 19 cents each way and *Narrow* half the number, 3 to 8. So it
  is not as deep on every key, and jumps from F to F sharp. *Late* comes in over the first 0.4 s of each note.
- **Rate and Depth** are the vibrato's, and 4 and 0 are the keyboard's own. *Depth* moves that number up a bit
  at a time, so each is twice as far as the one before and in steps as much coarser, to more than an octave at 6. *Rate* is what
  each tick of the vibrato's clock adds to its counter. The clock is no quicker, so a high one skips steps: 8 is
  12.6 times a second, and from about 16 it is a warble.
- **Release** is *Off*, out in 26 ms once the note is all there, *Sustain*, out in 0.85 s, or *Reverb*, which lets the last eighth of a note ring
  for 1.7 s more, or *Both*. A tone that has no slow end has no such ring while it is held.
- **Touch** is how much Velocity counts for. At 0 it is as the keyboard was, which had one loudness.
- **Low Battery** is how flat it is. It sags as an amplifier does: a note comes out whole, the voltage gives way
  under it within 45 ms, so it ducks and tears, and it swells back over a third of a second as the note goes. A
  chord pulls it further than a note, and a loud one ducks what is held under it. The pitch does not move.
- **Bad Speaker** is a small one in a plastic case, and further up one that tears and rattles.
- **Crosstalk** is what gets in from the board: hum, the scan of the keys, hiss, and the bare waves of every note
  that still sounds, as loud at its end as at its beginning. It is there with no key down.

**The three faults are nothing at 0**, which is what a new node has. A Mandolin is struck again 12.6 times a
second, each time from as loud as it is, so its first strikes are one long and one short. Some tones, a Flute for one, sound an octave over the key, as they did.

**What is measured and what is not.** The chip is a NEC µPD931. Its envelopes and its clock are from Robin Whittle's
notes and MAME's model of it (`licenses/mame-upd931.txt`), and the waves and the settings of each tone were worked out from
how the keyboard sounds. There is no recording in it: every note is worked out. The tones were then held against a second
keyboard that nothing had been fitted to, and against seven that Whittle logged off the wires of one: the first wave of
all seven was the same to the step, and the second of six. How deep the vibrato is has never been published, and is as a patent of the
same maker and year has it, [JPS585797A](https://patents.google.com/patent/JPS585797A/en). How slowly *Late* comes in is by ear, and so
are the three faults. Two things follow the keyboards and not the notes: how quick the last part of a note is, and how a
Mandolin is struck again.

**It is one instrument and not a voice for each note**, so what one note does to the battery and the speaker is heard in the
others. One sound leaves it. A list at Level is how loud each note is.

### Drawbar Organ

Three organs behind the same nine drawbars. **One cable of [notes](#a-keyboard) plays it**, 16 at a time, with Pitch and
Gate under a heading for a patch that works them out. How hard a key is struck does nothing.

- **A drawbar is how loud one overtone is**, from the octave under the key to three over it. Pulled down is louder, 3 dB a step from 1 to
  8, and it may stand between two. The number that is just out of the rail is where it is. They are drawn across with one
  stroke, which is one step of undo, double-clicked back to 0, and a right click types one. The ports are under
  **Drawbars**. One with a cable in it is drawn hollow, follows the cable, and a stroke goes past it.
- **Tonewheel** is the organ of church and jazz: 91 wheels that are nearly sines, geared to a motor, so the scale is up to a cent off
  even. A drawbar that would be past either end of them sounds an octave nearer. Ten keys on one drawbar are 2 to 4 dB less than
  ten times one.
- **Transistor** is a combo organ of the sixties. Twelve oscillators are divided by two again and again, so all the octaves of a
  note are locked together. **Combo** is another, brighter and with more of a reed.
- **Tone** is flute to reed on those two. On the Tonewheel it is how worn it is: at 0 a key makes no sound of its own, and further up its
  contacts click, and the wheels beside each one that sounds are heard too.
- **Vibrato** is each organ's own. On the Tonewheel V1 to V3 bend the sound further and further, and C1 to C3 have the sound itself beside that. The
  other two have a plain one, and the Combo's has a **Rate**.
- **Percussion** is the second or the third overtone of the keys, struck and gone: to a thousandth in one second, or in four on *Slow*. It sounds
  again only once every key has been let go of, so a tune played legato has it on its first note alone. It is there whatever the drawbars are at.

**Nothing starts when a key goes down.** Every pitch runs all the time and a key lets it through, so the same pitch in two
notes is in phase and adds up. A note that is bent has pitches of its own, and slides back into the others' within a tenth of a second.

The list has ten registrations. One is all of the organ but how loud it is.

**What is published and what is not.** The gears, the wheels and how far over a key each drawbar is are published, and the length of the
percussion is setBfree's, an open organ. Where the ends fold back and the line of the vibrato are from memory. What the
Transistor and the Combo are made of, the click, the leak and how a chord gives way are by ear.

It is clean by itself. Put it into a [Rotary](#rotary).

### Notes and glides

**A tune is in notes and a Tone is in Hz**, and a Formula's `hz(a)` is what goes between: 60 is middle
C, 69 is 440 Hz, and 12 more is an octave. It takes a list as it takes a number, so a chord is three
notes. `note(a)` is the other way, for a pitch that comes in Hz.

**A glide is a Slew on the note**, before the `hz`, and after a `note` where only Hz come in. An even speed there is even musical steps, which one
on Hz is not: from 100 Hz to 200 is an octave and from 200 to 300 is not. *Rate Limit* takes longer
over a longer way, at Rise and Fall semitones a second, and *Ease* slows as it lands, as a Minimoog's does.
A list of notes glides each by its place, and a note that is a sound glides at every sample.

### FM

**A Tone at another Tone's Phase** moves that one's place in its turn, by its Level in whole turns, and
puts lines on either side of its note, as far apart as the first one's pitch. It is what a DX7 calls FM.
The deeper it goes the more lines there are, each as loud as Bessel's functions say, and the note is in
tune at any depth. A Level that is an Envelope is a brightness that dies away; for more than one turn put
a Multiply between.

**A Tone fed back to itself** goes round through a Last Frame and a Multiply into its own Phase: a
sine that leans over into a saw by 0.16, and is a noise past about 0.3.

A Tone cabled into Pitch does the same in Hz: a wobble where it is slow, by a Multiply and an Add. As FM
it has to grow with the pitch for the tone to stay the same, and what is not even about 0 there puts the
note out of tune, a Tone's own output above all.

### The ladder

A Filter's **Ladder** is a low pass of 24 dB an octave on the Low Pass's own two knobs. Four rungs, each
a gentle filter, stand one after another with the end fed back against the beginning, and each bends
what is loud as a transistor does. So how loud a sound goes in is how thick it comes out: at 0.3, a
Tone's own Level, it is bent a little, at 1 plainly, and **a Multiply before it is its drive**.

Resonance is how loud Cutoff comes out beside what is far under it, as in the other modes, and the low
end stays as loud as it was. From about 20 it feeds itself, and sings at Cutoff with nothing cabled
in: a sine as loud as a new Tone, in tune to 3 cents from 100 Hz to 9 kHz. A sound may move Cutoff at every sample.

It is worked out at the sound's own rate. A full saw at 1318 Hz comes out with 31 to 34 dB less of what
is no part of its note, and a Tone's own saw has as much there, so it is not worth twice the work to be
rid of.

### Pedals

Chorus, Flanger, Phaser, Tremolo, Auto Wah and Pitch Shifter, and beside them Echo and Reverb. They are nodes like any
other, so their order is their cables, and an Oscillator or an Envelope goes into any knob. What bends a sound is a
[Dirt](#dirt) or an [Amp](#amp).

- **Rate is theirs.** Each sweeps by itself, in Hz. For one in time with the show, cable a number into Rate, or set Depth
  to 0 and sweep the thing itself: a Phaser's **Center**, a Flanger's **Delay** and an Auto Wah's **Cutoff** take a cable of sound or numbers.
- **Flanger and Phaser both cut notches.** A Flanger's are evenly spaced all the way up, and a Phaser's few: one for two
  **Stages**. Mix at a half cuts deepest. At a Depth of 1 either sweeps two octaves both ways.
  Feedback is made up for, so turning it up rings and is not louder on the whole.
- **Chorus** keeps its singers 7 to 12 ms late, and Depth swings each by up to 5 ms. How far out of tune that is goes with Rate too.
- **Tremolo's** Smooth is a plain wave. Lamp drops at once and comes back slowly. Chop is on and off. Harmonic parts the
  sound at 700 Hz and fades the low and the high by turns.
- **Auto Wah** waits at Cutoff and goes Range octaves from there when the sound times Sensitivity is 1. A wah for the foot is a
  Filter on Band Pass with a MIDI pedal at its Cutoff.
- **Pitch Shifter** plays the last moments quicker or slower and jumps back to where the sound is most like itself. One note comes
  out as one note, to half a dB. A chord has a little flutter. It is some 10 to 35 ms late, and at a Shift of 0 it is the
  sound itself, to the bit. **A list at Shift is a chord**, a voice an item. Vowels move along, which
  Pitch Snap's do not.
- **Reverb's Spring** is two coils in which the high part is slower than the low, so a hit drips. It carries 110 Hz to 4 kHz.

Tremolo and Pitch Shifter take the voices of a cable one by one. The others add them up first, as Echo does.

### Slicer

Sixteen steps that open and shut a sound, in time. A stroke draws across them, and how high a step is, is how loud it is.
A click under a step ties it to the one before, so the two are one with no gap.

- **Every step has a Pitch**, up to an octave up or down in semitones, drawn the same way. So one chord that is held is a
  melody, which is what *Octaves*, *Runner*, *Cascade* and the presets after them are. Their steps are octaves, fifths and fourths, which
  fit over a chord of any kind. It is the [Pitch Shifter's](#pedals) engine and as late as that, 10 to 35 ms, and a step at 0 is the
  sound itself and not late.
- **And a Filter**: drawn down it takes the highs, up the lows, seven octaves of either.
- **The line on its face is what opens the sound**: both come from one function of where it is, so a Time that is put
  somewhere, or runs backwards, is right at once, and a render repeats.
- **Length, Attack and Release are parts of a step**, so a shape holds at any tempo. An edge takes some 2 ms whatever they say, so none
  of them clicks.
- **Attack goes two ways.** Under 0 it is how much of a slice is a fade in. Over 0 the slice strikes: at 1 it begins half as loud
  again as the sound that came in, the room over the line on the face, and then sinks to 0.6 of the step.
- **Motion is where each slice is between Left and Right**: *Ping-Pong* on one side and then the other, *Random* left, right or the middle
  (the same every time round), *Sweep* slowly over and back, *Cross* over and back and nearer and farther, and *Around* in a circle.
  In the last two one that is behind is duller and quieter, and the far ear hears it later. Those three come round in whole
  patterns of sixteen steps or more. **Sound** is the slices with no Motion, for where one cable is wanted.
- **Mix under 1 has the sound as it came beside the slices**, and Motion moves both.
- **Envelope is the pattern by itself**, 0 to 1 at every sample, and up to 1.5 where it strikes, with Mix no part of it and nothing
  needed at Sound In. Scale it into a Filter's Cutoff, or put a Listen after it to move a picture.
- **Step Size is how long a step is**, from a quarter to a thirty-second, with triplets. Speed 1 is 120 beats a minute, and a
  Master Gear a bar long in Time puts it in step with the sequencers. Steps is how many there are before it begins again,
  which need not be a whole bar.
- **Roll writes a new rhythm**, and a new line where the steps have pitches, a step of undo like any edit. Nothing is rolled while it
  plays.

Several sounds in one cable are added up first. Two patterns at once are two Slicers and an Add.

### Rotary

A cabinet with a horn that turns over a drum, and a microphone on either side of it: **Left** and **Right**.

- **Speed** is *Stop*, *Slow* or *Fast*: 0.8 turns a second and 6.7 for the horn, a little under that for the drum. The horn is there
  in about a second, up or down, and the heavy drum in about five.
- **Switch** goes to Fast, and from Fast to Slow, and **Stop** stops. They are buttons and take a pedal or any event cable. A press picks
  Speed, as a hand would, so the row says which it is, and a render begins at the one it is on.
- **The horn has what is over 800 Hz.** It comes nearer and goes away, so its pitch goes up and down, and it is loud and bright where it
  faces the microphone. The drum has the rest and is louder and quieter, with hardly any pitch to it. Two walls give
  some back.
- **Distance** is how far the microphones are. Near by, one turn is far louder than the other half of it; from 2 m it is a gentle swirl.

There is no drive in it, and it is not late. **Each side is worked out by itself**, so Left alone costs half. Two
that were cabled at different times come together within seconds, since a rotor at its speed slides to where the show's clock has it.
One that stops goes on to the front.

The speeds and times are near what owners of such cabinets have measured. How dull it is from behind, and the walls, are by ear.

### Dirt

Five pedals, each worked out from the resistors, capacitors, diodes and transistors on its schematic, so a knob does
between its ends what it does there.

- **Overdrive** adds what its diodes let through to the sound itself, so a note keeps its edge. It drives
  what is over 720 Hz the most, which is why it tightens an Amp after it.
- **Distortion** is hard, and from a quiet blues to a wall within Drive.
- **Big Fuzz** is two stages one after the other. It is thick, holds a note up as it fades, and with Tone at the middle it has a dip there.
- **Round Fuzz** is two transistors that set each other's rest. It cleans up as the sound gets quieter, so a Multiply
  before it is the guitar's volume knob.
- **Octave Fuzz** folds the lower half of each wave up. Single high notes are an octave up, and chords growl.

**Drive** is the pedal's own knob, **Tone** goes from dull to bright on all of them, and at the same **Level** they are
about as loud as one another. **Mix** has the sound itself beside it, which is good on a bass. Several notes are added up first, so a
chord grinds as it does in a pedal. Full scale is half a volt, a guitar played hard: a synth is
well into it from the start, and is turned down before it for less.

Two Round Fuzz transistors are solved together at every step, and each circuit was held against a general solver of
differential equations: at 220 Hz, from 5 mV to half a volt, the waves are the same to 0.2%.

### Amp

**Gain** is how hard its first tubes are pushed and **Power** its last. Power at the bottom is as loud as it
is further up, only cleaner: **Level** is the volume.

- **American** is clean for long and dips in the middle. **Chime** is bright and its output tubes give way early.
  **British** crunches, and **Modern** has one tube more.
- **Bass, Middle and Treble** are each amp's own capacitors and knobs. They reach into each other, and all
  at a half is not flat: the middle is lower. Bass and Treble down with Middle up is the flattest there is.
- **Sag** is the supply giving way: the front of a hard note comes through, what follows is held down, and it
  comes back in 150 ms. Pitch stays where it is.
- **Speaker** is from a 1 × 8 to a 4 × 12. Off is for an impulse of a real one after it, or for a bass that is to
  stay whole.

The tubes up to the tone knobs are worked out as circuits, grids that fill their capacitors and all. The output
tubes, the supply and the speakers are by ear.

Dirt and Amp work at four times the sound's rate, so that what is bent does not come back as tones that belong to
nothing: of a 4.1 kHz note through Modern, what is heard of those is 80 dB down. That makes each 0.75 ms late,
and Dirt's Mix has the sound itself as late. One takes 1.5 to 5% of a processor core.

### Compressor

It turns a sound down while it is over **Threshold**: at a **Ratio** of 4, 4 dB over comes out as 1. It begins gently, over the
6 dB round Threshold, goes down in **Attack** and comes back in **Release**. **Gain** makes up what was lost, and Mix has the
sound itself beside it.

**A side chain is a cable.** With nothing at **Sidechain** it listens to the sound itself. With a kick there it is
the kick that turns the sound down: a pad or a bass that pumps, or music that makes way for a voice. A cable that is
silent turns nothing down. The kick is not in what comes out, so it goes to a Sound Out or an Add of its own.

To duck a picture as well, put a Listen on the kick.

### Limiter

Nothing over **Ceiling** comes out, to the last sample. It hears 2 ms ahead, is down before something loud is there, and comes
back over **Release**, so a wave is turned down and not cut off. What is under Ceiling is the sound itself, 2 ms late.

Put it last, before the Sound Out. **Gain** pushes a sound into it, which makes all of it louder. Left and right are two
cables and so two Limiters, and each turns down by itself. Ceiling is of the samples: a speaker's wave
goes a little over between them, so it begins at -1 dB and not at 0.

### Graphic EQ

Ten faders an octave apart, from 31 Hz to 16 kHz, each from -12 to +12 dB, and **Out** for all of it.

- **Draw across them.** A press takes a fader and a pull sideways sets every one it crosses. One press is one step of undo, and
  Escape puts it back. A double click is 0, a right click types a number, and Alt and a click learns a MIDI knob.
- **The line is what is heard.** It is worked out from the filters at every pitch and is not drawn from cap to cap. Neighbors
  reach into each other, so the filters are set for what they come to together: ten faders at +6 are 6 dB, and one
  alone leaves the next ones at 0. Between two bands at the same height it dips by 1 dB at most.
- **The bars behind** are how loud each band is as it comes out, over 60 dB.
- **A cable has its fader.** The ports are under **Bands**. A fader with a cable in it is drawn hollow, follows the cable, and a stroke
  goes past it.
- At 0 throughout it is the sound itself, to the bit. The shapes in the list leave Out as it is.

### Bitcrusher

**Rate** is how many times a second it looks at the sound, and it holds what it saw until the next. Nothing is taken out first, so a
pitch over half of Rate comes back as another, lower one. **Bits** is how many heights it knows: 3 are four up, four down and nought. What
is under half a step is silent, so a tail breaks up and is gone. Over 1 it is cut off, as in the machines. Either takes a cable, and
Bits goes by parts of one.

### Pitch Snap

It finds the pitch of a voice and pulls it to the nearest note of its **Key** and **Scale**, without
changing how long anything lasts.

- **Time** is how long it takes to get there. At 0 the voice is on the note at once, vibrato and all, the
  hard effect. From about 0.1 a vibrato stays in and only what is held too high or low is put right.
- **Amount** is how much of the way it goes, and **Shift** moves it by semitones from there, up to two
  octaves.
- **Target** is a pitch in Hz, as a Tone's is, and says the note in place of the scale: a tune sings what
  is spoken, and one beside the voice as it was is a harmony. At 0 the scale has it again.

**The vowel stays.** The voice is laid down in its own periods, nearer together or farther apart, and
each is played as it was sung. So Shift is another note and not another person: a fourth up or down, the
overtones are where the mouth puts them to 3 dB on the average.

**It is 14.3 ms late**, one period of the lowest voice it knows, 70 Hz, up to 1200 Hz. The same goes for
all of it, so a cable round it has to allow for that as for an Echo.

**What has no pitch goes through as it came**, to the bit and as late: silence, breath, an *s*, a *t*. A
note's first two periods or so go through too, 12 to 16 ms, since a pitch is not one until it has come
round. It is for one voice: two at once, or a whole song, have no one pitch.

### Vocoder

A synth that talks. What is said goes into **Voice** and a chord into **Synth**, and out comes the chord with the
words in it. The pitch is the synth's, so a whisper sings too. With either silent it is silent.

- **Synth has to be bright and hold on.** A band can only be as loud as what the synth has there, so a saw speaks
  and a sine hums. A saw comes out with the voice's own balance: what it has less of the higher it goes is put back.
- **Bands** are as wide as the ear's own, from 80 Hz to 11 kHz. 16 are good for words, and 8 are more of a robot.
  They fall off by 18 dB an octave, so a vowel stays in its own, and all together they are flat to 2.5 dB.
- **Attack** and **Release** are how quickly each follows the voice. Short is clear, and a long Release runs one
  word into the next.
- **Shift** moves the mouth and not the note: up is a small one, down a giant's.
- **Sibilance** lets the voice's own *s* and *t* through, over 2 kHz, where a synth has nothing to make one of. It
  listens for what is a hiss, so a vowel is not let through with them.
- **Freeze** holds the vowel there is for as long as it is down.
- **Mix** is all synth at 1 and the voice itself at 0. A voice 20 dB under full leaves the synth as loud as it came, and
  **Level** is for one that is not.

The bars are how loud each band of the voice is, over 60 dB, the lowest at the left.

### Tuner

It says which note one string or one voice is on, by its name, how many cents it is off and its pitch in Hz. In the box in the
middle, 3 cents to either side, is in tune. When it is over, the last note stays there dimly.

**Notes** is that note as a keyboard gives it, so a guitar plays a synth. Each pluck is a note, the same one again too, as
hard as it was plucked, and it ends as the string falls silent. It is one note at a time.

- **Nearest** gives the notes of the keyboard. Another has to be 10 cents past the middle between the two, and for 30 ms, so
  a vibrato is one note. **Follow** gives the pitch as it is, bends and all, and a bend is then no new note.
- **The face names the nearest note** at every moment, so it is never more than 50 cents off. On the way from one to the next it
  may name one that Notes does not give.
- **A4** is what the A is tuned to, and everything goes by it.
- **Gate** is how loud a sound is to begin a note. It ends 6 dB under that.
- **Pitch** and **Cents** are numbers for anything else. They stay at the last note too.

**It is right to a cent** from the low B of a bass to 2 kHz, once a note has stood for half a second. A hiss
covers more of a low sine than of a string: 23 dB under it, one of less than 80 Hz may be 5 off.

**It goes by the first few overtones.** Where a filter closes over a note, what rings in it comes a little later each time
round, and the sound as a whole would read 10 cents flat. A short bass note is right to 2 cents after some 50 ms, and what is
left on the face is from before it was cut off.

**A low note takes longer to know than a high one**, since a pitch is not one until it has come round twice. From the
pluck that is some 13 ms for the A at 440 Hz, 28 for the low E of a guitar at 82, up to 50 where it is plucked at an odd
place, and 65 for the low B of a bass. Notes are a frame later than that, each as far into its frame as it was played, so
the time is as even as the playing.

An octave has to last a tenth of a second where nothing was struck, since a string leaves one of its overtones behind as it
dies. Two strings at once have no one pitch.

### A timeline in a patch

**A row of sounds cabled into a sound input is that sound**, and into any number it is how loud the row
is. The input says which, so there is one cable and nothing to choose. The row comes in mono, mixed as the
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
- **It is in no cable of the row.** The row's button and how loud the row is are of its other clips, and the button
  says so.
  The patch is cabled from its own nodes. The Main Input's *Timeline* does not have it either.
- **Every patch of a timeline that is awake runs**, whether or not one of its clips is on, since it
  has to have run up to there. That costs what the patch costs: about 2% of one processor core for fifty
  nodes, and 8% for two hundred.

**A Tape is a clip too**, of what the node plays: its Start, End, Speed, Pitch, Mode and Level, with what
is cabled into them. Each clip is a Play of its own, beside the node's own Play and any other clip, so the
node's Position, Done and Sound do not know of it. **It is played from where the clip is in it**, after a jump, a
trim or a cut. Put down, it is as long as the file takes, and drawn out it goes round where Mode is *Loop*
and is silent where it is not. With a cable at Speed or Start, how far in a place is can only be reckoned
from the number at that moment, so there a jump lands near and not exactly. It is in its row's cable as
any sound is.

**Rows of actions play a patch**: a row into an Envelope's Gate is a drum on the timeline, each hit on
its own sample.

**A Sound workspace** leads the library with these nodes, in six families (`Family::SOUNDS`): Instruments,
Synth Parts, Notes, Sound Effects, Mixing, and Record and Play. It is born with an Envelope into a Tone
into a Sound Out, silent until its Gate is pressed. Like every kind it orders the library and forbids
nothing.

**A row that is played live keeps to the timeline and not to itself.** A patch's own sounds run on through a
late tick, so a picture that takes long to draw is not heard. A row's samples come with the ticks, so where the engine moves nearer to them or further from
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
  what is recorded is there if the app or the computer stops in the middle. A take that is over full is whole in
  its file, for another program; played here, or rendered, it is cut off at full as any file is, and the app says
  by how much it was too loud.
- **Where a row cannot be written, as on a full disk, that is said at once.** Its take ends there, while the
  timeline and the other rows go on. So does a file at 4 GB, which is 6 hours, or 3 with two sides.
- **What was recorded is never thrown away.** A take with no whole frame to be a clip of stays in Media, and that
  is said, as it is where nothing came to a row at all.
- **Save as… waits for a take to be stopped**, since it is written into the folder that is being copied.
- **A row of notes records the notes that are cabled into it**, on the same terms: a keyboard's, a Piano Roll's or
  another row's. They need no file, and each is as long as it was held. One that is held as the
  recording begins begins with it.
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
and how old the microphone's samples are, where it still gives any. The middle of all that was measured over
the take is where its clip begins in its file (`Clip::from`). A little of what came before is in the file as
well, so the clip can be slipped both ways. What the system does not tell, a wireless headphone's own delay or a mixing desk's, is
**Recording delay**, a number of the timeline's in milliseconds.

### The synths

Help ▸ Example Library ▸ Sound has two, each a patch of these nodes, to play, open and
rewire. `scripts/examples/cat_sound.py` writes them and `tests/synths.rs` plays them.

- **Analog synth** is three Tones with an octave and a detune each, a Hiss, a ladder with an Envelope and
  key tracking, an Envelope for how loud, and a glide.
- **FM electric piano** is four sines in two pairs, each with an Envelope and a ratio, the first of them
  fed back to itself. A harder key bends them more, so it is brighter.

**Each plays a tune as it opens, until a key is struck.** A Reduce finds the hardest of Notes' velocities,
which is 0 until then. After it a Formula takes the keyboard's notes in place of the tune's, and the Step
Sequencer's Time leaps back to where no step begins, so it lets go of what it holds ahead of the key.
A render hears no keyboard, so it has the tune.

A knob's name is in the Formula it is on, as in `cutoff = b`.

## The engine

`audio/engine/` is one plain call: `Engine::play(n)`, the next `n` samples of the show.

- **A patch is a list of steps** (`Program`), each a node's few lines asked for one sample after
  another, in an order where each comes after what it reads. A step runs up to 64 samples before the
  next has its turn, which is a third to a half quicker than one, and a loop runs one sample at a
  time all the same. It is worked out in `f64`, in plain arithmetic, with no code made for it.
- **A step runs once a voice**, a block of samples each, with a `State` a voice. What it reads steps
  by voice, so one voice costs what it did before there were several. How many each has is worked out
  as the program is made (`Widths`).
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
  the wall's where there is no device. A file being recorded is by the show's clock, so it has the
  sound up to 1 in 200 longer or shorter for as long as the two are more than 10 ms apart.
- **Where time is stepped**, a render or a test, the tick plays exactly its own samples. A film has
  every sample of its sound however long a frame took to draw.

**A preview is a second engine beside the show's**, of one node and what is cabled into it, whose
samples go to the monitor as belonging to no file. It waits for a device that is being opened, so the first
one has its beginning.

**A sound that ends is heard to its end.** It fades out in 10 ms, and the monitor plays what waits in its
channel before that goes. A volume turned to nothing takes as long.

**No sound costs nothing.** With no node awake that a sound ends in there is no program, no thread
and no device, and a tick asks one question.

### What cannot get out

- **A NaN, or a number past a million**, is 0 instead, and the node it came from starts again with
  every step of the loop it is in.
- **What is 30 dB over full** at a Sound Out makes it silent until half a second after it has stopped, and its
  flag says why. A loop that feeds itself more than it loses gets there before long. So may one that
  loses very little: an Echo at a Feedback of 0.99 makes a tone that fits its Time up to a hundred times as
  loud.
- **Everything goes through the limiter** the speakers and a file already have
  ([media.md](media.md#monitoring)), so no sum of Sound Outs is over full.
- **A project opens quiet**: a Tone is at 0.3 and a Sound Out at half, and nothing sounds that is
  not cabled to a Sound Out.

## Adding one

1. Copy `nodes/sound/hiss.rs`, the shortest whole one. An input is `knob` where it has a number of
   its own and `input` where it has not; the output is `OUTPUT`. A node with several outputs is a unit
   for each, which asks `Setup::output`, and `Setup::hidden` finds a number that has no port. A node that
   gives notes beside its sound plays them itself where none are cabled in, and `Setup::own` finds those.
   A number only its tick can work out is named in `tells`, and `Setup::told` finds it.
2. A struct holds what the options say and which inputs it reads. `Unit::step` gives one sample from
   `io.get(input)` and `State`, which is everything it remembers. Blocks, threads, edits, loops and
   renders are not its business, and neither are voices: `step` is asked for one. `start_voice` is for
   a node whose voices are not to begin alike, as Hiss's are not.
3. `sound: Some(Role::Makes(|s| unit(...)))`, a line in `REGISTRY`, and one in `words.rs`.
   `Role::Adds` is the same for a node that hears its voices as one.
4. Test it on what it sounds like, with `nodes::sound::bench::Bench`: `level`, `peak` and `power_at`
   a pitch.

A step allocates nothing, waits for nothing, and calls the functions in `audio::engine::wave`, which
give the same bits on every machine. A Formula is the exception: its functions are the system's, so a
film with one in its sound repeats on one machine and may differ in the last bits on another. A node
whose output is a sample late says `delayed: true`.
`cargo run --release --example sound_bench` says what it costs.
