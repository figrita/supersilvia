// The ways from one picture to another, by `mixer::Method::index`: what the mix of the two decks
// and a timeline's transitions share. Number 0 is the plain mix, a lerp of the two.

fn cross_odd(x: f32) -> bool {
    return x - 2.0 * floor(x / 2.0) > 0.5;
}

// How far `uv` is from the middle of a frame of this aspect: 1 at a corner.
fn cross_from_middle(uv: vec2f, aspect: f32) -> f32 {
    let offset = uv - vec2f(0.5, 0.5);
    let max_dist = sqrt(0.25 + 0.25 * aspect * aspect);
    return length(vec2f(offset.x * aspect, offset.y)) / max_dist;
}

// Whether the pixel at `uv` of a frame of this aspect shows the second picture, `amount` of the
// way across, for every way but the plain mix. `first` is the first picture there, premultiplied:
// its luma over black orders the two luma fades.
fn crossed(method: i32, amount: f32, uv: vec2f, aspect: f32, first: vec4f) -> bool {
    if (method == 1) {
        return uv.x < amount;
    } else if (method == 2) {
        return uv.y < amount;
    } else if (method == 3) {
        return cross_from_middle(uv, aspect) < amount;
    } else if (method == 4) {
        return dot(first.rgb, vec3f(0.299, 0.587, 0.114)) < amount;
    } else if (method == 5) {
        return dot(first.rgb, vec3f(0.299, 0.587, 0.114)) > 1.0 - amount;
    } else if (method == 6) {
        let checker = floor(uv * 8.0);
        return select((1.0 - uv.y) < amount, uv.y < amount, cross_odd(checker.x + checker.y));
    } else if (method == 7) {
        let checker = floor(uv * vec2f(16.0, 8.0));
        return select((1.0 - uv.x) < amount, uv.x < amount, cross_odd(checker.y));
    }
    return false;
}
