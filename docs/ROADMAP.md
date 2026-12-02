# Roadmap

What is next and why, ordered by what blocks what. Issue bodies hold the detail; this is the
map.

Companion to [`MEMORY.md`](MEMORY.md), which records decisions already made. If the two
disagree, `MEMORY.md` wins on *decisions* and this file wins on *order*.

**There is exactly one "Next" heading.** Everything else is `Backlog` or `Done`. Three sections
called Next is how a roadmap stops being read.

Last updated 2026-12-02 — 🎯 **The terrain runs whole on the GPU.** Selection, allocation, meshing and commit run without a CPU round trip, and leaving a planet scene gives its memory back. Next: #2106 (stale instance rows after a scene change), then #2078 (terrain memory in slabs).


---

## The constraint everything is now measured against

**72 FPS at 10 W TDP on the OneXFly F1 Pro.** The bar a game made with
this engine has to clear.

🎉 **It cleared it on 2026-08-25**, on `many_lights` — 100 point lights,
the harshest scene this project has — at exactly 10 W. Frame 13.88 ms
(the 72 Hz cap, held flat across the whole capture), GPU 12.2 ms, so the
frame is limited by the compositor rather than by the GPU for the first
time. It got there from **11.0 FPS** in one day: see #954.

⚠️ That is one scene on one device, and the scene's lights were static.
The same scene with its lights in motion is the case the content cache
cannot help, and it has not been measured on the device yet. Clearing the
bar once is not the same as owning it.

That is **13.9 ms per frame**, on a gfx1150 iGPU, on a third of the power
the part will draw if you let it.

| | |
|---|---|
| Whole frame | **13.9 ms** |
| A pass taking 2 ms | **14 % of the budget** |
| A pass taking 5 ms | **36 %, and nothing else has moved yet** |

This is not a section of the roadmap. It is the number every graphics
issue below now has to answer to, and it changes which of them are worth
doing. A feature that cannot fit in what is left of 13.9 ms is not a
feature this engine has.

⚠️ **At 10 W the GPU clocks well below its desktop behaviour.** A
measurement taken plugged in and unthrottled says nothing about this
target. Every number here is taken on the device.

### 🔴 …but not every number here was taken at 10 W. Warm the device first

**Measured 2026-08-16, `many_lights.scene`, five unbroken minutes from
the game's first frame:**

| | first 2 min | after | |
|---|---|---|---|
| frame | **27.8 ms** | **40.7 ms** | +46 % |
| GPU work | 25.1 ms | 31.3 ms | +25 % |
| `sclk` | ~1150 MHz | ~850 MHz | −26 % |
| package power | **12.0 W** | **10.0 W** | |

The handheld runs a boost budget for about two minutes and then settles.
RSS and VRAM are flat across the whole run, so nothing in the engine is
accumulating — the GPU is doing the same work at a lower clock.

**The settled state is the one this budget is about**, since the target
is written at 10 W. So the frame to judge against 13.9 ms is **40.7 ms,
2.9× over** — not the 27.8 ms a short capture reports.

🔴 **Any capture shorter than ~2 minutes measured the boosted chip.**
That includes most of the numbers in the sections below, and it retires
a discrepancy that was being treated as a mystery: a capture reading
41.4 ms and another reading 27.8 ms on the same build were the same
engine in two thermal states, not two engines.

⚠️ **Procedure, from now on:** let the game run two minutes before
capturing, or capture long enough to contain the transition and read it
with `read_capture --over-time`, which prints the drift and says so.

🔴 **…and this whole subsection describes an UNCAPPED machine.** With the
frame rate capped in hardware there is no settling and no drift, because
the GPU never runs long enough to reach its power cap — see the next
section. A capture has to record which of the two it was taken on, or the
two are averaged into a machine that does not exist.

### 🔴 A frame cap is a PERFORMANCE setting on this part, 2026-08-20

⚠️ **Read the resolution column before comparing anything below.** The
first captures of the day were taken at 1920x1080 and the last two at a
forced 1280x720. At `render_scale: 50` and `shading_rate: 2` that is
480x270 against 320x180 — **44 % of the samples** — so a row from one
group cannot be subtracted from a row of the other. One table published
here on 2026-08-20 did exactly that and is retracted below.

**The comparison that holds, because both sides are 1280x720:**

| | 4 W, uncapped | **8 W, capped at 72** |
|---|---|---|
| frame median | 13.96 | **13.88** |
| p99 / max | 21.60 / **47.09** | **14.46 / 15.25** |
| **GPU** | **13.2** | **3.9** |
| `frame/GPU` | 1.06 | **3.5** |
| `shade: compute (half rate)` | 3.858 | **1.117** |
| `sgsr2` | 2.606 | **0.722** |
| `shadows` | 1.251 | **0.374** |

**The same work at the same resolution costs 3.4× less GPU time**, and
every pass moves by the same factor — which an engine does not do. The
clock does:

```
sclk, capped at 72 fps   ~1210 MHz   (12 samples over SSH, during the capture)
```

Capped, the GPU is idle **68 %** of the time, so it neither heats nor
reaches its power cap and holds its boost clock. Uncapped it throttles
and every pass takes three times longer. Rendering 144 frames to display
72 pays for the same work three times.

🟢 **Two independent instruments agree.** `gpu_busy_percent` reads
**32 %** off the kernel; the GPU scopes say 3.9 ms of a 13.88 ms frame,
which is 28 %. The four points between them are the compositor, which our
scopes cannot see and never claimed to.

🔴 **What this pair does NOT separate: the TDP doubled too.** 4 W
uncapped against 8 W capped changes two things at once, so "3.4×" is the
two together. The `gpu_busy` and `sclk` readings argue the cap is doing
most of it — a part idle 68 % of the time is not power-limited — but the
run that would settle it has not been taken: **8 W uncapped at 1280x720**.

⚠️ **It splits a rule this file states as universal.** *"Warm the
handheld two minutes, it gets 46 % slower"* describes an **uncapped**
machine. Capped there is no drift at all: 13.89 -> 13.88 ms across 60 s,
with the GPU moving 3.89 -> 3.99 (+2.6 %). Two machines, and a capture
has to record which one — and now at which resolution.

The cap also fixes the pacing: max frame **15.25 ms** against 47.09.

🎯 **Against the budget, at 1280x720: 3.9 ms of GPU in a 13.9 ms frame is
28 % used.**

### ❌ Retracted the same day: "at low TDP the frame stops being the shading pass"

A table published here compared the 4 W capture against the 10 W one per
pass and concluded the short passes nearly double while the shading pass
grows 18 %. **The 4 W capture is 1280x720 and the 10 W one is 1920x1080**,
so the two differ by 2.25× in samples before TDP is considered.

It does not renormalise, either: `shadows` is sized by
`shadow_cascade_texels` and does not scale with the screen at all, and
`sky` is a raymarch whose cost depends on how much sky the camera sees.
The conclusion may still be true — it is simply not measured. **The pair
that would measure it is one TDP at one resolution.**

### 🟢 The configuration that meets it, measured 2026-08-20

**13.92 ms median, 4653 frames, zero drift, at 1920x1080 and 10 W
settled.** The budget, on the device. This is the baseline a handheld game
ships with unless it has a measurement saying otherwise.

