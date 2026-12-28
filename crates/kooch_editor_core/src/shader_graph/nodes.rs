//! Every node the graph offers: what it is called, what it takes, and which menu it lives under
//! (#1159).
//!
//! 🔴 Every wire carries a `vec4<f32>`. Unused components are zero and each node reads the ones it
//! needs, so any output plugs into any input — no casts, no coercion rules, and no wire a user
//! cannot connect. A node that wants one number reads `.x`.

use serde::{Deserialize, Serialize};

use super::FunctionPin;

mod curve;
mod docs;
mod kinds;
mod meta;
mod params;

pub(crate) use curve::{GraphCurve, Piece};
pub(crate) use docs::Width;

/// One node of a graph.
///
/// 🔴 Serialised by name, so adding a variant keeps every graph already written readable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Node {
    // -- Subgraph -------------------------------------------------------
    /// A value a subgraph takes: one input pin on the nodes calling it.
    Argument {
        name: String,
    },
    /// A value a subgraph gives back: one output pin on the nodes calling it.
    Result {
        name: String,
    },
    /// A call to the function a `.subgraph` generates. Its pins are the file's, kept here so a graph
    /// opens without its subgraphs and refreshed from them when it does.
    Subgraph {
        /// As the `// use:` line names it, relative to this graph's file.
        path: String,
        function: String,
        inputs: Vec<String>,
        outputs: Vec<String>,
        /// The kind of shader whose `input` the function takes, if it takes one.
        reads: Option<String>,
    },
    /// The same call, repeated: a Result named like an Argument carries into the next round, an
    /// `index` Argument reads the round, and a `stop` Result above 0.5 ends the loop.
    Loop {
        path: String,
        function: String,
        inputs: Vec<String>,
        outputs: Vec<String>,
        reads: Option<String>,
    },
    /// A call to a hand-written function, its pins read from its signature.
    Function {
        path: String,
        function: String,
        inputs: Vec<FunctionPin>,
        outputs: Vec<FunctionPin>,
        /// Whether it returns a struct, one pin per member, rather than one value.
        fields: bool,
        reads: Option<String>,
    },
    // -- Input ----------------------------------------------------------
    /// The mesh's uv, in `xy`.
    Uv,
    /// The shaded point, in world space.
    WorldPosition,
    /// The interpolated normal, in world space.
    WorldNormal,
    /// `camera_position - world_position`, normalised.
    ViewDirection,
    /// Seconds since the engine started: `x` raw, `y` its sine, `z` its cosine, `w` a tenth of it.
    Time,
    /// The frame the camera produced, read at a uv. Only a post-process shader has one (#1201).
    SceneColor,
    /// A number the material edits, from before parameters were typed (#1170). Still read so graphs
    /// written then open; `migrated` turns it into one of the typed nodes below, and the menu never
    /// offers it.
    Param {
        name: String,
        /// How wide the member is, 1..=4.
        width: u32,
        /// Drawn as a colour. Only at four wide — the hint the engine reads is a `vec4<f32>` one.
        color: bool,
        default: [f32; 4],
    },
    /// A float the material edits — a slider when it has a range.
    Float {
        name: String,
        default: f32,
        range: Option<[f32; 2]>,
    },
    /// A whole number the material edits: an `f32` hinted `@int`, stepped by one.
    Int {
        name: String,
        default: f32,
        range: Option<[f32; 2]>,
    },
    /// A vector the material edits, two to four wide.
    Vector {
        name: String,
        width: u32,
        default: [f32; 4],
        /// Two wide only: a position across a UI node, with a handle in the UI Builder.
        #[serde(default)]
        point: bool,
    },
    /// A colour the material edits with a picker.
    Color {
        name: String,
        default: [f32; 4],
    },
    /// A texture the material assigns, sampled at `uv`.
    Texture {
        name: String,
        /// `white`, `black` or `normal` while unassigned.
        fallback: String,
        /// What the preview samples; the material picks its own image.
        #[serde(default)]
        preview: Option<kooch_core::Guid>,
    },
    /// Several textures the material assigns as one array, sampled at `uv` from one `layer` (#2047).
    TextureArray {
        name: String,
        fallback: String,
    },
    /// From before constants were typed: read so old graphs open, then `migrated`, never offered.
    Constant([f32; 4]),
    /// A number written into the shader rather than the material.
    ConstFloat(f32),
    /// A whole number written into the shader.
    ConstInt(f32),
    /// A vector written into the shader, two to four wide.
    ConstVector {
        width: u32,
        value: [f32; 4],
    },
    /// A colour written into the shader.
    ConstColor([f32; 4]),

    // -- Math -----------------------------------------------------------
    Add,
    Subtract,
    Multiply,
    Divide,
    /// `1 - value`.
    OneMinus,
    Abs,
    Floor,
    /// The fractional part — what tiles a coordinate.
    Fract,
    Sine,
    Cosine,
    Min,
    Max,
    /// `clamp(value, low.x, high.x)`.
    Clamp,
    /// 0 below the edge, 1 above it.
    Step,
    /// A smooth ramp between two edges.
    Smoothstep,
    /// `pow(max(a.x, 0), b.x)`.
    Power,
    /// Clamped to 0..1.
    Saturate,
    /// From one range to another: `from` is `xy`, `to` is `xy`.
    Remap,
    /// `mix(a, b, t.x)`.
    Mix,
    /// `value * scale + offset`.
    MulAdd,
    /// A `min` that meets in a fillet of radius `k`: two shapes join without a crease (#1943).
    SmoothMin,
    /// A `max` with the same fillet: what cuts one shape from another without a crease.
    SmoothMax,
    /// Flat steps `step` high, each rising over the last `softness` of its width.
    Terrace,
    /// Each component looked up on a curve drawn in the node.
    Curve(GraphCurve),

    // -- Vector ---------------------------------------------------------
    /// `dot(a.xyz, b.xyz)`, in every component.
    Dot,
    Cross,
    Normalize,
    /// The length of `xyz`, in every component.
    Length,
    Distance,
    /// `reflect(incident.xyz, normal.xyz)`.
    Reflect,
    /// Reorders components: `xyzw` passes through, `xxxx` splashes the first, `yx` is a swap.
    Swizzle {
        pattern: String,
    },
    /// Four numbers into one vector, each read from its input's `x`.
    Combine,
    /// One vector into its four components, one output each — the other half of `Combine`.
    Split,

    // -- Effects --------------------------------------------------------
    /// Bright at grazing angles: the rim of a sphere. `pow(1 - dot(N, V), power)`.
    Fresnel,
    /// A tangent-space normal map into world space, through the mesh's tangent frame.
    UnpackNormal,
    /// Scrolls a coordinate over time: `uv + speed * time`.
    Panner,
    /// Turns a coordinate around a centre by an angle in turns.
    Rotator,
    /// `uv * tiling + offset`.
    Tiling,
    /// A coordinate as its distance from a centre and its angle around it: radial sweeps, dartboards.
    PolarCoordinates,
    /// Swirls a coordinate around a centre, more the further out.
    Twirl,
    /// Shears a coordinate around a centre, a spiral that grows with the square of the distance.
    RadialShear,
    /// Bulges a coordinate out from a centre, like a lens.
    Spherize,
    /// Towards grey, by amount.
    Desaturate,
    /// How bright a colour reads, as one number.
    Luminance,
    /// Diffuse and specular of one light, for a shader that lights itself.
    BlinnPhong,
    /// Two waves in `xy` at different speeds: a sway that takes long to repeat.
    Sway,
    /// A soft stripe across a point, 1 on its line and fading out either side.
    LightBand,
    /// Two colours combined the way an image editor does.
    Blend {
        /// `multiply`, `screen`, `overlay`, `lighten` or `darken`.
        mode: String,
    },
    // -- Noise ----------------------------------------------------------
    /// Fractal noise: a basis (value, gradient, simplex) summed over octaves as fBm, turbulence or
    /// ridged, with roughness, lacunarity, distortion and a phase that animates it in place.
    FractalNoise {
        /// `value`, `gradient` or `simplex`.
        basis: String,
        /// `fbm`, `turbulence` or `ridged`.
        fractal: String,
    },
    /// One random value per cell.
    WhiteNoise,
    /// Cellular noise with F1, F2, the border, a cell value and the point's position.
    VoronoiNoise {
        /// `euclidean`, `manhattan` or `chebyshev`.
        metric: String,
    },
    /// Before #1170's noise controls: value noise. Read so old graphs open; migrated to `FractalNoise`.
    Noise,
    /// Old gradient noise, migrated to `FractalNoise`.
    GradientNoise,
    /// Old simplex noise, migrated to `FractalNoise`.
    SimplexNoise,
    /// Old Voronoi, migrated to `VoronoiNoise`.
    Voronoi,

    // -- Shapes ---------------------------------------------------------
    /// A disc around the middle of the uv square.
    Circle,
    /// A box around the middle of the uv square.
    Rectangle,
    /// A circle with its middle cut out.
    Ring,
    /// A regular polygon, by side count.
    Polygon,
    /// A checkerboard.
    Checker,
    /// `e` to the power of the value: a falloff `smoothstep` cannot shape.
    Exp,
    /// A hue wheel, one turn per unit of phase.
    Rainbow,
    /// The colour of a body glowing at a temperature, in kelvin: a star, a flame, hot metal.
    Blackbody,
    /// Signed distance to a box with rounded corners: negative inside.
    RoundedBox,
    /// A signed distance as a mask with a soft edge: 1 inside.
    SdfFill,
    /// A signed distance as a line along its edge, moved by `offset`.
    SdfStroke,

    // -- UI -------------------------------------------------------------
    /// The node's `background-image`, read at a uv (#1805).
    UiImage,
    /// The node's `background-color`.
    UiColor,
    /// The node's `border-color`.
    UiBorderColor,
    /// The node's size, in physical pixels.
    UiSize,
    /// A uv moved along a view through the image's brightness as a height field.
    Parallax,
    /// The slope of the image's brightness, as a normal.
    ImageNormal,
    /// A uv as a point from the node's centre, in units of its height so a circle stays round.
    UiPoint,

    // -- Terrain --------------------------------------------------------
    /// Signed height above the terrain's base sphere, in metres. The pass computes it in f64, so
    /// it stays exact at any radius (#313, #2038).
    #[serde(alias = "PlanetAltitude")]
    SphereBase,
    /// Signed height above the terrain's base plane, its local `y`, in metres (#1950).
    PlaneBase,
    /// From the planet's centre towards the sample, unit length.
    PlanetDirection,
    /// The sample from the planet's centre, in metres. f32, so coarse on a planet of real size.
    PlanetPosition,
    /// How steep the ground is: 0 flat, 1 a wall, 2 a ceiling. Material pins only, since it comes
    /// from the distance (#1951).
    Slope,
    /// How much of one layer the ground is made of here: one node per layer, each with its rule.
    /// The pass keeps the four heaviest of a sample (#1951).
    Layer(u32),
    /// How much of a layer a terrain's surface shows here, as its generator painted it.
    LayerWeight(u32),

    // -- Output ---------------------------------------------------------
    /// A surface output from before the node had a kind; `migrated` turns it into a
    /// `ShaderOutput`, and the menu never offers it.
    Output,
    /// What the shader ends up as. `kind` is a `ShaderKind` name and picks the pins (#1179).
    ShaderOutput {
        kind: String,
    },
}

