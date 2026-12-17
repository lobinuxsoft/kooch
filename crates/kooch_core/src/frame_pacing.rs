//! How hard the main loop should spin — and how to wake it once it stops.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What the next frame needs, in order of urgency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FramePace {
    /// Nothing is animating. Sleep until an event arrives.
    #[default]
    Wait,
    /// Sleep, but no longer than this — something is on a timer.
    After(Duration),
    /// Redraw as fast as the presenter allows.
    Continuous,
}

impl FramePace {
    /// The more urgent of the two.
    pub fn most_urgent(self, other: Self) -> Self {
        match (self, other) {
            (Self::Continuous, _) | (_, Self::Continuous) => Self::Continuous,
            (Self::After(a), Self::After(b)) => Self::After(a.min(b)),
            (Self::After(d), Self::Wait) | (Self::Wait, Self::After(d)) => Self::After(d),
            (Self::Wait, Self::Wait) => Self::Wait,
        }
    }

    /// Reads egui's `repaint_delay` as a pace.
    pub fn from_repaint_delay(delay: Duration) -> Self {
        if delay.is_zero() {
            Self::Continuous
        } else if delay == Duration::MAX {
            Self::Wait
        } else {
            Self::After(delay)
        }
    }
}

/// An even cadence for [`FramePace::Continuous`] frames.
///
/// Nothing paces the loop otherwise: the editor presents Mailbox and never FIFO, so a frame lasts
/// whatever it costs. What the eye reads as shake is the gap between presentations changing, not the
/// frame time itself (#1425).
#[derive(Debug)]
pub struct FrameCap {
    /// Zero runs uncapped.
    budget: Duration,
    /// When the next frame may start. Absent until the first one asks.
    next: Option<Instant>,
}

impl Default for FrameCap {
    fn default() -> Self {
        Self::new(cap_override().unwrap_or(DEFAULT_CAP_HZ))
    }
}

impl FrameCap {
    /// A cap at `hz`. Zero or less — or a rate too fine to represent — runs uncapped.
    pub fn new(hz: f64) -> Self {
        // 🔴 `!(hz > 0.0)`, not `hz <= 0.0`: every comparison against NaN is false, and `<=` would
        // let it through into `from_secs_f64`, which panics on a non-finite argument.
        let budget = match !(hz > 0.0) || !hz.is_finite() {
            true => Duration::ZERO,
            false => Duration::from_secs_f64(1.0 / hz),
        };
        Self { budget, next: None }
    }

    /// Frames per second, or `None` while uncapped.
    pub fn hz(&self) -> Option<f64> {
        match self.budget.is_zero() {
            true => None,
            false => Some(1.0 / self.budget.as_secs_f64()),
        }
    }

    /// When the next frame may start, advancing the cadence. `None` runs uncapped.
    ///
    /// The deadline advances by whole budgets rather than from `now`, so the gap between
    /// presentations is the budget instead of `frame_time + budget`.
    pub fn deadline(&mut self, now: Instant) -> Option<Instant> {
        if self.budget.is_zero() {
            return None;
        }
        // An overrun starts the next frame at once and restarts the cadence from it (#814): sleeping
        // a whole budget after it added 8.3 ms to every frame over 8.3, and catching up would burst.
        let next = match self.next {
            None => now.checked_add(self.budget)?,
            Some(next) => match next.checked_add(self.budget).filter(|due| *due > now) {
                Some(due) => due,
                None => now,
            },
        };
        self.next = Some(next);
        Some(next)
    }
}

/// Where the cap lands with nothing said. 120 Hz leaves 8.3 ms, well past the 4.95 ms a frame
/// measured at, and matches the handhelds' native rate.
const DEFAULT_CAP_HZ: f64 = 120.0;

/// Reads `KOOCH_FRAME_CAP`, mirroring `KOOCH_PRESENT_MODE`. `off` uncaps.
pub fn cap_override() -> Option<f64> {
    cap_from(std::env::var("KOOCH_FRAME_CAP").ok().as_deref())
}

