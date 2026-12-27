//! Scrolling of the lyrics: every line eases to its new place on its own, the ones
//! further down a little later, so a line change ripples through the list.

const SECS: f64 = 0.65;
/// How much later each line below the current one sets off, and the most it can be.
const LAG: f64 = 0.035;
const MAX_LAG: f64 = 0.25;

#[derive(Default)]
pub struct Scroller {
    /// Scroll offset each row started from; empty when nothing moves.
    from: Vec<f32>,
    to: f32,
    since: f64,
    /// The row that becomes current: rows after it lag.
    lead: usize,
}

impl Scroller {
    /// Scroll offset of a row now.
    pub fn offset(&self, row: usize, now: f64) -> f32 {
        let Some(from) = self.from.get(row) else { return self.to };
        let lag = (row.saturating_sub(self.lead) as f64 * LAG).min(MAX_LAG);
        let t = ((now - self.since - lag) / SECS).clamp(0.0, 1.0) as f32;
        // Quick to start, long to settle.
        from + (self.to - from) * (1.0 - (1.0 - t).powi(4))
    }

    /// Ease all `rows` to `to`, led by row `lead`.
    pub fn go(&mut self, to: f32, lead: usize, rows: usize, now: f64) {
        self.from = (0..rows).map(|r| self.offset(r, now)).collect();
        (self.to, self.lead, self.since) = (to, lead, now);
    }

    /// Be at `to` at once.
    pub fn snap(&mut self, to: f32) {
        self.from.clear();
        self.to = to;
    }

    /// The layout changed under us: aim for `to` without starting over.
    pub fn retarget(&mut self, to: f32) {
        let by = to - self.to;
        self.from.iter_mut().for_each(|f| *f += by);
        self.to = to;
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn moving(&self, now: f64) -> bool {
        !self.from.is_empty() && now - self.since < SECS + MAX_LAG
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_on_the_target() {
        let mut s = Scroller::default();
        s.snap(100.0);
        assert!(!s.moving(0.0));
        s.go(200.0, 2, 10, 5.0);
        assert_eq!(s.offset(2, 5.0), 100.0);
        assert!(s.moving(5.5));
        assert!((0..10).all(|r| s.offset(r, 6.0) == 200.0) && !s.moving(6.0));
    }

    #[test]
    fn lower_lines_lag() {
        let mut s = Scroller::default();
        s.go(100.0, 1, 5, 0.0);
        assert_eq!(s.offset(0, 0.2), s.offset(1, 0.2));
        assert!(s.offset(1, 0.2) > s.offset(2, 0.2) && s.offset(2, 0.2) > s.offset(4, 0.2));
    }

    #[test]
    fn interrupted_moves_carry_on_from_where_they_were() {
        let mut s = Scroller::default();
        s.go(100.0, 0, 3, 0.0);
        let before = s.offset(1, 0.2);
        s.go(300.0, 1, 3, 0.2);
        assert_eq!(s.offset(1, 0.2), before);
        s.retarget(320.0);
        assert_eq!(s.offset(1, 0.2), before + 20.0);
        assert_eq!(s.offset(1, 9.0), 320.0);
    }
}