/// Which submenu a node is added from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    Input,
    /// Values written into the shader: the same types as the parameters, fixed at authoring.
    Constant,
    Math,
    Vector,
    /// Coordinates in, coordinates out: what moves, turns or warps a texture's uv.
    Uv,
    Effect,
    Shape,
    Noise,
    /// What a `ui` shader reads of its node.
    Ui,
    Subgraph,
    Output,
}

impl Category {
    /// In menu order.
    pub(crate) const ALL: [Self; 11] = [
        Self::Input,
        Self::Constant,
        Self::Math,
        Self::Vector,
        Self::Uv,
        Self::Effect,
        Self::Shape,
        Self::Noise,
        Self::Ui,
        Self::Subgraph,
        Self::Output,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Input => "Input",
            Self::Constant => "Constants",
            Self::Math => "Math",
            Self::Vector => "Vector",
            Self::Uv => "UV",
            Self::Effect => "Effects",
            Self::Shape => "Shapes",
            Self::Noise => "Noise",
            Self::Ui => "UI",
            Self::Subgraph => "Subgraph",
            Self::Output => "Output",
        }
    }
}

/// The kinds a graph generates. Not `ShaderKind::NAMES`: a kind the codegen has no body for would
/// write a shader its pass refuses.
pub(crate) const OUTPUT_KINDS: [&str; 9] = [
    "surface",
    "unlit",
    "post_process",
    "transparent",
    "transparent_unlit",
    "ui",
    "sky",
    "terrain",
    "volume",
];

