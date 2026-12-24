# Lighting — Inti

**Inti** is Kóoch's lighting system, named for the Inca sun.

The name covers the whole thing, not one crate: extraction, the GPU light
record, the shading model, shadows, clustering, light textures, and the
global illumination that is still to come. When something says "the Inti
path" it means the same way "the meshlet path" does.

The crate is still called `kooch_lighting`. Renaming a crate rewrites
every serialised `type_name` in every `.scene` and `.prefab` in every
project — silently, since nothing checks that a type it cannot find used
to exist.

> Until #441, `kooch_lighting/src/lib.rs` was **nine lines**: a doc
> comment promising point, spot, directional and area lights,
> volumetrics and bloom, and an `init()` that logged. The three light
> components existed, the editor drew their gizmos, the Inspector edited
> them, the remote protocol mirrored them — and no render crate read one.
> You could place a light and nothing on screen would change.

## How a light reaches a pixel

```mermaid
flowchart LR
    C["DirectionalLight<br/>PointLight<br/>SpotLight<br/>+ GlobalTransform"] --> E[LightFrame::extract<br/>pure, no GPU]
    E --> B[GpuLights<br/>storage buffer,<br/>grows geometrically]
    B --> G["the froxel grid<br/>four GPU passes,<br/>per view"]
    G --> S["inti_shade()<br/>in both shading paths"]
    B --> S
    S --> T["inti_tonemap<br/>exposure → ACES → sRGB<br/>inline on the fragment path,<br/>its own pass on the compute one"]

    style C fill:#1e3a5f,stroke:#4d8fbe,color:#fff
    style G fill:#1e5f3a,stroke:#4dbe8f,color:#fff
    style S fill:#5f3a1e,stroke:#be8f4d,color:#fff
```

**The light component is the source.** Not the sky's sun direction — an
earlier draft of #441 drove shading from `SkyRenderer.sun_direction`,
which would have delivered a lit-looking scene and left the three light
components exactly as inert as they were.

A directional light's direction comes from its **transform's -Z**, never
from a field. A light that ignores its own rotation is a second source of
truth, and the editor's gizmo already draws the arrow from the first one.

A light with no `GlobalTransform` is **skipped**, not defaulted: it has no
direction and no position, and putting it at the origin pointing down
would be an invention that renders.

### Layers (#1220)

A light carries two masks over the project's layer table:

- **`layers`** — what it lights. `inti_light_lit` ANDs it against the instance's own layers, which
  ride in `IntiSurface` beside its flags, and returns nothing before sampling anything. The froxel
  lists are untouched: a light stays in the cells it reaches, and the pixel decides.
- **`shadow_layers`** — what casts into its shadow. That is a cull, not a shade: the light's own
  shadow views take it as their culling mask, so a caster it ignores never reaches its map.

Both default to every layer, so a light nobody masked behaves exactly as it did.

## The shading model

Cook-Torrance, ported from Bevy 0.19's `pbr_lighting.wgsl` — read from
source, not reconstructed from memory. Which matters, because three of
their fixes are baked in from the start rather than rediscovered later:

| Term | What it is |
|---|---|
| **D** | GGX / Trowbridge-Reitz, in Filament's reassociated form. The naïve expression loses catastrophic f32 precision at low roughness and the highlight breaks into visible blocks |
| **V** | Height-correlated Smith (Heitz 2014), returning `G / (4·NoV·NoL)` combined — so the specular term must not divide again |
| **F** | Schlick, with `f90` derived from `f0` (a near-black dielectric with `f90 = 1` grows a white rim no real material has), and Callisto's specular Fresnel falloff on top |
| **Diffuse** | Proxima (Callisto Protocol, SIGGRAPH 2023): a fit to GGX-microfacet diffuse, so lighting holds as normal-map mips flatten. Lambert at zero roughness |
| **Multiscatter** | Single-scattering GGX loses energy on rough metals — they go grey. Compensated by the split-sum integral's analytic fit |

### The Callisto BRDF

Every material carries the Callisto BRDF's controls (*Light model* in the material
inspector): diffuse Fresnel, retroreflection, a smooth terminator, their tints and
the specular Fresnel falloff. They follow the slides of "The Rendering of The
Callisto Protocol" (SIGGRAPH 2023 Advances, slides 85, 90, 95):

`Lo = (c1 · f_proxima + f_ggx) · c2 · Li · cos θi`

`c1` scales the diffuse at grazing light (Fresnel) and from behind the viewer
(retroreflection). `c2` softens the edge between light and shadow, outside those
two areas. **The defaults are Lambert + GGX by design.** A material that moves no
control skips `c1` and `c2` entirely, so the default costs Proxima alone. The
talk's dual GGX lobe is not implemented: the slides list it but give no formula.

Two decisions worth stating because they diverge from something:

- **The diffuse is weighted by `(1 - F)`.** Energy the specular layer
  reflected is energy the diffuse layer underneath never receives.
  Bevy's *forward* path still adds the two lobes unweighted, the way
  Filament does; their *path tracer* does the layering. We took the path
  tracer's form, because a mirror is where the difference shows and a
  mirror is not an edge case.
- **Point and spot lights have a `radius`**, so a lamp has a size and
  the highlight it leaves has one too. See below.

### Light size — `radius`

`PointLight::radius` and `SpotLight::radius` are the radius of the
emitting sphere in world units. `0`, the default, is the mathematical
point every light in the engine was before, so an existing scene renders
unchanged.

It is **specular only**. It does not soften the diffuse falloff, and it
does not soften shadows — a soft shadow is a separate technique driven by
the same number, not a consequence of this one.

The technique is Karis 2013's *representative point*: instead of
integrating the BRDF over the sphere, shade against the single point on
the sphere closest to the mirror ray, and widen the roughness to account
for the rest of it. Five things travel together and the highlight is
wrong without any one of them:

| Piece | Why it is not optional |
|---|---|
| The representative direction | The highlight has to move, not only spread |
| A separate `N·L` for the specular layer | The two layers now answer to different directions, so the cosine is applied per layer rather than factored out |
| `(a / a_prime)²` normalization | Spreading a fixed amount of light must not add any — without it `radius` is a brightness knob |
| `mix(a, a_prime, 1-(1-a)⁴)` | Feeding the widened roughness straight to the BRDF makes smooth materials read too rough and too dim. Bevy's own comment names Linearly Transformed Cosines as the real fix and this as the tuned stand-in |
| Sphere visibility, `r²/d²` | At a grazing angle part of the sphere is below the horizon and cannot light the surface at all |

