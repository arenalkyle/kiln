use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub card: String,
    pub index: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    pub wide: Option<String>,
    pub grown: Option<Shot>,
    pub open: Option<Shot>,
    pub split: f32,
}

impl Look {
    pub fn widen(&mut self, _card: &str) {}

    pub fn press(&mut self, _shot: Shot) {}

    pub fn back(&mut self) -> bool {
        false
    }

    pub fn nudge(&mut self, _by: f32) {}

    pub fn drag_to(&mut self, _at: f32) {}
}

pub fn panel_width(_window: f32) -> f32 {
    0.0
}

pub fn columns<T: Clone>(_boxes: &[T], _leading: &[bool]) -> (Vec<T>, Vec<T>) {
    (Vec::new(), Vec::new())
}

pub fn picture_name(_path: &Path) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot() -> Shot {
        Shot {
            card: "c".to_owned(),
            index: 1,
        }
    }

    #[test]
    fn a_second_press_opens_the_picture() {
        let mut look = Look::default();
        look.press(shot());
        assert_eq!(look.grown, Some(shot()));
        assert_eq!(look.open, None);
        look.press(shot());
        assert_eq!(look.open, Some(shot()));
        assert_eq!(look.split, 0.5);
    }

    #[test]
    fn escape_goes_back_one_step_at_a_time() {
        let mut look = Look::default();
        look.widen("c");
        look.press(shot());
        look.press(shot());
        assert!(look.back());
        assert_eq!(look.open, None);
        assert_eq!(look.grown, Some(shot()));
        assert_eq!(look.wide.as_deref(), Some("c"));
        assert!(look.back());
        assert_eq!(look.grown, None);
        assert_eq!(look.wide.as_deref(), Some("c"));
        assert!(look.back());
        assert_eq!(look.wide, None);
        assert!(!look.back());
    }

    #[test]
    fn the_divider_stays_inside_the_picture() {
        let mut look = Look {
            split: 0.5,
            ..Look::default()
        };
        look.nudge(0.05);
        assert!((look.split - 0.55).abs() < 1e-6, "{}", look.split);
        look.drag_to(1.4);
        assert_eq!(look.split, 1.0);
        look.nudge(-2.0);
        assert_eq!(look.split, 0.0);
    }

    #[test]
    fn the_wide_view_fits_the_window() {
        assert_eq!(panel_width(1400.0), 960.0);
        assert_eq!(panel_width(900.0), 884.0);
    }

    #[test]
    fn two_columns_need_three_boxes() {
        assert_eq!(
            columns(&['a', 'b'], &[false, false]),
            (vec!['a', 'b'], vec![])
        );
        assert_eq!(
            columns(&['n', 'o', 'p'], &[false, false, false]),
            (vec!['n', 'o'], vec!['p'])
        );
    }

    #[test]
    fn a_picture_that_is_gone_keeps_its_name() {
        assert_eq!(picture_name(Path::new("x/gone.png")), "gone.png");
    }
}
