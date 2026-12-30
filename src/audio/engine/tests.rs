// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::graph::PortRef;

fn port(node: u32, key: &'static str) -> PortRef {
    PortRef::new(NodeId(node), key)
}

/// A sine at a pitch: input 0.
struct Sine;
impl Unit for Sine {
    type State = f64;
    fn start(&self) -> f64 {
        0.0
    }
    fn step(&self, phase: &mut f64, io: &Io<'_>) -> f64 {
        let v = wave::sin(*phase);
        *phase = (*phase + io.get(In(0)) / SECOND).fract();
        v
    }
}

/// The two inputs through a plain function.
struct Of(fn(f64, f64) -> f64);
impl Unit for Of {
    type State = ();
    fn start(&self) {}
    fn step(&self, (): &mut (), io: &Io<'_>) -> f64 {
        (self.0)(io.get(In(0)), io.get(In(1)))
    }
}

/// 1 on the sample something goes down on input 0, −1 on the one it goes up.
struct Click;
impl Unit for Click {
    type State = ();
    fn start(&self) {}
    fn step(&self, (): &mut (), io: &Io<'_>) -> f64 {
        match io.edge(In(0)) {
            Some(Edge::Down) => 1.0,
            Some(Edge::Up) => -1.0,
            None => 0.0,
        }
    }
}

/// One voice of everything.
fn made(plan: &Plan) -> Result<Program, Endless> {
    Program::new(plan, &plan.widths(|_| 1, |_| 1))
}

fn out(node: u32, left: Feed) -> Out {
    Out {
        on: Vec::new(),
        node: NodeId(node),
        left,
        right: Feed::Nothing,
        level: Feed::Nothing,
        speaks: true,
    }
}

/// A sine at `pitch`, half as loud as full, out of node 9.
fn tone(pitch: f64) -> Program {
    let mut plan = Plan::default();
    let pitch = plan.number(port(1, "pitch"), pitch);
    let half = plan.number(port(2, "b"), 0.5);
    plan.step(
        port(1, "sound"),
        unit(Sine),
        vec![pitch],
        false,
        Several::Each,
    );
    let ins = vec![Feed::Sound(port(1, "sound")), half];
    plan.step(
        port(2, "output"),
        unit(Of(|a, b| a * b)),
        ins,
        false,
        Several::Each,
    );
    plan.out(out(9, Feed::Sound(port(2, "output"))));
    made(&plan).unwrap()
}

fn said(from: i64, program: Option<Program>, changes: Vec<Change>) -> Said {
    Said {
        from,
        program,
        changes,
        playing: true,
    }
}

fn left(sound: &[Stereo]) -> Vec<f32> {
    sound.iter().map(|s| s[0]).collect()
}

/// The largest step from one sample to the next.
fn leap(sound: &[Stereo]) -> f32 {
    let steps = sound.windows(2).map(|w| (w[1][0] - w[0][0]).abs());
    steps.fold(0.0, f32::max)
}

/// The same time cut any way is the same to the bit: numbers on their way, an action, an edit and a
/// loop all in it.
#[test]
fn a_stretch_is_the_same_however_it_is_cut() {
    let looped = || {
        let mut plan = Plan::default();
        let pitch = plan.number(port(1, "pitch"), 220.0);
        let press = plan.press(port(3, "press"));
        plan.step(
            port(1, "sound"),
            unit(Sine),
            vec![pitch],
            false,
            Several::Each,
        );
        plan.step(
            port(3, "sound"),
            unit(Click),
            vec![press],
            false,
            Several::Each,
        );
        let sum = [port(1, "sound"), port(4, "sound")].map(Feed::Sound);
        plan.step(
            port(5, "sound"),
            unit(Of(|a, b| a * 0.2 + b * 0.9)),
            sum.to_vec(),
            false,
            Several::Each,
        );
        let sum = [port(5, "sound"), port(3, "sound")].map(Feed::Sound);
        plan.step(
            port(4, "sound"),
            unit(Of(|a, b| a + b * 0.1)),
            sum.to_vec(),
            true,
            Several::Each,
        );
        plan.out(out(9, Feed::Sound(port(5, "sound"))));
        made(&plan).unwrap()
    };
    let play = |cuts: &[usize]| {
        let mut engine = Engine::new(0, 1000);
        let changes = vec![
            Change {
                at: 90,
                what: What::Number(0, 330.0, 700),
            },
            Change {
                at: 301,
                what: What::Press(0, None, Edge::Down),
            },
            Change {
                at: 301,
                what: What::Press(0, None, Edge::Up),
            },
        ];
        engine.hear(said(0, Some(looped()), changes));
        engine.hear(said(2000, Some(tone(440.0)), vec![]));
        let mut all = Vec::new();
        for n in cuts.iter().cycle() {
            let n = (*n).min(4000 - all.len());
            all.extend(engine.play(n).mix);
            if all.len() == 4000 {
                return all;
            }
        }
        all
    };
    let whole = play(&[4000]);
    assert!(whole.iter().any(|s| s[0].abs() > 0.1));
    for cuts in [&[1][..], &[64], &[63, 7, 200], &[800]] {
        assert_eq!(play(cuts), whole, "{cuts:?}");
    }
}