/// Every node the menu offers, one per kind, in menu order.
pub(crate) fn palette() -> Vec<Node> {
    vec![
        Node::Argument {
            name: "value".to_owned(),
        },
        Node::Result {
            name: "result".to_owned(),
        },
        Node::Uv,
        Node::WorldPosition,
        Node::WorldNormal,
        Node::ViewDirection,
        Node::Time,
        Node::SceneColor,
        Node::SphereBase,
        Node::PlaneBase,
        Node::PlanetDirection,
        Node::PlanetPosition,
        Node::Slope,
        Node::Layer(0),
        Node::LayerWeight(0),
        Node::Float {
            name: "amount".to_owned(),
            default: 0.5,
            range: Some([0.0, 1.0]),
        },
        Node::Int {
            name: "count".to_owned(),
            default: 1.0,
            range: None,
        },
        Node::Vector {
            name: "offset".to_owned(),
            width: 2,
            default: [0.0; 4],
            point: false,
        },
        Node::Vector {
            name: "direction".to_owned(),
            width: 3,
            default: [0.0; 4],
            point: false,
        },
        Node::Vector {
            name: "vector".to_owned(),
            width: 4,
            default: [0.0; 4],
            point: false,
        },
        Node::Color {
            name: "tint".to_owned(),
            default: [1.0; 4],
        },
        Node::Texture {
            name: "map".to_owned(),
            fallback: "white".to_owned(),
            preview: None,
        },
        Node::TextureArray {
            name: "maps".to_owned(),
            fallback: "white".to_owned(),
        },
        Node::ConstFloat(1.0),
        Node::ConstInt(1.0),
        Node::ConstVector {
            width: 2,
            value: [0.0; 4],
        },
        Node::ConstVector {
            width: 3,
            value: [0.0; 4],
        },
        Node::ConstVector {
            width: 4,
            value: [0.0; 4],
        },
        Node::ConstColor([1.0; 4]),
        Node::Add,
        Node::Subtract,
        Node::Multiply,
        Node::Divide,
        Node::OneMinus,
        Node::Abs,
        Node::Floor,
        Node::Fract,
        Node::Sine,
        Node::Cosine,
        Node::Min,
        Node::Max,
        Node::Clamp,
        Node::Step,
        Node::Smoothstep,
        Node::Power,
        Node::Saturate,
        Node::Remap,
        Node::Mix,
        Node::MulAdd,
        Node::SmoothMin,
        Node::SmoothMax,
        Node::Terrace,
        Node::Curve(GraphCurve::default()),
        Node::Dot,
        Node::Cross,
        Node::Normalize,
        Node::Length,
        Node::Distance,
        Node::Reflect,
        Node::Swizzle {
            pattern: "xyzw".to_owned(),
        },
        Node::Combine,
        Node::Split,
        Node::Fresnel,
        Node::UnpackNormal,
        Node::Panner,
        Node::Rotator,
        Node::Tiling,
        Node::PolarCoordinates,
        Node::Twirl,
        Node::RadialShear,
        Node::Spherize,
        Node::Desaturate,
        Node::Luminance,
        Node::BlinnPhong,
        Node::Sway,
        Node::LightBand,
        Node::Blend {
            mode: "multiply".to_owned(),
        },
        Node::FractalNoise {
            basis: "value".to_owned(),
            fractal: "fbm".to_owned(),
        },
        Node::FractalNoise {
            basis: "gradient".to_owned(),
            fractal: "fbm".to_owned(),
        },
        Node::FractalNoise {
            basis: "simplex".to_owned(),
            fractal: "fbm".to_owned(),
        },
        Node::WhiteNoise,
        Node::VoronoiNoise {
            metric: "euclidean".to_owned(),
        },
        Node::Circle,
        Node::Rectangle,
        Node::Ring,
        Node::Polygon,
        Node::Checker,
        Node::RoundedBox,
        Node::SdfFill,
        Node::SdfStroke,
        Node::UiImage,
        Node::UiColor,
        Node::UiBorderColor,
        Node::UiSize,
        Node::Parallax,
        Node::ImageNormal,
        Node::UiPoint,
        Node::Exp,
        Node::Rainbow,
        Node::Blackbody,
        Node::surface_output(),
    ]
}

