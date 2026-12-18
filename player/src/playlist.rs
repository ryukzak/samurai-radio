//! Pure rules of the player, kept apart from mpv and the terminal so they
//! can be tested alone: where a seek lands, the volume steps, which episode
//! comes next, and how the episode list scrolls.
//!
//! The episode list is newest first: index 0 is the newest episode, and
//! "next" means the next older one.

/// How far ←/→ jump, in seconds.
pub const SEEK_STEP: f64 = 30.;
/// A forward seek stops this far before the end, so it never ends the
/// episode by itself.
pub const END_MARGIN: f64 = 3.;
/// How much +/- change the volume.
pub const VOLUME_STEP: u32 = 5;
pub const MAX_VOLUME: u32 = 100;

/// Where a seek by `delta` seconds from `from` lands: never before 0, and
/// never past `duration - END_MARGIN` when the duration is known. A forward
/// seek never moves backwards (from 1:03:45 of 1:03:47 it stays put).
pub fn seek_target(from: f64, delta: f64, duration: Option<f64>) -> f64 {
    let from = from.max(0.);
    let mut target = from + delta;
    if let Some(d) = duration.filter(|d| d.is_finite() && *d > 0.) {
        let limit = (d - END_MARGIN).max(0.);
        if delta > 0. {
            target = target.min(limit.max(from));
        } else {
            target = target.min(limit);
        }
    }
    target.max(0.)
}

/// The volume after one step up (`up`) or down, within 0–100.
pub fn step_volume(volume: u32, up: bool) -> u32 {
    if up {
        (volume + VOLUME_STEP).min(MAX_VOLUME)
    } else {
        volume.saturating_sub(VOLUME_STEP)
    }
    .min(MAX_VOLUME)
}

/// The episode after `current` (the next older one); after the oldest, the
/// newest again, so the station never stops.
pub fn next_index(current: usize, len: usize) -> usize {
    if len == 0 { 0 } else { (current + 1) % len }
}

/// The episode before `current` (the next newer one); None at the newest.
pub fn previous_index(current: usize) -> Option<usize> {
    current.checked_sub(1)
}

/// The episode list's selection and scroll position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListView {
    len: usize,
    pub selected: usize,
    /// The first row shown.
    pub offset: usize,
    /// Center the selection at the next layout (after a jump).
    center: bool,
}

/// Rows kept visible above and below the selection when the list scrolls.
pub const SCROLL_MARGIN: usize = 2;

