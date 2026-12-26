# Profiling

Where a frame actually goes (#785).

## It is not ours

The flamegraph, the timeline, the frame history, the scope statistics and
the file format are all [puffin](https://github.com/EmbarkStudios/puffin),
drawn by `puffin_egui` into the editor's own egui. GPU-side timing is
[wgpu-profiler](https://github.com/Wumpf/wgpu-profiler). The project's
dependency policy is to never implement what a maintained crate already
covers, and profilers are a solved problem.

What is ours is the panel's capture controls, the scopes, and the
decision about what a build may contain.

## The scope macro is `profiling::scope!`, never `puffin::` directly

[`profiling`](https://github.com/aclysma/profiling) is a facade: one macro
at the call site, and the backend is a cargo feature (puffin, tracy,
optick, superluminal). `wgpu-profiler` is built on the same facade.

⚠️ **With no backend feature enabled, `profiling::scope!` expands to
nothing.** That is what lets a shipped game contain no instrumentation at
all rather than instrumentation that is switched off — see #558 on what a
release build may carry.

| Build | Profiler | Channel |
|---|---|---|
| Editor, `--features profiling` | compiled in | in-panel |
| Game, `--features profiling` | compiled in | `puffin_http` over TCP |
| Release | **absent at compile time** | none |

A happy accident of the facade: **`wgpu` and `egui` already use
`profiling`**, so their internal scopes land in the same flamegraph
without a line of work.

## Recording is off until you ask

Opening the panel records nothing. Puffin's own default for
`are_scopes_on` is `false` and it is left that way; the **Record** button
is the only thing that turns it on.

🔴 There are two transport-looking controls in the panel and they do
different things:

| Control | What it does | Cost while it is like that |
|---|---|---|
| `⏺ Record` / `⏹ Stop` | starts and stops **recording** | stopped: one atomic load per scope |
| `▶` / `⏸` (puffin's own) | freezes the **view** on one frame | recording continues underneath |

**The flamegraph is not drawn while recording.** Drawing it was measured
at 10.97 ms of a 15.98 ms frame — the instrument was two thirds of the
measurement. Record, do the thing, stop, then read.

## Captures

`Save capture` writes a `.puffin` to `~/.local/share/kooch/captures/` —
outside the project, because a capture is a measurement of a session on a
machine and not an asset of the game. `Load capture` reads the newest one
back into the panel, so a capture is readable without installing the
standalone `puffin_viewer`.

`cargo run -p kooch_editor_core --features profiling --example read_capture -- <file>`
prints the same ranking in a terminal, which is what a capture pulled off
the handheld will need. Two flags for the two questions an average
cannot answer:

| flag | what it prints |
|---|---|
| *(none)* | the ranking, and the frame's GPU tree with self times |
| `--slowest` | the worst single frame, whole. A mean hides a stall by definition: one 700 ms frame in a thousand moves it by 0.7 ms. |
| `--split` | the fastest quarter of frames against the slowest, by self time, plus each frame against the GPU work that produced it. |
| `--requests` | who asked for the work: each GPU scope's `key=value` data (`GpuScopes::note`), its mean a frame, in the fastest and slowest quarter, and its max. A requester whose count climbs with the slow quarter is the one dropping the FPS. |
| `--over-time` | the capture in ten chronological buckets, and a warning when the last drifts more than 10 % from the first. |

`shadow pages` notes why a frame drew the pages it drew (#2020): `drawn` and `cached` pages, the stale
ones let go because nothing asked for them (`unasked`), those voided
by a moved caster of the `scene` or by a block of `terrain` that changed detail, the `pairs` of page and
meshlet drawn, the `tests` that found them, the `top` level by tests, and the pairs `lost` for want of room.

🔴 **`--split` is the one to reach for on a capture where the camera
moves**, because that capture holds two populations and a mean over both
describes neither. The `frame/GPU` ratio it prints is what separates *the
GPU is the wall* from *we are waiting for the GPU twice* — see the second
handheld capture below.

🔴 **`--over-time` is the one to reach for on a handheld**, and it exists
because of what the third capture below found: the same binary, the same
scene and a camera that never moves gets **46 % slower two minutes in**.
A median over that capture describes a machine that was never running.

### 🔴 A capture can be silently unreadable

A `FrameView` turns the scope ids inside a frame into names through a
collection it builds **as frames arrive**. Anything that replaces the view
— `Clear history`, `Load capture` — starts that collection empty, and the
frames that follow come back as `scope#ScopeId(67)`. The capture does not
look broken. It is simply useless.

`GlobalProfiler::emit_scope_snapshot()` asks for every known scope to be
re-sent, and it is called for the first two seconds of every recording.
Not once, and not for two frames, because:

```rust,ignore
let propagate_full_delta = std::mem::take(&mut self.propagate_all_scope_details);
...
Err(Error::Empty) => return,   // the frame had no scopes
```

puffin **takes** the flag before building the frame and returns early if
that frame came out empty — carrying the request away. The frame that
closes right after recording starts is exactly that empty frame. And a
scope only registers the first time it runs, so anything occasional
registers after a single snapshot has already gone out.

#### And a second cause, which is the one that kept biting

The snapshot above fixes *receiving* the names. **Saving them is a
separate problem**, and it is the one that produced
`scope#ScopeId(67)` in capture after capture:

```rust,ignore
// FrameView::write
write.write_all(b"PUF0")?;
for frame in self.all_uniq() { frame.write_into(None, write)?; }
```

`FrameView::write` **does not serialise the scope collection**. The names
reach a `.puffin` only by riding inside a frame that `all_uniq` still
yields — and a `FrameView` retains a frame through **two** independent
nets: the last `max_recent = 1000`, and the slowest `max_slow = 256`. The
frame carrying the names survives if it is in either.

🔴 **Which makes the failure intermittent, not a threshold**, and getting
that wrong costs a session. The first test written for it asserted the
names were lost past 1000 frames and *passed while proving the opposite*:
a synthetic capture's first frame is also its slowest, so the second net
kept it. Whether a real capture comes back readable depends on whether
its first frame happened to be slow — which is why 846 frames on
2026-08-16 were named and 1022 the same evening were not.

`write_capture` writes the view's whole scope collection into the first
frame of the file, so a name no longer depends on its carrier frame
surviving. The panel keeps puffin's bounded default (1000 recent + 256
slowest): an earlier fix kept every frame instead, and a connection left
open grew the editor's heap without limit (#1908). Closing the Profiler
panel also drops the connection. `capture_remote` still keeps every
frame, because `--seconds` bounds it.

⚠️ `read_capture` now says so out loud: a capture whose scopes are all
`scope#…` prints a warning naming this cause, instead of printing a
ranking of anonymous ids that looks like data.

## 🔴 The first handheld capture: the sky is 55 % of the frame

Two captures of the same game on the OneXFly, differing only in internal
resolution:

| scope | 640×360 | 1920×1080 | scales |
|---|---|---|---|
| frame (median) | **13.90 ms** | **71.64 ms** | 5.2× |
| `sky` | 6.11 | **39.60** | 6.5× |
| `raster + shade` | 3.70 | 27.83 | 7.5× |
| `shadows` | 0.98 | 1.28 | 1.3× |
| `blit` | 0.14 | 1.05 | 7.7× |
| `cull` | 0.046 | 0.042 | 1.0× |

Nine times the pixels, and everything that scales with them does: the
frame is fill-rate bound, and **the sky alone owns more than half of
it**. `shadows` and `cull` do not move — they are geometry — and
together they are under 1.4 ms. They are not the problem, and no amount
of optimising them would have shown up.

🔴 **Even at 640×360 the sky costs 6.11 ms of a 13.9 ms budget.** Nothing
won elsewhere fits that in. This is what #771 predicted from shader
arithmetic; it is now measured.

⚠️ One of the two captures came back as `scope#ScopeId(137)` — the
silently-unreadable case above. It was recovered by mapping ids against
the readable capture from the same binary, which works only because both
came from one session. Save a capture that has names.

## 🔴 The second handheld capture: a slow frame costs twice its GPU work

1165 frames of the same scene with the camera moving (#814). Split into
the fastest quarter and the slowest, by **self** time:

| scope path | fast | slow | delta |
|---|---|---|---|
| `Render > Surface::get_current_texture > vkAcquireNextImageKHR` | 11.14 ms | **72.71 ms** | +61.57 |
| `GPU > raster + shade` | 5.27 | **34.92** | +29.65 |
| `GPU > shadows` | 0.40 | 0.73 | +0.34 |
| `GPU > blit` | 0.31 | 0.50 | +0.19 |
| `GPU > cluster grid` | 0.075 | 0.167 | +0.09 |

The engine's own CPU work is under 1.5 ms of a 75 ms frame. Everything
else is the GPU, or waiting for it. But *how much* waiting is the
finding — each frame against the GPU work that produced it:

| decile | frame ms | GPU ms | frame/GPU |
|---|---|---|---|
| p20 | 13.88 | 5.35 | 2.60 |
| p50 | 30.71 | 26.63 | 1.15 |
| p60 | 35.41 | 33.64 | **1.05** |
| p80 | 72.54 | 35.64 | **2.04** |
| p90 | 85.48 | 39.94 | 2.14 |

**The same GPU work produces two different frames.** 33.5 ms of GPU
became a 34.7 ms frame 167 times and a 69.4 ms frame 80 times — the bad
outcome exactly double. The first explanation — two swapchain images
under FIFO, the compositor holding one — did **not** survive its own
measurement: a third image (`KOOCH_FRAME_LATENCY=3`) and leaving FIFO
both left the ratio where it was. What replaced it is in
[Frame Pacing](./frame-pacing.md#what-this-does-not-fix).

⚠️ **The tool that found this had been in the repo for weeks.** The first
reading of this capture used a hand-written script that summed scopes
without descending the nesting, so a parent and its children came out as
siblings, `vkAcquireNextImageKHR` never appeared, and 51 % of the frame
looked unattributed. `read_capture` walks the tree properly and named it
on the first run. Read the capture with the tool that models parents.

## 🔴 The third handheld capture: the machine gets 46 % slower in two minutes

The measurement that was supposed to answer *"is the profiler lying?"*
(#785) and answered something else instead.

**First, the profiler is not lying.** Three independent readings of the
same run agreed to within a frame:

| source | reading |
|---|---|
| `read_capture`, median frame | 27.80 ms = **36.0 fps** |
| mangoapp's overlay, read off the screen | **34–39 fps** |
| 1022 frames over 30 s of wall clock | **34.1 fps** |

⚠️ **What disagreed was gamescope, and it was not measuring the game.**
`stats.pipe` reports `fps=144.02`, which is the panel's refresh rate, not
the application's: that counter increments **once per composition**, and
the compositor composites whether or not the game produced a new frame.
The `focus=steam` field does not discriminate either. Use **mangoapp** as
the outside witness; it is an in-process Vulkan layer and counts presents.

**Then the finding nobody was looking for.** Same binary, same scene, a
camera that never moves, 8435 frames — read with `--over-time`:

| bucket | frame ms | power | clock |
|---|---|---|---|
| 1 (first ~40 s) | **27.8** | 12 W | ~1150 MHz |
| 3–10 (from ~2 min) | **40.4 – 41.1** | 10 W | ~850 MHz |

Nothing accumulates: RSS and VRAM are flat across the whole capture, and
the GPU tree keeps the same shape — every pass grows by the same factor.
The device simply leaves its boost state and settles, and **the settled
number is the real one**: 40.7 ms, not 27.8.

🔴 **Warm the handheld for two minutes before capturing.** A capture
taken cold reports a machine that only exists for forty seconds, and
every budget judged against it is off by nearly half. The 13.9 ms target
is 2.9× under 40.7, not 2× under 27.8.

## Reading the numbers

🔴 **The Table view is flat, and it opens sorted by call count.** That
is why a capture of a 70 ms frame can look like it is made of
`BindGroup::drop`: 56 calls of 0.1 µs sort above one pass of 40 ms. It
aggregates by function across the whole frame and does not model
parents — its own text says it is for finding *functions that are called
a lot*. For "what is inside what", use the **Flamegraph**, which is the
tree, or `read_capture`, which prints the same tree in a terminal.
`puffin_egui` has those two views and no third one.

⚠️ **A scope lives to the end of its block.** Declared mid-function
without braces, `profiling::scope!` swallows everything after it:
`upload instances` reported 1.900 ms of which 0.031 was the upload, with
the whole render path nested underneath, and `raster + shade (fused)`
was billed for `Queue::submit`. Both are braced now. A flat table cannot
show this — the self-time column in the tree is what makes it obvious.

- **Self time** excludes children. A parent can last 5 ms with 0.1 ms of
  self time; sort by self time for "what costs", read the flamegraph for
  "who is responsible".
- The table's headers sort. It opens sorted by call count, which is the
  least useful column.
- **`Surface::get_current_texture` being the largest entry is not a
  problem** — it is the wait for the compositor. The first release
  capture had it at 2.7 ms of a 4.9 ms frame, with the whole engine
  rendering a viewport in 0.69 ms.
- ⚠️ **`frame` appears twice per editor frame**: the View and Game panels
  each render the scene, with their own cull and shadow passes.

## The VRAM figure is a sum, not a counter

`EngineVramTracker` holds one number and `publish` overwrites it. Once a frame,
`publish_gpu_stats` asks the owners what they hold and stores the total:

| Owner | `device_bytes()` covers |
|---|---|
| `MeshletRenderStage` | every view's attachments, Hi-Z pyramids (live and retired), that view's cull buffers, the scene's instance mirror, the mesh pool's six buffers and the terrain's payload (#2078), the classic shadow atlas and cube array, the page table, and the page atlas |
| `MaterialPipeline` | every uploaded texture with its mips, the three fallbacks, and the pool's two buffers |
| `TargetPool` | whatever plugin passes allocated through it |

Each is the buffers' and textures' **own** sizes, not the data in them: a pool
carries growth slack and never shrinks, so what it was asked to store is not
what it took.

🔴 **It used to be `add` / `sub`, called from nine places.** Any site that
reported a growth and forgot the matching shrink could only push the figure up,
and any allocation nobody remembered to report was invisible. Both happened: the
mesh pool reported CPU bytes through `add(saturating_sub(..))` so it never came
down, and the virtual shadow atlas — **128 MiB at the defaults**, more than
everything else combined — was never reported at all, for as long as it existed.

Asking the owners is the only arrangement where forgetting is impossible. When
you add a buffer to a subsystem, put it in that subsystem's `device_bytes()`;
there is nowhere else to put it.

⚠️ **`Vbuf64Stage` does not answer yet.** Its twelve sub-passes own their own
targets — TAA's history pairs, three upscalers, the half-rate buffers — and none
of them has a `device_bytes()`. That share is still missing from the figure.

## Profiling the game, which is the point of all of this

Everything above measures the editor: this machine, plugged in, drawing a
viewport. The number the graphics roadmap is judged against is a frame of
a **game on the OneXFly at 10 W**, and no measurement taken here produces
it.

```sh
cargo build --release --features profiling
```

The binary opens `0.0.0.0:8585` and streams every frame to whoever
connects. Nothing else to write: `DefaultPlugins` carries
`ProfilingPlugin` whenever the feature is on, so a game becomes
profilable without its `main.rs` changing.

Then, in the editor's **Profiler** panel, switch the source from *This
editor* to **A running game**, type the handheld's address and press
Connect. The address is remembered in `editor_config.ron`, because it is
a home-network address that is needed every session and wrong in a way
that looks like the profiler being broken.

`puffin_viewer --url 192.168.0.36:8585` reads the same socket, if a
second application is preferable to a panel.

### Capturing without a person watching the clock

```sh
cargo run -p kooch_editor_core --features profiling \
  --example capture_remote -- 192.168.0.36:8585 out.puffin --seconds 300
```

The panel can do this, but it needs somebody watching for the right
moment to press **Save**. That is fine for one capture and bad for what
captures are actually for: **an A/B needs two runs of the same route**,
and a click at the wrong moment silently makes them incomparable. This
records a fixed window, keeps every frame, and writes the file.

It writes and does not analyse, deliberately. A scratchpad script that
summed scopes without descending the tree once produced an issue built
on a false premise; reading is left to the tool that models parents.

- 🔴 **`0.0.0.0`, not `127.0.0.1`.** Bound to loopback the game is
  reachable only from the handheld, which is the one machine that will
  not be running the viewer. The symptom is a connection that times out
  with nothing logged on either side.
- `KOOCH_PROFILER_ADDR=0.0.0.0:9000` moves it without a recompile, for
  when a build left running on the device is still holding the port.
- Recording is **on from the first frame** here, unlike the editor panel.
  Nobody is going to press Record on a handheld over SSH.
- A port that will not open logs an error and the game keeps running.
  Killing the process someone wanted to measure is the worse answer.
- 🟢 The scope-name problem above does **not** apply to a *late viewer*:
  the server keeps its own `ScopeCollection` and re-sends all of it to
  every client that connects, so one attached an hour in still gets
  names.
- 🔴 It does apply to a **late server**. `scope_delta` is a delta:
  `new_frame` fills it from `new_scopes` and drains that list, so a
  server created after a scope first ran never learns its name and the
  viewer draws `scope#ScopeId(67)` forever. `ProfilingPlugin` runs
  before the first frame, and asks for a snapshot anyway so the
  guarantee does not depend on where it sits in the plugin list.

### One frame boundary, and where it lives

Puffin builds a frame out of the scopes that closed between two
`new_frame` calls. Two boundaries in a frame produce a flamegraph of
half-frames; none produces a single frame that grows forever and never
renders.

The boundary is a system in `Stage::Last`, and it is a *stage* rather
than a line in the loop because there are **two** loops:
`kooch_core::runner::default_runner` for a headless app and
`kooch_window`'s winit loop for a windowed one. A stage runs under both.

⚠️ The editor marks its own boundary, in
`kooch_editor_core/src/systems/render/ui.rs`. The editor does not add
`ProfilingPlugin`; if it ever does, that call goes away in the same
commit or the flamegraph becomes half-frames.

### Stages are named per stage on purpose

`Schedule::run_pre_physics` and friends expand `run_staged!` once per
stage instead of looping over an array. Puffin caches a scope's id in a
`static` belonging to the **call site** and registers it under the first
name that site ever sees — one scope inside `run_stage` would file every
stage of every frame under `Startup`.

### Two things the remote view does backwards, on purpose

- **The flamegraph is drawn while frames arrive.** The local view hides
  it while recording because drawing it cost 10.97 ms of a 15.98 ms
  frame. That cost lands on the machine drawing it, and the frames being
  measured are produced on the other one — the observer is finally
  outside the experiment.
- **Clear reconnects** instead of emptying the view. The collection that
  turns scope ids back into names belongs to the process that recorded
  them, which is on the handheld; there is no `emit_scope_snapshot` to
  call from this side. Reconnecting resets the view *and* makes the
  server re-send every name.

## GPU scopes — the half a CPU profiler cannot see

On the OneXFly the frame is **GPU-bound at 96 %** and the engine's CPU
work is ~2 ms of it. Every CPU scope in this document can say the frame
is slow; none of them can say which pass spends it. `GpuScopes`
(`kooch_core/src/gpu/profiler/`) wraps `wgpu-profiler` to answer that,
and reports the results into puffin so they appear as a **`GPU` thread**
beside the CPU rows rather than in a second tool.

The passes it names, in the order they are recorded:

| Scope | Encoder | What it covers |
|---|---|---|
| `shadows` | meshlet stage | four cascade culls + rasters, plus a cube face per point light |
| `cluster grid` | meshlet stage | the froxel light index — four passes, two of them draws |
| `cull` | meshlet stage | the scene-wide meshlet cull dispatch |
| `raster + shade` | meshlet stage | the fused R64 pass, and the parent of the five below |
| ├ `motion vectors` | meshlet stage | previous clip position per pixel, from the unjittered camera |
| ├ `shade: compute` / `(half rate)` / `shade: fragment` | meshlet stage | **the label names the path that ran**, so a capture answers "which one produced this" without trusting a log line |
| ├ `shade: upsample` | meshlet stage | a *sibling* of the shading, not a child: the question is whether what half rate saves survives what putting it back on screen costs, and that is two numbers a capture can subtract |
| ├ `taa` | meshlet stage | the temporal resolve, when it is on |
| └ `tonemap` | meshlet stage | HDR radiance to a display-referred image |
| `sky` | game encoder | the raymarch #771 accuses |
| `blit` | game encoder | the stage's colour composited over the sky |

On the R32 path the middle rows are `cull + raster A`, `hi-z build`,
`cull + raster B` and `shade` instead.

Turned on by the same `--features profiling` as everything else. A build
without it carries a `GpuScopes` whose every method compiles to nothing,
so the render code has one shape rather than a `cfg` at each pass.

### The API is `begin` / `end`, and both halves live on one encoder

`wgpu_profiler::Scope` borrows the encoder for the scope's lifetime,
which leaves the code being measured with no encoder to record into.
`begin` returns a query and hands the encoder straight back.

🔴 **A scope must close on the encoder that opened it.** It pushes a
debug group, and wgpu rejects the encoder outright at `finish()` —
*"A debug group was not popped before the encoder was finished"*. A
profiling build would panic where a release build runs.

🔴 **Nesting is by declared parent, not by call order.** A scope opened
while another is open is *not* its child; `begin_child` is. Left to
`begin`, a pass and the pass containing it come back as siblings and
their times read as additive.

### 🔴 The bridge reports only while something is recording

`puffin_bridge::report` hands each finished GPU frame to
`GlobalProfiler::report_user_scopes`, which **appends** to puffin's current
frame. The only thing that empties it is `GlobalProfiler::new_frame`, and the
editor calls that only while recording.

Until #1592 the bridge reported regardless, so with the profiler idle — the
normal state — every GPU frame of the session piled into one buffer nobody took:
62 MiB and climbing, faster the more the editor redrew. It is gated on
`puffin::are_scopes_on()` now, the gate puffin's own `profile_scope!` has always
had; the bridge had stepped round it by calling `GlobalProfiler` directly.

Anything else that feeds `GlobalProfiler` by hand needs the same gate. The HUD's
GPU time is computed from the results before the bridge, so it does not depend
on recording.

### The GPU clock is not puffin's clock

A GPU timestamp's absolute value is undefined — `wgpu-profiler` says so
in as many words. Reported raw, the GPU track lands an arbitrary distance
from the CPU track and the viewer draws a frame stretched across the gap
with both ends too small to read. `puffin_bridge` translates each batch
so it **ends at now**.

⚠️ **Durations and nesting are exact; the position on the axis is not.**
The results belong to a frame a few submits back, and wgpu exposes no
calibrated timestamp to correlate the two clocks with. Read a GPU row for
how long a pass took, never for what a CPU row was doing at that instant.

### 🔴 `wgpu-profiler`'s own puffin feature cannot be used here

It depends on puffin ^0.19.1, and this workspace patches puffin to 0.20.
Enabling it yields either an unresolvable lock or the two-`GlobalProfiler`
failure described at the bottom of this page. `puffin_bridge.rs` is its
`src/puffin.rs` adapted — 45 lines against API that is identical between
the two versions — and `wgpu-profiler` is taken with
`default-features = false`.

⚠️ `TIMESTAMP_QUERY` is **three** separate wgpu features. Scopes on an
encoder need `TIMESTAMP_QUERY_INSIDE_ENCODERS` specifically;
`gpu/features.rs` requests all three, conditionally, and an adapter
missing them yields scopes that measure nothing instead of a failed
submit.

### In the editor, too

The editor builds its own render stage rather than going through
`RenderPlugin`, so it inserts its own `GpuScopes` at startup and closes
the frame in `present_editor_frame`. What it adds beyond the game's
scopes:

- **`editor ui`** — what egui costs on the GPU, kept apart from the
  viewport passes. "Why is the editor slow" and "how expensive is my
  scene" are different questions and now have different rows.
- **`shader <guid>`**, one per material inside the shading pass (#1159): on the fragment path around
  each material's render pass, on the compute path inside the pass around its dispatch
  (`GpuScopes::begin_in`). `GpuScopes::totals` sums them by label, so a shader's row is every
  material using it; the Profiler's **Shaders (GPU)** table and the Shader Graph header read that.
  Remotely the same table is rebuilt from the received puffin frame (`shader_costs_in`), walking
  nested scopes recursively — a `puffin::Reader` only walks one level of siblings.
- ⚠️ **`sky`, `cull` and `raster + shade` appear twice per frame** — the
  View and Game viewports each render the scene, the same way the CPU
  scope `frame` does.

⚠️ It still measures a desktop viewport, plugged in. The budget is a
frame on the handheld, and only a game build produces that.

## What is not built yet

Scopes finer than a pass used to be listed here. They exist now — the
five children of `raster + shade` in the table above — and the answer
they gave is that the shading is the cost: on the settled handheld,
`shade: compute (half rate)` is 14.9 ms of a 28.1 ms `raster + shade`,
with the raster itself in the 4.4 ms the parent keeps as self time.

What is still missing:

- **Scopes inside a shading dispatch.** Which *part* of the BRDF
  evaluation costs — the light loop, the shadow samples, the contact
  shadow march — is not something a pass timer can separate. That is a
  debug view's job (`LightsPerPixel`) or a shader permutation's, not a
  scope's.

## ⚠️ Four dependencies come from git, temporarily

`puffin`, `puffin_egui`, `puffin_http` and `profiling` are patched to git
revisions. Their released versions are one migration behind: `puffin_egui`
0.30.0 pins egui 0.33 against this workspace's 0.35, and `profiling`
1.0.17 pins puffin 0.19 against the panel's 0.20.

Two egui versions make the panel's `Ui` a different type from ours. Two
puffins are worse: **two separate `GlobalProfiler`s**, every scope
recording into one and the panel reading the other, and the symptom is an
empty flamegraph with nothing to blame.

They are `[patch.crates-io]` rather than plain git dependencies so the
whole graph resolves to one copy, and pinned by `rev` rather than branch.
**Remove the section when the releases land.**

## Draws and dispatches (#2174)

The Game view's card and the Performance panel show **Draws** and **Dispatches**: what this process
recorded last frame, counted at each call through `kooch_core::gpu::count` (`CountedRender`,
`CountedCompute`). The raw `wgpu` calls are banned in `clippy.toml`, so a new pass cannot skip the
count. An indirect draw or dispatch counts once, because the GPU decides its size. egui's own paint
is not counted. The figure used to be a constant 7.
