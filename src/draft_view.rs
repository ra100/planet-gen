//! Lighter drawing while the view moves. On a GPU that cannot keep up, the
//! viewport is drawn at half size during a drag or zoom and at full size once
//! the view has settled. A fast GPU always draws at full size.

use std::time::Duration;

use web_time::Instant;

use crate::gpu::SubmittedWork;

/// How long the view must rest before it is drawn at full size again.
const SETTLE: Duration = Duration::from_millis(150);
/// Full-size frames that keep the GPU busy longer than this (below 25 a
/// second) give way to drafts, once [`SLOW_STREAK`] of them came in a row.
const SLOW_FRAME: Duration = Duration::from_millis(40);
/// A resting GPU needs a few frames to reach its full clock speed.
const SLOW_STREAK: u32 = 3;
/// Drafts give way to full-size frames once those would take less than this.
/// Below [`SLOW_FRAME`], so that a GPU near the limit does not alternate.
const FAST_FRAME: Duration = Duration::from_millis(30);
/// Any frame noticed later than this is slow at once. Without the GPU's own
/// clock this is the only limit, because the end of a 14 ms frame can be
/// noticed after 60 ms.
const LATE_FRAME: Duration = Duration::from_millis(100);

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
    /// The frame the GPU is working on.
    timing: Option<(Drawing, SubmittedWork)>,
    /// Slow full frames in a row, [`SLOW_STREAK`] for a slow GPU.
    slow_frames: u32,
}

impl DraftView {
    /// What to draw now, if anything: `requested` when the image is out of
    /// date, `moving` while the user holds a button or key or scrolls.
    pub fn next(&mut self, now: Instant, requested: bool, moving: bool) -> Option<Drawing> {
        let slow = self.is_slow(now);
        if requested && moving && slow {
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

    /// Takes over the frame just submitted, unless an earlier one still runs.
    pub fn frame_submitted(&mut self, drawing: Drawing, frame: SubmittedWork) {
        if self.timing.is_none() {
            self.timing = Some((drawing, frame));
        }
    }

    /// Whether full frames are too slow to follow the hand, counting a frame
    /// that is already overdue.
    fn is_slow(&mut self, now: Instant) -> bool {
        let Some((drawing, frame)) = &self.timing else {
            return self.slow_frames >= SLOW_STREAK;
        };
        let Some(noticed_after) = frame.elapsed() else {
            let running = now.saturating_duration_since(frame.submitted());
            return self.slow_frames >= SLOW_STREAK || running > LATE_FRAME;
        };
        log::debug!(
            "{drawing:?} frame: GPU {:?}, noticed after {noticed_after:?}",
            frame.gpu_time()
        );
        self.slow_frames = match (drawing, frame.gpu_time()) {
            (Drawing::Full, Some(time)) if time > LATE_FRAME => SLOW_STREAK,
            (Drawing::Full, Some(time)) if time > SLOW_FRAME => {
                (self.slow_frames + 1).min(SLOW_STREAK)
            }
            (Drawing::Full, None) if noticed_after > LATE_FRAME => SLOW_STREAK,
            (Drawing::Full, _) => 0,
            // A full frame has four times the pixels.
            (Drawing::Draft, Some(time)) if 4 * time < FAST_FRAME => 0,
            (Drawing::Draft, _) => self.slow_frames,
        };
        self.timing = None;
        self.slow_frames >= SLOW_STREAK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Lets `view` draw one frame of a drag, which the GPU finishes in
    /// `gpu_time` and the app notices after `noticed_after`.
    fn drag(
        view: &mut DraftView,
        now: Instant,
        noticed_after: Duration,
        gpu_time: Option<Duration>,
    ) -> Drawing {
        let drawing = view.next(now, true, true).expect("a drag always draws");
        view.frame_submitted(
            drawing,
            SubmittedWork::fake(now, Some(noticed_after), gpu_time),
        );
        drawing
    }

    #[test]
    fn a_slow_gpu_draws_drafts_until_the_view_settles() {
        for gpu_time in [None, Some(300 * MS)] {
            let start = Instant::now();
            let mut view = DraftView::default();
            assert_eq!(drag(&mut view, start, 300 * MS, gpu_time), Drawing::Full);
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
    }

    /// Measured on an RTX 4090: frames of 14 ms, noticed after 29 to 58 ms.
    #[test]
    fn a_fast_gpu_never_draws_drafts() {
        let now = Instant::now();
        for gpu_time in [None, Some(14 * MS)] {
            let mut view = DraftView::default();
            for noticed_after in [29, 58, 45, 58, 58, 58] {
                let drawing = drag(&mut view, now, noticed_after * MS, gpu_time);
                assert_eq!(drawing, Drawing::Full);
            }
            assert_eq!(view.next(now, false, true), None);
        }
    }

    #[test]
    fn only_several_slow_frames_in_a_row_make_a_gpu_slow() {
        let now = Instant::now();
        let mut view = DraftView::default();
        for gpu_time in [60, 60, 14, 60, 60, 60] {
            let drawing = drag(&mut view, now, 70 * MS, Some(gpu_time * MS));
            assert_eq!(drawing, Drawing::Full);
        }
        assert_eq!(view.next(now, true, true), Some(Drawing::Draft));
    }

    #[test]
    fn quick_drafts_bring_full_frames_back_during_the_drag() {
        let now = Instant::now();
        let mut view = DraftView::default();
        drag(&mut view, now, 200 * MS, Some(200 * MS));
        // Four times 9 ms is too close to the limit, four times 4 ms is not.
        assert_eq!(drag(&mut view, now, 30 * MS, Some(9 * MS)), Drawing::Draft);
        assert_eq!(drag(&mut view, now, 30 * MS, Some(4 * MS)), Drawing::Draft);
        assert_eq!(view.next(now, true, true), Some(Drawing::Full));
    }

    #[test]
    fn a_change_without_motion_is_drawn_at_full_size() {
        let now = Instant::now();
        let mut view = DraftView::default();
        drag(&mut view, now, 300 * MS, None);
        assert_eq!(view.next(now, true, false), Some(Drawing::Full));
    }

    #[test]
    fn an_overdue_frame_counts_as_slow_before_it_finishes() {
        let start = Instant::now();
        let mut view = DraftView::default();
        view.frame_submitted(Drawing::Full, SubmittedWork::fake(start, None, None));
        assert_eq!(view.next(start, true, true), Some(Drawing::Full));
        let later = start + LATE_FRAME + MS;
        assert_eq!(view.next(later, true, true), Some(Drawing::Draft));
    }

    #[test]
    fn a_draft_has_half_the_side_of_the_viewport() {
        assert_eq!(Drawing::Full.size(901), 901);
        assert_eq!(Drawing::Draft.size(901), 451);
    }
}