/// An edit that leaves the sound alone is not heard at all, and one that changes it is faded, with
/// no step in it.
#[test]
fn an_edit_is_faded() {
    let run = |second: Option<Program>| {
        let mut engine = Engine::new(0, 0);
        engine.hear(said(0, Some(tone(220.0)), vec![]));
        if let Some(second) = second {
            engine.hear(said(1000, Some(second), vec![]));
        }
        engine.play(3000).mix
    };
    let (one, same) = (run(None), run(Some(tone(220.0))));
    for (a, b) in left(&one[480..]).iter().zip(left(&same[480..])) {
        assert!((a - b).abs() < 1e-6, "{a} {b}");
    }
    let smooth = leap(&one[600..900]);
    assert!(leap(&run(Some(tone(230.0)))[600..]) < smooth * 1.1);
    assert!(leap(&run(Some(Program::nothing()))[600..]) < smooth * 1.2);
}

/// An action is at its sample, two at one sample are one after the other, and one that comes too
/// late is at once.
#[test]
fn an_action_is_at_its_sample() {
    let mut plan = Plan::default();
    let press = plan.press(port(1, "press"));
    plan.step(
        port(1, "sound"),
        unit(Click),
        vec![press],
        false,
        Several::Each,
    );
    plan.out(out(9, Feed::Sound(port(1, "sound"))));
    let mut engine = Engine::new(0, 0);
    let press = |at, edge| Change {
        at,
        what: What::Press(0, None, edge),
    };
    let changes = vec![
        press(1000, Edge::Down),
        press(1000, Edge::Up),
        press(1500, Edge::Down),
    ];
    engine.hear(said(0, Some(made(&plan).unwrap()), changes));
    engine.hear(said(1600, None, vec![press(100, Edge::Up)]));
    let sound = left(&engine.play(2000).mix);
    let heard: Vec<_> = sound
        .iter()
        .enumerate()
        .filter(|(_, v)| **v != 0.0)
        .collect();
    assert_eq!(
        heard,
        [(1000, &1.0), (1001, &-1.0), (1500, &1.0), (1600, &-1.0)]
    );
}

/// Paused it fades to silence and stands still, and goes on from where it was.
#[test]
fn a_pause_holds_everything() {
    let mut engine = Engine::new(0, 0);
    engine.hear(said(0, Some(tone(220.0)), vec![]));
    engine.play(1000);
    engine.hear(Said {
        playing: false,
        ..said(1000, None, vec![])
    });
    let down = engine.play(2000).mix;
    assert!(down[FADE..].iter().all(|s| *s == [0.0; 2]), "silent");
    assert!(leap(&down) < 0.02);
    engine.hear(said(3000, None, vec![]));
    let up = engine.play(2000).mix;
    assert!(up[0][0].abs() < 0.01 && leap(&up) < 0.02);
    // It ran on for the fade and no further.
    let mut on = Engine::new(0, 0);
    on.hear(said(0, Some(tone(220.0)), vec![]));
    let on = on.play(1000 + FADE + 2000).mix;
    assert_eq!(up[FADE..], on[1000 + FADE + FADE..]);
}

/// Taken away behind a pause it is not heard again, and is over at once, however short the pause. Until
/// it has faded out it speaks.
#[test]
fn what_goes_behind_a_pause_stays_silent() {
    let gone = |engine: &Engine| Said {
        from: engine.now(),
        program: Some(Program::nothing()),
        changes: Vec::new(),
        playing: engine.is_playing(),
    };
    for paused in [0, 200, 4800] {
        let mut engine = Engine::new(0, 0);
        engine.hear(said(0, Some(tone(200.0)), Vec::new()));
        engine.play(4800);
        assert!(engine.speaks());
        let mut pause = said(4800, None, Vec::new());
        pause.playing = false;
        engine.hear(pause);
        let before = engine.play(paused);
        engine.hear(gone(&engine));
        let after = engine.play(4800);
        assert!(engine.is_idle(), "{paused}");
        let sound = [before.mix, after.mix].concat();
        assert!(leap(&sound) < 0.02, "{paused}: {}", leap(&sound));
        assert!(sound[FADE..].iter().all(|s| *s == [0.0; 2]), "{paused}");
    }
    let mut engine = Engine::new(0, 0);
    engine.hear(said(0, Some(tone(200.0)), Vec::new()));
    engine.play(4800);
    engine.hear(gone(&engine));
    engine.play(FADE - 1);
    assert!(engine.speaks() && !engine.is_idle());
    engine.play(1);
    assert!(!engine.speaks() && engine.is_idle());
}