impl ListView {
    /// A list of `len` rows with `selected` chosen and centered.
    pub fn new(len: usize, selected: usize) -> Self {
        Self {
            len,
            selected: selected.min(len.saturating_sub(1)),
            offset: 0,
            center: true,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn down(&mut self) {
        if self.selected + 1 < self.len {
            self.selected += 1;
        }
    }

    pub fn page_up(&mut self, rows: usize) {
        self.selected = self.selected.saturating_sub(rows.max(1));
    }

    pub fn page_down(&mut self, rows: usize) {
        self.selected = (self.selected + rows.max(1)).min(self.len.saturating_sub(1));
    }

    pub fn home(&mut self) {
        self.selected = 0;
    }

    pub fn end(&mut self) {
        self.selected = self.len.saturating_sub(1);
    }

    /// Selects row `index` and centers it at the next layout: used when
    /// the playing episode changes, so it is always in view.
    pub fn jump_to(&mut self, index: usize) {
        self.selected = index.min(self.len.saturating_sub(1));
        self.center = true;
    }

    /// Fits the list into `height` rows: moves the offset as little as
    /// possible to keep the selection (and a margin around it) visible, or
    /// centers the selection after a jump. Returns the rows to draw.
    pub fn layout(&mut self, height: usize) -> std::ops::Range<usize> {
        self.offset = if std::mem::take(&mut self.center) {
            centered_offset(self.selected, height, self.len)
        } else {
            scroll_offset(self.offset, self.selected, height, self.len, SCROLL_MARGIN)
        };
        self.offset..(self.offset + height).min(self.len)
    }
}

/// The offset that shows `selected` with at least `margin` rows around it
/// (less near the ends of the list), moving `offset` as little as possible.
pub fn scroll_offset(
    offset: usize,
    selected: usize,
    height: usize,
    len: usize,
    margin: usize,
) -> usize {
    if height == 0 || len == 0 {
        return 0;
    }
    let margin = margin.min((height - 1) / 2);
    let max_offset = len.saturating_sub(height);
    let mut offset = offset.min(max_offset);
    if selected < offset + margin {
        offset = selected.saturating_sub(margin);
    } else if selected + margin >= offset + height {
        offset = selected + margin + 1 - height;
    }
    offset.min(max_offset)
}

/// The offset that puts `selected` in the middle of `height` rows.
pub fn centered_offset(selected: usize, height: usize, len: usize) -> usize {
    selected
        .saturating_sub(height / 2)
        .min(len.saturating_sub(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeks_clamp_at_both_ends() {
        let hour = Some(3847.);
        assert_eq!(seek_target(100., 30., hour), 130.);
        assert_eq!(seek_target(100., -30., hour), 70.);
        assert_eq!(seek_target(12., -30., hour), 0.);
        assert_eq!(seek_target(3830., 30., hour), 3844.);
        // Already inside the margin: forward stays put, back still works.
        assert_eq!(seek_target(3845.5, 30., hour), 3845.5);
        assert_eq!(seek_target(3845.5, -30., hour), 3815.5);
        // The 15.5 s fixture.
        assert_eq!(seek_target(1., 30., Some(15.5)), 12.5);
        assert_eq!(seek_target(12.5, -30., Some(15.5)), 0.);
        // Unknown length: only 0 is a limit.
        assert_eq!(seek_target(5., 30., None), 35.);
        assert_eq!(seek_target(5., 30., Some(f64::NAN)), 35.);
        // Shorter than the margin.
        assert_eq!(seek_target(1., 30., Some(2.)), 1.);
        assert_eq!(seek_target(-4., -30., hour), 0.);
    }

    #[test]
    fn volume_steps_by_five_within_0_and_100() {
        assert_eq!(step_volume(50, true), 55);
        assert_eq!(step_volume(50, false), 45);
        assert_eq!(step_volume(98, true), 100);
        assert_eq!(step_volume(100, true), 100);
        assert_eq!(step_volume(3, false), 0);
        assert_eq!(step_volume(0, false), 0);
        assert_eq!(step_volume(250, false), 100);
    }

    #[test]
    fn next_is_older_and_wraps_previous_stops_at_the_newest() {
        assert_eq!(next_index(0, 80), 1);
        assert_eq!(next_index(78, 80), 79);
        assert_eq!(next_index(79, 80), 0, "after the oldest: the newest");
        assert_eq!(next_index(0, 1), 0);
        assert_eq!(next_index(0, 0), 0);
        assert_eq!(previous_index(5), Some(4));
        assert_eq!(previous_index(0), None);
    }

    #[test]
    fn moving_the_selection() {
        let mut v = ListView::new(80, 0);
        v.up();
        assert_eq!(v.selected, 0);
        v.down();
        v.down();
        assert_eq!(v.selected, 2);
        v.page_down(10);
        assert_eq!(v.selected, 12);
        v.page_up(100);
        assert_eq!(v.selected, 0);
        v.end();
        assert_eq!(v.selected, 79);
        v.down();
        assert_eq!(v.selected, 79);
        v.page_down(10);
        assert_eq!(v.selected, 79);
        v.home();
        assert_eq!(v.selected, 0);
        assert_eq!(ListView::new(3, 9).selected, 2);
        let mut empty = ListView::new(0, 0);
        empty.down();
        empty.end();
        assert_eq!(empty.selected, 0);
        assert_eq!(empty.layout(10), 0..0);
    }

    #[test]
    fn scrolling_keeps_the_selection_in_view_with_a_margin() {
        // 80 rows, 10 visible, margin 2.
        assert_eq!(scroll_offset(0, 0, 10, 80, 2), 0);
        assert_eq!(scroll_offset(0, 7, 10, 80, 2), 0);
        assert_eq!(scroll_offset(0, 8, 10, 80, 2), 1);
        assert_eq!(scroll_offset(0, 50, 10, 80, 2), 43);
        assert_eq!(scroll_offset(43, 45, 10, 80, 2), 43);
        assert_eq!(scroll_offset(43, 44, 10, 80, 2), 42);
        assert_eq!(
            scroll_offset(43, 79, 10, 80, 2),
            70,
            "no space after the end"
        );
        assert_eq!(scroll_offset(70, 0, 10, 80, 2), 0);
        // Fewer rows than the height.
        assert_eq!(scroll_offset(5, 3, 10, 4, 2), 0);
        // Tiny windows.
        assert_eq!(scroll_offset(0, 5, 1, 80, 2), 5);
        assert_eq!(scroll_offset(0, 5, 0, 80, 2), 0);
    }

    #[test]
    fn a_jump_centers_then_scrolling_is_minimal() {
        let mut v = ListView::new(80, 40);
        assert_eq!(v.layout(10), 35..45, "starts centered on the current");
        v.down();
        assert_eq!(v.layout(10), 35..45, "small moves do not scroll");
        for _ in 0..3 {
            v.down();
        }
        assert_eq!(v.selected, 44);
        assert_eq!(v.layout(10), 37..47);
        v.jump_to(2);
        assert_eq!(v.layout(10), 0..10);
        v.jump_to(79);
        assert_eq!(v.layout(10), 70..80);
        // A taller window after a resize still shows the selection.
        v.home();
        assert_eq!(v.layout(30), 0..30);
    }
}
