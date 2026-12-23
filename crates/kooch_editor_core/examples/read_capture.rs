//! Reads a `.puffin` capture and prints where the time went (#785).

use std::collections::HashMap;

/// One node of the merged call tree: a scope, wherever it appeared at
/// this position under this parent, summed across the capture.
#[derive(Default)]
struct Node {
    /// Nanoseconds spent inside this scope, children included.
    total_ns: i64,
    /// How many times it was entered across the whole capture.
    calls: usize,
    children: HashMap<String, Node>,
}

impl Node {
    /// Nanoseconds this scope spent that no child accounts for.
    fn self_ns(&self) -> i64 {
        self.total_ns - self.children.values().map(|c| c.total_ns).sum::<i64>()
    }
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("pass a .puffin path");
    let mut file = std::io::BufReader::new(std::fs::File::open(&path)?);
    let view = puffin::FrameView::read(&mut file)?;

    let frames: Vec<_> = view.all_uniq().cloned().collect();
    println!("{} frames", frames.len());

    // The slowest frame, on its own. An average hides a stall by
    // definition: one frame of 700 ms across a thousand moves the mean
    // by 0.7 ms and the median by nothing at all.
    if std::env::args().any(|a| a == "--slowest")
        && let Some(worst) = frames.iter().max_by_key(|f| f.duration_ns())
    {
        let unpacked = worst.unpacked()?;
        println!(
            "\n── slowest frame: {:.2} ms ──",
            unpacked.duration_ns() as f64 / 1e6
        );
        let mut root = Node::default();
        let mut ignored = HashMap::new();
        for (thread, stream_info) in unpacked.thread_streams.iter() {
            let stream = &stream_info.stream;
            let node = root.children.entry(thread.name.clone()).or_default();
            if let Ok(scopes) = puffin::Reader::from_start(stream).read_top_scopes() {
                absorb(&view, stream, &scopes, node, &mut ignored);
            }
        }
        print_children(&root, 1.0, 0);
    }

    let mut durations: Vec<f64> = Vec::new();
    // Total nanoseconds per scope name, and how many times it ran.
    let mut totals: HashMap<String, (i64, usize)> = HashMap::new();
    // The same, kept per thread and per position in the call tree.
    let mut roots: HashMap<String, Node> = HashMap::new();

    for frame in &frames {
        let unpacked = frame.unpacked()?;
        durations.push(unpacked.duration_ns() as f64 / 1e6);
        for (thread, stream_info) in unpacked.thread_streams.iter() {
            let stream = &stream_info.stream;
            // A thread of its own in the tree: the `GPU` rows are not nested under the CPU scope
            // that recorded them, and printing them as if they were would be a lie about which one
            // contains which.
            let root = roots.entry(thread.name.clone()).or_default();
            let Ok(scopes) = puffin::Reader::from_start(stream).read_top_scopes() else {
                continue;
            };
            absorb(&view, stream, &scopes, root, &mut totals);
            root.calls = root.calls.max(1);
        }
    }

    durations.sort_by(|a, b| a.total_cmp(b));
    let median = durations.get(durations.len() / 2).copied().unwrap_or(0.0);
    let p99 = durations
        .get(durations.len() * 99 / 100)
        .copied()
        .unwrap_or(0.0);
    println!(
        "frame ms: median {median:.2}  p99 {p99:.2}  max {:.2}",
        durations.last().copied().unwrap_or(0.0)
    );

    let frame_count = frames.len().max(1) as f64;

    // 🔴 A capture can be unreadable without being invalid, and every number below is still correct
    // when it is — which is the trap. The names are what makes them mean something, and a file that
    // lost them prints `scope#ScopeId(81)` in a well-formed table that invites being read anyway.
    let nameless = totals
        .keys()
        .filter(|name| name.starts_with("scope#ScopeId("))
        .count();
    if nameless > 0 {
        println!(
            "\n🔴 {nameless} of {} scopes have no name. This capture is readable only by \
             guessing at magnitudes.",
            totals.len()
        );
        println!(
            "   Cause: the names ride in the `scope_delta` of the first frame received, and a \
             `FrameView` keeps only its last 1000 frames plus its 256 slowest ({} frames \
             here). Once the carrier falls out of both, the names are gone from the file.",
            frames.len()
        );
        println!(
            "   Fix: recapture with a `capture_remote` built after #1908; it writes with \
             `write_capture`, which stores every name in the first frame."
        );
    }

