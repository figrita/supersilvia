// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a clip is called on its row: its own name, and what is done to it.

use super::View;
use crate::nodes::REGISTRY;
use crate::timeline::{Clip, Source};

/// How many effects are named before the rest are counted.
const NAMED: usize = 2;

/// `sea.mp4 · Blur, Vignette`: a clip and its effects, where they are one line of them. Any other
/// patch is named by its workspace, where that says more than the clip's own name does.
pub(super) fn called(view: &View<'_>, clip: &Clip) -> String {
    naming(view, clip, NAMED)
}

/// The same with every effect by name, where there is no room to save.
pub(super) fn called_in_full(view: &View<'_>, clip: &Clip) -> String {
    naming(view, clip, usize::MAX)
}

fn naming(view: &View<'_>, clip: &Clip, most: usize) -> String {
    let own = view.media.name(&clip.source);
    let patch = |id| view.media.name(&Source::Output(id));
    let home = view.chains.home(clip);
    let after = match home.and_then(|id| Some((id, view.chains.get(id)?))) {
        Some((_, chain)) if chain.plain => {
            let nodes = chain.effects.iter().filter_map(|id| view.graph.get(*id));
            said(&nodes.map(|node| node.def.label).collect::<Vec<_>>(), most)
        }
        Some((id, _)) if clip.through.is_some() => patch(id),
        Some(_) => String::new(),
        // One in the hand is on no clip yet, and is named as what was taken.
        None => {
            let held = clip.through.filter(|id| view.graph.get(*id).is_some());
            held.map(patch).unwrap_or_default()
        }
    };
    // One made for an effect is named after it, and what is in it now says more.
    let only = clip.through.is_none() && REGISTRY.iter().any(|def| counted(&own, def.label));
    match after.as_str() {
        "" => own,
        _ if only => after,
        _ if counted(&after, stem(&own)) || counted(&after, &own) => own,
        _ => format!("{own} · {after}"),
    }
}

fn said(effects: &[&str], most: usize) -> String {
    let named = effects.iter().take(most).copied().collect::<Vec<_>>();
    let named = named.join(", ");
    match effects.len().saturating_sub(most) {
        0 => named,
        rest => format!("{named} +{rest}"),
    }
}

/// A file's name without what kind of file it is.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Whether this is that name, or that name counted: `Blur 2`.
fn counted(name: &str, of: &str) -> bool {
    let rest = name.strip_prefix(of);
    rest.is_some_and(|rest| {
        let count = rest.strip_prefix(' ').unwrap_or(rest);
        rest.is_empty() || (rest != count && count.parse::<u32>().is_ok())
    })
}

#[cfg(test)]
mod tests {
    use super::{NAMED, counted, said};

    #[test]
    fn two_effects_are_named_and_the_rest_counted() {
        let three = ["Blur", "Vignette", "Invert"];
        assert_eq!(said(&three[..0], NAMED), "");
        assert_eq!(said(&three[..1], NAMED), "Blur");
        assert_eq!(said(&three[..2], NAMED), "Blur, Vignette");
        assert_eq!(said(&three, NAMED), "Blur, Vignette +1");
        assert_eq!(said(&["Blur"; 5], NAMED), "Blur, Blur +3");
        assert_eq!(said(&three, usize::MAX), "Blur, Vignette, Invert");
    }

    #[test]
    fn a_counted_name_is_the_name() {
        assert!(counted("Blur", "Blur") && counted("Blur 2", "Blur"));
        for name in ["Blurred", "Blur two", "Blur2", "Soft", "Bl"] {
            assert!(!counted(name, "Blur"), "{name}");
        }
    }
}
