# Proposal: timelines

**Status: a timeline cuts a film, puts patches in it and exports it.** How is in
[docs/ui.md](../docs/ui.md#a-timelines-picture-and-its-panel) and
[docs/media.md](../docs/media.md#how-a-timeline-plays), and why it is as it is in
[docs/decisions.md](../docs/decisions.md#a-timeline-and-a-viewport-over-one-parameter-address-space).
What follows is not built.

## Playing one live

A timeline is an output, so a finished piece is shown on A or B beside patches. A set is the same
object, automated and jumped through live, and two things are missing for it:

- **Jumps.** The playhead sent to a mark while it plays. A jump leaves trails and slews as they are,
  and an export still starts from nothing.
- **Cues.** A mark that does something when the playhead comes to it: jumps, stops, or fires an
  action in a patch.

## A curve that closes

A **cycle** beside a curve of keys, for an automation row and for a clip's own numbers: where it
rests, its peak, when it turns, how many times it goes round and where it starts. It ends where it
began and goes round a whole number of times, so a timeline that loops and moves only by cycles has
no seam. A curve of keys closes only where a hand makes its ends meet.

## A Master Gear as long as the timeline

A Master Gear that takes its length from the timeline its patch is on, so a patch built on one closes
where the timeline does. As it is, both lengths are set by hand.

## Smaller copies for many videos at once

Decoders are the limit and not layers. Where many videos are on screen together and a machine falls
behind, those past the third could play from a smaller copy while live. An export never would.

## Left out

Each can come without changing what is there, and none is planned:

- a timeline on a timeline, and several cameras cut by their sound;
- tracking, and keying beyond what the nodes do;
- anything that needs an account or a download: captions written down by speech recognition, stock
  music, stock effects.