/// Parses a cap: a rate in Hz, or `off` for none.
pub(crate) fn cap_from(raw: Option<&str>) -> Option<f64> {
    match raw?.trim() {
        "off" | "none" => Some(0.0),
        hz => hz.parse().ok().filter(|hz: &f64| hz.is_finite()),
    }
}

/// The pace this frame is asking the next one to run at.
#[derive(Debug)]
pub struct FrameRequest {
    baseline: FramePace,
    pending: FramePace,
}

impl Default for FrameRequest {
    fn default() -> Self {
        Self::new(FramePace::Wait)
    }
}

impl FrameRequest {
    /// A request that falls back to `baseline` once read.
    pub fn new(baseline: FramePace) -> Self {
        Self {
            baseline,
            pending: baseline,
        }
    }

    /// Raises the pace for this frame. Never lowers it.
    pub fn request(&mut self, pace: FramePace) {
        self.pending = self.pending.most_urgent(pace);
    }

    /// Raises the pace on the resource if it is present.
    pub fn raise(resources: &mut crate::resource::Resources, pace: FramePace) {
        if let Some(request) = resources.get_mut::<Self>() {
            request.request(pace);
        }
    }

    /// What this frame asked for, resetting to the baseline.
    pub fn take(&mut self) -> FramePace {
        std::mem::replace(&mut self.pending, self.baseline)
    }

    /// The pace reads fall back to.
    pub fn baseline(&self) -> FramePace {
        self.baseline
    }
}

/// A handle that wakes a sleeping main loop from any thread.
#[derive(Clone, Default)]
pub struct FrameWaker {
    inner: Arc<WakerInner>,
}

#[derive(Default)]
struct WakerInner {
    /// Whether a frame has been asked for since the runner last looked.
    pending: Mutex<bool>,
    /// Signalled on every wake, for the headless runner parked in
    /// [`FrameWaker::wait`].
    woken: Condvar,
    /// Set by the runner once it owns something that can interrupt a
    /// platform sleep. Absent headless, where `wait` does the sleeping.
    notify: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl FrameWaker {
    /// Requests one more frame, from wherever.
    pub fn wake(&self) {
        if let Ok(mut pending) = self.inner.pending.lock() {
            *pending = true;
        }
        self.inner.woken.notify_all();
        if let Ok(notify) = self.inner.notify.lock()
            && let Some(notify) = notify.as_ref()
        {
            notify();
        }
    }

    /// Installs the platform interrupt. Called by the runner.
    pub fn set_notify(&self, notify: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut slot) = self.inner.notify.lock() {
            *slot = Some(Box::new(notify));
        }
    }

    /// Clears and returns the pending flag. Called by the runner right
    /// before it commits to sleeping.
    pub fn take_pending(&self) -> bool {
        match self.inner.pending.lock() {
            Ok(mut pending) => std::mem::replace(&mut *pending, false),
            Err(_) => false,
        }
    }

    /// Blocks until someone calls [`wake`](Self::wake), or `timeout` elapses. `None` waits
    /// indefinitely.
    pub fn wait(&self, timeout: Option<Duration>) -> bool {
        let Ok(mut pending) = self.inner.pending.lock() else {
            // A poisoned lock means something already panicked; spinning
            // is better than deadlocking the loop that would report it.
            return false;
        };
        if std::mem::replace(&mut *pending, false) {
            return true;
        }

        match timeout {
            Some(timeout) => {
                let Ok((mut pending, _)) =
                    self.inner
                        .woken
                        .wait_timeout_while(pending, timeout, |pending| !*pending)
                else {
                    return false;
                };
                std::mem::replace(&mut *pending, false)
            }
            None => {
                let Ok(mut pending) = self.inner.woken.wait_while(pending, |pending| !*pending)
                else {
                    return false;
                };
                std::mem::replace(&mut *pending, false)
            }
        }
    }
}

impl std::fmt::Debug for FrameWaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameWaker")
            .field(
                "pending",
                &self.inner.pending.lock().map(|p| *p).unwrap_or(false),
            )
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
