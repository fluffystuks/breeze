use std::time::{Duration, Instant};

pub(super) mod timing {
    use std::time::Duration;
    #[cfg(debug_assertions)]
    pub const PREVIEW_FAST: Duration = Duration::from_millis(100);
    #[cfg(debug_assertions)]
    pub const PREVIEW_CHECK: Duration = Duration::from_millis(2000);
    pub const ENTER: Duration = Duration::from_millis(220);
    pub const IGNITION_DELAY: Duration = Duration::from_millis(130);
    pub const LAMP: Duration = Duration::from_millis(130);
    pub const EXIT: Duration = Duration::from_millis(160);
    pub const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);
    pub const SUCCESS: Duration = Duration::from_millis(2500);
    pub const DISCONNECTED: Duration = Duration::from_millis(2000);
    pub const UP_TO_DATE: Duration = Duration::from_millis(3000);
    pub const UPDATE: Duration = Duration::from_secs(15);
    pub const WARNING: Duration = Duration::from_millis(4000);
    pub const ERROR: Duration = Duration::from_millis(5000);
    pub const RESUME_MIN: Duration = Duration::from_millis(1000);
    pub const CHECK_DELAY: Duration = Duration::from_millis(400);
    pub const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
}
use timing::*;

const ENTRY_Y: f64 = 8.;
const EXIT_Y: f64 = 5.;

pub(super) const OFF: u32 = 0x524E42;
pub(super) const GREEN: u32 = 0x7CAC65;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub opacity: f64,
    pub y: f64,
    pub lamp: u32,
}
impl Frame {
    pub fn steady(lamp: u32) -> Self {
        Self {
            opacity: 1.,
            y: 0.,
            lamp,
        }
    }
}

// Solve x(t) first so the control points have CSS timing semantics.
fn bezier(x: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let curve = |t: f64, a: f64, b: f64| 3. * (1. - t) * t * ((1. - t) * a + t * b) + t * t * t;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..18 {
        let t = (lo + hi) / 2.;
        if curve(t, x1, x2) < x {
            lo = t
        } else {
            hi = t
        }
    }
    curve((lo + hi) / 2., y1, y2)
}
fn blend(from: u32, to: u32, p: f64) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|shift| {
            let a = ((from >> shift) & 255u32) as f64;
            let b = ((to >> shift) & 255u32) as f64;
            ((a + (b - a) * p).round() as u32) << shift
        })
        .sum()
}

pub(super) struct Drift {
    pub next: Instant,
    pub end: Instant,
    pub closing: bool,
    start: Instant,
    from: Frame,
    target: u32,
    entrance: Option<Instant>,
    lamp_delay: Duration,
}
impl Drift {
    pub fn show(now: Instant, previous: Option<Frame>, target: u32) -> Self {
        let entering = previous.is_none();
        let from = previous.unwrap_or(Frame {
            opacity: 0.,
            y: ENTRY_Y,
            lamp: if target == OFF { GREEN } else { OFF },
        });
        let duration = if entering {
            ENTER.max(IGNITION_DELAY + LAMP)
        } else {
            LAMP
        };
        Self {
            next: now + FRAME,
            start: now,
            end: now + duration,
            closing: false,
            from,
            target,
            entrance: entering.then_some(now),
            lamp_delay: if entering {
                IGNITION_DELAY
            } else {
                Duration::ZERO
            },
        }
    }
    // A result may arrive while the window is still appearing. Keep its original
    // motion timeline and change only the lamp's starting color and deadline.
    pub fn replace(&self, now: Instant, target: u32) -> Self {
        let mut next = Self::show(now, Some(self.sample(now)), target);
        if let Some(start) = self.entrance.filter(|start| now < *start + ENTER) {
            next.entrance = Some(start);
            next.end = next.end.max(start + ENTER);
        }
        next
    }
    pub fn exit(now: Instant, from: Frame) -> Self {
        Self {
            next: now + FRAME,
            start: now,
            end: now + EXIT,
            closing: true,
            from,
            target: OFF,
            entrance: None,
            lamp_delay: Duration::ZERO,
        }
    }
    pub fn sample(&self, now: Instant) -> Frame {
        let elapsed = now.saturating_duration_since(self.start);
        let ratio = |d: Duration, total: Duration| d.as_secs_f64() / total.as_secs_f64();
        if self.closing {
            let p = bezier(ratio(elapsed, EXIT), 0.42, 0., 1., 1.);
            return Frame {
                opacity: self.from.opacity * (1. - p),
                y: self.from.y + EXIT_Y * p,
                lamp: blend(self.from.lamp, OFF, p),
            };
        }
        let motion = self.entrance.map_or(1., |start| {
            bezier(
                ratio(now.saturating_duration_since(start), ENTER),
                0.16,
                1.,
                0.3,
                1.,
            )
        });
        let p = bezier(
            ratio(elapsed.saturating_sub(self.lamp_delay), LAMP),
            0.,
            0.,
            0.58,
            1.,
        );
        Frame {
            opacity: motion,
            y: ENTRY_Y * (1. - motion),
            lamp: blend(self.from.lamp, self.target, p),
        }
    }
}
