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
    pub fn widen(&mut self, card: &str) {
        self.wide = (self.wide.as_deref() != Some(card)).then(|| card.to_owned());
    }

    pub fn press(&mut self, shot: Shot) {
        if self.grown.as_ref() == Some(&shot) {
            self.open = Some(shot);
            self.split = 0.5;
        } else {
            self.grown = Some(shot);
        }
    }

    pub fn back(&mut self) -> bool {
        self.open.take().is_some() || self.grown.take().is_some() || self.wide.take().is_some()
    }

    pub fn nudge(&mut self, by: f32) {
        self.drag_to(self.split + by);
    }

    pub fn drag_to(&mut self, at: f32) {
        self.split = at.clamp(0.0, 1.0);
    }
}

pub fn panel_width(window: f32) -> f32 {
    (window - 16.0).min(960.0)
}

pub fn columns<T: Clone>(boxes: &[T], leading: &[bool]) -> (Vec<T>, Vec<T>) {
    if boxes.len() < 3 {
        return (boxes.to_vec(), Vec::new());
    }
    if !leading.contains(&true) {
        let (left, right) = boxes.split_at(boxes.len().div_ceil(2));
        return (left.to_vec(), right.to_vec());
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (n, item) in boxes.iter().enumerate() {
        if leading.get(n) == Some(&true) {
            left.push(item.clone());
        } else {
            right.push(item.clone());
        }
    }
    (left, right)
}

pub fn picture_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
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
