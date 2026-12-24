// SPDX-License-Identifier: AGPL-3.0-or-later

//! What one clip looks and sounds like, given to others.

use super::{Change, Lifted, motion};
use crate::timeline::{Clip, ClipId, End, Knob, RowKind, Source, Timeline};
use std::collections::BTreeSet;

/// `ids` and what is linked to them set as what was lifted is, each as the first of its own sort:
/// a picture's place, crop, look, ways and patch, a sound's volume and tape, the fades of either
/// and every key. What each plays, where it is, how long and how fast stay its own, and a motion is
/// over the whole of each.
///
/// Words are set in the style of words. Those of a row of captions keep that row's.
pub fn dressing(timeline: &Timeline, ids: &BTreeSet<ClipId>, as_: &Lifted) -> Vec<Change> {
    let from = as_.at_rate(timeline.fps);
    let first = |kind| {
        from.iter()
            .find(|(is, _, _)| *is == kind)
            .map(|(_, _, c)| c)
    };
    let (picture, sound) = (first(RowKind::Picture), first(RowKind::Sound));
    let ids = timeline.with_links(ids);
    super::setting(timeline, &ids, |clip| {
        let of = match clip.source.kind() {
            RowKind::Picture => picture,
            RowKind::Sound => sound,
        };
        if let Some(of) = of {
            dress(clip, of);
            if motion::moves(of, timeline.frame) {
                motion::spread(clip);
            }
        }
    })
}

fn dress(clip: &mut Clip, of: &Clip) {
    clip.knobs.clone_from(&of.knobs);
    let own = clip.curves.remove_entry(&Knob::Speed);
    clip.curves.clone_from(&of.curves);
    clip.curves.remove(&Knob::Speed);
    clip.curves.extend(own);
    (clip.fade, clip.tape) = (of.fade, of.tape);
    clip.fit_fades(End::Start);
    (clip.comes, clip.goes) = (of.comes, of.goes);
    (clip.fit, clip.blend, clip.mirror) = (of.fit, of.blend, of.mirror);
    // A patch is of a picture that is not one already.
    if clip.source.is_patchable() && of.source.is_patchable() {
        clip.through = of.through;
    }
    if let (Source::Text(words), Source::Text(like)) = (&mut clip.source, &of.source) {
        words.style.clone_from(&like.style);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{set, with};
    use super::*;
    use crate::graph::NodeId;
    use crate::timeline::words::Words;
    use crate::timeline::{Blend, Fit};

    #[test]
    fn a_clip_is_set_as_another_is_and_stays_what_it_was() {
        let (mut timeline, ids) = with(&[(0, 50), (60, 20), (90, 40)]);
        let from = timeline.rows[0].clips.iter_mut().find(|c| c.id == ids[0]);
        let from = from.unwrap();
        from.set(Knob::Scale, 0.5);
        from.key(Knob::X, 10);
        from.set(Knob::Round, 1.0);
        from.key(Knob::Soft, 10);
        from.fade = (15, 15);
        (from.fit, from.blend, from.through) = (Fit::Fill, Blend::Screen, Some(NodeId(7)));
        let like = Lifted::of(&timeline, &set(&[ids[0].0]));
        let changes = dressing(&timeline, &set(&[ids[1].0, ids[2].0]), &like);
        let then = timeline.apply(&changes).unwrap();
        for id in &ids[1..] {
            let (was, now) = (timeline.clip(*id).unwrap(), then.clip(*id).unwrap());
            let mut like = then.clip(ids[0]).unwrap().clone();
            like.fit_fades(End::Start);
            assert_eq!((&now.knobs, &now.curves), (&like.knobs, &like.curves));
            assert_eq!(now.knobs[&Knob::Round], 1.0);
            assert!(now.curves.contains_key(&Knob::Soft));
            assert_eq!(
                (now.fit, now.blend, now.through),
                (like.fit, like.blend, like.through)
            );
            assert_eq!((now.start, now.length), (was.start, was.length));
            assert_eq!((&now.source, now.from), (&was.source, was.from));
        }
        // Twenty frames have room for fifteen in and five out.
        assert_eq!(then.clip(ids[1]).unwrap().fade, (15, 5));
        assert!(dressing(&then, &set(&[ids[1].0]), &like).is_empty());
    }

    #[test]
    fn words_take_the_style_and_keep_what_they_say() {
        let (mut timeline, ids) = with(&[(0, 50), (60, 20)]);
        let clips = &mut timeline.rows[0].clips;
        for (clip, said) in clips.iter_mut().zip(["one", "two"]) {
            clip.source = Source::Text(Words::new(said));
        }
        if let Source::Text(words) = &mut clips[0].source {
            words.style.size = 200;
        }
        let like = Lifted::of(&timeline, &set(&[ids[0].0]));
        let then = timeline.apply(&dressing(&timeline, &set(&[ids[1].0]), &like));
        let Source::Text(words) = &then.unwrap().rows[0].clips[1].source else {
            panic!("words");
        };
        assert_eq!((words.text.as_str(), words.style.size), ("two", 200));
    }
}