    println!("\n── tree (ms/frame, self time in brackets) ──");
    let mut threads: Vec<_> = roots.into_iter().collect();
    // Heaviest thread first: on a GPU-bound frame that is the one to
    // read, and it is not always the main thread.
    threads.sort_by_key(|(_, node)| -node.children.values().map(|c| c.total_ns).sum::<i64>());
    for (thread, node) in threads {
        println!("\n[{thread}]");
        print_children(&node, frame_count, 1);
    }

    if std::env::args().any(|a| a == "--over-time") {
        over_time(&samples(&view, &frames)?);
    }

    if std::env::args().any(|a| a == "--pacing") {
        pacing(&samples(&view, &frames)?);
    }

    if std::env::args().any(|a| a == "--split") {
        split(&view, &frames)?;
    }

    if std::env::args().any(|a| a == "--requests") {
        requests(&view, &frames)?;
    }

    let mut ranked: Vec<_> = totals.into_iter().collect();
    ranked.sort_by_key(|(_, (ns, _))| -*ns);
    println!("\n── flat, by total cost ──");
    println!("{:<44} {:>9} {:>9}", "scope", "ms/frame", "calls/f");
    for (name, (ns, calls)) in ranked.into_iter().take(25) {
        println!(
            "{:<44} {:>9.3} {:>9.1}",
            name,
            ns as f64 / 1e6 / frame_count,
            calls as f64 / frame_count,
        );
    }
    Ok(())
}

/// One frame reduced to what a comparison needs.
struct Sample {
    ms: f64,
    /// Everything the `GPU` thread reported for this frame.
    gpu_ms: f64,
    /// Self time per scope *path*, so a `blit` on the GPU thread is
    /// never added to a `blit` on the CPU.
    self_ms: HashMap<String, f64>,
}

/// Reduces every frame in the capture to a [`Sample`], in capture order.
fn samples(
    view: &puffin::FrameView,
    frames: &[std::sync::Arc<puffin::FrameData>],
) -> anyhow::Result<Vec<Sample>> {
    let mut samples: Vec<Sample> = Vec::with_capacity(frames.len());
    for frame in frames {
        let unpacked = frame.unpacked()?;
        let mut self_ms = HashMap::new();
        let mut gpu_ms = 0.0;
        for (thread, stream_info) in unpacked.thread_streams.iter() {
            let stream = &stream_info.stream;
            let mut node = Node::default();
            let mut ignored = HashMap::new();
            let Ok(scopes) = puffin::Reader::from_start(stream).read_top_scopes() else {
                continue;
            };
            absorb(view, stream, &scopes, &mut node, &mut ignored);
            if thread.name == "GPU" {
                gpu_ms = node.children.values().map(|c| c.total_ns).sum::<i64>() as f64 / 1e6;
            }
            flatten(&node, &thread.name, &mut self_ms);
        }
        samples.push(Sample {
            ms: unpacked.duration_ns() as f64 / 1e6,
            gpu_ms,
            self_ms,
        });
    }
    Ok(samples)
}

/// How evenly frames arrive: their histogram, then the late ones against the rest (#2147). A late
/// frame whose GPU time matches the others was held at the swapchain, not by its work.
fn pacing(samples: &[Sample]) {
    let acquire = |s: &Sample| -> f64 {
        s.self_ms
            .iter()
            .filter(|(path, _)| path.contains("vkAcquireNextImageKHR"))
            .map(|(_, ms)| ms)
            .sum()
    };
    let mut sorted: Vec<f64> = samples.iter().map(|s| s.ms).collect();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    println!("\n── pacing (median {median:.2} ms) ──");
    for low in (0..60).step_by(2) {
        let range = f64::from(low)..f64::from(low + 2);
        let count = samples.iter().filter(|s| range.contains(&s.ms)).count();
        if count > 0 {
            println!("{low:>4} ms {count:>5}");
        }
    }
    let late = |s: &Sample| s.ms > median * 1.4;
    println!(
        "{:>7} {:>6} {:>9} {:>8} {:>9} {:>9}",
        "", "frames", "frame ms", "GPU ms", "acquire", "the rest"
    );
    for (name, want) in [("on time", false), ("late", true)] {
        let set: Vec<&Sample> = samples.iter().filter(|s| late(s) == want).collect();
        let mean = |f: &dyn Fn(&Sample) -> f64| {
            set.iter().map(|s| f(s)).sum::<f64>() / set.len().max(1) as f64
        };
        let (ms, wait) = (mean(&|s| s.ms), mean(&acquire));
        println!(
            "{name:>7} {:>6} {ms:>9.2} {:>8.2} {wait:>9.2} {:>9.2}",
            set.len(),
            mean(&|s| s.gpu_ms),
            ms - wait
        );
    }
    let at: Vec<usize> = (0..samples.len()).filter(|&i| late(&samples[i])).collect();
    let mut gaps: HashMap<usize, usize> = HashMap::new();
    for pair in at.windows(2) {
        *gaps.entry(pair[1] - pair[0]).or_default() += 1;
    }
    let mut gaps: Vec<_> = gaps.into_iter().collect();
    gaps.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    gaps.truncate(6);
    println!("  frames from one late frame to the next, (gap, times): {gaps:?}");
}