| `.rendersettings` | value | why |
|---|---|---|
| `compute_shading` | `true` | the tiled path — half rate and the reduced-rate upsample both require it |
| `shading_rate` | `2` — *Half, one sample per 2x2 quad* | a quarter of the shading threads (#825) |
| `upscale` | `2` — *SGSR 2* | **2.062 ms against FSR 3.1's 11.355**, same scene, same session |
| `render_scale` | `50` — *Performance, 50 % (2x)* | the shading pass costs what it costs per PIXEL |

```
frame 13.92 ms (median)  ·  GPU 9.7  ·  budget 13.9
raster + shade                 7.862  [self 0.954]
├─ shade: compute (half rate)  3.272
├─ sgsr2                       2.062
├─ tonemap                     0.566
├─ motion vectors              0.553
└─ shade: upsample             0.455
shadows 0.549 · blit 0.424 · sky 0.415 · cluster grid 0.136 · cull 0.035
```

🔴 **The largest single item is the upscaler, and choosing the wrong one
costs more than every shading optimisation put together.** Same scene,
same build, same session, with `upscale: 3`:

| | FSR 3.1 | SGSR 2 |
|---|---|---|
| the upscaler | **11.355 ms** | **2.062** |
| whole frame | **23.36 ms** | **13.92** |

FSR 3.1 is neither broken nor a regression — it is a desktop technique,
and its transliteration measured 11.682 ms here when it landed (#884).
What was missing was a project whose asset picked the other one.

⚠️ **13.92 ms is a vsync step, not a cost.** p99 is 25.64 and max 29.07,
almost exactly double — a missed vblank rather than work. The panel is
144 Hz and the frame is sitting on half of it. What the frame costs is
the **GPU's 9.7 ms**, with `frame/GPU` at 1.45. There is room under the
number, not on top of it.

**Dropping the output resolution buys more than any of these**, because
`render_scale` is a percentage *of the output*: a smaller window shrinks
the render target with it **and** everything `render_scale` does not
touch — the resolve's output, the tonemap, the blit. Observed on the
device on 2026-08-20; not yet measured here, and it should be.

🔴 **A recommendation, not a default.** `RenderSettings::default()` stays
what the engine did before any of this existed, for the reason
`settings.rs:510` argues at length: a serde default is not a
recommendation, it is what an old file silently becomes. A project that
wants these values sets them.

---

## 🎯 2026-12-02 — the terrain runs whole on the GPU

**What the user gets:** the terrain picks, allocates, meshes and commits its blocks on the GPU, and
the CPU only uploads a few tables a frame. The fps drop while the LOD changes is gone (#2082).

- **GPU runtime, phases 2, 3b and 4** (epic #2076, #2098): segregated free lists with a CAS allocator,
  an octree planned top-down that keeps 2:1 balance, a generation that lands whole in three commit
  passes, and stats read back asynchronously, never waited on.
- **Memory given back** (#2104): a scene without planets releases the runtime and its region in the
  same frame. An edited stamp regenerates its tile without the camera moving. The Performance tab
  shows used against reserved for blocks and region.

**Decided:** terrain memory moves to slabs that are freed as they empty, in the style of Bevy and VMA
(#2078). A trim with a ceiling was rejected. The fallback is a fixed pool, as Unreal does, still
freed on a scene change and on Play/Stop.

**Open:** in review in #2105, with smoke pending: culls sized by the real meshlets (#689; `dense.scene` had
reserved 9.9 GiB and lost the device) and stale instance rows after a scene change (#2106). Also the
region grows only while its runtime lives (#2078).

---

## 🎯 2026-12-01 — terrain you can shape, meshed and lit on the GPU

**What the user gets:** a `Terrain`, round or flat, shaped by a stack of stamps over its generator and
painted per voxel. It holds ~113 FPS on `earth_test_100` against a 120 Hz display, and its night
side is dark.

- **Terrain, not Planet** (#2039, #2041, #2045): the component and crate are renamed, and old scenes
  load by alias. A Plane Base node gives flat ground, and the terrain graph kind has a Sphere Base
  node (#2042).
- **Stamps** (#1954, #1957, #709): sphere, box, capsule, torus, cone, `volume` shader-graph shapes
  and `.kfield` heightmaps or mesh SDFs, added, subtracted or intersected. A stamp only adds blocks
  inside its box (#2055, #2056). Atlas heightmaps and layers ship with an example (#2052, #2053).
- **Material per voxel** (#1951): `Layer` nodes, the top layers per sample, rules by slope and
  height.
- **Dual marching cubes** (#2073): one vertex per sheet, with no QEF. A block meshes its interior
  and its seam apart (#2010). The overlap skirt is gone (#2084), because the epoch swap (#1999)
  already keeps a level change off screen until it closes.
- **GPU runtime, phases 1 and 3** (epic #2076): the terrain writes its own rows and descriptors in a
  GPU producer region (#2077). No block past the horizon is generated or drawn, and planets are
  picked at Earth scale (#2079). One count answers three levels down (#2081). Hashing, seam sweeps
  and corner reads got cheaper (#2088).
- **The night side** (#2027, ADR 0004 band 2): each round terrain's core, under its lowest relief,
  hides the sun analytically in the shading, with an exact two-disc penumbra (after CosmoScout VR,
  MIT). It also gives eclipses, and needs no far-side mesh.
- **Shadows at planet scale** (#2009, #2023, #2024): a floating-origin rebase keeps the page cache,
  depth spans scale per clipmap level, and lookups are biased the way Unreal does.
- **Also:** ground colliders near moving bodies (#2036), and relief and depth sized by hand from the
  generator (#2072).

**Decided:** the sphere (#2027) stays for the night side. A far-side mesh at the coarsest LOD
(#2091) and two-sided shadow casters were weighed and set aside. LOD follows distance to the
camera.

**Open:** the fps drop while the LOD changes (#2082); height field stamps can't be inverted, show
their box and show their texels (#2093, #2094, #2095); the log write stalls a frame a second
(#2031).

---

## 🎯 2026-11-24 — voxel planets: generated on the GPU, f64 far out, closed at every level change

**What the user gets:** a `Planet` with a generator graph is a whole sculptable-ready planet, from
orbit to the ground. Several in one scene hold 120 FPS on the desktop; `earth_test` is Earth-size.

- **Planets on the GPU** (#313 steps 3–4): a global voxel pool, generation from the shader graph in
  compute, range analysis to skip core and sky, an LOD octree of blocks and meshing in compute
  (#1925–#1936). The meshlet pack runs on every thread (#1938) and fills meshlets instead of cutting
  them on a fixed grid (#1935). Budget in bytes, so a planet never outgrows the 128 MiB pool binding
  (#1968).
- **Shader graph for terrain** (#1943, #1930): Curve, SmoothMin/Max and Terrace nodes; the noise
  hash is PCG, so the CPU twin reproduces the GPU planet (0 sign flips).
- **Large worlds** (#51, epic #1971): `Transform` in f64, everything downstream origin-relative f32,
  sector cells above that; render, physics, gameplay and the editor follow the origin shift.
- **LOD by distance** (#1993): `Planet::lod_distance`, the finest level out to it and each coarser
  one twice as far. 🔴 Decided: LOD follows distance to the camera, never pixels on screen.
- **One entity per planet** (#1991): blocks are instances in `Submitted`, not 6 144 entities.
  `planets`: frame 78.8 → 8.3 ms, CPU "other" 73.6 → 5.3 ms. Last frame's matrix is kept per drawn
  mesh, not per entity (#1998).
- **Dual contouring, watertight** (#393): QEF vertices, a 2:1 balanced octree, altitude anchored to
  the grid so shared samples store the same bits, and one emitter for the edge where three fine
  blocks meet a coarse one — the steady-state holes, found by a test that splits a sphere around
  an edge and a corner.
- **Also:** procedural space backdrop and physical starlight (#1900, #1903); video controls
  (#1793); UI and video heap growth fixed (#1891, #1893, #1895, #1898); the book audited and given
  recipes (#1725).

**Decided:** the transactional seam swap is dropped (43 ms CPU on `earth_test`); seams that open
while blocks change level get their own meshes (#1999). Past a voxel window the far surface is
analytic, tessellated with concurrent binary trees (#1996).

**Open:** clicking a planet's ground selects nothing since #1991 (#2002); Instance IDs colours by
list index (#2001); the editor grid breaks up far away (#1992).

---

## 🎯 2026-11-11 — GIFs and video in the UI and on meshes, and a lighter frame

**What the user gets:** drop a `.gif` or a `.webm` (AV1, 8-bit 4:2:0) where an image goes — a
`background-image` or a material texture — and it plays, looping. Tested on the OneXFly with a
3840×2160 video.

- **GIF** (#1793 phase 1): frames decoded once and swapped in place, in the UI atlas and on meshes.
- **Video** (#1793 phase 2a): `matroska-demuxer` + dav1d on its own thread. dav1d is built from
  source and linked statically, so there is no system library to install or ship; it needs meson,
  ninja and nasm, and the editor's preflight checks for them. Frames reach the GPU as YUV planes
  (12 MB a 4K frame instead of 33 MB of RGBA) and a shader converts them where they land. In the
  editor's Play the editor plays the video itself: the file crosses once, never a frame.
- **The meshlet frame** (#1869): bind groups are kept while they bind the same resources,
  138 → 1 a frame, `render_meshlets_system` 4.18 → 3.36 ms.
- **Load-time systems** (#1882): they no longer walk their storage every frame.
- **UI** (#1790, #1824, #1829, #1792, #1884): fill images, 9-slice set in the `.meta`, and files
  added from outside the editor show up without reopening the project.

**Decided:** dav1d, not rav1d. rav1d's assembly cannot be linked into a project's `.so`
(memorysafety/rav1d#1322, unreleased).

**Open:** while a video plays the heap grows about 3 MB/s and is only freed on exit (#1891).
Sound and play/pause/seek are phase 2b; scaling the video down to the target resolution at import is
phase 3.

---

## 🎯 2026-11-01 — the UI Builder: open a `.kxml`, see it, edit it without touching the file

**What the user gets:** double-click a `.kxml` and it opens on its own canvas at the device's
resolution (1280×800 handheld, 1920×1080…), with the hierarchy beside it and an Inspector for the
selected node. Edits stay in memory until Save, comments included.

- **Hot reload** (#1737): a sheet edit restyles the live UI without rebuilding the tree.
- **Canvas and tree** (#1738, #1739): pan/zoom re-draw at the new scale, so text stays sharp.
- **A typed Inspector** (#1740, #1741): each element lists its own attributes with a widget per
  type; inline styles come in Unity's categories (Display, Flex, Size, Margin…), raw CSS stays
  as the advanced view.
- **One asset picker everywhere** (#1742): search, "(None)", drag from the Asset Browser.
- **Classes and actions** (#1743): classes as chips, flagged when no rule names them, with the
  matching selectors strongest first. `on:*` fields list the actions the project's `.kxml` send
  and its code reads with `ui_actions`, mark the ones nothing reads, and copy the line to read one.
- **Fixed** (#1744): the Inspector's field column widened every frame.

**Decided:** positioning is taffy only, no anchors (Unity 6.7 has none either).

---

## 🎯 2026-10-30 — the pad drives the ball, and the UI has its model

**What the user gets:** a ball driven like a car — stick steers, triggers are the throttle — that
rumbles when it lands, with an arrow showing where it will roll, and a planet that shades smoothly
to its dark side.

- **#56** — the mouse wheel reaches the game in Play; egui no longer swallows it over the viewport.
- **#57** — `button_value` gives triggers their travel; `Rumble` plays on the pad, and a project
  running under the editor sends it host → editor through `HostOutbox` on the `ListMoved` reply.
- **#1672** — `PositionOnly`: a child that rides its parent's position and keeps its own rotation.
  Propagation, reparent, gizmo and Inspector respect it. A project system cannot be ordered between
  physics interpolation and propagation, so compensating from the game would wobble.
- **#1657** — Proxima's premultiplied fit is `0.19·α` at N·L = 0, where the light loop cuts: a 19 %
  step at roughness 1. The rough term now fades over the last ~9°. The slides validate to 89.5° only.
- **UI decided (#96, #280 rewritten):** one entity holds a `UiDocument` (`.kxml` + `.kcss`,
  `Overlay | World`); nodes are SoA inside the document on `TaffyTree`, not entities; a material per
  element; game code asks `doc.query`. Authoring, templates with overrides and the UI Builder are #280.
  The first HUD — the ball's speed and torque — is #96's smoke.

---

## 🎯 2026-10-26 — Play without stutter, a memory answer, and every dependency current

**What the user gets:** a camera that turns smoothly in Play, a jump with the timing the design asked
for, and a measured answer to "is the editor leaking?" — no.

### Play is lockstep with the editor (#1427, #1613)

The editor pulled snapshots as they arrived and the host woke on every input, so one presented frame
showed one, two or three host frames, and a camera turn stuttered. The editor's pull is now the
host's clock: one pull per presented frame, input rides the next pull, and a 100 ms ceiling covers a
stalled editor. Interpolation for a host over the network waits for #1604.

### Feel fixes found by playing

- **#1064**: the ride-height spring pushed against a falling body and added ~0.3 s to every jump; a
  descent guard lets the fall be a fall.
- **#1616**: the camera composer's share jumped from the ramp to 1 the frame the target stopped — a
  5° jolt. It is eased now.
- **#673** double gravity in shipped games, **#766** one press becoming several jumps, **#1425** a
  frame cap that never slept, **#647** a remote protocol with no authentication.

### The memory question, closed with numbers (#1589)

Measured with a `/proc` sampler, a census of every asset container and `dhat`:
the idle editor does not grow (120 MB flat for 7 minutes); Play/Stop adds ~20 MB over the first
cycles and then stops (<2 MB across 6 more) with RSS unchanged; the Rust heap is 72–80 MB and the
rest is the driver's own `malloc`. A bounded cache. Startup now identifies assets instead of
decoding all of them (#1618). Left: free heap kept after pipeline compilation (#1623) and the
caches the sweep does not cover yet (#1624).

### Every dependency current (#1621)

wgpu 30, naga 30, egui 0.36, egui_dock 0.21, rapier 0.36, kira 0.12, toml 1, syn 3 and 229
compatible updates. Held back with a reason each: egui 0.37 (egui_dock), glam 0.34 (rapier),
**ron 0.12** (102 s vs 0.74 s on a 7.9 MB scene). Every RON and TOML file in both repos — 314 and
209 — reads and re-writes identically under the old and the new versions.

### Next

**#1587** — the virtual shadow acceptance suite has not compiled since the page cell was split.

---

## 🎯 2026-10-22 — memory that comes back, and a VRAM figure that is not lying

**What the user gets:** the editor no longer grows while you work in it, switching scenes back and
forth costs the same the tenth time as the first, and the VRAM in the HUD is a number you can act on.

### The figure was a counter, so it could only be wrong upward (#1586)

`EngineVramTracker` was mutated by `add` / `sub` from nine places. A site that reported a growth and
forgot the shrink pushed it up forever; an allocation nobody reported was invisible. Both happened:
**the 128 MiB virtual shadow atlas was never reported at all** — 26× the 5 MB the HUD showed. Now
the figure is a sum asked of the owners once a frame (`device_bytes()` on the stage, the material
pipeline and the target pool), and forgetting is impossible because there is nowhere else to put a
buffer.

Shared on the way: `kooch_core::gpu::grown`, `buffer_bytes`, `texture_bytes`. The growth formula had
four hand-written copies — and a fifth inside a test that reimplemented the policy it claimed to
test.

### There was no unload path (#1589)

Loading another scene despawned entities and touched **no asset cache and no GPU pool**. Every free
path existed; nobody called them. Now one rule covers deletion, scene change and hidden renderers:
**a resource nothing has asked to draw for 60 frames is released** — the same rule the shadow page
pool already used. Measured on a scene change: meshes in the pool 13 → 3, textures 5 → 1, and their
decoded copies in RAM with them.

Textures were driven by the **AssetDatabase**, i.e. every material in the project, so they were
uploaded whether drawn or not. They are now uploaded on demand: `character_test` holds **5**, not 78.

Two bugs of my own were found by measuring the fix: a sweep that released but never compacted (7.2 MB
of holes for 170 KB of live meshes), and the sweep throwing away **every alpha-trim cut a second after
it was baked** — visually identical, so only the census could see it.

### The RAM leak: a profiler nobody was looking at (#1592)

~1 MB/s under a moving mouse. A census of every container came back flat; `mallinfo2` showed one
buffer doubling 7 → 15 → 31 → 62 MiB. A temporary `#[global_allocator]` that prints a backtrace when
a `realloc` crosses 8 MiB named it on the first run: `GpuScopes::end_frame` →
`puffin_bridge::report` → `GlobalProfiler::report_user_scopes`. puffin only empties its frame in
`new_frame`, which the editor calls only while recording; the bridge reported regardless. It now has
the gate puffin's own scopes always had. It grew faster over the Edit View because the editor redraws
on demand — **it was never the input, it was how many frames were drawn.**

### Freed is not returned (#1589)

After a scene change `heap_free` went 3 → 53 MB while RSS did not move: glibc keeps freed heap for
reuse. `kooch_core::memory::return_freed` calls `malloc_trim` once, only on a frame that released
something — 197 MB trapped beneath a live block went back to 1 MB in 4 ms.

| | before | after |
|---|---|---|
| bytes written per edit, 400 meshes | 417 600 | **1 044** |
| VRAM in the HUD | 5 MB, every scene | the real figure, moving with the scene |
| `heap_mmap` under a moving mouse | 0 → 62 MB, doubling | **0** |
| heavy scene, first vs last visit | — | **569 / 569 MB** |

### Still open

- ~108 MB of heap is a fixed cost of having **any** scene open, not yet attributed; most likely the
  driver's compiled pipelines, which no Rust-side hook can see (#1589 · 1g).
- Startup still decodes every image in the project into RAM (#1589 · 1c).
- `Vbuf64Stage` does not report its VRAM yet (#1586).
- The virtual-shadow acceptance suite has not compiled since the page cell was split (#1587).

## 🎯 2026-10-21 — a million entities, twice the shadowed lights, and four rounds of the same mistake

### The ECS stopped asking a map where a value is (#891)

`ComponentStorage<T>` was a `HashMap<Entity, T>` and the archetype stored identities, so a
two-component query cost **two hashes per entity** and every hit jumped to an address the prefetcher
never saw. The engine was archetype-indexed and HashMap-backed: it kept the matching benefit and
gave up the one that makes it fast.

| | before | after |
|---|---|---|
| query, 2 components, 1k / 10k / 100k | 18.8 / 19.8 / 29.3 ns per entity | **2.9 / 2.7 / 3.0 ns** |
| query, **1 000 000** entities | 66.55 ns — **66.5 ms, four frames at 60 FPS** | **2.98 ns — 2.98 ms** |
| spawn, 1 000 000 entities | **52.3 s** | **0.63 s** |
| 4 components, 100k | — | 5.31 ns (1.33 per component) |

Flat from a thousand to a million, and fragmenting the archetypes — one entity in 2, in 8, in 64
carrying a third component — costs nothing.

🔴 **The plan's last step was 51 hand edits and turned out to be none.** It assumed the insert sites
had to push a typed value into a column, because `Column::push<T>` needs the concrete type and the
archetype site has only a `TypeId`. But every site here writes the value *first* and changes the
archetype second, so the value is already in hand — it just has no name there. `AnyStorage::take_into`
is monomorphised, so the funnel promotes a value it cannot name. Not one insert site changed.

The map stayed as the **inbox** for a value whose archetype has not caught up with it; the column is
the home; the archetype change promotes it and drains the inbox. `get_cpu` returns a view that looks
in the column first, which is why six hundred call sites kept reading the truth.

Three things now make the old failure modes impossible rather than unlikely: `register_entity` is
gone (an archetype cannot change without the row moving), `ComponentStorage` is crate-private (a
value cannot get a second home), and `move_entity::take` is the only complete removal — three sites
were doing half of one.

### The shadow page table is two buffers, not one cell of six words (#1579)

Scaling `many_lights` past ~1 300 lights killed the renderer: the table wanted **294.8 MiB to index
48 KiB** of resident pages — 6 288× the thing it addresses — and past the device's binding limit
wgpu hands back an *invalid* buffer, after which every submit fails naming a label and no cause.
Four validation errors a frame, for ever, with the shadows gone.

🔴 The issue first prescribed the hash that `2a7ad5b7` had deleted for a measured reason: 10.4 ms of
shading against 0.884 ms for the whole shadow track, an open-addressed probe chain walked per pixel
per light. The scope was rewritten before any code. The table split by **which pass touches a word**
instead:

| buffer | words | read by |
|---|---|---|
| `shadow_page_read` | slot, content stamp, LOD hint | shading, marking, compaction |
| `shadow_page_work` | frame requested, listing, frame allocated | the page passes and the debug view |

The limit is spent on the widest of the two, so the ceiling doubled — **1 306 → 2 613** shadowed
lights in the editor, 2 613 → 5 226 in a build — and the shading reads a stride of three instead of
six, so one cache line serves five neighbouring pages where it served two. Past the ceiling the
count is now **capped** and said once, rather than the renderer dying in silence.

### A prefab has no identity to hand out (#712, half)

`is_bookkeeping` was consulted only on propagation's *removal* side, so the write side pushed the
prefab's own `PersistentId` onto every instance. 36 instances of one prefab logged **280 identity
clashes** on a single load. It survived since the engine rename because **the planning rule had a
second copy in the tests** — `plan_against` reimplemented it, so no test exercised the real
decision. Both now call one function.

### 🔴 The lesson: fix the file, not the line the log names

The same unfolded compute dispatch surfaced **four times** — `cs_compact`, then the two seat passes,
then `age_view`, which sits on the line *directly above* the two just fixed, in the same compute
pass. Each round cost the owner a smoke test.

What closed it is a test: `every_span_pass_folds` requires `@builtin(num_workgroups)` from any
`@compute` entry point that **bounds itself** on a view's span, because that builtin is the fold's
only ingredient. When it then flagged a fifth candidate that had been dismissed by reasoning, the
test was wrong and the code was right — `cs_lod_offsets` reads the span for a base offset without
being dispatched over it. The invariant is "bounds itself on", not "mentions".

Two smaller ones from the same day, both now written into the issue workflow: **`--all-targets`
hides dead code**, because a test counts as a user and `dead_code` never fires — a plain
`cargo build --release` found in two minutes what every check had called clean. And **features off by
default hide whole files**, so a green `--workspace` check is green over a subset; four sites shipped
broken that way and the owner found them on the first Rebuild.

## 🎯 2026-10-20 — the editor got five times faster, and a serde default broke an equality nobody was watching

### What shipped

**The performance arc, measured end to end on a 4,129-entity scene.** The owner reported a
drop past 4,000 entities and asked whether physics could be batched. It was not physics
(3.29 ms) and not the GPU (idle at 6.98 ms against 31.29 ms of CPU render). A `puffin`
capture named the culprit outright: **`editor: gather frame data` at 29.9 of 40.4 ms on the
main thread** — the Inspector's frame snapshot walking every entity, every frame, to display
one.

| | before | #1563 | #1564 |
|---|---|---|---|
| frame | 34.58 ms | 20.01 | **7.12** |
| render (CPU) | 31.29 ms | 19.21 | **5.55** |
| main thread | 40.41 ms | 28.00 | **7.76** |
| `editor: gather frame data` | 29.91 ms | 5.51 | **out of the top 25** |
| FPS | 29 | 50 | **140** |

**#1561 → #1563 — the snapshot is cached on revisions.** A tree that did not change and a
selection that did not move do not need a new snapshot per frame. **#1564** is the half that
made it work: the revisions were being bumped on pure *lookups* — `get_or_create` on an
existing archetype, `register_entity` into the same one, `get_mut` on a miss — so the cache
missed roughly one frame in five and the gather still cost 5.5 ms. Precision in a change
counter is not a nicety; an imprecise one is a cache that does not exist.

**#1087 → #1559/#1560 — the meshlet pool stopped leaking and stopped re-uploading itself.**
`register` was append-only and `replace_mesh` abandoned the old bytes: every rebuild leaked,
128 MiB and the render died. Now a first-fit free list with coalescing and alignment
(`Holes`), per-array dirty ranges (`Touched`), persistent GPU buffers and **ranged**
`write_buffer` instead of recreating six storage buffers whole on every edited frame.

**#1526 → #1557 — faces extrude along another entity's curve**, in three corrections. The
first two versions respected the shape and not the knots, and stayed green through both
because the tests used a straight curve from the origin — a test that holds nothing still is
a test that measures nothing. Rewritten to start at the face's own centre, and `sweep::ring`
is the reference the result has to match.

**#891 → #1566 — one way to move an entity between archetypes.** All 57 archetype sites
across five crates now go through `move_entity.rs`, behaviour unchanged. Written as a funnel
first *because* the direct attempt broke 24 tests: `Table::push_entity` claims a row, but
`Column::push<T>` needs the concrete type, so relocating and writing have to be one
operation — in one place.

**#1567 → #1568/#1569 — a block's geometry is derived where the world lives.** The step from
`BlockShape` to `Block.mesh` ran only in the editor, so with a project connected it wrote
into the mirror and nothing else: the parameters crossed the wire, the geometry did not, and
the project's next snapshot handed the old mesh back. Dragging a shape handle looked right
until the moment you let go. `sync_shapes` moved into `BlockPlugin`, before `sync_blocks`,
which builds the collider from what it writes.

**The editor's affordances, #1543/#1545.** Buttons that read as labels were not a styling
preference: sampling the screenshot's pixels showed the Inspector's background was *the same
grey egui fills buttons with*. Fixed globally in `style.rs`, and the panel that paints over
it is #1544. A reusable skill came out of the research rather than a one-off patch.

### The lesson

🔴 **A field added to a serialized type with `#[serde(default)]` does not break loading — it
breaks the derived `PartialEq`.** #1565 gave `BlockMesh` stable face ids. `sweep_sync` used
`current == *mesh` as its last word on whether anything changed. Every scene written earlier
loads with `face_ids` empty while `sweep()` rebuilds them filled, so the guard never holds:
a thousand corners down the wire on **every load**, a scene marked unsaved the moment it
opens, and a "Discard Changes" that reads as a no-op because the asterisk returns before it
can be seen leaving. Filed as #1570.

The same type had **three** answers to "did this change?" — two hashing geometry, one
counting identity, and nothing holding them together. That divergence is what let the bug in.

🔴 **And a derive is not an edit.** Marking the scene unsaved from inside the geometry derive
put an asterisk on a level nobody had touched. The gesture that changed the parameters is the
edit. `mark_scene_dirty` now names its caller, because reading the code has repeatedly not
been enough to find which system dirtied a scene on its own.

---

## 🎯 2026-10-18 — the curve finished the job: operations, a hollow tube, a bent mesh and a staircase

### What shipped

- **#1517** — one undo step per spline gesture. The symptom was *"tengo que hacer muchos Ctrl+Z"*, and the owner's hypothesis was that state was being saved every frame. It was not. 🔴 **The call order was the answer:** `sync_sweeps` runs at line 50 of `systems/render/edits.rs` and `apply_spline_handles` at line 77, so the mesh the curve implies flushes a frame *after* the edit that caused it and lands as a history step of its own. `rides_along` now says a `Block`'s `mesh` field belongs to the gesture before it — a swept mesh is not something the author did, it is what the curve they moved implies.
- **#1447** — the curve operations everything else is built from: `resample`, `subdivide`, `reverse`, `trim`, `fillet`, as pure functions over `&[Knot]` with a "Curve operations" header in the Inspector. `reverse` takes no `closed`, because a ring reversed is the same ring.
- **#1505** — a wall thickness, so a tube is a tunnel.
- **#1446** — a mesh bent along the curve, Blender's Curve modifier. The source asset is **read and never written**; the bent copy goes out under a Guid of the entity's own (`koochdfm`), the way a block's geometry does. Only positions and normals move: topology, the meshlet partition and the triangle bytes are untouched, which makes the deform exact and free of a remeshing pass.
- **#1531** — a deformed meshlet's `lod_error` scaled by how far that meshlet actually stretched, measured per cluster from the vertices.
- **#1152** — closed at last, both halves: the profile sweep, and now **steps**. One level step per span, placed by **arc length** and turned by the tangent. The rise comes from the curve's climb and the run from its plan, so straight, curved and spiral flights are the same component rather than three generators.

### What the owner decided

- **UE5 is reference, never source.** The owner's own framing: *"lo único que sacaríamos de UE5 es si optimizaron la técnica y nada más, porque Kóoch tiene su propio API y usa Rust, el código íntegro de UE5 no nos sirve."* The techniques are papers; Epic did not invent them. Read the papers, read UE5 to see what they measured, write Rust.
- **`Shape::Stairs` was not reused for stairs on a curve**, and the owner accepted why: it builds inside its own box (`width`/`rise`/`run`/`turn`/`core`) and its turn is degrees, not a path. There is nowhere to put a curve. Open, unfiled: whether the toolbar generator becomes a two-knot curve.

### What the deform taught

🔴 **`Frame::side` is left-handed with `up` and `tangent`.** `side = tangent × up`, so placing geometry with it mirrors the mesh. Use `frame.up.cross(frame.tangent)`. Four tests failed on this and **no bend test can catch it** — a bent mesh is supposed to move. What catches it is `a_straight_curve_is_identity`: a straight curve along the chosen axis must leave the mesh exactly where it was modelled.

🔴 **Walk the arc table once.** `arc::parameter_at` rebuilds it on every call; per vertex that is ten thousand walks of the curve for a 10k mesh. `arc::walked` once, then `arc::parameter_in` per element. The steps generator spaces treads the same way — spacing by `t` bunches them where the curve is tight, which is the one thing a stair may not do.

🔴 **Steps are separate boxes, appended rather than welded.** A riser shared between two treads is an edge four faces meet at: `Adjacency::of` reads that as a leak and the face tool selects two steps as one surface. Both of these were confirmed red before the fix went in.

🔴 **A bent cluster's cone is switched off, not recomputed** (`cone_cutoff = 1.0`). Its normals no longer share one cone, and a cone wrong by any amount culls geometry the camera can see — holes, with nothing reporting a fault.

### Still unmeasured

⚠️ The owner saw the meshlet pattern on a deformed mesh change with distance and reported it as changing with the **transform's** position rather than with each meshlet's. Reading the shaders says the LOD maths **is** per meshlet (`inst.transform * parent.bounds_center`). The live hypothesis is that the cut is group-coherent with the group structure inherited from a small source asset — **not measured**, and the issue stays unwritten until the `MeshletIds` reading arrives. #1531 is a different fault and does not explain it.

### Next

**#1534 — the material a sweep's block never gets.** The owner's order for tomorrow, said as a list: **#1534 → #1528 → #1526 → #1112**. A block spawned from the toolbar goes through `spawn_block`, which gives it the prototype grid; a block a curve fills in goes through `sweep_sync::request()`, which does not. Two spawn paths deciding differently about the same thing — the drift `block_components()` exists to prevent. 🔴 The default may only be written when the renderer has **none**, or every rebuild erases the material the author chose.

After it: **#1528** curve primitives (circle, arc, spiral — the spiral is the exact caracol the steps generator now has to be dragged into by hand), **#1526** extruding a face along a spline, and **#1112** the lattice cage, which is the endgame the owner named and which stands on `eval::frame` and `deform::rebound`.

---

## 🎯 2026-10-16 — the blockout is the scene, and the sweep is a tool you can use

### What shipped

- **#1452** — **a block's geometry lives on its component.** `Block { mesh: BlockMesh }`, reflected into the scene, migrated once from whatever `.block` a pre-#1452 scene names. Every path that addressed a block by `source: Guid` now addresses it by `entity`: picking, bounds, the undo command, the remote inverse, both spawn paths, the sweep. `announce`/`save`/`save_source`/`write_block` are gone — saving the scene is what saves it. Two blocks copied from each other diverge when one is edited, which was the point. **This deleted three open bugs instead of fixing them** (#1503 a guid sent as a `String`, #1504 a file bouncing between editor and host, and the Asset Browser's "New Block Mesh" entry, which made a file nothing could name).
- **#1501** — **angle-based smoothing.** A corner averages the faces meeting at its position that sit within 60° of its own. A swept tube reads as round; a box keeps its edges, a square profile keeps its four corners, the caps stay separate from the walls. UVs still project along the **face** normal — an axis that swims along a curve stretches the texels it exists to keep square.
- **#1499** — the sweep's project is handed in, not read from a table the frame is holding.
- **#1511** — `Block.mesh` and `source` are `#[reflect(hidden)]`: reflected, never drawn. A thousand rows rebuilt every frame in an immediate-mode panel, for values only the tools write. Block edits undo, with the before-state off the action.
- **#1513 / #1515** — the mirror leaves alone the entity the author has his hand on, and the sweep sends the mesh **the gesture built** rather than whatever the world holds a frame later.

### The shape of all four bugs

**A value was already in hand, and the code asked a shared world for it instead.** Four times, in four different crates, with four different symptoms — no project, an undo that does nothing, a flickering knot, a mesh that snaps back. Worth naming, because none of them looked alike from the outside.

🔴 And the measurement that ended it: `entity` in the sweep's log line. It never changed across a thousand rebuilds, which ruled out the mirror and left the revision. Three hypotheses had failed before that — one of them a wrong diagnosis of mine (#1495) that blamed a process which does not even link the crate that was logging.

### What the owner decided

- **Baking goes to a meshlet, not to a `.glb`** (#1507). A `.glb` would have to be parsed and meshletised at startup, which is the exact cost baking exists to remove. glTF stays an explicit export for an artist.
- **#1509 deforms, it does not chain.** Rigid modules tear on a tight curve; the ask was *"sin que se rompa"*.
- **#1506 and #1509 share the weighted list and `hash(revision, index)` seeding.** Without a stable seed a rebuild reshuffles the forest and a knot moved a millimetre moves every tree.

### Next

**#1505 — a wall thickness on the sweep, so a tube is a tunnel.** One field, `wall: f32`, zero meaning solid. Two rings per span, annular caps, the thickness clamped under the smallest radius on the curve. The crease from #1501 keeps the 90° lip sharp with nothing to author. After it: **#1507** baking (which now has something to bake from), then **#1508** per-face materials, which is what makes a blockout readable rather than a grey lump.

⚠️ **#1517** — one small jump still survives on release. The mirror stops holding the entity the moment the drag ends, and the first snapshot after that is a round trip behind. Measure before writing: a fixed delay that guesses wrong is a different flicker.

*(Superseded 2026-10-18. #1505 and #1517 are closed; the Next that counts is the one above. #1517 was not the mirror's timing at all — it was the order `sync_sweeps` and the handles run in.)*

---

## 🎯 2026-10-15 — the placement works, and Play stopped showing the editor's guess

### What shipped

- **#1469** — a handle set fits what it is editing. `AxisMask` per mode: a selection declares which axes mean anything to it, and a mode nothing accepts is greyed out rather than drawing three rings that turn nothing. Rotate on a knot is **re-aimed**, not dropped — one ring about the curve's tangent, driving `roll`, because `roll` is one number measured about that axis.
- **#1472** — a placement always aligns. The `align` field is **gone**, not re-defaulted: a run laid along a curve follows it, and "along the curve but ignoring its direction" is not a mode worth a branch, a checkbox and a hash input. It had defaulted to `false`, which threw the curve's whole frame away — and a knot's `roll` lives only in that frame, so banking a curve rebuilt the run and moved nothing.
- **#1481** — a placement retries until its prefab loads. The one that made the feature look broken.
- **#1478** — propagation leaves a placement's copies alone.
- **#1482** — Play shows the game, not the editor's own copies.
- **#1486** — the entity you are watching answers in full.
- **#1474**, **#1475**, **#1480** — the snapshot, the World tree, the held world.

### The question underneath all of it

**Which of the two worlds is the truth?** The editor runs its own schedule; a connected project runs its own. Both ran `place_along_splines`. Every fault in this session is an answer to that question, right or wrong:

| Fault | Which world won, and whether that was right |
|---|---|
| Two runs of crates in Play | Both. Nobody had decided. |
| #1474's filter | The editor's — **wrong**, and it hid the game for a whole session |
| #1482's `Mirrored` | The project's — right, and now written down |
| #1486's streaming | The project's, per selected entity |

🔴 **`Mirrored` is the generalisation**, in `kooch_core` beside `Playing`, because it is a fact about the *world* and not about the editor: `kooch_ecs` reads it without knowing what a remote session is.

### Ephemeral means one thing, and it had quietly meant three

`EphemeralComponents` was being read as "not written to a scene file", "not sent over the wire" and "not despawned on load", depending on who asked.

- **Not written to a file** — the original meaning, and the right one.
- **Not sent over the wire** — #1474's mistake. An editor that cannot see the project's entities cannot show the game.
- **Not despawned** — what `EditorOnly` wants and `Placed` inherited by accident. Still true, still unwanted; noted, not fixed.

### What streaming costs, and why there are two routes

A declared type is read from **every entity carrying it, every frame**. Right for a dozen characters, wrong for four thousand crates — and the author can read one entity at a time anyway. So #1486 added the selection route: **the entity you have open answers in full**, declared or not, bounded by the selection rather than by the scene. Declaration stays for what is watched without being selected, and `CharacterPlugin` declares the five its systems write — beside the systems, because it describes what *gameplay* changes and the editor loads the components with none of it.

⚠️ **Neither route is measured.** Both went into the Play path this session on reasoning alone. #1450 is the scene that would give the number.

### Performance and leaks, found while fixing the above

- `poses_of` walked the whole query to find **one** placement, inside the loop over placements — quadratic in the number of curves, worst exactly at scene load when every one of them changes at once. Now one walk for all the changed ones.
- #1474 put a `Vec` allocation and a sort **per frame** inside `list_moved`, the method that exists to avoid 38.9 ms of work. Removed with the filter.
- The reported-failure set is dropped alongside its run: a set that only grows is a leak however small each entry is.
- **Noted, not fixed:** `WorldSnapshot::capture` stores a placement's copies in full though they are regenerable from the curve.

### Next

**#1447 — the curve operations everything else is built from.** Chosen over the mesh-deforming half the owner asked about first, because it holds the **per-point radius**, and that unblocks three things already written down: the taper on #1152's sweep, the knot's scale gizmo (#1469 left it waiting on exactly this field), and the tree generator — Blender's is a curve, not a separate system.

#1446 (deform a mesh) is `priority:high` and **needs a decision before anyone writes code**: baked at authoring time, or deformed at runtime through #1180's vertex offset. Two features with one name and costs that are not comparable.

---

## 🎯 2026-10-08 — the spline exists, and four ordering bugs taught more than the feature

### What shipped

- **#1261** — a `Spline` component and its evaluation. Cubic Hermite, three tangent modes (`Auto` Catmull-Rom, `Aligned`, `Broken`), **arc length** (the half `t` cannot answer: equal steps of the parameter are not equal steps along the path), **nearest point** (coarse samples then golden-section — the derivative of a distance to a cubic is a quintic), and the frame.
- **#1433** — every gizmo affordance holds its size on screen. Measured **along the view axis**, not straight-line: a handle at the edge of the frame is further from the eye, and sizing by that grows it as the camera turns.
- **#1441** — a selected knot takes the transform gizmo, for axis and plane constraints a camera-plane drag cannot give.

### The dependency rule, run first and worth recording

| Crate | Evaluation | arc-length | nearest-point | RMF | glam |
|---|---|---|---|---|---|
| `bevy_math` 0.19.1 | Bézier, Hermite, Catmull-Rom, B-spline, NURBS | ❌ | ❌ | ❌ | **^0.32** |
| `splines` 4.3.1 | keys + per-segment interpolation | ❌ | ❌ | ❌ | ❌ |
| `stroke` 0.3.0 | Bézier/B-spline const-generic | ~ | ❌ | ❌ | ❌ |
| `kurbo` | complete, **2D** | ✅ | ✅ | n/a | ❌ |

🔴 **`bevy_math` requires `glam ^0.32` and this workspace is on 0.33** — two incompatible `Vec3` types and conversion at every boundary. Not drop-in, and not ours to fix. Verdict: study the source, write it here.

### 🔴 Two things that are not preferences

**The frame is parallel transport, never Frenet.** The Frenet normal is the curvature direction and **inverts through an inflection**. For a swept mesh that is a glitch; for #1429, where that up *is* which way is down, it throws a character off the road in one frame. Sabotaging one for the other inverts the up mid-curve, `[-0.83, 0, 0.55]` → `[0.83, 0, -0.55]`, and the test catches it.

**AoS for the knots, against the SoA default**, and the rule is the justification: evaluating a segment reads one knot and the next *in full*, so parallel arrays would turn one cache line into four. The layout follows the access pattern, which is what the rule says rather than "SoA always".

### 🔴🔴 What it actually taught: four bugs, one shape

Every one found by the owner's smoke test, none by me.

| Bug | Two systems, one state |
|---|---|
| Added knots kept landing on the origin | The hook sat in the sink that does not run with a project connected. `apply_actions` has **two** and the remote one `return`s. **I put it there twice.** |
| Transform handles unclickable at distance | Pick threshold scaled in three pickers, not the fourth |
| Plane handles unclickable | Drawn with the scaled extent, picked against the raw one |
| Gizmo axis deselected the knot | `spline_handles` runs first and cannot tell a gizmo click from an empty one |

**Not one was visible from a unit test.** Every function was correct in isolation; my tests stayed green through all four while the feature was broken. **That is the signature** — a green suite against a failing smoke means the bug is in the integration — and I ignored it four times. What finds these is reading the call order, which I reached for *after* the smoke test every time.

### Also fixed

- **`filled_arrow` panicked on any arrow under 12.5 cm.** `clamp(0.05, length * 0.4)` puts min above max below that length, and the guard above only rejected sub-0.1 mm. Latent since the function was written; screen-scaled arrows were the first caller short enough to reach it, and it **took the whole editor down** on any scene holding a spline.
- **`Broken` with an unfilled `arriving` flattened the segment** and buried its grip under the knot's, where the picker could never give it to you. An authored vector left at zero is a field nobody filled in, so it falls through to the mirror.
- **The guide grid faded around the camera**, not the pivot: its reach is `step * 100` from the *eye*, so past that it was gone before reaching the point it was drawn for.

### Next

**#1435** — snap a drag to the surface under it, for transforms and knots, labelled `next-session`. It is the depth a camera-plane drag cannot give, taken from the scene instead of from orbiting. Then **#1436**, the Edit View showing a tool's commands: the editor already has `E`, `W`/`E`/`R`, `F` and `Ctrl`-snap and nothing on screen says so.

---

## 🎯 2026-10-07 — the rig stopped stuttering, and a shake that five hypotheses did not find

### What shipped

- **#1316** — a `PrePhysics` stage. Hierarchy, transforms and collider geometry resolve before the step, so a measurement inside the fixed stages is no longer a frame stale (#1315). `world_of` reads `GlobalTransform` rather than walking `Parent`; scale stays the product of local scales, because a `GlobalTransform` is a `Mat4` and its `scale()` is documented as approximate.
- **#1254** — `LensOverride { fov, near, far, dutch }` on the vcam. Named "Override" for the reason the whole feature exists: **a vcam is not a camera, it asks for a lens**, and not every camera needs one — all thumbs are fingers.
- **#1402** — every camera component draws in the Game view, not only the Edit view, so whoever sets a rig up can see what each field does to the picture.
- **#1413** — the brain transposes, the vcams only compute. `update_camera_states` fills a `CameraState` and writes only that vcam's own transform; `brain_transposes` elects, blends, applies dutch and shake, and is the single writer of the camera.
- **#1415 / #1423** — a body is drawn where the last step left it, interpolated at `render_alpha`, and those poses are published before the rig reads them. A teleport past 2 m is a cut, not a slide. `propagate_subtrees` publishes only the moved roots and their descendants.
- **#1255** — impulse and shake, with Cinemachine's `s_StandardShapes` keyframes and cubic Hermite, **tangents scaled by span**.
- **#1419 / #1421** — a landing fired on nothing, then on everything. The capsule is a floating one and never touches the floor, so `ContactForce` could not fire; and `Footing::stands()` is `Ground` only, which a staircase flips constantly.

### 🔴 What it taught

**A defect that another defect was hiding.** The rig on the fixed clock hid that bodies step; fixing the clock exposed the bodies; moving the clock exposed two bugs in `settled`. No plan orders these correctly, because each one is invisible until the one in front of it is gone. The only way through was a smoke test between every pair.

**Determinism is paid for where it is collected.** From one question — *"¿por qué usaríamos un damp determinista para la cámara que ve el jugador?"* Physics yes, camera and UI no, and with no multiplayer on this roadmap the fixed step for a camera bought nothing and cost a visible stair.

**Presence is the statement — for alternatives that exclude each other.** #1397's rule got applied where it did not belong, and setting up one landing effect took three components. The rule is for things that cannot both be true, not for fields that travel together (#1421).

**🔴 Five failed hypotheses on one bug, and the method was the bug.** The shake while rotating *and* moving is still open (#1427). Ruled out: system ordering, feedback through `horizons.carry`, two damps in series on the rotation, the composer's `share` switching binary (`STILL` is `1e-5`, far too small to alternate), `compose` running twice, and frame-time jitter. I merged a fix for the last one. **It never ran** — `FrameCap` sets `WaitUntil(deadline)` and then calls `request_redraw()`, which winit delivers on the next iteration without honouring it, so the loop never slept and the frame stayed at 4.95 ms (#1425, reopened). The arithmetic was sound and the cause was elsewhere; the only durable evidence came from the owner using the engine — *"solo sé que el problema es con RotationComposer"*. **At the second failed hypothesis on a visual bug, stop and instrument.** A hypothesis is free for me and costs a compile-and-play cycle for the owner.

**🟢 Which does not retract the cap.** This file measured it on 2026-08-20: capped at 72, the max frame falls from **47.09 ms to 15.25**, and *"the cap also fixes the pacing"*. The idea was already validated on the handheld — what failed on 2026-10-07 was one implementation of it, in the editor's loop.

### Filed

- **#1427** — the shake, with all six things ruled out written down so nobody re-derives them, and the instrument named as the next step rather than a sixth theory.
- **#1428** — entities placed along a spline. Unity's `Spline Instantiate`: it writes transforms and generates no geometry, which is why it should not inherit the `priority:low` of #1092's mesh half. The decision it turns on is in the body — persist the instances into the scene, or regenerate them on load.
- **#1429** — gravity along a spline, so **a path can carry its own down**. Two variants in one component: towards the nearest point (cylindrical, walk around a cable) and against the frame's up (the same vector across the road's width — loops and ribbons, which the nearest-point variant cannot do without sliding everyone to the centreline).
- **#1261 widened** — chaining splines with the tangent carried across the join, and 🔴 **the frame must be rotation-minimising, never Frenet**: the Frenet normal flips at an inflection, which is a visual glitch for #1152 and throws a character off the road for #1429.

### 🔴 Corrected

**Blocks do collide.** I claimed #1386 blocked the blockout slice; that was inferred from an issue body, not from the running engine. The owner builds the collision mesh by a separate path and it works. #1386 is a failing test and a second route to the same answer — #1091 is the issue that actually discusses whether the route in use is the right one. #946's body is fixed.

### Next

**#1261**, the spline primitive, labelled `next-session`. Nothing in this engine is a curve, and five features wait on the same missing base. Before writing one, the dependency rule applies: evaluate `bevy_math::cubic_splines` and the `splines` crate — the likely gaps are **arc-length parametrisation** and **nearest-point**, and neither is optional (arc-length is what makes #1428's even spacing possible, nearest-point is what #1429 and #1262 query every frame).

---

## 🎯 2026-09-21 — the camera rig feels like one

### What shipped
- **Input:** mouse motion is a control path read as a velocity (#1267), with cursor capture; roll-a-ball turns its camera from mouse and right stick (roll-a-ball#22/#23) and sprints (#24).
- **Editor:** Ctrl+P plays and stops, the Game/Edit views come forward and the cursor follows (#1270); a prefab edits project components (#1268); Ctrl+S saves the active scene to its own file and Save As opens beside it, every outcome in the Console (#1277).
- **Render:** the sky no longer kills transparency — colour and coverage stay premultiplied through the blit (#1269).
- **Gravity:** every source has a priority that suppresses lower ones inside its reach (#1271); `PointGravity` is `radius` + `falloff`, migrated by alias (#1272).
- **Character:** `Sprint.toggle` — a press starts it, stopping ends it (#1278).
- **Camera rig (#1250):** `CameraCollision` sweeps a sphere and returns on a tween (#1275, #1276, which also made `kooch_ecs::tween` global); `CameraFraming` dead/soft zones drawn over the Game view (#1281); `CameraLookahead` (#1285); every time field is `*_duration` and exact (#1283).
- **Versioning:** pre-1.0 shift in the bot (breaking → minor, feat/fix → patch) and a body marker, because a label races the `opened` event (#1273, #1274).

### 🔴 What it taught
- **A setting named in seconds must last those seconds.** An exponential "time constant" closed 63% in the stated time; renaming it did not fix it. `Chase` restarts from the current value whenever the goal moves, so it arrives exactly `duration` after the goal stops, at any frame rate. Ease-out is fixed: an ease-in never leaves a moving goal.
- **A widget that reports a change on draw is a write on select.** `0.2f32` snapped to a 0.01 step in f64 is not `0.2f32`; selecting a vcam dirtied its scene. `idle_tests` draws components with no input and fails on any edit.
- **A silent cancel reads as a broken save.** The dialog was rooted at a folder that does not exist, so the portal opened elsewhere and closing it said nothing.
- **Check the branch head after the version bot runs, before merging** — `feat!` produced 1.0.0 once.

### Filed
**#1279** `kooch_locomotion` (Grounded, Touching, Jump, Sprint for any body — vehicles), **#1280** a character that rides, grips and bounces off what it stands on, **#1284** scaled, unscaled and per-entity time.

### Next
1. **#1258** — orbit from input and recentering (a target at rest drifts back to `screen` after a while).
2. **#1260** zones that switch the rig, then **#1261 → #1262** splines and rails.
3. Candidate, not filed: edit camera components while playing (today every world edit is refused in Play, and zones are tuned by looking).
4. Still open and unscheduled: **#1247**, **#1249**, **#1240**.

---

## 🎯 2026-09-20 (later) — a frame is a list of cameras, and a region decides the look

### What shipped
- **#1245 — #1220 closed.** A light lights the layers it names, tested per pixel at the top of `inti_light_lit`, and casts only what `shadow_layers` names, rejected in that light's own cull — cascades, spot maps, cube faces and the virtual pages alike. 🔴 Both shadow machines **cache**: a mask edited in place kept the old shadow on screen until `CubeKey` carried it and the page machinery was released when any mask changes.
- **#1246 — #1221 closed.** Camera stacking: a base camera owns the image, every `overlay` draws over it in priority order, each a view of its own with its own culling mask and temporal history. The composite is the blit that already existed, because the stage leaves alpha at 0 where nothing was drawn. 🔴 **SGSR 2 wrote alpha 1 over the whole image**, so an upscaled overlay composed as an opaque black plate with the base gone — alpha is coverage, and every pass that rewrites colour has to carry it.
- **`CameraBrain`** — a virtual camera drives the camera that *declares* it. "The highest-priority camera" was the rule while a frame was one camera; with a stack it handed the rig to whatever overlay outranked the base.
- **#1248 — #1222 closed.** Post-process volumes: the shape is a sensor collider, the solver is the gate, `SensorOccupancy` is the stay between its arrival and its departure, and the depth is the blend — smoothstepped, in metres, folded over the scene's own stack in priority order by Unity's rule, so a volume can turn an effect **down**.
- A region **authors itself** (a fixed sensor that reports, from the component alone), **is every collider under it** (the solver's compound, deepest answers), and is measured **without a solver** where one does not exist — the editor runs none.

### 🔴 What it taught
- **A feature gated on a runtime resource is dead in the editor.** The editor adds the components-only physics plugin: no solver, no events, nothing to fill an occupancy. Components cross the wire; resources do not. A volume worked in a built game and nowhere an author could see it.
- **Three silent switches in a row.** A sensor needs a body to exist, `sensor` to overlap, `collision_events` to be heard — and each one fails without a word. Rapier's default pairs also leave out `KINEMATIC_FIXED`, so a fixed trigger never heard a kinematic character.
- **Measure in the units the author types.** The depth was in shape units and the blend distance in metres: every scaled region blended by its scale factor too fast, and only a box at scale 1 agreed.
- **A test that passes under sabotage is not a test.** The upscaled-overlay case passed while the bug was in, because it only asserted the base survived — an overlay that composed *nothing* satisfies that.
- **`draw_ranged` returned the change rather than whether it drew**, so every ranged field in the Inspector drew a slider *and* a drag value, every frame nobody touched it.

### Next
1. **#1415** — a body is drawn where the last step left it, not where the frame is. `physics_writeback_system` has no interpolation, so a dynamic body's drawn position changes once per fixed step while the frame is drawn at whatever the display does. 🔴 Putting the camera back on the fixed clock is NOT the fix — it trades one stutter for the other and loses the input fix; the body is what is sampled wrong. `Time::render_alpha()` already exists with no consumer. The interpolated pose is for DRAWING only: gameplay, physics queries and the camera's target lookup keep reading the simulated one, or a query answers about a place the body is not.
2. **#1255** — impulse and shake: sources that emit, a listener on the vcam with distance falloff, and a curve rather than a random walk so two players see the same shake. Applied **after** the pose and never into it, or the damping remembers it. `ContactForce` events already exist to drive a collision impulse source.
3. Then **#1260** → #1261 → #1262. Loose and relevant: **#1266** (mouse look, which completes a `CameraOrbit` that only reads stick) and **#1358** (cancelling a build kills `cargo` and nothing it started).
2. **roll-a-ball#22** — the camera has no input bound to it at all: mouse and right stick, in the test project, which is where the rig is judged.
3. Open and unscheduled: **#1247** render texture cameras, **#1249** an overlay that keeps the base's depth, **#1240** transparency on the fragment path.

---

## 🎯 2026-09-20 — transparency finishes, and a layer is something a camera can refuse

### What shipped
- **#1234 — #452 step 2** — masked materials raster in a bin of their own, as Nanite bins a programmable raster: one pipeline per masked shader composes `surface()` and discards below `alpha_clip`, on both visibility buffers, with the shadow bake read as a hard cut. A transparent shader can clip too: what falls below the clip takes none of the pixel's four layers, and the rest blends as it always did.
- **#1236, #1239 — #452 step 2b** — a coverage that cannot move becomes geometry. The alpha is baked once over its uv square, and the mesh is cut down to a **hull** around it: deliberately coarse, always wider than the coverage, with the material still cutting per pixel inside. Tracing the alpha exactly cost 63 triangles for a rounded rectangle; the hull costs 15 and drops 58% of the fill. A budget refuses the cut when it would cost more than it saves.
- **#1241 — `transparent_unlit`** — the blended kind no light touches, for fire, energy and particles. Every router now asks `ShaderKind::blends()`.
- **#1238 — #1237 closed.** Noise tiles: a `tiling` input wraps the lattice before it is hashed, so a uv that comes back to itself — a tiled texture, a full turn of polar coordinates — has no seam. Simplex refuses it rather than lying about its skewed lattice. The seam is measured off the GPU by baking the surface over its own uv and comparing the step across the edge with the steps inside.
- **#1242 — #1218 closed.** Named render layers: 32 names in a project's `.layers` file, edited as a table, read by a renderer's mask and by a collider's four group masks alike. `#[reflect(layers)]` marks a field, and the Inspector draws a dropdown that says what the mask holds.
- **#1243 — #1219 closed.** A camera draws the layers it names, rejected in `skipped()` — the one place every cull path already asked whether an instance is this view's. Shadows are not filtered by it: they belong to the light.
- **Debug views cover the window**, and a **Wireframe** view — with a variant drawn over the shaded frame — makes a polygon budget something you can look at.

### 🔴 What it taught
- **An optimisation that traces the alpha is not an optimisation.** The first cut followed the contour exactly and turned a two-triangle card into sixty-three. What saves fill is a hull of a dozen corners that *contains* the coverage; the material keeps cutting inside it. Dilate by a margin, simplify by no more than that margin, and the containment is a property rather than a hope.
- **A number in the log is the difference between "it works" and "is that good?"** The trim's line now carries the share of the fill that is left.
- **An immediate-mode field rebuilt from its model every frame cannot be typed into.** The layer names could not be changed at all until the in-progress text lived in the widget's own memory.
- **Asking a response for its focus inside `data_mut` deadlocks** — the same lock, ten seconds, then egui's own detector.
- **The editor is where a graphics feature is judged**: three of this session's bugs were found by looking, and the tests were written afterwards to keep them found.

### Next
1. **#1220** — a light lights and shadows only its layers, tested per pixel in the shade and per caster in the page raster. The issue asks for the cost to be measured on the OneXFly.
2. **#1221** camera stacking, **#1222** post-process volumes — the rest of the layers block.
3. Then: the camera system's own audit, which is what the layers block was a way into.
4. Open: **#1240** — transparency on the fragment shading path, which asks first whether that path is ever shipped.

---

## 🎯 2026-09-19 — the post-process ships, the graph edits, panels leave the window

### What shipped
- **#1206–#1208** — post-process shaders kept out of the surface pipeline cache, a quiet console, a project's dependencies optimised in its dev build (the editor runs the project in dev), and scalar graph outputs splatted (`colour × Float` was red).
- **#1210 (#1209)** — `PostEffect { material, enabled, weight }`: each effect switches and blends on its own. Reflection gained lists of structs (`ReflectValue::Struct`, `FieldMeta::fields`, `#[reflect(bare)]`).
- **#1212 — #1201 closed.** The game window draws into a pooled target when a stack is active and copies the result onto the swapchain; the graph panel previews a post-process over a generated test image.
- **#1213, #1214 — #1211 closed.** Shader Graph undo/redo per document, copy/paste/duplicate, shortcuts with an on-screen sheet, groups with explicit members that fit their nodes, renamable in place, and notes. egui-snarl is an in-tree fork (`crates/egui_snarl`, licences and `KOOCH.md` kept), updated with `update_egui_snarl.py`.
- **#1215 — #1196 closed.** *Open in window* on any tab: the panel becomes an egui immediate viewport of the main context in a native window, keeps its state, draws at that monitor's scale, and docks back to the leaf or split it came from at its old size. Torn-off panels are saved with the layout. `kooch_window::ExtraWindows` lets a system ask the event loop for a window.
- **#1215** — `TargetPool::end_frame` frees targets unclaimed for three frames.
- **#1216** — the Game view renders at Free (its panel) or any display resolution, letterboxed to fit. `DisplayModes` is published in the editor too; a game changes its own resolution through the `Resolution` resource.
- **#1197 closed, not planned** — an R64 view never allocates Hi-Z pyramids, so nothing is retired on resize.

### 🔴 What it taught
- **egui backends own three defaults eframe sets for you**: `set_embed_viewports(false)` (otherwise a viewport is a window *inside* the main one), a nested pass must carry the main pass's `max_texture_side` (a different one rebuilds the font atlas under the main window and garbles every font), and a secondary surface must not present FIFO (two vsync waits halved the frame rate).
- **A pool that never destroys is a pool that leaks on resize.** Reuse by descriptor settles a steady view at one target and a dragged one at hundreds.
- **egui menus close on a click inside by default** — a text field in a context menu needs `CloseOnClickOutside`.
- **Two visible views cost two renders.** Game and Edit side by side is 200 → 80 fps at full-screen size; a fixed lower Game resolution is the lever.

### Next
1. **#452** — transparent / alpha clip, starting with the forward pass as an ordered system.
2. Open: several panels in one OS window (a dock per window, with *Move to window ›*) — waiting on a decision.
3. #1195 — the graph preview's size and rotation.

---

## 🎯 2026-09-18 — a pass is a system, and the graph writes post-processes

### What shipped
- **#392 closed.** `Order::before/after` by system name, sorted at registration; `graph/` deleted; `GpuSystem::record(frame, encoder)`; the game frame as `prepare_frame_system` → `render_meshlets_system` → `present_frame_system`; `TargetPool` by descriptor; `kooch_plugin_render` + `engine.add_pass`.
- **#1189** — the Inspector could write a material over another asset; the detail now carries its guid.
- **#1179** — `unlit` kind, picked on the Output node.
- **#1201 (part)** — `post_process` kind, Scene Color node, `PostProcess` component, applied in the editor's viewports.
- **#1204** — post-process stacking; `ReflectValue::List`, `#[reflect(alias)]`, a list widget with reorder.

### 🔴 What it taught
- **A pool that waits to reuse must be told when a frame ends, and one caller forgot.** The wait bought nothing — the pool never destroys a texture — so it went, and the pool now shouts past 32 textures.
- **Tests the author cannot run prove nothing to the author.** Every graphics feature ships with a way to see it in the editor.

### Next
1. Smoke two stacked post-processes: the author's, and a **PS1 look** built in the graph — low resolution (pixelate by snapping the Scene Color uv), 15-bit colour (5 bits per channel), 4×4 Bayer dithering. Vertex jitter and affine texture warping are *surface* effects, not post-process ones (#1180 vertex offset).
2. **#1201** — the game window (the swapchain image is not sampleable, so the same pooled detour) and a preview of the kind in the node panel. Until then a post-process does **not** show in a built game.
3. **#1197** — Hi-Z pyramids leak on the R64 path at every resize.
4. **#1196** — panels as real OS windows, movable to another monitor and dockable back. Not small: this editor drives `egui-winit` + `wgpu` itself, so each window is its own surface, egui state and present.
5. **#452** — transparent / alpha clip, starting with the forward pass as an ordered system.

## 🎯 2026-09-17 — #1159 closed, and what a shader costs is measured on the handheld

### What shipped
- **Nodes**:
  - typed parameters and constants (#1170);
  - outputs whole and per channel;
  - the noise kit (#1175);
  - a UV category (#1176);
  - pins with width suffixes, Unity port colours, tooltips and category-tinted headers (#1177).
- **Measured shader cost** (#1185):
  - `GpuScopes::begin_in` times inside a pass, and `totals()` sums by label;
  - both shading paths open a `shader <guid>` scope per material;
  - the graph header shows `N nodes · X ms GPU`, and the Profiler's Shaders (GPU) table reads the local frame or the game's over the network. Tested on the OneXFly.
- **Scene features in builds** (#1187, PR #1188): `build/scene_features.rs` reads every scene's `kooch_*` component types against the project and engine `[features]`, and adds the missing `kooch/<feature>` to `game` on project open and at build start. `bump_version.py` now retags the root package and stale lock entries.

### 🔴 What it taught
- **A smooth minimum must be symmetric.** IQ's running polynomial blend depends on the order cells are visited, so F2 and the border tore where cells swapped. Measured on a numpy port before touching WGSL: log-sum-exp over 5×5 holds slope ≤1.01 up to k=0.12, and past that the 5×5 window itself tears.
- **An unknown component in a shipped scene is a missing level, not a warning.** The load is correctly non-fatal; the failure is that nothing upstream stopped the build.
- **A frame's selection and a frame's detail are two different frames** (#1189). The Inspector sent a material edit with the next selection's guid and overwrote a shader. A handler that writes files must check the asset type it was given.
- **A test that passes under sabotage matched the wrong line**: the on-disk features test found `"kooch/blockmesh"` at the end of the `editor` line. Now it checks the `game` line.

### Decided
- **Shader kinds get an epic, #1178, with one issue per kind**:
  - unlit #1179;
  - transparent #452;
  - compute scatter #1181;
  - sprite #1183;
  - particles #1184, with Start and Process graphs as in Godot, compiled to #1115's simulation;
  - vertex offset #1180;
  - and a grass shader #1182 as the proof.
- **There is no geometry kind**: WGSL has no such stage, so compute plus indirect draw does its job.
- **Everything must work on a dual-contouring planet**:
  - the local up is `gravity_up`;
  - no heightmaps, no terrain UVs (use triplanar);
  - coordinates relative to the chunk or the floating origin;
  - particles obey `kooch_gravity`'s sources, evaluated in WGSL and pinned equal to `gravity_at` by a test.
- **Wind (#978) is four layers**:
  1. a planetary cubed-sphere;
  2. analytic curl noise;
  3. painted local flowmaps and bounded 3D flow fields, imported from `.fga` or `.vdb` with Blender as the free reference source, plus calm zones;
  4. a camera cascade that is visual only and never feeds physics.

### Next
#1189, then #1179 unlit.

---

## 🎯 2026-09-16 — the shader graph became a tool

### What shipped

- **#1166 — the node library.** 47 nodes, grouped in the menu: Input (including **Time**), Math, Vector, Effects (fresnel, normal-map unpack, panner, rotator, tiling, desaturate, blend modes, noise) and Shapes (circle, rectangle, ring, polygon, checker). WGSL helpers are written into the file **only when a node asks for one**, so a generated shader carries nothing it does not use.
- **#1167 — navigating it.** The view follows its panel, a minimap (Godot's `GraphEditMinimap` shape: fit the bounds, never stretch), and auto-arrange after Godot's `GraphEditArranger` — layer by longest path, order each layer by the median of what feeds it. Its inner-shift and block-placement passes are left out: they earn their keep on graphs far larger than a shader's.
- **#1169 (open) — the preview.** The graph's shader on any of `Primitive::CANONICAL`, turning, in a column beside the nodes. Tangents are computed per primitive because `Mesh` carries none and **Unpack Normal** previews as noise without one.

### 🔴 What it taught

- **It is the frame that lights a surface, never the surface itself.** That one line of the contract is why a preview needs neither Inti nor the visibility buffer, and it turned "half a meshlet pipeline per panel" into a WGSL file and a pass.
- **naga validates WGSL, not bind group layouts.** A layout is only checked when a real device builds the pipeline, so `the_preview_frame_compiles` passed while the GPU rejected every frame. There is no test for this class short of a device.
- **A dirty check that compares values only loses everything else.** The panel decided the graph was unsaved by comparing node values, so dragging a node — or arranging the whole graph — was thrown away on close without an asterisk.
- **`@color` is a `vec4` hint**, and the graph emitted it on a three-wide parameter: the file was written, failed to reload, and the Inspector went on showing the parameters from before it. `generate` now parses what it produced before returning it.

### Next

#1170 — typed parameter nodes with the editors they deserve — then #452 (transparent) for what genuinely needs a second pass. #1159 still owes the node count and shader cost in the profiler.

---

## 🎯 2026-09-15 — Shader Forge phase 1: a material picks its shader

User's decision (#784, option A): **a pipeline per shader on both shading paths**, never per material, and custom shaders are not demoted to the fragment path.

### What shipped (#1157, PR #1160)

- `.shader` asset: WGSL with a `// kind: surface` header. `material_surface.wgsl` is the contract (material bindings, `SurfaceInput`, `SurfaceOutput`); `material_frame_fragment.wgsl` and `material_frame_compute.wgsl` call `surface()`, so one file runs on both paths.
- `ShaderPipelines` caches by shader and debug variant and rebuilds when `ReloadedAssets` moves. `validate_surface` runs naga against both frames and reports the line in the author's file.
- Compute tile binning (`material_tile_bins.wgsl`) with indirect dispatch per material, no readback; `KOOCH_TILE_BINS=off` is the A/B.
- Editor: New Shader, right-click a `.shader` → Create Material, a Shader picker, and an mtime poll that hot-reloads shaders saved from an IDE. Pickers share `search_combo`.

### 🔴 RADV does not make buffer atomics atomic

`atomicAdd`/`atomicOr` on a storage buffer lost updates under contention, and a test binning one frame in isolation passed every time — the holes appeared only in the full stage, intermittently. Every write in the binning now has exactly one writer. The compute frame's older `atomicMin`/`atomicMax` over `var<workgroup>` (#824) is the same class and is not yet checked.

### Decided in #784

Shader kinds on one asset: `surface` (#1157), `transparent` (#452), `post_process` (#254, #484), `particles` (#1115), `sky`/`fog` (#976, #977), `geometry` for grass and fur — generated by compute and drawn indirect, because wgpu 29 has no geometry stage. Coverage and position changes need a depth entry the VSM page raster also runs.

### Next

#1158 shader-declared parameters, then #1159 the graph. Then #1069 glTF export, #1149 UV LOD seams, #1087, #1153, #1154, #1152.

## 🎯 2026-09-10 — the three modes stopped being three things, and the survey said wait

#1070 and #1080 both landed. A block's vertices, edges and faces are selectable and
draggable, and the grid the handles snap to is drawn, infinite, and sits **in** the
scene rather than over it.

### One join made vertex and edge nearly free

A face is its corners, an edge is two of them, a vertex is one — and every edit below
the selection already worked on a **corner list**. `corners_of(mesh, mode, elements)`
is the whole join: no new transform code, no new undo path, no new save.

Picking did not come free. A vertex has no area and an edge no width, so a ray misses
both every time; "close enough" for them is a count of **pixels**, and pixels only
exist after the projection. godot-ply (MIT) approximates it with a world radius growing
as `sqrt(distance) / 32` — a curve fitted to the projection rather than the projection,
and it drifts with field of view. `vertex_at` / `edge_at` take the clip matrix instead
and measure there. Nearest to the cursor wins, ties broken by depth: **both halves earn
their place**, because a cube's front and back corners project onto the same pixel, and
depth alone hands a click to whatever is nearest the eye even when you aimed twenty
pixels away from it.

### 🔴 The grid found an open circuit that had nothing to do with the grid

The first grid was a line list. That could never work — a grid of segments ends
somewhere and it can only shade **per line**, so one near the centre stays bright all
the way to its far end. Replaced with a fullscreen pass deriving the lattice from each
pixel's world position, adapted from Godot's editor grid: the level comes from
`log(distance) / log(steps)` and **the fractional part is a crossfade**, plus an angle
fade and a distance fade measured **from the camera**, not the origin.

It drew with `CompareFunction::Greater` so a block in front would occlude it. It still
drew over everything.

**The meshlet composite copied only colour.** `depth_stencil: None` on the blit, so the
depth buffer every later pass tested against was the one the sky cleared. The `Greater`
test was comparing against nothing.

Same shape as the five before it — **a complete piece with an open circuit, silent
because the absence had a legitimate reading** ("gizmos draw on top, that's the point").
It was true, for the lines. Nobody had ever needed that buffer to be true. Fixing it
fixes every later pass, and it is what makes particle-vs-depth collision reachable at
all.

### ⚠️ Two tests passed under sabotage

Written to cover the new picking, and neither measured what its name claimed: the
`w > 0` guard and the depth tie-break could both be deleted with the suite green.
Replaced, and each guard now has exactly one test that goes red when it is removed.
**Reverting the fix is the only thing that distinguishes a test from a decoration.**

Nine new tests also shifted the parallel scheduling enough to expose an old race:
`carry::capture` clears one machine-wide directory and `carry::resume` deletes it.

### The physics survey, and why it ends in "wait"

Asked whether debris could be GPU physics. **Rapier never will be** — its maintainer
closed `rapier#829` saying so on 2026-08-08, one month before the question. Dimforge's
answer is **Nexus**, Apache-2.0, GPU rigid bodies through wgpu.

The wider survey (#1116) ends narrower than it looked, because one filter kills the
field: **the targets are all AMD**. PhysX 5 is genuinely BSD-3-Clause now — the surprise
of the survey — and needs a Volta-class NVIDIA card, with a Rust binding stale since
2023. Warp is CUDA-only. Bullet's OpenCL pipeline last changed in **2020**. Jolt and
Avian are excellent and are CPU.

**On AMD, in Rust, Nexus is the only one.** Which removes the pressure to decide: there
is no better option waiting to be found, so waiting costs nothing. #1117 is the
investigation, framed as a spike **beside** `PhysicsBackend` rather than an
implementation of it — that trait's 34 accessors are synchronous, and a naive adapter
would measure the adapter.

### 🔴 A rule I wrote, cited as if it were the user's, and it was wrong

*"Cero CPU readback en hot path"* sat in the rules file and I used it to discard GPU
physics before measuring anything. The user's correction: he never wrote it, and the
real rule is to **seek the optimisation, not block the feature**.

He was right on the engineering too. A few hundred transforms are **kilobytes** — the
transfer was always free. The cost is the **sync point**: blocking the CPU on a fence.
Deferred one frame, or staged through a ring, the same readback is nearly free. **Size
and timing, not permitted and forbidden.**

The rule is removed. What is worth keeping is the shape: a rule that begins with
"zero", "never" or "forbidden" is applied without measuring, and that is where it stops
being engineering. If something has to be discarded, discard it **with a number**.

### Filed, so the queue is written down rather than remembered

#1106 primitive shapes (stairs — godot-ply has almost none of this) · #1107 snap to
nearby geometry · #1108 loop and ring select · #1109 box select · #1110 per-face
material · #1111 screen-space displacement · #1112 lattice cage · #1113 runtime
deformation · #1114 structural destruction · #1115 GPU particles · #1116/#1117 the
physics survey. #1095 folded into #784, which was the same feature filed twice.

### Next

✅ **#1118 — fixed (#1146).** ✅ **#1106 — parametric shapes (#1148)** and ✅ **#1150 — shape handles (#1151).**

Next: #1086 triplanar **before** #1069's glTF export, or the artist inherits stretched UVs on every off-axis face. Then #1149 (UVs tear across meshlet LODs — the simplifier weighs positions only), #1087's free list, #1153 combine, #1154 non-destructive glTF edits, and #1152 spline shapes planned with #1112/#1113.

---

## 🎯 2026-09-09 — the level tool builds a level, and five bugs shared one shape

#946's first slice is closed. A block is spawned, its faces picked, moved,
rotated, scaled and **extruded**, the shape is undoable, it collides, and the
character walks on it.

### What extrude actually needed

Extruding one face is easy. Several contiguous ones **as one piece** is the case
the feature exists for — a 2×3 patch of floor pulled up is a wall, not six
pillars — and it falls out of one count: an edge used **twice** inside the
selection is interior and gets no wall; used **once**, it is the rim. A selection
in two disconnected pieces extrudes as two, with no case for it.

🔴 **The direction is the averaged normal.** Per face tears a curved patch into a
fan of disconnected pieces with nowhere for the walls between them to meet. A
selection facing two ways answers `None` rather than sending half of it
backwards.

`godot-ply` does the same walk over a winged-edge, and about a hundred of its
lines are the bookkeeping — `edge_cw`, LEFT/RIGHT sides, remapping every edge
and vertex through two dictionaries. It needs them because its faces are
**implicit**. `BlockMesh` stores faces explicitly, so enumerating one is a slice
and all of that disappears. **The algorithm it teaches is the same; the
machinery is not.**

### 🔴 Five bugs, one shape

Every one was a complete piece with an **open circuit**, and every one was silent
because its absence had a legitimate reading:

| what | read as |
|---|---|
| `GeneratedMeshes` inserted nowhere | "nothing to upload" |
| `ReloadedAssets` — three readers, no writer | "nothing changed" |
| `prototype_material` called by nothing | "no material" |
| `PhysicsBody` missing from the remote spawn | a default component |
| `SHAPE_OWN_MESH` in `MESH_DERIVED` but not `from_mesh` | `_ => None` |

The last one is the sharpest: the walk **fetched** the geometry, resolved the
cache, carried it all the way in, and dropped it on the last line. Everything
upstream was working.

⚠️ **Check that a new seam is REACHED before checking that it is correct.**

### And its twin: there are always two paths

Local, and over the wire through `remote_edit::dispatch`. Three features shipped
fixed on one side only — `SpawnBlock`, `PhysicsBody`, `BlockEdit` — because an
absent component reads as a default and an unrouted action falls through in
silence.

Now there is one `block_components()` list carrying both the `TypeId` the local
path uses and the name the wire uses, and a `tracing::error!` when a world edit
reaches `classify` with no route. **Two features shipped broken that way and
neither said a word; the third will.**

### Decided, so it is not re-litigated

- **A format is named after its TYPE, not its syntax.** `.blockmesh.ron` collided
  with `Material`'s `ron` and the scan's `find` took the first loader, so a block
  was typed as a material. Now `.block` and `.material`, guarded by
  `no_two_loaders_claim_one_extension`. Documented exception: `glb`/`gltf` are two
  views of ONE file.
- **Adjacency is derived, never stored.** A second copy of one truth drifts, and
  not storing it means the layout can change without breaking a saved level.
- **Collision geometry belongs to an entity**, not to a mesh asset. `Collider.mesh`
  meant "a mesh on disk", and pointing it at a `.block` had two separate walks
  grow the same guard. `MeshKey::Owned(entity)` is what a generated mesh uses.
- **The undo entry carries the whole mesh.** An extrude changes the topology:
  there are faces afterwards that had no before.

### Next

**#1070 — draw the grid the handles already snap to.** `SnapSettings` exists and
nothing paints it, so blocks are aligned blind. 🔴 It carries an unanswered
question: does the grid live on the ground plane, or on the plane the active
handle drags in?

*Answered 2026-09-10: **both**. The world grid at the floor, and a guide at the
selection's height while a handle is dragged — see the entry above.*

---

## 🎯 2026-09-04 — the block tool draws and collides, and five of seven PRs were my own bugs

#946's first slice is half done. A block is an asset, an entity carries it, the
editor draws it and Rapier collides against it. What that took is worth writing
down, because **five of the seven PRs fixed something the previous PR broke**,
and each failure had the same shape: a thing that was absent read exactly like a
thing that was empty.

### The three that cost the most

🔴 **A format is named after its TYPE, not its syntax.** A block was written as
`.blockmesh.ron`. RON is the format, `Material` already claims `ron`, and the
asset scan resolves a loader by extension with a `find` — **first registration
wins**. So a block was typed as a material: the inspector drew it with a base
colour and a roughness slider, and `load_by_guid::<BlockMesh>` found nothing.

Materials are `.material` and blocks are `.block` now, with the invariant that
was missing: `no_two_loaders_claim_one_extension`. It found a second collision on
its first run — `glb` and `gltf`, claimed by both `Mesh` and `MeshletMesh` — kept
as a documented exception, because those are two views of **one** file chosen by
the type the caller asks for. Two loaders reading *different* files is the bug.

The 84 material files moved with their `.meta` sidecars, so every GUID survived
and no scene changed: identity lives in the sidecar, not the path.

🔴 **A generated mesh reaches the GPU through one store, and that store was never
inserted.** `GeneratedMeshes` had exactly two references in the tree, both reads,
both answering `None` forever. Every block built its mesh each frame and dropped
it — and because both sides were written as `if let Some(...)`, **nothing failed**.
An absent store reads identically to "nothing to upload".

The editor builds its `MeshletRenderStage` by hand rather than through
`RenderPlugin`, so it inserts its own beside the stage. `RemoteHostPlugins` is
headless on purpose and correctly has neither — a warning there was an alarm
about a correct absence, which is how alarms become ignorable.

🔴 **A GUID that names a `.block` is not a mesh.** A block's `MeshRenderer.mesh`
and `Collider.mesh` name the GUID of the file the mesh was generated *from*, and
both generic walks resolved it by file and handed the bytes to a glTF parser. For
the collider that was fatal rather than noisy: the parse failed, and
`ColliderMeshCache::fail` is **permanent** — `answered` counts a failure as an
answer — so the body never collided even after the real entry landed a frame
later. Both walks now skip a GUID whose registered type is known and is not a
mesh. An **untyped** GUID still passes, deliberately, and #1078 is the remaining
edge: an asset written by the editor is untyped for a frame.

### What the instrumentation was for

`sync_blocks` only spoke when it failed, and **two processes run it** — the editor
drawing its mirror, the project owning the world. A silence broken only by
failure cannot say which of them built the mesh you are not seeing. It reports
what it published now, and it named both remaining holes on its first run.

### Next, in order, and the order is forced

| | | why there |
|---|---|---|
| **#1079** | Adjacency, derived | pure data, testable without a GPU, blocks the other two |
| **#1080** | Vertex / edge / face selection | needs adjacency to know what an edge is |
| **#1081** | **Extrude** | needs the boundary of a selected face set |

🔴 **Adjacency is DERIVED, never stored.** `BlockMesh` serialises three arrays and
nothing else. A second copy of the same truth drifts the first time an operator
forgets one — and because it is not stored, the structure can change without
breaking a single saved level.

🔴 **A face is a set of corners, and corners are shared.** Dragging a face moves
its corners, and every other face using them follows. It is where a first
implementation goes wrong, and the test that proves it: drag one face of a cube,
assert the opposite face did **not** move while the four side faces changed shape.

🔴 **Extrude's difficulty is several contiguous faces as ONE piece.** A 2×3 patch
pulled up is a wall, not six pillars. An edge used twice within the set is
interior, once is boundary. Direction is the **average** normal — per-face tears a
curved patch into fans.

Reference: `godot-ply`, MIT, winged-edge in SoA, whose `extrude.gd` walks the
boundary loops with zero float tolerances. 🔴 **ProBuilder is Unity Companion
License** — read it, never copy it here.

---

## 🎯 2026-09-03 — the level tool, and why ProBuilder beat CSG

#946 decided CSG over ProBuilder in August, on the grounds that ProBuilder is
*"an order of magnitude more tool"*. Reversed by the owner, and the research
done that same day is why the reversal is right.

### The dependency research, done before any code

| | verdict |
|---|---|
| **`manifold-csg`** | the state of the art, and **C++ behind bindings**. This engine cross-compiles through mingw and had just made its build-requirement list minimal and probed. A C++ dependency taxes **every machine that builds a project**, for a blockout tool |
| **`csgrs` `main`** | depends on eight sibling crates **by path**, none published — a git rev would not build outside its own workspace. And it has left Dimforge for its own `hyper*` stack |
| **`csgrs` 0.20.1** | the only usable version, thirteen months old. Wants `nalgebra ^0.33` against this engine's 0.35, so a **second nalgebra** in a binary that is already 302 MB. Its physics features want rapier 0.24 / parry 0.19 against 0.34 / 0.29 |

⚠️ **crates.io read `csgrs` as abandoned and it is not** — last publish July
2025, last push five days ago, `main` three minor versions ahead. Active
development, stale releases. Check the repository, not the registry.

🔴 The risk is not the version. It is that **an active maintainer's fixes are
out of reach** — which is the inverse of the case the house rule's exception
list covers.

### Why ProBuilder is smaller

**It needs no boolean at all.** Extrude, inset, bevel and bridge are **local
topology edits**: they touch the selected faces and nothing else. Every page of
the graveyard above is about booleans.

The core is three things:

1. **`BlockMesh`, an authoring mesh beside the render one.** `Mesh` is a
   triangle soup with positions duplicated per face, because each face carries
   its own normal — it **cannot** be edited in place. That is exactly why
   ProBuilder keeps `ProBuilderMesh` beside `MeshFilter.mesh`. Generated to a
   `Mesh` on every edit and handed to `build_default_meshlets`, which the
   renderer already eats; the collider comes from the same positions.
2. **Selection at vertex, edge and face.** `viewport_pick` and the handle set
   with snapping already exist.
3. **Extrude.** The one operation that turns a box into a level.

Starting at `BlockMesh` because **its field names are serialised, and a rename
breaks scenes in silence.**

### 🔴 Licence

**ProBuilder is under the Unity Companion License, which is not an open source
licence** — it restricts redistribution outside Unity-dependent projects. This
repository is public and MIT.

Same rule as the UE5 source: reading is legitimate, copying is not. What is
used is the public documentation and algorithms that are textbook — extruding a
face is duplicating its vertices, offsetting along the normal and stitching
quads. If a real implementation is needed, **Godot's CSG is MIT** and can be
adapted; Blender is GPL and cannot.

The owner knows what that buys: a tool of the same shape, written from scratch,
which may differ in details.

## 🎯 2026-09-03 — hot reload of Rust, closed with the record

The whole field, re-checked in one day, so the search is not run again.

### What every implementation says about itself

| | |
|---|---|
| **`subsecond`** (Dioxus, in Bevy 0.17) | *"does not support hot-reloading of structs… if layout or alignment change and new functions are called referencing an old version of the struct, the program will crash."* Only patches the crate holding `main.rs`. Needs Dioxus' CLI and its own linker |
| **`hot-lib-reloader`** 0.8.2, maintained | *"types will have different ids"* after a reload, which breaks a `TypeId`-keyed ECS. Layout changes are *"undefined behavior which will likely result in a crash"* |
| **`dexterous_developer`** | 🔴 **archived 2026-02-08**, Bevy 0.14 |
| **Fyrox**, the one Rust engine shipping CHR | *"a very new and experimental feature"* with *"wildly unsafe functionality"*. Can miss plugin entities → *"crash or memory corruption"*. **Nothing at all about adding or removing a field** |

**Kóoch is in a better position than Fyrox**, by a decision made before any
of this came up: it never holds plugin-typed bytes. Fyrox has to hunt live
objects through reflection and admits it sometimes misses them; here there is
nothing to hunt — everything is `ReflectValue` by name, and the audit found
exactly **one** thing pointing into the `.so`: the library handle.

### 🔴 crABI is not the answer, and this is the part worth keeping

A stable ABI guarantees that a **given declaration** maps to a fixed layout
across compiler versions. It says nothing about a **changed** declaration
being compatible with the old one. Add a field, the layout changes, and code
compiled against the old one is still wrong.

**C has had a stable ABI for forty years and still cannot add a field to a
struct in a shared library.** That is why C libraries use opaque pointers,
versioned symbols and reserved padding.

**Stable ABI ≠ schema evolution.** Two different problems, and only the first
was being watched.

What crABI *would* buy: the `BuildStamp` refusal could go — a plugin built by
a different `rustc` could load. Real, and not what was being waited for.

**And it is stalled.** RFC 3470 open since 2023-08, the implementation PR
since 2022-12, neither merged; human comments on the PR end in **December
2022**. T-lang approved it as an experiment, T-compiler never reviewed it.

### The decision

**Full Rust. No scripting layer.** #733, #121 and #75 closed with their
reasoning in their bodies — including why *nativization* (author in a script,
generate Rust for release) is not the way out: Epic built it for Blueprints
and **removed it in UE 5.0** because the generated code was slower than
handwritten, much harder to debug, and many nodes failed to nativize
all-or-nothing. Worse here, it would mean two different programs, with any
divergence appearing only in the build you cannot iterate on.

⚠️ **Not closed by association**: shader hot reload (#70, #250) and the
declarative UI layer (#280). Those are **data**, not a language, and both are
feasible.

### What to check, and how

```bash
gh api repos/rust-lang/rfcs/pulls/3470 --jq .merged_at   # crABI
```

Four triggers, and if none moved there is no news:

1. **RFC 3470 merges** — and see above, it would fix the stamp, not the field
2. **`subsecond` claims struct support** — today it explicitly does not
3. **Fyrox stops calling its CHR unsafe**
4. Something new appears under Rust + hot-reload

🔴 The one that would actually matter is **2**, and it is not a language
feature: changing a struct across a reload needs access **by name** plus data
migration — which is what this engine already does with `ReflectValue` and
`DynamicComponents`. The missing piece is not in Rust. It is the editor
reading fields from something that is not a compiled binary.

## 🎯 2026-09-03 — the rebuild loop, and what the tree already had

Six PRs, driven entirely by using the editor. Every one of them started
as a sentence about something feeling wrong.

| | |
|---|---|
| #1050 | the rebuild notice fired only when the *generated file* changed, so a field, a body or a default left it dark |
| #1051 | measurement: does dropping a library actually unmap it |
| #1052 | reload the project's code without reopening — `unload` + `load`, which had never run in sequence |
| #1053 | a new input action reached neither the `AssetDatabase` nor the running project |
| #1054 | Code Sync and Rebuild drew the **same glyph**, and the one that rebuilds had no label |
| #1055 | a rebuild lost every unsaved edit and reopened the project's own scene |
| #1056 | the requirement list was incomplete — udev and a C compiler — and the editor can now install it |

### 🔴 The spike said no, and the tree said "already built"

`subsecond` cannot change a struct — *"if layout or alignment change and
new functions are called referencing an old version of the struct, the
program will crash"* — and adding a field to a component is the single
most common edit. It also only patches the crate holding `main.rs`,
while a project reaches this engine as a `dylib`. `dexterous_developer`
was **archived 2026-02-08**.

Everything serious converges on the same shape: the host owns the state,
the library owns none, and state crosses as **data keyed by name**.

That was already here. `DynamicTypeRegistry` is name-keyed and says so
in its own docs; `DynamicComponents` holds instances as `ReflectValue`;
`remove_source` is documented *"called when a plugin is unloaded"*; and
`unload_project_plugins` existed with **zero callers**. The audit found
exactly one thing in the editor pointing into the `.so` — the `Library`
handle itself.

### What play testing then refuted

The reload works, in 38 ms, and **the author never sees it**. In remote
mode `queries/mod.rs` takes the type list from the wire and adds only
what the wire did not report — and that is *correct*: showing a field
the running project lacks would send edits it cannot accept.

**Seeing a new field requires the project's process to run new code,
which requires a compile. There is no way around it.** Rebuild & Run is
not slow because it is badly built; it is what is actually needed.

### So the loop's real costs were the two beside it

- **It lost the world.** `disconnect` then `start`, and nothing between
  them. Now held on disk and put back — re-pointed at its own file and
  left **dirty**, because it holds edits that file does not.
- **15.5 s**, and the compile is not where it goes: the binary is
  **645 MB** and there is no linker configured. `mold` is next, and the
  editor now offers to install it.

### Method notes worth keeping

- **Three times a claim in an issue was stale.** #733 said
  *"`PluginLoader` has no unload"*; it has one. Verify the tree.
- A test that goes red on every version bump teaches people to ignore
  red. The two that load a real `.so` now skip with a printed reason.
- The requirement list is decided by `cargo tree -i <crate>-sys`, never
  by a table — see [`REQUIREMENTS.md`](REQUIREMENTS.md).

## 🎯 2026-09-03 — a rule that only the menu knew, #815

Deleting an engine asset breaks **every project on the machine** sharing the
vendored install, not the open one: `assets/meshes` and `assets/materials` ship
with the engine, and a scene referencing one holds no copy.

**What was already right.** The asset browser draws the engine as
`"Engine (read-only)"` with `writable: false`, and `folder_menu` returns early
on it while `leaf_menu` gates Rename / Duplicate / Delete behind the same flag.
No Delete was ever offered on an engine node.

**What was not.** `delete_asset` and `delete_folder` took the path and ran.
The rule existed only in the code that draws the menu — so it covered exactly
the clicks that menu happens to draw, and nothing else. `workspace_for`, in the
same file, has always told the two roots apart; the comment beside it claims
engine assets are read-only and nothing enforced the claim.

🔴 **A guard in the presentation layer is not a guard.** It is a decision about
what to render, and it holds only as long as rendering stays the sole route to
the action. Every other producer — a shortcut, a drag, the wire — arrives at the
handler.

**Project first, engine second, and that ordering is load-bearing.**
`bootstrap::engine_root` walks up for the nearest `assets/`, so an editor built
from a project resolves its engine root to that project. Asking the engine first
would make everything in it undeletable, and the guard would look like it
worked. There is a test named for exactly that.

Project assets are unchanged: permanent, no dialog, no trash, no undo.

## 🎯 The order, decided 2026-09-01 — the queue was mostly already done

Five issues stood in the 2026-08-30 order. **Three were closed by reading the
tree rather than the issue**, and two of the three had been fixed without anyone
recording it.

| | was | is |
|---|---|---|
| #1011 | group arena sized by the cull rectangle | **already fixed** — `frame/pages.rs` passes `scene_params.group_capacity` |
| #1006 | moved-caster cap of 256 | **fixed today** by `a4a95c9e` |
| #1018 | a camera translation redraws 1472 pages | **same cause as #1006.** The pool counters said `0 popped · 0 evicted · 100 % hit` and were true and irrelevant — the generation ABOVE the pool was voiding every page, and no pool counter can see that |
| #1012 | play mode pulls the whole world | **open.** `moved_cache.rs:89` still reads `full: appeared || stale` |
| #1019 | the far-layer page needs a two-frame guard | **open.** Invalidation is per LAMP, so both pages come back together and the test never reaches the state the corruption survives in |

🔴 **Three issue bodies described a tree that had moved.** That is now the
default assumption: verify against the code before scheduling anything.

### What else closed

**#1001** — a second directional light corrupts the paged sun — closed *not
planned*. `Casters.sun` is a `bool`, `sun_gens` hashes one direction,
`inti_pages.sun` is one `vec4`; two suns get one clipmap stamped by whichever
was extracted last. Guarding a constraint **#782** exists to remove has a short
life, so the finding moved into #782 instead.

**#839 item 2** — the contact march has a tap budget. The cost is
`steps x lights` and only the first factor had a number. `dominant_only` bounds
the second to one and is **off by default** since the settings moved to what the
project renders with. `TAP_BUDGET = 32`. Items 1 (the device measurement) and 3
(the env switch, which already existed) are not this.

### The extension point, re-scoped

**#392** and **#872** are mechanism and discovery, and neither is worth much
alone. Audited:

- The plugin `Stage` enum already spans `Startup` → `Last`. **Code at any stage
  is already reachable** for CPU systems.
- `PluginSystem` gets `&mut dyn Engine` — spawn, despawn, register, add_system,
  log, set_data, get_data. **No device, no queue, no encoder.**
- ~~`GpuSystem::dispatch` takes a compute pass, so a post-process is not
  expressible~~ — it takes a `wgpu::CommandEncoder` now and opens its own passes.
- ~~`add_system` appends, so two plugins that both want to run late fight over
  load order~~ — `Order::before` / `Order::after` name a system instead.

#392 is the door six written issues wait behind — #254, #33, #116, #484, plus
#250/#784/#70 for shader authoring. It is not an isolated refactor.

⚠️ It moves the pass order this week stabilised: the page marking runs BETWEEN
`render_geometry` and `render_shading` so it reads this frame's depth. As
systems that becomes an explicit `after`; a conversion that drops it gives
shadows one frame late with nothing on screen to say why.

### Next — #719, and the reason is this week's evidence

**A scene naming an unknown component type loads silently.** Grepped: there is
no `warn` anywhere in the scene loader for a type that does not resolve.

It already cost a shipped build. `Spin` was behind the `testing` feature, so
exported games opened with **every pivot gone** — lights that move in the editor
and stand still in the game, no error, no log. Shipping `Spin` fixed the
symptom; this is the class.

The engine's stated policy is **do not write migrations, break the data and fix
it by hand**. That is right for one private project — and it is only safe if
breaking is LOUD. It is silent.

Behind it: **#684** (`Cargo.lock` is gitignored, so builds are not
reproducible — for an engine that vendors itself into every project and compiles
on a handheld) and **#686** (`--no-default-features` does not compile; measured,
two errors, `default_asset_plugin` cfg'd out).

### Measurement, deliberately dropped

The OneXFly capture gated #839's item 1, #865 and the classic-path decision. The
user's call on 2026-09-01: *"dejemos las mediciones, están bastante bien."* The
gate is lifted; #865 stays unmeasured on purpose.

## 🎯 2026-08-31, evening — the lamps never cast, and four caps deleted them in silence

**#1009 landed.** `lamp survivors` went 0 → 33 851 and `dense.scene` has lamp shadows.

Four independent bugs, one signature: the page is resident, correctly keyed, and
**empty**. A cleared page is far depth under reversed-Z, so every reader answers
"nothing occludes" — the lamp casts nothing and every counter reads healthy.

- **The cull dispatch passed one workgroup dimension.** `pairs * meshlets_per_mesh`,
  where the factor is the SCENE-WIDE meshlet max: 1.17 M workgroups against 65 535.
  An indirect dispatch past the limit is undefined; it did nothing, so the lamps'
  two heavy passes never ran. `limits.rs` had already written the warning.
- **The pair list was a constant 16 384.** Overflow counted into a word nothing read.
- **The per-view clear spanned the lamps' buckets.** `record` runs per view, the cull
  per frame, so the second camera wiped what it would not refill. The comment in
  `LampCull::record` already claimed the opposite.
- **`MOVED_CAPACITY` was 256 against 2026 spinning casters.** Not a memory budget — a
  cache switch. 16 bytes a sphere against a 52 MiB atlas.

**The distant tier is derived, not tuned.** `page_min_pixels` was a cliff that silenced
34 lamps while the pool stayed at `1024 / 1024`. A light now drops to the top of its
chain — one page per face. The test is Epic's, `MinMipLevel == MaxMipLevels - 1`, which
`page_level` already answers, so no threshold is needed.

**The lesson is the funnels.** A lamp's geometry passes four fixed-size caps here, and
each one fails as a lit shadow. Unreal have none: `OverlapsAnyValidPage` culls the
instance against the page table itself, one Nanite pass for every shadow view at once.
That is the shape to move to — it removes the class, not the bug.

### Also
`Spin` ships with the engine; exported games had lights that moved in the editor and
stood still in the build. A new `.rendersettings` opens at the tuned values. Four
standing test failures fixed, all in the classic path.

### Next
- **Measure on the OneXFly.** 5.36 ms on an RX 9070 XT says nothing about 13.9 ms there.
  Every other decision waits on this, including whether the classic path survives.
- **`chunks_for` for the lamps' cull.** `pairs * scene max` is legal now, not small.
- **Geometry-first expansion for lamps.** `pair tests 303 015` for `3 020` pairs — 1 %.

## 🎯 2026-08-31 — the sixth cause was none of the five, and the instrument could not name it

The bright patch inside a shadow is **fixed**. It was **Olsson's receiver bound**
(#940/#949), and it is removed rather than repaired.

The bound rejected a caster whose nearest point lay beyond a page's furthest
RECORDED receiver. That record only ever covers the receivers that marked *that
level*, while the reader **climbs to coarser levels** whenever its own does not
answer. A receiver that climbed met a bound written by other receivers entirely
and lost the caster it needed — the page drawn with the ground in it and without
the occluder, which shades lit.

Removed, not fixed, and the arithmetic is why: it saved **7 % of the sun's
candidates**, measured (`rejected 18 sun` against 227 emitted pairs). Making it
correct means the marking writing the bound on every level the reader could
reach — seventeen atomics per sample instead of one, over 1.2 M samples a frame.
`PAGE_LOD` moved into the word it vacated, so the reader's new jump table costs
no memory and `PAGE_CELL` stays at six.

### 🔴 The lesson is the instrument, not the bug

`VirtualPages` separates three faults: **red** no page, **yellow** allocated and
never drawn, **green** the comparison is wrong. Its yellow tests `stored <= 0.0`
at a **single texel**, so it only catches a page nothing was drawn into. **A page
drawn without one caster is green** — indistinguishable from a bad bias.

The hunt therefore went through the bias, the depth space, the page latency and
the pass order before the bound was tried, and *each of those was ruled out with
evidence that pointed nowhere*. An instrument that cannot name the fault it was
built for is worse than a slow search: it makes the wrong answers look
eliminated. Giving that case a colour is the first thing to do next time this
class of artefact appears.

### What the search left behind, all of it real

Each of these was a genuine defect found while looking somewhere else, and each
is in `development`:

- **The sun's cull box sat on the camera**, while `sun_window` sits on the
  snapped page grid. Same size, offset by however far the camera is into its own
  page — the window's lowest band, up to a whole page and **655 m at the coarsest
  level**, lay outside the box the cull runs against.
- **The page table was built after the culls**, so a cull could not ask about
  pages and had to gate on a box decided apart from the marking. Now: lamp cull,
  invalidate, compact, pyramid, level culls, expand.
- **The marking read the previous frame's depth.** `Vbuf64Stage::render` is split
  into `render_geometry` and `render_shading`; the page work runs between them.
  Unreal's order, and the only window where both halves are right at once.
- **A resident page with no content read as a hit**, which ended the reader's
  climb at the one level that could not answer.
- **A PCF tap that left its page was clamped to the edge**, so a shadow crossing
  a page seam read the receiver's own page and found nothing.
- **Page dilation** (Epic's `PageDilationOffset`), with the diagonal dithered off
  the thread index — a fixed direction asks for two of the eight neighbours and
  never the side the camera is moving towards.

### #1022 landed, and it is worth what it claimed

```
geometry walk      245 · 1 per pair
pair tests     452 432 · 1993 per pair
meshlet pairs      227
```

The descent touches 245 pages to emit 227 pairs — 93 % hit rate, **~1850x under**
what pairing spends for the same pairs. `shadow_page_geometry`, off by default,
and `both_expansions_emit_the_same_pairs` compares the two lists as sets.

Also landed: the reader **jumps** to the level that answers instead of walking up
to seventeen misses per pixel per light (Unreal's `LODOffset`), and
`the_page_passes_are_profiled` now counts GPU scopes opened against closed — a
reorder dropped a `close`, wgpu rejected the encoder every frame, and 509 green
tests said nothing while the compiler reported it as an unused variable.

### Next — #1009, the distant-light tier

Point and spot lights still cast nothing in `dense.scene`, and the reason is
measured: **the pool is exhausted**. `slice used 1024/1024`, `free 0`,
`bump 1024 of 1024`, `preempted 4`, and the pressure system already
`asking coarser — locals +2`. A page with no slot is not readable, so the shadow
is absent while every other counter reads healthy.

A lamp here is binary — a full chain of six faces, or gated to nothing by
`page_min_pixels`. Unreal have the middle: **single-page shadow maps** for lights
under a footprint threshold (`r.Shadow.Virtual.DistantLightMode`), updated
**round-robin at one light per frame** (`MaxDistantUpdatePerFrame`), allocated
from their own id range below the full ones. One page per light instead of a
chain.

That tier is #1009, rewritten with the plan and labelled `next-session`.

---

## 🎯 2026-08-30, evening — five causes eliminated, the sixth still standing

Eight hours on one artefact: a bright patch inside a shadow on
`dense.scene`. It is **still there**. What the day produced instead is
four measured wins and, more usefully, a list of what the artefact is
NOT — each entry closed by a capture rather than an argument.

### What landed (#1023)

| Change | Effect |
|---|---|
| Receiver-plane bias | `shadow_normal_bias` **8.0 → 1.0** with no acne returning |
| A cleared lamp page outlives its generation | **902 → 8** pages rasterised per frame |
| The panel is a table with alerts | What made the last four rounds diagnosable |
| `shadow_density` past 100 % | Epic's LOD bias; the pass already clamped to 400 |

Off by default and unfinished: the **march** (`shadow_page_march`,
Unreal's SMRT shape, +0.67 ms, introduces peter-panning) and the
**residency pyramid** with its overlap query (#1022 units 1 and 2,
nothing reads them).

### The five, and how each was closed

1. **Resolution** — 16x the shadow density did not move it.
2. **A scalar bias** — 0, 8, and a constant raised to the same step were
   indistinguishable at 79° of incidence. No magnitude substitutes for a
   direction; Unreal's is a two-component gradient.
3. **The marking running on last frame's depth** — it persists with the
   camera perfectly still, so it is not the phase order.
4. **Missing or unfilled pages** — the debug view paints it GREEN, and
   `unfilled_sun` reads 0 in every capture.
5. **The single-tap query** — the march does not fix it and breaks cube
   shadow edges.

### Where it goes next

The reading the elimination now supports, and the user's from the
start: **the meshlet cull and the order the shadow work happens in.**

Unreal walk INSTANCES, project their bounds into the shadow map, and
ask whether any page they touch is resident — work generated from the
geometry side. This engine goes the other way: a per-light cull produces
survivors and the expansion pairs `pages × survivors`, so the two halves
are decided independently and can disagree. That inversion is **#1022**,
and it is the last structural difference from Unreal not yet ruled out.

⚠️ Its unit 3 is not justified by today's numbers on their own —
`unfilled_sun` is 0 and pairing beats scatter 4x — so it has to be
entered as a CORRECTNESS change, not a performance one.

### Method, three notes worth keeping

- **The instrument came before the hypothesis, except when it did not.**
  Every real finding came from a number on the panel; every wasted hour
  came from a theory tested by rebuilding instead of by reading one.
- **An instrument can be wrong too.** A debug view painted the whole
  frame orange because it recomputed "the level this pixel wanted" from
  the READER's containment floor, while the marking picks
  `max(containment, density)`. Two nouns, one name.
- **Falsify the test, not just the code.** Three of this branch's tests
  were deliberately broken to prove they bite. One of them — the
  overlap query's mip choice — caught a closed-form bit trick that was
  wrong in the expensive direction on the first try.

## 🎯 The order, decided 2026-08-30 — the cost was never where it looked

A night on `dense.scene` took the GPU frame from **10.88 ms to 3.5 ms**
and the editor's frame, with a key held, from **49 ms to clean**. Almost
none of it was the thing the profiler pointed at, and that is the lesson
worth keeping.

### What actually paid

| | before | after | what it really was |
|---|---|---|---|
| `page cull` | 7.40 ms | **0.80** | 2.3 GiB of `clear_buffer` a frame, not culling |
| `other`, key held | 41.23 ms | **~1** | one listener thread, not payload size |
| the standalone build | blue screen | renders | 10112 texels against an 8192 limit |
| pages, one view | 4096 | **6144** | the cap belonged on the layer |

**#1002** put the camera's cull on instances instead of an
`instances x heaviest mesh` rectangle, and the clipmap kept the
rectangle: seventeen culls a frame, and toggling the setting moved the
number by 0.02 ms because it never reached that path.

But the 4.5 ms that survived were not work. `group_max_err` is indexed
by LOD group — 24 108 of them — and the page path handed it the cull
rectangle, asking for 16.7 M. `reject_reasons` is only read by an
overlay wired to the camera's cull. **Both were cleared in full on all
seventeen dispatches.**

### 🔴 Three failure modes this roadmap now watches for

**1. An instrument that cannot express the complaint.** Two rounds of
"it drops frames when I move" were reported against a HUD whose every
row is a mean over sixty frames — the shape built to hide a hitch. A
30 ms spike inside a second of 6 ms frames moves the average by 0.4 ms.
Adding `worst:` made a 113 ms spike visible **with the GPU at 3.55 ms**,
which ended the search in one reading.

**2. A constant that meant a duration.** `DEFAULT_MAX_AGE = 60`, and its
own doc called it "a second at 60 Hz". At 150 FPS it became 0.4 s, so
the page cache forgot twice as fast — *a stutter that arrived with the
optimisation that caused it*. Anything measured in frames that means a
duration is a bug waiting for the frame rate to change.

**3. Fixing the half that does not cost anything.** `notify` made the
CLIENT stop waiting for a reply nobody read. The server's single
listener kept blocking on the main loop before it could accept the next
connection, so holding a key put two blocking connections through a
queue that serves one. **The cost moved rather than left.**

### What is open, in order

1. **#1012** — a spawn makes the cheap play-mode pull give up and fall
   back to reflecting every field of every component of every entity.
   Send the entity that appeared, not the 2159.
2. **#1018** — a camera translation redraws 1472 pages in one frame,
   between two frames that redraw none. ⚠️ The issue carries an explicit
   *do not theorise before the counter exists*: three hypotheses have
   already been wrong on this artifact.
3. **#1017** — a page is square to the SUN and a rectangle on the
   ground, stretched by `1 / cos(incidence)`. At 10° that is 5.8x, and
   it is why raising `shadow_bias_max` cannot fix the contact gap: the
   bias multiplies one texel, so it overshoots on the short axis while
   still falling short on the long one.
4. **#1011** — half done. `visible_meshlets` is still sized by the cull
   rectangle, 16.7 M entries a level.
5. **#1019** — the far-layer guard. `a_page_on_the_far_layer_draws_the_same`
   passes with the layer gate disabled, so #1020 is validated by
   observation and not by that test.

### The method that worked, and the one that did not

Every real finding this session came from **reading a number**, and
every wasted hour came from **asserting one**. The worst was computing
`10112` correctly and discarding it against a `max_texture_dimension_2d`
of 16384 that was never read — the engine asks for 8192. A calculation
checked against an invented constant is worse than no calculation: it
closes the right line of enquiry with false confidence.

---

## 🎯 The order, decided 2026-08-28 — the dense scene opened, and named three things

`dense.scene` — 2024 instances over 1410 m, 64 orbiting lights, all
casting — is the first scene in this project that is neither a room nor
a bench. Getting it to open took two fixes, and what it showed once open
is worth more than either.

### What it took to open it at all

- **#996** — `wgpu::Limits` fields not named fall through to
  `Limits::default()` **without a word in the log**. The lamp cull's
  buffer was sized by a default nobody wrote.
- **#997** — `dispatch_workgroups(x, …)` caps at **65 535** per
  dimension on every backend. 2024 instances × 4953 meshlets ÷ 64 is
  156 639, so the frame died on a validation error and kept dying.
  Folded into two dimensions; below the ceiling the dispatch is
  bit-for-bit the old one.

Two instances of the same shape in two days: **a limit inherited in
silence**. That joins "a feature that exists and is not reached" as a
failure mode this roadmap now watches for by name.

### 1. 🔴 There is no render distance. At all

`projection.rs:92` builds `perspective_infinite_reverse_rh`, and
`PerspectiveCamera::far` is **never passed to it** — `far` reaches the
shadow cascade fit (`shadow/pass.rs:144`) and the page grid
(`shadow/pages.rs:544`) and nothing else. `grep` finds no
`draw_distance`, no `cull_distance` and no `render_distance` anywhere in
the tree.

So every instance in a scene is inside the frustum forever. At 190 m
across that is free. At 1410 m it is the frame, and the owner named it
from the seat — *"empieza a pegar en la performance"* — before any
number below was in.

⚠️ **The infinite projection is not the thing to change.** It is what
makes `ndc.z = near / distance` exact, and contact shadows, SSR, fog,
the atmosphere and the temporal upscaler all read depth that way;
`projection.rs` already argues this at length. What is missing is a
**cull-side** reach — a distance past which an instance is rejected
before it ever becomes meshlets, plus a fade so it does not pop.

It wants the same instance-level pre-pass as item 2, and it is adjacent
to #448 (imposters), which is what belongs on the far side of a reach,
and to #950, which would cut many of the same instances for a different
reason. **No issue yet.**

### 2. 🔴 `meshlets_per_mesh` is a SCENE-WIDE maximum

The scene cull dispatches `instance_count × meshlets_per_mesh`, and that
second term is the max over every mesh registered — not per instance. In
`dense.scene`:

| | instances | real meshlets | threads paid |
|---|---|---|---|
| cube | 2000 | 1 | 4953 |
| dragon | 24 | 4953 | 4953 |

**98.8 % of a 10 M-thread dispatch is padding**, and it is contagious:
adding one dragon to a scene of cubes multiplies the whole cull by 4953.
Adding a cheap object should not cost more per object.

The fix is the two-level cull every Nanite-shaped renderer has — reject
instances first, expand only the survivors into meshlets — which is the
same pre-pass a render distance hangs off. **No issue yet.**

### 3. ⚠️ The moved-caster list overflows, and the panel says everything is fine

`MOVED_CAPACITY = 256`. `dense.scene` reports `moved=2064`, past which
the scene generation bumps and **every page redraws every frame** —
while the panel still reads a 100 % pool hit rate. The two readings
together look like a working cache, which is the kind of failure nobody
recognises by sight.

The 256 is arbitrary and the panel's reading is misleading. Both are the
issue. **No issue yet.**

### What was NOT wrong, checked against the code

Reported as *"las sombras se ven muy mal"* over a screenshot. None of it
was the shadow path:

- **`render_scale: 50` with `sharpening: 0`** in the project's own
  `.rendersettings`. SGSR 2 reconstructing 880×442 into 1617×884 with
  the RCAS pass at zero — which `settings.rs:508` already calls *"how an
  upscaler earns the verdict we tried it, it looked worse, we turned it
  off"*. Every stair-step on every silhouette is that, and a shadow is
  the finest detail in the frame, so it dies first.
- **Sun azimuth 0°.** The light pointed down the camera's own axis, so
  every shadow fell behind its own caster and 2000 boxes on a white
  floor cast nothing visible. The one shadow on screen was the ball's,
  seen end-on and squashed by perspective into a line to the vanishing
  point.
- `shadow_distance: 200` is **cascades only** and `virtual_shadows` is
  on, so it is never read. `contact_shadow_length: 0.3` m is invisible
  at 30 m spacing, but it is not the cause either.

🔴 **Judge a shadow at `render_scale: 100`, or you are judging the
reconstruction.**

---


## 🎯 The order, decided 2026-08-26 — wire what is already built, then the atmosphere

Two sessions of shadow-page work ended with the page pool stable and
verified on the handheld (#971, #973, #873 all closed). What that week
taught is the criterion for what comes next, and it is not "the biggest
number in the table".

**Both #971 and #973 were features that existed and were not reached.**
The scene epoch was computed and read from a process that never moved it;
the page table's slots were released by passes that no longer walked
them. Neither needed a new technique. Both were a wire that was not
connected, and both cost a day precisely because nothing said so.

So the queue starts with the two remaining cases of the same shape:

### 1. #950 — Hi-Z occlusion culling, built and never called

`dispatch_scene_pool_atomic_hi_z` tests meshlets against the previous
frame's depth pyramid, and **its only caller is the fallback path for
adapters without int64 atomics**. Every path this hardware runs calls the
plain `dispatch_scene_pool_atomic`, which stops at frustum + normal cone.

Occlusion culling exists in this engine and has never executed on the
target. Lowest implementation cost of anything on this list, already
reviewed, and it helps every consumer — main view and shadows alike.

### 2. #949 — the sun has no depth rejection at all

#940 landed Olsson §4's receiver bound and it reaches **lamps only**.
`mark_sun` records nothing and the check sits inside `if !id.is_sun`. The
sun is the consumer that actually rasterises — 17.4 ms of the 41.8 ms GPU
frame in #948 — and it is the one with no rejection.

The mechanism is written, the table word is allocated, and the issue
names both files and both lines.

### Then the atmosphere, in this order and not another

**#976 sky → #977 froxel grid + fog → #731 clouds**, with #978 (wind)
feeding all three and #979 (surfel GI) deliberately last.

Fog and clouds are lit BY the atmosphere. Built before it they get a hack
for a light source and are rebuilt when the real one lands, so the sky
goes first — and its LUT parameterisation has to be settled before
anything consumes it.

🔴 **The grid in #977 is the whole design, and it serves five consumers**:
light clustering (#780), aerial perspective, volumetric fog, clouds
(#731) and the sky itself. Two corrections from the owner got it there:

- Clouds are fog. He shipped Godot's volumetric fog *as the cloud medium*
  in `stellar_delivery` and it was cheap, so there is no second
  long-range grid to design — `volumetric_fog_length` and the Z spread
  are parameters, and they were already used that way.
- The sky is the far slice. This roadmap's first draft claimed froxels
  could not reach it. `projection.rs:92` is
  `perspective_infinite_reverse_rh` and `cluster/grid.rs` is logarithmic
  in Z: there is no far plane and no reach limit. What the LUTs buy is
  not reach — transmittance and multi-scattering are TWO-parameter
  functions every froxel needs, and multi-scattering is an iterative
  solve. They are the froxel pass's inputs, not its alternative.

⚠️ #731's clouds remain switched off at 39.83 ms against a 13.9 ms
budget, and the measured win there is quarter resolution plus temporal
reprojection — which still waits on motion vectors (#481/#732). The
froxel volume replaces the per-pixel march; the reprojection is what
takes it from affordable to cheap.

### What is NOT next, and why

- **#771** — resolved in fact. The sky pass without clouds is 1.22 ms;
  the raymarch was 97 % of it and it is off.
- **#839** — narrowed, not open. The measured project runs
  `contact_shadow_steps: 6` with `dominant: true`: six taps for one
  light, not 224 for fourteen. The uncapped case is the *default*, not
  what ships.
- **#803** — 452 ms of pipeline compilation is real and is a load stall,
  not frame time. Worth doing, not worth doing first.

### ⚠️ Standing hazard, no issue yet

The page table's address space is a function of the light count
(`padded_lights` rounds to 64), so an open world crossing a step clears
the whole table — correct since #973 and expensive. Padding to
`LAMP_CULLS` once would stop the layout moving at all, and it trades
table and bitmap memory nobody has measured.

### 🔴 The test net for all of this is unreliable

`page_marking`'s 33 GPU tests SIGSEGV intermittently under radv,
**verified on clean `development`**, and the lib suite does it too. #725
already describes the shape. Every shadow-page fix this week was
validated by screenshots and unit tests, not by that suite.

---

## Next — #1435, so a drag can reach the ground

**2026-10-08:** the spline exists — **#1261**, **#1433** (gizmos hold their size on screen) and **#1441** (a knot takes the transform gizmo) closed, plus the `filled_arrow` panic that took the editor down on any scene holding one.

**Next is #1435**, snap a drag to the surface under it, for transforms *and* knots. A knot drags in the plane facing the camera and has no depth of its own; surface snapping takes it from the scene rather than from orbiting the view. Then **#1436** — the Edit View showing a tool's commands, since `E`, `W`/`E`/`R`, `F` and `Ctrl`-snap all exist and nothing on screen says so, and it is where adding a knot from the viewport becomes discoverable.

After those, the splines have consumers waiting: **#1428** (collectibles along a path — roll-a-ball's phase 1), **#1152** (profile and steps along a path), **#1262** (rails), **#1429** (a path that carries its own down), **#1092** (pipes and roads).

🔴 **Read `feedback` on call order before touching an editor system.** Four bugs in one feature on 2026-10-08, all the same shape: two systems reading one piece of state where only one knows what it means. None visible from a unit test — the suite stayed green through every one of them.

⚠️ Still open and mine: **#1425** (`FrameCap` is merged and paces nothing — `request_redraw()` after `WaitUntil`) and **#1427** (the camera shake, five failed hypotheses, next step is an instrument and not a sixth theory).

**2026-10-07:** #1316 closed, and with it the camera rig's feel — #1254, #1402, #1407, #1413, #1415, #1255, #1419, #1421 and #1423. The rig no longer stutters: the brain transposes and bodies are interpolated to the frame.

**Next is #1261**, the spline primitive, and it is the base rather than a feature: nothing in this engine is a curve, and **five** things wait on the same missing system — #1428 (entities along it), #1152 (profile and steps along a path), #1262 (rails and a cart), #1429 (a path that carries its own down) and #1092 (pipes and roads). The order after it is #1428 first, because laying collectibles along a path is what roll-a-ball's phase 1 wants and it generates no geometry at all.

🔴 **Two things belong to #1261 and not to its consumers**: a rotation-minimising frame (parallel transport — the Frenet normal flips at an inflection, which throws a character off a road in #1429) and **arc-length parametrisation**, without which #1428 cannot space anything evenly.

⚠️ **Two of mine are open and one is merged broken.** #1425 — `FrameCap` is in `development` and paces nothing, because `request_redraw()` is called after `WaitUntil` is set. #1427 — the camera shakes when rotating while moving, five hypotheses failed, and the next step is an instrument behind `KOOCH_TRACE_FRAMING`, not a sixth theory.

**The blockout slice is complete in code** — #1079, #1080, #1081 and #1106 all closed. What is left of #946 is not code: building a level with it. Blocks collide today.

**2026-09-30:** the camera rig is Cinemachine's, name for name — #1359, #1361, #1365, #1367, #1368, #1369, #1370, #1371, #1389, #1391, #1397 and #1399 closed, with #1363, #1384, #1387, #1393 and #1395 as the fixes their own smoke tests found.

**Next is #1316**, and it is scheduled rather than noted this time: the only open `priority:critical`, and hierarchy/transforms/colliders resolving **after** physics is what makes every measurement inside the fixed stages a frame stale (#1315). 🔴 The shape that works is propagation **twice** — once before the fixed loop so the solver reads final world poses, once after the writeback so the frame draws what was simulated — and Avian and rapier's Bevy plugins split it the same way, which is worth reading before designing ours. It also decides where collider geometry construction lands.

Then the camera's remainder in order: **#1254** (the lens on the vcam) → **#1255** (impulse and shake, which also unblocks the half of `noise_cancellation` #1370 deliberately left out) → #1260 → #1261 → #1262.

⚠️ Two smaller ones that grew relevant: **#1266** (mouse look) completes a `CameraOrbit` that only reads a stick, and **#1358** — cancelling a build kills `cargo` and nothing it started.

Animation and the Timeline are specified and blocked, not unwritten: **#717** (the graph), **#715** (scene animation), **#716** (the hashed name path) and **#1354** (a prefab opened as a scene) are the order, and **#712** comes first — a reference into a prefab instance resolves before the prefabs expand and is dropped in silence, which is the Timeline's prerequisite. See [`decisions/0003_animation_targets_and_prefab_editing.md`](decisions/0003_animation_targets_and_prefab_editing.md).

**2026-09-21:** #1251, #1252 and #1253 are closed, and roll-a-ball#22 with them. Next is **#1258**, then #1260 and #1261 → #1262.

**2026-09-20:** the layers block is closed (#1218–#1222) and what it was a way into is now written
down: **#1250**, the camera rig audited against Cinemachine and Phantom Camera. Eight pieces, in the
order they are felt — occlusion (#1251), dead zone and soft zone (#1252), lookahead (#1253), the
lens on the vcam (#1254), impulse and shake (#1255), group framing (#1256), a confiner (#1257),
orbit from input and recentering (#1258). **roll-a-ball#22** goes with them: the test project has no
camera input bound at all, and a rig is judged by playing it.

Everything below is the graphics queue, unchanged and still gated by the budget.

## The graphics queue, with the budget as the gate

⚠️ **2026-08-17: that 13.89 ms is unverified, and #769 is closed carrying
the caveat.** It was measured on 2026-08-13, before the rule that a
handheld must be warmed for two minutes before it is captured, and before
point cubes (#778), spot maps (#777), the froxel grid (#780) and the
temporal resolve (#481) landed. The captures did not record which scene
they were of, so the issue cannot say whether today's 27.8 ms is a
different scene or a regression.

**What is measured, warmed and settled (10 W / 776 MHz), 2026-08-17,
`many_lights.scene` at 1280×720 with the ball rolling, 11158 frames:**

```
frame 27.83 ms (median)   ·   GPU 24.8   ·   budget 13.9
raster + shade                 21.715  [self 3.655]
├─ shade: compute (half rate)  10.969
├─ taa                          2.883
├─ motion vectors               2.085
├─ shade: upsample              1.533
└─ tonemap                      0.591
shadows 1.153 · sky 0.648 · blit 0.430 · cluster grid 0.156 · cull 0.040
vkAcquireNextImageKHR 23.908 of a 26.670 ms Render
```

Three things in that table decide the order below, and none of them is
what the previous order assumed:

- **The meshlet side is free.** `cull` is 0.040 ms and the geometry pool
  uploads once. VRAM is **817 MiB of 4096** on the device. Nothing about
  meshlets or memory is a suspect.
- **The temporal machinery costs 4.97 ms — 20 % of the GPU** — and it is
  larger than every shadow, the sky, the blit, the grid and the cull
  **combined** (2.43 ms).
- **Shadows total 1.153 ms.** That bounds every shadow-side idea on this
  board, forever, including #477's.

The order below is what the measurements say, not what the port list
said.

| | | Why here |
|---|---|---|
| ~~#743~~ | ~~light debug views~~ | **Done.** And they left the game's shader entirely — see below |
| ~~#777~~ | ~~spot light shadows~~ | **Done.** The shadow atlas became a `texture_depth_2d_array` on the way |
| ~~#776~~ | ~~`PointLight.radius`~~ | **Done.** Not 15 lines: six pieces, and `GpuLight` grew 64 → 80 B |
| ~~#778~~ | ~~point light shadows~~ | **Done**, feature and budget both |
| ~~#804~~ | ~~`receive_shadows` does nothing~~ | **Done.** The field existed and nothing read it |
| ~~#780~~ | ~~GPU clustering — the froxel grid~~ | **Done and measured** (2026-08-14). The busiest froxel holds 26 lights against 12 that reach a point — ~24 % over-listing, ordinary for clustering. It costs 0.15 ms. Not a suspect |
| ~~#824~~ | ~~shade in a compute pass, tile's lights in LDS~~ | **Built and measured: 6.6 %.** Fifteen storage fetches per pixel became fifteen per tile and the shading went 35.98 → 33.60 ms. Its value is what it revealed and unlocked, not the 6.6: the raster is **3.74 ms of 37.34**, so shading is 90 % of that pass — and #825 is buildable now |
| ~~#825~~ | ~~shade at half rate, raster stays full~~ | **Built.** Lighting runs at one sample per 2×2 quad, upsampled with the vbuf as the edge guide, so the silhouette on screen is still the raster's — asserted exactly, not approximately. `KOOCH_SHADING_RATE=half`. The device capture is what closes it |
| ~~#826~~ | ~~sample the tile's lights, 15 → 2-4~~ | 🔴 **REMOVED 2026-08-16, with the reason.** A cluster grid is continuous because a light joins a cell exactly when its contribution reaches zero, so a light in one froxel's list and not its neighbour's causes no step. **Any rule that cuts by COUNT breaks that**: the light dropped at the boundary is one that was contributing. Three estimators were built and the device refuted all three — a die over the whole list (squares of pink and cyan, photographed), the frame index in the seed (repaints a ~75x80 px block per frame; no resolve integrates that), and top-K deterministic with the tail carried by scaling (better, still a visible seam). A measured histogram of `many_lights` says why there is no room: the two heaviest lights of a froxel carry **61 %** of its energy and six are needed for 95 %, so there is no weak tail to drop. `light_samples`, `KOOCH_LIGHT_SAMPLES` and the whole `tile_choose` stage are gone — a setting that produces artefacts is worse than an absent one. **What survives is #821**: make weak lights CHEAPER instead of dropping them, which is continuous by construction |
| ~~#851 / #853~~ | ~~a point light's cube was culled with another lamp's frustum~~ | **Merged.** `queue.write_buffer` is not ordered against the encoder — every write queued while a frame is recorded lands before the first command runs. The six cube culls belong to the **face** and are shared by every lamp, so with two casting point lights both cubes were culled against whichever frustum was written last while each was still rasterised with its own matrix. It accounts for all three reports at once: the shadow that dies unless the lamp moves (a moving lamp is redrawn alone, one dispatch), the different picture in each panel (the slot order is the importance ranking, computed from the camera), and the breakage when lamps overlap. Also here: point lights had been running on the **sun's** shadow bias, and `select_point_casters` culled per *view* against state owned by the *stage* |
| ~~#835~~ | ~~a light out of range paid the full BRDF, its shadow cube and the contact march~~ | **Merged (#836).** The froxel is conservative by design and hands the loop lights that reach no part of a given pixel — ~26 of the ~40 in the busiest cell. Nothing asked again at the pixel, so all of it ran and was then multiplied by an irradiance of exactly zero. The cut reuses the `reach` already computed for `specular_floor` and is bit-exact. Half-rate shading on the device went 48.791 → 21.6 ms across the change, with a camera difference in the way |
| ~~#837~~ | ~~submit the scene before acquiring the swapchain image~~ | **Merged, and it bought nothing.** Structurally right — the meshlet stage draws into its own textures and had no reason to be gated on the surface — but the frame was already 0.66 ms from the GPU, not 3. See the refutation below |
| ~~#796 / #819~~ | ~~ReSTIR / Solari~~ | **Ruled out for this hardware.** Solari's world cache alone is 2.65 ms per refresh in Bistro on the author's machine — 19 % of our whole budget, on far faster silicon — and denoising runs through DLSS Ray Reconstruction, which the 890M has no path to |
| **#731** | volumetric clouds, froxel-based | The clouds are **off**, and that is the only reason the budget is met. They cost 39 ms as written |
| **#803** | 452 ms compiling pipelines on frame one | Load time, not frame time — but it is half a second of black screen every launch |
| **#254** | post + auto exposure | The blown-out white floor in three sessions of screenshots. Cheap |
| **#771 / #248** | atmosphere, ported from Bevy | Now worth doing for the sky it gives, not for what it saves: 1.2 ms without clouds |
| **#481** | motion vectors + TAA → **the engine's own upscaler** | **Temporal anti-aliasing built.** Sub-pixel jitter into the raster's projection, motion vectors reconstructed from the visibility buffer with the *unjittered* pair, Bevy's resolve between the radiance and the tonemap. On the strongest 1 % of edges the resolved image carries **0.38** of the squared gradient the unresolved one does. **Off by default** — asset and engine alike, see below. 🎯 The issue stays open because it **grew**: it now owns the engine's own temporal upscaler, Phase 1 below |
| **#536** | ~~vendor plugin backend~~ → optional vendor backends | **Inverted 2026-08-17.** It read *"detect the adapter, load that vendor's SDK, fall back to TAA"*, which makes a vendor's upscaler the path that ships and ours the path nobody tests. Now: ours is the default on every adapter, vendors are optional behind the same trait. `dlss_wgpu` is a genuine adopt — and 🔴 **Vulkan-only**, which on Windows means pinning a backend, plus an SDK it cannot redistribute |
| ❌ **FSR 4, reimplemented in WGSL** | ruled out, 2026-08-17 | Not a licence problem — a **`wgpu` and silicon** problem. FSR 4 is a neural network; `wgpu` 29 exposes no cooperative/subgroup matrix (checked in `wgpu-types-29.0.4/src/features.rs`: `SUBGROUP` only, though naga *does* implement `dot4I8Packed`), and gfx1150 is RDNA 3.5 with no FP8. AMD's own INT8 variant on a **300 W** RDNA 3 part nets **9 %** over native where FSR 3.1 nets **29 %** |
| 🟢 **FSR over FFI** | the route that replaced it | **Calling AMD's shipped library is a different question from reimplementing its algorithm, and it has a better answer.** FSR 3.1's FidelityFX API is a stable C ABI that FSR 4 also uses: one `bindgen` surface covers both. FSR 3.1 builds on Linux with a native Vulkan backend (⚠️ `wine` for the shader compiler) and runs on all three vendors; FSR 4 is Windows-only because AMD ships it as *signed prebuilt DLLs*. See #536 |
| ~~#732~~ | ~~temporal upscaling on both vendors~~ | **Closed as superseded.** One issue describing three things; its phases are done (#481) or split (#481 + #536), and its findings were carried across rather than dropped |
| **#1120** | Japeusa — neural rendering, own design, distilled from DLSSNR | **Pivoted 2026-09-12, still a correctness/design spike, not a committed feature.** Started as a literal DLSSNR port; two findings closed that road. First, `strings` on the local `nvngx_dlssnr.dll` (rel_310_8) confirms the per-frame contract is `Color + MVec + Depth + intensity/reset` — already what `UpscaleInputs` carries for SGSR2/FSR3/DLSS, so no new G-buffer plumbing either way. Second, the kernel payload is **not** the public CUDA fatbin format — `cuobjdump`/`nvdisasm` 13.4 (pulled as standalone RPMs, no system install) both report "does not contain device code", and neither fatbin magic nor `__cudaRegisterFatBinary` appears anywhere in the binary. NVIDIA's real math is unreachable with legitimate tooling; a bit-exact port was never going to be more than a hope. What's left is architecture-as-reference, not weights-as-payload: RTTI class names (`CCSplitSwin16H*Layer`, `CCVit*Layer`, namespace `HNetCpp`) confirm a Swin-window + ViT-global-attention hybrid independent of `iamwavecut/MLX-DLSS`'s own recovered graph; kernel names and a stray training-checkpoint string (`..._Quantize_With_Teacher_...`) confirm distillation + quantization-aware training as the *method*, not the network. New plan: train a much smaller network of our own, sized for plain compute shaders (no cooperative matrix, no FP8 — same ceiling as FSR4 above), distilled against the **real** DLSSNR running through its own public NGX API on a real RTX 3070 (SSH, no weights ever extracted or touched) — the oracle for both training data and correctness, same role a bit-exact diff would have played. Future phase, not started: a modified Proton (OptiScaler-style upscaler-call interception) shipping Japeusa to any Vulkan/DX game, wired into Tatu Launcher with its own config panel |

### 🎯 The order, decided 2026-08-19 — the audit first, VSM second, Arm ASR last

With #884 merged, three items were on the table and none of them was urgent.
The user picked the order, and it is A → B → C.

| | | Why here |
|---|---|---|
| **A** | **#885 — a full audit of the tree** | It costs **zero handheld cycles**: no rebuild, no thermal settling, nothing the user has to wait through, so the audit runs while they work on something else. And the ~1400 lines of FSR 3.1 only just landed — auditing them now costs half what re-reading them cold in three weeks does. Scope: duplication, shaders, iteration techniques, entities/components/queries, Rust practice, leaks, GPU resource lifetime, DOD |
| **B** | **Virtual shadow maps — which is #866 *then* #477** | ⚠️ Corrected: **VSM is #477**, and it sits on top of #866, the shared page pool, per Phase 2 / Phase 3 below. What the **game** asks for: shadows that survive planetary scale. It is the largest of the three, and it gets built on the tree A leaves clean rather than on the one that just grew by an upscaler |
| **C** | **#886 — Arm ASR** | A third upscaler, proposed the week the second one landed as *desktop-only*. Arm's **+53 % fps / −20 % power are press material**, not a number this project took, and the source still sits in an unopened submodule. It moves the needle least: the frame budget already closes at 13.89 ms without it |

**What #884 settled, and why C is last.** On the settled OneXFly (10 W, the
Steam → gamescope route, `gpu_busy` 90–99 %), `fsr3` costs **11.682 ms**
against SGSR 2's **1.868** for the same frame — six times, against a whole-frame
budget of **13.9**. FSR 3.1 ships as a **desktop** technique and SGSR 2 stays the
handheld default. ⚠️ The optimisation pass that took `fsr3` from 14.704 to 11.682
is **contaminated and was reported as such**: untouched `shade: compute` fell 22 %
in the same batch and the `fsr3`/`shade` ratio went 2.734 → 2.793 — no attributable
gain. The comparison that decides is the cross-technique one, not the before/after.

### 🔴 One budget was doing the work of two — #889, 2026-08-19

A survey of fifty-three years of SIGGRAPH was run through a single filter:
*does it fit in wgpu, and does it fit in 13.9 ms on a OneXFly?* Sixty-seven
techniques judged, thirty-six discarded. The user's objection is the right
one: **games built with this editor run on the handheld and on a high-end PC,
AMD and Nvidia alike, and the editor itself runs on the desktop.** One budget
cannot judge both.

Sorting the discards by *reason* is what makes it actionable, and it recovers
less than it sounds like:

| Reason | What a second target changes |
|---|---|
| **The API — wgpu** | Less than was claimed here at first, and the correction is below. **Cooperative vectors** genuinely do not exist in wgpu, so neural shading, PSSR and the Neural Light Grid stay out at every tier. **Ray tracing does exist** — see the next section |
| **The budget** | **This is the real recovery.** Stochastic SSR, GTAO at full resolution, volumetric fog on a finer froxel grid, LTC with more lights, full-rate shading, a larger VSM page budget — those were never *wrong*, only wrong **at one tier** |
| A decision already taken | Lumen, MegaLights, VoxelGI/SDFGI/DDGI, lightmaps, TAAU, XeSS — closed on their own merits, unchanged |

**The engine had no way to express a tier**, which is why the survey had to pick
a target and discard against it. **#889** is that gap: a technique declares its
cost per tier, and a preset names the tier. Explicitly — **not** by detecting the
adapter, which is the same mistake #536 was re-scoped to remove. FSR 3.1 is
already a tier and is currently recorded as **a string in a dropdown**.

🔴 **Correction, same day: wgpu HAS ray tracing, and this document said it did not.**
`Features::EXPERIMENTAL_RAY_QUERY` is in **wgpu 29 — the version this engine is
already on** — and it carries acceleration structures (BLAS/TLAS) plus inline ray
queries in WGSL behind `enable wgpu_ray_query`. It is how **Bevy Solari** is built.
So "no GPU gives wgpu ray tracing" was wrong, and every verdict that leaned on it
has to be re-derived from the reasons that actually hold:

- 🧪 **Experimental, and the word is upstream's.** *"May have major bugs"*,
  *"expected to be subject to breaking changes"*. Ray **pipelines** (raygen/hit
  shaders) are still in development; only inline ray queries work.
- 🔴 **The denoiser is the real wall, and it is vendor-shaped.** Solari is *"still
  NVIDIA only in practice due to relying on DLSS-RR"*. FSR Ray Regeneration exists
  and is **DX12-only, no Vulkan**. So on the 9070 XT the rays are reachable and the
  thing that makes one sample per pixel look like an image is not.
- 🔴 **And the cost is against the wrong budget.** Solari on an **RTX 3080** at
  1600×900 upscaled: Bistro **14.06 ms**, PICA PICA 7.96, Dragons 8.58 — of which
  the DLSS-RR denoiser alone is **~6.1 ms**. Bistro on a 3080 is *more than this
  project's entire frame budget*, and the denoiser alone is 44 % of it.

What that re-opens is **not** ReSTIR-class GI on a handheld. It is the family that
needs few rays and little denoising, and it lands exactly where this board already
had a hard problem: **shadows that survive planetary scale**. A ray query has no
cascade to fit, no atlas to page and no four-cubes-for-a-hundred-lights problem —
which is the whole reason #477 and #782 exist. The section *"Why VSM waits for ray
tracing"* below was written before this was checked; it is now a live comparison
rather than a wait.

**Two vendor questions, answered rather than assumed (verified 2026-08-19):**

- 🟢 **DLSS is reachable, and it is #536.** `dlss_wgpu` 4.0.0 wraps it for wgpu on
  **both Linux and Windows — through the Vulkan backend only**, so Nvidia would
  mean pinning the backend on Windows, where wgpu picks D3D12. On Linux the app
  ships `libnvidia-ngx-dlss.so` beside the binary. 🔴 **The NGX SDK cannot be
  redistributed**, so DLSS can never be in a default build — whoever uses the
  editor supplies it. It also emits Vulkan validation errors by an NVIDIA bug,
  which our validation-clean CI would have to except.
- 🔴 **vkd3d-proton does not deliver FSR 4, and it is not close.** FSR 4 is still
  **DX12 only and cannot be integrated into a Vulkan application**; the brief
  open-source release was **withdrawn** and FidelityFX SDK 2.0 ships it as signed
  prebuilt DLLs with no source. The way it works on Linux today is
  `PROTON_FSR4_UPGRADE=1` downloading **`amdxcffx64.dll` into a Wine prefix** and
  injecting it into a D3D12 title. A native ELF binary has no prefix, no PE
  loader and no `d3d12.dll` to intercept. Reaching it would mean a D3D12 render
  path (wgpu only has one on Windows), vkd3d-proton's native build — which its
  own documentation calls *"mostly relevant for development purposes"* — **and**
  Wine on top for the signed DLL. That is shipping a Wine prefix inside the
  engine. On RDNA 3.5 it would land on the glitchy FP16 path, to compete with
  SGSR 2's 1.868 ms.

### 🎯 The order, decided 2026-08-17 — graphics first, and the game waits

The user's call, in their words: *"el juego va a esperar un poco más, ordena el roadmap del
engine para atacar toda esta parte gráfica primero"*. The previous A → B → C is spent: **A
(#785) closed** — the profiler was exonerated by three rulers agreeing within a frame — and
**B (#826) refuted and removed**.

**Phase 0 — four measurements, no code.** Every one is a setting already in
`project.rendersettings` or a capture. They exist first because three graphics ideas in a row
died on their own measurement this week, and each of these bounds an item below it.

| | | The question, and the number it is against |
|---|---|---|
| ~~**1 · #481**~~ | ~~`temporal_aa: false`, warmed, same route~~ | ✅ **Measured, and the answer was not the one asked for.** The shading did **not** grow to absorb it — 10.969 → 10.803 is noise — so the resolve is additive work: frame 27.83 → 22.10, GPU 24.8 → 20.5. 🎯 **The finding was elsewhere: `motion vectors` cost 1.994 ms with its only consumer off.** Gated in #868 — the cheapest whole millisecond on this board, and an `if` rather than a quality trade. ⚠️ The −5.73 ms frame delta is directionally right and imprecise (4523 frames against 11158, a 2069 ms stall, `sky` halved = a different route). Still owed: the visual judgement on the device, including whether the contact-shadow seam returns |
| **2 · #825** | `shading_rate: 1` against `2` | Half-rate shading costs a **1.533 ms** upsample to save part of a 10.969 ms dispatch. Nobody has measured the pair as one line |
| **3 · #839** | `contact_shadow_steps: 0` | The control that has never been run. ⚠️ **Premise corrected**: the shipped settings are 6 steps with `dominant: true`, not the 16 × ~14 the issue was written against, so expect **under a millisecond** |
| **4 · #865** | a scene with the same coverage and far fewer vertices per pixel | The shading pass fetches **96 bytes of vertex per pixel** (3 × 32 B, unpacked). Whether that is 3 ms or 0.3 depends on cache hit rate, and packing before knowing is how the last three died |

**Phase 1 — the engine's own temporal upscaler: #481. Third-party ones later (#536).** 🎯
🎉 **SHIPPED 2026-08-18 (#874, v0.4.0): steps 1–4 built and the handheld budget closes — 40.7 ms
to 13.9, GPU 24.8 to ~8.4, 72 fps at 76 % occupancy.** Full numbers below.
**Promoted here 2026-08-17, ahead of #866**, and settled after two corrections in one afternoon —
both recorded because the reasoning matters more than the conclusion.

The user's call: *"si no podemos usar los escaladores, lo ideal sería hacer el nuestro con la data
que encontremos, y más adelante buscamos usar los de terceros"*.

⚠️ **The premise is not quite right and the decision survives it.** FSR **3.1** *is* usable — MIT
source, native Vulkan backend, runs on all three vendors. Only **FSR 4** is out of reach, being
DirectX 12 only. So this is a choice rather than a forced move, and it is the right one for
reasons about this project rather than about FSR: the SDK's shader compiler needs **`wine`** on an
atomic distro, `as_hal::<Vulkan>()` is `unsafe` and pinned to **wgpu 29**, an external signed
library has to be located and redistributed, and ours reaches WebGPU and Metal where a native
library backend reaches neither. The one that decides it: **a bug in ours is a bug we can fix.**

🔴 **What is given up, stated rather than discovered: quality.** *"Improved temporal stability,
less flickering, ghosting reduction"* is the changelog of a single FSR point release. Ours will not
match years of tuning, and the honest bar is **better than the TAA we ship today, at a lower
render resolution** — not *as good as FSR*.

⚠️ **And an earlier version of this section had it backwards.** It read *"no crate covers this,
therefore write it"* — the bottom row of this project's dependency policy, reached by asking *is
there a wgpu upscaler crate* (no) instead of *can AMD's C API be bound* (yes, and FSR 3.1's
FidelityFX API is a stable C ABI). The conclusion is the same; it is now reached on purpose.

**Six steps, and the first three ship one at a time and improve today's TAA even if the upscaling
never lands:** 16-phase jitter, motion vectors dilated by closest depth, history rejection by
variance in YCoCg. Then step 4, the resolution split, which is where the real risk is because it
changes what "a pixel" means to every pass downstream. Then RCAS and feature locking — 🔴 **not
optional polish**: without them the result reads soft, which is exactly how this lands as *"we
tried it, it looked worse, we turned it off"*.

### 🎯 And "based on FSR" means **transliterated, not inspired** — decided 2026-08-17 (option C)

Two things were verified in the vendored sources rather than assumed, and together they change how
ambitious this can be:

| | Verified where | What FSR needs it for |
|---|---|---|
| **`SHADER_F16`** | `wgpu-types-29.0.4/src/features.rs:1657` | Its `FFX_HALF` path — packed half math, which most of the implementation leans on |
| **`SUBGROUP` + `subgroupAdd` &c.** | `naga-29.0.4/src/front/wgsl/parse/conv.rs:379` | Wave-level reductions |
| `dot4I8Packed` | `naga-29.0.4/src/back/spv/block.rs:1452` | DP4a — not needed by the upscaler, only by a network |

**Both things that would have blocked a direct port are present.** So FSR 3.1's passes can be
transliterated to WGSL with **its own tuned constants**, which are the part nobody can guess, and
the licence permits it outright: MIT, with attribution — AMD's copyright header retained in the
ported files and the MIT text shipped in a `NOTICE`.

**The user's order is C**, and the ordering matters more than the ambition:

1. ✅ **Step 1 first** (16-phase jitter). Both routes need it. **Built** — see below.
2. ✅ **Steps 2–3 next** — they produce a visible improvement in the TAA that ships *today*, judged
   by eye on the handheld in the same session. **Built** — see below.
3. ✅ **Then the transliteration**, arriving with the input infrastructure already validated. 🔴 That
   is where ports die — in the inputs, not in the shaders. **Built** — and it did not die there,
   which is the plan's one real prediction that held.

#### 🎉 The result, measured on the OneXFly (2026-08-18) — **the budget closes**

SGSR 2 at Performance (50 %), `many_lights.scene`, TDP pinned at 10 W:

| GPU scope | before (v0.2.44) | **after** | |
|---|---|---|---|
| `shade: compute (half rate)` | 10.969 ms | **2.461** | **4.5x** |
| `motion vectors` | 2.085 | **0.469** | 4.4x |
| `shade: upsample` | 1.533 | **0.410** | 3.7x |
| the resolve | `taa` 2.883 | **`sgsr2` 1.868** | cheaper **and** it reconstructs |
| `shadows` · `cluster grid` · `blit` | 1.153 · 0.156 · 0.430 | 1.203 · 0.134 · 0.398 | ← unchanged |
| **GPU total** | **24.8 ms** | **~8.4 ms** | **~3x** |

**72 fps stable, `gpu_busy` 76 %.** Before this the device sat at 93–99 % occupancy, power-limited
to 1141 MHz of 2900, and still missed the budget. It now makes it with a quarter of the GPU spare.

🎯 Everything that costs per pixel fell between 3.7x and 4.5x; everything that does not depend on
resolution stayed identical. That is the independent check that the size sweep was complete.

⚠️ `vkAcquireNextImageKHR` is 11.2 of the 13.9 ms — the frame is **waiting on vsync**, and the CPU
side does its work in 1.6 ms. And **p99 is 28.29 ms**, which `read_capture` reports is *not*
explained by GPU work (r = 0.18): with the GPU at 76 %, whatever moves the slow frames is elsewhere.

#### ❌ TAAU — built, measured, and removed. Do not re-litigate

Ours, the same shader as the resolve: at 1:1 every gather weight collapses to one and it IS the
plain resolve (measured at 0.0003). It lost on **both** counts — **4.482 ms against SGSR 2's
1.868**, frame 16.29 against 13.91, `gpu_busy` 98 % against 76 %, and jagged edges.

🎯 **The cost was never the taps.** Cutting nine to five bought 13 %. Counted per output pixel,
**TAAU issued 19 fetches where SGSR 2 issues 7**: SGSR 2 builds its variance box from the SAME five
taps it already read for the gather and reads history with one bilinear tap, where ours sampled
three independent neighbourhoods — five for a Catmull-Rom history, nine for the box, five for the
gather. Closing that means restructuring the resolve, and it would still lose on image.

**Removed entirely** rather than left as a worse entry in a menu. TAAU is the CATEGORY and SGSR 2 is
an implementation of it, and a year of somebody tuning constants beat starting from a better
rejection test. **That is what turns "transliterate rather than invent" from an opinion into a
measurement.**

#### 🎯 The size sweep, and the rule it exposed

The resolution split broke four things that had never had to state an assumption before, because
the render size and the presented size had always been the same number:

| | |
|---|---|
| **The froxel grid** | 🔴 Found **by the owner, from the picture** — the lighting broke into blocks of wrong colour. The shading pass indexes it from a fragment coordinate produced at RENDER resolution |
| The LOD target | Compares a meshlet's projected error against a PIXEL, and the pixels that exist are the rasterised ones |
| Both Hi-Z pyramids | They are mip chains of the depth buffer, which shrinks |
| The shading dispatch | The pass the whole scale exists to make cheaper |

🎯 **Everything that DERIVED its size from a texture was already correct; everything that RECEIVED a
size as a parameter was wrong.** Contact shadows read `textureDimensions(depth)` and needed nothing.
The projected shadows rasterise from the light at their own resolution and never look at the screen.

#### ⏭️ What is left of #481

- **Step 6: feature locking.** ⚠️ Written for a resolve of our own shape, and the resolve that won
  is SGSR 2 — which has no locks and reconstructs thin geometry through the Lanczos weight
  instead. Grafting FSR's lock buffer into a transliterated shader is the opposite of the rule
  that just paid for itself. **Judged on the device first**: if a one-pixel wire dissolves at
  Performance, the mechanism is decided then, and against what SGSR 2 already does.
- **FSR 3.1** as the second backend, which is what the seam was built for.
- ⚠️ **`MipBias` is still missing**, and the reason it was never going to work has been fixed
  first: 🔴 **the engine had no mip chains at all.** Every texture was uploaded with
  `mip_level_count: 1` since the first PR that had textures, so a negative LOD bias would have
  selected level zero — which is what it already selected. The setting could not have moved a
  pixel, and it would have been debugged as an upscaler problem. Chains land in this PR; the bias
  is next and now has something to bias.

#### 🔴 What judging RCAS actually needs — found by trying to judge it

The owner set `sharpening` to 0, 60 and 100 in the editor and saw no difference. Two findings,
both of them about the input rather than the pass:

1. **The scene was a white room.** Flat white Suzannes on a flat white floor at
   `ambient_intensity 300`, half the frame clipped at 1.0 and no texture anywhere. RCAS amplifies
   *local* contrast: where the five taps agree, the filter is the identity by definition. Measured
   on the test scene the pass moves the mean gradient by 33 % and the worst 0.1 % of pixels by
   21/255 — a real effect, and invisible on a surface that has no detail. Hence the prototype
   textures, which are now shipped.
2. 🔴 **There were no mip chains.** See above. A grid texture on that floor would have boiled, and
   the boiling would have been blamed on the upscaler.

🎯 **The lesson is the one #481 keeps teaching: a renderer feature judged against nothing measures
nothing.** The order is chains → bias → judge, and it was arrived at by looking at a screen and
finding the answer was not in the pass.

#### ✅ Step 5, as built — RCAS, and where a sharpening pass has to sit

`sharpening` in `.rendersettings`, 0..=100, `KOOCH_SHARPENING` on top of it for a capture run.
One full-screen pass, its own `rcas` scope, **ported from Bevy's `robust_contrast_adaptive_
sharpening.wesl`** — which is FidelityFX FSR 1's `ffx_fsr1.h`, MIT, and carries a constant
(`0.1875`) that someone spent a year finding.

🔴 **It runs AFTER the tonemap, and that is the whole design decision.** RCAS is adaptive because
it solves for the filter weight at which the signal would clip out of `{0, 1}`; handed linear
radiance in the hundreds, that limiter stops limiting. The same lesson the resolve learned about
the exposure, arrived at from the other side — there the fix was to bring the arithmetic to the
data, here it is to put the pass where the data already is. The cost is one `Rgba8Unorm` target at
output resolution, which the tonemap writes into instead of into the window while the pass runs.

🎯 **Two of the four GPU tests could not fail as first written, and both were caught by breaking
the shader on purpose rather than by reading them:**

| First version | Why it could not fail | What replaced it |
|---|---|---|
| The border's mean brightness | Removing the bounds clamp does not darken the edge — a zero neighbour drives `mn4` to zero, which drives the solved lobe to **exactly zero**. The number did not move in the third decimal | The bottom row's own **gradient**: with the clamp it sharpens like every other row, without it, it is the one row that never does |
| The frame's mean brightness | Raising the limiter 53× moves it by **0.1 %**. RCAS redistributes contrast, so the mean is what it is designed not to touch | The **p99.9 per-channel change**: 21 of 255 with the cap, 43 without, worst pixel 29 against 136 |

⚠️ **The default is 0, and the engine's own capture project is the one that must not leave it
there** — a scale below 100 without this is half the change, and it is the half that gets judged.

#### ✅ Step 1, as built — the period is now a function of the ratio

`JITTER_PERIOD` is gone. In its place `jitter::phase_count(render_width, display_width)`, which is
FSR's rule with our base: **the count scales with the square of the ratio**, because what the
sequence has to cover is an area. At 1.5× every output pixel is fed by 1/2.25 of an input one, so
reaching the same sub-pixel density takes 2.25× the samples — 36, not 24. Scaling it linearly is
the plausible-looking mistake, and it reads as *"FSR is soft"* rather than as a jitter bug.

Two choices in there are not FSR's, and both are one line to reverse:

- 🔴 **Our base is 16 where AMD's is 8.** At 1:1 — which is every capture that exists today — 8
  phases against a minimum blend rate of 1/64 means a pixel that never rejects its history
  averages each of eight points seven times over instead of covering more of the pixel. **Set
  `JITTER_BASE_PHASES` back to 8 if the transliterated passes disagree**: their accumulation
  constants are tuned against AMD's count, and that count is one of the things in the port that
  cannot be guessed.
- **A ceiling, `JITTER_MAX_PHASES` = 144** (3×, FSR's Ultra Performance preset). Not tidying: a
  render width of zero — a minimised window, a target queried a frame early — squares to tens of
  millions of phases, and a period that large is a sequence that **never repeats**. The
  accumulation would then drift instead of closing a cycle, which is soft in a way no capture
  explains.

The split itself is not built: `Vbuf64Stage::jitter_phases` passes its own width as both
arguments, so today's answer is 16 and **the second argument is the single thing that changes**
when step 4 separates them. `Jitter::at` takes the **render** target's size — the camera is
jittered by a fraction of the pixel it actually rasterises, and measuring it against the output
would shrink every offset by the ratio.

#### ✅ Steps 2–3, as built — and one premise in the plan was wrong

🔴 **The plan said step 3 was "today's resolve uses a neighbourhood clamp, which is the crude
version of this". It was not.** The resolve has clipped against a YCoCg mean ± σ AABB since it
was written — Playdead's, clip and not clamp, at one sigma for the reason recorded in
`taa.wgsl`. The step was written from memory rather than from the shader. What was actually
missing was the *other* half of step 3, the **disocclusion mask**, and that is what got built.

| | before | now |
|---|---|---|
| **Dilation** | 5 taps at **2** texels (Karis' cross) | **9 taps at 1** (FSR's 3×3) |
| **Variance clip** | YCoCg, 1σ, clip-not-clamp | unchanged — it was already there |
| **Disocclusion** | ❌ nothing | reversed-Z depth compared at the reprojected address |
| **Confidence counter** | read at the pixel's **own** address | read at the reprojected one |

**Why the dilation narrowed rather than widened.** At two texels the closest-depth winner can be
a surface that does not touch this pixel at all, so a thin foreground object hands its velocity
to a two-pixel skirt of background — the object drags a halo. Step 4 makes that worse by
construction: after the resolution split one input texel is 1.5 output pixels, so a two-texel
reach is three.

**Why the disocclusion mask is not redundant with the clip.** The clip catches a history whose
*colour* no longer fits its neighbourhood. It cannot catch one whose colour fits perfectly and
belongs to a surface at a different distance — a wall revealed from behind a pillar, in front of
a wall of the same shade. That one survives the clip and ghosts for the twenty frames the blend
takes to forget it.

🎯 **Reversed-Z pays for itself here.** The infinite-far projection maps `z = near / distance`
exactly, so the **ratio of two depths is the ratio of the two distances**. The whole test is a
divide: no linearisation, no near plane in a uniform, nothing to keep in sync with the camera.
The depth rides in the confidence target's second channel — `R16Float` → `Rg16Float`, two bytes
a pixel, no new attachment.

⚠️ **The tolerance is 10 % and deliberately loose.** It has to separate a foreground silhouette
from its background (tens of per cent) without firing on a camera walking forward (a few per
cent per frame at any speed a player uses). Tighten it and the resolve rejects everything the
moment the camera moves — which still costs both passes and reads as *"TAA does nothing here"*
rather than as a bad constant. `a_slow_pan_keeps_accumulating` exists to fail if that happens.

🔴 **This is the cheap test, not FSR's.** FSR reconstructs the previous frame's depth into the
current grid — an extra pass with atomics — and is exact under any camera motion. Ours compares
against this pixel's own depth, so axial camera motion shows up as a small error everywhere at
once. That is what the loose tolerance absorbs, and it is the thing to revisit if the mask ever
misbehaves on the device.

⚠️ **Not judged by eye yet.** These are the two steps whose payoff is visual, and the handheld
run has not happened.

🔴 **And a test-harness trap that cost a debugging round:** `tests/common` hands every case in a
binary the **same** device, so four cases running at once segfault radv intermittently — and
pass reliably under `--test-threads=1`, which is the worst possible way to be told. That binary
is now serialised behind a mutex, the same pattern `gpu_scopes.rs` already used.

⚠️ **The transliteration's real risk is that it has no oracle**: nothing to diff against, so
validation is by eye. If it ever degenerates into *"it looks wrong and I do not know why"*, the way
out is to build the deferred FFI backend (#536) **as a reference to compare against** — that is a
debugging tool, not a change of plan.

🔴 **And nothing below us is going to solve this.** `wgpu` is a GPU API abstraction and ships no
render techniques by design — no TAA, no shadows, no upscaling, and it never will. The layer that
would is Bevy, and Bevy is **binding vendors rather than building one**: DLSS integrated through
`dlss_wgpu`, FSR / XeSS / MetalFX noted as *"would not be a challenge to integrate"* later, and
frame interpolation and **dynamic resolution scaling explicitly not planned**. There is no port
target coming. What `wgpu` does give us is the three primitives in the table above, which is
exactly enough.

**What survives from the FFI plan, and it is not small:** #536's trait, `UpscalerCaps` and startup
selection are **built in Phase 1 with ours as the first backend behind them**. Building the seam
while there is one implementation is what makes the second one a day's work; building it after is
a refactor. And `UpscaleInputs` stays **FSR 3.1's six** — jittered colour, depth, motion vectors,
jitter offset, `exposure`, reset — which is what makes *"más adelante"* a configuration change.

🎯 **The corpus is written down in #481 with a licence column**, because that column is the trap:
FSR 2/3.1's HLSL is **MIT and copyable** and is the primary reference; Bevy's is MIT/Apache;
Karis 2014, Playdead's INSIDE (where the YCoCg variance clipping comes from), Salvi and the Decima
talk are papers to implement from. 🔴 **UE5 TSR is the closest existing thing to this exact
category and is under Epic's EULA — read the talks, never the source.** FSR's is MIT and solves
the same problem, so there is no reason to go near the encumbered one.

🔴 **FSR 4 is DirectX 12 only, and that decides everything about it.** Not a licence limit and
not a hardware one: AMD has shipped no Vulkan backend for FSR 4, so *"it cannot be integrated
into games that use the Vulkan API"*. Which means:

| | FSR 3.1 | FSR 4 / 4.1.1 |
|---|---|---|
| **Windows** | ✅ VK or DX12, MIT source | 🟢 real path, via `wgpu`'s D3D12 backend and `as_hal::<Dx12>()` |
| **Linux — this machine and the OneXFly** | ✅ native VK backend | ❌ no D3D12 on Linux, so none |

So FSR 4 is **a desktop-Windows image-quality feature that costs a second `unsafe` interop
path**, and it does nothing for the 13.9 ms problem, because the device the budget is about runs
Linux. It is **deferred, not refused** — the third backend behind the trait, after ours and after
FSR 3.1. ⏭️ The single fact that would move it up is AMD shipping a Vulkan FSR 4.

⚠️ Adrenalin's automatic upgrade of an FSR 3.1 integration to 4.1.1 is **DX12-only too**, which
cuts both ways: no free FSR 4 on a Vulkan integration, and no surprise change to an image we
validated. And *"FSR 4 on Linux"* as it exists today — VKD3D-Proton 3.0, with an INT8/FP16
fallback its own authors warn costs *"significant performance overhead and noticeably reduced
image quality"* on RDNA 2/3 — requires being **a Windows binary under Wine**. A native ELF has
none of it.

It is also, on the numbers, **the largest single lever on this board**. Rendering at 67 %
linear is 44 % of the pixels, and per-pixel shading is what dominates the frame:

| | today | at 44 % of the pixels |
|---|---|---|
| `shade: compute (half rate)` | 10.969 ms | ~4.9 |
| `shade: upsample` | 1.533 | ~0.7 |
| temporal resolve | 2.883 (`taa`) | ~2.0–2.5, replacing it |
| **net** | | 🎯 **≈ −5 ms of 24.8** |

Every other item is bounded far below that: all shadows total **1.153 ms**, the cull 0.040, the
grid 0.156. And unlike them it **compounds** — every per-pixel cost added afterwards is bought
at 44 %.

⚠️ **The saving is arithmetic, not a measurement.** It assumes the resolve costs what today's
`taa` costs; a real FSR 3.1 may cost more, and on this iGPU that has to be measured before the
−5 ms is quoted as a result.

⚠️ **It is a reconstruction, so it is still a trade.** 1280×720 *output* is a hostile case
because there is little detail to reconstruct from. The device decides. Which is why #254 now
also owns the **non-temporal** fallback — `None | Spatial | Temporal`, with CMAA2 over SMAA 1x
for a compute frame with no LUT assets to ship.

**Phase 2 — the structure the light and shadow side needs: #866.** One page pool (bricks out of
an atlas, not an octree), clipmap levels for range, and invalidation by reach rather than by
the world. It is not three features, it is one structure with three consumers — and this
project has already built and measured the small version of each part: the froxel grid (#780)
produces "which lights need detail where", and #847 proved invalidation-by-reach is worth
**2.781 → 1.153 ms** at cube granularity. **Demoted below #481** because its payoff is scale
and memory, and the frame's problem today is cost per pixel.

🔴 **Measured 2026-08-20, and it settles Phase 2's first move (PR #927).** The census —
`cargo run --example measure_shadow_pages` — is built to *Unreal's* configuration read off
[the UE 5.8 VSM
documentation](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine)
rather than quoted from this board: 16k virtual, 128-texel pages, clipmap levels 6..22 for
the sun and a mip chain for locals, levels picked *"by projecting the size of the screen
pixels into shadow map space"*.

**The marking input is the decision, and the sun is where it shows:** on
`many_lights.scene` the sun's clipmap residents **15 770** pages when every cell of the
frustum is marked — 277x the theoretical floor — and **118** when only the cells containing
geometry are, about twice that floor. A froxel is a box of mostly empty air, and Epic says
it in one sentence: *"depth buffer analysis is used as the primary method of marking pages
that are needed to render"*. So #866's own *"read it off the froxel grid that already runs"*
is the sentence this refutes. Two sweeps run as predictions moved that count 31 % and 25 %
where the surface filter moves it **133x**, so it was an area rather than a dicing artefact.
**Neither page size nor virtual size matters**: flat within 2 % across 64/128/256-texel
pages, *identical* across 4k/8k/16k virtual maps.

🎯 **What it says about the engine as it stands.** For the content shipping today — five
casting lights — the pool is **14.1 MiB against 152**: eleven times less, same image. ⚠️ But
local lights barely benefit from better marking (**1.2x**), because `range` already bounds
them to the cells near geometry: a hundred casting local lights cost **424.9 MiB**, or
**6 916 pages** — past Epic's open-world recommendation of 6 144 and into the band they say
thrashes. 🔴 And `r.Shadow.Virtual.MaxPhysicalPages` defaults to **4096 pages = 256 MiB**,
which is *more* than this engine's 152 MiB of fixed allocations: **the pool is not
inherently smaller, it is adaptive.** It replaces a cap of four slots with a cap of memory,
which on a handheld is still a cap — so the next lever is the **density target**, not the
marking, and any summary promising that a hundred casting lights become free is wrong.

🔴 **The table cannot be flat, and that decided Phase 2's second move (PR #930).** With
128-texel pages, a mip chain per cube face and a 17-level clipmap, 101 lights and a sun
address **28 409 856 virtual pages**. One bit each is the 3.4 MiB mark bitmap and that is
why marking was affordable; one `u32` each is **108 MiB — 42 % of the 256 MiB pool it would
index**, to describe pages 99.99 % empty. It also kills the obvious allocator: a sweep over
the virtual space is a 28-million-thread dispatch to find ~2000 set bits. So the table is
sized to what is **resident**: open addressing over `2 x pool_pages` entries, **64 KiB** at
Epic's 4096-page pool, which is what UE5 does too. The allocation itself is free —
`mark_bit` already reports the one thread that flipped a page's bit, so claiming a slot
there is an `atomicAdd` on a rare branch. ⚠️ The atlas texture is **not** allocated yet: 256
MiB that nothing writes until the raster lands.

🎯 **The raster landed for the SUN, and the seam is the cull (PR #931).** Four passes: cull
per clipmap level, compact the table into a dense per-level list, expand into
`(page, meshlet)` pairs, and **one** `draw_indirect` into an atlas where every page is a
sub-rect — 1681 pages as one render pass instead of 1681. 🔴 **A cull is per view, and that
is where the sun stops and the locals begin**: the clipmap is 17 views, 101 point lights
with six faces and an eight-level chain are **4848**, and the LOD selector is a two-pass
reduction over the meshlet DAG. Local pages are marked, allocated and **reported as not
drawn**; drawing them needs the cull moved onto the GPU as one multi-view dispatch. Pool
default dropped to **2048 pages = 128 MiB**, against the **152 MiB of fixed allocations
standing today for four lights**. ⚠️ No cross-frame caching yet, and nothing samples the
atlas — that is #477.

🎉 **#477 cerrado: las páginas se samplean y la sombra del sol sale del pool (PR #932).** El
lector camina niveles en vez de recalcular cuál se marcó — reproducir esa aritmética sería una
TERCERA copia, y un nivel de más es un lookup que **falla**, o sea una sombra que desaparece en
lugar de una a escala equivocada. Cualquier página residente que contenga el punto sirve.
⚠️ **El ráster y el shading son UN fragment shader fusionado**, así que no hay depth para marcar
hasta que el sombreado terminó: lo que se samplea es lo del frame anterior. El modo de falla es el
correcto — una página nueva sale **iluminada** un frame, no mal. Los taps son `textureLoad`
clampeados dentro de la página: un filtro de hardware no sabe dónde termina, y los téxeles de al
lado son de otro nivel del clipmap. **Todos los knobs pasaron a `.rendersettings`**, grupo
`Shadows: virtual pages` junto a `sun cascades` y `contact`. 🔴 **El rate de marcado se eliminó**:
decidía cuántos hilos, ahora decide qué páginas EXISTEN.

🔴 **2026-08-24 (12) — LA MEDICIÓN EN LA OneXFly: EL TRACK DE VSM CUESTA ~34 ms Y NINGÚN
SCOPE PODÍA VERLO (#948).** `many_lights` por Steam→gamescope, caliente, 20 W: frame **mediana
46.56 ms (21.5 FPS)**, p99 98.30. La captura declaraba **11.4 ms de GPU, plana en todos los
deciles**; `drm-engine-gfx` declaraba **969 ms/s — 93% del wall, ≈45 ms/frame**. `fdinfo` por
proceso cierra la discusión: `roll_a_ball 968.99`, `gamescope 0.00`, `mangoapp 0.00` — **no es
el compositor y no es remote play, es nuestra propia cola que no drena**, y por eso
`vkAcquireNextImageKHR` bloquea 69 ms en los frames lentos. El encoder del frame abría
exactamente DOS scopes de GPU (`cull` y `raster + shade`) y grababa `record_page_marking`
**entre los dos y dentro de ninguno**: el mark, los 17+ culls de clipmap, la compactación, la
expansión y el draw caían bajo ningún nombre. Peor, la captura DESVIABA: su chequeo de
correlación decía "la variación no la explica el trabajo de GPU" (r = 0.198) — cierto del
trabajo **medido**, y se lee como "buscá en otro lado" cuando tres cuartos del trabajo no
estaban en la serie. `4bea7050` es SOLO instrumentación: `shadow pages` → `page mark` +
`page raster` → `page cull` / `page expand` / `page depth` (los cuatro escalan con cosas
distintas — niveles, páginas residentes, pares, téxeles cubiertos — así que un número sobre el
conjunto no dice cuál creció). ⚠️ **Dos tests pasaban por encima del agujero**:
`the_page_passes_are_profiled` decía cubrir "los dos entry points que graban el trabajo de
GPU" y sólo afirmaba `profiling::scope!`/`#[profiling::function]`, que miden la GRABACIÓN, no
los dispatches; y `gpu_scopes.rs` deletreaba a mano el bundle del path R64 en vez de llamar a
`all_required_features()`, se comía `SHADER_F16` y los **tres** tests del path que toma la
OneXFly morían en `create_shader_module` sobre `fsr3_accumulate` — el camino que se estaba
midiendo no tenía un solo test verde. ⏭️ **NEXT = redeploy + recaptura**, y recién ahí se sabe
cuál de los cuatro pases se come el frame. `KOOCH_SHADOW_POOL_PAGES` (default 2048, rango
4..8192) es la palanca de A/B. 🔴 **`virtual_shadows` NO se flipea a ON hasta tener ese
número.** Aparte, 2874 MiB de VRAM en una handheld quieren su propia mirada.

🎯 **2026-08-23 (11) — EL PRÓXIMO FRENTE, DECIDIDO: EL JUEGO TIRA DEL ENGINE.** Cerrado el
hilo VSM (falta solo la medición en la OneXFly, que corre el user con su build), lo que sigue
es **A: mecánicas + un nivel real**, con dos issues nuevas que lo habilitan: **#946 — CSG de
blockout** (clase Godot CSG, NO ProBuilder: primitivas + booleanas → malla que cae directo al
pipeline de meshlets existente; investigar crates de booleanas ANTES de escribir una — es un
cementerio de edge cases) y **#947 — colisión y oclusión de cámara** (clase Phantom
Camera/Cinemachine: spring-arm con shape-cast de Rapier — no un ray, la cámara tiene near
plane —, whiskers de oclusión, damping correctivo separado del de follow; el sistema de
cámaras quedó incompleto y un nivel real lo va a hacer notar de inmediato). **GI confirmada
en el roadmap**: es **#450 (surfels)** — el user la nombró GIBS (EA SEED 2021), que SÍ usa
raytracing para la radiancia por surfel pero con presupuesto de rayos desacoplado; 🔴 **el
engine NO es solo low-end**: en high-end (9070 XT) el update de surfels puede usar ray
queries de wgpu (`EXPERIMENTAL_RAY_QUERY`, Vulkan), en la handheld la misma estructura se
alimenta de un sampler barato (SDF #449 como far-field) — una estructura, dos proveedores de
rayos, el preset (#889) elige. ShaderForge-like: descartado por ahora (la tool más cara, un
solo artista que ya escribe WGSL). Pendientes de perf que siguen vivos detrás de esto: #824
(compute shading con luces en LDS, el #1 medido de #823) y el flip del default de
`virtual_shadows` tras la medición.

🎉 **2026-08-23 (10) — LAS SOMBRAS CLÁSICAS DEJAN DE RETENER SU MEMORIA BAJO LA VSM (#945).**
Lo que quedaba del defecto #5 era la MEMORIA (los draws ya estaban gateados: `draw_cascades`
mató los 0.33 ms, y spots/points van con listas vacías bajo pages): con sol presente,
`nothing_casts` era falso y el atlas de 64 MiB + 6 MiB por cubo quedaban alocados para un
lector que ramifica a páginas. No pueden ir a CERO — el bind group del shading necesita views
vivas y wgpu rechaza texturas de 0 layers — así que van a un TOKEN: atlas en el piso del
clamp (256), UN cubo de 16 téxeles → **<0.5 MiB donde había 88**. La decisión es una función
PURA (`classic_shadow_alloc`) y la clave de release pasó de un `u32` de téxeles a una tupla
`ClassicAlloc` — el test `a_floor_sized_atlas_still_swaps` clava el edge que el u32 pelado
perdía: un autor con cascadas YA en 256 no habría liberado los cubos al togglear. La puerta
de resize-release existente hace el swap en ambos sentidos sin código nuevo. Con esto el
frame bajo VSM paga SOLO la VSM → la medición en la OneXFly mide lo que dice medir.

🎉 **2026-08-23 (9) — EL BOUND DE RECEPTORES (#940): EL PLAN OLSSON QUEDA COMPLETO.** PMCD
de Olsson §4 a granularidad de PÁGINA (más fino que el per-face del paper): cada sample que
marca la página de una lámpara es un receptor y el marking hace `atomicMax` de su distancia
RADIAL a la luz en la 5ª palabra de la tabla (`PAGE_CELL` 4→5; floats positivos bitcast a
u32 ordenados = atomicMax sobre distancias); `age_view` la borra cada frame (0 = sin datos =
nunca rechazar → los rigs plantados y el sol quedan intactos). La compactación la copia a
`page_list` (vec2→vec4 — el expand está EN el límite de 8 storage buffers y no puede bindear
la tabla), y la expansión de lámparas gana UN rechazo: caster cuyo punto MÁS CERCANO queda
detrás del receptor más lejano de la página no ocluye nada que el frame sombree (radial =
conservador; la rotación del spot preserva longitud → una comparación para ambos kinds).
Contador `depth_rejected` en la línea de pair-tests del panel — el número que dice si la 5ª
palabra paga su memoria. Test `a_caster_behind_every_receiver_pairs_nothing`: dos corridas
idénticas (bound plantado vs 0) y el contador tiene que IGUALAR los pares que desaparecieron
(cerró exacto a la primera). Con esto, TODO el plan derivado del paper está implementado:
cull jerárquico (#939) → caché de contenido (#477/#866) → filtro (#941) → prioridad (#942)
→ bias (#943) → gate (#944) → max-depth (#940). Lo que sigue es MEDIR.

🎉 **2026-08-23 (8) — LAS LUCES QUE NADIE PUEDE RESOLVER NO CASTEAN (#944).** El gate de
cobertura de Epic (`PruneLightGridCS`), como UNA comparación dentro del loop de marcado que ya
tiene todos los operandos: una luz local cuyo rango ENTERO proyecta bajo `shadow_min_pixels`
de radio en pantalla (nuevo knob en `Shadows: virtual pages`, default 8 px, 0 = off) no marca
páginas — sigue ILUMINANDO, los lectores caminan su chain, no encuentran nada y devuelven
lit, y recupera su sombra el frame en que la cámara se acerca. El sol nunca se gatea (no
tiene radio) y el gate yerra hacia castear (mide la esfera de rango, no la parte iluminada).
El paint del debug aplica el mismo gate. Contador nuevo `culled` (pares rechazados) en la
línea del censo del panel. Tests: `a_tiny_light_casts_nothing` (lámpara de ~13 px bajo gate
de 32 → 0 residentes, `culled > 0`, `pairs` idéntico — el gate corta el marcado, no el walk
del grid) + `shadow_min_pixels_reaches_the_settings` (la lección del defecto #1: un setting
que el frame no alcanza se shippea inerte). Con esto la cadena de #942 queda completa:
prioridad (quién) → bias (cuánto) → gate (si siquiera).

🎉 **2026-08-23 (7) — EL BIAS DE RESOLUCIÓN HACE QUE LA DEMANDA QUEPA (#943).** Feedback
GPU-only, cero readback: `bias_view` (1 hilo, al final del marking) lee el cutoff del plan y
mueve un bias persistente por vista un paso por frame — bajo presión las LOCALES pagan primero
(hasta 4 niveles), el sol recién cuando ellas no tienen más que dar (hasta 2); cada nivel es
un cuarto de las páginas. Los lectores NO cambiaron: ambos caminan su chain desde lo fino y
toman la primera página residente, así que un marcado más grueso es simplemente lo que
encuentran (el debug paint aplica el mismo bias o pintaría páginas que el marking nunca
eligió). La vuelta es de dos vías y esa asimetría ES la histéresis: si la aritmética PRUEBA
que un nivel más fino entra (slack ≥ 3× la demanda de esa parte) baja al instante; donde no
puede probarlo — los niveles gruesos del clipmap NO cuadruplican, el ×4 sobre-bloquea, lo
midió el test — PRUEBA un paso tras 16 frames de paciencia y el raise ordinario revierte el
trial fallido al frame siguiente (las páginas gruesas aún residentes atajan a los lectores
mientras tanto: un trial fallido cuesta un frame de fallback, no uno de sombra faltante).
Test de aceptación `the_bias_settles_the_denials`: pool de 4 con demanda de ~11 → el bias
escala hasta que `denied == 0`, se queda quieto 3 frames (sin oscilación), y con la demanda
relajada vuelve a (0,0) solo. El panel imprime el bias vigente; uno que queda alto es el pool
diciendo que es chico para la escena. `RANK_WORDS` 36→40 (bias + paciencia persistentes; el
clear por frame ahora borra SOLO el histograma).

🎉 **2026-08-23 (6) — EL POOL ASIGNA POR RANGO, NO POR ORDEN DE LLEGADA (#942).** El
diagnóstico salió del propio panel: **7 674 páginas pedidas contra un slice de 1 024** y un
estado estacionario `1022 reused · 0 new · 0 evicted` — el que agarró un slot primero lo
retiene para siempre (residente → re-marcado → edad refrescada) y 6 652 requests hacen
inanición eterna; mover la cámara producía pedidos que jamás aterrizaban. Tres dispatches
nuevos al final del marking: `plan_view` (prefix-sum del histograma de demanda por rango
contra el presupuesto del slice → rango de corte + quota + spare), `preempt_view` (desaloja
lo que el plan no financia; los residentes del rango de corte toman la quota ANTES que los
nuevos — a igual importancia, una página CON contenido le gana a una sin), `adopt_view`
(asienta lo financiado; lo demás se DENIEGA y se cuenta). El rango es el nivel, grueso
primero: el clipmap del sol (rangos 0..17) delante de toda lámpara, y dentro de cada chain lo
grueso delante de lo fino — bajo presión se pierde detalle, nunca cobertura, y el sol nunca
pierde contra una lámpara. `page_touch` ya NO asigna: la demanda se anota donde se gana el
bit y la asignación es del plan. La aritmética cierra por construcción (el plan financia
exactamente `slice` asientos y la preempción libera lo no financiado → `overflow` del
allocator = 0 SIEMPRE; toda escasez es una *denial* con rango). Dos tests de aceptación:
`the_survivors_are_the_top_ranks` (más demanda que slots → todo residente ≤ cutoff, espejo
CPU de `entry_rank`) y `a_saturated_pool_reseats_on_move` (pool saturado + cámara movida →
`claims > 0` y `preempted > 0` EN EL MISMO FRAME, no a los `max_age`). El binding 9 (libre
desde la tabla plana) se gasta en el rank state: el layout queda EN el límite downlevel de 8
storage buffers. ⚠️ #942 no hace que 7 674 entren en 1 024 — eso es el bias de resolución
(#943) y el gate por cobertura (#944).

🎉 **2026-08-23 (5) — BLUR CONFIGURABLE (#941): `shadow_softness` en RenderSettings.** El
filtro de páginas generaliza de bilineal fijo a caja Castano-class de ancho configurable en
téxeles (1 = bilineal exacto del cube path, el default; 2/3/5 con pesos de borde `frac`-clipped
y precisión sub-téxel; costo `(W+1)²` loads POR LUZ POR PÍXEL — por eso el default es sharp y
la opción ancha lleva su factura en el label). El ancho viaja en `world.w` del uniform del
raster (el shading bindea ESE buffer — una escritura sirve a ambos). Cadena completa:
RenderSettings → `shadows()` → `ShadowSettings.page_softness` → `PageSettings.softness` →
`raster.set_softness` → uniform → `inti_page_filter`, con test de alcance
(`shadow_softness_reaches_the_published_settings` — la clase de bug que shippeó
`virtual_shadows` inerte). Sin blocker search: penumbra uniforme, no contact-hardening (eso
sería PCSS, fuera de #941).

🔴 **2026-08-23 (4) — EL USER PROBÓ: el cache rinde ("muchísimo más performante") pero
`many_lights` tiene CIEN luces y el cap era 64.** El panel lo decía entero: 2.4M pares/111k
samples ≈ 22 luces por píxel — no 16. Las 36 luces en slots 64..99 caían en la rama over-cap:
121 páginas dropped, un tercio de la escena sin sombra, y cada luz SIN sombra lavando las
sombras de las vecinas (el "se borran/no se suman" del user era esto — la suma por luz del
shading es correcta; faltaban las sombras de un tercio de las luces). Fixes (`—`):
`LAMP_CULLS` 64→**256** (el presupuesto del clustering); la arena de errores se dimensiona por
las luces ACTIVAS del frame, no por el cap (256 slots sobre una escena vacía no pagan arena);
el WARN ahora distingue "luces sobre el cap" de "sin espacio" y dispara solo en la TRANSICIÓN
(con luces animadas, `pages` se movía cada frame y re-armaba el warn — 2 000 líneas idénticas);
test nuevo `a_hundred_lamps_compact_without_drops` = la forma exacta de la escena. Pendiente
del feedback del user: **blur configurable = #941** (siguiente).

🎉 **2026-08-23 (3) — LAS PÁGINAS CACHEAN SU CONTENIDO ENTRE FRAMES (#477/#866): "cached
pages are effectively free" quedó implementado.** El pool ya persistía slots; ahora persiste
el DEPTH. La 4ª palabra de la tabla volvió como **content stamp** (la generación bajo la que
se dibujó; 0 = sin contenido) y la compactación saltea toda página residente cuyo stamp
coincide: ni lista, ni expande, ni dibuja. **Murió el clear de capa entera**: el depth pass
carga la capa (`LoadOp::Load`) y limpia SOLO los rects sucios con un quad por página (compare
`Always`, reversed-Z 0). Generaciones (hash FNV, nunca 0): por NIVEL del sol (centro snapeado
— espejo exacto de `sun_centre`, verificado por test dedicado —, dirección, y el eje del ojo a
lo largo del sol porque el origen de profundidad viaja con el ojo), y por LÁMPARA (posición,
dirección, range, kind, cono — la granularidad de UE5). Invalidación por movimiento:
`instance_bounds` (#847) ya tenía esfera+hash por instancia → diff contra el frame anterior →
esferas viejas Y nuevas al `cs_invalidate`, que apaga el stamp de toda página alcanzada (por
página en el sol, por luz en lámparas; por celda = refinamiento en #866). Overflow de la lista
de movidos o del pair list ⇒ bump de scene generation = todo redibuja UNA vez, nunca stale. El
panel ahora imprime `rastered · cached ·` (criterio #477: sucias <5%). El rig lo prueba en
caliente: 2º frame ⇒ 0 listadas, 2 cacheadas, atlas intacto; caster movido ⇒ vuelven las 2 y
el redraw reproduce la escena. ⚠️ Corrección honesta: la lámpara fuera de alcance que el
commit anterior decía plantar en el rig NO estaba (un splice fallido la perdió y el assert
pasaba trivialmente) — plantada de verdad en este commit.

🎉 **2026-08-23 (2) — EL CULL DE LÁMPARAS ES UNA JERARQUÍA EN GPU (#939), y la técnica del
paper quedó completa en su parte de culling.** El user trajo el paper fundacional (Olsson et
al. 2014, *Efficient VSM for Many Lights* — el ancestro del VSM de UE5) y pidió completar la
técnica ANTES de medir. Gap analysis contra Kóoch: clustered shading ✅ (#780), selección de
resolución ✅ (mejor: por página vía `wanted`), projection maps ✅ (la expansión solo empareja
contra páginas residentes), multi-draw ✅ (un `draw_indirect`), LOD ✅ (mejor: DAG de meshlets).
Faltaban: **el cull jerárquico (§3.4/§5.2)** — hecho hoy —, el max-depth cull (→ #940), el
filtro suave (→ #941) y la caché de contenido (ya en #477/#866). Lo de hoy: `lamp_cull.wgsl`,
4 dispatches compartidos por TODAS las lámparas, **una vez por frame** (view-independent — la
segunda cámara del editor reusa los survivors): (1) pares luz×instancia (esfera de la luz vs
esfera del mesh, `mesh_bounds` del #847 subido a GPU), (2) args indirectos, (3) **la reducción
de error por grupo del #465 para todas las lámparas en UN dispatch** — arena
`[slot × group_capacity + group]`, coherencia entre siblings intacta, sin costuras en los
casters — y (4) el cull (LOD perspectivo desde la luz + range + cono) emitiendo a slices fijos
de 4096 por lámpara, counts directo a `visible_counts` (sin copia, sin bind groups por
lámpara). Murieron: los 32 `MeshletCull` por lámpara de la mañana, su loop CPU y sus bind
groups. `LAMP_CULLS` 32→64 (un slot ya no cuesta un cull; techo honesto = la arena,
`64 × group_capacity × 4 B`). El rig ahora planta además una lámpara fuera de alcance y
verifica su slice VACÍO. Pendiente nombrado en #939: ranking de slots (hoy orden de buffer).

🔴 **2026-08-23 — LAS LÁMPARAS DEJAN DE PEDIR PRESTADOS LOS SUPERVIVIENTES DEL SOL: un
cull por lámpara.** El "cero culls nuevos" de abajo era el defecto, medido en dos síntomas del
user: la sombra de una point se **desintegraba al acercar la luz al objeto** (pedía octavas
finas → buckets finos → cajas ortográficas chicas centradas en la CÁMARA → sus casters quedaban
fuera y el cull se los comía), y la spot dibujaba con **meshlets raíz** (bucket grueso → LOD del
sol grueso → la esfera facetada). Una lista de supervivientes es un LOD elegido para una VISTA;
las del sol son de las vistas del sol. El fix es la receta del cube path retirado (#777):
**un cull por luz puntual** — frustum = caja ortográfica de `2×range` centrada en la luz, LOD
**perspectivo desde el ojo de la luz** (`with_lod`, viewport `LOCAL_MAX_TEXELS`, 90° ⇒
`proj_scale_y = 1`) — y **una sola lista sirve las 6 caras y toda la cadena** porque el error
perspectivo ya escala con la distancia. No es la explosión 4848 que este diseño temía: es
`17 + lámparas` culls, cap `LAMP_CULLS = 32` (el `MAX_POINT_SHADOWS` del camino clásico; una
luz sobre el cap queda listada y contada como dropped, no silenciosa). La compactación bucketea
las locales por **slot de luz** (`chain.x + slot`), murió la 4ª palabra del "ask" (la tabla
vuelve a 3 palabras/entrada) y el binding de lights de la compactación se retiró. El rig
end-to-end ahora planta fina+gruesa y verifica que ambas caen en el bucket de SU lámpara y que
el atlas trae piso+caja del cull propio.

🎉 **2026-08-22 — LAS POINT Y SPOT LIGHTS DIBUJAN Y SE SAMPLEAN.** Cinco piezas, ninguna
útil suelta, y por eso `mark_local` reclamaba `false` hasta que estuvieron las cinco:

| pieza | qué era |
|---|---|
| **bucket = OCTAVA** | Un bucket es una densidad, no una luz ni una cadena. `page_octave` está anclada para que el nivel L del clipmap del sol caiga en el bucket L **exacto**, así una lámpara cae en listas de supervivientes que los culls del sol **ya llenaron**. Medido: una lámpara de 10 m ocupa `[0,0,0,1,2,3,4,5]`. **Cero culls nuevos, y el costo no crece con la cantidad de luces** |
| **cono en `cs_expand`** | Una página de lámpara es un frustum desde un punto, no una losa; el test esfera-caja es incorrecto a toda distancia salvo la que la caja usó |
| **`page_clip_w`** | La página era un **mapeo, no una proyección**: se dividía por vértice y el rasterizador recibía `w = 1`, así que el interior del triángulo se rellenaba con rectas entre tres esquinas divididas por separado. Wrong de forma coherente y direccional — se leía como *todas las sombras apuntando al mismo lado* |
| **`face_local`** | Rechazar un vértice por caer en otra cara **no elimina el triángulo**: el clipper interpola y dibuja una cuña en cada costura. En pantalla, una **barra recta de oclusión falsa** cruzando el pool. Ahora se proyecta sin preguntar y un punto detrás vuelve con `w` negativo |
| **el LECTOR** | `inti_point_shadow` sampleaba el cubemap pase lo que pase. 7937 pares por frame rasterizados y **nadie los leía**. Y el camino de páginas **no** se gatea con `shadow_slot`: ese slot es un índice de cubo y hay 32, que es el techo que las páginas existen para borrar |

`LOCAL_MAX_TEXELS = 2048` corta la cadena de una lámpara tres niveles — **factor 64 en las
páginas que puede direccionar**. Sin eso, 455 de 504 slots residentes eran de lámparas, al sol
le quedaban 49, y la tabla caminaba **9 tumbas por lookup**.

🔴 **2026-08-22 — EL COSTO NO ESTÁ DONDE LO BUSCÁBAMOS, Y LA TABLA HASH ES EL DEFECTO.**
Profiling de 1096 frames, con las lámparas dibujando:

```
raster + shade                   12.398 ms
  shade: compute (half rate)      6.432      ← el lector
  shade: compute                  4.011      ← el lector
shadows                           0.884      ← TODO el track: marcado, cull, compact, expand, draw
```

**El sombreado se come 10.4 ms y todo el track de sombras 0.88.** El híbrido de la expansión
—medido en **245×** de ahorro sobre 254 898 pair tests— optimizaría el 7 % del frame. No es ahí.

Lo que cambió: `inti_point_shadow` era **un `textureSampleCompareLevel`** — una instrucción de
textura con hardware dedicado. `inti_local_page_shadow` es un **walk en software**: hasta 5
niveles de cadena, cada uno con un lookup de hash abierto de hasta 32 sondeos, **por píxel y
por luz**. Se cambió una instrucción por un bucle anidado.

**Las tres fuentes del prior art coinciden en que el lookup es UNA lectura indexada:**

| fuente | qué dice |
|---|---|
| Chalmers, *More Efficient VSM for Many Lights* | *"virtual shadow maps are quite fast because they only require **a single texture lookup** in the final pass"* |
| Stephano, *Sparse Virtual Shadow Maps* | `pageTable[ivec2(floor(virtualTexCoords * numPagesXY))]` — **una indirección por píxel**, entrada de 32 bits con coordenada física + índice de pool + residencia |
| UE 5.8 | `SampleVirtualShadowMapLevel` → `VirtualToPhysicalTexel`, **un solo lookup** |

🎯 **Y el recorte de hoy destrabó la decisión que estaba bloqueada por memoria.** La tabla plana
se había descartado por costar **108 MiB** — pero ese número asumía darle a cada luz el espacio
virtual completo. Con `LOCAL_MAX_TEXELS`:

| | páginas virtuales | tabla plana |
|---|---|---|
| antes (cadena completa por lámpara) | 28 409 856 | **108 MiB** 🔴 |
| **después del floor** | **~485 000** | **~1.9 MiB** ✅ |

**Sesenta veces menos.** La razón por la que la tabla es un hash abierto desapareció, y con ella
el walk de 32 sondeos por píxel por luz.

🔴 **2026-08-22 (noche) — LAS ESCENAS SIN SOL ESTABAN ROTAS POR UN GATE MUERTO, y la spot por
tres mapeos.** Probado por el user en `roll-a-ball` (solo point lights): sombras destruidas y
las debug views de lámpara en magenta. Tres defectos (`dbf1b6c7`): (1) `record_page_raster`
retornaba temprano sin sol — comentario de ANTES de que existiera el ráster local ("their
raster is the next machine") — así que las lámparas marcaban páginas, quemaban slots del pool
y **nadie compactaba ni dibujaba nada**: el lector sampleaba el atlas viejo de otra escena.
Ahora el clipmap cae a -Y (el mismo default del marcado). (2) La **spot** era tres mapeos
distintos de una página: marcado y lector forzaban cara 0 con la UV del EJE DEL MUNDO, y el
ráster proyectaba por +X del mundo → `spot_local` en `page_table.wgsl` rota el offset para que
el eje de la spot SEA la cara 0, compartida por las cuatro pasadas como `sun_basis`
(test `a_spot_page_rotates_with_its_axis`, por las funciones del shader). (3) Las debug views
de lámpara se cegaban con `shadows_enabled` — flag de CASCADAS, 0 sin sol. Además: con páginas
activas se seguían dibujando los cubemaps y la layer de spot **que nadie samplea** (seis caras
por lámpara de costo muerto) — listas vacías bajo `virtual_pages` y el atlas fijo se libera; y
los logs INFO por frame bajaron a debug. ⚠️ Del capture del user (1073 frames, desktop): GPU
1.2 ms, CPU ~4.7, **`vkAcquireNextImageKHR` 17.0 de 24.6 ms** — el "no llega a 60" es el
swapchain, no el engine; `KOOCH_PRESENT_MODE=novsync` lo demuestra en un launch.

✅ **2026-08-22 — LA TABLA PLANA ESTÁ.** `page_table.wgsl` ya no tiene hash: el índice de la
entrada ES la página virtual, la primera palabra es `slot + 1` (0 = ausente), y el lookup del
sombreado es **una lectura indexada** — la forma de Chalmers/Stephano/UE5. Con ella murieron
los tombstones, el `sweep_view` entero, el buffer de keys (un binding menos en tres pasadas) y
los tres contadores del hash (`holes`/`probes`/`swept`). El espacio local se re-basó en el piso
— stride por lámpara **2 048 páginas contra 131 070** — y los slots de luces van acolchados de
a 64 para que agregar una luz no mueva ni una página residente. El walk del lector quedó en ≤5
niveles × una lectura cada uno (el del sol resuelve típicamente en el primero).

⚠️ Y lo que el prior art dice del ráster y todavía no tenemos: **caché de páginas entre
frames**. StraySpark: *"cached pages are effectively free"*; el juego entero de optimización es
mantenerlas cacheadas. Nuestro pool se vacía y se rellena cada frame.

🔴 **2026-08-21 — MEDIDO EN EL EDITOR: la VSM anda mal, y los números dicen por qué.** Dos
vistas alternando a 409x403, `many_lights`:

| | View | Game |
|---|---|---|
| `resident` (marcadas) | 2520 | 1666 |
| `local` (marcadas, NO dibujadas) | **2008** | 1646 |
| **páginas del SOL rasterizadas** | **40** | **20** |
| pares meshlet/página | 930 | 1064 |

**Cuatro defectos, en orden de gravedad:**

1. 🔴 **El pool se llena y desborda.** El panel lo dice solo: *"539 pages went unallocated —
   the pool is full"*, *"2048 of 2048 pool pages allocated · 100% full"*. `resident` 2520
   contra 2048 de capacidad: **472–539 páginas nunca reciben slot**, y por eso la compactación
   ve muchas menos de las marcadas.
2. 🔴 **Las luces locales se comen el pool y NADIE las dibuja.** 2008 de 2048 slots son
   locales, que el ráster todavía no soporta. Al sol —el único consumidor real— le quedan
   **40 páginas**. Por eso la escena casi no tiene sombra. **La asignación no tiene prioridad
   ni excluye lo que el ráster no puede usar**: marca, asigna y tira.
3. 🔴 **UN pool para DOS vistas.** `PageMarker`/`PageRasterizer` viven en el stage, no en la
   vista. Cada vista limpia y rellena la MISMA tabla cada frame, así que **lo que una vista
   samplea lo llenó la otra** — que es exactamente el "en una view se ve y en la otra no".
4. 🔴 **Tormenta de allocations.** Los bind groups se crean **dentro del loop de niveles**:
   17 `visible_bg` + 17 `expand_bg` por vista por frame, más los de los culls. Con dos vistas
   son >70 bind groups por frame sólo de este pase.

⚠️ **Sin explicar todavía**: 40 páginas dan 930 pares y 20 páginas dan **1064**. Menos páginas
y más pares no cierra; hay que mirar el mapeo página↔meshlet de la expansión antes de tocar
nada más.

✅ **2026-08-21 — el prior art quedó LEÍDO, y desmintió tres cosas que dábamos por ciertas.**
Del paper de Chalmers (_More Efficient Virtual Shadow Maps for Many Lights_, TVCG 2015) y del
source de UE 5.5 — `VirtualShadowMapPageAccessCommon.ush`,
`VirtualShadowMapPhysicalPageManagement.usf`, `VirtualShadowMapPageMarking.usf`,
`VirtualShadowMapBuildPerPageDrawCommands.usf`, `VirtualShadowMapPerPageDispatch.ush`:

1. **Cuando el pool se llena no se tira nada, y no hay prioridad por luz ni por nivel ni por
   distancia: es LRU puro sobre un pool que PERSISTE entre frames.** Cuatro listas de
   `MaxPhysicalPages` — `LRU`, `AVAILABLE`, `EMPTY`, `REQUESTED` — y una página no pedida
   sobrevive mientras `PhysicalPageRequestedAge <= MaxPageAgeSinceLastRequest`. Si
   `PopPhysicalPageList(AVAILABLE)` vuelve vacío, Epic sencillamente **no escribe nada** y el
   sampler cae a un nivel más basto. El overflow es degradación, no pérdida.
2. **🔴 UE5 NO hashea la tabla de páginas.** `CalcPageOffset` es aritmética plana:
   `id * VSM_PAGE_TABLE_SIZE + level_offset + x + y * dims`, **21 845 entradas = 87 KiB por
   shadow map**. Se mantiene chica porque una luz lejana **no recibe espacio virtual completo**:
   `VSM_MAX_SINGLE_PAGE_SHADOW_MAPS` son 8192 mapas de UNA entrada. Nuestros 108 MiB salían de
   asumir el espacio completo para las 101 luces — una decisión nuestra, no una ley.
3. **No se marcan páginas para consumidores que no existen**: `PruneLightGridCS` reescribe la
   light grid dejando sólo luces con `VirtualShadowMapId` y manda las distantes al final.
   Marcar y dibujar leen **la misma lista**.
4. **No hay pares (página, meshlet) ni loop de niveles en la CPU.** `FPerPageDispatchSetup` usa
   `DispatchThreadId.y` como índice en un buffer `VirtualShadowMapIds` — todos los mapas y todos
   los niveles en **un dispatch**. Y `CullPerPageDrawCommandsCs` emite **un comando por
   (instancia, nivel)** con un RECT de páginas, no uno por página.

⚖️ El source de UE está bajo su EULA: se estudia el **diseño**, no se copia una línea a Kóoch.

⏭️ **NEXT — y va PRIMERO: leer cómo lo hace quien lo hizo bien.** Los cuatro defectos de
arriba son de **arquitectura**, no de aritmética, y ya se demostró que este track adivina mal
cuando diseña sin fuente. Antes de tocar código:

| Fuente | Qué contesta |
|---|---|
| **Olsson, Sintorn, Kämpe et al. (Chalmers), _Efficient Virtual Shadow Maps for Many Lights_** | 🎯 **El caso exacto**: muchas luces + shading clusterizado + VSM. De ahí ya salió el marcado desde las view samples. Contesta el defecto 2 (cómo se reparte un pool entre muchas luces) y probablemente el 1 |
| **UE5: `VirtualShadowMapArray`, `VirtualShadowMapCacheManager`, `VirtualShadowMapPageManagement.usf`** | 🎯 Un pool para **N vistas** con tabla por vista → defecto 3. Y su política cuando el pool se llena → defecto 1 |
| **Nanite: la ruta VSM del rasterizador** | Cómo arman la lista de instancias `(meshlet, página)` → el misterio de los pares |

**Preguntas concretas a contestar con SOURCE, no con blog:**
1. Cuando el pool se llena, ¿qué páginas se tiran y con qué criterio? ¿Hay prioridad por luz,
   por nivel, por distancia?
2. ¿Se marcan páginas para luces que el ráster no va a dibujar, o el marcado ya sabe qué
   consumidores existen?
3. ¿La tabla es **por vista** o hay una sola con la vista adentro de la clave?
4. ¿Cómo se construye la lista de pares sin un bind group por nivel por vista por frame?

✅ **(b) y (c) hechos: la VISTA entra en la clave y los bind groups salieron del loop.**

- **El id de página lleva la cámara arriba**: `page = view * view_span + light * stride + …`,
  que es el `VirtualShadowMapId` de UE con un multiply en lugar de una tabla por id. El hash
  hace que agrandar el espacio de direcciones salga gratis.
- **La tabla ya no se vacía con `clear_buffer`**: un pase `clear_view` borra **sólo** las
  entradas de la cámara que va a marcar. Tenía que ser un pase porque el ráster está fusionado
  con el shading — una vista samplea un atlas de un frame atrás, así que vaciar la tabla entera
  al principio del frame deja a la segunda cámara leyendo lo que la primera acababa de borrar.
  **Ése era el "en una view se ve y en la otra no".**
- **El pool se SLICEA, no se comparte**: cada cámara tiene su rebanada y el atlas pasó a ser un
  **array con una capa por vista** — una capa es un attachment que una cámara limpia sola. Dos
  viewports cuestan lo que costaba uno: la rebanada es `pages / views` redondeado al cuadrado.
- **Los bind groups se construyen UNA vez** y se invalidan comparando los buffers que hay
  detrás. Lo que cambia por vista y por nivel viaja como **dynamic offset**. Eran 34 por cámara
  por frame sólo en el loop de niveles.
- 🔴 **El uniform del ráster tiene una rebanada por cámara.** `Queue::write_buffer` no está
  ordenado contra el encoder (#853): escribir el mismo rango dos veces en un frame le da a AMBOS
  pases el segundo valor — o sea que la cámara A rasterizaba su clipmap **con el ojo de la
  cámara B**.
- **El binding del lector se hace ANTES del pase fusionado**, no después: el pase fusionado ES
  el shading.

⚠️ **Todavía sin verificar en pantalla.** Los tests cubren el mecanismo — uno de ellos falla con
el comportamiento viejo y pasa con el nuevo — pero nadie miró un frame con dos viewports.

✅ **(a) hecho: el marcado ya no le reclama pool a las luces locales.** Medido en el editor con
las dos vistas: **991 y 1004 de los 1024 slots de cada cámara eran locales**, y al sol —el único
consumidor que el ráster tiene— le quedaban **33 y 20 páginas**. El pool se declaraba 100% lleno
sin producir sombra. Las páginas locales **se siguen marcando**, porque lo que costarían cien
luces proyectando es la medición que justifica todo este track; simplemente no gastan pool hasta
que algo las rasterice. Epic dice la misma regla como pase: `PruneLightGridCS` poda la light grid
a las luces que **tienen** un shadow map **antes** de que nada marque.

🔴 **2026-08-21 — el ráster de páginas culleaba EXACTAMENTE la geometría que proyecta.** Lo
intuyó el user mirando el editor: *"creo que las caras de las meshlets pueden estar invertidas"*.
Tenía razón, y no eran las meshlets. Entre un triángulo del mundo y el clip space de una página
hay **dos flips**, y sólo uno de ellos entra en el mapa 2D por el que el rasterizador decide el
winding:

- `sun_basis` devuelve `(s, u, f)` con `u = cross(s, f)` → determinante **-1**, base
  **zurda**, a diferencia del `look_to_rh` de las cascadas.
- `page_clip` niega la Y porque el rect de una página está en filas de téxeles —que van hacia
  abajo— y el clip space va hacia arriba. **El lector está de acuerdo con ese flip**, así que
  sacarlo espejaría todas las sombras en lugar de arreglarlas.

Medido en la GPU a través de esas mismas funciones: un triángulo que mira al sol sale con área
con signo **-0.25**, o sea `Cw`. El pipeline declaraba `Ccw`, así que `cull_mode: Back` tiraba
todas las caras que proyectan y dejaba **la cáscara trasera de cada malla cerrada**. Sombras
como manchas con agujeros que cambiaban de forma con el nivel del clipmap — y con él, con el LOD
del meshlet. De ahí el *"se rompe en base al meshlet"*.

⚠️ **Y el cull de meshlets empeoraba el cuadro**: `camera_in_cone` con la "cámara" en
`eye - sol * SUN_SPAN` conserva los meshlets que **miran al sol**, y el ráster tiraba los
triángulos que miran al sol. Lo que sobrevivía era un subconjunto casi arbitrario, agrupado por
meshlet.

⏭️ Falta: (d) el misterio de los pares, (e) re-medir. Y encima de todo eso, **lo que el prior art
dice que es el mecanismo y no una optimización: persistencia entre frames con LRU**, más una
clase "una sola página" para las luces lejanas.

**Phase 3 — the consumers, on top of #866 and not before.**

| | | Why it waits for the pool |
|---|---|---|
| **#450** | surfel / surface radiance cache | 🎯 **The only item on this board that changes the SHAPE of the cost** — from *pixels × lights every frame* to *cache texels × lights at a low rate*. A meshlet is a natural cache page, which is an advantage Lumen's cards and SEED's surfels both work around |
| **#477** | virtual shadow maps | Its justification is **scale and memory** — four cubes for a hundred lights, 152 MiB standing — **not frame time**, because shadows total 1.153 ms. Any summary promising milliseconds here is wrong |
| ~~#841 / #849~~ | which four lights get a cube | **Superseded if #866 lands**: pages allocated by need retire the question of slots handed out by rank |

**Phase 4 — the additive features, once there is headroom to spend.** #254 (post + auto
exposure), #771 / #248 (atmosphere), #731 (clouds, which cost 39 ms as written). Every one of
these *adds* to a frame that is 1.8× over budget, so they are gated on Phase 1 buying
something.

🎯 **…with one exception, and it is a prerequisite rather than a feature: auto exposure.** Every
temporal resolve — ours and every vendor backend — takes an `exposure` input and does its
history rejection in a perceptual space, and this engine's radiance is in the **hundreds**.
Feeding an unexposed image to a reconstruction is feeding it noise. So the exposure half of
#254 belongs *inside* Phase 1, which is the same conclusion already recorded about anything
that compresses range.

🔴 **The gate on the whole plan.** 24.8 ms of GPU against 13.9, in a scene built to break the
engine with a hundred shadow-casting lights. **A real level has never been measured**, and if
Phase 0 does not close most of the gap, the honest next move is to measure one before
committing to Phase 1's weeks.

#### A — the instrument, before the optimisation

`/run/user/1000/gamescope.*/stats.pipe` emits `fps=` and `focus=` and needs nothing
instrumented. **That is the outside measurement this roadmap has been asking for since the
doubled-frame section below**, and the first thing it did was disagree with us.

```
gamescope stats pipe   50-70 fps        (20.0 ms)
our capture            p50 41.4 ms      (24 fps)
gpu_busy_percent       93-99 %
GPU work per frame     ~31 ms, flat in EVERY decile
```

`gpu_busy` at 95 % with 31 ms of GPU work closes with ~32 fps, so the suspect is gamescope
— but *suspect* is not *refuted*, and this file has twice recorded a doubled-frame
hypothesis that later fell. The tiebreaker is `KOOCH_FRAME_METRICS=log` as a Steam launch
option: wall clock between frame starts, measured inside the game, no transport.

⚠️ `focus=steam` in that pipe means the game is **not** in front and the number is void.
Check it before believing anything — an unfocused window is how this project got a 5×
better and entirely false reading once already.

🟢 Re-confirmed while we were there: **the profiler client costs nothing.** Same run,
50.6 / 49.6 / 50.2 fps before, during and after attaching it. The "846 frames in 30 s" is
the transport dropping frames, not the game slowing down.

#### B — six milliseconds already being spent that buy nothing yet

The device frame, `many_lights.scene`, v0.2.41:

```
raster + shade                 28.6 ms
├─ shade: compute (half rate)  15.4      ← half the GPU frame
├─ taa                          3.7      ← new since 2026-08-14
├─ motion vectors               2.6      ← new
├─ shade: upsample              1.7
├─ tonemap                      0.8
└─ (self)                       4.2
shadows 0.82 · blit 0.55 · sky 0.31 · cluster grid 0.21
```

**TAA + motion vectors are 6.4 ms, 21 % of the GPU frame**, on a device already 2.2× over
budget. They are worth that only if something needs temporal averaging, and the one thing
that would have — #826's sampling — is **removed**: its noise was per froxel, and a
temporal resolve cannot integrate a 75x80 px block that repaints itself. The 6.4 ms
the resolve costs currently buys anti-aliasing and nothing else.

#### Measured, and not a 5×

Against the like-for-like capture of 2026-08-14, same scene:

| | 2026-08-14 | 2026-08-16 |
|---|---|---|
| frame median | 39.31 ms | ~40 ms |
| `raster + shade` | 31.41 | **28.7** |
| shadows / blit / sky / cluster grid | 0.699 / 0.479 / 0.268 / 0.153 | 0.824 / 0.551 / 0.311 / 0.209 |

⚠️ The four passes nothing here touches are all **16-37 % higher**, so this run's machine
was slower — 11.6 W, `sclk` 1141 of 2900, 58 °C, which is **power-limited and not
thermal**. Against that drift `raster + shade` still came down.

🔴 And the frame is **not** five times better. The 72.17 ms on record is a *different
scene*; this build's `main_scene` is `many_lights.scene`. Check `project.kooch` before
comparing two captures — that mistake was made and retracted the same day.

🔴 The doubled frame **survives everything shipped**: `frame/GPU` p0 1.05 → p90 2.29, with
the GPU work flat at ~31 ms across all of them. Slow frames do exactly the work fast ones
do.

### ❌ The doubled frame is not the swapchain, 2026-08-15

Two explanations were carried for weeks, one of them written into
`gpu/context.rs` as fact. Three 30-second captures on the OneXFly, one
binary, one variable changed each, killed both:

| | latency 2 | latency 3 | `novsync` |
|---|---|---|---|
| frame/GPU p80 | 1.98 | 1.99 | 1.94 |
| frame/GPU p90 | 2.49 | 2.50 | 2.21 |
| `vkAcquireNextImageKHR` ms/frame | 35.209 | 33.646 | 37.162 |

A third swapchain image does not move the ratio by a hundredth. Neither
does leaving FIFO.

🔴 **An acquire of ~35 ms against a GPU of ~35 ms is not a defect.**
Being GPU-bound means the CPU waits somewhere, and `get_current_texture`
is where. Reading that number as the symptom is what sent two sessions
after the wrong thing. What is genuinely unexplained is the **tail**
alone: frames where the wait grows by 50 ms while our GPU work grows
by 2.

⚠️ **A present mode is close to decorative when a compositor owns the
display.** These captures run under gamescope, which composites on the
same GPU, on its own schedule, and is invisible to our scopes — they
time our passes and nothing else. `novsync` turns off *our* vsync, not
its. **No environment variable on this side is going to find what is
left**; the next measurement is gamescope's own statistics, or a run
without it.

#### And what the tail was hiding

```text
GPU:          ~35 ms
budget:        13.9 ms
```

**2.5x over, with a still camera and at half shading rate.** If the tail
vanished entirely the frame would still miss by more than double.
`shade: compute (half rate)` alone is 19.7–22.8 ms across the three
captures — more than the whole frame is allowed.

The tail is a mystery in 30 % of frames. The shading is 60 % of every
one of them, and the largest thing still untouched inside it is the
contact-shadow march: 16 steps per light that reaches, ~14 lights, and
no cap anywhere. The atlas caps projected shadows at 4+4; the march caps
nothing.

`contact_shadow_steps: 0` was the single-variable test that had never
been run, and the reason it had not is that the value only existed in
the settings asset — reaching it meant repacking and copying a build,
which changes two things at once. It is now
**`KOOCH_CONTACT_SHADOW_STEPS=<count>`**, a launch option like the five
before it, so `16 → 8 → 4 → 0` runs against one binary. The count and
not a switch: the ladder separates the taps from the setup, an off
switch only says whether the whole thing is free.

### 🔴 A range compressor needs the exposure, and this engine's radiance is nowhere near 1

The temporal resolve shipped looking like a broken toon shader: a dark
rim on every silhouette and iso-luminance contours sweeping the floor.
It was reported from a screenshot before any assertion here caught it,
and the assertions could not have caught it — every number they produce
is a magnitude, and this artifact is *signed*. What found it was dumping
the difference between the resolved and unresolved frames amplified
about mid grey, which is now `dump_frames` in `tests/temporal_aa.rs`.

The cause is one line, and it generalises past TAA. The resolve blends
in a range-compressed space, `c / (max(c) + 1)`, so that one firefly
cannot drag a neighbourhood. That operator has all of its resolution
between 0 and about 4, and it is written against a scene whose radiance
sits near 1.

**Ours does not.** Exposure is applied downstream in the tonemap pass,
and the scene is blown out besides (#254), so lit surfaces reach the
resolve at radiance in the hundreds. Compressed, every one of them lands
between 0.998 and 0.9999 — the whole image inside a thousandth of the
operator's range. Blend there, expand with the inverse, and what comes
back is posterised: flat bands with hard boundaries, and a rim wherever
two bands meet.

Multiplying by the exposure before compressing, and dividing after, is
the whole fix. Every measurement moved the right way at once, which is
what separates a fix from a tuning:

| | before | after |
|---|---|---|
| still scene, frame-to-frame | 0.172 → 0.181, **growing** | 0.099 → 0.095, settling |
| pan, distance from the unresolved frame | 1.506 | **1.058** |
| after stopping, pan history vs fresh | 0.450 | **0.324** |

⚠️ The rule to carry: **anything in this engine that compresses range —
a resolve, a bloom threshold, a firefly clamp — has to see the exposure
first.** The renderer's linear values are not display-referred and are
not near 1, and every operator borrowed from a renderer whose values are
will misbehave in a way that looks like a shading bug rather than a
scaling one.

⚠️ **Still missing from the port:** Bevy `#[require]`s `MipBias`
alongside its TAA, and we have none. Jittered accumulation reconstructs
detail finer than one frame carries, so textures want a negative LOD
bias to match. Open.

### 🔴 A temporal pass is not free to port, and the copy cost more than the write

#481 was a port, per the standing rule, and the port still had to be
measured against the thing it was ported into. Two of upstream's choices
are wrong here, and neither announced itself — both render a plausible
image.

**The history holds linear radiance, not the compressed value.** Bevy
stores the range-compressed colour; read back through the inverse
operator, fp16's half-thousandth of resolution near 1 is multiplied by
`1/(1-t)²`. Frame-to-frame change of the final image on a still scene,
over twenty frames: **0.09 storing linear against 0.85 storing
compressed.** It is also one texture instead of two.

**The variance clip stays at one sigma, and nearly did not.** It
shipped at two for a day, on the strength of squared gradient summed
over the *whole* image — a number a lit floor's falloff dominates, and
which therefore reported upstream's width as making the frame worse.
Masked to the pixels that actually are edges, the ranking inverts: one
sigma leaves **0.38** of the unresolved frame's edge energy where two
leaves 0.62.

The rule that failed was not the arithmetic. Widening a variance clip is
an **anti-ghosting** parameter, and it was being tuned against a scene
that never moved — a scene with no ghosting in it. Anything that only
appears in motion has to be measured in motion, and
`tests/temporal_motion.rs` exists because this did not.

⚠️ One sigma keeps a period-eight shimmer on a still scene that two
removes: **0.18 of a level per channel per frame, and not decaying**,
against 0.08 and settling. That is the clip firing on ~11 % of the
pixels of a scene with nothing moving in it, and it is upstream's
behaviour at upstream's width. Open, measured, and not worth trading
ghosting for.

**And the metric was wrong twice before it was right.** Counting
"intermediate" pixels gave 21595 against 21337 — a lit floor is already
a gradient. Summing squared gradients over the whole image gave 124
against 123, because the lighting falloff carries the total and the
resolve rightly leaves it alone. Only masking to the strongest edges of
the *unresolved* frame separated the effect from the scene: 0.62 on the
top percent, 0.46 on the top tenth of a percent.

🔴 **And it ships OFF, in the asset as well as in the engine.** It went
in with `compute_shading` and `temporal_aa` both defaulting to true in
`.rendersettings`, reasoning that a project with a settings asset has an
author who can see the result. What happened is that every existing
project — whose file predates these fields and therefore takes every one
of their defaults — changed shading path *and* gained a temporal resolve
in one build. Two variables at once is not a change anybody can bisect,
and the first report was "you broke the whole render". A serde default
is not a recommendation; it is what an old file silently becomes.

⚠️ **What TAA does not fix, and it is the thing that started this.**
The froxel sampler's choice (#826) was seeded on the cluster index, not
the frame, so its noise was the same every frame and an average had
nothing to average. Adding the frame term was tried on 2026-08-16 and
made it worse, not better: the choice is per FROXEL, so advancing it
repaints a ~75x80 px block in a new colour every frame, and no resolve
integrates a block that size. The sampler is removed; see its row in
the table above.

### 🔴 What the frame is actually spending, 2026-08-13

Three captures, same scene, only the internal resolution changed. The
first controlled A/B of the whole investigation, and the only reason the
numbers below can be attributed to anything:

| resolution | frame (median) | p99 | `raster + shade` | `shadows` | `sky` |
|---|---|---|---|---|---|
| **1280×720** | **13.89 ms** ✅ | 15.22 | 6.89 | 0.72 | 0.15 |
| 1600×900 | 14.47 | 29.26 | 12.63 | 0.53 | 0.17 |
| 1920×1080 | 21.02 | 42.84 | 18.01 | 0.64 | 0.24 |

`raster + shade` scales **worse than linearly**: 2.25× the pixels costs
2.61× the time. `shadows` does not move with resolution at all — that
pass rasterises the maps, which is geometry and is cheap. **Sampling**
them happens inside `raster + shade`, per pixel and per light.

The cause, `inti_pbr.wgsl:1131`:

```wgsl
for (var i = 0u; i < inti.light_count; i = i + 1u) {
    radiance += inti_light_contribution(surf, inti_lights[i], frag_coord);
}
```

No per-pixel culling. A lamp across the map is evaluated in every
fragment, and if it casts, its shadow map is sampled there too. **The
cost is pixels × lights, multiplied** — which is why p99 at 1080p is
double the median, and why the user predicted it from the device before
the shader was read: *"anda mal cuando hay muchos objetos que reciben
luz y se muestran sombras"*.

The engine had already written this down, in `kooch_lighting/src/buffer.rs`:

> *"Inti shades every light for every pixel; past this count that loop
> is the frame. Clustering is the fix and is not implemented yet."*

That warning has since been rewritten — the fix is implemented, and what
the line now says is to check whether the grid is switched off.

### The clouds were 97 % of the sky

| | `cloud_coverage: 0.5` | `cloud_coverage: 0` |
|---|---|---|
| `sky` | **39.83 ms** | **1.22 ms** |

One scene field. The structural suspicion about that pass — that it
clears depth to run before geometry and writes `frag_depth`, disabling
early-Z — is real and worth about a millisecond. The raymarch was
everything else.

⚠️ **They are switched off, which is not an optimisation.** Any project
that sets coverage above zero pays 39 ms again, and nothing warns. #731
is the condition on them coming back.

### 🟢 #780 is measured, and it is not the problem — 2026-08-14

Four passes — z-slice, count, allocate, populate — and `inti_shade`
walks the lights of its own froxel. The claim is now a number: the
allocation pass counts the peak and the mean per cell and rides them
home in the readback it already runs.

| | lights |
|---|---|
| reaching a point (from the scene file) | median 12 · max 14 |
| **the busiest froxel holds** | **26** |
| **the mean froxel holds** | **14.9** |

**~24 % over-listing**, which is what conservative cell-vs-sphere
assignment costs and is ordinary for the technique. `cluster grid` is
0.15 ms of a 31 ms pass. The grid is doing its job.

⚠️ **Three predictions failed here, each argued from geometry rather
than measured**: that lowering `far` would thin the froxel usefully (it
bought 10 %), that raising `first_slice` would do better (it made the
frame far worse — the scene sits nearer than 20 m, so all of it fell
into slice 0), and that over-inclusion was 2.9× (it is 1.24× at the
mean; the 2.9× came from bisecting a colour ramp by eye). The counter
settled all three, which is why it exists.

🔴 **And the tool has to live where the measuring happens.** The first
version of the shading-LOD control shipped in the editor only, where the
whole raster pass is 0.12 ms and switching every specular layer off
moved it by 0.001. `KOOCH_CLUSTERING` already carried that lesson in its
own doc comment.

### Two shading paths, and what "the same image" turned out to mean

#824 ships the compute path beside the fragment one rather than in place
of it, switched by `KOOCH_COMPUTE_SHADING`. Both are built every run, so
the A/B is one environment variable on the handheld and not a rebuild —
the same shape `KOOCH_CLUSTERING` has.

Everything above the entry point is the identical composed shader: the
same reconstruction, the same BRDF, the same lights in the same order.
What changes is that a workgroup owns a 16×16 tile, reduces its threads'
froxels to one block of cells, copies that block's light indices into
`var<workgroup>` memory, and every thread then walks its own cell's run
out of shared memory.

🔴 **The two paths cannot be byte-identical, and the reason is not this
issue.** The fragment path's colour reaches the `Rgba8Unorm` target
through the ROP; the compute path's through `textureStore`. The two
f32→unorm8 conversions are not required to round the same way in the
last bit, and they do not: with clustering switched off — which makes
the compute pass call the *same* `inti_shade` on the *same* data —
about 8 % of pixels still land one unit apart in one channel, maximum
delta exactly 1.

So parity is asserted as the two things that are actually provable:
**coverage is exact** (alpha is 0 or 255, never arithmetic, so a pixel
lit by the wrong path says so), and **colour agrees to within one unit**.
Every failure this issue can have — a light missing from the cache,
counted twice, or a run read at the wrong offset — moves radiance by far
more than 1/255. Deliberately breaking the tile loop moves it by 94.

⚠️ **A cap and a fallback.** A tile at a silhouette spans many z-slices,
so its block of froxels can be large. Past `MAX_TILE_CELLS` or
`MAX_TILE_LIGHTS` the tile shades straight from the storage buffer
instead — slower and correct, which is the right way round.

### Half rate, and the guide that is not depth

#825 reduces the *shading* rate without touching the raster rate:
geometry, depth and the visibility buffer stay at full resolution and
only the light evaluation runs at one sample per 2×2 quad.
`KOOCH_SHADING_RATE=half`, live and rebuild-free, the same shape the
other knobs have.

That decoupling is only possible because #824 moved shading out of the
raster's fragment shader. While it lived there, its resolution *was* the
raster's — and this would have been "render the game smaller", which is
a different thing that already exists (#481 / #536, and they compose
with this rather than replacing it).

🔴 **The upsample's guide is the visibility buffer, not depth.** The
textbook bilateral upsample compares depth, because a forward or
deferred renderer has nothing better. This one does: the vbuf already
stores which meshlet won each pixel, so "same surface" is an integer
compare instead of a depth epsilon somebody tunes per scene. Two
surfaces a millimetre apart at a grazing angle — the case a threshold
gets wrong in both directions — are simply different slots.

⚠️ **Two invariants make the reconstruction hole-free, and both are the
kind that only hold if they are designed for.** The shaded sample of a
quad is chosen from the *vbuf alone* — the first covered pixel, in a
fixed order — never from the dispatch's own material: every material
dispatch runs over every sample, so a material-dependent choice would
have two dispatches writing the same texel. And because the choice is
the first *covered* pixel, a covered screen pixel's own quad was always
shaded, and that sample is always one of the four the upsample
considers. There is no covered pixel anywhere with nothing to read.

The thresholds in `half_rate_shading.rs` were **measured by breaking the
shader on purpose**, not chosen: shifting the reconstruction offset by a
quarter texel moves the mean 1.01 → 4.29/765, and ignoring the surface
guide moves the wall's 99.9th percentile 17 → 141 while barely touching
its mean. The second is why that test asserts a percentile — silhouette
pixels are a rounding error in an average, which is exactly where a
broken guide hides.

### 🔴 The froxel flicker was never about froxels

`KOOCH_LIGHT_LIMIT` shimmered on the device, and the write-up said what
everyone assumes: a pixel crossing a cell boundary changes which lights
it evaluates. #826's temporal-stability test rendered the same
unchanged view twice and refuted it.

| | pixels changed between two identical frames | worst channel |
|---|---|---|
| walking every light | 1 | 1 |
| `KOOCH_LIGHT_LIMIT=2` | 10 098 | 164 |
| sampling, first draft | 7 075 | 83 |

Nothing moves and a third of the covered pixels change. The cause is
`cluster_raster.wgsl::write_index`: a light claims its slot in the
cell's run with `atomicAdd`, so the run's order is whichever thread
arrived first — **different every frame**. "The first two of the list"
is a different pair of lights each time.

Which makes it a trap for anything that reads the run's *order*, and
the first draft of the sampler walked into it: stratifying the
cumulative weight is one pass and one random number, and a cumulative
walk is an order. The shipped version keys each light's draw on its
**global index** instead — an argmin over independent per-light keys,
so permuting the run cannot change the winner. `-log(u) / w`, smallest
wins, which picks light *i* with probability `w_i / w_sum`.

⚠️ **It costs `K + 1` walks of the weights instead of two**, and that is
affordable only because the weight comes out of workgroup memory. Which
is where #824 stopped one step short: it cached the tile's light
*indices*, four bytes each, and every pixel still fetched the whole
80-byte `IntiLight` for every light in its froxel. Fifteen of those is
1.2 KB per pixel — #824 removed the four bytes and left the 1200, which
is why it bought 6.6 %. #826 puts the twenty bytes a weight needs in
`var<workgroup>`, read once per tile.

⚠️ **A floor in the convergence, recorded rather than fixed.** Past
about eight samples the error stops falling: ~5/255 and 1.2 % dark.
A light whose cheap diffuse weight underestimates its specular
contribution is picked rarely and scaled by a large `1/w` when it is;
the spike clips against the tonemap and an 8-bit target, and clipping
only ever loses energy. The fixes — a better weight, or a clamped ratio
— trade one bias for another, and neither is worth choosing before the
device says how much of it is visible at the two to four samples a frame
would actually ship.

### What was ruled out, so it is not revisited

Four families were considered against the measurements and dropped. The
reasons are worth keeping, because every one of them is a technique
somebody will suggest again.

| | why not |
|---|---|
| **Lightmaps / irradiance volumes** | The cheapest answer by far — a hundred static lights become one texture fetch — and **static by construction**. Ruled out by a product decision: these lights move |
| **ReSTIR DI / Bevy Solari** (#796, #819) | Solari's world cache alone costs 2.65 ms per refresh in Bistro *on the author's machine*, against our 13.9 ms total. Denoising goes through DLSS Ray Reconstruction; the 890M has no equivalent. Its author calls the design unsatisfying and light sampling is unshipped |
| **UE5 MegaLights** | Requires hardware ray tracing, and exists for **shadow-casting** lights. `many_lights.scene` sets `cast_shadows: false` on all hundred, and `shadows` is 0.7 ms of a 31 ms pass |
| **Godot VoxelGI, Lumen, DDGI, radiance cascades, SSGI** | All solve **indirect** light. This engine has no GI and does not pay for one — they *add* to the 31 ms rather than subtracting. Godot's own docs say VoxelGI "is not suited to low-end hardware such as integrated graphics", which is precisely the target |
| **Godot SDFGI** | Also indirect, so the same objection — and the directional light it would supposedly relieve is 1 of ~15 lights per pixel with 0.7 ms of shadows. Godot's docs call it "still too slow for older integrated graphics"; 6 cascades to 4 saves 0.5 ms *on a GTX 1080 at 1440p*, and there is an open proposal about stuttering when the camera moves fast — the exact condition our frame collapses under |
| **An octree instead of the uniform grid** | The lookup is not what costs. `inti_cluster_of` is four arithmetic ops and the whole grid build is 0.153 ms of 31. A tree replaces that with one **dependent** memory read per level — pointer chasing, which is the access pattern left standing after ALU was ruled out. It would worsen the measured bottleneck, and the grid is already adaptive where it matters: logarithmic z-slices, and perspective widening the cells with distance |

⚠️ **Cascades by distance are already here.** The z-slices are
logarithmic and perspective widens the froxels with distance, so the
clipmap structure an SDFGI-style scheme would add is built in, in all
three dimensions. What is missing is *sampling* the grid instead of
walking it (#826) — not a better grid. And cascades would save nothing
on `many_lights.scene` regardless: all 100 lights sit within 18 m, with
no far field to fuse.

⚠️ **Voxel injection is the exception worth naming.** VoxelGI does two
things: it injects lights into a grid, and it cone-traces through that
grid for bounces. The first half is a pixel taking one sample instead of
walking fifteen lights — useful. The second half is what makes it
expensive, and it buys bounces nobody asked for. #826's third option is
that first half alone.

### 🔴 Three suspects down, and the pixel count still standing

Each of these made the shading cheaper along one axis, and none of them
was the bottleneck:

| what was made cheaper | how much it bought |
|---|---|
| the arithmetic per light (#821 — GGX, Smith, Fresnel, multiscatter, all of it deleted) | **10 %** |
| reading the lights (#824 — 15 storage fetches per pixel → 15 per tile) | **6.6 %** |
| the grid's over-listing (#820 — measured at 24 %, not the 2.9× estimated) | nothing to win |

⚠️ **The variable none of them moved is the *number* of lights a pixel
evaluates.** Twelve to fifteen genuinely reach the surface (#820), so
clustering cannot remove them by definition — only sampling can (#826).

### 🔴 The straight line, and why both #825 and #826 get built

`KOOCH_LIGHT_LIMIT=n` caps how many of a froxel's lights a pixel walks —
in both shading paths, so an A/B between them stays one. Three runs on
the OneXFly through Steam → gamescope:

| run | lights/pixel | `shade` | raster self | frame |
|---|---|---|---|---|
| baseline (559 frames) | ~15 | 30.433 | 5.437 | 42.38 |
| A, `limit=4` (789) | 4 | 15.368 | 3.647 | 21.95 |
| B, `limit=1` (1071) | 1 | 12.178 | 3.440 | 19.34 |

⚠️ **The baseline run is not trustworthy and A/B are.** `sky` reads
0.796 against 0.251 and `blit` 1.057 against 0.447 in the baseline —
passes that do not touch a light, inflated 2-3×, so something else had
the GPU that run. A and B agree within 2 % on every one of those
controls, which is what makes the fit below a measurement rather than
three points through noise:

```
shade = 11.11 ms + 1.06 ms per light
```

**There is an ~11 ms per-pixel floor that is not the lights.** That
floor is what #825 halves and what #826 cannot touch; the 1.06 per light
is what #826 removes and what #825 only halves. Neither closes the
budget:

| | shading | frame |
|---|---|---|
| #825 alone | ~15.2 | ~27 |
| #826 alone | ~14.3 | ~19 |
| **both** | **~7.1** | **~12** ✅ |

⚠️ **The cap also produced the artifact #826 has to solve.** With
`limit` on, froxels flicker: a pixel crossing a cell boundary changes
which lights it evaluates, and the change is visible because nothing
carries state across frames. That is why every real sampling scheme
carries temporal reservoirs, and it is now a requirement written into
#826 rather than a surprise waiting inside it.

### 🔴 A weight costs a fifth of an evaluation, so the choice cannot live in the pixel

#826 shipped choosing per pixel and the device priced it, on the
OneXFly, at half rate, with everything else held still:

| samples | `shade: compute` | weights per pixel |
|---|---|---|
| 0 (walk all 15) | 12.624 ms | 0 |
| 2 | **10.482 ms** | 45 |
| 4 | 16.837 ms | 75 |

**Non-monotonic**, which is the whole finding. Solving those three for
the cost of one weight against one full light evaluation gives **0.196**
— a fifth, not the fifteenth the design assumed. At that ratio the
`(K+1) × 15` weights a pixel walks cost more than the twelve evaluations
they remove as soon as K reaches 4, and the technique appears to fail
while being perfectly correct.

The estimator was in the wrong loop. It now runs **once per froxel**,
cooperatively: one thread per (cell, stratum), at most 16 × 8 of a
tile's 256, each walking its cell's run once. What reaches the pixel is
a list of picks and their scales, so shading costs `picks` evaluations
and **no weights at all**.

This is what HypeHype's Stratified Tile-Based Lighting does (SIGGRAPH
2025), minus a level: their two-level scheme exists because they have no
cluster grid, and #780 already reduced 100 lights to ~15. Their small
tile is 16 px, which is this workgroup exactly.

⚠️ **It costs image quality and the numbers say so** — mean |Δ| against
the full walk went 8.71 → 24.33 at one sample and 5.42 → 7.53 at eight,
because one choice now serves 256 pixels instead of being averaged away.
The error also stops being per-pixel noise and becomes a discontinuity
at froxel boundaries, which for an engine with no temporal pass is the
better artefact and is chosen deliberately. **The device decides whether
the exchange was worth it. Nothing here says it was.**

Two invariants came out of it, both from the device rather than from
theory:

- **A light with a shadow map is never sampled.** A shadow is binary and
  high-contrast; a caster a tile declines to pick reads as a shadow that
  blinks, not as a slightly wrong estimate. There are at most 8 in a
  scene, so the rule is free.
- **Every light gets a floor under its probability.** A froxel is a
  volume, so a light whose range cuts through it can score zero at the
  representative point and still reach real pixels — the one failure the
  estimator cannot absorb, because a light that is never picked is never
  divided back up.

The other number that has survived every experiment is the pixel count:
the frame falls 5.2× with internal resolution, and #824 measured that
shading is 90 % of the pass the resolution scales.

### 🔴 What is left is the lights that do reach — and it is not ALU

`SpecularFloor` / `KOOCH_SPECULAR_FLOOR` (#821) skips the specular layer
— GGX `D`, Smith `V`, Schlick `F`, the multiscatter fit, the
representative point — for a light whose irradiance at the pixel is
below a threshold. Measured on the OneXFly, through Steam → gamescope,
with **every** light forced to diffuse-only:

| | `GPU > raster + shade` |
|---|---|
| baseline | 31.41 ms |
| every light diffuse-only | 28.28 ms |

**A 10 % ceiling.** Deleting the expensive half of the BRDF fifteen
times per pixel bought 3 ms of 31, so **that pass is not ALU-bound**.
What is left: the 15 `IntiLight` records fetched per pixel, and fill
rate — which matches the frame falling 5.2× when the internal
resolution drops.

That is the argument for **#796 / #819**: ReSTIR does not make a light
cheaper to evaluate, it makes the pixel evaluate one or two instead of
fifteen. It attacks the axis these experiments left untouched, and they
are the evidence that the other axis is nearly empty.

What it deliberately does not do: read back the furthest light to size
the grid's far plane, the way Bevy does. That is a readback in the hot
path. `ClusterSettings::far` is a setting instead, and a light past it
piles into the last slice — conservative, never wrong, just not saving
anything out there.

### What #780 had to copy, and what it must not

Read off `pbr_functions.wesl:453` rather than from memory:

```wgsl
let cluster_index = clustering::view_fragment_cluster_index(frag_coord.xy, view_z, is_ortho);
var ranges = clustering::unpack_clusterable_object_index_ranges(cluster_index);

for (var i = ranges.first_point_light_index_offset;
         i < ranges.first_spot_light_index_offset; i = i + 1u) { ... }
```

- The z-slice is **logarithmic** in perspective —
  `log(-view_z) * factors.x - factors.y + 1.0` — so clusters follow how
  depth precision falls off rather than metres.
- 🔴 **Ranges per object type, not one light list.** Point, spot,
  reflection probe, irradiance volume and decal each get a consecutive
  range, so the loop carries no per-type branch and a shader that needs
  no decals never walks them. Building it as "lights per cluster"
  produces half of it, and the other half is a rewrite.
- Two flags are checked before any fetch: one on the mesh, one on the
  light. The mesh half is done (#804); the light half is not.

⚠️ **Build the grid once.** #477 (VSM page marking), #731 (the fog
froxel buffer) and the single shadow-page pool all want this same
structure. Three grids is the failure mode.

### 🎯 The frame on the OneXFly is fill-rate bound, 2026-08-12

Roll A Ball, release build with `kooch/profiling`, on the handheld,
captured live off the game's own `puffin_http` server. Same scene, same
binary, same Steam → gamescope launch; the only thing changed between
the two rows is the internal resolution:

| internal res | frame | `vkAcquireNextImageKHR` | `frame` (the engine) | `gpu_busy_percent` | sclk |
|---|---|---|---|---|---|
| native, fullscreen | **72.17 ms** | 68.53 | 2.75 | **96 %** | 1144 MHz |
| `-w 640 -h 360` | **13.91 ms** | 11.56 | 1.68 | 70 % | 1417 MHz |

**The frame collapses 5.2× with the pixels.** The cost is per-pixel, and
that is a finding, not a suspicion.

🔴 **The wait is not the compositor.** `vkAcquireNextImageKHR` blocks
when no swapchain image is free, and an image is not free while the GPU
is still drawing into it. At 96 % busy the acquire is where the CPU
learns the GPU is behind — the thermometer, not the fever.

🔴 **It is not the CPU either.** `frame` — the whole engine, cull,
shadows, raster and shade — measures **~2 ms in every condition
tested**, fullscreen or windowed, fast frame or slow. Physics, update
and input together stay under half a millisecond.

🔴 **The low clock was a symptom.** 1144 MHz of 2900 at native
resolution, and 1417 MHz at 640×360 — the GPU clocks *higher* with less
work, because at native it spends the frame waiting rather than being
throttled. At 640×360 the game is no longer GPU-bound at all: 13.91 ms
is the 72 Hz vsync ceiling with 30 % of the GPU to spare.

**The suspect is #771, the sky** — 8 192 hash evaluations per pixel,
paid on pixels the geometry later covers, with `frag_depth` disabling
early-Z. It is the only candidate whose arithmetic scales exactly like
this. But per-pixel cost is also what the fused shade pass and the
shadow passes have, so **which** pass owns the 70 ms is still open, and
that is now the whole job of the GPU scopes in #785.

⚠️ **Still not established: 10 W on battery.** Every number here was
taken plugged in. The target is 72 FPS at a third of the power.

#### How to measure this, so the next measurement is not thrown away

Four measurements were needed because the first three measured the wrong
thing, and the mistakes are cheap to repeat:

- 🔴 **Launch the game the way it ships — through Steam, into gamescope,
  fullscreen.** The same binary run over SSH as a loose 1280×720 wayland
  window reports **13.9 ms and a healthy GPU**, because gamescope never
  treats it as a game: no focus, no fullscreen, no scaling to the panel.
  Measuring outside that path does not measure the game.
- 🟢 **`gpu_busy_percent` in `/sys/class/drm/card*/device/` separates
  GPU-bound from waiting in one command**, with nothing instrumented. It
  is the first thing to read, before any hypothesis.
- 🟢 `KOOCH_PRESENT_MODE=novsync` takes the vblank out of the frame time,
  and `KOOCH_FRAME_METRICS=log` prints frame, CPU and GPU milliseconds
  per second to stdout — no panel, no network, no profiler.
- 🟢 **The profiler itself is trustworthy and free**: a capture taken
  live and the game's own log agree to the hundredth of a millisecond in
  the same run, and draining 15.2 MB off the server in 25 s does not move
  the frame time. `server.rs` drops frames rather than blocking when a
  client falls behind.

### #769 — where the frame actually goes

Half of this is now answered: the frame is **GPU-bound and per-pixel**,
and the engine's CPU side is ~2 ms. What is missing is the split *by
pass*, and the same measurement at 10 W on battery.

The budget still has to be *divided*, and nobody knows that split. One
pass can be obviously wasteful and fixing it can still leave the frame
nowhere near 13.9 ms.

What comes out is a table — pass, milliseconds, share of 13.9 ms — and
that table sets the order of every performance issue after it. Measured
on the device at 10 W: frametime *and its distribution* (an average hides
a stall, and a stall is what a 72 FPS target fails on), GPU timestamps
per pass, CPU vs GPU bound, the resolution actually in use, the adapter
actually selected, and the clocks while it runs.

🔴 Guessing has a bad record here. Three hypotheses about a rendering
problem failed in a row in the shadow work, and one `eprintln!` of both
sides ended it. This issue closes when there are numbers.

### #771 — the sky, which does not need a profiler to justify opening

Counted from `sky_main.wgsl` rather than measured: up to **8 192 hash
evaluations per sky pixel** — 32 primary steps, each firing a 3-step
light march, each sample evaluating two 4-octave FBMs of 8 hashes each.

🔴 **And it is paid on pixels that end up hidden.** The sky pass clears
colour *and* depth, so it runs before the geometry: every pixel looking
up marches the whole slab, and then the ground draws over it. The
fragment shader also writes `frag_depth`, which disables early-Z — so
reordering the pass buys nothing until that goes too.

The constants are already tuned to the edge of visible banding (48 → 32
steps, 4 → 3 light steps, 800 → 500 length). **There is nothing left to
take.** The cost is structural: procedural FBM per sample, where
everything else in the industry does a filtered 3D texture fetch. The
direction is Guerrilla's *Nubis*, which #731 already cites.

⚠️ Reduced-resolution rendering with temporal reprojection is the other
half of that technique, and it needs motion vectors — **which do not
exist** (#732).

### The scale ceiling — filed, and deliberately not scheduled yet

The Bevy sweep put these two above everything else on its take list, and
they existed only inside a research document for four days. That is how
#737 was lost, so they are issues now.

| | | |
|---|---|---|
| **#773** | the visible id is `(instance << 16) \| meshlet` | 🔴 65 536 instances, guarded by a `debug_assert!` that **release compiles out** — instance 65 537 aliases onto another one, silently. The packing is written six times, and a shader left on the old shift decodes garbage rather than failing to compile |
| **#774** | meshlet BVH culling (Bevy 0.17, PR #19318) | Render cost becomes nearly independent of scene geometry — 115 billion triangles in 3.5 ms on a 4070. Needs #773 first: culling cheaply is pointless while the id cannot name what it culled |

**Why not next**: this is the ceiling that stops a *planet*, not the one
costing milliseconds this week. Roll A Ball does not have 65 000
instances of anything. ⚠️ And #774 is the item most likely to behave
differently on a handheld than in Bevy's benchmark — a BVH walk is
pointer chasing, and an iGPU's scarcity is bandwidth. Measure the walk on
the device before committing to a layout.

Reading #774 may also **retire** work rather than add it: Bevy shipped
two-phase occlusion culling in 0.16 and absorbed it into BVH culling in
0.17, so our parked Hi-Z two-pass (#486 / #445) may want to be a phase of
it rather than a neighbour.

### Further out

🔴 **#477 (VSM) will walk into the same set of problems #476 fixed.**
Every one of its nine was an orthographic view doing what a perspective
one does not; a virtual shadow map is more orthographic views, not
fewer. **And it has to fit the budget**, which is a question nobody has
asked of it yet.

### Still open from the build work

**#767** choose the game's first scene — `main_scene` is in
`project.kooch`, the editor writes it, and the runtime never reads it.
**#766** input repeats in Play. **#763** shorter names.

### Cross-compilation: measured, not assumed

Toward `x86_64-pc-windows-gnu`, on the author's machine:

| | |
|---|---|
| `kooch_core` | 🟢 green in 11 s |
| `metis-sys` | 🟢 green **with** `CFLAGS_x86_64_pc_windows_gnu="-std=gnu17"` — mingw-gcc defaults to C23, where `false` is a keyword, and GKlib declares an enum by that name |
| `meshopt` | 🔴 needs `mingw64-gcc-c++` installed |
| macOS | ❌ impossible without a Mac; Apple's SDK is not redistributable |

The build panel has to pass that `CFLAGS` and detect a missing toolchain
**before** compiling. Bevy's answer to the same problem is a matrix of
native runners rather than cross-compiling — which is #753, and the
other half of this.

---

## What gets attacked next — the order needs redeciding, 2026-08-20

✅ **Item 1 is done and it retired its own premise.** The 11 ms floor
experiment ran (#912, `KOOCH_SHADING_PAD`), and the floor it was built to
decompose does not exist any more — the whole shading pass is 3.272 ms.
What it did measure is above: **178 µs per full-screen sweep, one sweep
per material in the project.**

🔴 **And the budget is met**, which changes what this list is for. The
gate was *"a feature that cannot fit in what is left of 13.9 ms is not a
feature this engine has"*. There are now **4.2 ms** left of the 13.9, and
the GPU is at 9.7. Everything below is measured against that instead of
against a 2.9× overrun.

The measured sizes of the remaining candidates, all from the 2026-08-20
capture, so the order can be decided on numbers rather than on age:

| candidate | what it costs today | what it would buy |
|---|---|---|
| **Compact the shading dispatch** | 0.71 ms at 3 materials | 0.71 ms now, **3.7 ms at 20 materials** — the only item that scales with the game rather than the frame |
| ~~**#886 Arm ASR**~~ | — | ❌ **Closed 2026-08-20 with a verdict, read from the source.** It is FSR **2.2.2** when 3.1 is already transliterated, it removes none of FSR 2's eight passes, and its one structural change — compute to fragment — is an optimisation for **tile-based** GPUs that does not transfer to RDNA. Arm's own +53 % claim lands it near 7-8 ms against SGSR 2's 2.062. What survives is its optimisation list, which applies to **our** FSR 3.1 |
| **#477 Virtual Shadow Maps** | `shadows` is **0.549 ms of 9.7** | not a frame-time argument — planet-scale sun shadows are a product requirement no measurement retires |
| **Fuse `motion vectors`** | **0.553 ms**, was 2.6 when it was written up | ≤0.5 ms, against +4 B/px on a bandwidth-bound part |
| **TAA `textureGather`** | `taa` **does not run** under the preset that meets the budget | nothing, until somebody configures TAA and measures it |

### What Arm ASR left behind, which is the part worth keeping

Its shader quality presets are a list of named cuts, and two of them
point at passes measured on 2026-08-20:

| Arm's optimisation | against what of ours |
|---|---|
| `DISABLE_LUMA_INSTABILITY` | the `luma instability` pass, **0.571 ms** |
| `TONEMAPPED_RGB_PREPARED_INPUT_COLOR` — `R8G8B8A8_Unorm`, no YCoCg | the largest intermediate, and `accumulate` is **9.122 of 11.355** |
| `UPSCALING_LANCZOS_5TAP`, `REPROJECT_CATMULL_5TAP` | tap counts inside `accumulate` |
| depth-clip packed into the reactive mask | one target and one read fewer |

Standard ideas rather than Arm's inventions, so applying them carries no
attribution obligation. **It opens no work on its own**: FSR 3.1 is a
desktop technique and 11 ms on a desktop is not a problem. Written down
for whoever wants to bring it down.

⚠️ The previous order put #477 second and #886 third on the strength of
numbers taken when the pass was 30 ms. Both moved. **The user decides the
order; this table exists so the decision is made on today's numbers.**

---

## ❌ The 11 ms floor does not exist any more — measured 2026-08-20

Area 2 of #885 audited all 58 shaders (12 014 lines) and produced a
framing built on this fit:

```
shade = 11.11 ms + 1.06 ms per light        ← a build this engine no longer is
```

#821, #824, #820 and #826 all attacked the slope; the 11.11 ms intercept
was 37 % of the pass and had never been broken down. So an instrument was
built to decompose it (#912) and taken to the device.

🔴 **The device answered a different question, because the premise was
stale. Today's whole shading pass is 3.272 ms.** The 11 ms floor cannot
be decomposed because it no longer fits inside the thing it was a floor
of — between `render_scale: 50`, #824, #825, #820, #845 and #881 the pass
fell by more than 6×, and nobody re-measured the intercept before
designing an experiment around it.

⚠️ **The lesson is procedural and it is the expensive kind.** A number
copied from an earlier section of this file was treated as current
because it was the most recent one written down. **Re-measure the
baseline before designing an experiment around it**, especially when the
number is weeks old and the intervening work was aimed at it.

### What the instrument measured instead, and it is worth keeping

`KOOCH_SHADING_PAD=n` appends *n* full-screen shading sweeps whose
`material_id` matches no instance. Every store in
`material_frame_compute.wgsl` is inside a branch that never fires for them,
so the frame is **bit-identical** — verified by MD5 over the rendered
pixels of both shading paths at pad 0, 7 and 250 — and the only variable
between two runs is how many times the screen is swept.

**Same session, same scene, same upscaler, 60 s each, both captures green
on `--over-time`:**

| | baseline | `pad=252` | Δ |
|---|---|---|---|
| **`shade: compute (half rate)`** | **3.272** | **48.152** | **+44.88** |
| sgsr2 | 2.062 | 1.699 | −0.36 |
| tonemap | 0.566 | 0.584 | +0.02 |
| shadows | 0.549 | 0.603 | +0.05 |
| blit | 0.424 | 0.453 | +0.03 |
| cluster grid | 0.136 | 0.112 | −0.02 |

No control moves more than 0.16 ms against a signal of 44.88 — **280:1**.

```
44.88 ms / 252 sweeps  =  178 µs per idle full-screen sweep
```

⚠️ **At 1920x1080.** A sweep is a fixed dispatch cost plus per-pixel
work — the desktop decomposition below splits them — so the number is
smaller at a lower resolution and the per-material bill has to be quoted
with one.

The same measurement on a 9070 XT reads **1.98 µs**, a ratio of 90×, and
the desktop run predicted the device to within that. It also decomposes:
at `KOOCH_SHADING_RATE=full` the desktop cost is 3.33 µs rather than
4×1.98, so a sweep is **1.53 µs of fixed dispatch cost plus 0.45 µs of
per-pixel work** at 320×180 — mostly the command processor, not the
threads.

### 🎯 What that costs, and what it scales with

`shading_slots()` is `0..next_slot` and `sync_from_resources` registers
every `Material` the `AssetDatabase` holds — **not the scene's, not the
frame's visible ones**. So the bill is per material *in the project*:

| materials in the project | sweeps | cost | of today's 9.7 ms GPU |
|---|---|---|---|
| `roll-a-ball`, 3 | 4 | **0.71 ms** | 7 % |
| 10 | 11 | 1.96 ms | 20 % |
| 20 | 21 | **3.74 ms** | **39 %** |
| 50 | 51 | 9.08 ms | a whole frame |

Of the 3.272 ms shading pass, **up to 0.71 ms is swept without writing a
pixel** — 22 % of it — leaving ~2.56 ms of actual shading. (Up to,
because a real material's sweep does useful work on the pixels it owns;
a padded one never does.)

🔴 **The finding is what it scales with.** A `.ron` dropped into the
project's materials folder and never referenced adds 178 µs to every
frame, silently. At three materials that is tolerable; at twenty it eats
the budget that was just met. Compacting the dispatch is a change to
`ComputeShading::shade` and `MaterialTwoPass::shade` alone.

### The mechanism, which was right even though the number was not

**The shading sweeps the whole screen once per material in the PROJECT.**
A thread in a tile that owns none of this material's pixels still pays a
`textureLoad` of the R64 vbuf, then `visible_meshlets[slot]`, then
`instances[inst_id].material_id` — two dependent storage reads — plus
three unconditional barriers. That description was correct; what was
wrong was believing it added up to 11 ms. It adds up to **178 µs a
sweep**, measured above, and the desktop decomposition says most of that
is the dispatch rather than the threads.

**`motion_vectors` reconstructs the triangle the shading already
reconstructed.** Same pixel, same `textureLoad(vbuf64)`, same payload
decode, same three `global_vertex_id`, same `compute_partial_derivatives`
— and its only own work is `previous_transforms[inst_id]` and one matrix
multiply. The written justification is correct **at half rate**: a
temporal resolve needs a vector per pixel and the shading runs per quad.
At `shading_rate: 1` the two passes do identical work. Fusing them costs
`Rg16Float` -> `Rgba16Float`, 8 B/px against 4, because `Rg16Float` is
not a storage format — the same wgpu format tax FSR 3.1 paid.

❌ **The 2.6 ms this was worth when it was written is now 0.553 ms**, and
the format tax to fuse it is 4 B/px on a bandwidth-bound part. It is no
longer obviously worth doing, and it is not worth doing before somebody
re-measures it.

### The rest of the inventory

**TAA takes nine depth taps a pixel where `textureGather` takes three.**
`taa.wgsl:305-312` is a 3x3 loop of `textureSample(depth,
nearest_sampler, ...)` with a **nearest** sampler, the textbook case for
the instruction — which the repo already uses in `hi_z_spd.wgsl:335` and
`sgsr2_convert.wgsl:104`, so this is asymmetric knowledge rather than a
technique nobody here has.

⚠️ **Two corrections to how this was first written.** The "ten reads"
counted the `(0,0)` tap re-reading `center_depth` from `:284`, and those
two are the same texture, sampler and coordinate — a compiler may fold
them, which was asserted rather than checked. And the **3.7 ms** is the
`taa` scope of a build configured with `upscale: 1`; the preset that
meets the budget uses SGSR 2, where `taa` does not run at all. Whoever
picks this up measures the pass first.

**Resource lifetime, found in passing.** `material_depth_texture`
(`Depth16Unorm`, full screen) is created unconditionally in `new()` and
`resize()` but only the fragment path reads it — ~1.84 MB **per view**,
and the editor runs N. `material_bind_group()` builds a fresh bind group
on every call, one per slot per frame per view.

### Two claims the device refutes, now fixed

`compute_shade`'s header said *"fifteen storage fetches per pixel become
fifteen per tile"*. It cached the **indices**, four bytes each; every
thread still fetches the whole 80-byte `IntiLight`, which is what the
6.6 % measurement above already said and what #826 is for. The dispatch
comment said an idle tile *"costs one vbuf read per thread and then
leaves"* — it is three reads, two of them dependent, plus the barriers.

Both corrected in #909, along with the test that pins
`DOWNSAMPLE_WORKGROUP_SIZE` to the shader. That constant lives in three
places — the host, the shader's `const`, and `@workgroup_size` — and none
of them fails to compile when they disagree; the grid-stride loop simply
steps by a different count than there are threads and the cascade reads
some voxels twice. Its twin `POPULATE_WORKGROUP_SIZE` had the test since
it was written.

✅ Ruled out as false positives, so they are not re-audited:
`SHADING_TILE_SIZE` ↔ `TILE_SIZE` (tested), `enable f16` (injected, tested),
and `compute_shading: false` as the serde default — deliberate, and
`settings.rs:510` argues it well: a default is what an old file silently
becomes, not a recommendation.

---


## The tooling that had to be fixed to measure any of this, 2026-08-13

None of it was planned. All of it was in the way.

**The version had never moved off 0.1.0** — no tags, no releases, every
crate reading the same number since the workspace was created. Now
**0.2.0** (#798), which is a MINOR because `BuildPreset` changed shape.
⚠️ Still no tag and no release: a version number nothing points at is
bookkeeping, and #756 (self-update) cannot exist without one.

🔴 **And it has to move with every change to the engine, not once a
release** (2026-08-13). The editor compares the engine a project builds
against with the one it ships, and with the number standing still the
only thing it could say was *"same version, different source"* — an
alert that fires on every open, says nothing actionable, and gets
dismissed without reading. A version that does not move is not
bookkeeping, it is an alert that cries wolf. **0.2.1** is the froxel grid
(#780) and the main-scene fix (#808).

**Build presets became one dropdown.** `release` / `profiling` /
`runnable` are gone; `mode` is **Release** or **Profiling**, both
optimised — LTO and one codegen unit, set through `CARGO_PROFILE_*` in
the environment rather than a project's `Cargo.toml`, which is generated
once and would have skipped every existing project. 🔴 There is
deliberately no debug mode: the editor's own debug build measured
14.31 ms a frame against 4.94 release, so profiling one describes that
build and not the game.

**Install was broken twice, for unrelated reasons.** It asked for the
*project's* engine version, which `ensure_current` answers with whatever
is already on disk (#799) — and then never recorded the move, because
**two files hold that state**: `Cargo.toml`'s path and `project.kooch`'s
`engine_version` (#801). The prompt returned for ever and nothing failed.

**The launcher now sets a project's engine before opening it** (#802).
The order was backwards: opening compiles the project's plugin and
*then* compares versions, so a mismatch cost a compile against the
engine being left behind and produced an `.so` that `BuildStamp`
refuses. `move_project_to_engine` is now the only writer of either
record, and moving a project must not build it — there is a test that
asserts no `target/` appears.

**GPU scopes exist** (#795): `wgpu-profiler` bridged into puffin as a
`GPU` thread. 🔴 Its own `puffin` feature is unusable here — it wants
puffin ^0.19.1 against this workspace's patched 0.20 — so the bridge is
45 lines adapted from its `src/puffin.rs`. That also saved the *game*
build, which is the root of its own workspace and inherits no
`[patch.crates-io]`.

⚠️ **Two scopes were reporting other people's time**, found by printing
the capture as a tree: a `profiling::scope!` lives to the end of its
block, so declared mid-function `upload instances` claimed 1.900 ms of
which 0.031 was the upload. Both are braced now.

### 🔴 Five captures, and none of them comparable

Every one came from a different camera or scene, so differences mixed
the change being tested with what was on screen — 11 ms were attributed
to "removing the sky" that were the viewpoint. Only the three
resolution captures were a real A/B, and they are the only ones any
conclusion here rests on.

**Change one thing. Same view. Same scene.** And check the panel before
saving: a capture that reads `scope#ScopeId(137)` lost its names and can
only be read by inference.

## After lighting — the areas the user named, 2026-08-10

Not scheduled against the budget yet; written down because the order is
decided and what is not an issue evaporates.

| | | Note |
|---|---|---|
| ~~#785, in the editor~~ | ~~a profiler panel~~ | **Done** (PR #790). Adopted, not written: puffin + `puffin_egui` + the `profiling` facade. See below — the rest of #785 moved up into the queue above |
| **#784** | shader graph, the Shader Forge clone | #440 already built the half underneath: a graph compiles to the material *body* `compose_material_shader` concatenates |
| **#732 / #536 / #481** | temporal upscaling — FSR, DLSS, XeSS | Already filed. FSR first: it is the one that runs on the OneXFly, and an untested fallback is a broken fallback |
| **#477** | virtual shadow maps | 🔴 The user's call: encarar it **with** the ray tracing Bevy has (Solari), not before. See below |

### What the profiler already changed, 2026-08-11

It answered its first question before it was finished, and the answer
moved work off the queue rather than onto it.

```
release, 1237 frames   median 4.94 ms   p99 8.25   max 9.10
Surface::get_current_texture   2.724 ms/frame   ← 55%, and it is WAITING
frame                          0.692 ms  × 2    ← the whole engine, per viewport
SkyRenderPass::render          0.008 ms  × 2
```

- **The editor has no performance problem in release.** The largest entry
  in the frame is the wait for the compositor. The engine renders a full
  viewport — cull, shadows, meshlets, shading — in **0.69 ms**.
- **Debug against release was 14.31 ms against 4.94.** Every impression
  of slowness during the session came from an unoptimised binary.
- ⚠️ **`frame` runs twice per editor frame.** The View and Game panels
  each render the scene with their own cull and shadow passes. Real, and
  nothing to do with the profiler.
- ⚠️ **The sky costs 0.008 ms *here*.** #771's 8 192 hashes per pixel is
  a resolution-and-device claim, and this measurement cannot confirm or
  deny it. It is the handheld's to answer.

🔴 **And it is why the rest of #785 moved into the main queue.** Every
number above describes a desktop.

🟢 **It reaches the handheld now** — the capture at the top of this file
came off the OneXFly over the network, and the CPU tree it carries is
complete: every `kooch_render` scope is there, named, down to
`raster + shade (fused)`. ⚠️ An earlier note here claimed `Render`
arrived as one opaque box and that the sky scope was missing from the
game's capture. **Both were misreadings of the panel**, corrected on
2026-08-12 by dumping the capture file directly.

What is genuinely missing is the other axis: **the CPU tree cannot
attribute GPU time**, and the frame is GPU-bound. That is what the GPU
scopes are for, and #769 still cannot be written without them.

### Why VSM waits for ray tracing

The reframing came from the #777 smoke, and it is in #782 and #477:
cascades are described as the directional light's solution, but they fit
the **camera's** frustum, not the light. That argument never mentions
the light type — so at planetary scale, where a star is a point light
with no useful `range`, every kind needs detail apportioned by distance
to the viewer. Generalised, that is a virtual shadow map.

Which puts #477 and #782 in the same place: the same question at two
scales. And both land near the technique Bevy is building its ray traced
lighting on, so doing them together is what stops three mechanisms from
being designed against each other.

🔴 Three places now where Bevy's source stops being the ceiling: shadows
at planetary scale (#782), virtual shadow maps (#477), and a node
material editor (#784). Everything else in the lighting port is a port.

### One page pool for every shadow — the user's framing, 2026-08-10

> *"después vamos a hacer que todas las sombras usen un mismo mapa de
> sombras así resulta más barato el virtual shadowmap"*

Right, and it is the premise of a virtual shadow map rather than a step
before one. Today there are two allocations, each sized for its own worst
case, each paid whether or not anything uses it: the cascade + spot array
at 2048² × 8 layers (**128 MiB**) and the point cubes at 512² × 24
(**24 MiB**). **152 MiB standing** in a frame that may contain no
shadow-casting light at all.

A shared pool does not change the total — it changes **what the total is
a function of**. Pages go to whichever light needs detail *where the
camera is looking*, so the budget follows the screen instead of the sum
of every light type's worst case. That is UE5's design, and it is why the
Chalmers papers reach hundreds of casting lights with bounded memory.

🔴 **It is also the strongest argument for #780 landing before #477.**
The pool has to be handed a list of which lights need pages, at what
resolution, where — and that list is what a cluster structure produces.

⚠️ Until that decision: #778's 512² face size and the cascade array's
layout are **provisional** and must not become public settings. A setting
is a compatibility promise.

## Done — #758, and a game that runs on a machine that is not this one

The thing that paused the graphics work: nothing here had ever produced a
game. It has now.

- **Build panel with presets per target** (#758). A `.buildpreset` is a
  reflected asset, so the Inspector edits it with no UI code (#744). The
  build can be cancelled.
- **Encrypted asset packs.** zstd + AES-256-GCM with the index sealed
  too, so the file does not reveal the *names* of what is in it. Scenes
  go in the pack — a scene is the structure of the whole game, and
  leaving it in plain text beside an encrypted pack protects the textures
  and publishes the design.
- **Only what the game reaches travels.** Packaging walks the scenes and
  prefabs for GUIDs; source does not travel, and neither does the preset.
- **The shipped build is the game only** (#558), asserted by the
  packaging tests rather than trusted.
- **The editor ships as one `.AppImage`** that materialises its own
  engine for projects.
- 🔴 **`min_glibc`** — a game built here refused to start on the OneXFly:
  glibc is forward compatible and not backward, 2.43 against 2.42. Now
  routed through `cargo-zigbuild`, which needs no root — which matters on
  an immutable distribution. See [Shipping a Game](book/src/guide/shipping.md).

Two things that took longer than they should have, both worth
remembering. The engine's own materials failed to resolve in the packaged
game because GUIDs were compared in two different spellings — three
guesses lost, one `eprintln!` of both sides won. And `.exists()` was used
twice, in two files, to decide a packaged game's layout: a packaged
game's files are not on disk.

⚠️ It runs, and it runs badly. That is the constraint at the top of this
file, and #769 is where it goes next.

## Done — #754, the engine lives once per machine

A compiled editor can now create projects that build. The generated
manifest used to carry an absolute path to the engine clone of whichever
machine created it.

- **One engine per version**, in `~/.local/share/kooch/<version>/engine`.
  Nothing inside the project; two versions coexist so a project pinned to
  an older engine keeps building.
- **The licence is mandatory by construction.** The facade does
  `include_str!("../LICENSE.md")`, so it is inside every executable that
  links the engine — not a file anyone has to remember to copy.
- **No test code leaves the repo.** 237 modules moved out of source
  files; the vendor filter reads `#[cfg(test)] mod X;` declarations
  rather than guessing at filenames, because three of the engine's test
  files are called `measure.rs` and `id_stability.rs`.
- `examples/package_editor` produces a distributable editor, verified as
  a 123 MB AppImage that creates buildable projects.

🔴 **Why the source is on disk at all**: Rust has no stable ABI, a
precompiled `rlib` links only against the exact compiler and dependency
versions that built it, and cargo does not model binary dependencies. No
Rust engine ships binaries. The source is protected by licence, the way
Unreal protects theirs. See [ADR 0002](decisions/0002_infinite_reverse_z.md)
for the other decision this stretch produced.

⚠️ **Rust remains required** on the editor's machine. Gameplay is native
Rust compiled into the game; no packaging fixes that.

---

## Done — #735, contact shadows

A short ray marched through the depth buffer, from each shaded point
toward each light that opted in. Ported from Bevy 0.19
(`contact_shadows.rs` + `calculate_contact_shadow`, over their
`bevy_pbr::raymarch`, itself Tomasz Stachowiak's `raymarch.hlsl`), with
their defaults kept: **16 linear steps, 0.1 m thickness, 0.3 m length**.

**What it does that the cascades cannot.** A cascade is correct at range
and worst exactly at contact — the few centimetres where an object meets
the ground is where its shadow detaches or swims, whatever the bias. The
march fixes that band and nothing else, so the two compose. And being
screen-space it **costs the same at any world scale**, which is rare in
this backlog.

### 🔴 The one thing that was NOT a straight port

Bevy's march reads depth as `1.0 / ndc_z`. That identity holds **only
for a reversed-Z projection with an infinite far plane**, and
`perspective_rh_reverse_z` takes a finite one. Ported literally it would
have scaled every depth by a factor that varies with the far plane —
i.e. a `thickness` parameter meaning something different in every scene,
which is exactly the kind of wrong that looks like "needs tuning".

`contact_shadow::depth_to_linear` inverts the real projection instead:
`linear_z = x / (y − ndc_z)` with `r = far/(near−far)`, `x = r·near`,
`y = 1+r`. A test round-trips points through the actual matrix, and a
second one pins that as `far → ∞` it collapses back onto Bevy's form.

### Where it lives

| | |
|---|---|
| The march | `kooch_render/shaders/contact_shadow.wgsl`, bindings templated |
| Its uniform + settings | `kooch_render/src/contact_shadow.rs` |
| The call | `inti_shade`, per light, skipped where a cascade already shadows |
| Per-light opt-in | `GpuLight.flags` bit 0, from `*Light::contact_shadows` |
| Author settings | `RenderSettings.contact_shadow_*`; **zero steps is the off switch** |

`inti_pbr.wgsl` **calls a function it does not define**, and that is the
mechanism rather than an oversight: a shading path that forgets to
concatenate the march fails to compile instead of quietly rendering
without it. `INTI_CONTACT_SHADOW_STUB` is what a path with no depth to
sample supplies.

Both bindings sit in **group 0**, not Inti's — the depth buffer is per
view and that group is shared across views, which is what made shadows
vanish once the light buffer grew.

### Defaults, and why they differ per light kind

On for `DirectionalLight`, off for `PointLight` and `SpotLight`. A scene
has one sun and can have fifty lamps, and the cost is per light per
pixel: it is the lamps that need the opt-in and the sun that needs to be
seen. ⚠️ On a punctual light this is currently the **only** shadow it
casts.

### 🔴 The test that caught the two paths diverging

`try_acquire_device` asks for `Features::empty()`, so the shared test
device **cannot** take the R64 path — every render in `contact_shadows.rs`
would have gone through the R32 compute deferred and the fragment path
would have shipped untested. The file acquires a second device with the
int64-atomic bundle and asserts the same property on both. That is the
#476 failure mode caught before it happened rather than after.

The march itself was wrong on the first run — a `select` in the frustum
clip was inverted, and the test failed with the two renders **bit
identical**. It is a test that fails when the feature is absent, which
is not true of every test this repo has written.

### Known limits

- **Screen-space**: an occluder off-screen or behind the camera does not
  exist. The ray is clipped to the frustum and reports no hit, so the
  shadow fades at the screen edge rather than popping.
- **No temporal filter.** The jitter is per frame, and without TAA
  (#732 — motion vectors do not exist) a still frame keeps its dither.
- The blown-out floor (#254) makes the effect harder to see than it is.

---

## Done — #476, the sun casts

**#476 is done: the sun casts.** The pieces that sat on the branch
untested-in-anger — cascade placement, the atlas, the depth pass, the
PCSS filter — are now built by `MeshletRenderStage` on the first frame
that finds a `DirectionalLight` with `cast_shadows`, and released again
when nothing wants one. `tests/csm_shadows.rs` is the acceptance:
**a cube over a floor darkens the floor beneath it, and does not darken
the floor beside it.**

The second half of that sentence is the one worth keeping. Every
reversed-Z mistake in this feature — an inverted sampler, a clear to 1.0,
a positive bias — darkens *everything*, and a test that only checks "the
shadow is dark" passes on all of them.

### What the author controls

`.rendersettings` grew three fields, so the atlas is not a constant
someone has to recompile to change: `shadows_enabled`,
`shadow_distance` (metres — the cascades are fitted to whatever range
they are given, so raising it blurs the shadows near the camera rather
than adding distant ones), and `shadow_cascade_texels` (the atlas is
twice this per axis: 2048 costs 64 MiB, 1024 costs 16).

### Known limits, stated rather than discovered

- **Alpha-cut geometry does not cut.** No fragment shader in the depth
  pass means foliage casts the shadow of its quad.
- **Only the directional light casts**, and only the first one. #734.
- **The pass runs per view.** Two open panels are eight cascade culls and
  eight depth passes a frame.
- **No temporal filter.** Bevy's third option (Jimenez '14) rotates its
  taps by per-frame noise and needs TAA to resolve it — #732, and motion
  vectors do not exist yet. Castano '13 is what they ship by default and
  what runs here.
- **`unclipped_depth` is not emulated.** Where the adapter lacks
  `DEPTH_CLIP_CONTROL` the near plane falls back to a cascade-width
  margin, which costs depth precision. Bevy emulates it in the fragment
  shader instead.
- **No test pins the scaled-instance LOD.** The property is a survivor
  count out of the cascade culls and `ShadowPass` does not expose them.

### What the port cost, and the pattern in it

Nine fixes after the pass was wired, and **every one was a place where
Bevy 0.19 does something this engine had not needed before shadows
existed** — an orthographic view. The LOD selector divided by a distance;
the splits anchored at the camera's near plane; the cull cone-tested from
a viewpoint a directional light does not have; the simplification error
ignored instance scale; the slices touched instead of overlapping.

The recurring shape: a mechanism ported in half. The cascade blend went
in without the slice overlap it needs, and produced an artifact neither
half has alone.

🔴 **And the diagnosis pattern, which cost the most:** three times a
cause was named from a screenshot and three times it was wrong. What
worked was the `Shadow cascades` debug view, which separates "the map is
incomplete" from "the sampling loses it" — two failures that look
identical in a shaded frame and live in different files.

### Next, and why it is contact shadows

Cascades are worst exactly at contact — the few centimetres where an
object meets the ground is where a shadow detaches or swims, and that is
what makes things look like they float. Screen-space, so it costs the
same at any world scale.

Then **#743**, the debug views the owner actually asked for: one light at
a time, greyscale, **with its shadow**. It answers *why is this dark* —
no light reaching it, or a shadow reaching it — which look identical in a
final frame and have different fixes. It was blocked on #476 and is not
any more.

Then #250/#248 atmosphere, and #254 post + auto exposure.

## Also open, from the same stretch

- **#745** — 🔴 the colour picker edits sRGB and writes into linear
  fields. **Every authored colour is ~2.3× too bright**, in every light
  and every material, and has been for as long as both existed. Invisible
  until #441 made colour mean something. Cheap to fix.
- **#746** — an eyedropper, deliberately blocked on #745: a pixel is sRGB
  post-tonemap, and an eyedropper *feels* authoritative.
- **#736** — user settings, now scoped against #744: what the player
  picks, under `~/.config/`, not committed.

---

## The scale work, which the goal makes unavoidable

**Everything is judged against universes**: planetary and galactic draw distance, detail only up
close, far away merely *distinguishable*.

🔴 **Our visible-meshlet id packs as `(instance_id << 16) | meshlet_id`** — a hard ceiling of
**65 536 instances**. A single vegetated chunk exhausts it. Bevy removed its comparable 2²⁴
cluster limit in 0.17 and now renders 115 billion triangles in 3.5 ms.

1. **Widen the id packing.** Nothing else on this list means much until scenes can exceed 65 k
   instances.
2. **BVH culling over clusters** ([bevy#19318](https://github.com/bevyengine/bevy/pull/19318)) —
   render cost becomes nearly independent of scene geometry.
3. **Visibility Ranges / HLODs** — per-mesh appear and disappear distances. The honest answer to
   "far away only has to be distinguishable".

Neither has an issue yet.

**Adjacent, and now filed:** **#732** (temporal upscaling) opens with the prerequisite nobody can
skip — **we have no motion vectors, no jitter, no temporal history**, verified by grep. That is
one piece of work with three consumers: upscaling, TAA and motion blur. `dlss_wgpu` is a
standalone crate usable without Bevy, but **FSR comes first**, because it is the path that runs
on the developer's own handheld and an untested fallback is a broken one.

---

## Two gaps with no issue, found by inventory rather than by use

Both block the goal, and neither will announce itself until it does.

- **No task pool.** Loose `thread::spawn` in `frame_pacing`, `runner` and the editor's remote
  session; no pool, no cancellation, no priorities. Streaming a planet means loading off the
  frame, and there is no mechanism for it.
- **No app state machine.** Menu, loading, playing, paused. Its absence is also why
  `ActionMap`'s bulk enable/disable has no consumer.

Cheap and adjacent: **an infinite grid** — shader-drawn ground plane with distance fade, no
geometry, correct at any scale; the viewport has no ground reference at all. And **no colour
type**, which is a silent hazard: wrong-space blending looks almost right until it is wrong
everywhere at once.

### Filed from the Bevy sweep

| | |
|---|---|
| **#731** | Volumetric clouds as a **spherical shell** per planet. Bevy's fog volumes are AABBs, which compose with chunks and not with a planet. Shares the ray-sphere maths with #248 |
| **#732** | Temporal upscaling on both vendors — motion vectors first |
| **#733** | Spike: hot-patch a project's Rust without reopening, via Dioxus' `subsecond`. Aims at a friction that is already documented: the editor loads the project `.so` and does not build it |
| **#734** | Light textures — cookies and gobos |
| **#735** | Contact shadows |
| **#736** | One settings framework. We have three shapes today — `EditorConfig`, the dock layout, and nothing for a game |

**#248 grew three things** it did not have: the LUT-per-planet scale problem (a solar system needs
one parameter set per planet, and a galaxy needs a policy), [bevy#20766](https://github.com/bevyengine/bevy/pull/20766)
as the reference for the spherical raymarch, and 🔴 **0.18's generalised scattering media — the
part that makes non-Earth planets possible, and which has to be in `.atmosphere_material` from
day one** rather than retrofitted around a shader written for Earth's three-term model.

**#453 grew the reason skinned meshes vanish**: they are culled against the **bind pose**, so a
reaching animation leaves the volume and the character is culled while still on screen. Reads
as a streaming bug for a long time. The GPU skinning pre-pass is where the animated bounds are
free.

### Three more, cheap, that make whole classes of bug unrepresentable

- **Required components.** Bevy deprecated bundles in 0.15 for this: a component declares what
  it needs, and inserting it inserts them. We have no such mechanism — `AddComponentCommand`
  inserts exactly one type. So adding a `MeshRenderer` to an entity without a `Transform`
  produces an entity the renderer's query never matches: **authorable and inert**, the same
  family as the lights in #441 and the nine capabilities #726 catalogued. This does not make the
  bug easier to find; it makes it impossible to author.

- **Easing and curves as a shared type.** They already exist — `kooch_camera::blend::{eased,
  ease_in}` and `virtual_camera::ease` — **locked inside the camera crate, addressed by `u32`**.
  Scene animation (#715), the animation graph (#717), UI transitions (#96) and any tween will
  each write their own unless this moves out. Bevy's `EaseFunction` is 39+ variants implementing
  `Curve<f32>` with sampling, clamping, composition and reparametrisation — the shape to copy,
  not the code.

- **A colour type.** See above: sRGB is touched in the texture loader and the GPU context and
  nowhere else.

See `docs/research/bevy_module_gap_2026-08-05.md` and
`docs/research/bevy_feature_sweep_2026-08-05.md`.

### Already ours, for the record

**Commands** are complete — `spawn`, `spawn_batch`, `entity`, `despawn`, `insert`,
`insert_reflected`, `apply`, with `EntityBuilder` and `EntityCommands`. `spawn_batch` is
specifically what Bevy recommends for mass spawning, which is what streaming a planet is. There
is nothing to port. **Bundles** should not be ported at all: they are the deprecated half of
that pair.

---

## The render graph — decided, not yet executed

**#392 resolved: delete it.** Not because a scheduler is wrong, but because the right scheduler
is the ECS one. Bevy — the engine that made render graphs the default pattern — **replaced
theirs with ECS schedules in 0.19**, because their graph ran as an exclusive, single-threaded
system. Passes are systems there now.

Half the replacement is already written here: `kooch_core::schedule::gpu_batch` batches GPU
systems into one shared encoder, and the `PreRender` / `Render` / `GpuSync` / `Gpu` stages
exist. What is missing is **`before` / `after` ordering between systems inside a stage** —
engine-wide, not render-only.

`sky/node.rs`, the graph's orphan adapter, is already gone.

---

## Done recently

| | |
|---|---|
| **#592 — a frame is a list of views** (PR #730) | `MeshletRenderStage` holds a `SlotMap<ViewId, MeshletView>`; the editor grew a **Game panel** rendering the gameplay camera beside View. Cull buffers, Hi-Z state and `group_max_err` moved per view — sharing them was [bevy#15182](https://github.com/bevyengine/bevy/issues/15182) waiting to happen. Play no longer switches the editor camera off, `input_focus` decides who owns input in one place, and `ViewCamera` replaced four copies of "walk the world for the highest-priority camera" |
| **#727** | **An input action became an asset.** A `.inputaction` holds one action with its own id; a component points at it by guid; `enabled` is per action. The map — `InputMapSource`, the `.inputmap` asset, `ActiveActionMap`, `ActionState`, the generic `ActionMap<A>` — is gone. #55 and #58 closed |
| **#728** | **A saved asset reaches the running project.** Only prefabs ever told it; a material edit updated the editor and left the game rendering the old one. `forget` + `load` cannot do this — `insert` mints a new key and every live `Handle<T>` keeps the old bytes — so `reload_path` writes over the slot instead. No file watcher, on purpose |
| **#711** | **`kooch_input` was connected to nothing.** No backend was ever constructed and `WindowEvent::KeyboardInput` only asked for a redraw. `just_pressed` was permanently false, and four green tests were pinning that |
| **#713** | **A game can be played inside the editor.** The editor captures input and sends snapshots to the headless host over the protocol. Identifiers became this engine's own — `gilrs::GamepadId` has no public constructor, which is what blocked it |
| **#718** | A camera follows a **`CameraTarget` tag**, not an entity reference. Several tagged entities *are* a group, so following one and framing four are one code path |
| **#723** | A project's component had no fields in the prefab inspector — three sources answer "what fields does this type have" and that panel asked the only one it was not in |
| **#724** | "Open in IDE" opens the project root, in the IDE this machine has. Four bugs, each exposed by the previous fix |
| **Roll a Ball, phase 0** | **Done.** A ball rolls under WASD and a stick, camera-relative; a raycast gates the jump; a virtual camera follows. Verdict in `lobinuxsoft/roll-a-ball#4`; the plan lives there now, #669 is the pointer |
| **#605** | The custom ECS stays. `bevy_ecs` evaluated on measurements and declined |
| **#607** | Stable entity references — a component can point at an entity and survive a save |
| **#609** | More than one scene loaded at once |
| **#612** | Parented physics — compound colliders, gizmo parent-space conversion, Inspector warnings |
| **#560** | Joints — one `Joint` component, all eight rapier kinds, motors, limits, breaking |
| **#618** | Mass control — `mass` means kilograms, shapes are massless, explicit centre of mass |
| **#563** | Physics debug render — the solver's own account of itself, in the viewport |
| **#623** | Collider material — friction, restitution, combine rules and damping, all authorable |
| **#94** (PR #1046) | **A character controller, and the sense pass under it.** A floating capsule: a swept sphere measures the gap and a damped spring holds the body over it, so steps and slopes fall out of one continuous term instead of being special-cased, and the body stays dynamic — it pushes crates and takes hits. Walking is a *goal velocity*, not a push: a floating capsule never touches the floor so it has **no friction at all**, and asking for a velocity makes stopping the same term as starting. Orientation is authored rather than torqued — a torque needs the inertia tensor the backend does not expose, so its gains could only be tuned by feel. The sense pass is the structural claim: `sense::under` classifies what is below as `Ground`, `Step` or `Wall` — a step's riser and a wall give the *same* contact normal, so it is told apart by dropping a second probe past the contact and looking for a ledge — and `sense::beside` sweeps ahead **and to both sides**, because a probe aimed where the character is going never finds the wall it is running along. `Grounded` and `Touching` carry those answers; every mechanic reads them and none of them casts. `WallSlide` and `WallRun` are both here and are different moves, one asking to fall slowly and one asking not to fall |
| **#137** (PR #1041) | **Every rapier collision shape, resolved and bakeable.** Three primitives became the set rapier ships, cut to the ten a person would pick — `Segment`, `Triangle`, `Polyline`, `Voxels`, `VoxelizedMesh` and `Heightfield` keep their discriminants and lose their labels, so old scenes load and the menu stops being a quiz. Mesh-derived shapes reach physics through `ColliderMeshCache`, defined in `kooch_physics` and filled from the facade: a `Guid` in the shape would drag the renderer in behind it. Three measured fixes came out of it — the bridge parses the `.glb` instead of building a meshlet LOD chain it throws away (2 884 → 36 ms on a 76k mesh), the shape resolves once per body build instead of once per frame, and `ConvexPart` carries the faces that stop an already-baked hull being hulled again. Three Inspector buttons bake a hull, convex pieces or a decimated mesh into the project, with a source hash so a stale bake is visible; the engine ships its own under `assets/meshes/collision`. #574 finished with it: hulls and pieces are outlined from the same `resolve` the solver goes through |
| **#47 · #48** | **A floor that is a plane, and a zone that overrules.** `PlaneGravity` is bounded along its normal and unbounded across it — the shape a level floor actually has, which an `AreaGravity` with enormous half-extents was pretending to be, and one-sided because a plane with no thickness that pulled from both sides traps a body inside it. `GravityPriority` is the answer to the case superposition cannot express: a room whose down *replaces* the planet's instead of summing into a slant nobody authored. A higher level suppresses the ones below **in proportion to its own reach**, so the shape of the transition is the shape of that source's `falloff` and a body walking out of the door is not snapped. Sources at equal levels still sum, and a scene with one level takes the old path untouched. `gravity_dominant` rounds out #48's list: up according to the strongest single source, for orientation and never for a force. #45 and #46 closed alongside — verified against the tree, already shipped. The GPU buffer #45 asked for stays unbuilt on purpose: rapier is a CPU solver, so a buffer on the GPU would have to be read back to be used |
| **#611** | **Prefabs, both phases.** A prefab is a scene file; an instance in a scene is a *reference* to it plus what the user changed. #676, #677, #678, #679 |
| **#661** | The keyboard belongs to the focused panel, not to World |
| **#561** | Collision events, sensors and groups — the solver can finally report back |
| **#630** | Event delivery — `Events<T>` had never been rotated by the editor's runner |
| **#635** | A Console tab, and structured project logs to put in it |
| **#624** | Custom gravity — per-body scale, and four source components that sum |
| **#640** | `BoxGravity` — a cube planet, each face along its own normal |
| **#642** | Gravity no longer keeps every body awake (0.137 → 0.042 ms/step, 300 bodies) |
| **#643** | The Console stopped redoing the whole log every frame (0.206 ms → 0.029 µs) |
| **#120** | Closed unbuilt: `stabby` + C ABI replaced by plain Rust `dylib`, no translation layer |
| **PR #651/#652** | The project's code loads into the editor as a `dylib` — its components appear in Add Component and render in the Inspector. Old projects migrate on open. Reload itself is still missing (#648) |
| **PR #653** | The monoliths, split. One file over 600 lines left, and it is named below |
| **PR #654** | The editor protocol left TCP for a local socket — closes the browser vector and the orphan-on-a-fixed-port confusion (#647) |
| **#655** | A `Joint` can be authored. Bodies are named with `Option<EntityRef>`, the Inspector has an entity picker and a World-panel drop target, and the three error paths that turned one failure into a frozen session stopped lying |
| **PR #660/#662** | The Console copies to the system clipboard, and filters by severity with one toggle per level instead of a minimum-level dropdown |
| **PR #664** | egui 0.35. Widget ids stabilised (see #641 below), numeric fields evaluate arithmetic — `9/2` is 4.5 — the name field keeps its caret, and a remotely spawned entity carries `Name` and `Transform` like a locally spawned one |
| **#656 / PR #667** | The editor and its project stopped burning two cores to show a still image. 200% → 3% CPU, 51.8 → 31.5 W. Four causes, one of them a bare `loop {}` in the headless runner that predated the issue |

---

## Backlog — performance and the files that hide it

⚠️ **This section predates the 13.9 ms budget and is host-side.** Every
number in it was taken on the author's desktop, measuring the *editor*.
That work stands, and none of it answers the target at the top of this
file — a handheld at 10 W is a different machine with a different
bottleneck. Re-measure before reusing any figure here.

Two sessions running, the thing that actually went wrong was not a missing feature. It was
work done per frame that did not need doing, in files too big for anyone to notice. Both are
the same problem seen from two sides, so they are one push.

### 1. Per-frame work that should not exist

Ordered by measured or estimated cost. **Measure first, then fix** — the last two wins came
from a number, and the two guesses before them were wrong.

0. **#656 — DONE.** Two cores, idle, to display a still image: **200% → 3% CPU, 51.8 → 31.5 W**
   on the same host. It was four things, not one. The windowed loop asked for the next redraw
   unconditionally and now derives `ControlFlow` from a `FrameRequest` each frame fills in,
   with the editor taking its answer from egui's `repaint_delay`. The *project* was never in
   that loop at all — `RemoteHostPlugins` has no window on purpose, so it ran under
   `default_runner`, a bare `loop {}` with no vsync; that was the 100% core, and it predated
   the issue. The Console and egui were feeding each other: egui's "changed id between passes"
   is itself a log line, so it landed in the Console, scrolled it, and produced the next one.
   And most window events change nothing drawn — 966 `AxisMotion` and 212 `Moved` against 486
   `CursorMoved` over five seconds of ordinary mouse movement.

   **It broke every "every N frames" clock, as predicted.** An idle editor draws about four
   frames a second, so the remote pull's thirty-frame cadence went from half a second to seven
   and a half. It is a `Duration` now, and **any new cadence must be too**.

1. **#645 / #691 — the remote pull. Measured, mostly fixed, one term left.** It was 32 ms a
   frame: 424.6 KB of JSON for 610 entities, 13.7 ms of it parsing, plus 7.5 ms rebuilding the
   mirror. Diffing server-side (#694) took the payload to **0.1 KB** and decode to 0.02 ms;
   skipping the mirror when the delta is empty (#695) took its 7.5 ms to **0.00**. Binary
   encoding was **cancelled, not deferred** — it would optimise 0.02 ms.

   What is left is `transport`: **4.4 ms**, waiting for the project to reach its next
   `Stage::First`. The HUD tooltip predicted this exactly — *"if this dominates, the fix is to
   stop doing it on the main thread"* — and it now dominates. That is #691 step 3.

   ⚠️ **`DenseScene` has no colliders.** With physics every entity changes every frame and the
   delta becomes the whole world again. **The diff solved authoring, not Play**, and nothing
   here has been measured with a solver running.
2. **#641 — egui `changed id between passes`. Mostly closed by PR #664, and the remainder is
   not ours.** The Console was the whole of the volume: widgets took automatic ids, handed out
   by order of creation, and `draw_message` emits a variable number of them — so one row
   renamed every row below it, and each of egui's complaints is itself a log line that shifts
   the rows again. Rows are now keyed on the log line. Measured: hundreds per session to zero
   in that panel.

   Two things to know before anyone reopens this. The check is `#[cfg(debug_assertions)]` and
   the red rectangles are drawn by that same function, so **none of it reaches a shippable
   build** — verified by running the editor in release. And the block that survived carries
   byte-identical ids across three builds, immune to every change: that is
   [egui #8343](https://github.com/emilk/egui/issues/8343), open upstream, where
   `with_layout(right_to_left)` inside `horizontal` warns spuriously. `menu_bar.rs` does
   exactly that. **This is no longer a performance item.**
3. **#666 — ⭐ THE NEXT ONE. The gather builds the whole world to draw twenty rows.**
   `Gather · entities` is **4.33 ms of a 13.5 ms frame** on 610 entities, and 96% of the gather
   stage. It is also the part nobody can make cheaper by closing a panel: collapsing every
   panel takes the UI pass from 9.2 ms to 3.1 ms and leaves gather untouched.

   The original framing — skip panels whose tab is not visible — cannot fix it: **the World
   panel is always visible**, so the entity walk runs in full, and the four sub-stages that
   visibility gating would remove total 0.1 ms.

   The cost is the shape of what is built. One `EntityDisplayInfo` per entity, each carrying a
   `Vec<ComponentDisplayInfo>`, each of those allocating a `String` for a short name that is
   `&'static str` at its source: **2440 String allocations a frame** to draw twenty rows. #695
   removed the reflected *values* from this path and got 0.9 ms of 5.26 — which is the proof
   the values were never the cost.

   A row needs a name, a depth, a child count, a component count and a scene. The full
   descriptor is read by the Inspector, for the selection. The gather is producing a structure
   shaped for the panel that shows one entity and handing it to the panel that shows six
   hundred.
4. **`asset_browser/tree.rs::render_root` rebuilds the whole folder tree every frame, twice**
   (Project and Engine roots), cloning a `PathBuf` per node. ~12 assets today, so invisible;
   the same shape as the Console bug that was not.
5. **Panels with unbounded lists are not virtualised. DONE** — the Console (#643) and now the
   hierarchy (#695): `ScrollArea::show_rows` draws the twenty rows that fit instead of all 610.
   UI pass 9.23 → 4.79 ms. What it demands is that a row's height be known before the rows
   above it are drawn, so `entity_row::row_height` is the single definition both the list and
   the row read, and **rows truncate rather than wrap** — a wrapped name would be taller than
   the list promised and every row below it would land in the wrong place.
6. **`kooch_gravity::plugin` walks and allocates its source list twice per frame** — once in
   `reconcile_world_gravity`, once in `apply_gravity_sources`. Small, but it is per frame.
7. **#569 — per-stage counters in the perf HUD. DONE (#695), and it should have been first.**
   The HUD's **CPU frame** section reports gather / UI / input / viewport / present / actions,
   what no stage claims, and the gizmo batch that runs outside the measured span; gather splits
   again into intern / entities / archetypes / types / assets. `Unaccounted` reads **0.01 ms**,
   so the split describes the frame rather than approximating it.

   Two things to know before reading it. **`cpu_frame_ms` does not include the remote pull** —
   `remote_sync_system` runs in `Stage::PreUpdate`, outside the measured span, so subtracting
   the pull from it subtracts something that was never inside. And **with vsync on the HUD does
   not move when real work is removed**: `KOOCH_PRESENT_MODE=novsync` exists so the frame can
   be measured at all. Vsync stays the default; an uncapped editor burns a GPU drawing frames
   nobody sees.

**The rule this session earned:** egui redraws everything every frame, so whatever a panel
does in its `draw` it does sixty times a second for as long as it is visible. The user's
report was *"it depends on how many panels are open"*, and that was exactly right.

**The rule the next session earned, which supersedes the order of this list:** four hypotheses
were raised about this frame in one day. The cull sizing (#689) was arithmetically damning —
815× of wasted threads, verified — and costs **0.076 ms**. Vsync was refuted outright. The
panels were real, and were found by asking the user to collapse them. The reflected values were
predicted at ~4 ms and delivered 0.9. **One hit in four by analysis; four in four by
measurement.** Item 7 was listed last and was the one that should have been done first.
Instrument, then argue.

### 2. The monolithic files — done, with one exception

Thirty files were over 400 lines. PR #653 split them. What is left over 600 is a single file,
and it was skipped on purpose:

| Lines | File | Why it is still there |
|---|---|---|
| 1148 | `kooch_editor_core/src/actions/remote_edit.rs` | Skipped as demolition-bound. **That premise is dead** — the remote stays (#647), so this file has to be split like the rest |

Twenty-five files sit between 400 and 600. That band is no longer an automatic split: the
threshold moved to 600, above which a file is *examined* for whether it went monolithic or is
carrying something that does not belong to it. Size alone is not the verdict. See `MEMORY.md`,
"Cómo se parte un archivo monolítico".

The full list, any time: `find crates src examples -name '*.rs' | xargs wc -l | sort -rn |
awk '$1 > 600'`.

### The audit that changed what "next" means — Roll a Ball

**The plan moved out of this repository on 2026-08-17.** Roll a Ball is a first-user pass over
the whole engine — the engine tested by a project, against the public API only, rather than by
its authors. It has its own repository, its own roadmap and one issue per phase:
**`lobinuxsoft/roll-a-ball`**, tracker issue #3, `docs/ROADMAP.md`. That repository is
**private**; #669 here is now a pointer and the place where its engine-facing findings land.

What stays this document's business is what the exercise *produced* for the engine.

**The audit that started it (2026-07-29) read the tree and found the presentation layer
missing.** Two of its four verdicts have since been paid off:

| Subsystem | Then | Now |
|---|---|---|
| Physics, gravity, meshlet path, materials | strong | strong |
| Input, scripting | present, unproven from a project | proven — and #711 found the backend was connected to nothing |
| **Lights** | **authorable and inert** — nine-line `kooch_lighting`, nothing read the components | **#441 shipped**, with CSM (#476) and contact shadows (#735) behind it |
| Audio | kira backend, no `AudioSource` to author (#63) | unchanged |
| Post (#254), particles (#97), runtime UI (#280/#96) | missing | unchanged |

The lights were the exact shape of the gotcha in `MEMORY.md` — *a missing feature does not fail
the build: the component is authored, mirrored, draws a gizmo, and does nothing* — and a user
placing a light and seeing nothing was, as predicted, the first bug the project found.

**#668 — how systems get to run in parallel**, given that users write their own. Still blocked
on a scene that needs it: a hosting project does **0.17 ms** of work per frame, so there is
nothing to parallelise. Roll a Ball's terrain phase produces that scene.

### What phase 0 found, and why the exercise earns its cost

A ball that rolls, a jump gated on a downward ray, and a virtual camera following it — built in
a project, against the public API only. **#671 phase 1 was proven for the first time**: the rig
had been written since 31 July and had never been seen to move a camera.

The finding that matters is not any single bug. It is that **neither Play showed a working
game, and each failed differently**: remote Play could not receive a key (#710, now closed by
#713), and the direct game lost the camera's target on load (#712, still open). As the engine's
authors, both halves had green tests. Only using it from outside put them in the same room.

Seven separate cases turned up of **complete code with no reachable call site** — the input
crate, `feed_window_event`, the standalone Play path (#720), the dynamic type registry the
prefab inspector never asked, and three in the IDE launcher. **None of them fails a build.**
That is the argument for the exercise, and it is no longer a hypothesis.

**#712 is what the next phase runs into.** Collectibles are prefab work by definition, and a
reference into a prefab instance is dropped on load, at DEBUG, without failing. Phase 0 dodged
it by inlining the ball into the scene; phase 1 cannot.

### Done — the action became data, and the player became parts

**#55 / #58 — closed.** `ActionMap<A>` was generic over a Rust *type*, which cannot be
serialised, inspected or edited, so the editor could never author a binding; it is deleted.

What replaced it is not a map. **An action is an asset** (`.inputaction`) with its own stable
id, and a component points at one **by guid**, picked in the Inspector like a mesh. Nothing in
gameplay names an action, so renaming one in the panel breaks nothing — the failure the
name-keyed version had by construction. Each action is enabled on its own, which a map could
not do, being all or nothing.

The panel authors all of it: five composites ported from Unity (2D/3D vector, 1D axis, one and
two modifiers), processors on a binding, on a composite head and on the action, reorderable
because order is meaning. Editing a file is picked up without a restart.

Three lessons went into the engine rather than into this document:

- **Asset types register themselves at link time** (`register_asset!`). The loader and its
  storage were two hand-written lists in two places, and `.inputmap` shipped with its loader in
  both and its storage in neither. Nothing central lists an asset type now, so nothing central
  can leave one out.
- **The editor's component list is checked by a test.** A `*ComponentsPlugin` missing from
  `EditorPlugin::build` made a component the menu offered and then refused; that was the fifth
  time. The test scans the workspace for them.
- **The editor says when the project library is older than its sources.** It loads the `.so`, it
  does not build it, so a component written and not compiled was simply absent with nothing to
  explain it.

**What is left of the map idea:** bulk enable/disable. A pause menu wants to silence a *set* of
actions at once, and per-action `enabled` makes that a loop. `ActionMap::priority` is still
written and never read — when the pause exists, that is the consumer that should shape it,
rather than guessing now.

**Alongside it, in the game: decompose `PlayerController`.** Four fields that are three
capabilities, together only because all three happened to belong to the player. It becomes a
`Player` tag, `GroundMovement` and `Jump` for how *this* body behaves, and an **intent**
written by whoever is driving.

Separating the intent from the input is what makes the systems reusable: a system that reads
keys serves only the player, while one that reads an intent serves an AI writing the same
thing. It is also what lets #55 land without touching gameplay.

> Working mode from 2026-08-02: **the engine's author writes this code.** Guidance, review and
> diagnosis rather than patches.

### Then, the features that were next before this

**#562** (scene queries), **#567** (PD/PID controllers), **#639** (split `RigidBody` into
`RigidBody`/`KinematicBody`/`StaticBody` — a scene-format migration).

> The standing rule: implement what Rapier offers, warn for what it does not. See `MEMORY.md`.

---

## Backlog — editor, because multi-scene is half-reachable

1. **#619 — no way to create a scene.** There is no New Scene. Multi-scene cannot be
   exercised without files already on disk.
2. **#613 — additive scenes over the wire.** The protocol assumes one scene, so additive
   loading is disabled while a project is open. The only place a merged feature is
   knowingly incomplete.
3. **#591** context menus, **#592** a Game panel separate from View.
4. **#955 — the editor invents its own scenes.** `SceneManager::new()` seeds one empty
   scene with a random `Guid` and no path, and in remote mode that is the *only* scene the
   editor knows: the project holds a different manager, with the real file, under a
   different id. Nothing carries the open set across the wire.

   🔴 This is the same wall #613 hits from the other side. #613 reads as "additive is
   disabled while a project is open"; the cause is that **the editor has no idea which
   scenes the project has open**, so there is nothing for an additive one to be added *to*.
   Fixing the open set fixes both, and it is what the World panel's tree uncovered — an
   `Untitled (0 entities)` root beside 185 entities claiming to belong to nowhere.

   Blocks seven ordinary panel features that all assume the model is true: unloading on
   non-additive load, selecting a scene row, creating an entity *into a named scene*,
   creating a child in its parent's scene, unparenting by dropping between siblings,
   dropping outside a scene to make a new one, and the rule that **no entity is ever
   loose**.

---

## Prefabs — done, and what it taught

**#611** shipped in four PRs. Both questions it flagged got answered: a document instanced
as a unit needs exactly one root and says so rather than picking one, and identity is
remapped per instance so two copies never claim to be the same entity.

What is worth carrying forward is the reversal. Phase B first stored an instance's entities
in full *and* a link, on the argument that a scene should open with its prefab missing and
that nothing should depend on load order. Both true, and outweighed:

> **Every prefab bug found while building it was the same bug.** A value held in two places
> drifts.

The Inspector showed a prefab from before it was overwritten. A component removed from an
instance came back on the next save. A second scene never saw a change. The project kept
instancing from the copy it read first. Four fixes, one class, still producing new ones.

A scene now stores the reference and the overrides; the values exist once. The load-order
dependency came back and is accepted, because an unresolvable prefab spawns
`missing prefab [guid]` — a broken reference is something the scene *shows*, where a stale
copy looks exactly like a correct one.

**The rule this leaves:** when a design keeps producing bugs that each need their own fix,
count how many are the same shape before writing the fifth.

### The one limit left

A child entity **added** to a prefab appears when a scene loads, but a running editor does
not grow one mid-session — placing it means positioning relative to whatever the instance
became. Worth its own issue if it ever hurts.

---


## Animation — decided, not started

Three layers people routinely merge, and merging them is how one cannot change without breaking
the others:

| Layer | Issue |
|---|---|
| Deformation — bones to vertices, on the GPU | **#453** |
| Pose source — clips, sampling, blending | **#92** |
| Control — which pose plays and how it mixes | **#717** |

**#717 is the one that governs.** One Playables-style graph under skeletal animation, scene
animation and a timeline, where **a timeline is a node** and so is a state machine, so they nest
in each other. Unity does not get this far: Timeline and Animator are both Playables but
nesting one in the other shows the seam. Here nodes are flat arrays with `u32` indices, so
nesting is writing a number — and **the authored asset is just the arrays' initial state**,
which means authoring and runtime composition are the same operation.

**#715 — scene animation.** Any reflected field on any entity: *if you can see it in the
Inspector, you can animate it*. Three kinds of track, and the middle one is the interesting
one — **whether a component is present is sampled state, not a fired event**, so scrubbing
backwards undoes it. Unity cannot do that, because adding a component there runs `Awake`.

**#716 — target identity by hashed name path**, shared by both. Stable across reloads and
re-instantiation precisely because it derives from nothing assigned at runtime.

**#92 — adopt, do not write.** `ozz-animation-rs` is a deterministic Rust rewrite of ozz, data
-oriented, engine-agnostic. It brings sampling, blending and the skeleton; the graph is ours.

**Motion matching is a later feature, gated on data rather than effort.** Published work uses
4.6 h (LAFAN) to 44 h (100STYLE) of capture. With a handful of clips it produces a *worse*
result than a blend tree, and the failure mode is concluding the technique is bad when the
dataset was. Public corpora are frequently non-commercial — check before building on one.

## Larger, not yet started

- **#566 — world cells.** Scenes become streamable content; entities transit between cells.
  Scene and cell are orthogonal axes. This is the piece planet-scale actually needs.
- **#614 — terrain LOD.** Research, with an honest verdict: dual contouring beats
  marching-cubes-plus-Transvoxel on an octree, but feeding octree nodes through the meshlet
  pipeline is **an unproven hypothesis**. Nobody found doing it. Measure the cost of
  clusterising one dirty node before any design commits.
- **Rendering backlog** — #441 PBR, #476/#477 shadows, #450 GI, #250 sky materials, #485
  clustered light culling, #484 HDR, #481 motion vectors and FSR. Technically unblocked, but
  **sequenced behind #392 on purpose**: they are the passes whose arrival decides whether the
  render graph is worth keeping, and adding them beside it forecloses the question.
- **#558** — shippable builds must exclude the editor. Security, not size.

---

## Deliberately not scheduled

- **Adopting Bevy wholesale.** Would save roughly two thirds of the codebase and cost the
  parts that are the point: the GPU-driven meshlet renderer, planet-scale streaming, and the
  editor — none of which Bevy provides. Settled in #605.
- **Making a dynamic body follow its parent.** No engine supports it; Godot has failed to
  for years. The supported answers are compound colliders (#615, done) and joints (#560).
