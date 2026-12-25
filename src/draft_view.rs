//! Lighter drawing while the view moves. On a GPU that cannot keep up, the
//! viewport is drawn at half size during a drag or zoom and at full size once
//! the view has settled. A fast GPU always draws at full size.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use web_time::Instant;

/// How long the view must rest before it is drawn at full size again.
const SETTLE: Duration = Duration::from_millis(150);
/// Full-size frames slower than this (below 25 a second) give way to drafts.
/// Natively a finished frame is noticed one or two screen refreshes late, so
/// the limit lies above that.
const SLOW_FRAME_MS: u32 = 40;
/// Stands for the time of a frame the GPU has not finished.
const PENDING: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    Full,
    Draft,
}

impl Drawing {
    /// Pixels along one side of a viewport of `size`.
    pub fn size(self, size: u32) -> u32 {
        match self {
            Self::Full => size,
            Self::Draft => size.div_ceil(2),
        }
    }
}

/// Chooses between full and half size for each frame of the viewport.
#[derive(Default)]
pub struct DraftView {
    /// When the shown draft was drawn; `None` while a full frame is shown.
    draft_drawn: Option<Instant>,
    /// The full frame the GPU is working on.
    timing: Option<TimedFrame>,
    /// Whether the last timed full frame was too slow to follow the hand.
    was_slow: bool,
}

struct TimedFrame {
    submitted: Instant,
    /// Milliseconds the GPU took, or [`PENDING`].
    elapsed_ms: Arc<AtomicU32>,
}

impl DraftView {
    /// What to draw now, if anything: `requested` when the image is out of
    /// date, `moving` while the user holds a button or key or scrolls.
    pub fn next(&mut self, now: Instant, requested: bool, moving: bool) -> Option<Drawing> {
        let slow = self.is_slow(now);
        if requested && moving && (self.draft_drawn.is_some() || slow) {
            self.draft_drawn = Some(now);
            return Some(Drawing::Draft);
        }
        if requested || self.settles_in(now) == Some(Duration::ZERO) {
            self.draft_drawn = None;
            return Some(Drawing::Full);
        }
        None
    }

    /// Time left until a shown draft is replaced, `None` without a draft.
    pub fn settles_in(&self, now: Instant) -> Option<Duration> {
        self.draft_drawn
            .map(|drawn| SETTLE.saturating_sub(now.saturating_duration_since(drawn)))
    }

    /// True while the GPU works on a timed frame.
    pub fn is_timing(&self) -> bool {
        self.timing.is_some()
    }

    /// Times the full frame just submitted to `queue`, unless an earlier one
    /// is still running.
    pub fn time_full_frame(&mut self, queue: &wgpu::Queue) {
        if self.timing.is_some() {
            return;
        }
        let submitted = Instant::now();
        let elapsed_ms = Arc::new(AtomicU32::new(PENDING));
        self.timing = Some(TimedFrame {
            submitted,
            elapsed_ms: Arc::clone(&elapsed_ms),
        });
        queue.on_submitted_work_done(move || {
            let elapsed = u32::try_from(submitted.elapsed().as_millis()).unwrap_or(PENDING);
            elapsed_ms.store(elapsed.min(PENDING - 1), Ordering::Relaxed);
        });
    }

    /// Whether full frames are slow, counting one that is already overdue.
    fn is_slow(&mut self, now: Instant) -> bool {
        let Some(frame) = &self.timing else {
            return self.was_slow;
        };
        match frame.elapsed_ms.load(Ordering::Relaxed) {
            PENDING => {
                let running = now.saturating_duration_since(frame.submitted);
                self.was_slow || running > Duration::from_millis(u64::from(SLOW_FRAME_MS))
            }
            elapsed => {
                self.was_slow = elapsed > SLOW_FRAME_MS;
                self.timing = None;
                self.was_slow
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view_after_full_frame(elapsed_ms: u32, submitted: Instant) -> DraftView {
        DraftView {
            timing: Some(TimedFrame {
                submitted,
                elapsed_ms: Arc::new(AtomicU32::new(elapsed_ms)),
            }),
            ..DraftView::default()
        }
    }

    #[test]
    fn a_slow_gpu_draws_drafts_until_the_view_settles() {
        let start = Instant::now();
        let mut view = view_after_full_frame(300, start);
        assert_eq!(view.next(start, true, true), Some(Drawing::Draft));
        assert!(!view.is_timing());

        // Held still, the draft stays until the view has settled.
        let soon = start + SETTLE / 2;
        assert_eq!(view.next(soon, false, true), None);
        assert_eq!(view.settles_in(soon), Some(SETTLE / 2));
        let settled = start + SETTLE;
        assert_eq!(view.next(settled, false, true), Some(Drawing::Full));
        assert_eq!(view.next(settled, false, false), None);
        assert_eq!(view.settles_in(settled), None);
    }

    #[test]
    fn a_fast_gpu_never_draws_drafts() {
        let start = Instant::now();
        let mut view = view_after_full_frame(SLOW_FRAME_MS, start);
        assert_eq!(view.next(start, true, true), Some(Drawing::Full));
        assert_eq!(view.next(start, false, true), None);
    }

    #[test]
    fn a_change_without_motion_is_drawn_at_full_size() {
        let start = Instant::now();
        let mut view = view_after_full_frame(300, start);
        assert_eq!(view.next(start, true, false), Some(Drawing::Full));
    }

    #[test]
    fn an_overdue_frame_counts_as_slow_before_it_finishes() {
        let start = Instant::now();
        let mut view = view_after_full_frame(PENDING, start);
        assert_eq!(view.next(start, true, true), Some(Drawing::Full));
        let later = start + Duration::from_millis(u64::from(SLOW_FRAME_MS) + 1);
        assert_eq!(view.next(later, true, true), Some(Drawing::Draft));
    }

    #[test]
    fn a_draft_has_half_the_side_of_the_viewport() {
        assert_eq!(Drawing::Full.size(901), 901);
        assert_eq!(Drawing::Draft.size(901), 451);
    }
}
