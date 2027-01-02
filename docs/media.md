# Media sources

The microphone, cameras, video files and still pictures — found and painted. All four are CPU nodes, so read
[cpu.md](cpu.md) first: this describes only what is particular to getting real-world data
into the frame on time. MIDI is here too, at the foot, because it is the same problem — a
device on its own thread — with the opposite answer about what to drop.

One shape is common to all of them. **Capture happens on somebody else's thread**, cpal's audio
callback or GStreamer's streaming threads, and the synth thread never waits on it. The handoff
keeps only the newest value: the producer writes it, the consumer takes it, the consumer never
blocks, and a slow consumer drops intermediate values rather than accumulating them. A synth
that is late is worse than a synth that skipped. For audio and a clip it is a
`triple_buffer`; for a camera or a screen it is a one-frame slot, because those frames are the
source's own buffers — see [Cameras](#cameras).

## The Main Input

One video source and one audio source, chosen in the left panel and read by any number of
`maininput` nodes. It is the rig's, like the mixer, and it is split the way the mixer is:
[`crate::maininput`] is the *choice* and `synth/maininput.rs` is what the choice costs — the open
camera, the open capture, the held portal session, which are the synth's for the reason every
open device is. The panel that draws it is `app/maininput.rs`.

**The choice is saved with the project, as silvia's is**, and Open brings back a file, a Syphon
server, an NDI® source, a sound file and the tuning through `MainInput::restored`. A camera, a capture device
and a screen come back as *None* and the monitor off, so a project opens having opened no
device; a Syphon server or an NDI source is another app's picture, so it is taken up
again as soon as it runs, unless [the project came from
elsewhere](architecture.md#what-a-project-may-use-of-this-computer) and nobody has turned it on; see
[decisions.md](decisions.md#the-main-inputs-files-come-back-and-its-devices-do-not).

**What did not come back is still in the project** (`PutAway`): a save writes the camera, the live
sound, the screen and the monitor's level as they were, each until a hand chooses something in its
place, *None* included. A new sound takes the old one's level with it. [An installation's
show](ui.md#an-installation---kiosk) has them on (`MainInput::in_a_show`), but for a screen, which the
system would ask about, and the monitor of live sound, which could howl with nobody there.

One rule runs it: **`Live::reconcile` is called once a frame with the choice and makes what is
open match it.** Nothing else opens or closes anything, so switching sources five times in a
second opens the fifth and only the fifth, and there is no path where the panel says one thing
and a device does another.

**What the machine has is asked on a thread named `devices`**, once at start and again on *Look
for devices again*, and the panel's two lists are empty until it answers, on the first tick
after it does (`Live::ask_devices`, `Live::take_devices`). The asking is slow and has no bound
of ours: GStreamer's ALSA provider opens each card to read its formats, and a USB
webcam's microphone that did not answer held that open through the kernel's control timeouts
for 10.4 s — which, asked in the tick, was the whole of the synth's first tick and so the first
picture of every project. On Linux PulseAudio's provider alone is asked for sound, which opens no
card. `a_device_listing_that_does_not_answer_holds_no_tick` holds the tick
to not waiting for it.

The tuning and the thresholds are the panel's, not the node's, because there is one analysis:
see [decisions.md](decisions.md). **The meters are on the node as well**, read-only: three
band bars with the panel's threshold square drawn where the panel has it, because a level is
set while the band it measures is being watched. The node does not draw the rig's picture —
the panel is holding it a few inches to the left, and one picture drawn twice is once too
many.

**The *Video source* audio is the video source's soundtrack** — an NDI source's own sound ([NDI](#ndi)), or a clip's, decoded as a `video` node's is
(see [A clip's soundtrack](#a-clips-soundtrack)), so a new video source is a new soundtrack
even though the audio choice reads the same, and `reconcile` reopens the audio with the video.
The panel's levels reach a clip's or a sound file's analyzer each frame, as they reach a
capture's audio thread, so its events fire as a microphone's do.

**The *Timeline* audio is a timeline's own sound**, so a patch on a row moves to the soundtrack it
is cut to. It is the timeline being rendered, or the one in front, or else the loudest one that is
out, and silence where there is none. The Main Input mixes it again from the timeline's document
([How a timeline plays](#how-a-timeline-plays)) and analyzes that, at the timeline's own place: what
a patch reacts to is what the file has. Only the panel's Gain is on it, and it is not monitored
again, since the timeline is heard already.

**A clip and a sound file are read at one `position`**, integrated live from the transport's
advance at the file's own speed — a `nodes::phasor::Phasor` at one, so it pauses with the show
and follows a seek — and looped. The Main Input is a source that is *on*: it has no Time, no
Offset and no rate, and everything a hand or a gear does to a clip belongs to a `video` node
([cpu.md](cpu.md#stateful-nodes-step-on-dt)). The frame is chosen by `video`'s rule,
`round(position × frames)` over the clip's own length.
That is what makes offline audio a small thing: a render *drives* the position to each
frame's own time (`Live::drive`), so `Reader::advance_to` analyzes the file at `t = i / fps`
and the clip's frame is the one at `t`, exactly and repeatably — and the position is put back
where live play had it once the render hands the clock back. The render also waits for the
clip's frame, as it waits for a `video`'s: [Video files](#video-files). A device — a microphone, the
loopback, a camera — has no `t` to be read at and hands back whatever it has, which is what
the Output's `!` says about it.

**A picture or a GIF is a file too**, shown through the decoder [an Image/GIF node](#images-and-gifs)
has (`video::stills`) rather than a transcode, so it needs no encoder and keeps its
transparency. A still holds; a GIF plays by its own delays at the same `position`, so a render
finds the same frame for the same time, and waits for the decode as it waits for a clip's frame.
It has no soundtrack, so *Video source* says so and is silent.

### The beat

A [Beat Tracker](nodes.md#cpu-nodes) publishes the beat of the Main Input's sound, and the Main
Input finds it, once for however many there are. `audio::beat` is a small network and a clock, on
the CPU, sixty hops a second, on whichever thread the sound arrives on:

- **The network** (`audio/beat/net.rs`) is aubio's `beatnn`, ported from aubio-ledfx: 48 mel bands of
  a 34 ms spectrum, how far each is over its running mean and how far it rose, through seven causal
  convolutions and a GRU. It answers with the chance that a beat fell two hops ago. Its FFT is as
  long as the sample rate asks, so nothing is resampled. Its 124,305 weights are half floats in the
  binary, 249 KB (`assets/beat/beat.f16`, written by `scripts/beat-weights.py`), and
  `licenses/aubio.txt` says whose they are and what they were trained on.
- **The clock** (`audio/beat/clock.rs`) makes a steady count of that. The tempo is the period the last
  eight seconds repeat at, 60 to 200 BPM with a lean toward 120; peaks near a beat pull the count,
  and it bends to them, never backwards. Four in a row somewhere else move it there, and that jump is
  a new `epoch`. With nothing to hear it counts on at the tempo it had.

`Analysis::beat` carries the count, the period, the confidence and the epoch as of the end of the last
block. A tick counts a device's on by the block's age, for a quarter of a second at most, and takes a
file's as it is.

**It runs only while a Beat Tracker is in the graph**, on a tab open or closed (`Analyzer::want_beat`),
and starts from nothing heard. An Audio In's and a Video node's analyzers carry none.

**A file that starts again at its end is played on**: the analyzer hears the end and the beginning
as one block (`Reader::advance_round`), so a loop of four bars keeps its beat. A seek hears afresh.

**A render's first frame has the beat.** Before it, the tracker hears the twelve seconds of the file or
the timeline that come before the frame, round the end where it loops (`Analyzer::find_beat`), and so
does the live show when the render hands it back. The same film twice has the same beats. A device
goes on as it is, as its bands do.

How well it does: on 25 songs scored against two offline trackers that hear the whole song, 0.89 and
0.90 of the beats at 70 ms with half and double time forgiven, found after 5 to 7 seconds in the
middle song. A hop takes 16 to 18 µs on a desktop CPU, a thousandth of a core.
[`examples/beat_bench`](../examples/beat_bench/main.rs) measures both over WAV files with marks
beside them. **Slow songs, 60 to 70 BPM, are often counted double**, and a Ratio Gear at 1 : 2 halves them.

### A whole song

`audio::song` says what a sound file is: its tempo, every beat and bar, its key, the chords of each bar,
and the stretches of it that loop. [Find Loops](sound.md#find-loops) shows it over a Tape, and
`supersilvia --analyze <file>` and `--loops <file>` print it as JSON. A song of four minutes takes less
than half a second on a desktop CPU, once it is decoded.

- **`Heard` is measured once** (`hear.rs`): the beat network's chance at each sixtieth of a second, what
  begins in three bands, and how much there is of each of the twelve notes: in all of it, in its bass, and over that.
  The notes are read against the tuning of the record itself.
- **`Song` is read from that**, and again at once when a person corrects it (`Asked`: half or double the
  tempo, another number of beats to a bar, a bar that begins later).
- **The beats are one chain** through the network's chances, the best from end to end (`beats.rs`), where
  the Beat Tracker can't look ahead. They bend with a band that speeds up.
- **The beats to a bar**, 3 to 7, are after how many it sounds most like itself (`bars.rs`). A bar begins
  where the bass drum and a new chord are and the snare isn't, and one may be cut short.
- **A chord is known by its bass first** (`harmony.rs`). Fm7 has all of G# major in it and Cmaj7 all of E minor, and the
  bass says which root it is over. What is told apart is major, minor, 7, maj7, m7, sus4, sus2, 5, dim and m7b5, by
  names a [Chord](sound.md#chords-by-name) reads. A seventh is said where it is about as loud as the triad under it. C6 has
  the notes of Am7, so a sixth is called one or the other, and a ninth is its seventh.
- **It may change on any beat.** Another chord costs a little, and half as much where a bar begins: no more than
  that, since the bars are often in the wrong place. What has no clear notes, drums alone, has none. A chord lasts over a rest of a beat or two.
- **A loop is good where the song itself goes round** (`loops.rs`): what follows its end sounds like what
  follows its start, and what led into one like what led into the other. That is its *match*.
- **A cut is just before the attack** nearest the beat, and as long as the song takes to come round,
  measured by what begins there again. A file that is whole bars from end to end is a loop already, and
  its own two ends are kept.

How well it does, on the same 25 songs and against the same two trackers: 0.89 and 0.91 of the beats, half
and double time forgiven, and 0.67 and 0.62 of the first beats of bars. Those two agree on 0.71 of them
with each other. **So the bars are often a beat or two off**, which is what *A Beat Later* is for. The key
of a blurred record is a guess.

[`examples/chord_bench`](../examples/chord_bench/main.rs) measures the chords, as how much of the time the right one is
said: its major or minor triad, and its whole name, with the seventh. Its settings were chosen on half of each set, and
these are the other halves:

| | triad | whole name |
|---|---|---|
| 16 songs of its own, by the app's synths with a bass, drums and a tune | 97% | 94% |
| 16 more, whose chords change on any beat | 91% | 72% |
| 90 recordings of a guitar alone, from [GuitarSet](https://zenodo.org/records/3371780) (CC BY 4.0) | 75% | 61% |

With major and minor alone to say, the whole name would be right 38% of the time on those guitars. A songwriter's
strumming is heard best, 93%, and funk worst, 42%. Taking what rings over each note out of the chord was tried and changed nothing, and a longer look at the
bass was worse.

### Audio inputs by name

The panel lists every input the machine has beneath the default microphone, and a named one is
captured through GStreamer and handed to the same analyzer. On Linux the list is PulseAudio's
and the element `pulsesrc`. **On a Mac the list is Core Audio's own properties** —
`kAudioHardwarePropertyDevices`, then each device's input streams, name and UID — and the
element is `osxaudiosrc unique-id=<UID>`, which picks the device whose UID matches before the
default. The UID persists across boots, so it is what a saved `Device::Pulse` holds there.
GStreamer's device monitor is never asked for audio on a Mac: its `osxaudio` provider binds an
AudioUnit to each microphone to read its formats, which opens it, and from a session that could
not show the permission prompt that probe never returned — and a listing that never returns
leaves the lists empty and nothing else, since it runs on a thread of its own. **On Windows the
list is WASAPI's**, through `wasapi2deviceprovider`, and the element `wasapi2src device=<ID>` on
the endpoint ID, which persists across boots; the other providers that list the same endpoints
again are left out.

### A device and a channel at the Audio In node

An Audio In has a **Device** and a **Channel**, both options of the node and saved with it, so several
of them each hear an input of their own: the kick on one of an interface's, the voice on another.

**Device** is *Microphone or line in*, which is the default input and what a new node has, *System
audio (what you hear)*, or a source by name, as the Main Input's list has them. The menu is drawn from
the last listing (`audio::device::menu`), which is the Main Input's, made on its own thread, or the one
made as a named device is opened. *Look for devices again* is at its foot. The node saves the source's
name: PulseAudio's, an endpoint ID on Windows, a UID on a Mac. One that is not here stays chosen, reads
*(not here)* in the menu and is the node's error, and nothing is put in its place. It goes by its label
where it has been listed since the app started, and by the saved name otherwise.

**Channel** is *All*, the mix, or one by its number, as many as the device has. The mix is the mean of
them all, so one input of eight alone is an eighth as loud in it. Level, bands, spectra, waveform,
thresholds and the monitor are all of what is chosen, one channel on both sides. A number the device
has not is silence and the node's error, *no channel 5: Scarlett has 4 channels*, tried again every two
seconds as a missing device is, before anything of it is opened.

**The channel is picked on the audio thread** (`audio::pick`), out of a stream that carries every
channel, so changing it opens nothing and no other node hears of it. The one before fades into it over
10 ms, since a cut between two waves is a click in every band. A threshold that stood open closes, and
fires again only once the new channel has been under it: a voice already going when it is chosen did
not just come in.

**Every channel has to arrive as itself.** Asked for fewer channels, or for the same number in other
places, a sound server or `audioconvert` mixes them by where they stand in a room, and an interface's
inputs stand nowhere.

- **On Linux an input of more than two channels is read through PipeWire**, by `pipewiresrc` with
  `stream.dont-remix` and caps that give no channel a place. `pulsesrc` cannot ask for that: an input of
  four came as its first two and two of silence. cpal's host is ALSA, which offers the default input as
  two, so a default input of more goes the same way (`platform::audio::default_channels`). Where there
  is no PipeWire to ask, or its socket is kept from a sandbox, as Flatpak's is, the menu has two.
- **On Windows** `wasapi2src` delivers the endpoint's own format, and **on a Mac** `osxaudiosrc` the
  device's. The number is pinned ahead of the conversion on both, so one that differs fails rather than
  being mixed. A driver that shows an interface as several stereo endpoints lists each by itself.

**Each node opens the device for itself.** PipeWire, PulseAudio, WASAPI's shared mode and Core Audio all
give one input to any number of readers. The Main Input still takes a named device as a left and a
right.

### The loopback

*System audio (what you hear)* captures the default output's monitor — what OBS calls Desktop
Audio. cpal cannot: its Linux host is ALSA and ALSA does not expose a PipeWire monitor. So
`Capture` has a second backend, a `pulsesrc ! audioconvert ! appsink` pipeline pinned to stereo
at `track::RATE`, handing blocks to the same analyzer the cpal callback does. The device name
`@DEFAULT_MONITOR@` is resolved by the server on connect, so the loopback **follows** the
default output rather than pinning whichever one was default when the panel was drawn.

**On a Mac the loopback is a Core Audio process tap**, which macOS 14.2 and later offer, and
there is no GStreamer in it. `platform::macos::audio::Tap` describes a stereo tap over every
process (`CATapDescription`'s global tap excluding none), private and unmuted, makes it
(`AudioHardwareCreateProcessTap`), and puts it in a private aggregate device of its own whose
only input is the tap. An IO proc on that device runs on Core Audio's real-time thread, mixes
each cycle's buffers to a left and a right in a block grown once, and hands it to the same analyzer closure
cpal's callback feeds, at the device's own rate. Dropping the capture stops and destroys the
proc, then destroys the aggregate device and the tap. `platform::audio::Tap::open` answers the
tap for `@DEFAULT_MONITOR@` and nothing for any other name, which GStreamer opens, and on Linux
it answers nothing at all; `audio::Stream::Tap` holds it open.

**On Windows the loopback is WASAPI's**, an output endpoint read backwards, through GStreamer
as on Linux: `@DEFAULT_MONITOR@` is `wasapi2src loopback=true`, the default output, which
follows the default when it changes, and every output is listed beside the inputs as a
loopback of its own, named as PulseAudio names a monitor, its endpoint ID with `.monitor`
after it. `Tap::open` answers nothing there too.

Two things differ from Linux on a Mac. **The tap hears everything every process plays, to any output**,
where a PulseAudio monitor is what goes to the default output. **It includes supersilvia**, as
the monitor does on Linux, so monitoring the loopback can feed back on both. It needs only
macOS's audio-capture permission, asked with `NSAudioCaptureUsageDescription` the first time a
tap starts; ScreenCaptureKit's system audio would have needed a stream over a display, and so
the screen's permission or its picker. The aggregate device holds no sub-device, which would
add that device's own inputs beside the tap's, and does not set `tapautostart`, under which
starting the device waits for the first tapped sound on the synth's thread.

### Screen capture

On Wayland an application cannot read the screen; it asks xdg-desktop-portal, the desktop shows
its own picker, and back comes a PipeWire remote — one descriptor and one node. `platform/linux/screen.rs`
does that conversation on a thread with a small tokio runtime, the shape `app/files.rs` uses
for file dialogs, and `Cast` holds the session open for as long as the pipeline reads it:
dropping it is how a capture stops and how the desktop's sharing indicator goes down.

**Every portal call in the process shares one D-Bus connection**, because `ashpd` caches it in
a `OnceLock` — the file dialogs' and the screen cast's alike. Its socket is pumped by a task on
whichever tokio runtime made it, so that runtime has to outlive every later call and nothing
may block it. `platform/linux/portal.rs` is the one runtime that satisfies both, and getting this wrong
does not fail at the call site: the connection stops being serviced, a running capture dies a
minute later, the next portal call never answers, and everything downstream goes black.

**The portal's restore token is thrown away and it always asks.** The token would resume the
same pick with no dialog, which is the rig persisting by another route. It also must never be
written back into `VideoSource`: that enum is compared against the last one to decide whether
to reopen, so a token stored in it is a *change*, and the next frame tore the session down and
put the picker up again, for ever.

**On a Mac the picker is ScreenCaptureKit's own**, `SCContentSharingPicker`, and the capture
has no pipeline. `platform/macos/screen.rs` sets the shared picker up on the main queue and
returns a `Pending` at once, as Linux does; the person chooses a display or a window, and the
observer's answer — on whichever thread the system calls it — builds an `SCStream` over the
choice right there, since the filter it is handed cannot cross threads, and sends back a `Cast`
that holds only the two slots and the stream's stop. Each answer, a choice or a cancel, is the
oldest ask's. **The picker allows a stream for every ask waiting and every stream it started
that is still running**: its `maximumStreamCount` is one unless set, and while that many of its
streams run, `present` shows nothing until one stops, so the Main Input capturing a window left
a Screen Capture node waiting on a picker that never came. The count is set before each
`present` and falls as each `Cast` stops its stream, and the picker stays active while it is
above zero, since the streams it started are what it manages. The stream delivers
`32BGRA` at the content's own size in pixels, the pointer drawn in, on a serial queue of its
own; each sample's `CVPixelBuffer` is published as its `IOSurface`, which the renderer samples
where it lies (see [Frames without a copy](#frames-without-a-copy)), beside the same buffer
locked read-only as bytes, as a camera's buffer is held, and unlocked when the frame drops. A
sample with no picture — the screen did not change — is skipped. **The frame's fourth byte is
not alpha**: ScreenCaptureKit leaves what is outside a window clear, so the frame is a `Bgrx`
layout and the conversion pass writes it opaque. That is read in `SCStream.h`, where the
stream's background colour is clear by default, and not on a captured screen. **The menu
bar's *Stop sharing* ends the stream, and the end reaches the status line two ways**, each
writing *the source stopped* where a pipeline's end of stream is read as *the screen stopped*: the
delegate's `stream:didStopWithError:`, whose error is taken as optional because a nil one has
been seen despite the header, and a sample whose `SCStreamFrameInfoStatus` is
`SCFrameStatusStopped`. A stop the system caused rather than the person carries its reason
after the line. Dropping the `Cast`
stops the stream on the main queue and lets it go once its sample queue has drained. So
`Stream::head` answers an element on Linux and the slots on the Mac, and a `Camera` over the
slots builds no pipeline and only reads them; the panel and the node do not know which.

**On Windows there is no picker**: Windows lets any application read the screen and has no
desktop dialog for choosing one, so `ask`'s `Pending` answers on its first poll with the
primary monitor, `d3d11screencapturesrc show-cursor=true ! d3d11download` — Direct3D 11's
desktop duplication, the pointer drawn in as Linux asks the portal for it, copied into memory
for the same bytes chain a camera's frames take. Another monitor or a window is not offered.

## Audio

`src/audio/` owns the device. cpal calls back with each block, both sides of it go to
[the monitor](#monitoring) and to any file being made, and the block mixed to mono is pushed
through the analyzer and the result published. The callback never allocates after
start-up.

The analysis is a 1024-point real FFT, which is 21 ms at 48 kHz and 47 Hz a bin: enough to
tell a kick from a bass line, and short enough not to be a smoothing in itself. It runs every
`HOP` samples — a quarter of the window, 5.3 ms, about 187 times a second — and **at a fixed
hop rather than once per delivered block**, so the rate does not depend on how a device
chunks its callbacks, so a microphone and a decoded file analyze identically. A DC blocker with
a corner near 25 Hz removes the offset a cheap microphone carries, which would otherwise show
up as a constant level.

`Analysis` carries the time it was written, so a consumer can ask how old the number it is
looking at actually is rather than assuming.

### Three bands

A band is a **center frequency and a Q**, not a fixed span: bass at 100 Hz, mid at 1 kHz,
high at 8 kHz, each spanning `freq / q` around its center. The bins under it are averaged with
logarithmic weighting — a band an octave wide holds far more high bins than low ones, and a
flat mean would let the top of it speak for all of it — measured as a fraction of a seventy
decibel window, and shaped by a power curve.

That is the whole of it: what a band publishes is its own level. **Shaping the number is the
graph's job.** `slew` smooths any uniform number, and an exciter — a departure from a running
median, expanded and soft-clipped, which is what turns "the bass is loud" into "a kick just
landed" — is a node's worth of work that can then be metered, patched and put anywhere. Built
into the analyzer it could be none of those, and every source paid for it whether or not it was
wanted. See [decisions.md](decisions.md#band-shaping-belongs-to-the-graph).

The constants are silvia's, ported deliberately because they are tuned. The **decibel window
is not**: silvia's -100..-30 assumes Web Audio's bin scaling, and `Analyzer::magnitude`
normalizes so a full-scale sine on a bin reads exactly one. Keeping silvia's ceiling pinned
every loud band at one, and a band already at one cannot report that anything happened.

Bands are not isolated and cannot be: a window generous enough to hear quiet music hears a
full-scale tone's leakage two decades away. What a band owes is dominance in its own range.

### Thresholds are crossed where the samples are

Each band, and the volume, has a level it fires at. Crossing up fires `Down` after a hold-off;
falling back fires `Up` with none, because a gate that will not close is worse than one that
closes early — an envelope downstream would be stuck open.

This happens **on the audio thread**, in `Analyzer::cross`, and each crossing carries the
sample it happened on. A block is a few milliseconds and a frame is sixteen, so a crossing
found where the samples are can be placed inside the frame that collects it; one found where
the pictures are is rounded to the frame that noticed. Since [an event carries when it
happened](cpu.md#the-event-half), the first is worth having — and it is the one thing about
this that silvia, checking its thresholds in an animation frame, could not do.

Crossings reach the synth thread inside `Analysis`, in a fixed ring with a running total: the
consumer remembers the total and takes the difference, so each is delivered exactly once and a
consumer that fell far enough behind to lose one is told. The levels go the other way through
atomics, because the callback may not block.

**Why this shape rather than silvia's.** silvia used the Web Audio `AnalyzerNode`, which
smooths over several frames by design and was polled from one animation loop for another to
consume. A transient reached a shader 50 to 100 ms late, and nothing measured that. Here the
only smoothing is what the graph asks for, and the age is a number.

### The scope on the node

Every audio source draws one, and it is two things stacked.

**The spectrum**, on a logarithmic frequency axis, with the bins under each band tinted that
band's color, and a **handle** on it whose X is where the band listens and whose Y is how
narrowly. The spectrum is bucketed onto that same log axis before it is published — not the
FFT's own bins, which are a fixed number of hertz wide and would collapse the three decades
holding all the music into the first column or two. The same buckets are every source's
[Spectrum list](#the-spectrum).

One drag says both: **X is where the band listens and Y is how narrowly**, Q running down the
plot on a log axis — narrow at the top, wide at the bottom, which is how a filter is drawn.
The tint under the handle is the feedback, since the columns a band covers are colored as it
moves. Two axes and no third: a band's own gain and its shaping are the graph's, so the
handle has exactly the two values a band has.

The values behind it are `NodeDef::hidden` controls: stored on the node, saved with the file,
undoable, and with no port and no row. Six number fields would say the same thing without
showing any of it, and the node is already tall. Dragging one writes both keys as **one
command**, so the whole drag is one undo step rather than two a frame.

**The clip is drawn at the foot of the node behind its `Preview` tick**, with the player's
own strip along it — a scrubber that repositions the clip by writing its Offset, so its Time
plays on from where it landed, a speaker that mutes the `monitor` control, and a volume for it. See
[ui.md](ui.md#the-strip-on-a-picture).

**How much of all this is drawn is the node's own**, as silvia's `Uniforms`, `Events` and
`Scope`, with `Preview` on the end of `video`'s — the first two ticks sharing one row and the
last two the headings over the regions they open. `Uniforms` and `Events` hide the output rows
that are uniform numbers and events, which is what a graph wants once it is wired and tuned;
`Scope` closes the scope region and keeps every row, which is what it wants while it is being
wired; and they are independent, so "the events and the scope, but
not the uniforms" is sayable. Each is an ordinary option — saved, undoable, one click one undo
step. Layout reads them off the `Node`, so a node's height is still decided without consulting
the registry, and hiding an output row keeps its cables exactly as collapsing a node does — a
hidden output that carries a cable gathers on the header's right edge, and the cable is drawn
from there; one that carries none has no dot at all. Hiding uniforms and events needs no new
bit on a port, either: a uniform output is a `UniformNumber` and an event output is an
`Action`, and layout can already see both.

**A meter per band** below it: a dot in the band's color, a bar, and the threshold on it as a
twelve-pixel rounded square in the action port's own color. That square is silvia's best idea
in this area — the control that sets the level and the port that emits the event are one
object sitting on the data they measure, and then there is nothing left to explain. It is dim
while parked at one, where nothing can reach it, and bright while the gate it opens is open.

The bar fills with what the graph sees, which is the number the threshold on it is compared
against — the meter and the trigger read the same value, so where the square sits is exactly
where it fires. Like the band handle, the threshold is a `NodeDef::hidden` control — no port,
no row — because a number row beside the square would only say what the square already shows.
`volumeLevel`, the microphone's own fourth threshold, has no meter and stays a port.

Band colors are literal — `theme::Theme::band` is red, green and blue — and, with
[the danger color](design-system.md#one-danger-color), the one place in the editor a color does
not derive from the six anchors. Low-mid-high as
red-green-blue is a convention, and a convention is what makes a dot legible without a
label; a themed triple would rotate with the anchors and stop meaning anything.

### The oscilloscope

Every audio source publishes its waveform as a `VaryingColor` output: a 512x1 texture and eleven
lines of WGSL that sample it and draw a line, silvia's. The primitive underneath is worth more
than the waveform — **a CPU array as a one-dimensional lookup texture a color output samples**
— and a palette, an automation curve, a sequencer lane and an LFO table all want it.

It is also the node that made a texture output stop being addressed by its node: `video`
publishes its picture *and* its waveform, and until then no node had two. See
[nodes.md](nodes.md).

### The spectrum

Every audio source publishes its **Spectrum** as a number list
([nodes.md](nodes.md#lists)): the analyzer's 128 buckets, log-spaced from 20 Hz to 20 kHz, the
same columns the scope draws. A bucket is the loudest FFT bin under it, measured on the bands'
seventy-decibel window, so it reads 0 at silence and 1 for a full-scale sine, about 0.7 twenty
decibels down and about 0.4 forty down; white noise at a third of full scale reads 0.25 to
0.55 across the range. An Audio In's and a Main Input's are multiplied by their Gain, as their
bands are. **Below about 850 Hz a bucket is narrower than an FFT bin**, 47 Hz, so the buckets
there come in runs that read one bin: every bucket from 20 to 90 Hz reads the lowest, and the
lowest three of sixteen bands from 20 Hz rise and fall together.

**It is the analysis as it is this frame.** The buckets are computed on the audio side where
the bands are — the audio thread for a device, the clip's own read for a `video` — and the tick
only publishes the newest. Nothing holds a level up or lets it fall: that is **Lag**'s, a node
with its Rise and Fall in sight, and **Bands** gathers the 128 into as many bands as a patch
draws.

A Main Input with no source chosen and a `video` with no soundtrack publish 128 zeros, so a
count read from the list does not change when the sound arrives.

### The sound as numbers

Two more number lists stand beside the Spectrum, for a patch that draws the sound itself or does
its own arithmetic on it. Each has 512 items, so one matches the other item for item, and two of
either fit a list's 1,024 by a Join.

**Waveform** is the newest 512 samples, oldest first, from −1 to 1: 10.7 ms at 48 kHz. They are
the samples the Oscilloscope draws, before it rounds them to a byte each, and past the DC
blocker the analysis starts with, so an offset a microphone adds does not push the line off
center. A frame at 60 a second is 800 samples, so one frame's waveform does not reach back to the
last one's.

**Raw Spectrum** is the FFT's own bins, evenly spaced: item *i* is *i* × 46.9 Hz at 48 kHz, the
sample rate over 1,024, from 0 Hz to just under half the rate. A file is always read at 48 kHz and a
device at its own rate. Each is the **amplitude** in the last window of 1,024 samples, 1 for a
full-scale sine on the bin and half that on the two beside it, with nothing smoothed, gathered or
turned into decibels. Music is quiet on this scale, its loudest bin a few
tenths and its top octaves about a thousandth. `log10(a) * 20 / 70 + 1` in a Formula is the Spectrum's scale. **Bands** reads any list as
log-spaced, so it is the Spectrum's reader and not this one's.

Both are multiplied by Gain where the Spectrum is, both are 512 zeros in silence, and both are
mono, as the whole analysis is: a source is mixed down before it is analyzed. They are published
only while something is cabled to them, so a row with no cable shows no chart.

### Monitoring

A sound made by nodes reaches the speakers and the files this way too: a Sound Out is one more
source on the mix ([sound.md](sound.md)).

Every audio source has a `monitor` control: **zero is off and anything above it is the level**.
One row rather than a switch and a fader, on nodes that are already tall, and at zero nothing
is queued and no output device is opened — a graph that is not monitoring costs nothing.

The transcoded cache is a picture format, so a `video` node's sound is its soundtrack's decode,
read twice: mixed to mono for the analyzer, and in stereo for the ears (`Reader::play`).

**What is played is the track between where the source was and where it is**, fitted to the time
that went by, and speed, direction and scrubbing need nothing of their own: at 2x a tick reads
two ticks' worth and plays them in one, so it pitches up like tape; a clip played backwards is
heard backwards; scrubbing plays what is dragged over; and a source put somewhere else, or going
past eight times its speed, plays on from where it landed, so a cut sounds like a cut. A stopped
source is silent. Where the sound does not follow on, two milliseconds ease the one into the
other, since a bare edge is a click. At its own speed a track comes out sample for sample. A clip
is read where its Time is and not where its picture is, which stands still for a frame at a time.

**The speakers open only once `Monitor::enable` has been called**, which `main` does. Without it
everything is mixed, metered and taped as ever and no device is opened, so a test or an offline
render never makes a sound.

**A device that is not there is tried again every two seconds** while something is to be heard, and one
that goes is tried for at once: it says it is gone, or it asks for no samples for a second, which is all
a sound server that stopped does. It is opened on a thread of its own, so no tick waits for it. What
came while there was none is not played late. A Sound Out's flag says there are no speakers until there
are.

One device, shared. Each source owns a channel holding samples at the device's rate, resampled
on the way in by linear interpolation carrying its phase across blocks. The mix sums every
channel at its volume, left and right by turns over the device's channels, and holds the sum
under full. The queue is a `Mutex<VecDeque>` rather than a lock-free ring, because a lock-free ring
means `unsafe` and `unsafe` lives in `render/`; the output callback uses `try_lock` and plays
silence rather than waiting, so contention is a click and never a stall.

**A sum over full is turned down, not cut off** (`audio/limit.rs`). Up to 0.99 of full every sample
is what the sources add up to. Over it a limiter turns both sides down together, over the 5
milliseconds before the peak, keeps them down for 25 and lets them back over half a second at most,
so the wave keeps its shape: a tone at 1.4 times full comes out at 0.99 with under 0.2 % that is
not the tone. The speakers and a file have the same limiter. It has to see 5 milliseconds ahead, so
the speakers are that much later; a file is not, since its writer waits for them instead
(`Tape::take`), and what a file has does not depend on how it was cut into blocks.

**A file being made is one more listener on that mix** (`audio/tape.rs`). A `Tape` is a run of
stereo at 48 kHz that starts on the file's first moment, and every source adds to it what it
sends the speakers, at its own place on the show's clock. A clip or a sound file knows which
moments it played. A device's blocks have only their arrival, on a thread of their own, so they
follow one another and are put back on the clock where the device has drifted 60 ms from it.
What a tape takes is the Output's **Sound**: the *Main Input* at its own level, wherever its
Monitor is, since a show played to the room's own sound has it down or it would howl; or *What
you hear*, every source as loud as it is turned up; or *The timeline*, that one's own sound. The
import window's preview is on no tape.
While a render runs, what plays by the clock goes to its tape alone and not to the speakers.

**A channel lives as long as its owner.** A `video` node opens one when it is made, an
`audioin` node's capture and the Main Input's own capture each open one with a clone handed to
the thread that delivers their samples, and the Main Input opens one for a sound file it plays.
The last handle onto a channel to be dropped — the node's, the capture's, or the audio
thread's clone, whichever goes last — takes it out of the mix once what waits in it is played, and the Main Input drops its
file channel whenever its audio source changes. So a node deleted, a capture closed or a source
switched leaves no channel behind, and the output callback walks only what something holds or what is
still to be heard.

A sound input monitors too, and it is the one that can howl — which is why zero is the
default everywhere rather than only here. The device is the system default; by [the tier
test](architecture.md#three-tiers-of-saved-state) a chosen one would be project data, and
nothing chooses one.

### A sound input that goes comes back

`audio::steady` is to a sound input what `video::steady` is to a camera, at the Audio In node and the
Main Input alike, in the editor as in a show. An input that was never there, has failed or was pulled
out is opened again every two seconds, on a thread of its own, the first time too: the tick reads the
answer from a channel and waits on nothing. The log says once that it is missing, and once that it is
back when its first block arrives.

- **While it is away there is silence.** A band above its threshold is let go of, so every *Down* has
  its *Up*. The crossings count on from one capture to the next.
- **An input that sends nothing for ten seconds is not responding**, and is opened again. A quiet room
  sends blocks all the same. The system audio, a monitor and an NDI source are left out of that rule:
  with nothing playing, some of them send nothing.
- **A named input comes back as itself.** PulseAudio and PipeWire put a reader whose device has gone on
  another one without a word. So a name is looked for in the list before it is opened, and once a second
  the stream is asked which device it is on (`Capture::gone`). For up to that second the other device
  may be heard. One of more than two channels on Linux just stops sending, and a second of that is the
  same answer.
- **The default input is whichever the system says it is.** With the interface unplugged that may be
  another microphone. A show that must hear one device names it, at the Main Input or the Audio In.
- *None* opens nothing, and nothing brings a device back that a person turned off.

### The bundle

Every audio-capable source publishes the same ports — `bass`, `mid`, `high` as uniform numbers
and `bassEvent`, `midEvent`, `highEvent` as actions, plus `volumeEvent` on the microphone — so
a graph built against the microphone plays against a video file unchanged. That
interchangeability is worth more than any one of the nodes that has it, and it is why `audioin`
publishes `bass` rather than `low`.

## Cameras

One GStreamer pipeline per camera, ending in an `appsink` with `sync=false`,
`max-buffers=1` and `drop=true`. Those three settings are the policy: do not pace to the
clock, keep one frame, and throw away anything the synth thread did not collect.

**A camera is opened once, however many read it.** A Camera node and the Main Input on the
same camera, or two Camera nodes, read the one pipeline running on it: the first reader opens
it, a later one joins it with a slot of its own that the sink writes each frame into, and the
last to let go stops it. `Auto` is resolved to the camera it means first, so *Auto* and the
same camera chosen by name are one camera. A reader that asks for no size — a Camera node at
Size *Auto*, and the Main Input — takes whatever size the camera was opened at; one that asks
for a different size is refused, and a Camera node
says so on its status line — *FaceTime HD Camera is open elsewhere at 1280x720: set Size to
1280x720 or Auto to share it* — rather than showing a size its menu does not say. Opening a
camera twice is wrong on both machines, differently: V4L2 refuses the second capture as busy,
and AVFoundation starts a second session that sets the device's format for both, so the first
pipeline goes on describing frames by caps that no longer fit them — a crop of a bigger frame,
or a frame that fails to map. A test pattern and a screen are each reader's own.

**Auto opens a camera at 1920x1080, then 1280x720, where the camera offers one**, and at the
first size the camera lists otherwise. What a camera offers is the caps the device monitor
lists for it over `Video/Source` — raw or MJPEG, in system memory — read without opening the
camera, on Linux and on a Mac alike. The size chosen is asked for in the pipeline's caps
filter, with format and framerate left to the camera, and it is the pipeline's size: a later
*Auto* reader shares it, and a reader asking for another is refused as above.

**A device listing on Linux can print `GStreamer-CRITICAL … gst_value_collect_int_range`**, a
burst of about 34 at once, and nothing is wrong with the app. PipeWire's own GStreamer plugin
(`libgstpipewire`), on PipeWire's thread, turns every node's formats into caps while any
listing — the microphones', the cameras' — is started, and a node that takes any size up to
`u32::MAX` becomes an int range of 1 to -1, which GStreamer refuses. On KDE that node is
Plasma's own consumer of a screen cast (`plasma-screencast-node-<n>`, a live window
thumbnail), so the burst comes and goes with Plasma, not with anything the app does. Seen with
PipeWire's plugin on Fedora 44, 28 September 2026.

**A camera that cannot be opened says so in plain words** — *the camera is in use by another
program*, *the camera has no picture of that size: set Size to Auto* — and never by the pipeline,
which the log has with the element that failed and its own message (`fault::source`).

**Nothing converts a camera's frame on the CPU, and nothing copies it before the upload.** The
sink asks for any of the formats the renderer uploads as they are — RGB in four byte orders,
and YUV as three planes (I420, YV12, Y42B, Y444), as NV12, or packed (YUY2, UYVY) — so the
`videoconvert` in front of it passes a webcam's YUY2 or NV12 through untouched and converts
only a format outside that list. The callback maps the buffer and wraps it, mapped, in an
`Arc` (`Pixels::Mapped`): the device's own memory at the device's own stride, held for as long
as the frame is. `tick` takes the newest and hands it to the renderer, which uploads it and
**skips an `Arc` it has already seen**, so holding the same frame across several rendered
frames costs one upload, not one per frame. How the upload goes is in
[rendering.md](rendering.md#source-textures): one copy into a pixel-unpack buffer on the
synth thread, and the YUV-to-RGB conversion as a draw.

**An MJPEG webcam decodes on the video engine.** A webcam sends 720p and up as JPEG far more
often than raw, and `jpegdec` decodes every frame on one CPU thread. `vajpegdec`'s rank is
none, so decodebin would never pick it; the camera's own decodebin puts it at the head of the
decoder list once `jpegparse` has described the stream (`prefer_va_jpeg`), with `jpegdec`
behind it. Raising the rank instead would reach every decodebin in the process, a poster of a
progressive JPEG the engine cannot decode among them. What comes out is the decoder's own
planes in system memory, which take the same path as a raw camera's.

**The handoff is a one-frame slot, not a triple buffer.** A held frame is a buffer the source
cannot reuse, and a triple buffer keeps two stale frames alive in its spare slots — a screen
cast whose compositor lends three buffers then stops for good, since the frame that would
release them can never be drawn. The slot holds only the newest unread frame. The sink writes
it under a lock held for a pointer's swap; `latest` only ever *tries* the lock, and a sink
mid-write is "nothing new" until the next tick. The renderer gives back a frame it imported
once the GPU has finished the draws that sampled it, whether or not another frame has
arrived, so what a source lends comes back at the pace of the GPU and never waits on the
source itself.

**Which camera is a platform question.** On Linux a camera is `v4l2src` on a V4L2 node, and
the node saves its path. The device monitor lists it through V4L2's provider; the path is its
`device.path`, and the name is the card's. **PipeWire's provider is ranked out of the monitor's
reach** (`pass_over_pipewire`) and never asked for sound either: it lets go of its connection before
it stops the thread that listens to it, so a listing crashed when a stream or a device changed as it
ended, as an input opening beside one does. On a Mac it is `avfvideosrc device-index=<n>`, and the node saves
AVFoundation's unique ID, so a project reopens on the same camera whatever else is plugged in
([decisions.md](decisions.md#on-a-mac-a-saved-camera-node-names-the-camera-itself)). The
device monitor over `Video/Source` lists the Mac's cameras through `avfdeviceprovider`, opening
none of them; `avfvideosrc` has no unique-ID property, so the ID is matched in the listing and
the index read off the element the device builds. `vtdec_hw` already outranks `jpegdec`, and
`avfvideosrc` only offers raw NV12, UYVY, YUY2, ARGB and BGRA, all but ARGB uploaded as they
are. **The camera is held to frames in memory**: `avfvideosrc` lists its UYVY and YUY2 as GL
rectangle textures ahead of everything in memory and fixates on the first structure its peer
accepts, and with no size asked for the peer is `decodebin`, which accepts anything — so left
to itself the camera settles on a texture no `videoconvert` can take and stops *not-linked*
before its first frame. The source is `avfvideosrc device-index=<n> ! video/x-raw`. The FaceTime
HD camera lists a 1552x1552 square first, then 1328x1760, 640x480, 1760x1328, 1080x1920,
1280x720 and 1920x1080, so *Auto* opens it at 1920x1080.
On Windows a camera is `mfvideosrc device-path=<path>`, Media Foundation's, and the node saves
the device's symbolic link, which Windows keeps across reboots; the device monitor lists it
through `mfdeviceprovider`, opening none, and the DirectShow and kernel-streaming providers that
list the same cameras again are left out.
**The Camera node's menu on a Mac and on Windows is the cameras by name**, between *Auto* and the test
pattern. It is the list the Main Input's listing made on its own thread, once at start and
again on *Look for devices again* — at the foot of this menu as of the panel's — so drawing
the menu never asks the machine.

The pipeline is opened on the first tick and rebuilt whenever the options change. Before the
first frame arrives the node publishes a 2x2 black placeholder, so a shader sampling it has
a real texture rather than a missing uniform. **A camera that delivers nothing for ten
seconds is not responding** — before its first frame or after its last, counted on the wall
clock from the open by `video::silence` — and its `error` says so, which is the flag on its
header ([ui.md](ui.md#problems)): a camera warms up in a second or two, and one wedged on its
first stream looked, until then, exactly like one warming up.

**A camera that goes comes back** (`video::steady`), at the Camera node and the Main Input
alike. While a camera is stopped, not responding or was never there, it is opened again once a
second, and its last picture stays up. A camera that was running says *the camera stopped: it
comes back when it is plugged in again* until a new frame arrives. Every try is on a thread of
its own, which first lets go of the pipeline that died, since a device still held is busy; the
tick reads the answer from a channel and waits on nothing. On Linux a path that is not there is
refused before anything is listed or opened. *Auto* comes back as the camera it was, and not as
whichever other one is plugged in. A pipeline that has failed is joined by no new reader. A
screen cast is not opened again: the desktop ended it, and asking for another puts up its picker.

A camera's texture output is **delayed**, like an Output's `frame` port: a consumer samples
what the camera last published rather than descending into it. That is what makes a loop
through a camera legal.

### Screen capture as a node

The section above is the rig's one capture, on the panel. **`screencapture` is a node beside
`camera`**, and each instance holds a portal session of its own: it asks on the first tick,
which is the node opening, and gives the session up when the node is deleted. That is what a
second window costs and what it buys — two nodes are two pickers and two captures, and a mix
can hold one window in one corner and another somewhere else.

None of the portal code is new. [`crate::platform::screen`] is a module rather than a
method on the panel, so the node calls the same `ask`, polls the same `Pending` and holds the
same `Cast`; below the descriptor it is a `Camera` over `pipewiresrc`, exactly as the panel's
is — delivering DMA-BUFs where it can, as [Frames without a copy](#frames-without-a-copy)
describes — and on a Mac a `Camera` over the stream's own slots. Two nodes on a Mac are two
asks of the one system picker, answered in the order they asked: the picker comes back for
the second as soon as the first is answered, and it comes up while the panel's own capture
runs, since the picker allows a stream for each capture running and each ask. The rules above hold: one runtime for the process, the session outliving the
pipeline, and the restore token thrown away — **a node asks every run too**.

The node says which of three things it is doing on its status line: waiting for the picker,
capturing, or stopped. *Choose Screen* asks again and *Stop* ends the session, and both are
`Action` inputs with a button on them, so a sequencer can cut a window in or out. A refusal,
a missing `pipewiresrc` and a descriptor that went stale are all the status line and a black
frame; none of them is a panic.

`cargo test` never asks. The node opens the portal on its first tick, so `tests/reset.rs`
names it beside the camera and the microphone as a node it does not instantiate, and nothing
else in the suite ticks every node in the registry. `doctor.sh` asks the portal nothing.

## Syphon

On a Mac, a picture **another app publishes over Syphon** — Resolume's *Composition*, VDMX's
outputs, MadMapper, a Syphon test app — is a video source: the Main Input's *Syphon*, one for
the rig, and a **`syphon` node** per server a patch wants, as `screencapture` is beside the
panel's screen. Publishing is [rendering.md](rendering.md#syphon)'s; this is receiving.
`proposals/syphon.md` is the argument.

**On Windows the same thing is Spout**, a Spout sender in Syphon's place and a Spout receiver
in its client's, behind the same `platform::syphon` service, the same panel choice, node and
ticks. What a person reads is `platform::syphon::NAME` — *Syphon* on a Mac, *Spout* on Windows
— and everything saved is the same on both, the node's slug `syphon`, the Main Input's kind
`syphon`, so a project opens on either. A Spout sender's name is the whole machine's, with no
app beside it, so its label is that name.

**A server is chosen by its label**, "App – Server" on a Mac and the sender's name on Windows,
from the machine's directory as it stands: the node's `Server` menu and the panel's server menu both list what is running now,
read at most twice a second (`video::syphon::labels`, and `menu` for the node's `found`). The
label is what a project saves, because the directory's own ID is new on every run of the other
app. **A server that is not running is waited for**: a `video::syphon::Receiver` looks for its
label every second, connects when it appears, notices within a second when it stops — its
client's `isValid` — keeps the last frame up, says so, and connects again when it comes back.

**Frames need no pipeline.** A client (`platform::syphon::Inlet`, over the framework's
`SyphonClientBase`) is handed the server's `IOSurface` on each new frame, on a thread of its
own, and writes it as a `Pixels::IoSurface` into the one-frame slot a `Camera` adopts, as a
screen's frames are on a Mac (`Source::Syphon`). **Each frame is copied into a texture of
ours**: the server draws into the same surface again for its next frame, so sampling it where
it lies could show a frame half drawn. The frame is marked `nodes::Redrawn`, and the renderer
draws it through [the conversion pass](rendering.md#source-textures) into the source's own
texture — one GPU copy a frame, on the synth's prelude, never waiting. A surface whose pixel
format is zero, as frameworks built before October 2025 leave it, is read as BGRA.

**Two ticks**, on the node and beside the panel's server menu: **Flip** reads the surface the
other way up from the convention's row order, `platform::syphon::BOTTOM_FIRST`, which is the
default: Syphon's is bottom row first and Spout's top row first; **Transparent**
keeps the surface's alpha, where the default reads it opaque, the fourth byte written one by
the copy. The alpha kept is sampled as it lies, premultiplied: Syphon documents no convention,
and the Mac's servers draw premultiplied, as Core Animation and Metal do. A server that publishes the other way up, or with alpha a patch wants, ticks its way
out.

**Linux has neither, and shows none of it** (`platform::syphon::available`): the Main
Input's list does not offer it, the Nodes menu and the browser do not offer the node, and an
Output has no Syphon row ([ui.md](ui.md#syphon)). A Mac's or Windows' project still opens
whole: a panel that chose a server reads *Syphon or Spout (macOS and Windows only)*, its line
says *Syphon is macOS's and Spout Windows'*, and a `syphon` node lists nothing and says the
same. `tests/syphon.rs` receives a server of the process's
own through all of this — the directory, the client, the camera's slot and the renderer's copy
— the right way up, opaque and with alpha; `tests/gpu_iosurface.rs` holds the copy, the flip
and the pixel format of zero on a surface made by hand.

### Spout

On Windows the same source receives a **Spout** sender, through the same `Receiver`, `Inlet`
and `Camera` slot; publishing is [rendering.md](rendering.md#spout)'s. A sender is chosen by its
name, which is its label: Spout's list carries no app name. The list is read from Spout's shared
memory, and a name whose map no longer opens — a sender that crashed — is not offered.

**A receiver is a thread of its own** (`spout client`) that looks at its sender every 4
milliseconds, or every 8 for a sender that does not count its frames: it opens the sender's map,
reads it and closes it, since a receiver that held it would keep a sender that has gone alive
for every Spout app. A new share handle is a new texture — a new sender of that name, a new
size — opened anew on the process's Direct3D 11 device, and the size and format are the opened
texture's, not the map's; a map that no longer opens is a sender that has gone, which the
`Receiver` notices within a second, as it notices a Syphon server stop. A handle is read
zero-extended, as Spout 2.007 reads it, and sign-extended where that fails.

**Each frame is copied**, as a Syphon surface is, but on Direct3D 11 and before the renderer
sees it: under the sender's access mutex, each frame its count says is new — every look, for a
sender that does not count — is copied into one of up to three bridges of the receiver's own,
Direct3D 12 textures on the renderer's device that Direct3D 11 also holds. The frame handed on
is a `Pixels::D3d12` naming that bridge and the fence the copy signals, which the renderer's
queue waits on before [the conversion pass](rendering.md#source-textures) draws it into the
source's own texture; where the driver shares no fence, the receiver's thread waits for the copy
itself. A bridge is copied into again only once every frame that carries it has been let go,
which the renderer does once the GPU has finished reading it.

**Flip and Transparent** read as on a Mac, but Spout's convention is **top row first**, so
Flip reads the texture bottom row first (`D3d12Texture::bottom_first`), and Transparent keeps
the texture's alpha, read as premultiplied, where the default writes it one (`Bgrx` or
`Rgbx`). 8-bit BGRA and RGBA senders are received, sRGB ones as their bytes; any other format,
a texture on another GPU, and a Spout 2.006 sender that shares memory rather than a texture are
refused, and the line says which.

## NDI

**NDI®** sends live video and sound between machines on the local network — Vizrt's, at
[ndi.video](https://ndi.video) — where Syphon and Spout link apps on one machine. `proposals/ndi.md` is the
argument and the decisions.

**The plugin is compiled in; the runtime is the user's.** GStreamer's NDI plugin,
`gst-plugin-ndi` (MPL-2.0, at our `gstreamer` 0.25), is a Cargo dependency, and `video::ndi::
register` hands it to GStreamer as a static plugin at start-up, on the NDI probe's thread, and
before any device monitor runs, so its elements replace any `ndi` plugin the system's GStreamer carries and no
distribution has to package it. The plugin opens the proprietary NDI runtime, `libndi`, with
`libloading` only when an element starts — `libndi.dylib` on a Mac, `libndi.so.6` or `.5` on
Linux, from `NDI_RUNTIME_DIR_V6` or `NDI_RUNTIME_DIR_V5` where set, else by bare name through
the system's loader — so nothing proprietary is linked, building needs no NDI SDK, and the user
installs NDI's free runtime from ndi.video and accepts its licence themselves. `LICENSE` opens
with the AGPL section 7 additional permission for linking with and loading it. Only plain NDI:
the plugin's `advanced-sdk` feature, NDI|HX's, is off.

**The app finds the runtime before the plugin does.** Every path that starts an NDI element —
the probe, a sender, a receiver, the source listing — first has `platform::ndi::preload` open
the runtime: in the variables' folders, then by bare name, as the plugin would, then by its
full path in the system's library folders (`/usr/lib`, `/usr/local/lib`, `/usr/lib64` and
Debian's two), holding the first that opens for the life of the process. On Linux that is what
makes a runtime the loader does not search load at all: Fedora's `ld.so` does not search
`/usr/local/lib`, where NDI's installer puts `libndi.so.6`, and glibc hands the plugin's later
bare-name open the object already loaded under that SONAME. So on Linux the runtime is
installed by putting `libndi.so.6` in `/usr/local/lib` or `/usr/lib64`, with no variable to
set; the app sets none either. `libloading`'s open, in `platform/linux/ndi.rs`, is the one
`unsafe` in `platform/linux/`. On a Mac nothing is opened ahead of the plugin: dyld's fallback
already searches `/usr/local/lib`, where the NDI 6 Runtime's installer puts `libndi.dylib`, nor
on Windows, where the plugin opens `Processing.NDI.Lib.x64.dll` from the folder
`NDI_RUNTIME_DIR_V6` names, which NDI's installer sets.

**Whether the runtime is there is asked once**, on a thread of its own at start-up
(`video::ndi::start`), by starting an `ndisink` in a pipeline of its own as far as the plugin's
own loading, after the preload. Where there is none, every place that offers NDI says *The
NDI® runtime is not installed — get it at ndi.video* (`video::ndi::MISSING`) and where it
looked — the folders the two variables name, where set, then the system's: `/usr/local/lib` and
`/usr/lib` on a Mac, where NDI's installers put `libndi.dylib`, NDI 6 Runtime's own folder in
`Program Files` on Windows, and the usual library folders on Linux. Where a runtime is in one of them and still would not load, it says so by its path, with
the loader's reason or the one the plugin posted, and `video::ndi::absent` tells that apart
from none at all, which an Output's row says as *runtime won't load*. Nothing asks again: the plugin keeps its first answer
for the life of the process, so a runtime installed while the app runs is found on the next
run. **The device provider is ranked out of every device monitor's reach**: a camera's
listing asks for `Video/Source`, which the provider's `Source/Audio/Video/Network` also
answers, and starting it would start NDI's discovery on the network for nobody.

**Receiving** is the Main Input's *NDI* video source, one for the rig, and an **`ndi` node**
per source a patch wants, as the `syphon` node is beside the panel's Syphon server; sending is
[rendering.md](rendering.md#ndi)'s. **A source is chosen by the name NDI gives it**,
`MACHINE (Stream)`, from a menu of what the network has now: the device provider, started by
name the first time a menu asks — the panel asks only while its source is *NDI* and on, and a node
only for the name of a source it has or when its menu opens, so nobody who never chose NDI starts
discovery — and read at most twice a second (`video::ndi::labels`, and
`menu` for the node's `found`). The name is what a project saves, and **it is kept on Open**,
as a Syphon server is, since it opens no device; [a project from
elsewhere](architecture.md#what-a-project-may-use-of-this-computer) connects to it once it is
turned on.

**A received source is a camera** (`Source::Ndi`): `ndisrc ndi-name=… ! ndisrcdemux`, its
video pad into the camera's own appsink, capped to what the renderer uploads, with `sync=false`,
`max-buffers=1` and `drop=true`. `ndisrc` hands UYVY for a source with no alpha and BGRA for
one with it, both as `Pixels::Mapped`, top row first. **NDI's alpha is straight** — the SDK
says of BGRA and RGBA, "This data is not pre-multiplied" — so a BGRA frame received with it is
marked `Mapped::straight_alpha` and premultiplied by the renderer's [conversion
pass](rendering.md#source-textures) as it goes up, never on the CPU. A Main Input and
a node on the same source share one pipeline, keyed apart from every device. A
`video::ndi::Receiver` keeps it open: it opens a source when the listing has it, or every ten
seconds whether or not it does, asks each second whether its pipeline has ended — `ndisrc` ends
the stream after five seconds without a frame — and then **keeps the last frame up, says the
source has gone, and opens it again when it is listed again**. **Transparent** keeps a BGRA
source's alpha; by default it is read opaque, BGRA read as BGRx.

**Its sound reaches the Main Input's analyzer** through the *Video source* audio choice: a
receiver of its own on the same source that asks NDI for sound alone (`bandwidth=10`) and waits
for it however long it is gone, its demuxer's audio pad into the same GStreamer capture a named
microphone uses (`audio::Capture::open_ndi`).

`tests/ndi.rs` is the loopback: a four-quadrant picture sent through `appsrc ! ndisink` and
received with `ndisrc ! ndisrcdemux` in the same process, found by the plugin's device provider
under the name NDI gives it, `MACHINE (stream)`. It holds that a picture sent top row first
comes back top row first, that one sent as BGRA comes back as BGRA with its alpha and one sent
opaque comes back as UYVY — `ndisrc`'s default — and prints how long a frame takes to come
back. **Without the runtime it skips, saying so**, which is what it does on every machine
nobody has installed it on. With it, it needs NDI's discovery, which on Linux is Avahi over the
system bus, or the listing times out. A distrobox shares only the host's session bus, so
`distrobox.ini` links the box's `/run/dbus/system_bus_socket` to the host's.

NDI® is a registered trademark of Vizrt NDI AB.

## Words as a picture

`text` is the one node that draws a letter, and it draws it with what is already in the box:
**pango**, through GStreamer's own `textoverlay`. `nodes/` may take no graphical dependency
and a font rasterizer is one, so the letters are rendered by a pipeline like any other source's
— `videotestsrc pattern=black num-buffers=1 ! textoverlay ! videoconvert ! appsink` — and the
frame comes back over a channel, as packed RGBA (`Delivery::Rgba`) because the tests
read its ink on the CPU and it is drawn once.

**One frame per string.** The pipeline carries `num-buffers=1`: it renders once and is taken
down, all on a worker thread, since building a pipeline and stopping one each take milliseconds
the tick does not have. The node keeps the `Arc` it produced, and every tick after that republishes the
same one — which the renderer skips, having seen it. A still string costs one upload in its
life. A keystroke, a font, a size or an alignment builds a new pipeline; nothing rebuilds a
shader, because the words are a value and the colors are ports.

**The last finished picture stays up until the next is ready.** One pipeline runs at a time,
whatever is asked for meanwhile, and when it lands the node starts on the newest words. So
words that change faster than they can be drawn are shown as often as they can be, the ones
between are skipped, and the last of them is what stays. A string that could not be drawn puts
its error on the node over the last good picture and is not tried again until something
changes. A render holds its frame for the words as it does for a clip
([cpu.md](cpu.md#the-transport)), and stops holding any for a string that was refused or a
drawing ten seconds old.

**The words are literal.** `textoverlay` reads its `text` property as pango markup and has no
property that turns that off, so the string is escaped on its way in: an ampersand and an angle
bracket draw as themselves, and a tag draws as its letters.

**It is `textoverlay` rather than `textrender`,** which are one plugin and one rasterizer.
`textrender` sizes its output to the text it was handed, which would make Size a resolution
rather than a size — a word would fill the frame whatever it said. `textoverlay` draws into a
frame of a stated size, which is silvia's canvas with `fillText` on it, so Size, Align and
Baseline mean here what they mean there. Size goes into the pango description in **pixels**,
`64px`, for the same reason.

**Words taller than the frame are cut off at its edge**, as a canvas would, and Baseline says which
end is kept. `textoverlay` would place them outside the frame at every Baseline but Top, and draw
nothing, so they are drawn on a taller sheet and the frame is cut from it.

**Middle is the middle of the font's lines**, so words that change stay on one line whatever letters
they have. `textoverlay` centers them without the space over the first line's letters, too high by
about a third of a letter, so that space is read from the same words drawn at Top beside it, and the
picture is moved down by it.

**Shrink to fit** draws the words at Size, or at the largest size under it that keeps all of them in
the frame with 25 pixels clear on every side, a sixth of a side too short for that. It is found by drawing: `textoverlay` says how wide
and how tall the words came out, and at most ten drawings end within a twentieth of the largest
size. A line may break between words and never inside one, so one long word shrinks rather than
being broken. Words drawn smaller are placed by their own ink, since the space a font keeps over
and under its letters would cut words that fill the frame.
Words that fit already are the same picture with it on or off.

**One face comes with the app** (`video/faces.rs`), first in every Font menu: Red Hat Display, in four
weights. New words on a timeline are in it, so they are the same on another machine. It is 172 KB
(`assets/faces/`), whole, as its licence reserves its name for the unchanged font, and has Latin letters
only: another is drawn in one of the machine's. It is added to this process's fonts and nobody else's
before the first word is drawn. On Linux each weight is a file in memory that fontconfig is given the
path of. On macOS each is written once beside the log, in `supersilvia/fonts/`, and registered with Core
Text. **On Windows it is not there**: pango finds the system's own fonts there, and a process cannot add
to those for itself alone. Words in it are drawn in the system's sans, and the menu has it only where it
is installed.

The other fonts are the machine's. The Font menu goes on with every family the machine lists, by its first
name, after pango's three generics — read once, the first time the menu is drawn, through the
same library pango finds a family through, so a name on the menu is one it will draw: the
`fontconfig` crate on Linux, on macOS AppKit's `NSFontCollection`, which reads Core Text, and
on Windows DirectWrite's system font collection, each family by its English name where it has
one.
silvia's twenty faces stay declared as the node's choices: the default's home, and the menu on
a machine that cannot list its fonts. The family goes into the pango description closed by a
comma, `Times New Roman, Normal 64px`, since without it pango reads a last word such as
`Roman` or `Condensed` as a style and draws the fallback. A family that is not installed
falls back to the nearest thing there is, which is what a browser did for silvia's own
comma-separated stacks, and a project naming one still loads. So a project opened on
another machine may set the words in a different face — true of silvia too.

## Video files

A delivery file has one keyframe every few seconds and every other frame is a diff, so
showing frame *n* means decoding from the last keyframe forward. That is why scrubbing,
reverse and speed changes fall apart in a browser, and it is a property of the file rather
than of the player.

**Every file is opened through `video::file`**: a clip, its transcode, its soundtrack and its
poster. It reads the size, the rate and the length, and it **refuses a playlist**: HLS, DASH,
Smooth Streaming, SDP and the like are small texts that name addresses, whatever the file is
called, and `decodebin` answers one by fetching them. So `decodebin`'s `autoplug-continue` is
asked at every depth, and a type that is one of those, or whose demuxer's class says it reads
from elsewhere, ends the pipeline before that demuxer is made: *clip.mp4 is a playlist, not a
media file. supersilvia does not open what it points to.* It is why the probe is not
`GstDiscoverer`, which has nowhere to ask. A file whose decoder is not installed says which:
*clip.mp4 needs a decoder that is not installed: H.265 (Main Profile) decoder*.
`tests/media.rs` opens playlists that name a listener of its own and holds it to hearing nothing.

**A video whose picture has no decoder and whose sound can be read** is a sound on a timeline, and
adding it says so: the line above, and *Only its sound was added*. Media says of any file that cannot
be shown that it can't, on its card, and why, in its details.

**The files taken** are `nodes::Accepts`: MP4, MOV, M4V, 3GP, MKV, WebM, AVI, FLV, MPG and MPEG, and a
camcorder's or a broadcast's TS, MTS and M2TS. A phone's HEIC and a browser's AVIF are pictures nothing
here reads, and are not brought in: *HEIC pictures can't be read here. Export it as a JPEG.*

So a clip is **transcoded once on import** into an all-intra stream: a group-of-pictures of
one, every frame a keyframe. From then on any frame is reachable at the same cost, and position becomes the
primitive. Speed, direction and scrubbing all fall out of "which frame do I want this tick".

**A clip is an oscillator whose shape is a frame lookup.** One cycle is one play of the clip,
and the node reads it as every node that moves with time does
([cpu.md](cpu.md#the-oscillator-the-sequencers-and-the-clips)). **Time** counts plays: unplugged
it is ambient time at the clip's native speed, `ctx.clock_at(id, 1 ÷ length)`, one play every
clip length, so a clip pauses with the show and a seek lands it where the playhead puts it; a gear cabled in
replaces it, so a Ratio Gear at 2 : 1 plays it twice as fast and a still number holds it;
running free, Speed −1 plays it backwards. **Offset** is added, 1 a play and its knob a play either way, −1 to 1, and the Loop
option wraps the sum or, at Hold, clamps it to one play, so a negative Offset on Hold waits on
the first frame until the Time has made it up. The frame is `round(position × frames)` (`clip::frame_at`), so a
24 fps clip on a 60 Hz display judders 3:2, as any clip read at a position does, and the same
position is the same frame however it was reached: the node keeps no position of its own. A
slow wave on Offset scratches around the playing clip, and with a still number in Time a cable
on Offset is the whole position.

**A render waits for its frame.** Live, the picture is the newest the worker delivered, so a
jump shows the old frame for a tick while the new one decodes. A render cannot afford that: it
asks `CpuNode::waiting` after each frame it steps, and while the frame a clip asked for has not
arrived it holds — the Output is not drawn, the transport does not move, and only the waiting
nodes tick again — until it has, or five seconds have passed. A clip rendered twice is the same
film to the byte, whatever live play left the decoder holding (`tests/gpu_app.rs`).

**The transcode is on an even rate and the right way up.** A phone drops frames and slows down
in the dark, and its container gives an average, which is the time of no frame in it; a frame
asked for by its number is then a frame the file does not have. So the frames' times are read
first, undecoded and up to 20,000 of them, a count rather than a time so that a clip has one rate
on every machine. Where they keep the rate the file names, that is the rate. Otherwise it is the
finest step they are laid on (`file::cadence`), at most 240 a second, and `videorate` repeats a
frame where there is a gap: every source frame has a place, and none is skipped. An MP4's
rate is worked out from its length, which has a frame or two of nothing at its start as often as not,
so a rate is believed only where all the frames together keep it. A frame stays
until the next one's time (`clip::hold`), as it does in the file: left to itself `videorate` shows
the nearer of the two, and a slide that stands for a minute would go after half of it. A picture that
starts after its sound starts as much later in the copy, which shows its first frame until then
(`clip::in_file_time`).
Pixels that are not square, as DV's and many cameras' are not, are made square. A picture in halves,
a camcorder's or a broadcast's, keeps the first of the two and has the lines between made to go with
it, so nothing that moves is a comb and the rate stays the file's. A phone also
films upright by storing the picture on its side with a tag, which `videoflip` turns by. The size
cap is on the shorter side of the picture as it stands, so an upright 1080x1920 clip is prepared
at 1080x1920, as one on its side is at 1920x1080. The longer side is held to 4096, the most the
H.264 encoders take, so a strip wider than that is prepared smaller. A timeline prepares every clip at
1080, so a 4K film of it is larger than its clips and no sharper than they are at 1080.

**And its colors are BT.709's, whatever the file's are** (`video/bt709.rs`). A phone films HDR, in
HLG or PQ and BT.2020's primaries, and shown as it lies that is gray and dark. So a file whose
transfer is one of those, or whose primaries are BT.2020's or Display P3's, goes through an element
of supersilvia's own, `tobt709`, at the head of every chain that reads the file: the transcode, the
poster, the strip and the preview. The method is the published one. BT.2100 makes light of the
signal, BT.2407's matrix changes the primaries, and BT.2390's tone curve brings the brightest the
picture was graded for down to reference white, which BT.2408 puts at 203 nits. What is under 88
nits, skin and gray cards among it, comes out where an SDR camera puts it. A white page is at 90 %
of the signal and not at 100, since a lamp or the sun is brighter and is to be told from it. BT.601
differs in its matrix alone, which `videoconvert` changes.

A stream may name some of its colors and not the rest, which is filled in to go with what it does
name. One that names none is BT.601 up to 576 lines and BT.709 over that, by the file's height and
not by that of a picture already scaled; a PQ peak that no display has is read as 1000 nits, and a PQ or HLG tag on eight bits is
believed. The element works on the processor, on a quarter of its cores and four at most, since
somebody is editing meanwhile. A 1080p frame is 9 ms of one core and a 4K one, which it halves as it
goes, 10. `tests/colors.rs` holds the five ways a file is read to the same patches.

**And one that can be seen through stays so** (`video/matte.rs`). No hardware encoder takes an alpha
channel, so the copy of a file with one is a frame of twice the pixels: the picture, and 16 pixels
away from it its alpha as a gray one. It is encoded, sought and played backwards as any other, and
the two never part. The alpha goes under a picture that is as wide as it is tall or wider and beside
one that is taller, which keeps the frame within the 4096 an encoder takes, and the copy's comment
says which. `nodes::Matte` is the one place that knows where each lies: the copy is written by it,
its size is read by it, and the renderer's conversion pass puts the two together by it. The colors
are straight in the copy and [premultiplied](rendering.md#alpha) by that pass. A clear pixel is given the
color of the seen ones nearest to it before anything is scaled, so that the halved chroma has no
black or other color to smear into an edge. Such a copy is delivered as bytes everywhere: a 1080p
frame is there 8 ms after it is asked for. Making one costs about 40 ms a frame more, once.

A WebM of VP8 or VP9 and a MOV of PNG are such files, and so is any other whose decoder hands on an
alpha channel. One that is solid all through is too, since only decoding all of it would tell. HDR
with an alpha channel loses it.

**A frame that is not there is answered once.** The original is played as it is for a poster, and
it can still be uneven. A seek that lands on another frame is tried again, and when two agree the
nearest frame stands for the one asked for, under its number, so a render does not wait for it
and the worker rests.

The transcode needs a hardware encoder and decoder pair: the first in the machine's `CODECS`
whose encoder [works](#which-encoder-works) and whose decoder and parser are installed — on Linux
H.264, HEVC, AV1 over VA-API, then the same three over NVENC, with `nvcudah264enc` and
`nvcudah265enc` each behind the older element of its codec, so an Intel part without H.264
encode lands on HEVC and an NVIDIA card on its own plugin; on a Mac H.264, then HEVC, over
VideoToolbox (`vtenc_h264_hw`, `vtenc_h265_hw`, and `vtdec_hw` for both); on Windows NVENC's
three under Linux's `nv-` names, then Quick Sync's, AMF's — decoded by Direct3D 11's decoders,
since AMF has none — and Direct3D 12's H.264, each registered by GStreamer only on a machine
whose GPU and driver offer it. `scripts/doctor.sh`
fails if no pair is present, because importing on the CPU is not a thing that finishes, and a
node's status line names what the machine lacks: VA-API or NVENC on Linux, VideoToolbox on a
Mac, NVENC, Quick Sync, AMF or Direct3D 12 on Windows.

**Every frame a keyframe, at constant quality.** VA-API is `key-int-max=1 rate-control=cqp`,
NVENC `gop-size=1 rc-mode=constqp` — `rate-control=cqp` on the `nvcuda` elements —
VideoToolbox `max-keyframe-interval=1 quality=0.7`, and
Quick Sync, AMF and Direct3D 12 `gop-size=1 rate-control=cqp qp-i=26 qp-p=26`.
VideoToolbox has no constant-QP mode; its `quality`, with the bitrate left automatic, holds a
quality rather than a budget, and 0.7 lands where x264's QP 26 does. A test holds every
available codec's intra chain to a keyframe on every buffer.

**A Mac and a Linux box share cache entries.** The Mac's rows carry Linux's names, `h264` and
`h265`, and prefer H.264 as Linux does, so a project folder imported on one plays on the other
with no *Preparing clip…*. Both machines write standard streams: an all-intra High-profile
H.264 file of the kind Linux writes decodes on `vtdec_hw` bit for bit as ffmpeg decodes it, and
seeks exactly.

**The wait says how long it has been.** `CpuNode::status` reads
`Preparing clip… 40%  0:07` — the words for the wait, the encoder's own position in the file,
and a clock, because a first import of a long clip is minutes and a percentage cannot say
whether the rest is ten seconds or ten minutes away. `Transcode::elapsed` reads a start
recorded on the shared job rather than on the handle, so a second node joining an encode
already running reports the wait that is happening. The line is drawn across the middle of the
node's own **preview** band, which is where the eye already is; `progress` still fills the file
button's bar.

Transcoded clips live in the project's own `cache/`, beside `assets/` — in the folder so
that it plays on another machine without re-encoding, which
[decisions.md](decisions.md#assets-and-the-cache-live-inside-the-project) argues. It is
made on demand, Save never touches it, and it is listed nowhere: a cache, and deleting it
costs a re-import and nothing else. When clips come to be prepared another way, a file's older
copies are removed once its new one is whole.

**Everything derived from a source is named after that source.** A transcode's file name is
the source key *and* a hash of the size cap, the codec and the way it is prepared
(`clip::RECIPE`): importing the same file twice is
free, two machines that chose different codecs keep separate entries in one folder, and the
entries belonging to one asset can be found without knowing which codec made them — which is
what lets [removing an asset](architecture.md#assets) take its cache with it. An asset is
keyed by where it sits in the project rather than by an absolute path, which is what lets the
folder move; a file somebody typed a path to from outside is keyed by that path and its
modification time, since nothing here owns it.

Two nodes importing the same file share one encode; dropping the last of them cancels it and
removes the partial file.

**VideoToolbox loses frames at the edges of a stream, and the Mac works around it.**
GStreamer 1.28's `vtenc` and `vtdec` drain by waiting on VideoToolbox and then pausing their
output task from outside, so a frame handed back during the wait, or queued while the task has
not yet run, is stranded and thrown away; and a `vtdec` flush that lands mid-push leaves frames
from before a seek to come out after it. Under load that was a clip's, a delivery's or an
import's last frame missing, a seek to one of a clip's last frames coming back empty, and a seek
answered with another frame's picture under the wanted frame's timestamp. So on a Mac
`platform::video::settle_before_eos` holds the end of every codec pipeline's stream at each
VideoToolbox element until VideoToolbox has handed back all it was given, which is why the Mac's
delivery rows turn frame reordering off; `Player` names each decoded frame by a stamp put on
the compressed buffer it came from rather than by the decoder's output timestamp; and a seek or
a start that comes back short is tried again, the seek from 34 frames earlier so the output task
must run before the stream ends, after putting back the playing state a decoder's *No valid
frames* error leaves failed. Linux's codecs drain properly, and there none of this changes
anything.

### Which encoder works

**An encoder that is installed is not one that runs**, so `video/hardware.rs` finds out by
encoding: each row of `CODECS` in order, five small frames through its delivery settings, until
one has worked that can be decoded too. NVIDIA's newer drivers are why. GStreamer 1.24's
`nvh264enc` asks for presets they no longer serve and fails on the first frame, while
`nvcudah264enc`, in the same plugin, works; from GStreamer 1.26 the older name is the newer
encoder, and there is no `nvcuda` one. A render and a recording take the first that encodes, and
an import the first that encodes and has its decoder.

What did not work is kept apart, since each has its own remedy: a **plugin that is not
installed**, a plugin that is and **registered no encoder**, which is a GPU or a driver without
one, and an encoder **the driver refused**, with GStreamer's reason. `--check` runs the same trial
and says which.

The trial takes a fraction of a second, so it runs once on a thread of its own from launch, and
nothing on a tick waits for it: a clip asks again on the next. Only a video begun before the
answer is in waits, for ten seconds at most. Where nothing works the Render and Record controls
[say so beforehand](ui.md#the-record-section), and pressing either tries the encoders again
behind the refusal, so one that was only busy is found by the next press. **There is no software
encoder**, as a fallback or for a render; a PNG sequence and a GIF need none.

### Rendering to a file

An offline render writes through `video/encode.rs`: the machine's hardware encoder, in a
delivery's shape rather than the cache's — constant quality and the
encoder's own keyframe interval, since a render is a thing you send someone and nobody
scrubs it here. Frames go in one at a time as RGBA8 rows-top-first, each stamped with its
index over the frame rate, so the file's clock is the render's and not the wall's; the file
is written to a `.part` beside its name and renamed at the end, so a half-written render is
never mistaken for a clip. A rename that is refused is tried again for a second, and then the
finished file stays as the `.part`, which the error names. A live recording goes the same way but
for its muxer, which writes pieces that play before the file is closed
([rendering.md](rendering.md#live-recording)).

A PNG or a GIF whose writing fails is taken away as a video is, so a full disk leaves the
sequence's whole pictures and no cut-off one.

**Sound is a second stream beside the picture**: stereo at 48 kHz, one run as long as the
pictures are, from [the mix](#monitoring). It is AAC at 192 kb/s, by libav's encoder
(`avenc_aac`), which every package carries, or by the FDK plugin where a distribution has that in
its place, and Opus where there is neither, which browsers, VLC and most editors play and some
phones do not. A machine with none of the three writes the picture alone. A sound encoder puts a
lead of its own before what it was given — 1024 samples for libav's AAC, 2048 for FDK's — and the muxer does not say so,
so the closed file's edit list is written to pass over it and to end with the last picture
(`unfinished::skip_lead`). `tests/gpu_sound.rs` renders and records a track of clicks and finds
each on its own moment, within a millisecond.

**A size the encoder does not take is refused before anything is made**, by the widths and heights
its element declares, which the plugins read from the GPU: Intel's H.264 takes 32 to 4096 pixels a
side. The refusal names the limit.

**A pipeline that fails says so on its bus and nowhere else**: frames go on being accepted into
a queue nothing empties. So every push reads the bus, the close waits on it, and the reason comes
back in plain words — *the disk is full*, *the video encoder refused the picture's size or
format*, or the element's own message — with the element, its message and GStreamer's debug text in
the log (`video/fault.rs`). The log also names the encoder, the size, the rate and the file as
each one starts. A file that closes empty is a failure too.

**At most four frames wait for the encoder**, and a push waits for room, so a slow encoder holds
the writer thread rather than filling memory. **Neither that wait nor the close has a time
limit**: a long film on a slow disk takes what it takes. They end when nothing at all has moved
through the pipeline for ten seconds before the first of the file is written, or thirty after,
when a disk may be writing out what it had cached.

The Output's **Save as** select chooses this over the PNG sequence,
which stays the lossless hand-off to an editor. See
[rendering.md](rendering.md#the-render-job).

### A clip's soundtrack

**The cache holds no audio.** It is a picture format, and for a long time that was a bug
rather than a decision: `sink_other_streams` sent every non-video pad to a `fakesink` so
`decodebin` would not error, and nothing ever picked the audio back up, so a `video` node had
no soundtrack to analyze.

It is picked up now, from the **source** rather than from the cache. `audio::Track` decodes
the original once into stereo `i16` at 48 kHz, written into the project's `cache/` beside the
transcode and read a few kilobytes at a time as the playhead needs them. It travels with the
folder for the same reason the transcode does, and is keyed the same way — on the file
alone, not on the size cap, since a resolution change does not change what a track sounds
like. Giving the cache an
audio track instead would mean re-encoding a soundtrack lossily on top of the source, to be
decoded again for every reader.

**The first soundtrack is the one heard** of a file with several, as a screen recorder writes the
desktop and the microphone apart.

**A sample's place in the track is its time in the file**, not its turn: a sound that starts after
its picture has silence before it, a hole in a recording is silent for as long as it lasts, and what an
encoder put before the first sample is left out. A sound within 40 ms of its times is left alone,
since containers round them, and times that start over in the middle go on from where they were.

**An MP3 and an AAC are heard where they were made, not where they are decoded** (`audio/lead.rs`).
Both begin with samples that are not in the sound: 1105 of an MP3, 23 ms at 48 kHz, and at least a
frame of 1024 of an AAC. Where the file's first packet is before its start, as an MP4's edit list has
it, the file has said so and is believed; anywhere else those samples are taken off. Two decoders are out by
an amount of their own, which is put right first: FAAD is a frame early, and FDK's 15 ms late. A
click is then on its sample as it is in a WAV. An AAC whose encoder began with two frames, as FDK's
does, and whose file does not say so is still one frame late.

**Only the sound is decoded.** `decodebin` is told to leave the picture as it is in the file, so a
track costs reading the file: two minutes of 1080p take 0.13 seconds, where decoding the pictures to
throw them away took 6.7, and a hundred clips let go of at once take 96 MB and not 1.5 GB. What
is decoded waits for the disk, so a film on a slow drive is not held in memory instead.

The decode writes into a temporary named for itself and renames it over the track once whole,
so a `video` node and the Main Input decoding one clip at once both get the whole track. A
file with no audio stream ends the decode as soon as `decodebin` has exposed its last pad, as
an empty track, rather than leaving the pipeline waiting on an appsink nothing will reach; a
decode error, or a soundtrack whose decoder is not installed, ends it with no track written, which
the Main Input says.

The samples are indexed by time rather than played, which is what makes the analysis follow
the picture wherever it goes: a scrub scrubs the sound, a clip played backwards reads
backwards, and
frame *n* analyzed twice gives the same numbers — which is what a render against an audio
track will need. A short forward move feeds every sample it passed over, so a crossing inside
it is dated by its own sample; a backwards or long move is a **jump**, which resets the
analyzer, reads one window at the destination, and reports no crossing, because arriving
somewhere is not the same as something happening there. The gates are closed by the jump too,
or a level already above its threshold at the destination would deliver an `Up` that nothing
had opened.

Measured on 67 minutes of 1080p: 9 seconds to decode, 772 MB on disk, 0.03 ms to reopen
on the next launch, 64 µs for a random seek and 46 µs a frame playing forward — against a
frame budget of 16,700 µs. Holding those samples in memory instead would cost the 772 MB and
the 9 seconds *on every launch*, to save none of that.

## Images and GIFs

`imagegif` is the smallest source there is: an [`Asset` option](nodes.md#option-kinds) naming
a file, one texture output, a Time and an Offset. It takes png, jpg, jpeg, gif and webp — the
four formats the `image` crate is built with — and everything about it is the shape
`video` already had, one size down.

**It draws the picture it is holding**, under the same **Preview** heading the clip node's
band is under and through the same [`nodes::Region::Preview`](ui.md#preview-and-on-node-render)
region — a fixed 16:9 box of the body's width, letterboxed. It is the node whose entire
content is one still picture, so a row of them reads as a contact sheet the way silvia's does.

**The decode is on a worker and the tick polls it** (`video::stills`, which the Main Input shows
its pictures through as well). A file is read the moment the option
points at one: a thread opens it, decodes it, and sends the frames back through an
`mpsc::channel` the tick drains with `try_recv`, exactly as a transcode's result arrives.
**Each frame is premultiplied there**, once, since a PNG's and a GIF's pixels are straight and
every picture in the graph is premultiplied
([decisions.md](decisions.md#colors-in-the-graph-are-premultiplied)), rounded to the nearest
byte (`nodes::alpha`).
`status` says how many frames have landed while it is working, drawn across the middle of the
picture band, and it is a count rather than a fraction on purpose — **a GIF says nowhere in
its header how long it is**, so there is no total to be a fraction of. A decode
that fails reaches `error()` and the status line, and the node publishes a 2x2 black frame so
a shader sampling it has a real texture rather than a missing uniform.

**A GIF plays by its own delays.** Each frame carries the delay it was authored with, and the
node reads where it is in plays of the whole animation, `video`'s rule: at Speed 1, or in Loop
mode unplugged, its own pace, one play every length of its delays, so it pauses with the show;
Speed 2 plays it twice as fast and −1 backwards, and in Loop mode a gear cabled into Time
replaces it, a Ratio Gear at 2 : 1 twice as fast and a still number holding it. **Offset is added**, in plays, 1 across the whole
animation laid over the delays and its knob −1 to 1, and the sum wraps as a GIF does, before
zero as after it. The frame shown is the one
whose delay the sum falls inside, so the same sum is the same frame however it was reached,
and the node keeps no playhead of its own. A frame may claim a delay of zero, which every
player clamps and so does this. A still is one frame with no delay, and Time and Offset do
nothing to it. `frame` and
`frames` are uniform numbers: where the playhead is, and how many there are.

**A picture stands the way it was taken.** A camera held on its side writes the picture as it lay on
the sensor, and in the file's EXIF how it is to be turned, one of eight ways. The reader turns it as
it decodes it and says the turned size, which is what a timeline places it by; the card, the pictures
along it and the project tab's preview come from the same reader.

**A picture is measured before it is read.** Its size is in the file's first bytes and is only a
claim: a GIF of 43 bytes can say 65535 pixels a side. So the size is read alone, and a side over
16384, the largest texture of every GPU the app runs on, is refused on the node — *huge.gif is
65535x65535: the largest picture is 16384 on a side* — as is a still over 512 MB decoded or a
GIF whose one frame is over 256 MB, *too large to load*. Each GIF frame is
held to the same before it is allocated. `video::png` reads a PNG's header for itself, by the
same rule, for the asset cards.

**A GIF of up to 256 MB of frames is held whole, and a longer one is decoded as it plays**
(`video::roll`). At 800 by 450 that is seven seconds of it, and at 1080p a little over one. Such a
GIF is gone through once for its frames and their delays, and then a thread of its reader's own
holds 64 MB of frames around the one that is on, half of them ahead: a frame takes 4 ms at 800 by
450 and 21 at 1080p, so one that plays forward is always there. A GIF is read from its start and no
other way, so a jump back, or playing backwards, starts over, and what was on stays on until the
frame is reached. A render waits for it. Each node, clip and Main Input that shows one has a place
of its own in it.

**A GIF of more than 65,536 frames, or 64 GB of them, is refused** as too long, since nothing in the
file says how many are coming and a small one can go on for days.

**Why an image crate, given `video/png.rs`.** PNG in and out is still GStreamer's, and
`decodebin` decodes a PNG, a JPEG and a WebP too. It cannot decode a GIF: no machine this has
run on has a gif loader behind `gdkpixbufdec`, whose caps list every other still format and
not that one, and there is no `avdec_gif` without the libav plugin — `decodebin` answers
`not-linked` and the pipeline never prerolls. So the one thing the crate is here for is the
one thing that cannot be got any other way. See
[decisions.md](decisions.md#the-image-crate-is-for-the-gif-and-nothing-else).

**Its poster is the asset machinery's, unchanged.** A PNG is its own picture and the card
draws the file; a JPEG and a WebP get a frame decoded out of them into `cache/` like any
other asset; a GIF gets no poster on a machine whose GStreamer cannot decode one, and keeps
the icon its extension gives it. See [Posters](#posters).

## How a timeline plays

A timeline is an Output whose CPU half (`nodes/timeline.rs`) plays its clips. Each tick it finds
the frame under its playhead, which `synth/heads.rs` keeps, brings the picture of every clip there to
it, hands the renderer the layers ([rendering.md](rendering.md#a-timelines-picture)), and plays the
sound between the last tick's place and this one's.

**A clip's picture is the frame its document says**: `Clip::second_at` for the frame under the
playhead, and the frame of the file that is on at it. It is exact forward, backward, held, and at any
speed. Past either end of the file the nearest frame there is stays.

**An automation row's number is its curve at the frame under the playhead**, or at the part of one
(`Automation::at`, by `Synth::cue_of`), worked out each tick from its keys and the playhead
alone. So a film of the timeline, or of a patch the row goes into, has the same number on every frame
as playing it has. A patch one goes into plays with its timeline, as one that reads a tag does.

**A timeline nobody sees reads no file** (`Cue::unseen`). It may be playing all the same, for what its
automation rows move, and its pictures stay as they were last seen until its tab, a deck, a window or a
patch that is drawn has them again. Its sound is read where it is heard, or where a tag of it is.

**A clip has one slot while it plays**, of the 32 ports a timeline publishes its pictures under
(`clip0` to `clip31`), so a texture is never given to another clip under a picture that is being
drawn. A slot holds one decoder, one still or GIF, or one picture of words. More than 32 at once and
the rest are not shown, which the node says.

**What plays next is opened before it is seen** (`nodes/timeline/near.rs`): up to four clips a row
that begin within a second of the playhead, the way it is going, and the start of the range when a
loop is about to go round to it. A decoder is of a file and not of a clip, so a cut between two clips
that go on in the same file keeps the one that is playing, and two clips of one file on screen together
have two. One that nothing is near is closed a second later. Decoders are opened and closed on threads
of their own (`video/reel.rs`).

**On Linux every pipeline has the one VA-API display** (`platform::video::one_display`), which is
never closed. Intel's driver keeps some things of all displays in one place and frees them when any
is closed, so a decoder closed while another opened took the app down about once in a thousand.
Twenty-four 1080p decoders stepping together take 21 ms a frame with it, the same as with a display
each, as long as frames stay on the GPU. Copied to system memory they take 56 ms and not 22.

**A video plays from the conversion a Video node makes**, at the same cap, so a file on both is
converted once. The clips near the playhead are converted first and at once, and the others one at a
time. A video that is not converted yet shows its poster, where it has one.

**Live, nothing waits and nothing goes black.** Scrubbing, each clip asks for the newest frame
wanted and shows the last one it was given. Where a clip on screen has no picture at all yet, the
whole frame stays as it was, for a second at most. A file that is missing, or a patch that is gone,
shows nothing, and the node says which.

**A render holds each frame until all of it is there**: the exact frame of every clip, every
conversion, every picture of words, every sound and the grains of those that keep their pitch. Its
Outputs start from black. So it is the same film twice.

**The patches on clips that begin within a second run before their cut** (`Layers::warming`), the way
the playhead goes, so one with memory has some when it is seen. What such a patch reads of the
timeline is what is on the frame meanwhile. A render runs those of its first frame through its
warm-up.

**A copy that will not open, or stops giving frames, is opened again, and then made again once**
(`Film::lose`). One that is no better after that is an error the node names, and is tried again every
few seconds. **A copy with a hole in it is made again too** (`Film::doubt`): it has every frame, so
where a later one comes for the one that was asked, that one is missing. A second decoder is asked,
and if it says as much within two seconds the copy is made again, once. A frame that the hole goes
through is one that is missing too (`clip::drop_holed`): not every decoder says that it has half a
picture, so a stretch of noughts, which H.264 and HEVC never write, keeps it from them. A copy and a
soundtrack are on the disk before they have their names (`clip::landed`), so a machine that goes off
leaves neither with holes.

### A tag is rows and clips in a patch

A row of a timeline, or some of its clips, goes into a patch by a cable from its **tag**: a node that
says which (`timeline::tag::Of`) and has one port ([nodes.md](nodes.md#tags)). It is made with its
first cable and goes with its last, or with its row. A clip's tag stays while it has a cable, also
with no clip left, and is transparent then: a clip that is cut out and pasted back is in it again. A
clip made from one in a tag is in that tag too.

**A tag of pictures is those clips alone at the playhead**: placed, cropped, faded and cross-faded
over nothing, at the size of the timeline's frame. **What is off is left out of the film and still goes
into patches by its own cable**, so it can be there for a patch alone: a row that is off is in its tag,
and a clip that is off is in a tag of clips and not in its row's (`Of::holds`). Where nothing is on, the
tag is transparent. The timeline's node gives the layers (`Layers::tags`), only of the tags something
draws from, and opens the files of what is off only for those.
[rendering.md](rendering.md#a-timelines-picture) has how they are drawn.

**One is the layers under a row** (`Of::Under`): every picture that is on, of the rows behind that one that
are (`Of::rows`). It names the row and nothing of who reads it, so it is there for a patch on no timeline
too.

**And one is all of the film** (`Of::All`): what an export of the timeline has on that frame. So a
timeline is on another one, through a patch that is a clip there. It is a tag and not the timeline's
Output, whose frame another patch has a tick late ([rendering.md](rendering.md)): a tag is drawn first, so
a film of the second has the first from its first frame. A patch in the film it reads is a loop, and has
the frame before.

**A tag of sounds is a number in an input for one: how loud those are at the playhead** (`Tracks::loud`), with their
Volume, their fades and what they cross into, 0 to 1 on the scale of [Audio In](#the-sound-as-numbers)'s
Level: the root of the mean square of the last 1024 samples up to there. It is worked out from the
mix and the place alone, so it is the same playing, paused, scrubbed and in a film. A row that is off
is not heard and has its number all the same. Its timeline ticks ahead of the rest, so a patch has
this tick's.

**In an input for a sound the same tag is those sounds themselves** (`Sounds::bring`), sample for
sample as the timeline would mix them, both sides as one: their Volume, fades, crossings, loops and
speed are in it. It is one rule for every way in, the dot of a row, the menu of an input and a clip that
is taken there ([sound.md](sound.md#a-timeline-in-a-patch)). A hand on a playhead that stands still is
heard from the timeline and not through the patch.

**And one is what captions say** (`Of::Words`): the text of the line at the playhead (`Timeline::said`),
and an empty one between two. It is beside the tag of the same row's picture and not in place of it. A row
that is off says its lines all the same, so its captions can be set in a patch alone, and a line that is off
is not said. Where a line fades into the next, half of the way is each one's. It is there on the tick, as a
sound's number is, and needs nobody looking at the timeline.

### A timeline's words

**Words are drawn before they are seen** (`video/lettering.rs`), on workers: the picture of a text
clip, then the next clips', and with nothing else to draw every text clip within ten seconds of the
playhead, nearest first. So captions that play are never late, and one gone to from far off is there
in the frame or two it takes to draw. At most three are drawn at once, and six with those on the
frame. Drawn words are kept up to 128 MB past those in use. A clip keeps its last picture until the
new one is in.

**How tall the lines of a text are is measured** (`text::sheet`). `textoverlay` says how far the
lowest letter ends under the highest and nothing of the lines, and letters another font stands in for,
Japanese or Arabic ones, have lines of another height. So the same words are set a second time beside
the first, unseen, between two full stops, which are as much farther apart than two on lines that
follow one another as the words are tall. The words stand in the middle of their lines, whatever
script they are in, and a panel is round all of them.

**An outline's width and how far a shadow reaches are in hundredths of the letters' size**, so a size
changed by hand takes them with it. A shadow is what is left of its color at each point's distance
from the letters and the line round them, a fifth of its reach lower than they are. Those distances
are the outline's own, so it costs no blur.

**Words shown larger are drawn larger** (`Lettering::larger`), so they are sharp at any Scale: at the
largest their clip has while it is on, up to four times and 8000 pixels a side. A Scale that moves is
one picture for the whole clip and not one a frame. That is so in a patch too, which has them as
they are in the frame.

### A timeline's sound

`audio/cut.rs` mixes it, and `mix` is the whole of it: a stretch of the timeline in, its stereo
samples out. The speakers, a file and the Main Input's analysis are all that one function.

- **A clip begins and ends on a whole sample**, so clips that meet have no sample between them and
  none twice. At its own speed a clip's samples come out untouched, and one cut in two is, sample
  for sample, the one it was.
- **A hard cut does not tick**: a clip that neither fades nor crosses another there comes in and goes
  out over two thousandths of a second. Not where the clip beside it goes on with the same sound,
  where nothing is cut; where that is only louder or quieter, the change is eased instead.
- **Clips that overlap cross-fade at equal power**: a cosine going and a sine coming. A clip's own
  fades are straight lines, over that. A volume with keys is read at every sample.
- **At another speed it keeps its pitch** (`audio/stretch.rs`): it is laid from short grains of the
  file as it was recorded, taken from farther apart or nearer. Which grains is worked out once for a
  whole clip, or for all the pieces it was cut into (`audio/takes.rs`), so a cut in it is not heard and
  a clip is the same wherever it is come to. It reads the whole clip, so it is a worker's, one clip at
  a time: until it is in, the clip goes as tape does, up and down with its speed. A clip that says so
  always does.
- A clip that plays backwards is heard backwards. One that is held is silent.
- **A patch's sound is a clip too** ([sound.md](sound.md#a-patch-on-a-timeline)). A Tape is played here,
  by an engine of its own for each clip (`nodes/timeline/files.rs`). A Sound Out plays in the engine of the patches, and
  this works out how loud its clips are at every sample, which that engine is given and turns it to.
- A file is decoded once, on a thread, into the track every reader of it shares
  ([A clip's soundtrack](#a-clips-soundtrack)). Until it is in, its clips are silent.

Playing, a tick plays every sample since the last, round a loop and into the end included, and a jump
plays on from where it lands.

**A playhead that stands and is put somewhere plays the frame it is on** (`audio/scrub.rs`): dragged
along the ruler, stepped a frame at a time, wound or sent to a cut. That is the frame's own sound,
at its own pitch and forwards whichever way the hand goes, with a hundredth of a second either side
to come and go in, so a clap is heard on the frame it is on. One is heard at a time. The next comes
in as the last goes and is of where the playhead is by then, so a slow hand hears every frame and a
fast one as many as there is time for. Held still it is silent. It is what the speakers and a file
both have, as playing is. A timeline that has not got the show's playhead is put somewhere without a
sound, so nobody hears one being set while the show is out.

**A timeline is heard where it is seen**: at full on its own tab and on a patch that reads it, in its own
window and sent out; on a deck by the deck's share of the fade, the two shares of one power. While the timeline in front,
or the one being rendered, has sounds of its own, the Main Input is silent on the speakers, so what
is heard is what the file will have and never the soundtrack twice. The Main Input is analyzed all
the same.

## A painting

`drawingcanvas` is the one source whose picture is made by a hand on the node, and the one whose
picture the project keeps: silvia forgot a painting on a reload, and here it is saved
([decisions.md](decisions.md#a-painting-is-saved-with-the-project)).

**In memory it is the node's own value**, `Value::Painting`: RGBA8, rows top first, behind an
`Arc`. The tick publishes that very frame as the node's `output` texture — nothing is copied,
and a tick that changed nothing publishes the same `Arc` and uploads nothing. A canvas nobody
has painted on publishes a blank of its background at the size Canvas Size names, and a painting
of another size is stretched to it, once, when the menu moves.

**On disk it is a PNG in the project's `assets/`**, beside the media a node was handed:

```text
friday/
  workspaces/
    tunnel.ssw         …"painting": { "Painting": { "file": "assets/painting-3f2a09d1c47be8c9.png" } }…
  assets/
    gumbasia.webm
    painting-3f2a09d1c47be8c9.png
```

The name is the picture's content — sixteen hex digits of an FNV-1a over its size and its bytes
— so a file is never written over: a stroke makes a new name, and a picture saved twice unchanged
is one file. The PNG is `video/png.rs`'s, GStreamer's `pngenc` and `pngdec`, and it carries the
alpha an eraser leaves and the color under it to the byte.

**The save writes it first.** `Project::save` writes every painting not already on disk into
`assets/` — beside itself, synced, renamed into place — before any workspace file, so the
manifest's rename commits a save whose pictures are already there, and a save cut off anywhere
opens as the last one whole. Once it has committed, it deletes the painting files the save
before it named and this one does not: the one thing under `assets/` a save deletes, because it
wrote them and the pixels are in memory — unless a node took one up as a file of its own, which
`project::asset_users` counts. Opening reads each one back into its node; one whose file is gone
opens blank with a warning and keeps its name.

**The autosave is the same save into `.autosave/`**, so an unsaved painting is
`.autosave/assets/painting-<print>.png`, read back when the autosave is recovered and written
into the project's own `assets/` by the next Save. An **export** writes the paintings into the
`assets/` beside the file, and an **import** reads them from there into the nodes, for the next
save to write into this project. The asset cards list a painting file like any picture, used by
the node that painted it.

## Frames without a copy

A decoder's frame is already in GPU memory. With bytes delivery the pipeline pulls it down,
converts it on the CPU, the sink copies it, and the synth thread uploads it: one download,
one conversion, one memcpy and one upload per frame, the last on the thread that must not
stall.

With DMA-BUF delivery `vapostproc` converts to RGBA on the video engine and exports the
result as a descriptor naming that memory. The sink publishes the descriptor with the
decoder's buffer held behind it; the renderer imports it on Vulkan as the source's texture,
through wgpu-hal, with a `dup` of the descriptor's fd; the shader samples the decoder's memory.
Nothing is copied, and the synth thread's cost per new frame is one import. `Player::open` asks for this where the machine
can export and import, and falls back to bytes where it cannot — NVIDIA's decoders export
through CUDA, not DMA-BUF — and says which in the overlay.

Two things make it work. The sink has to advertise `VideoMeta` in the allocation query,
because the stride and offset travel there and `vapostproc` refuses DMA-BUF caps to a sink
that has not; `advertise_video_meta` answers on appsink's behalf. And the export format is
read from `vapostproc`'s own pad template, because the modifier is the GPU's tiling and
asking for a linear layout would make the video engine untile every frame.

**A frame is handed on once the GPU has written it** (`platform::linux::video::written`).
`vapostproc` gives a buffer to the sink with its writes still queued, and Vulkan does not wait for
another API's: on a Radeon one frame in five came unwritten, and some were drawn with the picture the
buffer held before, in films too. The kernel keeps those writes' fences on the DMA-BUF, so a `poll` of
the descriptor waits for them, for about a millisecond, on the thread that reads the pipeline and
never on the synth's. A screen cast's buffers are waited for the same way.

The descriptor is valid only while the decoder's buffer lives. The renderer holds the frame
its texture imported, and a frame it replaced until no viewer still holds a picture naming it
and the submission after that has finished — see [rendering.md](rendering.md#dma-buf-import). With a tick or
less on the GPU that is one or two buffers of a decoder pool of four; with the GPU further
behind the pool can run dry, and then the decoder waits for a buffer rather than writing into
one a draw is still reading. The renderer sees an opaque
keep-alive, never a GStreamer type.

**A screen cast is the compositor's own buffer.** The compositor already has the screen in
GPU memory, so there is nothing to convert and no `vapostproc`: `Camera::open` sets the
appsink's caps to `memory:DMABuf` in the RGB formats and tilings this machine's renderer
imports, then the bytes a camera takes, and `pipewiresrc` offers the compositor both. Which it
shares is the compositor's choice, and one that shares only memory is taken in memory with
nothing to retry. The list is asked of Vulkan on the renderer's device
(`render::dmabuf::importable_here`, through `platform::video::dmabuf_caps`): `XR24`,
`AR24`, `XB24` and `AB24`, each in the modifiers Vulkan reports as one plane and would import
for exactly the image the import makes. A compressed tiling carries a second plane the import
does not pass, so it is never offered. Before the synth has made its renderer there is no
device to ask, and nothing is offered but bytes. `XR24` and `XB24` carry a padding byte where
alpha would be, so their frames go through the renderer's conversion pass, which writes alpha
one. `AR24` and `AB24` carry a premultiplied alpha, as every Wayland buffer does by the
protocol, and are sampled as they lie; the bytes a cast falls back to are the same.

**The compositor has few buffers, and drops the frames it has none for.** KWin gives a cast two
to four, and `pipewiresrc` settles for the fewest unless told, which was two: a screen moving at
60 frames a second came through at about 14. So `screen::Stream::head` asks for at least four,
the most that KWin gives, and a compositor that has more gives more. An `XR24` or `XB24` frame
goes back as soon as the conversion pass has drawn it, rather than when the next one replaces it.
A 30 fps recording of that screen then has nearly every frame new with four buffers, and every
one with sixteen.

**Either way it can fail, it falls back to bytes.** Negotiation can find nothing — a
compositor that shares memory only in a format outside the list — and the pipeline errors
before its first frame. Or it can agree on a format the import then refuses — a compositor drawing on
another GPU hands over memory this one cannot sample — and the renderer raises a flag the
frame carries (`DmaBuf::refused`). On either, the camera's next `latest` stops the pipeline
and opens the same source again on the bytes chain, `videoconvert` and all, keeping its last
frame up until the first of those arrives.

Cameras stay on bytes: a USB webcam's frames arrive in system memory whatever is asked. An
MJPEG one decoded by `vajpegdec` could stay on the GPU through `vapostproc`, but deciding
between that and a raw camera's bytes needs the decoder's output caps before the chain after
it is built; its planes are downloaded instead, which is one copy and no conversion.

**On a Mac a clip's frame is VideoToolbox's own `IOSurface`.** `vtdec_hw`'s plain output is
its `CVPixelBuffer`, NV12 on a two-plane `IOSurface`, and the bytes chain's `videoconvert`
passes it through untouched, so `platform::video::dmabuf_chain` is that chain and there is no
second one to fall back to. What `Player` asks for is only which frame a sample becomes:
`clip::frame_from` consults `platform::video::dmabuf_frame` for a `DmaBuf` delivery alone,
and on a Mac that finds the pixel buffer behind the sample through applemedia's
`GstCoreVideoMeta` and answers `Pixels::IoSurface`: the surface, beside the same buffer mapped
as bytes, which costs about a microsecond a frame. A bytes delivery keeps its frames mapped,
which a reader of pixels relies on. The meta's struct is not installed with GStreamer, so it
is mirrored, and read only after the meta is found by its API's name, its registered size
matches the mirror's and the pointer is a `CVPixelBuffer` by its CoreFoundation type; a buffer
that fails any of them, or a software decoder's with no meta at all, goes as bytes. The
renderer samples the planes where they lie, as [rendering.md](rendering.md#dma-buf-import)
says, and goes back to the bytes for a surface it cannot import. **The frame keeps its name**:
a decoded frame is named by the stamp on the compressed buffer it came from, which rides on
the sample whichever way the frame goes, so zero copy changes nothing about which frame is
shown. `Player::open` asks for it once the renderer's device can import one.

**On Windows a clip's frame is a Direct3D 12 texture.** The zero-copy chain is `videoconvert
! d3d12upload` into caps in `memory:D3D12Memory`: a Direct3D 12 decoder, which GStreamer ranks
above every other on Windows 10 and later, hands out its own textures, which both pass through
untouched, and any other decoder's frames are converted on the CPU and uploaded. The pipeline is
handed the renderer's adapter as a `GstContext` (`platform::video::dmabuf_context`), so its
Direct3D 12 elements make their textures there, and the decoders made for that adapter are
ranked above the others, for a machine with two GPUs. `platform::video::dmabuf_frame` answers
`Pixels::D3d12`: each texture of the sample's memory, its array slice and the fence its writes
are signalled on, with the buffer held behind them. On Windows GStreamer's device is the
renderer's own, since Direct3D 12 hands a process one device per adapter, and the renderer's
queue waits on the fence; where it is another, as vkd3d's is under Wine, a texture crosses as an
NT handle, its writes waited for on GStreamer's streaming thread, and a texture that cannot be
shared — vkd3d shares none — is mapped as its bytes, which GStreamer copies down, so the clip
plays either way. NV12 is one texture of two planes where the device holds NV12 and a texture per
plane where it does not, which the renderer takes alike
([rendering.md](rendering.md#dma-buf-import)). A screen on Windows delivers bytes.

**A screen on a Mac is its `IOSurface` too**, one BGR plane, which ScreenCaptureKit's own
pixel buffer carries, so the capture publishes `Pixels::IoSurface` from its sample queue with
no pipeline to choose a delivery. Its fourth byte is padding, so the renderer draws the one
imported plane through the conversion pass rather than sampling it as it lies, and a surface
that does not import uploads the bytes locked beside it.

### What a timeline's rows are drawn from

`app/timeline/shelf.rs` keeps it, for the files on timelines whose tabs are open, the one in front
first. Nothing of it is read on the frame.

**A strip is one image of small pictures along a file** (`video/strip.rs`), 64 pixels tall, 17 to a
line for a 16:9 clip and never over 2048 pixels a side. There is one for every second, up to 300,
and past that they are spread along the file: two hours is a picture every 24 seconds. One shorter
than 48 seconds has 48, or all of its own frames where those are fewer, since its clip is looked at
closely. A still has one and a GIF eight. It is made out of the converted copy where there is one, by
going to each moment, since every frame there is a keyframe; out of the file itself, as for one that
can be seen through, it is played through and what falls between is dropped. The decoder is held to
two threads. A frame that cannot be read off the GPU is passed over for the next one.

**A wave is how loud a file is, a hundred times a second** (`audio/loudness.rs`): the lowest and the
highest sample of each stretch, out of the soundtrack the player reads, a byte each. Two hours is
1.4 MB, and drawing all of it across a screen is under a millisecond.

Both are made by one worker each, a file at a time, and not while something renders. They are in
`cache/` under the file's own key, so another name keeps them and removing the file removes them.
Of a one-minute 1080p clip the strip takes 1.6 seconds from the file and 0.4 from its copy, and is
655 KB; the wave takes one, of which decoding the sound is 0.1.

**What a file is waiting for is looked at once a second**, on a thread: whether it is there, and
whether its converted copy is. How far a conversion is comes from whoever started it
(`clip::progress_of`), a Video node or the timeline. The rows start none.

### Shots

`video/shots.rs` finds the cuts in a file that was edited before, for *Find* and *Shots* in
[a clip's menu](ui.md#event-rows), by a worker of its own. What it finds is in `cache/` as
`<key>.shots`: the video's rate and the first frame of each shot. It is counted in the video's own
frames, so it is good for any clip of the file at any speed.

Every frame is decoded, out of the converted copy where there is one, into a gray picture 90 pixels
tall (`video/gray.rs`), and held against the one before it (`video/apart.rs`). What moved as a whole
and how much brighter it all got are taken out first, and what is left is how far apart the two are.
A step is a cut where three things are so:

- **It is far**, and farther than the two steps on either side of it.
- **It stands out**: it is 1.8 times what is usual within 0.4 seconds of it. In a fast pan every step
  is as far as the next.
- **It stays**: nothing in the 0.2 seconds after it is like anything in the 0.2 before. After a flash
  the picture comes back.

So a dissolve and a fade are no cut, though one of a few frames may be taken for one. A shot is 0.2
seconds at least. Two shots of the same thing in the same framing are one, and so are two plain
pictures as bright as each other in different colors. Lights that go on at once may be taken for a
cut. Holding a picture against another is about 0.15 ms, so nearly all of the time is decoding.

### Pauses

`audio/pauses.rs` finds where somebody who talks is quiet, for *Find* and *Pauses* in [a clip's menu](ui.md#event-rows).
What is quiet is judged by the part of the recording that is asked about, by the room between its words
and by how loud its voice is, so a noisy room is as good as a silent one and nobody sets a level. A pause is
half a second at least, a knock in one is no word, and it begins 0.15 s after a word, which dies away, and ends
0.1 s before the next.

### Media on its way onto a timeline

`app/timeline/arrivals.rs` holds what is coming until it is in the project and its shape is known,
and then puts it down with `timeline::edit::placing`: **one step for everything let go of
together**, and what it made is selected. So the first video on an empty timeline gives it its frame
and its rate from what the file is and never from a guess. A video with no picture in it is put down
as the sound it has, and a file that cannot be read is not, and says why. While a clip, an end or a
number is held everything waits until it is let go of, since a drag is worked out from the timeline it
began on. Where a project is replaced meanwhile, nothing is put down.

A file dropped from outside goes where the rows say it was let go, and one dropped anywhere else on
the tab goes to the playhead or after the clips there, as one [added from
Media](ui.md#the-main-input-panel) does. One carried over the rows from Media is put down by them, and
comes here only where it has not been measured yet. A folder, and a file no row holds, is refused
and what was dropped with it goes on.

## The file button

An [`Asset` option](nodes.md#option-kinds) holds a path rather than a choice, and the canvas
draws it as [a button rather than a select](ui.md#options-and-the-file-button). Clicking it opens a picker of the media
this project already holds — filtered to what the option accepts, so a `video` node offers
clips and not the workspace file beside them — with `Import a file…` under it for a file
dialog. A file can also be dropped on the window, and **the file decides which node it
makes**: a picture — a png, a jpg, a jpeg, a webp, or a GIF, still or animated — makes an
`imagegif`, a 3D model — an stl or an obj — makes a `turntable`, or a `model` on a solids
workspace ([nodes.md](nodes.md#models)), a sound makes a [`tape`](sound.md#the-tape), unless it is let go of over a
[`drumsampler`](sound.md#the-drum-sampler), whose pads take it, and
everything else makes a `video`. The drop asks the Image/GIF node's own list,
and a `video` node's holds no picture, since the transcode has no clip to make of one; a video
node handed a picture anyway, from an older project, says so on its picture band and names the
node that shows it. Unless it is a `.ssw`, which is a workspace and is
[imported](architecture.md#export-and-import) instead.

**Every way in copies the file into the project.** The dialog's answer and the drop each call
`Project::import_asset`, and what lands in the option is the reference it returns —
`assets/gumbasia.webm` — not the path the file came from. A file already in this project's
`assets/` is not copied again. **A file of 16 MB or more is copied on a thread**, one at a time,
with *importing clip.mov…* on the status line: the node is there meanwhile with no file, and the
reference is set when the copy is whole. A copy is written as `.<name>.part` and renamed, so one
cut short is never listed as an asset. Where another project is opened first, the import is
dropped and says so. A workspace whose media is as much, or a paste
from another project, is [there before its media](architecture.md#export-and-import). Picking one out of the picker copies nothing at all: it is
already a reference, and choosing it is one `SetOption`. A copy that fails says so on the status line and leaves the
option unset, because a node playing nothing is visible and a reference to a file the project
does not hold would not be. What that buys is in
[architecture.md](architecture.md#the-project): the folder is the whole show, and it plays
after it is moved.

A node never sees any of this. `ctx.option` hands it the reference and `ctx.path` resolves
it, so a path outside `assets/` — one somebody typed by hand — still means itself. See
[cpu.md](cpu.md#the-tick).

## Posters

Every file in `assets/` gets one, and every one the project has made: **a small picture made out of
the file itself, written into `cache/` as a PNG at most `POSTER_WIDTH` across** (`video/look.rs`). A
clip's is a single frame, a picture's is itself made small, and a sound's is the shape of its
loudness, white on nothing so the page tints it. The file picker on a node draws it and so do the
tiles on the project tab and in the Main Input panel, which is what makes them the same object
wherever it is seen.

**A file's shape is found beside it, on a worker of its own** (`look::shape`): how long it plays,
how large and how fast it is, and whether it has sound, from opening it and no more. It is what a
tile says its length from and what [a timeline](#what-a-timelines-rows-are-drawn-from) places a
clip by, so the files a timeline waits for are first. It is not kept: a project's files are
measured again when it is opened, one at a time.

**Out of the source, not out of the transcode.** A poster is wanted for every file in the
folder including the ones no node has played yet, and those have no cache entry — waiting for
one would mean the picture arriving only after somebody had already found the clip by hand.
`clip::Player` is a `filesrc ! decodebin`, so it opens whatever the machine can decode, and it is
turned upright and made BT.709 as the transcode is.

A second in, not frame zero: a cut usually opens on black, and a black card says nothing about
which clip it is. Box-filtered rather than sampled, because a poster is a whole frame shrunk by
a factor of six and nearest-neighbor at that ratio turns a face into noise.

`App` runs **one at a time, on a worker**, and remembers the files no poster could be made
from so it is not attempted again every frame — a font, a text file, a codec this machine
cannot decode. Those keep the icon their extension gives them. The poster is keyed on the
source alone, like the soundtrack, so it lands in `cache/` under the same prefix everything
derived from that file does — which is what makes removing an asset remove its poster with it,
without `remove_asset` knowing posters exist.

## The preview

`video/preview.rs` plays the file chosen on [the project tab](ui.md#the-project-tab), picture and
sound, out of the original rather than a transcode, since nothing has to loop it or read it
backwards. It is a pipeline of its own on a thread of its own: opening, seeking and closing one
can each block, and the frame thread only sends it a word and reads the last picture. Its sound
goes out of the monitor, as every node's does, at four fifths of full, and into no analyzer and no
recording. HDR is made BT.709 as in the transcode. It opens paused on its first picture. One that cannot be opened says why in the scrubber's place.

## What the tests can and cannot do

Nothing in `cargo test` opens a camera or a microphone: the camera tests run GStreamer's
`videotestsrc` through the real `appsink`, so the pipeline, the caps negotiation and the
handoff are all exercised and only the source is synthetic. `Source::Described` is how a test
picks the format: the pattern in I420 at a width whose rows pad, or encoded to MJPEG the way a
webcam sends it, which is how the `vajpegdec` preference is tested. `tests/gpu_upload.rs`
feeds one source the pattern in every layout in turn and reads back the same bars the pattern
paints in RGBA, and `tests/gpu_dmabuf.rs` imports real frames from `videotestsrc` through
`vapostproc`. Nothing tests a screen cast end to end, because that asks the portal; the
formats it would offer are asked of Vulkan by a test of their own. On a Mac nothing calls the
picker either: a test makes its own `CVPixelBuffer`, backed by an `IOSurface` as
ScreenCaptureKit's are, and reads it back as a frame at its own stride, and another writes a
`Camera`'s slots by hand where the stream's output would. `tests/gpu_iosurface.rs` encodes
the pattern through the H.264 row, decodes it into VideoToolbox's own surfaces, and imports
them. On Windows `tests/gpu_d3d12.rs` writes textures on the renderer's own device and imports
them, and runs the pattern through `d3d12upload` into GStreamer's, since a test machine — Wine
among them — may have no Direct3D 12 video decode.

The clip tests are the exception to "layer 1 is sub-second". They drive the real hardware
encoder, because the thing worth testing is that this machine's codec actually produces a
seekable all-intra file. That is why `doctor.sh` checks for a codec pair before `check.sh`
runs `cargo test` at all.

Nothing opens a controller either: `gamepad::bench` installs a pad that `Pad::open` takes in
place of a device, so `tests/actions.rs` drives a button down and up with nothing plugged
into the machine and `doctor.sh` never asks whether a controller is present. The same is
true of the pointer: `App::set_pointer` is the seam a picture window, the preview, the canvas
and a test all write through, so `tests/uniform.rs` feeds a synthetic one through the
context.

## The pointer

`pointer.rs`, and one slot. The pointer is a device like the others — what sees it writes a
reading, and the tick reads the newest and never waits — but it is the one with **two**
sources, because the surfaces a hand can be over are not all egui's.

A picture in a window of its own is a Wayland surface on the pictures thread, so its pointer
arrives through that thread's own `wl_pointer`; the mixer's preview and the canvas are
ordinary egui regions, so theirs arrives through egui, in the frame, and is read by the next
tick the way a press on a button is. Both write into one `pointer::Feed`, and `Synth::tick`
takes a copy of it before the walk, so every node reading the pointer that frame reads the
same hand.

**A position is in the picture's own world units.** The reading is placed against the
*picture*, not against the rect it is drawn in: a blit letterboxes, so a picture whose shape
is not its window's has bars down two sides, and a hand on a bar is off the picture and reads
nothing. What comes out is worldspace — height 2, width 2·aspect, up positive — which is what
a shape's center and a `sample`'s point are in, so `x` and `y` land where the hand is.

`mouseinput` is the node that reads it, and its **Measure against** option names the surface:
*Picture* — a popped-out one, else the mixer's preview — *Preview*, or *Canvas*, with
*Picture* the default. *Options for the position framing* is read as the surface the
position is framed in: a patch that wants the hand measured
against the canvas says so, and a patch that says nothing gets the one a performer means.
**Off the framed surface it publishes nothing**, so the rows go blank rather than freezing on
the last place the hand was, and a button held when the pointer leaves comes up — an envelope
it opened has to close. Each button is both a level and a gate.

## Game controllers

`gamepad/`, over `gilrs`, which on Linux is evdev with its own hotplug watch. The shape is
the camera's: a thread of its own polls the device and writes into one slot, and `tick` reads
the newest. What is different is that a controller has **edges** as well as levels, so the
slot carries a short queue of them beside the axes, each stamped with the instant the thread
read it — and the tick turns that age into a moment inside its own frame, exactly as
`audioin` turns a sample count into one. A press between two frames is therefore not
quantized to the frame that noticed it, which is what silvia's animation-frame poll could
only do.

`gamepad` publishes silvia's mapping unchanged: both sticks and both triggers as uniform
numbers in `[-1, 1]`, with silvia's tenth of a dead zone on the sticks and up positive on
both, and the four face buttons and the four on the d-pad as actions. They are **gates**, so
a held button opens an envelope directly rather than needing a press and a release wired
separately, and a controller unplugging releases whatever it was holding.

The controller's own name, or the reason there is none, is on the node's status line. The
device option names which pad — the first connected, or one of four — and *Rescan* is an
action input with a button on its row, so the thing silvia had a button for is a port a
sequencer can reach too.

## OSC

`osc/`: one thread, one UDP socket, shared by every OSC In node in the project, since a port has
one listener. Each node has an `osc::Ear`, which keeps the messages at its own address until the
next tick takes them, at most 256, each stamped with when it arrived so its event lands inside
the frame as a controller's press does.

**The port is open only while a node hears it**, and closed when the last one goes; an
[installation with remote control on](ui.md#remote-control) holds it open too. It is 9000
and takes messages from this computer alone; both are [preferences](ui.md#preferences), and why
they are not the project's is in
[decisions.md](decisions.md#osc-opens-a-port-only-while-a-node-hears-it-and-only-to-this-computer).
A port another program has says so on the node and is tried again every second.

**What is read** is OSC 1.0 with the common additions: `i`, `h`, `f`, `d`, `T` and `F` are
numbers, `s`, `S` and `c` are words, and a time, a blob, a color and a MIDI message are stepped
over. A bundle is the messages in it, said as they arrive whatever time it carries. An address is
matched whole: a pattern sent to several is not read. A broken packet says nothing. A message's
words are kept to 4,096 bytes.

**Learn passes over a program that repeats itself.** An address moves when it says something
other than it last said, or speaks after six tenths of a second of quiet.

## MIDI

`midi/`, and the same rule every other device keeps: **nothing waits on it from the frame
thread**. A reader thread posts each message into a queue — on Linux one of this app's,
blocked on the ALSA sequencer, and on macOS and Windows CoreMIDI's or WinMM's own, calling
back into `midir` — and
the synth empties that queue at the top of every tick, before anything reads the graph.

**Every message says which device sent it, and the queue says when a device goes.** What
crosses is a `midi::Wire`: a message with its `Device`, or `Gone(device)`. On Linux the
reader's port is subscribed to the sequencer's own announcements, and a device's port
exiting, its client exiting or its wire into ours being cut is that device gone; on macOS the
pass that drops a source no longer offered says so as it drops it. A note held on a device
that goes away is let go, since the note-off it owes will never arrive — see [the
map](#the-map).

**A queue, not a triple buffer — the one place this file's common shape does not apply.** The
audio analysis hands over its newest reading and drops the rest, because a reading one frame
stale is still a reading. A MIDI message is an *event*: a note-off dropped is a gate that
never closes. So every message is kept, in order.

**Two sequencer clients, on Linux.** `alsa::Seq` is `Send` and not `Sync`, so the reader thread owns the
handle it blocks on and the frame thread keeps a second for the two things it asks — what
ports exist, and wire that one to ours. Subscribing one client's port to another's is an
ordinary sequencer operation, so a device is connected without the reader waking to do it.

**One connection per source, on macOS.** CoreMIDI has no subscription for a second client to
make, and `midir`'s `connect` consumes the client it is called on, so each source gets a
client and an input port of its own, and one more client, never connected, lists what is
there. A source is known by its CoreMIDI unique ID, which a device keeps across being
unplugged: one pass closes the connection of every source no longer offered and connects every
one offered and not held, so a device that went away is dropped and one that came back is
wired in again.

**A watcher thread runs that pass every second on macOS, so a device plugged in after launch
is heard with no Rescan.** macOS holds a USB accessory back until it is allowed, the first time
it is plugged in, so a controller can arrive after launch. The window lists sources live, so
without the watcher a device plugged in late would be listed, with a hollow mark, and deliver
nothing. The watcher sleeps on a client of its own, holds the
connections' lock only for the pass, and ends when the handle is dropped; Rescan runs the same
pass at once. Linux wires in at open and on Rescan.

**Windows is macOS's shape over WinMM**: a connection and a client per source, known by its
device interface path, and the same watcher. A WinMM input is one application's at a time, so
a source another program holds is refused on every pass until it is let go, and the refusal is
logged once rather than once a second.

**Every source at once, and no device to choose.** Which box is on the table is the rig, and
[the rig is written nowhere](architecture.md#three-tiers-of-saved-state). A binding names a
channel and a number rather than a device, so a patch opens the same whichever controller is
plugged in. The cost is that two controllers sending the same channel and CC drive the same
control, which is what the channel is there to avoid.

**`midir` on macOS and Windows, the sequencer directly on Linux.** `midir` is the portable wrapper and the
obvious choice. Through 0.10 it pins `alsa` 0.9 while cpal 0.18 needs 0.11 — and `alsa-sys`
carries `links = "alsa"`, so only one of them may exist in a binary. 0.11 accepts `alsa` 0.11,
and on Linux `midir` is a thin shell over `alsa::seq` anyway, which is what
`platform/linux/midi.rs` uses directly. On macOS it is CoreMIDI and on Windows WinMM, declared
for those two alone ([proposals/platform.md](../proposals/platform.md)).

### What is read, and what is not

| on the wire | here |
| --- | --- |
| Control Change | `Kind::Control { cc, value }`, 0–127 |
| Note On, Note Off | `Kind::Note { note, on }` — a note-on at velocity zero arrives already turned into a note-off, which is what half the hardware in the world sends |
| pitch bend | `Wire::Bend`, −8192 to 8191, for the notes alone: no control can be bound to one, and it is never in the monitor |
| aftertouch, clock, sysex | dropped at the reader |
| a device leaving | `Wire::Gone`, never in the monitor |

Each of the dropped ones is a real thing a controller sends and none of them has an address
in this editor yet. A message with nowhere to go is noise in a monitor, so it is not carried.

### The map

`midi/bind.rs`. Keyed by the **trigger** — the channel and the number — because that is the
direction a message travels: one arrives, and the map is asked what it drives.

**Channel is part of the address**, which is where silvia is loose: it keys its own map by
the CC number alone, which is sixteen times fewer addresses and two controllers colliding the
moment both send CC 7.

**The target is a `Target`: a `PortRef`, or one of the Main Mixer's four show controls.**
A number control is keyed by its node and key — a port's, or [a hidden one](nodes.md) a
region draws, which has the same address and no port — and an action input *is* a port, so
one address covers all of those. What may be bound is `NodeDef::bindable`: every control a
node has but the ones it lists as `unbindable`, which are an Output's render numbers. What is
bound and not on a node is the rig's — the fade, `Target::Balance`, the Master,
`Target::Master`, and the two presses under them, `Target::Blackout` and `Target::Freeze`, the
controls a VJ most wants under a hand — each an arm of the enum rather than a second map kept in step with the first. In the
file a port row is `{node, key}` and a mixer control is `{"mixer": "balance"}`, `"master"`,
`"blackout"` or `"freeze"`, a name rather than an id since the graph holds nothing for it; a
mixer row naming a control this build has no name for is dropped on load exactly as a row
naming a control a node no longer has, or one it does not let MIDI bind.

**One trigger drives one control, both ways.** Learning a control that is already bound moves
its binding rather than doubling it, and a trigger that drove something else stops driving it.
A hand that learns the same control twice meant the second one.

**A note's press is held apart from the pointer's.** The canvas replaces its own half of the
held set every frame, from the buttons a finger is on. A note lives in the other half, until
it is let go — `App::press` writes that one and `tick` reads the union. One set for both meant
whichever wrote last won, and the canvas writes last every frame: a note arrived mid-frame,
after the `tick` that would have read it, and was swept up before the next one. Hiding the
editor with `H` clears the pointer's half alone, for the same reason — that is exactly when
somebody is performing.

**A held note is keyed by its device and its trigger**, so two notes on one action input are
two hands on it and the button comes up when the last of them does. **A device that goes away
lets go of its own notes** and of nothing else: a key held on a second controller still
holds. **Release all**, in [the MIDI window](ui.md#the-midi-window), lets go of every note at
once, for the note-off lost from a device that is still there. Neither is quieted by
learning or by a render, for the reason a note-off is not: letting go is never what those
rules guard.

**A binding outlives its node.** Deleting a node takes its controls out of the graph but
leaves their bindings in the map, so undoing the delete brings the knob back with the node.
What reads the map reads only its live half, `Bindings::live` — the bindings whose control
the graph has: the synth is handed only those, the window lists only those, and a save
writes only those. A node id is never handed out twice, so a binding left behind can never
come to drive another node.

A CC lands across the control's own range through `nodes::control_range` — the instance's
where it has one, the definition's otherwise — so a knob narrowed to 0.9–1.1 gets the whole
fader across that. Scaling is linear; a `Binding` holds its target and nothing else, so
there is no curve to set. A note reaches an action input through `App::press`, the same call
a button on the node makes, so a hand and a controller are one source to the node underneath.

**A CC on the fade is −1 at 0 and +1 at 127**, written onto the fade the synth renders with
on the tick it arrived, so the mix moves with the fader whether or not the editor is
painting. It rides back on the snapshot as `midi_balance` and the editor writes it into the
mixer directly — not through the bus, because [moving the fade is playing, not
editing](decisions.md#the-mixer-is-a-render-target-with-two-decks-not-a-node) and the undo
history never sees it. The same two rules a control write keeps hold for it: the synth keeps
the fader's value across a `Msg::Fade` sent before the editor saw the write, measured against
what the last one said; and a hand on the fade is later and wins, barred until the snapshot's
`fade_seq` reaches the fade the hand's move went out on. A note bound to the fade does nothing, with its row still in
the window, as a CC bound to a button does. **A CC on the Master is 0 at 0 and 1 at 127**, by the
same rules, as `midi_master`.

**A note on Blackout or Freeze flips it, and its note-off does nothing**, since each is a
press that holds until pressed again. **A CC holds it on at 64 and above**, which reads a
toggling button's 127 and 0 as on and off and a momentary one's as held while the finger is
down. Both are written on the mix the synth draws on the tick they arrive and ride back as
`midi_blackout` and `midi_freeze`, by the fade's two rules. `Msg::Fade` carries which of the
four a hand moved since the last one, `mixer::Hands`, and a hand's value is taken over a
write the editor had not seen even where it puts the control back where the write found it —
which, for a press, a hand pressing it back always does.

**Soft takeover, a preference off by default.** On, a CC whose value disagrees with its
control's moves nothing until the fader passes the control's value, then drives it from
there (`synth::picks_up`). It takes over when the control is within one code of the fader, or
still within one code of where the fader last was — it is following — or when the move from
the last code to this one crossed it; a first message with no last code takes over only
near. Meanwhile the synth publishes where the fader is, in the control's own units, as
`midi_ghosts`, and the control wears [a ghost mark](ui.md#the-midi-window) there. A control
moved by a hand, an undo or a project opened leaves its fader behind again, by the same test:
the control is no longer where the fader last was. The synth keeps every fader's last code
whatever the preference, so turning it on knows where each one stands. The fade and the Master keep it too;
Blackout and Freeze are presses, and take a message as it comes.

Where a knob lands in the undo history is
[architecture.md](architecture.md#a-gesture-ends-on-a-release-or-on-silence); the window and
the `Alt`-click that binds are [ui.md](ui.md#the-midi-window).

**What the map cannot address.** A target is a `PortRef` or one of the mixer's four, so it
reaches a node's controls and its action inputs and, of the **rig's** controls, the fade, the
Master, Blackout and Freeze alone. The Main Input's gain and thresholds, the crossfade method, the
mix's resolution and the deck claims have no address: which deck is on air is already a note
on an Output's `Show on A` or `Show on B`, the method and the resolution are pickers nobody
turns mid-set, and the Main Input is tuned once for the room. The fade and the Master are the ones
a hand rides during a set and Blackout and Freeze are the ones it reaches for when the set goes
wrong, and the enum grows an arm the day another proves it. A binding to any of them is
project data and saved; where the fade and the Master stand and whether a press holds are written
to no file. See
[decisions.md](decisions.md#the-fade-the-master-blackout-and-freeze-are-the-rig-controls-the-midi-map-can-address).
