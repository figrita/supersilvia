// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ordinary words each node is searched by, beside its label and its slug.
//!
//! A label names what a node is and a person types what they want: *webcam*, *vhs*, *beat*. The
//! words are the effect, the use, the everyday name and the name other tools give it, the most
//! telling first, since `ui::browse` ranks an earlier word above a later one. Each is one
//! lowercase word. A tag that would bring a node up for something it does not do is left off,
//! because a wrong first hit is what the words are here to end.
//!
//! One table rather than a field on every definition, so the vocabulary reads as a whole and a
//! word is given to every node it fits at once. A test holds every node to having words.

/// Every node's words, by slug, in slug order so [`of`] can search it by halves.
const WORDS: &[(&str, &str)] = &[
    ("abs", "positive magnitude unsigned"),
    ("actionrow", "timeline trigger hit beat drum event"),
    ("add", "plus sum bias"),
    (
        "adsr",
        "envelope attack decay sustain release gate fade synth",
    ),
    ("alpha", "transparency opacity mask channel"),
    (
        "amp",
        "amplifier guitar tube valve cabinet speaker cab preamp drive crunch gain sag distortion",
    ),
    (
        "analogkit",
        "drum machine 808 analog beat pattern step kick bass snare clap cowbell hat conga tom boom",
    ),
    (
        "animation",
        "move tween ease keyframe ramp transition travel",
    ),
    (
        "arpeggiator",
        "arp arpeggio chord broken synth sequence midi notes",
    ),
    ("atan2", "angle direction arctangent"),
    (
        "audioin",
        "sound music mic microphone audio beat bass level volume line reactive",
    ),
    (
        "autoexposure",
        "brightness feedback exposure level automatic normalize",
    ),
    ("autogain", "normalize level automatic range compressor"),
    ("automation", "record gesture playback loop knob keyframe"),
    ("automationrow", "timeline keyframe animate curve"),
    (
        "autowah",
        "wah envelope filter funk quack follower pedal guitar effect",
    ),
    ("average", "gray grayscale mono black white mean"),
    (
        "bands",
        "spectrum equalizer eq frequency music sound bars analyzer",
    ),
    (
        "beattracker",
        "beat tempo bpm sync music tap bar downbeat rhythm onset audio kick",
    ),
    ("bend", "curve arc bow deform"),
    (
        "bitcrusher",
        "crush lofi lo-fi downsample decimate sample rate eight chiptune distortion pedal effect",
    ),
    ("bloom", "glow shine halo light neon haze"),
    ("blue", "channel"),
    ("blur", "soft smooth defocus gaussian smear focus"),
    ("box", "cube block brick rectangle 3d shape"),
    ("boxframe", "cube wireframe wire cage edges 3d shape"),
    ("brickgame", "breakout arkanoid pong arcade play"),
    ("button", "press trigger tap push hit strobe manual"),
    (
        "camcordercrt",
        "vhs crt tv television feedback retro analog monitor scanlines tape echo",
    ),
    ("camera", "webcam cam live capture usb face"),
    ("capsule", "pill rounded cylinder 3d shape"),
    ("captions", "timeline subtitles words line lyrics said"),
    ("cast", "project projection field pattern wrap"),
    ("ceil", "round up integer"),
    (
        "cellularautomata",
        "life conway cells grow pixels simulation",
    ),
    ("channelsplitter", "rgb split separate red green blue"),
    ("checker3d", "checkerboard squares pattern"),
    ("checkerboard", "chess squares tiles pattern test"),
    (
        "chord",
        "name symbol chart progression triad seventh harmony words lyrics lead sheet notes music",
    ),
    (
        "chordwalk",
        "tonnetz neo riemannian triad progression film score chords harmony midi notes",
    ),
    (
        "chorus",
        "ensemble detune vibrato thick wide pedal guitar effect modulation",
    ),
    ("chroma", "colorfulness vivid saturation"),
    (
        "chromakey",
        "greenscreen green screen key keyer keying bluescreen background remove transparent cut out",
    ),
    (
        "chromaticaberration",
        "rgb split fringe lens glitch vhs shift",
    ),
    ("circle", "disc dot round ball shape spot"),
    ("circlepoints", "ring round positions copies radial points"),
    ("clock", "time hour minute day date real"),
    (
        "clockdivider",
        "divide slower every beat tempo rhythm trigger",
    ),
    ("color", "solid fill flat paint swatch background"),
    (
        "coloradjust",
        "brightness correction correct grade grading exposure contrast highlights shadows whites \
         blacks white balance temperature warmth tint saturation vibrance",
    ),
    (
        "colorcurves",
        "hue vs saturation brightness grade grading selective recolor replace turn eyedropper",
    ),
    (
        "colorformula",
        "math expression code equation shader script warp displace function program glsl hlsl \
         picture sample",
    ),
    ("colorize", "tint duotone sepia monochrome"),
    (
        "colormapping",
        "grade grading duotone tritone gradient shadows highlights lut",
    ),
    (
        "colorrange",
        "key keying qualifier select isolate pick eyedropper hue saturation brightness selective",
    ),
    (
        "colorshift",
        "hue rainbow psychedelic rotate cycle saturation",
    ),
    ("columnsunion", "join merge combine columns"),
    (
        "compressor",
        "sidechain side chain duck ducking pump dynamics squash limiter glue loud pedal guitar effect",
    ),
    (
        "computerbass",
        "acid bassline bass line synth synthesizer 303 tb-303 squelch squelchy diode ladder sequencer random randomizer slide accent techno house mono",
    ),
    ("cone", "spike 3d shape"),
    ("contrast", "brightness punch harder flat"),
    ("cosine", "wave cos lfo oscillate"),
    (
        "cosinegradient",
        "palette rainbow gradient colormap colors iq psychedelic",
    ),
    ("counter", "count step number trigger increment"),
    (
        "cozytones",
        "keyboard toy lofi home organ synth casiotone 80s battery sag speaker noise instrument poly consonant vowel",
    ),
    (
        "crossing",
        "threshold trigger above below compare comparator level gate event",
    ),
    ("cycle", "repeat loop rotate stripe"),
    ("cylinder", "tube column pipe can 3d shape"),
    (
        "datamosh",
        "glitch smear melt corrupt broken codec compression video mosh drag",
    ),
    ("dilate", "grow thicken expand bright morphology"),
    (
        "dirt",
        "distortion overdrive fuzz pedal stompbox guitar drive saturation clip octave muff grit",
    ),
    ("displace", "ripple waves bumps wobble deform"),
    ("distancebands", "contour rings lines topography"),
    ("dither", "retro gameboy bayer 1bit pixel print"),
    ("divide", "over ratio half"),
    ("dodecahedron", "d12 dice crystal gem 3d shape"),
    (
        "domainwarp",
        "distort liquid melt marble warp smoke displace",
    ),
    ("drawingcanvas", "draw paint pen brush sketch doodle"),
    (
        "drumsampler",
        "drum machine pads kit sampler kick snare hat clap beat mpc 808 percussion one shot choke",
    ),
    (
        "echo",
        "delay repeat tape dub feedback again comb pedal guitar",
    ),
    ("edgedetection", "outline lines sketch sobel contour"),
    ("ellipsoid", "egg oval ball 3d shape"),
    ("elongate", "stretch longer extend"),
    ("emboss", "relief bump stamp engrave metal"),
    (
        "envelope",
        "adsr attack decay sustain release gate note volume vca shape",
    ),
    ("erode", "shrink thin dark morphology"),
    (
        "euclideanrhythm",
        "beat drum sequencer pattern tempo trigger music",
    ),
    ("extrude", "3d logo letters depth slab"),
    ("facing", "sides top light shade directions"),
    (
        "filter",
        "lowpass highpass bandpass cutoff resonance eq synth acid wah subtractive ladder moog",
    ),
    ("fisheye", "lens bulge barrel wide distort"),
    (
        "flanger",
        "jet whoosh comb sweep tape pedal guitar effect modulation",
    ),
    ("floor", "round down integer step"),
    ("fluid", "liquid water smoke ink dye flow simulation"),
    (
        "fmsynth",
        "dx7 yamaha fm operator algorithm electric piano rhodes bell bass brass 80s keyboard instrument poly",
    ),
    ("fold", "kaleidoscope fractal repeat symmetry"),
    ("foldplane", "mirror reflect symmetry"),
    ("format", "template number string print label bpm write"),
    (
        "formula",
        "math expression code equation shader script calculate function program sum noise",
    ),
    (
        "fourtrack",
        "tape recorder multitrack record overdub looper loop mixer portastudio cassette layers sing",
    ),
    ("fractal", "noise clouds fbm smoke texture fire"),
    ("gamepad", "controller joystick xbox playstation game"),
    ("gamma", "brightness midtones exposure"),
    (
        "gatestonotes",
        "midi make chord pitch gate velocity pack trigger synth",
    ),
    (
        "geissflow",
        "feedback milkdrop winamp trails swirl echo visualizer",
    ),
    ("get", "item pick choose index"),
    ("glitch", "corrupt broken digital error vhs blocks"),
    (
        "graphiceq",
        "equalizer eq bands faders bass treble tone frequency pedal guitar effect",
    ),
    ("green", "channel"),
    ("grid", "lines graph net mesh squares"),
    ("gridpoints", "positions copies rows columns lattice points"),
    ("ground", "floor plane horizon land"),
    ("gyroid", "lattice organic infinite sponge 3d"),
    ("halftone", "comic dots print newspaper popart cmyk"),
    (
        "harmonize",
        "chord harmony triad third fifth seventh octave interval midi notes",
    ),
    ("heightfield", "terrain mountains landscape relief"),
    ("heightgradient", "gradient color vertical sunset"),
    ("heighttonormal", "bump relief light normals"),
    ("helix", "spring coil spiral dna 3d shape"),
    ("hexprism", "hexagon nut column 3d shape"),
    (
        "hiss",
        "noise white pink brown static wind snare hat rumble",
    ),
    ("houndstooth", "fabric tweed textile fashion pattern"),
    ("hsla", "hsl hue rainbow color make"),
    ("hue", "color wheel rainbow"),
    ("icosahedron", "d20 dice crystal gem 3d shape"),
    (
        "imagegif",
        "photo picture png jpg jpeg image file logo animated",
    ),
    ("inflate", "soften bevel puff rounded"),
    ("intersect", "overlap common boolean combine"),
    ("invert", "negative opposite xray inverse"),
    ("join", "append combine merge concatenate"),
    ("juliaset", "fractal psychedelic math"),
    (
        "kaleidoscope",
        "mirror symmetry mandala segments psychedelic radial",
    ),
    (
        "keysnap",
        "scale quantize transpose tune key mode midi notes",
    ),
    ("kuwahara", "oil painting watercolor painterly brush"),
    ("lag", "smooth slow ease delay"),
    (
        "lastframe",
        "previous delay memory feedback one unit register shift ago before z-1",
    ),
    (
        "lastnote",
        "midi mono pitch velocity key name newest visual hue",
    ),
    (
        "layerblend",
        "overlay screen multiply composite blend layers merge",
    ),
    ("length", "count size many"),
    ("lerp", "interpolate mix between blend"),
    ("levels", "brightness contrast exposure tone curves"),
    ("lightness", "brightness gray grayscale"),
    (
        "limiter",
        "limit peak loud master brick wall ceiling maximizer protect clip",
    ),
    ("lineargradient", "ramp fade gradient sky"),
    ("link", "chain ring 3d shape"),
    ("list", "numbers values bars table array"),
    (
        "listen",
        "analyze level meter follower bass beat spectrum reactive sound audio number",
    ),
    ("listtotext", "join write print numbers string format"),
    ("lookup", "read table curve"),
    ("luminosity", "brightness luma gray grayscale black white"),
    ("lyapunov", "fractal organic chaos"),
    (
        "maininput",
        "webcam music beat movie sound mic camera cam microphone audio bass video clip live reactive",
    ),
    ("mandelbrot", "fractal zoom math psychedelic"),
    ("mandelbulb", "fractal alien organic 3d"),
    (
        "mask",
        "matte cutout cut crop shape circle oval ellipse rectangle rounded heart star line split \
         band strip spotlight window feather soft edge hole wipe",
    ),
    ("mastergear", "tempo beat bpm loop clock speed timing"),
    ("max", "larger highest maximum lighten"),
    ("menger", "fractal cube sponge 3d"),
    ("min", "smaller lowest minimum darken"),
    ("mirror", "flip reflect symmetry reverse"),
    (
        "mirrornotes",
        "negative harmony invert inversion upside down minor major midi notes",
    ),
    ("mix", "crossfade blend fade combine merge dissolve"),
    ("model", "stl obj 3d mesh file scan print import statue"),
    ("modulo", "wrap remainder repeat loop mod"),
    ("morph", "blend transform between melt"),
    ("mosaic", "pixelate tiles stained glass censor hexagon"),
    ("motion", "movement detect optical flow difference"),
    ("motionblur", "speed streak smear directional"),
    ("mouseinput", "pointer cursor click touch interactive"),
    ("multiply", "times scale amount product gain"),
    ("muxevent", "switch cut select strobe sequencer choose"),
    ("muxnumber", "switch select crossfade choose slideshow"),
    ("ndi", "network stream obs receive remote"),
    ("noisedisplace", "rock terrain rough bumps organic"),
    ("note", "text comment label write remember"),
    ("noterow", "timeline piano roll midi melody chord"),
    (
        "notes",
        "midi keyboard piano synth keys chord polyphonic play",
    ),
    (
        "notestogates",
        "midi cv break out split unpack pitch gate velocity frequency trigger mono voices synth keys",
    ),
    ("number", "value knob slider constant fader"),
    ("octahedron", "d8 dice diamond crystal gem 3d shape"),
    ("offset", "displace distort shift map glass"),
    (
        "organ",
        "keyboard synth drawbars church gospel jazz soul rock wheel vibrato chorus percussion sixties 60s garage reed flute pipe instrument poly",
    ),
    (
        "oscillator",
        "lfo wave sine square pulse saw triangle strobe wobble",
    ),
    (
        "oscin",
        "open sound control touchosc ableton max touchdesigner receive remote network udp",
    ),
    (
        "output",
        "feedback screen display render record export save show gif",
    ),
    ("paint", "color fill material"),
    ("palette", "colors scheme harmony swatches"),
    ("particles", "sparks dust snow stars fire points confetti"),
    ("perlin", "clouds smoke fog organic texture"),
    ("perspective", "tilt depth plane starwars lean"),
    (
        "phaser",
        "phase shifter swirl notch sweep allpass pedal guitar effect modulation",
    ),
    ("phyllotaxis", "sunflower fibonacci golden seeds flower"),
    (
        "pianoroll",
        "midi notes pattern clip loop riff melody chord sequencer keys snippet phrase play",
    ),
    (
        "pickcolor",
        "get index choose item swatch hue brightness channel",
    ),
    ("pickline", "lyrics setlist slides choose select script row"),
    (
        "pitchshifter",
        "transpose octave harmonizer octaver whammy detune chipmunk pedal guitar effect",
    ),
    (
        "pitchsnap",
        "autotune correct voice sing vocal scale note robot harmony vocoder shift tune",
    ),
    ("pixelsort", "glitch melt drip databend sort"),
    ("place", "move position rotate spin turn translate scale"),
    (
        "plot",
        "graph chart line curve wave waveform oscilloscope spectrum",
    ),
    ("polarcoords", "sunburst circular radial tunnel round"),
    ("polkadot", "dots circles spots pattern"),
    (
        "polygon",
        "triangle hexagon square pentagon rectangle shape",
    ),
    (
        "polymini",
        "analog synth synthesizer subtractive oscillator ladder bass lead pad brass keys moog minimoog model d voice preset",
    ),
    ("posterize", "reduce levels poster banding retro"),
    ("power", "exponent curve ease square root"),
    ("prideflag", "rainbow lgbt lgbtq trans queer gay"),
    ("proximity", "near distance glow touch"),
    ("pyramid", "triangle egypt 3d shape"),
    ("pythagorean", "distance hypotenuse length"),
    ("radialblur", "zoom rays god streak burst"),
    ("radialgradient", "glow spotlight circle fade gradient sun"),
    ("ramp", "gradient palette colormap colors"),
    ("random", "dice chance seed"),
    ("randomfire", "chance trigger sparse glitch strobe"),
    ("randomhurl", "noise snow static confetti rgb"),
    ("randomlist", "dice scatter values chance"),
    ("range", "sequence steps even spread"),
    (
        "ratiogear",
        "tempo beat speed divide multiply clock polyrhythm loop",
    ),
    ("readnumbers", "parse text extract digits value"),
    ("red", "channel"),
    ("reduce", "sum average total mean loudest"),
    ("reframerange", "remap map scale rescale fit"),
    ("regionabsolute", "crop cut window rectangle"),
    ("regionsized", "crop cut window rectangle"),
    ("repeataround", "copies clone radial array circle ring"),
    ("repeater", "copies clone grid duplicate tile array"),
    ("repeatgrid", "copies clone array grid infinite duplicate"),
    ("resample", "resize interpolate smooth"),
    (
        "reverb",
        "room hall space echo ring plate wet cathedral spring amp pedal guitar",
    ),
    ("reverse", "backwards flip"),
    ("revolve", "vase lathe spin bottle"),
    ("rgba", "rgb red green blue combine color make"),
    (
        "rotary",
        "speaker spin spinning rotating horn drum organ cabinet doppler vibrato chorus tremolo swirl pedal guitar effect",
    ),
    ("rotate", "spin turn angle twirl"),
    ("rotozoom", "spin zoom demoscene rotate oldschool"),
    ("rowinput", "timeline record arm take overdub microphone"),
    ("sample", "eyedropper pick color measure pixel"),
    ("saturate", "vivid colorful grayscale desaturate"),
    ("saturation", "colorful vivid gray"),
    ("scatter", "copies confetti random clone strew spread"),
    ("scattersphere", "copies ball planet spikes spread"),
    (
        "screencapture",
        "desktop monitor window game browser record screen",
    ),
    ("shakycam", "shake handheld earthquake wobble jitter"),
    ("sharpen", "crisp detail unsharp focus"),
    ("shell", "hollow skin empty thin"),
    ("sierpinski", "fractal triangles gasket"),
    ("simplelight", "lamp shading bump lighting relief"),
    ("simplex", "clouds smoke organic texture lava"),
    ("sincfilter", "soft resample lanczos antialias"),
    ("sine", "wave sin lfo oscillate wobble"),
    ("slab", "plane wall layer flat"),
    ("slew", "smooth slow ease lag inertia delay"),
    ("slice", "part cut range"),
    (
        "slicer",
        "gate trance chop stutter rhythm pattern envelope pump sidechain volume steps sequencer tremolo harmonic melody arpeggio pan ping pong stereo filter effect",
    ),
    ("sliderule", "convert degrees remap units bytes"),
    (
        "slimemold",
        "physarum organic trails ants simulation veins preset",
    ),
    ("slope", "gradient flow derivative direction"),
    ("smoothcounter", "count glide ease step slide"),
    ("smoothstep", "ease fade soft edge"),
    ("solidmirror", "mirror symmetry reflect flip"),
    ("solidrender", "3d solid camera picture scene light glow"),
    ("solidsubtract", "cut carve hole boolean difference"),
    ("solidxor", "boolean difference hollow"),
    ("sort", "order rank ascending"),
    (
        "soundout",
        "speakers output play hear audio master volume listen",
    ),
    ("soundtrack", "timeline volume loud level music"),
    ("sphere", "ball globe planet round 3d shape"),
    ("spiral", "swirl hypnotic vortex coil hypnosis"),
    ("splitcolors", "channels hues reds list unpack"),
    ("stairsunion", "steps join merge combine"),
    ("stamp", "copies clone duplicate instances repeat particles"),
    ("star", "shape sparkle points"),
    ("stargate", "feedback slit tunnel 2001 trails echo space"),
    ("static", "tv snow noise grain blocks"),
    (
        "stepsequencer",
        "beat drum pattern tempo music trigger rhythm",
    ),
    ("streaks", "lic smear wind hair flow paint"),
    ("stretch", "squash scale longer"),
    ("stretchskew", "squash shear lean italic scale"),
    ("stripes", "lines bars pattern zebra"),
    ("stripes3d", "lines bands zebra pattern"),
    ("stroke", "brush line draw path dye stir"),
    (
        "strum",
        "guitar chord roll spread delay humanize midi notes",
    ),
    ("subtract", "minus difference less"),
    ("superellipsoid", "squircle rounded blob 3d shape"),
    ("supersampling", "antialias aa smooth jaggies quality"),
    ("surfacetexture", "picture image skin wrap decal map"),
    ("syphon", "resolume obs share receive spout"),
    ("tap", "measure average brightness analyze level"),
    (
        "tape",
        "sound file sampler sample looper loop overdub record mic take drum kick wav mp3 clip play one shot gate trim reverse stretch music audio",
    ),
    ("text", "words letters font title type name lyrics"),
    ("textvalue", "words string type name title caption"),
    ("threshold", "gate cut step binary trigger"),
    ("tile", "copies repeat wrap pattern grid"),
    ("time", "seconds clock elapsed animate"),
    ("timeline", "edit cut clips video sequence nle montage"),
    (
        "timelineplayer",
        "transport play pause stop restart jump cue trigger midi seconds clock",
    ),
    (
        "tone",
        "oscillator osc synth note sine square saw triangle pitch wave chord bass voice sound",
    ),
    ("torus", "donut doughnut ring 3d shape"),
    ("track", "timeline row clips film"),
    ("translate", "move position slide scroll pan shift"),
    (
        "tremolo",
        "amplitude volume pulse wobble chop throb pedal guitar effect modulation",
    ),
    ("triggeredcolor", "random beat flash change"),
    ("triggeredrandom", "dice beat change sample hold"),
    (
        "tuner",
        "tune guitar bass string pitch note cents chromatic strobe detect convert follow hertz",
    ),
    ("tunnel3d", "wormhole fly pipe vortex zoom"),
    ("turntable", "stl obj model mesh file spin rotate print"),
    ("twist", "screw spiral wring deform"),
    ("union", "combine merge join add together melt metaballs"),
    ("value", "brightness hsv brightest"),
    ("vibrance", "vivid colorful saturation"),
    ("video", "movie film clip mp4 mov footage file loop"),
    ("vignette", "dark corners edges cinema frame"),
    (
        "vocoder",
        "robot talk talkbox voice sing speech formant vocal effect microphone",
    ),
    ("wallpaper", "symmetry pattern ornament tiles islamic"),
    ("warp", "wobble organic melt deform noise"),
    ("wave", "ripple wobble water distort sine"),
    ("wavefold", "bands contour psychedelic repeat"),
    ("whirlandpinch", "swirl twirl vortex twist spin pinch"),
    ("worldcoordinates", "xy position uv pixel coordinates"),
    ("worley", "voronoi cells cellular cracks stones"),
    ("wrap", "ring bend circle curl"),
    ("xypad", "touchpad joystick puck throw controller preset"),
    ("zoom", "scale magnify bigger smaller size"),
];