/// Walks the capture in order and reports whether it is getting slower.
fn over_time(samples: &[Sample]) {
    const BUCKETS: usize = 10;
    if samples.len() < BUCKETS * 2 {
        println!("\n── over time ──\n  too few frames to bucket");
        return;
    }

    println!("\n── over time (capture order, {BUCKETS} equal buckets) ──");
    println!(
        "{:>7} {:>10} {:>10} {:>10}",
        "bucket", "frame ms", "GPU ms", "frame/GPU"
    );

    let size = samples.len() / BUCKETS;
    let median = |values: &mut Vec<f64>| -> f64 {
        values.sort_by(|a, b| a.total_cmp(b));
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    };

    let mut first = 0.0;
    let mut last = 0.0;
    for bucket in 0..BUCKETS {
        let slice = &samples[bucket * size..(bucket + 1) * size];
        let frame = median(&mut slice.iter().map(|s| s.ms).collect());
        let gpu = median(&mut slice.iter().map(|s| s.gpu_ms).collect());
        let ratio = if gpu > 0.0 { frame / gpu } else { f64::NAN };
        println!("{:>7} {frame:>10.2} {gpu:>10.2} {ratio:>10.2}", bucket + 1);
        if bucket == 0 {
            first = frame;
        }
        last = frame;
    }

    // A median per bucket already rejects one-off stalls, so a change between the ends is a change
    // in the typical frame. 10 % is the line: below it this is run-to-run noise on a power-limited
    // handheld, above it the capture did not measure one steady state.
    let change = (last - first) / first * 100.0;
    if change.abs() >= 10.0 {
        let direction = if change > 0.0 { "SLOWER" } else { "faster" };
        println!(
            "\n  ⚠️  the capture got {direction} as it ran: {first:.2} → {last:.2} ms \
             ({change:+.0} %). Averages over the whole file describe neither end, and a \
             monotonic drift is a different bug from a scattered stall."
        );
    } else {
        println!("\n  🟢 steady across the capture ({first:.2} → {last:.2} ms, {change:+.0} %).");
    }
}

/// Compares the fastest quarter of frames against the slowest.
fn split(
    view: &puffin::FrameView,
    frames: &[std::sync::Arc<puffin::FrameData>],
) -> anyhow::Result<()> {
    let mut samples = samples(view, frames)?;
    // 🔴 Before any per-frame comparison, ask whether the two series are even aligned.
    report_lag(&samples);

    samples.sort_by(|a, b| a.ms.total_cmp(&b.ms));

    let quarter = (samples.len() / 4).max(1);
    let fast = &samples[..quarter];
    let slow = &samples[samples.len() - quarter..];
    let mean = |group: &[Sample], path: &str| -> f64 {
        group
            .iter()
            .filter_map(|s| s.self_ms.get(path))
            .sum::<f64>()
            / group.len() as f64
    };

    let paths: std::collections::BTreeSet<&String> =
        samples.iter().flat_map(|s| s.self_ms.keys()).collect();
    let mut rows: Vec<(f64, String)> = Vec::new();
    for path in paths {
        let (f, s) = (mean(fast, path), mean(slow, path));
        if (s - f).abs() < 0.05 {
            continue;
        }
        rows.push((s - f, format!("{f:>9.3} {s:>9.3} {:>+9.3}   {path}", s - f)));
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));

    let group_mean =
        |group: &[Sample]| group.iter().map(|s| s.ms).sum::<f64>() / group.len() as f64;
    println!(
        "\n── fastest {quarter} frames ({:.2} ms) vs slowest {quarter} ({:.2} ms), by self time ──",
        group_mean(fast),
        group_mean(slow),
    );
    println!("{:>9} {:>9} {:>9}   scope path", "fast", "slow", "delta");
    for (_, row) in rows.iter().take(20) {
        println!("{row}");
    }

    // 🔴 The ratio is the finding, not the frame time. A frame that costs what its GPU work costs is
    // GPU-bound and honest; one that costs twice it is waiting for the GPU twice, which is a
    // swapchain problem wearing a shading problem's clothes (#814).
    println!("\n── frame against the GPU work that produced it ──");
    println!(
        "{:>9} {:>9} {:>10}   decile",
        "frame ms", "GPU ms", "frame/GPU"
    );
    for decile in 0..10 {
        let lo = samples.len() * decile / 10;
        let hi = (samples.len() * (decile + 1) / 10).max(lo + 1);
        let group = &samples[lo..hi];
        let frame = group_mean(group);
        let gpu = group.iter().map(|s| s.gpu_ms).sum::<f64>() / group.len() as f64;
        println!(
            "{frame:>9.2} {gpu:>9.2} {:>10.2}   p{}",
            frame / gpu.max(0.001),
            decile * 10
        );
    }
    Ok(())
}

