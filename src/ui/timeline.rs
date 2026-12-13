#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Played,
    Ready,
    Waiting,
}

impl Cell {
    pub fn glyph(self) -> &'static str {
        match self {
            Cell::Played => "█",
            Cell::Ready => "▒",
            Cell::Waiting => "░",
        }
    }
}

pub fn cells(width: usize, played: f32, ready: f32, total: f32) -> Vec<Cell> {
    let reach = |seconds: f32| {
        if total <= 0.0 {
            return 0;
        }
        ((seconds / total).clamp(0.0, 1.0) * width as f32).round() as usize
    };
    let (played, ready) = (reach(played), reach(ready));
    (0..width)
        .map(|at| match at {
            at if at < played => Cell::Played,
            at if at < ready => Cell::Ready,
            _ => Cell::Waiting,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_the_bar_by_time() {
        use Cell::*;
        assert_eq!(
            cells(5, 20.0, 60.0, 100.0),
            [Played, Ready, Ready, Waiting, Waiting]
        );
        assert_eq!(cells(3, 9.0, 1.0, 9.0), [Played; 3]);
        assert_eq!(cells(2, 0.0, 0.0, 0.0), [Waiting; 2]);
        assert!(cells(0, 1.0, 1.0, 1.0).is_empty());
    }
}