/// A number that is none is silence and is said, and a loop that runs away is shut up.
#[test]
fn nothing_wrong_gets_out() {
    let mut plan = Plan::default();
    let zero = plan.number(port(1, "a"), 0.0);
    plan.step(
        port(1, "sound"),
        unit(Of(|a, b| a / b)),
        vec![zero, zero],
        false,
        Several::Each,
    );
    plan.out(out(9, Feed::Sound(port(1, "sound"))));
    let mut engine = Engine::new(0, 0);
    engine.hear(said(0, Some(made(&plan).unwrap()), vec![]));
    let played = engine.play(100);
    assert_eq!(played.broke, [NodeId(1)]);
    assert!(played.mix.iter().all(|s| *s == [0.0; 2]));

    let mut plan = Plan::default();
    let one = plan.number(port(1, "a"), 0.01);
    let ins = vec![Feed::Sound(port(2, "sound")), one];
    plan.step(
        port(1, "sound"),
        unit(Of(|a, b| a * 1.01 + b)),
        ins,
        false,
        Several::Each,
    );
    let ins = vec![Feed::Sound(port(1, "sound")), Feed::Nothing];
    plan.step(
        port(2, "sound"),
        unit(Of(|a, _| a)),
        ins,
        true,
        Several::Each,
    );
    plan.out(out(9, Feed::Sound(port(1, "sound"))));
    let mut engine = Engine::new(0, 0);
    engine.hear(said(0, Some(made(&plan).unwrap()), vec![]));
    let played = engine.play(48_000);
    assert!(played.broke.contains(&NodeId(9)));
    assert!(played.mix.iter().all(|s| s[0].abs() <= LOUD as f32));
    let loud = played.mix.iter().filter(|s| s[0].abs() > 1.0).count();
    assert!(loud < 1200, "{loud}");
}

/// A cable round with nothing late in it has no first step, and is refused by the outputs in it.
#[test]
fn an_endless_round_is_refused() {
    let mut plan = Plan::default();
    for (a, b) in [(1, 2), (2, 1), (3, 1)] {
        let ins = vec![Feed::Sound(port(b, "sound")), Feed::Nothing];
        plan.step(
            port(a, "sound"),
            unit(Of(|a, _| a)),
            ins,
            false,
            Several::Each,
        );
    }
    plan.out(out(9, Feed::Sound(port(3, "sound"))));
    let Err(Endless(mut round)) = made(&plan) else {
        panic!("it has no order");
    };
    round.sort();
    assert_eq!(round, [port(1, "sound"), port(2, "sound")]);
}

/// A sound from outside is played as it is, sample for sample, over a change of program, however the
/// time is cut. One that comes late, or in place of what was left of the last, does not click.
#[test]
fn a_sound_from_outside_is_played_as_it_is() {
    let program = |level: f64| {
        let mut plan = Plan::default();
        let sound = plan.given(Outside::Port(port(1, "sound")));
        assert_eq!(
            sound,
            plan.given(Outside::Port(port(1, "sound"))),
            "all that read it read one"
        );
        let level = plan.number(port(9, "level"), level);
        plan.out(Out {
            level,
            ..out(9, sound)
        });
        made(&plan).unwrap()
    };
    let wave = |i: i64| (i as f64 * 0.02).sin() as f32 * 0.5;
    let given = |from: i64, n: i64| Change {
        at: from,
        what: What::Given(0, (from..from + n).map(wave).collect()),
    };
    let play = |cut: usize| {
        let mut engine = Engine::new(0, 0);
        let mut sound = Vec::new();
        for tick in 0..6 {
            let at = tick * 800;
            let new = (tick == 0 || tick == 3).then(|| program(1.0));
            engine.hear(said(at, new, vec![given(at, 800)]));
            for _ in 0..800 / cut {
                sound.extend(left(&engine.play(cut).mix));
            }
        }
        sound
    };
    let want: Vec<f32> = (0..4800).map(wave).collect();
    let far = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    };
    assert!(far(&play(800), &want) < 1e-6);
    assert_eq!(play(800), play(50));

    // Nothing for a while, and then a stretch that a second one takes the place of. Each goes on at
    // the sample it is said to, late or not.
    let mut engine = Engine::new(0, 0);
    engine.hear(said(0, Some(program(1.0)), vec![given(0, 440)]));
    let mut sound = engine.play(1000).mix;
    engine.hear(said(800, None, vec![given(800, 800)]));
    sound.extend(engine.play(200).mix);
    engine.hear(said(
        1200,
        None,
        vec![Change {
            at: 1200,
            ..given(9000, 800)
        }],
    ));
    sound.extend(engine.play(800).mix);
    assert!(leap(&sound) < 0.02, "{}", leap(&sound));
    let heard = left(&sound);
    assert!(far(&heard[..440], &want[..440]) < 1e-6);
    assert!(heard[600..1000].iter().all(|v| *v == 0.0), "dry");
    assert!(far(&heard[1100..1200], &want[1100..1200]) < 1e-6);
    let jumped: Vec<f32> = (9100..9800).map(wave).collect();
    assert!(far(&heard[1300..2000], &jumped) < 1e-6);
}
