//! Terminal colour resolution (alacritty `Color` -> RGB).

use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

pub const DEFAULT_FG: Rgb = Rgb {
    r: 0xd4,
    g: 0xd4,
    b: 0xd4,
};
pub const DEFAULT_BG: Rgb = Rgb {
    r: 0x1e,
    g: 0x1e,
    b: 0x1e,
};

const ANSI16: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
    0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

fn from_u32(v: u32) -> Rgb {
    Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    }
}

fn dim(c: Rgb) -> Rgb {
    Rgb {
        r: c.r / 3 * 2,
        g: c.g / 3 * 2,
        b: c.b / 3 * 2,
    }
}

pub fn indexed(i: u8) -> Rgb {
    match i {
        0..=15 => from_u32(ANSI16[i as usize]),
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Rgb {
                r: level(n / 36),
                g: level(n / 6 % 6),
                b: level(n % 6),
            }
        }
        232..=255 => {
            let v = 8 + (i - 232) * 10;
            Rgb { r: v, g: v, b: v }
        }
    }
}

pub fn resolve(color: Color) -> Rgb {
    match color {
        Color::Spec(rgb) => rgb,
        Color::Indexed(i) => indexed(i),
        Color::Named(n) => match n {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => {
                DEFAULT_FG
            }
            NamedColor::Background => DEFAULT_BG,
            NamedColor::DimForeground => dim(DEFAULT_FG),
            other => {
                let i = other as usize;
                if i < 16 {
                    indexed(i as u8)
                } else {
                    // Dim variants follow Foreground/Background/Cursor at 259+.
                    dim(indexed((i - 259) as u8))
                }
            }
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cube_and_gray() {
        assert_eq!(indexed(16), Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(
            indexed(231),
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
        );
        assert_eq!(indexed(232), Rgb { r: 8, g: 8, b: 8 });
    }

    #[test]
    fn named_and_dim() {
        assert_eq!(resolve(Color::Named(NamedColor::Red)), indexed(1));
        assert_eq!(resolve(Color::Named(NamedColor::Background)), DEFAULT_BG);
        assert_eq!(resolve(Color::Named(NamedColor::DimRed)), dim(indexed(1)));
    }
}