/// Prints how well GPU work predicts frame time at each offset, in capture order.
fn report_lag(samples: &[Sample]) {
    let correlate = |lag: usize| -> f64 {
        if samples.len() <= lag + 2 {
            return f64::NAN;
        }
        let pairs: Vec<(f64, f64)> = (lag..samples.len())
            .map(|i| (samples[i - lag].gpu_ms, samples[i].ms))
            .collect();
        let n = pairs.len() as f64;
        let (mean_gpu, mean_frame) = (
            pairs.iter().map(|p| p.0).sum::<f64>() / n,
            pairs.iter().map(|p| p.1).sum::<f64>() / n,
        );
        let (mut cov, mut var_gpu, mut var_frame) = (0.0, 0.0, 0.0);
        for (gpu, frame) in &pairs {
            let (dg, df) = (gpu - mean_gpu, frame - mean_frame);
            cov += dg * df;
            var_gpu += dg * dg;
            var_frame += df * df;
        }
        cov / (var_gpu * var_frame).sqrt()
    };

    let scores: Vec<(usize, f64)> = (0..=4).map(|lag| (lag, correlate(lag))).collect();
    println!("\n── is the GPU series aligned with the frame series? ──");
    for (lag, r) in &scores {
        println!("  GPU of frame n against frame n+{lag}:  r = {r:.3}");
    }
    let best = scores
        .iter()
        .filter(|(_, r)| r.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let zero = scores
        .first()
        .map(|(_, r)| *r)
        .filter(|r| r.is_finite())
        .unwrap_or(0.0);

    // 🔴 An argmax over five numbers always returns one, whether or not any of them means anything.
    const REAL: f64 = 0.3;
    const BETTER: f64 = 0.1;
    match best {
        Some((lag, r)) if *lag != 0 && *r >= REAL && *r - zero >= BETTER => {
            println!(
                "  ⚠️  strongest at +{lag} (r = {r:.3}): the GPU results are filed {lag} \
                 frame(s) late, and a per-frame ratio below pairs a frame with another \
                 frame's work."
            );
        }
        Some((_, r)) if r.is_finite() && *r < REAL && zero < REAL => {
            // Not a defect of the alignment: a finding about the frame.
            println!(
                "  🟢 no lag worth calling one (best r = {r:.3}, below {REAL:.1}). Note what \
                 this also says: frame-to-frame variation is NOT explained by GPU work, so \
                 whatever moves the slow frames is somewhere else."
            );
        }
        _ => {}
    }
}

/// Flattens a tree into self time keyed by full path.
fn flatten(node: &Node, path: &str, out: &mut HashMap<String, f64>) {
    for (name, child) in &node.children {
        let path = format!("{path} > {name}");
        *out.entry(path.clone()).or_default() += child.self_ns() as f64 / 1e6;
        flatten(child, &path, out);
    }
}

/// Walks one scope level, merging it into `parent` and into the flat
/// totals, then recurses into each scope's children.
fn absorb(
    view: &puffin::FrameView,
    stream: &puffin::Stream,
    scopes: &[puffin::Scope<'_>],
    parent: &mut Node,
    totals: &mut HashMap<String, (i64, usize)>,
) {
    for scope in scopes {
        let name = view
            .scope_collection()
            .fetch_by_id(&scope.id)
            .map(|d| d.name().to_string())
            .unwrap_or_else(|| format!("scope#{:?}", scope.id));

        let flat = totals.entry(name.clone()).or_insert((0, 0));
        flat.0 += scope.record.duration_ns;
        flat.1 += 1;

        let node = parent.children.entry(name).or_default();
        node.total_ns += scope.record.duration_ns;
        node.calls += 1;

        let Ok(reader) = puffin::Reader::with_offset(stream, scope.child_begin_position) else {
            continue;
        };
        // The reader stops at this scope's own SCOPE_END, so iterating
        // it yields exactly the direct children.
        let children: Vec<_> = reader.flatten().collect();
        absorb(view, stream, &children, node, totals);
    }
}

/// Prints a node's children, heaviest first.
fn print_children(node: &Node, frames: f64, depth: usize) {
    let mut children: Vec<_> = node.children.values().zip(node.children.keys()).collect();
    children.sort_by_key(|(child, _)| -child.total_ns);

    let frame_ns_1pct = children
        .iter()
        .map(|(c, _)| c.total_ns)
        .max()
        .unwrap_or(0)
        .max(1)
        / 100;

    let mut folded = (0i64, 0usize);
    for (child, name) in &children {
        if child.total_ns < frame_ns_1pct && depth > 1 {
            folded.0 += child.total_ns;
            folded.1 += 1;
            continue;
        }
        let indent = "  ".repeat(depth);
        println!(
            "{indent}{:<40} {:>8.3} [{:>7.3}] ×{:.1}",
            name,
            child.total_ns as f64 / 1e6 / frames,
            child.self_ns() as f64 / 1e6 / frames,
            child.calls as f64 / frames,
        );
        print_children(child, frames, depth + 1);
    }
    if folded.1 > 0 {
        let indent = "  ".repeat(depth);
        println!(
            "{indent}{:<40} {:>8.3}",
            format!("… {} smaller scopes", folded.1),
            folded.0 as f64 / 1e6 / frames,
        );
    }
}

/// Each frame's requester counts (`key=value` in a scope's data, #2176), against its time.
fn requests(
    view: &puffin::FrameView,
    frames: &[std::sync::Arc<puffin::FrameData>],
) -> anyhow::Result<()> {
    let mut rows: Vec<(f64, HashMap<String, f64>)> = Vec::new();
    for frame in frames {
        let unpacked = frame.unpacked()?;
        let mut counts = HashMap::new();
        for stream_info in unpacked.thread_streams.values() {
            let stream = &stream_info.stream;
            if let Ok(scopes) = puffin::Reader::from_start(stream).read_top_scopes() {
                collect_requests(view, stream, &scopes, &mut counts);
            }
        }
        rows.push((unpacked.duration_ns() as f64 / 1e6, counts));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let quarter = (rows.len() / 4).max(1);
    let keys: std::collections::BTreeSet<&String> = rows.iter().flat_map(|r| r.1.keys()).collect();
    let mean = |group: &[(f64, HashMap<String, f64>)], key: &str| {
        group.iter().filter_map(|r| r.1.get(key)).sum::<f64>() / group.len().max(1) as f64
    };
    println!("\n── requests a frame: all, fastest quarter, slowest quarter ──");
    println!(
        "{:>11} {:>11} {:>11} {:>11}   scope.requester",
        "mean", "fast", "slow", "max"
    );
    for key in keys {
        let max = rows
            .iter()
            .filter_map(|r| r.1.get(key))
            .fold(0.0f64, |m, v| m.max(*v));
        println!(
            "{:>11.0} {:>11.0} {:>11.0} {:>11.0}   {key}",
            mean(&rows, key),
            mean(&rows[..quarter], key),
            mean(&rows[rows.len() - quarter..], key),
            max,
        );
    }
    Ok(())
}

fn collect_requests(
    view: &puffin::FrameView,
    stream: &puffin::Stream,
    scopes: &[puffin::Scope<'_>],
    counts: &mut HashMap<String, f64>,
) {
    for scope in scopes {
        if !scope.record.data.is_empty() {
            let name = view
                .scope_collection()
                .fetch_by_id(&scope.id)
                .map(|d| d.name().to_string())
                .unwrap_or_else(|| format!("scope#{:?}", scope.id));
            for (key, value) in scope
                .record
                .data
                .split_whitespace()
                .filter_map(|t| t.split_once('='))
            {
                if let Ok(value) = value.parse::<f64>() {
                    *counts.entry(format!("{name}.{key}")).or_default() += value;
                }
            }
        }
        if let Ok(reader) = puffin::Reader::with_offset(stream, scope.child_begin_position) {
            let children: Vec<_> = reader.flatten().collect();
            collect_requests(view, stream, &children, counts);
        }
    }
}