/// The words the node of this slug is searched by, the most telling first; none for a slug the
/// table does not hold.
pub fn of(slug: &str) -> impl Iterator<Item = &'static str> + Clone + use<> {
    WORDS
        .binary_search_by(|(at, _)| (*at).cmp(slug))
        .map_or("", |i| WORDS[i].1)
        .split_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::REGISTRY;

    /// Every node has words, every row names a node, and the rows are in the order [`of`]
    /// searches them in.
    #[test]
    fn every_node_has_the_words_it_is_searched_by() {
        let probe = crate::nodes::test_support::DEF.slug;
        for def in REGISTRY.iter().filter(|d| d.slug != probe) {
            assert!(
                of(def.slug).next().is_some(),
                "{} has no words: add a row to nodes/words.rs",
                def.slug
            );
        }
        for (slug, words) in WORDS {
            assert!(
                REGISTRY.iter().any(|d| d.slug == *slug),
                "{slug} is no node"
            );
            let mut seen = std::collections::HashSet::new();
            for word in words.split_whitespace() {
                assert!(seen.insert(word), "{slug} has {word} twice");
                assert_eq!(word, word.to_lowercase(), "{slug}: {word} is not lowercase");
            }
        }
        assert!(
            WORDS.windows(2).all(|w| w[0].0 < w[1].0),
            "the rows are in slug order, each slug once"
        );
    }
}