⚠️ The clamp `max(0.0001, dot(offset, R))` in the representative point is
a **fix, not a guard against division by zero**: the approximation is
plainly wrong for a surface inside or touching the light's sphere, and
without the clamp such a surface shows a hard discontinuity. It is
carried from Bevy, who carry it for
[bevyengine/bevy#13318](https://github.com/bevyengine/bevy/issues/13318).

A directional light is excluded by kind, not only by its radius: there
is no distance to a light with no position for the approximation to
correct. A sun's angular size is a shadow problem, not this one.

### Ambient

A hemisphere lerp between a sky colour and a ground colour, authored in
the project's settings asset. It is not cosmetic: with no ambient term a
metal facing away from every light renders pure black — correct for the
model, and indistinguishable from a bug to whoever is looking at it.

**It is a placeholder for a value the scene should compute, not author.**
Ambient light is the sky, and the sky is about to become something the
engine simulates: atmospheric scattering
([#250](https://github.com/lobinuxsoft/kooch/issues/250),
[#248](https://github.com/lobinuxsoft/kooch/issues/248)) already has to
know what colour the air is in every direction, and Bevy's 0.18
atmosphere lights the scene rather than only being drawn behind it. Once
that exists, `ambient_sky_color` stops being two colours someone picked
and becomes the atmosphere sampled — different at noon, at sunset, at
altitude and in orbit, without anyone touching a field.

The authored values stay useful for a scene with no atmosphere: an
interior, a space station, a stylised game that wants flat fill. They
just stop being the default answer.

Up is the planet's (#2162): the lerp runs on the direction away from the nearest body's centre,
world up only in a scene without bodies. The night side keeps the authored ambient: shade is never
black. The GI's missed rays read the same sky, up taken at the eye, so a surfel no light reaches
takes the ambient's colour rather than black (#2166). A real sky, the atmosphere sampled, replaces
both colours (#248).

## Units, and why the defaults are not physical

Lights carry real photometric units:

| Light | Unit | Default |
|---|---|---|
| `DirectionalLight` | **lux** (illuminance) | 10 000 — `lux::AMBIENT_DAYLIGHT` |
| `PointLight` / `SpotLight` | **lumens** (luminous flux) | 32 000 — `lumens::ROOM_LIGHT_NO_GI` |

The directional default is a physical fact and matches Bevy's. The
punctual default is **forty times a real 9 W bulb**, and that deserves an
explanation rather than a shrug.

An 800 lm bulb three metres away really does deliver about 7 lux. An
office reads 320 lux, and the other 313 are **bounces** — light off the
ceiling, the walls, the desk. Kóoch computes direct light only, so the
physically honest number renders as almost nothing.

Bevy has the same gap and resolved it by defaulting `PointLight` to
`VERY_LARGE_CINEMA_LIGHT`, one million lumens, with the comment *"capable
of registering brightly at Bevy's default exposure level"*. That is a
confession, not a unit. Kóoch's fudge is **named after the compromise** —
`ROOM_LIGHT_NO_GI` — and its own doc comment says it goes back to a real
bulb the day global illumination lands.

`kooch_ecs::light_consts` holds the named values, so an author picks a
situation instead of guessing a magnitude: `lux::AMBIENT_DAYLIGHT`,
`lux::DIRECT_SUNLIGHT`, `lumens::LED_BULB_9W`, `lumens::FLOODLIGHT`,
`lumens::VERY_LARGE_CINEMA_LIGHT`.

> **Hover a field in the Inspector** and its doc comment appears as a
> tooltip, units included. `intensity` on a directional light says LUX;
> on a point light it says LUMENS. They are different units with
> different magnitudes and they used to look identical.

## Exposure

Physical light units need an exposure step or every channel clips to
white and the model looks broken rather than unexposed.

`Exposure` carries an EV100, and `PhysicalCamera` is the control worth
using: **aperture, shutter and ISO**. `f/16, 1/125, ISO 100` says
something to anyone who has held a camera; `EV100 = 9.7` says nothing
about which way is brighter or what a step is worth.

| Preset | Settings | EV100 |
|---|---|---|
| `PhysicalCamera::sunny()` | f/16, 1/125 s, ISO 100 | ≈ 15 |
| `PhysicalCamera::default()` | f/2.8, 1/125 s, ISO 100 | ≈ 9.9 |
| `PhysicalCamera::indoor()` | f/1.0, 1/125 s, ISO 100 | ≈ 7 |

The default is a middle setting, not a real situation: bright enough that
a default sun does not clip, dim enough that a punctual light is visible.
It lands near Bevy's 9.7 so a scene authored against their numbers reads
the same here — and note that their 9.7 is **not "sunny 16"** despite
being described that way; sunny 16 is EV 15, and they calibrated theirs
against Blender's implicit exposure.

Tone mapping is an ACES approximation (Narkowicz 2015), then the sRGB
transfer function. Both are provisional and belong to
[#254](https://github.com/lobinuxsoft/kooch/issues/254), which owns the
real tonemapper and the auto exposure that lets a sunlit surface and a
planet's night side coexist in one frame.

### Where the author sets it — `.rendersettings` (#744)

Exposure and ambient used to be `Resources` with defaults and **no way to
change them**: #441 built the control and left it out of reach, which is
this engine's recurring failure committed knowingly. They are now fields
of a **project settings asset** — `aperture_f_stops`, `shutter_speed_s`,
`sensitivity_iso`, `ambient_sky_color`, `ambient_ground_color`,
`ambient_intensity` — edited in the Inspector like any other asset.

It is an asset rather than a panel because the machinery already existed:
a RON loader that registers itself, reflection for the generic editor,
the save-and-refresh path of #728, and the asset browser as its home.
**The evidence that bespoke settings panels do not get built is that this
setting had none for as long as it existed.**

⚠️ **Author settings, not player settings.** This ships with the game and
belongs in version control. What the *player* picks — resolution, volume,
key bindings — is #736 and lives under `~/.config/`. Merged, they would
put an artist's exposure and a volume slider in the same commit.

🔴 The fields are **flat** rather than a nested `PhysicalCamera`, and
every `serde` default is *what the engine already did* — see the render
pipeline page on why an old file silently taking a new default is how
"you broke the whole render" gets reported.

**One file per target (#2193).** A project may hold several `.rendersettings`
— `handheld`, `desktop`, … — and applies one. In the asset browser, *Set as
Active Render Settings* on a file writes its guid to `render_settings` in
`project.kooch` and marks it in the tree like the main scene. The guid, not
the path, so a rename keeps the choice. The editor applies it the next frame;
the game reads the manifest at boot, and a build carries it. Game code switches
at runtime by inserting the resource:

```rust
resources.insert(kooch_render::settings::ActiveRenderSettings(guid));
```

The editor publishes its choice only when it changes, so game code's own
choice stands until someone picks another file. With none active and several
files, the first found applies and a warning says so, once. The frame never
reads the file itself: every frame the settings system derives `GiSettings`,
`AoSettings` and the rest from the active asset and replaces them when a value
moved, so a value written straight into those resources lasts one frame.

### Emitters: a mesh as a light (#2208)

`MeshRenderer::emits_light` adds a sphere light a frame (`frame/emitters.rs`), at the centre of the
mesh and with its area, measured on the coarsest level: `r = √(A / 4π)`. A sphere of radiance `L`
gives `4π² r² L` lumens, where `L` is the material's glow over the exposure, so the light matches what
the surface shows at any exposure. Its range ends where it gives a white surface 1 % of full
brightness.

- **Its own mesh is left out of its shadow.** `GpuLight::source` holds the instance's `tint` and the
  lamp cull skips that pair; every other light still sees the mesh. The classic cubes have no such
  test, so without the pages an emitter casts nothing.
- **The glow is counted once.** A probe's ray that hits the mesh takes no glow from it
  (`INSTANCE_EMITS_LIGHT`): the hits take the light as a lamp. A ray toward a lamp passes through
  every emitter, by the TLAS mask.
- **The falloff stops at the sphere's surface.** A flat mesh is wider than it is thick, so a point can
  stand inside its sphere, where `1/d²` would blow up. This holds for every light with a radius.

## The GPU record

`GpuLight` is 80 bytes, `#[repr(C)]`, mirroring `IntiLight` in
`inti_pbr.wgsl` byte for byte. Nothing checks that correspondence at
compile time on either side of the boundary — a reordered field reads a
light's range as its intensity and renders something plausible and
wrong — so a test pins the size.

**Array of structs, not struct of arrays**, against the engine's usual
rule, and for a reason that survives scrutiny: every shader invocation
touching light `i` reads *all* of light `i`'s fields within a few
instructions. Splitting into parallel arrays turns one cache line into
six scattered fetches. SoA pays when a pass reads one field across many
records — which is what light **culling** does, positions and ranges
only, and that is exactly how the froxel grid takes its input: a separate
pair of arrays, not a reinterpretation of this one.

It was 64 bytes — one cache line — until `radius` arrived and there was
nowhere left to put it. Growing the record widens **every** light in the
scene, the sun included, which is a bandwidth decision on a handheld and
not a free slot; three padding scalars now ride along to the alignment
`std430` demands, and they are where the next field goes before the cost
is paid again. Bevy's equivalent record is 80 bytes for the same reason,
and they keep directional and rect lights in separate arrays rather than
widening one record for all of them.

Spot cones are stored pre-packed as the multiply-add the shader
evaluates, `saturate(cos_angle · scale + offset)` — one MAD per light per
fragment instead of a subtract and a divide. The authored half-angles are
recoverable from it.

Angles are **half-angles**, measured axis to edge, like Unreal rather
than Unity's single full `spotAngle`. `gizmos/lights.rs` chose that
convention when it drew the cone and wrote down that the lighting work
would either honour it or draw a cone half the width it lights.

## Shadows

Two techniques, and they compose rather than compete because each is
worst where the other is best.

### Cascades, for the scene (#476)

Four cascades fitted to slices of the view frustum, rendered into one
atlas, sampled with **Castaño '13** — nine bilinear taps — under a PCSS
penumbra that widens with the gap between blocker and receiver
(`sun_softness` is the tangent of the sun's angular radius, not a width).

Only the **first active directional light** gets cascades. That is a
statement about *cascades*, not about punctual shadows: a spot casts
through its own perspective map (#777) and a point through a cube (#778),
both below, and both default to `cast_shadows: true`.

The cascade fit is the one thing in the renderer that still asks for a
**bounded** projection — a slice of an unbounded frustum is unbounded.
See [ADR 0002](../../../decisions/0002_infinite_reverse_z.md).

### Contact shadows, for the last few centimetres (#735)

A cascade is correct at range and worst exactly at contact: at the texel
density it can afford, the few centimetres where an object meets the
ground is where its shadow detaches or swims, and that is what makes
things look like they float over a scene rather than stand in it.

A short ray marched through the **depth buffer**, from the shaded point
towards each light that opted in. Screen-space, so it **costs the same at
any world scale** — a ray a few pixels long is a few pixels long whether
the object is a crate or a moon.

The march is `bevy_raymarch.wgsl`: Bevy 0.19's `bevy_pbr::raymarch`
**copied**, licence header intact. Diff it against upstream rather than
reasoning about it. What is this engine's lives in `contact_shadow.wgsl`
(bindings, the four view helpers the port imports) and
`contact_shadow_apply.wgsl` (the call, the debug probe, the lift below) —
the line between the two is a file boundary, not a judgement call.

🔴 **The one thing that could not be copied.** Bevy's march is compiled
only behind `#ifdef DEPTH_PREPASS`, so their ray's origin and their depth
buffer came out of the same rasteriser with the same matrix and agree to
the bit inside the origin's own texel. This engine reconstructs the
origin from the **visibility buffer** by barycentrics — a second
arithmetic path to the same point — and inside that texel the comparison
is decided by the last bit, with the jitter picking which way. It renders
as salt and pepper across every lit surface.

The fix is a **lift**: the ray starts one depth texel off the surface
along the normal, divided by `n·v`. Both factors are derived, not
authored — the texel's world size from `view_proj[1][1]` and the buffer
height, the distance from `near / ndc.z`. The `n·v` term is the
slope-scaled depth bias every shadow map uses: a depth texel is a
*screen* quantity, so it spans more surface the more oblique the surface
is, and the error inside it grows in the same proportion. Clamped at four
texels, because `n·v → 0` at a silhouette and an unbounded lift would
throw the ray clear of the object.

Per light, opt-in (`DirectionalLight::contact_shadows` on by default,
punctual lights off): the cost scales with **light count**, and a scene
has one sun and can have fifty lamps. The whole feature turns off with
`contact_shadow_steps = 0`.

⚠️ Screen-space means an occluder off-screen or behind the camera does
not exist; the ray is clipped to the frustum and reports no hit, so the
shadow fades at the screen edge rather than popping.

⚠️ **The seam is real and is not a bug.** Next to a nine-tap penumbra, a
contact shadow is one ray with a hard hit/miss answer, so the boundary
between pixels that find an occluder and pixels that do not is a
discontinuity in *coverage*. No curve applied to the hit smooths it —
softening Bevy's remap was tried, cost the shadow 30% of its strength for
nothing, and was reverted. Only averaging fixes it, spatially or
temporally, and temporally is #732. Bevy has the same seam and leaves it
to their TAA.

### How many lights can cast one (#1579)

The virtual page table is **one cell per addressable page per light**, so its size grows with the
light count while residency is bounded by the physical pool. At 3 008 lights it wanted **294.8 MiB
to index 48 KiB** of resident pages — 6 288× the thing it addresses — and past the device's
`max_storage_buffer_binding_size` the buffer comes back invalid and the shadows vanish.

**The table is two buffers**, split by which pass touches a word rather than by what the word means:

| buffer | words | who reads it |
|---|---|---|
| `shadow_page_read` | slot, content stamp, LOD hint | the shading, the marking, the compaction |
| `shadow_page_work` | frame requested, listing, frame allocated | only the page passes, plus the debug view |

The binding limit is spent on the **widest** of the two, so halving the cell doubles the lights that
fit — and the shading now reads a stride of three instead of six, so one cache line serves five
neighbouring pages instead of two.

| binding limit | 1 view (a game) | 2 views (the editor) |
|---|---|---|
| 128 MiB — the engine's portable floor | 2 613 → **5 226 lights** | 1 306 → **2 613 lights** |
| 256 MiB | 5 226 → **10 453 lights** | 2 613 → **5 226 lights** |

Past that the count is **capped by what the device can bind** and the lights that fit keep their
shadows:

```text
the page table does not fit this many lights on this device;
the rest cast no shadow  shadowed=2612 asked=3008
```

The editor runs two cameras, so it caps at half of what a build does. The warning is printed **once**
per count, not per frame.

⚠️ Still a constant factor, not a decoupling: the table is sized by the address space rather than by
residency. Going further needs a per-light indirection keyed on **residency**, which only the GPU
knows — so it costs a frame of lag the first time a light needs a block, and that is visible.
🔴 Nothing may put the old per-pixel hash back: it measured 10.4 ms against 0.884 ms for the whole
shadow track.

### Moving lamps redraw on a budget (#1861)

A lamp that moves invalidates every page it owns, so a scene of spinning lamps redraws all their
shadows every frame. A lamp small on screen (its `range` under half its distance to the camera)
keeps the pose its pages were drawn from and redraws every second or fourth frame, staggered so
lamps sharing an interval spread over it, as HDRP's shadow update budget does. Only the shadow
lags: the light itself lights from where it is. A change other than the pose (range, kind) redraws
at once. `KOOCH_LAMP_PACE=off` redraws every lamp every frame, to measure what the pacing saves.

The page filter (`shadow_softness`) weighs its taps with a tent rather than a box (Castaño's PCF,
as Unity and Bevy do), for softer penumbrae from the same taps. It gathers four depths per fetch
inside a page and falls back to one load per tap only where its footprint crosses into a neighbour.

Every paged light adds contact hardening on top (PCSS, #2124, `inti_soft.wgsl`). A blocker search
of 16 taps on a Vogel disc averages the depth of what occludes the receiver; the sun's penumbra is
that gap in metres times `sun_softness` (the tangent of its radius), a lamp's is
`radius · (receiver − blocker) / blocker`, so a zero `radius` stays hard. Up to 4 texels wide the
dense tent filters it; past that the same 16-tap disc does, so a penumbra metres wide costs what a
narrow one does. The disc turns per pixel and per frame and the temporal resolve averages it, so
with the upscaler set to None the wide penumbrae show grain. Full umbra skips the filter.

### Seeing what the shadow system did

Three debug views, because "no light reaches this" and "something shadows
this" look identical in a shaded frame and have different fixes.

- **Shadow cascades** — Bevy's flat per-cascade hue, dimmed by
  `inti_sample_cascade`, *the same call the shading pass makes*. Magenta:
  nothing casts. Black: inside no cascade volume. Retired from the selector
  with the VSM pages (#2165).
- **Contact shadows** — red: the march hit on its first step, which is
  the surface occluding itself. Green: a real occluder. Blue: the ray was
  under two pixels long. Grey: marched and found nothing.
- **Single light** — one light, alone, in grey, with its shadow. The one that answers what a shadow *looks like*; the other two answer what the shadow system *did*.

A fourth answers a question about cost rather than about appearance:
**Lights per pixel**, below, for *how many* lights a pixel pays for.

### Single light

Select a light in the World panel and this view shades the scene with
that light and nothing else: no other light, no albedo, no ambient.

Each exclusion answers a different confusion:

| Removed | Because otherwise |
|---|---|
| Every other light | A surface lit by the wrong one still looks lit |
| The material's colour | A dark albedo and no light landing produce the same pixel |
| Ambient | A point in full shadow never renders black, which is the reading the view exists to make unambiguous |

Roughness is *kept* — the width of a highlight is information about the
light, not the paint — and `metallic` is forced off, because a metal
takes its F0 from the albedo this view removes, and a metal shaded white
is a mirror rather than that metal decoloured.

The shadow comes from calling `inti_light_contribution`, the same
function the shading loop sums per light. A view that recomputed the
maths its own way could disagree with the frame, and then it is one more
thing to debug instead of the thing that settles the question.

> ⚠️ **A light that shows no shadow is not necessarily broken.** A spot
> casts since #777 and a point since #778, but they are budgeted — four
> spot maps, 32 point cubes: past the budget a light keeps lighting the
> scene and stops casting. "Casts nothing" and "the shadow broke" render identically, so
> the editor prints which one it is next to the selector — `shadow_note`
> in `kooch_lighting`.

Magenta means the selection has no slot in the light buffer, and the note
below the selector says which reason:

| Note | What happened |
|---|---|
| `This light is inactive — tick active in the Inspector to see it` | The light exists and is switched off, so it never reached the buffer |
| `Select a light in the World panel` | The selection is not a light |

Those two produce the *same magenta*, and the first smoke of this view
hit it: two lights in the scene were `active: false`, so selecting them
looked exactly like selecting a crate. A view built to stop two causes
from looking alike does not get to ship a third pair of its own.

Which light travels in `IntiFrame.debug_light`, an index into the light
buffer that occupies what used to be that struct's tail padding. There is
no seventh bind group and Inti's is full, so a view needing a binding of
its own was not going to ship.

### Spot lights (#777)

A cascade is an orthographic slice of the camera's frustum and needs
fitting, splitting and stabilising. A spot needs none of it: **the light
is a frustum**, so its shadow view is its own cone and there is one map
with nothing to blend into.

It renders into a layer of the same array the cascades use, behind them,
and its record is the same `GpuCascade` — `inti_shadow_coords` already
divided by `w`, which an orthographic cascade does not need and a
perspective does. That means the bias, the blocker search, the Castano
filter and the border clamp are one implementation, not two.

| Decision | Why |
|---|---|
| FOV is `outer_angle * 2` | The cone's edge is where the light stops. Fitting the half-angle clips the round pool into a square |
| Up vector chosen against the cone | A spot pointing straight down is the most ordinary way to author one, and the case a fixed world-up basis is degenerate for |
| Cone clamped near 90° | `tan` runs away before it gets there and fills the matrix with infinities, which spread into every depth the pass writes |
| `texel_world_size` is an ANGLE per texel | `2·tan(outer)/size·√2`, Bevy's `texel_size`, with **no `range` in it**. The shader multiplies by each fragment's own axial distance to the light. Baking `range` in biases everything as though it sat at the far end of the cone: a 100 m spot over objects five metres away offset them 17 cm and the shadow lifted off — found in the first smoke |
| `MAX_SPOT_SHADOWS = 4` | One layer each, 16 MiB at 2048². A fifth spot still lights the scene with no shadow; dropping the light would be a worse failure |

🔴 **The cull needs its LOD selector configured, and a factor of zero is
not a neutral default.** `CullParams::new` leaves
`lod_error_to_pixel_factor` at `0.0`, which makes every meshlet's
projected error work out to 0 px — always under the threshold, so the
selector keeps **only roots**. A sphere's shadow then comes out as a
wedge. `projection_scale_y`'s doc comment has said so since a rotated
camera hit the same zero: *"a sphere collapses to a blob and a cube to a
spike"*. A spot uses `with_lod` (perspective), a cascade
`with_orthographic_lod`; both apply `SHADOW_LOD_RELAXATION`, because a
shadow is a silhouette and loses detail a lit surface keeps.

🔴 **Slots are handed out inside `LightFrame::extract`, in its walk order**, and
`LightFrame::spot_shadows` hands out that same list. It is one walk on purpose:
two walks that disagreed would light one spot through another's map — geometry
from elsewhere in the room, which reads as a broken shadow pass rather than as
a crossed index.

🔴 **No sun is not no shadows.** A scene lit by a torch and nothing else
still renders its maps. The cascades are then fitted to a stand-in
direction so the pass has something coherent to not draw, and
`FrameShadows::cascades_enabled` stays false — otherwise a directional
light that does *not* cast would sample them and be shadowed by a sun
that is not there.

### Point lights (#778)

A spot light *is* a frustum, so its shadow is the cone itself. A point
light is not a frustum at all — it lights every direction — so it gets
**six 90° faces that tile the sphere**, and the shading model picks one
by the direction to the fragment rather than by a matrix.

That is why `GpuPointShadow` is sixteen bytes and carries **no
`view_proj`**: sampling a cube map takes a direction, and the direction
is a subtraction the shader already does.

| Decision | Why |
|---|---|
| A **separate texture** from the cascade array | Different size, and one texture cannot have two. Sharing would mean six 2048² faces per light — 96 MiB each against 6 MiB at the size a lamp actually needs |
| `DEFAULT_CUBE_SIZE = 512` | 6 MiB per light at `Depth32Float`. Bevy's is 1024; ours is smaller because these render on a handheld and the shadow of a lamp is wanted soft, not detailed |
| `MAX_POINT_SHADOWS = 32` | **Memory**, not the technique: 32 × 6 MiB is 192 MiB of depth (raised from 4 by #849). The `max_texture_array_layers` ceiling of 256 would allow 42 |
| **Six culls, shared across lights** | A light's six faces are what can overlap on the GPU. Lights then serialise, costing three barriers at the limit against eighteen more survivor arenas idle whenever nothing casts |
| Casting lights ranked **by distance to the camera** | Past the limit a light keeps lighting and stops casting. Which one loses its shadow must not be decided by when it was spawned |

#### The depth is one divide, and that is the whole reconstruction

Bevy sends the lower-right 2×2 of the face projection per light and
computes `depth = zw.x / zw.y`. Expanded with a standard perspective,
`w` collapses to the major axis and `depth` to `m23/major − m22` — and
with the **infinite reverse-Z** projection this engine migrated to
(ADR 0002), `m22 = 0` and `m23 = near`:

```text
depth = near / major_axis_magnitude
```

One scalar replaces their four. `depth_is_near_over_the_major_axis`
checks it against the real matrix rather than trusting the algebra,
because being wrong here reads as a bias that cannot be tuned rather
than as a formula that is visibly wrong.

🔴 **`distance_to_light` is `max(|x|, |y|, |z|)`, never `length()`.** The
faces align with the world axes and their frustum planes meet at 45°, so
the largest absolute component *is* the depth. The Euclidean distance
would scale the bias by up to √3 toward the corners of a face — the same
class of mistake as the axial-vs-radial spot bias above, which shipped
and had to be fixed.

🔴 **Cube maps are left-handed and this engine is not.** The Z faces are
stored swapped in `FACE_DIRECTIONS` *and* the sampling direction is
mirrored on Z. Correcting either half on its own puts the shadow of
everything in front of a lamp behind it.

#### The filter is a gaussian, not Castano

The cascades and spots use Castano's thirteen — a 2D gaussian that leans
on bilinear hardware to get nine taps out of four fetches. **That trick
does not exist for a cube map**, so Bevy's cube path (and ours) is eight
explicit taps at the standard D3D MSAA positions, weighted by a gaussian
whose coefficients sum to 1.

A cube map has no uv plane to offset a tap in either, so the offsets move
across the **tangent plane of the sampling direction**, built per pixel
by a branchless orthonormal basis (Duff et al. 2017).

The radius is `INTI_POINT_FILTER_TEXELS` **shadow texels**, where Bevy
uses a fixed 0.003 in direction units: expressing it in texels stops it
silently changing meaning if the face size ever moves.

⚠️ The offset is added to a direction vector whose length is already the
distance to the light, so the texel size is converted to metres **once**,
by the caller. Doing it again inside the filter made the radius grow with
the distance *squared* — which does not look like a wider blur, it looks
like a gradient smeared across the floor.

#### A surface can opt out of receiving them

`MeshRenderer::receive_shadows` clears a bit on the instance, and
`inti_light_contribution` skips the shadow fetch entirely — not a
cheaper fetch, none at all. It covers the cascades, the spot and point
maps and the contact-shadow march, because all four are shadows.

Worth it because that cost is **per pixel and per casting light**: the
same product that makes lighting expensive at all (#780 attacks it from
the other side, by shrinking the set of lights a pixel considers). A
ground plane already in shade, backfaces, emissive surfaces and anything
an author knows will never show a shadow are all paying for a sample
they discard.

🔴 **The field existed long before anything read it.** Unticking it in
the Inspector changed nothing, which is worse than the feature being
absent — the UI made a promise the renderer did not keep. Same shape as
the `cast_shadows` checkbox on a point light before #778.
`a_floor_that_receives_no_shadows_has_none` is what keeps it honest, and
it was verified failing: the same 0.0791 with the flag and without it.

Bevy checks two flags before its fetch, one on the mesh and one on
the light (`pbr_functions.wesl`). This is the mesh half. The other half
is `cast_shadows` on `MeshRenderer`: unticked, the instance carries
`INSTANCE_CASTS_NO_SHADOW` and every shadow view leaves it out.

#### What a cube costs, and when it costs nothing

Six faces is the most expensive shadow the engine draws, and
`cast_shadows` defaults to `true`, so the work has to be **avoided**
rather than paid.

**Culled against the camera's frustum, then limited — in that order.**
Limiting first would spend every cube on the nearest lights even when
they are behind the camera, and the one lamp whose shadow anybody can see
would get nothing. The test is the sphere of the light's own `range`, not
its centre: a lamp just off the edge of the screen still shadows pixels
that are on it.

**A cube is redrawn only when something it depends on changed.** The key
is the light's identity, its position, and a hash of every instance in
the frame. Epic measures a cached local shadow map at **0.05 ms against
0.4–0.8 ms invalidated** on a PS5, and a lamp bolted to a wall in a room
where nothing moves should pay the first number.

🔴 That key is **deliberately coarse**: a crate moving across the level
invalidates a lamp that cannot see it. A cube redrawn for nothing costs a
frame's work; a cube *not* redrawn when it should have been is a shadow
frozen in place — silent, and blamed on the light, the material and the
camera long before the thing that skipped the work. Narrowing it means
asking which instances a light's range reaches, which is the cluster
structure (#780) and not this.

⚠️ Two tests render **twice**, because the first frame of a cached cube
is always drawn and a stale cube only appears on the second. Both were
verified to fail against a cache that never invalidates.

**A light past the budget says so**, once per transition rather than per
frame. It keeps lighting the scene without a shadow, which is the right
failure — but an author staring at a lamp with no shadow could not tell
that from a bug.

### The debug views are not in the shader your game runs

`inti_debug.wgsl` is concatenated only by a pipeline that can show a
view. Production concatenates `INTI_DEBUG_STUB`, where
`inti_debug_is_view` returns a literal `false` and the two call sites
fold away.

This is a performance decision, not tidiness. A branch nothing takes is
still code the shader carries: register allocation is worst-case over the
whole entry point, so a cascade sample and a screen-space raymarch parked
behind `if (debug_mode == …)` still raise the VGPR count. VGPR count caps
how many waves stay in flight, and waves in flight is the whole of an
integrated GPU's ability to hide memory latency — which is the budget
this engine is held to.

The debug pipeline is built through a `OnceLock` the first time a view is
selected, so a shipped game never compiles it either. Both variants are
validated by tests, because nothing else compiles the debug one until
somebody opens it.

## Clustering — the froxel grid (#780)

Until this landed, `inti_shade` looped over **every light in the scene
for every pixel on screen**, and a lamp on the other side of the map was
evaluated — falloff, cone, shadow-map sample and all — in every fragment.
The cost was pixels × lights, multiplied, and it was measured as the
frame's largest single term on the OneXFly: `raster + shade` scaled
*worse* than linearly with resolution, because every new pixel paid for
the whole light list again.

The fix is a spatial index. The view frustum is diced into a grid of
cells — "froxels", frustum voxels — and each cell is given the list of
lights whose volume reaches it. A fragment looks up its own cell and
walks that list.

### The grid is not a light structure

Reflection probes, irradiance volumes and decals are bound to a region of
space in exactly the same way, and each cell's record reserves a range
for all five types from the start. It is also the structure virtual
shadow maps (#477) mark pages with, and the one volumetric fog (#731)
integrates through. **It gets built once.** Growing a second grid for
each of those is the failure mode this shape exists to avoid.

### Four passes, and why one of them is a rasterizer

```mermaid
flowchart TD
    Z["z-slice<br/>compute, one thread per light"] --> F["finalize<br/>clamp the draw args"]
    F --> C["count<br/>raster, one fragment per cell-light pair"]
    C --> A["allocate<br/>compute, prefix sum"]
    A --> P["populate<br/>raster, the same source again"]

    style C fill:#5f3a1e,stroke:#be8f4d,color:#fff
    style P fill:#5f3a1e,stroke:#be8f4d,color:#fff
```

The two middle passes are **draws, not dispatches**, and that is the part
most descriptions of clustering get wrong. The grid is WxHxD; the pass
runs on a WxH viewport and draws each (light, slice) pair as a quad
covering the cells that light can reach. One fragment invocation is then
exactly one (cell, light) pair — scheduled by the hardware that exists to
schedule quads. Colour writes are off; the output is storage buffers.

It runs twice because the lists are tightly packed: the counting pass is
what makes the offsets computable, and the offsets are what the populate
pass writes into. 🔴 **Both runs must reach the same verdict for every
pair.** They are the same source compiled twice for that reason — a
disagreement would overflow one cell's run into its neighbour's, and
nothing downstream could detect it.

### Slices are logarithmic

```text
slice = ln(-view_z) * factor.x - factor.y + 1
```

Cells are distributed the way depth precision falls off rather than by
metres: thin near the camera, thick far away. Slice 0 is everything
nearer than `ClusterSettings::first_slice`.

⚠️ **The grid needs a far plane and the camera does not have one.** Kóoch
projects with an infinite reversed-Z frustum (ADR 0002). Bevy reads back
the furthest light the GPU saw and resizes next frame; that is a readback
in the hot path. Here it is a setting — `ClusterSettings::far`, 200 m by
default. A light further out lands in the last slice with everything else
behind it, so that cell holds more lights than it should. Nothing renders
wrong; it just stops saving work out there.

### Directional lights are not in it

They reach every cell, so a cell listing them would say nothing. They are
the **leading entries** of the light buffer and the shader walks them
linearly — which is why `ExtractedLights::directional_count` is a prefix
and not a subset.

### Seeing what a pixel pays — `Lights per pixel` (#817)

Clustering makes cost a property of **where the pixel is**. That is the
whole point of the grid, and it is also why no pass timing can explain a
slow frame any more: `raster + shade` is one number for the screen, and
on the OneXFly it grew from 5.27 ms to 34.92 ms between a still camera
and a moving one without saying which pixels did it.

The debug view paints the count each fragment actually walks, read at
the point where it is paid — the same `point_count + spot_count` that
bounds the loop in `inti_clustered_lights`, plus the directional lights,
which the grid does not cluster because they reach every cell.

| colour | meaning |
|---|---|
| black | no light reaches this pixel at all |
| blue | few |
| green | half the top of scale |
| red | the top of scale, or more |

**The top of scale is a control, not a constant.** It is the one number
that decides whether the picture says anything: at 16 a hundred-light
stress scene is flat red, and the same frame at 40 separates into
froxels. Raise it until the image stops being flat — that value is
roughly what the busiest froxel carries. It rides in the frame uniform
(`LightsHot`), so moving it costs no recompile.

Fixed *during* a comparison, though: two screenshots taken at different
tops mean nothing next to each other.

🔴 **A whole screen at full red means the frame is not clustering.**
`inti.clustered == 0` evaluates every light for every pixel, which is
what the frame cost before #780 and what a path with no camera matrices
still does. The view does not special-case it, because a scene that
quietly stopped clustering should look alarming.

### A light in the cell is not a light on the pixel (#835)

The cell is **conservative by design**: `cluster_raster.wgsl` accepts any
light whose bounding sphere touches the cell's AABB, because a cell that
excluded a light reaching one of its pixels would drop light from the
image. A cell is also much larger than a pixel — at 1080p the default
grid is 17x9x24, so one cell covers roughly 113x120 pixels and a slab of
depth besides.

Both of those are correct, and together they mean a fragment's list
contains lights that do not reach *it*. Measured in #820: the busiest
cell carries ~40 lights where ~14 reach the pixel.

So the shading loop asks a second time, at the pixel, where the answer
is already in a register:

```wgsl
let reach = max(max(s.irradiance.x, s.irradiance.y), s.irradiance.z) * n_dot_l;
if (reach <= 0.0) {
    return vec3<f32>(0.0);
}
```

🔴 **Zero here is exact, not small.** `inti_distance_attenuation` windows
with `saturate(1.0 - factor * factor)`, which reaches zero *at* the range
rather than approaching it — the same property that makes the editor's
wire sphere the truth about where a light stops. So the cut returns the
value the rest of the function would have computed: both BRDF layers, the
shadow cube and the contact march, all multiplied by an irradiance of
zero. No pixel changes, which is what `tests/light_reach.rs` pins
byte-for-byte.

What it removes is the work in between, and that work is not small: at
the 16 contact-shadow steps that were then the default, the ~26 unreachable lights in a
busy cell were spending 416 depth taps per pixel to produce nothing.

⚠️ This is **not** a fix for the cell being loose. The cell is supposed
to be loose. Tightening the grid — more slices, smaller tiles — trades
against the cost of building it, and the measurement that would justify
it is a different one.

A cut at a *threshold* rather than at zero is the next question, and it
is a different kind of change: visible, tunable, and needing its own
measurement. That is what the section below is.

### ❌ What does not work: cutting the list by count (#826)

Recorded because it is the obvious next idea and it is wrong.

If a cell carries ~40 lights and ~14 reach the pixel, sampling *k* of
them stochastically and weighting the result looks like the standard
answer — RIS, in the shape ReSTIR made famous. It was built, measured and
removed, and 1139 lines went with it.

**It is incompatible with the grid's continuity property.** A light joins
a cell exactly when its contribution reaches zero, which is what makes
the boundary between two cells invisible. Choose *k* of *n* per froxel
and the froxel becomes visible: neighbouring cells pick different subsets
of the same lights, and the picture breaks into flickering blocks the
size of a cell — 75×80 px at 1080p, repainted every frame.

The histogram says the same thing arithmetically. Over a hundred-light
scene:

| lights kept | share of the froxel's irradiance |
|---|---|
| top 2 | 60.8 % |
| top 6 | 95 % |
| top 8 | 93 % *of the worst froxel* |

**There is no small *k*.** Getting to 95 % takes six of the fourteen that
reach the pixel, and the two the ordering drops are exactly the ones a
neighbouring cell keeps.

⚠️ A related hypothesis died with it: that the workgroup memory the
sampler used was costing occupancy. Removing it freed 9.88 KB of LDS and
moved a settled handheld frame from 40.7 ms to 40.5 — inside the noise.
**The shading dispatch is not misconfigured. It is doing real work.**

The direction that survives is not fewer lights, it is cheaper lights —
which is the section below — and a smaller reach per light (#835 above).

### What each light costs — `specular_floor` (#821)

Clustering bounds *how many* lights a pixel walks. It cannot make any of
them cheaper, and every one of them pays the full model: GGX `D`,
height-correlated Smith `V`, Schlick `F`, the multiscatter fit, and the
representative point when the light has a radius. With ~15 lights
reaching a pixel, that is fifteen of those.

A light whose irradiance at a point is a fraction of the frame's
exposure leaves a highlight nobody can see, and pays the expensive half
to produce it. `SpecularFloor` is the irradiance below which it shades
**diffuse only**:

```sh
KOOCH_SPECULAR_FLOOR=2000 ./your-game
```

**0.0 is the default and keeps every light on the full model**, so a
project that never sets it renders exactly as before.

⚠️ Fresnel is substituted at normal incidence rather than dropped. `f`
weights the diffuse layer — `diffuse = (1 - f) · …` — so a skipped
specular that also skipped `f` would *brighten* the surface. A missing
highlight is invisible; an over-lit dielectric is not.

🔴 **The editor cannot measure this and the environment variable is not
a convenience.** On a desktop GPU the whole raster pass is 0.12 ms and
switching every specular layer off moves it by 0.001 ms — there is no
bottleneck there to remove. The frame this exists for is a game on the
handheld, launched over SSH, with no editor in the process. A knob that
lives only in a panel cannot be swept on the machine whose numbers
decide anything, which is the same lesson `KOOCH_CLUSTERING` already
carried.

### Turning it off

`KOOCH_CLUSTERING=off`, or `ClusterSettings { enabled: false, .. }` in
`Resources`. The image is identical and the cost is the linear walk this
replaced. It exists to be the A/B: same camera, same scene, one capture
each, is the only honest way to say what the grid bought.

## What a page pool would hold — the census (#866)

Before there is a page pool there is a number, and #866 says so:
*"the first task in this issue is a measurement, not an allocation"*.
`cargo run --example measure_shadow_pages -- <scene>` is that
measurement. It walks the froxel grid, marks every page each cell would
need from each light that reaches it, and prints what the distinct pages
would cost.

```bash
cargo run --example measure_shadow_pages --features lighting -- \
    ../roll-a-ball/assets/scenes/many_lights.scene
```

The walk lives in `kooch_render::shadow::pages` and runs on the CPU on
purpose. The marking pass it models runs on the GPU (#477, below); this
walk only counts, so it needs no device and can be a test.
It also becomes the **oracle** that pass is checked against, the position
`ClusterGrid::z_slice` already holds against `cluster_z_slice` in WGSL.

### The configuration it measures, and where it comes from

Read off [the UE 5.8 Virtual Shadow Maps
documentation](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine)
directly, not quoted from this project's own issues:

| | Unreal | in `pages.rs` |
|---|---|---|
| virtual resolution | *"16k x 16k pixels"* | `PageConfig::virtual_size` |
| page | *"tiles (or Pages) that are 128x128 each"* | `PageConfig::page` |
| level selection | *"appropriate mip levels are picked by projecting the size of the screen pixels into shadow map space"* | `level_for` |
| spot | *"a single 16k VSM with a mip chain rather than clipmaps"* | `CensusKind::Spot` |
| point | *"a cube map of 16k VSMs, one for each face"* | `CensusKind::Point` |
| directional | *"clipmap levels 6 through 22"*, finest 64 cm from the camera, broadest ~40 km, every level at full 16k | `ClipmapConfig::default` |
| **marking** | ***"depth buffer analysis is used as the primary method of marking pages that are needed to render"*** | `CensusFrame::surfaces` |
| **the budget** | `r.Shadow.Virtual.MaxPhysicalPages`, **4096** by default; 6144 for open worlds; 8192 thrashes | `POOL_PAGES` |

🔴 **The pool is one budget for the whole scene** — every light, the sun
included, allocates out of it — and overflow is not graceful: Epic's
page-pool overflow shows as checkerboard corruption or missing shadows.
At `Depth32Float` those 4096 pages are **256 MiB**, which is *more* than
this engine's 152 MiB of fixed allocations. The pool is not inherently
smaller. It is **adaptive**, and that is a different property.

### What it measured, 2026-08-20

`many_lights.scene` at 1280x720 — a hundred point lights, a sun, a floor
and sixteen Suzannes — in exactly that configuration. The run reports two
walks of the same grid: **volume** marks every cell of the frustum,
**surfaces** marks only the cells a mesh passes through.

| | cells | volume | surfaces | MiB | saved |
|---|---|---|---|---|---|
| the sun | 131 | 15 770 | **118** | 7.4 | **133.6x** |
| a hundred local lights | 131 | 8 386 | 6 798 | 424.9 | 1.2x |
| everything | 131 | 24 156 | 6 916 | 432.2 | 3.5x |
| the screen's floor — one texel per pixel, perfectly packed | — | — | 57 | 3.6 | |
| today's fixed allocations, for five casting lights | — | — | — | 152.0 | |
| Unreal's default pool | — | — | 4 096 | 256.0 | |
| Unreal's open-world pool | — | — | 6 144 | 384.0 | |

🔴 **The marking input is the decision, and the sun is where it shows.**
Marked from froxel volumes the sun's clipmap residents 15 770 pages —
277x the theoretical floor. Marked from the cells that actually contain
geometry it residents **118**, about *twice* that floor. A froxel is a
box of mostly empty air, and a page allocated for air is a page no
shadow ever reads. Epic says the same thing in one sentence: *"depth
buffer analysis is used as the primary method of marking pages"*.

So #866's own opening move — *read it off the froxel grid that already
runs* — is what the measurement refutes. The froxel grid answers *which
lights reach which region of space*, which is the right input for
**shading** and the wrong one for **page allocation**.

Two further sweeps are kept in the run because both were predictions
about the volume walk and both **refuted** the mechanism they tested,
which is what leaves that walk's count standing as an area rather than
an artefact of how the grid is diced: 32x thinner slices moved it 31 %,
and over a 20x range of cell counts it moved 25 % — while the surface
filter moves it 133x.

🔴 **Neither page size nor virtual size is the decision.** Across
64/128/256-texel pages the bill is flat within 2 % — 424 to 432 MiB —
because a smaller page is simply more pages. Across 4k/8k/16k virtual
maps residency is *identical* (6 916 pages each time), because the
virtual size is only the chain's ceiling and the level chosen for a cell
is the one whose texels match the screen.

### What it says about the engine as it stands

🎯 **For the content that ships today — five casting lights — the pool
is 14.1 MiB against 152.** Eleven times less, same image. That is the
whole promise of *memory that follows the screen instead of the sum of
every light type's worst case*, and it holds.

⚠️ **But local lights barely benefit from better marking: 1.2x.** A point
light's `range` already bounds it to the cells near geometry, so there
is little air left to stop paying for. A hundred casting local lights
cost **424.9 MiB** — 6 916 pages, which is **past Epic's open-world
recommendation of 6 144 and into the band they say thrashes**. That the
census lands there is the best evidence its magnitude is right; it is
also the answer. The pool replaces a cap of *four slots* with a cap of
*memory*, and on a handheld that is still a cap. **The next lever is the
density target, not the marking.**

### What the census does not model

- **Coarse pages.** Epic marks some low-resolution pages unconditionally
  *"to ensure that at least low-resolution shadow data is available"* for
  systems that sample at arbitrary locations — volumetric fog above all,
  which is #731 here. That is an additive constant this walk omits.
- **Occlusion.** A cell with geometry is an upper bound on a cell with
  *visible* geometry: a cell behind a wall still marks. The real
  depth-driven pass sits between the surfaces column and the floor.
- **Off-screen casters.** The walk covers the camera's frustum, so it
  counts what has to be *marked*. Geometry off-screen still has to
  *rasterise* into those pages; marking and casting are separate
  questions and only the first is measured.
- **Invalidation.** Epic's rules are harsh — *"any light movement or
  rotation will invalidate all cached pages"*, and moving geometry
  invalidates the pages its bounds overlap from the light's view — and
  none of that is a residency question, so none of it is here.

### The marking pass, on the GPU

The census is a model. `KOOCH_PAGE_MARKING=1` runs the thing it models:
one compute dispatch over the depth buffer, in
`kooch_render::shadow::pages::mark` and `page_mark.wgsl`.

**Where the controls are.** The pass runs whenever the virtual pages do: the `virtual_shadows`
project setting, or `KOOCH_PAGE_MARKING=1` to force it on top of whatever the project says, for a
comparison on a handheld over SSH against a build nobody wants to make twice. What it found reads
in *Performance → Shadow pages*: pages, MiB, and what share of Unreal's 4096-page pool that is.

```bash
KOOCH_PAGE_MARKING=1 kooch_editor
```

🔴 **The count is for EVERY light the grid holds**, not the handful with
a shadow slot today — and that is the measurement rather than an
oversight. A virtual shadow map exists *for many lights*; the Chalmers
paper is titled *"Efficient Virtual Shadow Maps for Many Lights"*.
Counting only the four that fit today's cube slots would be measuring
the cap the feature is meant to remove.

⚠️ **The resolution is part of the reading, not context around it.** The
editor renders two views at two sizes, so the panel shows two different
numbers a frame apart, and a page count without its resolution is not a
number — this project has already had to retract a table that mixed
1080p with 720p.

🎯 **The cross-check that the light side is right**: pairs divided by
samples is the grid's own lights-per-pixel. Measured in the editor on
`many_lights.scene`, 993 608 pairs over 51 180 samples is **19.4 lights
per sample**, against the ~20 per cell the froxel grid reports for
itself.

It also logs `shadow pages marked` with the same numbers whenever the
count changes — on change and not per frame, for the same reason the
point-shadow warning is a flag rather than a count.

🔴 **The depth says WHERE a surface is; the froxel grid says WHICH lights
reach it, and neither is sufficient.** Marking from the grid's cells
alone claims pages for ground no surface occupies — 133x, measured
above. Marking from depth alone would walk every light per pixel, which
is the loop the grid exists to remove. Epic states the first half and
the Chalmers papers the second.

🔴 **One sample per pixel, always.** While the pass was only an instrument a
coarser rate traded accuracy for threads; now it decides which pages
**exist**, and one sample in sixteen is fifteen pixels whose shadow was
never rasterised.

### Seeing it — *Virtual shadow page tiles*

The count says how many; the debug view says **where**. Pick *Virtual shadow
page tiles* in the viewport's debug view selector and it colours every pixel
by the shadow page it reads:

- **Hue is the level** — where the frame spends detail. A band of colour
  is a level boundary.
- **Brightness is the page identity**, hashed, so neighbouring pages
  differ and the tiling is visible. A page covering a quarter of the
  screen is a page too coarse for it; a mosaic too fine to resolve is
  detail nobody sees.

The **sun's** page wins where there is a sun. A pixel is lit by many
lights, and painting the last one walked would make the view depend on
the light list's order.

🔴 **It paints the view's FINAL colour target, not the radiance one**,
and that is two problems solved at once. The radiance target lives
inside the R64 stage where this pass cannot reach it; the final one is
`Rgba8Unorm` at the view's **output** size and already tonemapped, so
the palette needs no exposure divided out of it and nothing downstream
can overwrite it.

⚠️ **The depth buffer is at the RENDER size and the target at the OUTPUT
size**, and they differ whenever `render_scale` is below 100. One thread
then owns a block of output pixels rather than one, and it fills the
whole block — writing a single pixel would leave a grid of dots over an
unpainted frame.

🔴 **The paint is an instrument, not a feature.** Nothing reads what it
writes, and it is off unless the debug view asks for it — a measurement
that runs whether or not anyone wanted it is a cost nobody attributed.
The count's job is to disagree
with the census: every arithmetic decision in the shader has a twin in
`pages.rs`, and if the two counts diverge, one of them is wrong.

⚠️ They are not expected to match exactly. The census marks per **froxel
cell** and the pass marks per **pixel**, so the pass is the finer
instrument and the census the cheaper one. What would be a finding is a
divergence too large to explain by that — an order of magnitude, or a
count that moves the wrong way when the scene changes.

### How fine a page has to be — `shadow_density` (#929)

The census found exactly one knob that moves the bill, and it is not page
size or virtual size. It is **how many shadow texels a screen pixel is
allowed to ask for**.

The level chosen for a page is a `log2`, so the setting is a power of two
or it lies about what it did: a coarser texel is a level coarser in
**both** axes, and half the density is a **quarter** of the pages.

| `shadow_density` | Texel per pixel | Pages |
|---|---|---|
| 100 | one | the measurement |
| 50 | half | a quarter |
| 25 | a quarter | a sixteenth |

⚠️ Below 100 a shadow's edge is softer than the surface it falls on,
which reads as blur rather than as a lower setting. 50 is where it starts
to show.

## The page pool and its table (#866)

Marking answers *which pages this frame needs*. The pool answers *where
each of them lives* — and the two run in the **same dispatch**.

### The allocation is free because marking already did the hard part

`mark_bit` returns whether the calling thread is the one that flipped a
page's bit from 0 to 1. That is a **unique** thread per page, established
by an `atomicOr` that had to happen anyway. Claiming a physical slot
there is one `atomicAdd` on a rare branch: no second pass, and nothing
walks the virtual space.

The alternative — sweep the mark bitmap afterwards and allocate what is
set — is a dispatch over the *virtual* space. See the next section for
how large that is.

### 🔴 The table is FLAT, and the number that used to forbid it is dead

The lookup runs **per pixel per light** in the shading pass, and prior
art is unanimous that it must be one indexed read: Chalmers (*"quite
fast because they only require a single texture lookup"*), Stephano's
sparse VSM (`pageTable[ivec2(floor(uv * numPagesXY))]`), UE 5.8
(`CalcPageOffset` is flat arithmetic over 21 845 entries per map). The
first table here hashed instead — open addressing with tombstones —
and the measurement that killed it, on `many_lights` at 1096 frames:
**shading 10.4 ms against 0.884 ms for the entire shadow track**, on a
walk of up to 5 chain levels × up to 32 probes, per pixel per light.

The hash had existed for a real reason. With 128-texel pages over a
16384 virtual map, a mip chain per cube face and a 17-level clipmap,
one light addressed **278 528** pages; a hundred lights and a sun,
**28 409 856** — a flat `u32` table was **108 MiB, 42 % of the pool it
would index**, describing pages that are 99.99 % empty. Two decisions
shrank the space by a factor of ~58 and made flat affordable:

- **`LOCAL_MAX_TEXELS` caps a lamp's chain** three levels below the
  sun's — a factor of 64 in the pages one lamp can address, and the
  texel it gives up at four metres is two millimetres.
- **The address space stops *paying* for the capped levels.** A lamp's
  chain is addressed from `local_level_floor` up, so its stride is
  **2 046 pages instead of 131 070**, and the sun's clipmap sits at the
  tail of the view's span. 101 lights and a sun now address ~485 000
  pages — a few MiB of table at `PAGE_READ` + `PAGE_WORK` words per entry.

This is Epic's own shape: UE5 stays flat by never handing a distant
light a full virtual space (`VSM_MAX_SINGLE_PAGE_SHADOW_MAPS` is 8192
maps of *one* entry each).

### The entry index IS the page id

- **The first word is `slot + 1`,** so `PAGE_ABSENT` is 0 and an empty
  table is a zeroed buffer. Eviction stores 0 — **no tombstones**,
  because nothing probes past an entry any more, and the sweep pass
  that kept the hash's holes in check is deleted outright.
- **The insert is a plain store,** not a compare-exchange: only the
  thread that flipped a page's mark bit inserts, and marking already
  guaranteed there is exactly one.
- **Light slots are padded** (`padded_lights`, steps of 64) so adding a
  light does not shift the sun's region or the next view's base — the
  layout, and every resident page with it, survives scene edits until
  the count crosses a step.
- **The reader is one load per level tried.** The sun's walk starts at
  its containment level and typically resolves on the first; a lamp's
  starts at the floor and has at most five levels to try, each a
  single indexed load where the hash paid a probe run.

- **The table is two buffers** (#1579), split by which pass touches a
  word: `PAGE_READ` (slot, content stamp, level jump) for the shading,
  `PAGE_WORK` (frame asked, listing, frame born) for the page passes.
  One cell of six words made the widest binding six words per page, and
  the binding limit is what capped the shadowed light count; split, the
  widest is three and twice the lights fit.

`page_table.wgsl` holds the id arithmetic and the atlas layout, and is
concatenated into every pass that touches the table, so the writer and
the reader cannot drift apart.

### Overflow has a name here because it has none on screen

`PoolCounts::overflow` counts pages the frame needed and the pool could
not seat. They render unshadowed. Epic's own pool overflow shows up as
checkerboard corruption or missing shadows — a failure nobody recognises
by sight — so the panel names it instead.

The panel also cross-checks `claims` against `resident`. Both count the
same 0→1 transitions by two different mechanisms, and a disagreement
means one of them is broken.

### The camera is part of the key, and the pool is sliced

One editor frame draws the same world from two cameras. A clipmap is
centred on **its** camera, so the same world position is a different page
in each — and a table keyed without the camera hands the second one the
pages the first marked. The measured symptom was exact: shadows in one
viewport and none in the other.

So a page id carries the camera above everything else:

```text
page = view * view_span + light * stride + <chain offset>
```

which is UE5's `VirtualShadowMapId` written as a multiply instead of a
table per id — and with a flat table the multiply is the address.

Three things follow, and none of them is optional:

- **The table is aged by a pass, not wiped by `clear_buffer`.**
  `age_view` walks only this camera's contiguous run of entries and
  evicts what went unrequested past `max_age`. It has to be per camera
  because the raster is **fused with the shading** — a camera samples
  an atlas a frame old, so wiping the whole table at the top of a frame
  leaves whichever camera marks second reading what the first just
  erased.
- **The pool is sliced, not shared,** and the atlas is an **array with a
  layer per camera**. A layer is an attachment a camera clears on its
  own; the alternatives — a scissor, a stencil, a clearing draw — all
  partition one surface and all of them are a rule somebody has to keep.
  The budget does not multiply: a layer is `pages / views` rounded up to
  a square, so two viewports cost what one did.
- **The uniform has a slice per camera.** `Queue::write_buffer` is not
  ordered against the encoder, so writing one range twice in a frame
  hands *both* passes the second value — the engine shipped that bug once
  already. A camera writing its own range cannot be overwritten.

### The seating plan — who gets a slot under pressure (#942)

Both of the gaps this section used to list are closed: pages persist
across frames (see *Cached pages are effectively free* below), and
allocation is no longer first-come. What replaced first-come is worth
stating precisely, because the failure it ended was measured: **7 674
pages wanted against a 1 024-page slice**, a steady state of `1022
reused · 0 new · 0 evicted`, and 6 652 requests starving *forever* —
whoever claimed a slot first kept it, because a resident page is
re-marked every frame and never ages. Moving the camera produced
requests that never landed; the shadows visibly lagged the view.

Three dispatches at the tail of the marking pass, in an order that IS
the algorithm:

| Pass | Threads | What it decides |
|---|---|---|
| `plan_view` | one | prefix-sums the frame's demand histogram against the slice's budget: the **cutoff rank**, the quota within it, and the spare the cache may keep |
| `preempt_view` | one per table entry | evicts every resident the plan did not fund — and lets residents of the cutoff rank take the quota **before** any newcomer, so a page with content beats one without |
| `adopt_view` | one per table entry | seats every marked page the plan funded; what is past the cutoff is **denied and counted** |

The rank is the level, coarsest first: the sun's clipmap (ranks
`0..17`) ahead of every local light, and within any chain the coarse
levels ahead of the fine — so under pressure a consumer loses its
finest detail before it loses coverage, and the sun (the one consumer
every frame has) never loses to a lamp. The demand histogram is
recorded where the mark bit is won, which makes the plan one 32-bucket
loop rather than a sort.

Two consequences the counters pin:

- **The arithmetic closes.** The plan funds exactly `slice` seats and
  the preemption frees everything unfunded, so `page_alloc` never
  misses: `overflow` stays zero and every shortfall is a *denial* with
  a rank on it — the panel says what was sacrificed, not just how much.
- **A move reseats in one frame.** Stale pages stop being marked, the
  plan stops funding them, and `preempt_view` hands their seats to the
  new view the same frame — not `max_age` frames later.

What #942 does **not** do is make 7 674 fit into 1 024 — that is the
next section's job.

### The resolution bias — making the demand fit (#943)

When the plan reports pressure, a persistent per-view bias walks the
marking coarser, one level per frame: the LOCAL lights pay first (up to
four levels), the sun only when they have nothing left to give (up to
two). Each level quarters that party's page demand, and the readers
need no change at all — both walk their chains from the fine end and
take the first resident page, so a coarser marking is simply what they
find. UE5 runs the same loop as its page-pool-overflow bias; Olsson
caps every light by projected area (Eq. 1) for the same reason: when
demand cannot fit, serve *everyone* coarser rather than turn 87 % of
the requests away.

Unwinding is two-tracked, and the asymmetry is the hysteresis. Where
the arithmetic can *prove* a finer marking fits (slack ≥ 3× the
party's demand), the bias steps down immediately. Where it cannot —
coarse clipmap levels do not quadruple, so the ×4 estimate over-blocks
— it **tries** a step once 16 quiet frames of patience run out, and the
ordinary raise reverts a failed trial the next frame. The still-resident
coarser pages catch the readers meanwhile, so a failed trial costs one
frame of fallback, not one of missing shadow. The panel prints the
standing bias; one that sits high is the pool saying it is too small
for the scene.

### The classic pass under the pages — a token, not a tenant (#945)

With `virtual_shadows` on, every reader branches to the pages: the
cascade draws are gated, the spot and cube lists are empty. What
remained was the *memory* — 64 MiB of atlas and 6 per cube, standing
for a reader that never comes. They cannot go to zero (the shading's
bind group needs live views, and wgpu refuses a zero-layer texture), so
`classic_shadow_alloc` — pure, tested — sizes them to a token: the
atlas at its clamp floor, one sixteen-texel cube, under half a
megabyte. The release key is the whole allocation tuple rather than a
bare texel count, so an author whose cascades already sat at the floor
still swaps on toggle; the resize-release door that already existed
does the swap in both directions.

### The distant tier — a shadow nobody can resolve gets one page (#944, #1009)

Before the bias has to price anything, the demand is shrunk at the
source: a local light whose **whole range** projects under
`shadow_min_pixels` of radius on screen (8 by default, 0 leaves only the
derived test) becomes **distant** — it casts from ONE page per cube face
instead of a six-face mip chain. It keeps a shadow, coarse, and gets the
chain back the frame the camera comes close enough to flip the
comparison. The test errs toward the chain: it measures the range
sphere, not the lit part of it, and the sun is never demoted because it
has no radius. Epic prunes the same way (`PruneLightGridCS`) before
anything marks; here it is one comparison inside a loop that already
holds every operand. The panel counts the pairs the distant tier serves.

## Rasterising into the pages — the depth raster (#866)

Four passes, and their shape *is* the feature.

| Pass | Threads | What it produces |
|---|---|---|
| **Cull** | per clipmap level for the sun; ONE hierarchical set of dispatches for every lamp (#939) | which meshlets survive — at that level's texel density for the sun, at a perspective error metric from each light's own position for lamps |
| **Compact** | one per table entry | the resident pages, dense and bucketed by level — the sun's clipmap levels first, then one bucket per lamp slot |
| **Expand** | pages × survivors, dispatched indirectly | `(page, meshlet)` pairs |
| **Draw** | one `draw_indirect` over every pair | depth in the atlas |

### One hierarchical cull for every lamp (#939)

A lamp does **not** borrow the sun's survivor lists. Those are LODs
picked for orthographic boxes centred on the *camera*: borrowed, a close
lamp's casters fell outside the fine levels' box and its shadow vanished
as the light approached, while a coarse bucket handed root meshlets and
drew a sphere's shadow as a faceted lump.

What replaced the borrowing is Olsson et al. 2014 (§3.4/§5.2) adapted to
the meshlet pool — four dispatches shared by **all** lamps, once per
frame (a lamp's cull is view-independent, so the editor's second camera
reuses the first one's survivors):

1. **Pairs** — light sphere against instance bounds sphere, over
   `lights × instances`. The hierarchy: instances a light cannot reach
   never enter the meshlet domain.
2. **Args** — sizes the meshlet-domain dispatches from the GPU-side
   pair count.
3. **Error** — the group-coherent LOD reduction (#465), every lamp at
   once: the arena is indexed `[slot × group_capacity + group]`, so
   sibling meshlets of one lamp still converge one slot and casters
   never tear at LOD seams.
4. **Cull** — group-coherent cut + range + backface cone, perspective
   error measured from the light's position. Survivors land in fixed
   per-lamp slices of one shared arena (`LAMP_SURVIVORS` each, counts
   written uncapped so overflow is a number, not a silence), and the
   counts land directly in the raster's `visible_counts` — no copy, no
   per-lamp bind group, no CPU loop.

One survivor list serves all six faces and every chain level of a lamp
because a perspective error metric already scales with distance. The cap
is `LAMP_CULLS = 256`; its honest ceiling is the group-error arena,
`LAMP_CULLS × group_capacity × 4 B`. Slots are buffer order — ranking
casting lights (the classic path's `assign_point_slots`) is #939's named
follow-up.

### The page filter is a configurable box (#941)

The readers filter by hand — a page's neighbour texel can belong to
another level or another light, so no hardware sampler applies — and
the footprint is the author's: `shadow_softness` in `RenderSettings`
is a box width in shadow texels. `1` is comparison-bilinear, bit for
bit the cube path's hardware look; wider widths are the Castano-class
box with `frac`-clipped 1D edge weights, positioned with sub-texel
precision, costing `(width + 1)²` loads **per light per pixel** — which
is why the default stops at 3 (16 taps) and the widest choice is
labelled with its bill. No blocker search: the penumbra is uniform, not
contact-hardening.

### The receiver bound — removed (#940)

Olsson §4's PMCD variant rejected a lamp caster whose nearest point lay
beyond a page's furthest recorded receiver. It is gone, and so is the
sun's twin. The record only covered the receivers that marked **that**
level, while the reader climbs to coarser ones — so a receiver that
climbed met a bound written by others and lost the caster it needed,
and the page shaded lit. It saved 7 % of the sun's pairs; making it
correct meant seventeen atomics per sample instead of one. Its table
word now holds the reader's level jump (`PAGE_LOD`).

### Cached pages are effectively free (#477/#866)

The pool always persisted its *slots*; since this change it keeps the
*content*. Every table entry carries a **content stamp** — the
generation its atlas depth was drawn under — and the compaction skips
any resident page whose stamp still matches: not listed, not expanded,
not drawn. The whole-layer depth clear is gone; the pass loads the
layer and wipes only the dirty pages' rects with one quad each.

Three things turn a generation over, and nothing else redraws a page:

| Source | Granularity |
|---|---|
| The sun's snapped centre stepping, its direction, or the eye moving **along** its axis (the depth origin rides the eye) | per clipmap level |
| A lamp's position, direction, range, kind or cone changing | per lamp — UE5 invalidates the same way |
| A caster moving — its old **and** new bounds arrive as spheres and `cs_invalidate` zeroes the stamps of every page they reach | per page for the sun; per lamp for local lights (the #866 refinement is per cell) |

A moved-caster list past its buffer, or a pair-list overflow observed
by the panel's readback, bumps a scene generation folded into every
stamp: everything redraws once, which is coarse and never stale. The
panel prints `rastered · cached ·` side by side — UE5's rule of thumb
is dirty under 5% of residents in a typical frame.

### One render pass for the whole clipmap

The atlas is a single depth attachment and every page is a sub-rect of
it. `page_clip` places a page's own clip space inside its rect, so 1681
pages are **one** `begin_render_pass` and **one** `draw_indirect` rather
than 1681 of each. The hardware depth test does winner-takes-all exactly
as it does for a cascade.

🔴 **That is why this pipeline has a fragment shader where
`shadow_depth.wgsl` has none.** A triangle wider than its page keeps
rasterising past the rect and into the neighbouring page, which belongs
to another level — a caster would appear in a shadow map it was never
meant to be in, at the wrong scale, and nothing about the result would
say why. A scissor would fix it and cannot: scissor is pass state and the
page changes per instance. So the fragment shader `discard`s outside the
rect, and the cost is early-Z. That is the price of one pass instead of
one per page.

### The pair list is the whole trick

A shadow page is a 128-texel view of the world and a scene has thousands
of meshlets. Rasterising every meshlet into every page is the cost
virtual shadow maps exist to avoid; rasterising a meshlet once, into the
pages it actually touches, is what makes 1681 pages affordable. The
expansion is where *actually touches* is decided, and it is one sphere
against one box.

The pair carries the cull's own packed `(instance << 16 | meshlet)`, so
it is self-describing — the draw never learns which level produced it,
which is what lets every level share one indirect draw.

### What it costs

The pool defaults to **2048 pages = 128 MiB**, half of Epic's 4096, and
the comparison that decided it is this engine's own: **152 MiB of fixed
shadow allocations stand today for four casting lights.** The pool is
less than that, adapts to the frame, and caps by memory rather than by a
count of slots. `shadow_pool_pages` sets it per project;
`KOOCH_SHADOW_POOL_PAGES` overrides it from the environment.

## Sampling a page — where the shadow finally appears (#477)

`inti_shadow` takes one branch: if the page uniform's sun flag is set,
the sun's shadow comes from the pool and the cascades are not consulted
at all.

🔴 **It replaces the cascades rather than blending with them.** Two
techniques over one surface disagree at their own boundaries, and the
disagreement reads as a seam that belongs to neither.

### It walks levels instead of recomputing which one was marked

The marking pass chose a level from the screen's pixel density, which
needs the camera's focal length and the render size. Reproducing that
arithmetic in the shading pass would be a **third** copy of it, free to
drift by a rounding step — and a level off by one is a lookup that
*misses*, which reads as a shadow that disappears rather than as a
shadow at the wrong scale.

So the reader starts at the coarsest level that could contain the point
and walks outward, taking the first resident page. **Any** resident page
containing the point holds correct depth, whatever level marked it: the
stored value is a distance along the sun's axis and does not depend on
how finely the page was diced. Typically the first level tried hits,
and each try is one indexed load.

That walk is also what absorbs the frame of latency below.

"Could contain" is decided by the point's **3D distance to the camera**,
the way Timberdoodle picks a clip (#2141). The marking, the reader and
the debug view all call `sun_reach`. The earlier rule measured the
offset in the sun's plane. With a high camera and a low sun, that rule
covered a patch of ground shifted along the light, and the patch slid
as the light turned. A distance covers a sphere around the camera,
whatever the sun does. Past the last level, a point reads lit.

### ⚠️ The pages sampled this frame were filled the previous one

The raster and the shading here are **one fused fragment shader**, so
there is no depth buffer to mark from until shading is over. Marking and
the page raster therefore run at the end of the frame, and what the next
frame samples is what this one left.

The failure mode is the right one: a page that appears suddenly — a fast
camera turn, an object entering frame — is **lit** for one frame rather
than wrong. `inti_page_shadow` returns lit when no page in the chain is
resident, because a point nobody marked is a point the frame never
looked at, and guessing dark there would put shadow where no data exists.

### The filter is clamped inside the page, and that is not optional

Taps are `textureLoad`, never a sampler. A hardware filter has no way to
be told where a page ends, and the texels past that border belong to
another clipmap level: not a softer edge, **a shadow from somewhere
else**. The 2×2 taps are clamped to the page's own rect.

That is also why the atlas is `Depth32Float` read as a plain texture
rather than through the comparison sampler the cascades use.

### 🔴 A setting only exists if the frame can reach it

`virtual_shadows` shipped **inert**, and the way it was found is worth
more than the fix.

The frame read the author's asset — `resources.get::<RenderSettings>()`
— and took a fallback when it was absent. `RenderSettings` is **never**
inserted as a `Resources` value: `apply` publishes derived structs like
`ShadowSettings` instead. So the lookup returned `None` in every build,
the fallback turned the pages off, and the environment override sat
behind an early return that fired first.

It compiled, it ran, it logged nothing, and it never rendered a page.

What caught it was a profile: two handheld captures, one with the pages
forced on and one without, came back **identical scope for scope** —
`Device::create_bind_group` at 55.0 calls a frame in both. Seventeen
clipmap culls cannot cost nothing.

Two tests stand where it was. One checks that the field arrives; the
other, `the_frame_never_asks_for_render_settings`, walks the crate's
source and fails on any `get::<RenderSettings>` outside the settings
module — the bug's **class**, because the behavioural test only covers
the field somebody remembered.

### Where the settings live

Everything that was a panel diagnostic in #866 is now a project setting,
in a `Shadows: virtual pages` group beside `Shadows: sun cascades` and
`Shadows: contact` — one run per technique, adjacent, so what belongs to
which is never in doubt.

| Setting | What it decides |
|---|---|
| `virtual_shadows` | pages instead of cascades. **On by default** |
| `shadow_density` | texels per screen pixel, as a percentage (50 by default); the page count falls with its square |
| `shadow_pool_pages` | the memory budget: 1024, 2048 (default), 4096 or 6144 pages, 64 KiB each |
| `shadow_softness` | the page filter's box width in texels (3 by default); see *The page filter is a configurable box* |
| `shadow_penumbra_reach` | the widest page penumbra in metres (0.5 by default, 0 = off): sharp at the contact, wider with the gap to the occluder, for the sun and every lamp with a `radius` (#2124) |
| `shadow_min_pixels` | the distant tier's threshold, in screen pixels (8 by default) |
| `shadow_normal_offset` | the lookup's step along the normal, as Unreal's `NormalBias`: thousandths of the camera distance × `tan(fov/2)` (0.5). No depth bias: the receiver-plane gradient is always on |
| `shadow_page_march` | march the atlas instead of one PCF lookup (off) |
| `shadow_page_geometry` | expand from the geometry, one thread per surviving meshlet, instead of pages × survivors (on, #1022) |
| `mesh_shaders` (Geometry) | also rasterises the shadow pages, cascades, spots and points with mesh shaders (on, #2134). See *Mesh shaders* in the render pipeline chapter |
| `shadow_page_halo` | how far, in pages, a receiver dilates its request — Epic's `PageDilationOffset` (0 = off) |
| `shadow_light_reach` | how far a local light casts pages from, in multiples of its own range (2); it still shades past it |
| `shadow_clipmap_levels` | the sun clipmap's levels (17, 1–24): each one doubles the reach, for almost no memory (#2026) |
| `shadow_clipmap_base` | level 0's width in metres (1.28): **stretches** every level, twice the base is twice the reach at half the texel density. Changing either one rebuilds the pages |

How far the sun's shadow reaches: level L covers a radius of about
`0.62 · 2^L · base / 1.28` metres around the camera. With the defaults that is about 40 km. On an
Earth-sized planet, the horizon takes 14 levels from 2 m up, 19 from 1 km and 21 from 10 km.

The page each pixel marked and how old the page it reads is are debug views, not settings:
`VirtualPageTiles` and `VirtualPageAge`.

🔴 **The marking rate is gone.** While marking was an instrument, a
coarser rate traded accuracy for threads. It decides which pages *exist*
now, so one sample in sixteen is fifteen pixels whose shadow was never
rasterised. It is pinned at one per pixel.

`KOOCH_PAGE_MARKING=1` survives as a **force** on top of the setting, not
as its default — the comparison it exists for is made on a handheld, over
SSH, against a build nobody wants to make twice.

### Marking per cluster, and the second-order effect that decided it

Olsson §III names per-sample marking as the branch to replace: a page is
a property of the *cluster* a sample falls in, so marking it once per
cluster rather than once per sample is the same answer for a fraction of
the pairs. It shipped behind `KOOCH_CLUSTER_MARKING` because this pass
chooses **which pages exist**, and a wrong answer here is a missing
shadow rather than a slow frame — a defect nothing logs.

Measured on the OneXFly, `many_lights` (100 point lights), same camera,
64 °C against 66 °C:

| | per pixel | per cluster | |
|---|---|---|---|
| `page mark` | 19.674 ms | **2.729 ms** | −7.2× |
| `page depth` | 38.639 ms | 27.862 ms | −28 % |
| `shadow pages` | 59.352 ms | **31.622 ms** | −1.9× |
| frame, median | 91.01 ms | **55.13 ms** | 11.0 → 18.1 FPS |

🔴 **The 7.2× is what the paper predicts; the 28% is what settled the
default.** Nothing touched the rasteriser, and it got a quarter cheaper
anyway — because marking per cluster does not merely cost less, it *asks
for fewer pages*, and a page never asked for evicts nobody and
rasterises never. A pass that is 4 % of the frame cannot buy that on its
own; it bought it by changing what the next pass was handed.

So the switch turned around: cluster marking is the default and
`KOOCH_CLUSTER_MARKING=0` returns the per-pixel path. The escape hatch
stays for the reason it was built — reach for it when a shadow is
absent and the cause is not obvious.

⚠️ **What this did not fix.** `page depth` is still 27.9 ms, now **67 %
of the GPU frame**, because the pool is still over-subscribed: the
census puts `many_lights` at **6916 resident pages against a 2048-page
pool**, so the pool is evicted and refilled every frame and the content
cache saves nothing. That is a budget defect, not a marking one, and the
same census says where it lives — the sun wants 118 pages and saves
133.6× over a brute-force allocation, while the 100 lamps want 6798 and
save **1.2×**. Virtual paging pays for coherence, and a hundred
scattered point lights have none to sell.

## The atmosphere (#248)

Bevy's port of Hillaire 2020 (`kooch_render::atmosphere`, bevy `d27c313`): four compute LUTs —
transmittance, multiscattering, sky-view, and the aerial-view froxel volume #977's fog will share
— and a raster pass, `atmosphere`, after the opaque shading and its upsample and before the
transparent surfaces, into the HDR target. The temporal resolve and the tonemap see it as scene
light.

- **Primary and shells.** The `AtmosphereVolume` the camera is inside draws Bevy's `render_sky`.
  Every other one (up to `MAX_SHELLS`, nearest first) is a fullscreen draw scissored to its
  sphere's screen rect, which raymarches Bevy's `raymarch_atmosphere` over that planet's own LUTs:
  8 steps, dithered per pixel for the temporal resolve to average, clipped by the scene depth.
  Without geometry under it, the ground sphere stands in for the planet.
- **LUT cache.** Transmittance and multiscattering depend only on the radii and the albedo, so
  each atmosphere keeps its own and rebuilds them when those change. Per frame only the primary's
  sky-view and aerial-view run.
- **Medium per planet.** `sky_color` recolours the Rayleigh term of Bevy's Earth medium (blue
  at Earth's strength), so each atmosphere owns its medium LUTs, cached with its LUTs.
- **Blend.** Premultiplied over, as the present blit composes: each layer writes its inscattering
  and `1 - mean transmittance`. Shells go far to near, then the sky, so a shell seen from the
  ground is dimmed and covered by the sky in front of it. The present's sky still draws under the
  blit; the sky's alpha also grows with its exposed brightness (`STAR_VEIL`), so stars show only
  where the sky is dark.
- **No ground in the sky.** A sky pixel whose ray would hit Bevy's ground sphere is a gap in the
  terrain; its ray is raised to just above the horizon.
- **GI sky.** After the sky-view LUT, one 64-thread workgroup projects it (256 directions,
  ground included) to linear radiance `a + B·d`, and the next frame copies that into the surfels'
  `SurfelFrame::sky` on the GPU, over the ambient's two colours (themselves the same form along
  `up`). No readback; one frame late.
- **View.** The meshlet path carries only `view_proj`. A view space at the camera with world
  axes, inverted in f64, satisfies every read Bevy makes, so the shaders are unchanged.
- **Exposure.** The tonemap applies it, so the pass uses 1 and clamps to `f16` range: the sun
  disk's radiance (~1e9 at 10 klx) would otherwise store as infinity.

## What Inti does not do yet

- **Nothing but lights is clustered.** The grid reserves a range per cell
  for reflection probes, irradiance volumes and decals, and none of those
  exist yet. The ranges are empty and cost nothing to walk.
- **The index list grows a frame late.** How long it needs to be is a
  property of how the scene is lit, which only the GPU knows, so it comes
  back asynchronously. A frame that overflows renders its later cells
  under-lit rather than reading past the end of the buffer, and the next
  frame has the bigger buffer.
- **Four spot maps and 32 point cubes** on the classic path, both memory
  limits rather than limits of the technique. Past them a light keeps
  lighting and stops casting, ranked by distance to the camera. The
  virtual pages replace both caps with the pool's budget.
- **No environment map**, no IBL, no area lights, no volumetrics, no
  bloom. The crate's original doc comment promised the last three. It now
  promises what it has.
- **No global illumination** ([#450](https://github.com/lobinuxsoft/kooch/issues/450)),
  which is why the punctual default is forty times a real bulb. That
  number goes back to physics the day GI lands, and not before.

## Global illumination — surfels (#450)

The GI follows EA SEED's GIBS as Wicked Engine (MIT) builds it: surfaces carry **surfels**, small
discs that cache the light arriving at them. With `gi_enabled` on, the ambient's diffuse half comes
from them instead of the flat sky; specular keeps the sky. Off, the pool runs only under its two
debug views.

A surfel's radius is **continuous** (#2185, as W298's SurfelGI): recomputed every frame from its
distance so it keeps exactly `gi_surfel_pixels` on screen, from 5 cm up to a cap of 16 doublings;
their count follows the screen, not the distance. Surfels are listed in the **camera's froxels**,
rebuilt every frame: a froxel is two surfel radii on screen a side (16 px at least) and its depth
slice as deep as it is wide, 128 slices from 5 cm. A surfel keeps its size on screen and a froxel
grows with depth, so each surfel touches a bounded few (at most 4 either side per axis) and a pixel
reads only its own froxel: no levels, no hash collisions, and no world-aligned cell faces to show
as straight seams in the cover. A surfel off screen is in no froxel; it sleeps until seen again.

Every frame, all in compute; steps 1–3 between the raster and the shading, step 4 after it:

1. **Update** — each surfel rides the mesh it spawned on: at birth it keeps the instance row the
   visibility buffer shows under it, that row's tint (its identity while rows reorder) and its place
   in the row's local space, and every frame the row's current transform puts it back on the
   surface. A row that now draws something else recycles it. Then each alive surfel is resized to its distance (a camera
   coming closer opens gaps the spawn fills; one backing away crowds them and the thinning recycles
   the surplus) or is recycled: long unseen once the pool passes 75% of its target, any surfel
   past the target, a redundant one 10% a frame, and, as W298's removal, the surfel adding most to a
   16×16 tile whose least covered pixel still sums a coverage over 4 (step 3): a camera backing
   away otherwise left a crowd behind with a visible edge. Survivors go to the next frame's alive
   list and count themselves into every froxel they touch; the recycled go on the dead stack.
2. **Binning** — counts become offsets and each survivor writes itself into its cells' lists. They
   are rebuilt from scratch every frame, so no list points at a slot another surfel has taken.
3. **Gather and spawn** — each pixel reads its froxel, and blends
   every surfel whose disc reaches it, by distance, facing and distance off its plane. A surfel
   lights a pixel **like a decal** (#2185): only within a thin slab along its normal,
   `gi_surfel_slab` metres (0.12) plus four pixel footprints of depth imprecision, never past 0.7 of
   its radius, and only where the pixel faces it by more than 0.3 (the far, broad levels drop that
   floor). A slab tied to the radius was metres thick on big far surfels and lit through gaps and
   thin walls; the pixel's own albedo and normal map carry the detail. A newborn fades in over 64 frames from a 5% floor, so a spot only newborns reach shows their seeded light rather than a hole. The spawn is
   W298 SurfelGI's `SurfelGenerationPass`, transpiled: the coverage sums smoothstep(facing × linear
   falloff) over every surfel facing the pixel within its radius (the slab, the facing floor and the
   radial walls only weigh the light, or a corner they turn away never spawns); each 16×16 tile
   marks its top surfel for removal when its least covered pixel sums over 4. Placement is
   Poisson-disk sampling instead of W298's random chance: the tile's pixel farthest from any surfel
   spawns one if it is at least `gi_surfel_spacing` of its radius from the nearest surfel lighting it
   (and its coverage is 3 or less), and tiles take turns, so two never fill the same gap in one frame.
   Every gap wide enough is filled and none narrower is, so neighbours sit at about one spacing
   everywhere on screen. The
   gather is blended over last frame's, reprojected: 20% fresh while the two agree, all fresh where
   they disagree or the history was another surface (a reveal), so a still view denoises without
   ghosting a moving one. Wicked's à-trous denoiser then takes out the grain left: a 5×5 B3 kernel
   in three passes, strides 2, 4 and 8, each tap kept only while it lies on the centre's plane
   (reversed-Z is linear across a plane in screen space). That is what the shading's ambient reads.
4. **Rays** — after the shading, surfels shoot rays into
   the world (webgiya, MIT, github.com/jure/webgiya, #2166). Nothing reads the drawn frame: a hit is
   lit by the sun and by the surfels at that point (the bounce), times the albedo
   they learnt there, so bounces add up over frames; a miss reads the sky. Whether the sun reaches a
   hit asks, in order: the planet's bulk (a night-side face never sees it), the camera's virtual
   shadow pages (the same shadow the screen draws, any caster at any distance), and only where no
   page covers the way, the TLAS and terrain march within `gi_hardware_reach`. A hit's light no longer
   changes as it enters or leaves the screen, which is what made the light jump. Rays are **guided**:
   an 8×8 grid of lobes over each surfel's hemisphere learns where its light comes from, and once a
   surfel has 16 frames, nine rays in ten follow it, each divided by the mixed pdf so the average
   stays unbiased. The other lobe is uniform, not webgiya's cosine, because the light is kept as SH
   L1 over the uniform hemisphere and a cosine pdf would weigh a grazing ray without bound. Each ray
   also teaches the surfel a 4×4 **radial depth** (four moments per direction, out to two radii),
   and the gather multiplies each surfel's weight by how visible the pixel is from it (a moment
   shadow map): light no longer leaks through a wall. The surfel keeps the radiance's mean and its
   mean times the direction, averaged by Kajiya's multiscale mean estimator as Wicked runs it: a
   short mean and its deviation clamp fireflies at 8σ, and the long mean catches up only as fast as
   the two disagree beyond the noise. **Who traces** follows Wicked and W298/SurfelGI (#2173): a
   settled surfel only on its turn, every frame near the camera to every 8 at 100 m on a hashed
   phase; one unseen for 10 frames a single ray, past 60 none; one whose light disagrees, or a
   newborn, every frame with `gi_rays` plus extra rays from the frame's `gi_ray_budget` (Wicked's
   ray boost), up to 64 near and 8 at 100 m. A capture names who asked for each frame's rays:
   `read_capture --requests` reads the counts the `gi rays` scope carries (base, boost, newborn,
   asleep, denied, and the surfels that traced or waited).
   It also marks itself redundant when a lower slot sits closer than ¾ of the spacing, which is how
   a camera backing away sheds the surplus. Neighbours no longer share light (GIBS's irradiance
   sharing blurred young blotches into each other).

Alive and dead slots are index lists under atomic counters: no slot links to another. A scene change,
a floating-origin rebase or a new `gi_surfel_pixels` resets the pool.

In `.rendersettings`, group *Global illumination*: `gi_enabled`, `gi_surfels` (pool size, 180 bytes a
surfel with its light, estimator, anchor, lists and cell entries), `gi_surfel_pixels`, `gi_surfel_spacing` (the
distance between surfels over their radius, 0.5 at least; lower is denser: smoother light, more cost), `gi_rays`, `gi_ray_budget` (extra rays a frame where the light still
disagrees; clears dark and far noise faster, costs more), `gi_ray_provider` and `gi_hardware_reach`.
The guiding lobes and radial depth add 544 bytes a surfel.

**Hardware rays (#2152).** With `gi_ray_provider` on Auto or Hardware and a Vulkan GPU that has ray
queries with vertex return, rays ask the scene's acceleration structure, up to `gi_hardware_reach`
metres; the nearer of it and the terrain's field wins. A mesh hit takes the albedo its surfels
learnt, else its material's base colour, since a ray reaches no texture. The structure holds one BLAS per drawn mesh, built once from its unsimplified (LOD 0)
meshlets, 16 meshes a frame at most, and a TLAS of the opaque rows rebuilt every frame.

**Terrain rays (#2155, #2158).** The terrain is not in the TLAS: a BLAS of its finest meshlets
measured 566k triangles rebuilt as its LOD moves, and 9 ms more of CPU a frame. Instead, on either
provider, a ray sphere-traces the **GI field**: four camera-centred SDF
cascades of 128³ R16F texels (4 MiB each), each four times as wide as the one inside it, the finest
`gi_field_reach` metres across (32 by default, 8–256). The terrain fills them from its block atlas,
only the slab the camera moved into plus one refresh slice a frame, and each march step is one
filtered read from the finest cascade holding the point. Walking the octree per step cost 15–28 ms of
GPU while the camera moved. A hit is lit like a TLAS hit, with its shadow ray traced against both, and
coloured by what the surfels near it learnt. Up to 48 steps a ray, within `gi_hardware_reach`;
past the outermost cascade a ray sees the sky. With `gi_ray_provider` on *Terrain field only*, or
without hardware rays, the field is all a ray sees: meshes neither bounce nor shadow the GI.

**Far layer (#2153).** Past `gi_far_from` metres (100 by default, where the near surfels end; 0 turns it off) no surfel lives
on a planet's ground: the far layer lights it, with no rays. It is a camera-centred 2D clipmap over
the nearest planet's surface, four levels of 128² texels, each four times as wide as the one inside
it, the finest `gi_far_reach` metres across (2048 by default, 16 m texels). Texels sit on a gnomonic projection
onto the tangent plane at an anchor that moves only when the camera travels about 20° round the
planet; a flat planet uses its own XZ plane. The terrain fills each texel's ground height by
sphere-tracing its distance down from above its highest stamp, only the strip the camera moved into
plus one refresh slice a frame. The GI then lights one level a frame, as Stewart's horizon maps:
from each texel it marches eight azimuths over the heights, 16 steps each growing ×1.42, and keeps
the horizon. The sky it sees is one minus the cosine-weighted ground, and the ground that rises into
view gives back the sun it caught last frame times `gi_far_albedo` (0.3): a one-bounce term with no
rays. Its own sunlight is the sun's elevation against the horizon interpolated at the sun's azimuth.
The surfels' gather composes it: the sky's radiance times the visibility plus the sun's colour times
the bounce, crossfaded in over the last quarter before `gi_far_from`, and it is also what a pixel
no surfel reaches falls back to when its whole tile is uncovered, and what seeds a lone newborn.
Two levels blend over their last 8 texels. It holds 1.25 MiB.

**Time targets (#2177).** Each layer times itself with its own GPU timestamps, so this works without
the profiler, and steers its work toward a target in milliseconds, as dynamic resolution does:
`gi_rays_ms` shrinks or grows the share of `gi_ray_budget` the surfels may spend (down to 1/64; the
base `gi_rays` of each surfel is not scaled), and `gi_far_ms` sets how many far levels are lit a
frame (1/8 to 4, a fraction carrying to the next frame). The time read is a few frames old, so it is
smoothed over about ten readings and each step moves the work by 5 % at most. 0, the default, is no
target: the whole budget and one far level a frame, as before. The performance overlay's *Frame*
card shows each layer's measured time against its target; its tooltip, the work granted. A third row,
*gi scene*, times the hardware rays' BLAS and TLAS builds: they cost GPU every frame Auto or
Hardware runs and no target scales them yet, so a handheld that meets `gi_rays_ms` can still be
over its frame there. A handheld
and a desktop preset are two `.rendersettings` with different targets, chosen as the active one
(#2193).

**Surfel Radiance Cascades (#2178).** `gi_cascades`, on by default, shoots the surfels' rays as
src-dgi's cascades (MIT, mxcop/src-dgi). Every surfel is a c0 probe of 16 world octahedral
directions that look only two radii out; every fourth slot is also a c1 probe of 64 directions that
run from there to `gi_hardware_reach` and alone see the sky. Each frame traces one direction in every
4×4 block (src-dgi's temporal mode), skips those under the surfel's horizon, merges each c0
direction with its four nearest c1 probes' children, and averages the result into the same SH the
shading reads, through the estimator the previous rays used, so shadows do not flicker. Each c1 probe
points its directions at its own fixed spot in their cells (src-dgi's jitter, held still), so
neighbours do not all miss the same light, and every surfel takes 70% of its light from those around
it (W298 SurfelGI's irradiance sharing), which evens out what each saw. A change of light therefore
takes longer to settle than without sharing. A newborn
traces all its directions once, or it would light with the slot's last occupant's. It costs about
one ray a surfel a frame, since half the directions fall under the horizon, and does not use
`gi_rays` or `gi_ray_budget`; a direction is up to 16 frames old. On the OneXFly `gi rays` reads 1.1
ms, against 7 ms before. Off keeps the previous rays until they go.

The **GI cascades** debug view draws each surfel as a disc: green where its light comes from c0's near
hits, blue where it comes from c1, dark where it has none. Magenta is a surfel with no c1 probe in
reach: it takes the open sky as its far light, which leaks indoors. A white dot marks each c1 probe.
The view is flat grey while `gi_cascades` is off.

**Learnt albedo (#2158).** The compute shading also writes each pixel's base colour, and every surfel
the camera sees blends the colour drawn under it into its own. An off-screen hit, on a mesh or on the
terrain, bounces the albedo its nearby surfels learnt, so a textured or layered material bounces the
colour it really drew. Where no surfel has seen the surface yet, its material's `base_color` stands
in. The fragment shading path writes none, and falls back the same way.

**GI surfels** blends the colours of the surfels reaching each pixel, as their light blends, with a
white dot at a centre, magenta where none reaches yet and grey past the surfels' reach: where a
surfel would need more than twice the top level's 1.6 km radius to cover its pixels, as a planet seen
from orbit, or past `gi_far_from` on a planet, none spawn and the far layer (#2153) lights it. **GI irradiance** paints what the ambient
receives before the blur, magenta where it falls back to the sky. A pixel no surfel reaches takes
the mean light of the covered pixels in its 16×16 tile, and a surfel born there starts from it; only
a tile with none falls back to the sky, which in a shadow is far brighter (#2168). In both, the bar across the top is
the **ledger**: green while alive plus dead equals the capacity, red if a slot was lost or handed out
twice, orange beyond the fill if a cell's list overflowed.

**GI** shows in grey the indirect diffuse the final frame receives on a white surface: the surfels'
light wherever one reaches, its tile's or else the sky's ambient where none does, exposed like the frame, without albedo
or direct light. A newborn starts from its neighbours' light, or the sky's when it has none, and
fades in. **GI rays** shoots eight fixed rays from each pixel and mixes where they end: blue
in the hardware rays' TLAS, orange the terrain's SDF where the sun reaches it, dark red where it does not, grey the sky. A surface that
should be hit and reads grey is missing from both.

### Short-range occlusion — GTAO (#2162)

Surfels are centimetres to metres wide, so a crease, a step or the foot of a rock reads flat. A
screen-space pass fills that scale: Bevy's visibility-bitmask GTAO (from XeGTAO, MIT/Apache),
ported to world space around the eye. It runs after the GI update and before the shading, over
the frame's own depth: a five-mip depth chain, the trace (slices × samples per side, Hilbert
noise turned every frame), a 3×3 bilateral denoise, then a temporal pass that blends about ten
frames, reprojected through last frame's camera and restarted where the distance to the eye
changed by more than 2%. It fades out where the radius covers under 1.5–4 pixels: there it samples
the depth's own steps and draws stripes. The texture holds occlusion, so a missing one reads open.

It darkens **only the ambient**: the diffuse indirect, the sky's specular with Lagarde's specular
occlusion. Direct light already has its shadows. Each camera keeps its own targets, sized to its
render.

**Near bounce — SSILVB (#2185).** Each sample's newly hidden sectors also gather the radiance last
frame drew there (Therrien et al. 2023, as SSRT3): the share of the slice they cover, times the
cosine to the normal and how much the sample's own surface, its normal taken from the depth, faces
back: one turned away lights nothing (#2200). The shading's HDR is copied aside after the shade, since the next frame
clears it before the occlusion runs. The bounce rides in the same texture as the occlusion (x the
occlusion, yzw the bounce) through the denoise and the temporal pass, and the ambient becomes
`visibility · surfels + max(near, fit)`: the screen carries the first metre or two, the surfels what
lies past it. `fit` is what Jimenez's multibounce adds to the visibility: it stands in where the
screen measured less, off its edges above all. Adding both would count a crevice's light twice, and
choosing one per pixel speckled dark rooms (#2200).

`.rendersettings`, group *Ambient occlusion*: `ao_enabled` (off by default), `ao_radius` in metres,
`ao_thickness` (how deep a sample still occludes), `ao_quality` (Low 1×2 … Ultra 9×3) and
`ao_bounce` (the near bounce's strength, 1; 0 is off). The **AO**
debug view shows the visibility in grey, white open, even with the setting off so it can be tuned
first; the **GI** view multiplies it in and adds the bounce. Not yet: bent normals, half
resolution, the open sectors projected onto the surfels' SH.

What it does not do yet: half resolution and bent normals.

### Split Radiance Cascades, under test (#2202)

A second near layer, meant to replace the surfels only if it beats them on both looks and time.
`gi_method` picks which of the two lights the frame, the surfels by default; the other one runs only
under its debug views. The far layer belongs to the surfels: the probes reach every distance.

Probes live in sparse world cells, found through a hash table a cascade, after three.js PR 35349
(MIT; see `NOTICE`). Each 4×4 pixel tile asks for the cell its surface stands in; a cell doubles with
every **level** of distance, and each of the four cascades doubles it again. The tables are rebuilt
every frame: a key that was there last frame keeps its slot, a new one takes a slot from the stack
of free ones, and a probe no tile asks for goes after 8 frames.

A body's space counts its cells from a place near the eye, never from the centre: 6371 km out an `f32`
steps by half a metre, and half the 0.5 m cells looked for their probe a layer off and fell back to the
sky's ambient. That place moves in steps every cell wraps to the same key at, so probes survive it.

**Normals.** Tiles, points and pixels all read the interpolated vertex normal, rebuilt from the
visibility buffer by a pass of its own, as the reference reads it from its G-buffer. The flat normal
of the depth showed every facet of a mesh in shade, where this light is all there is.

**Rays.** One pixel of each `gi_probe_tile` tile, another every frame, shoots one ray through the
same provider as the surfels'. Its direction comes from its probe's run of a shared low-discrepancy
sequence, so neighbours do not repeat each other. The ray leaves its light in the cascade whose
interval holds the hit (4 spacings for the finest, four times longer each) and tells the finer ones it
went past. A probe has 32 directions in the finest cascade and four times more in each coarser one.
Only the bins a ray touched are updated, so the cost follows the rays and not the bins. 
**What a hit gives back.** Its material's glow, plus its flat base colour times the sun, the lamps and
the bounce. Of the 64 point and spot lights nearest the camera one is picked in proportion to its light
there, with one shadow ray; a lamp's layers are not checked. For the bounce, the hit asks for a probe
two levels coarser, and the next frame shoots a ray from it (`gi_probe_bounce`: off, or one ray for
every hit, every 2 or every 4). Those probes read each other, so light keeps bouncing.

**Merge and gather.** From the coarsest cascade down, each bin adds the light past its interval, read
from the 8 coarser probes around and weighted by how many rays each has had. A finest probe's 32
directions become a 6×6 octahedral map of the light on a surface facing each way. One pixel in
`gi_probe_grid` each way reads the 8 maps around it, and the rest are filled from the four such
points on their own surface; a pixel unlike all four, on an edge or something thin, reads the maps
itself.

**Not a tree.** The cells nest 2×2×2 as an octree's do, but there are no nodes to walk or rebuild: a
hash finds a cell in one or two reads. The BVH is another thing, the hardware's, and only the rays
use it, against meshes; terrain is traced through its own distance field.

**Every body has its own cells.** Within two core radii of a planet's centre the cells are measured
from that centre and turn with it, so the ground, its buildings and its caves keep their probes while
the planet spins, moves, or the floating origin follows the player to another one. Everything else
uses the world's cells, which start over on a rebase: a scene in open space, without planets or
terrain, runs entirely on them. Up to 14 bodies are held, those with the nearest
ground first; the rest use the world's.

In `.rendersettings`: `gi_probes` (finest probes; the three coarser cascades add about 60 % more),
`gi_probe_spacing` (metres between probes at the eye) and `gi_probe_density` (probes from the eye to
the end of each level, 48 at most, what a key can tell apart), `gi_probe_cascades` (2 to 4),
`gi_probe_tile`, `gi_probe_grid`, `gi_probe_bounce` and `gi_probe_decay` (how much old light a bin keeps a frame). With
the defaults the bins take 72 MB and the merged light 13 MB; they grow in proportion to `gi_probes`, and a fourth cascade adds 60 %. When a cascade passes 85 % the levels
move coarser on their own, and back slowly under 70 %.

**GI probes** colours each pixel by its probe: the hue is the level, the shade the slot, so a cell
that changes shade changed probe; slivers thinner than a tile may read magenta, no probe. The bars
across the top are the cascades from the finest, as full as they are: orange out of slots, red when a
slot was lost or handed out twice. **GI probe age** is red for a newborn and green after 32 frames.
**GI probe light** shows what the probes give a white surface, whichever method lights the frame.
**GI cells** (F7) draws the cells where they cut the surfaces: the hue is the level, the thin edges
the finest cells, the thicker and whiter ones the coarser cascades'. A
`.puffin` capture notes each cascade's count, births, rays and level bias on `gi probes`, and times the
normals as `gi probe normals`, the rays as `gi probe rays` and the light's reading as `gi probe merge`.

### What was tried, and the references kept

- **The whole of webgiya** (#2166's second attempt): its camera-centred grid, coverage spawn and age
  economy assume a small static scene. On `earth_test` the pool filled, far terrain got none and
  surfels spawned at random; this pool, its 16 levels, spacing spawn and denoiser stayed, and only
  its light was ported.
- **World probes** (DDGI after RTXGI and Wicked, #2166's first attempt): 33–36 ms of GPU and 25 FPS
  on `earth_test`, with near-black shadows. Removed; the measurements stay in #2166.
- References: [webgiya](https://github.com/jure/webgiya) (Jure Triglav, MIT, the source of the
  rays), [W298/SurfelGI](https://github.com/W298/SurfelGI) and
  [ahopness/SurfelGI](https://github.com/ahopness/SurfelGI) (other open surfel GI implementations),
  EA SEED's GIBS talks (SIGGRAPH 2021, and 2024's update), and
  [Wicked Engine](https://github.com/turanszkij/WickedEngine)'s surfel GI (MIT), which this pool
  follows.