/// What a `Blend` node offers, and what the codegen knows how to write.
pub(crate) const BLEND_MODES: [&str; 5] = ["multiply", "screen", "overlay", "lighten", "darken"];

/// What a texture node falls back to while nothing is assigned.
pub(crate) const TEXTURE_FALLBACKS: [&str; 3] = ["white", "black", "normal"];

/// A fractal noise's basis, as its dropdown offers it.
pub(crate) const NOISE_BASES: [&str; 3] = ["value", "gradient", "simplex"];

/// How a fractal noise sums its octaves, in the order the helpers number them.
pub(crate) const NOISE_FRACTALS: [&str; 3] = ["fbm", "turbulence", "ridged"];

/// How Voronoi measures distance, in the order the helper numbers them.
pub(crate) const VORONOI_METRICS: [&str; 3] = ["euclidean", "manhattan", "chebyshev"];

/// A fractal noise's distortion pin: reading it costs two more samples, so it is only read when wired.
pub(crate) const NOISE_DISTORTION: usize = 5;

/// A fractal noise's phase pin: wired, the noise is sampled in 3D and changes where it stands.
pub(crate) const NOISE_PHASE: usize = 6;

/// A fractal noise's tiling pin: wired, the lattice wraps against it and the noise repeats, so a uv
/// that comes back to itself has no seam (#1237). Last, because pins are wired by index.
pub(crate) const NOISE_TILING: usize = 7;

/// Voronoi's tiling pin, for the same reason.
pub(crate) const VORONOI_TILING: usize = 5;

/// White noise's tiling pin.
pub(crate) const WHITE_TILING: usize = 2;

/// A fractal noise's colour output: three samples, taken only when this pin is wired.
pub(crate) const NOISE_COLOUR: usize = 1;

/// Voronoi's border output: a second, wider pass, run only when this pin is wired.
pub(crate) const VORONOI_BORDER: usize = 2;
