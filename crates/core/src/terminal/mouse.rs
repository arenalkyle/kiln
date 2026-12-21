//! Mouse reporting for TUIs (xterm SGR 1006, with legacy X10 fallback).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButtonKind {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseMods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// Motion while a button is held (drag reporting).
    Drag,
}

/// Zero-based cell coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub col: usize,
    pub row: usize,
}

fn base_code(button: MouseButtonKind) -> u32 {
    match button {
        MouseButtonKind::Left => 0,
        MouseButtonKind::Middle => 1,
        MouseButtonKind::Right => 2,
        MouseButtonKind::WheelUp => 64,
        MouseButtonKind::WheelDown => 65,
    }
}

fn mod_bits(m: MouseMods) -> u32 {
    (m.shift as u32) * 4 + (m.alt as u32) * 8 + (m.ctrl as u32) * 16
}

/// SGR encoding: `ESC [ < b ; x ; y (M|m)` with 1-based coordinates.
pub fn encode_sgr(
    button: MouseButtonKind,
    action: MouseAction,
    mods: MouseMods,
    cell: Cell,
) -> Vec<u8> {
    let mut b = base_code(button) + mod_bits(mods);
    if action == MouseAction::Drag {
        b += 32;
    }
    let end = if action == MouseAction::Release {
        'm'
    } else {
        'M'
    };
    format!("\x1b[<{};{};{}{}", b, cell.col + 1, cell.row + 1, end).into_bytes()
}

/// Legacy X10/normal encoding: `ESC [ M Cb Cx Cy`, limited to 223 columns/rows.
pub fn encode_legacy(
    button: MouseButtonKind,
    action: MouseAction,
    mods: MouseMods,
    cell: Cell,
) -> Option<Vec<u8>> {
    if cell.col >= 223 || cell.row >= 223 {
        return None;
    }
    let mut b = if action == MouseAction::Release && base_code(button) < 64 {
        3
    } else {
        base_code(button)
    };
    b += mod_bits(mods);
    if action == MouseAction::Drag {
        b += 32;
    }
    Some(vec![
        0x1b,
        b'[',
        b'M',
        (32 + b) as u8,
        (32 + cell.col + 1) as u8,
        (32 + cell.row + 1) as u8,
    ])
}

/// Encodes with SGR when the program enabled it, else legacy.
pub fn encode(
    sgr: bool,
    button: MouseButtonKind,
    action: MouseAction,
    mods: MouseMods,
    cell: Cell,
) -> Option<Vec<u8>> {
    if sgr {
        Some(encode_sgr(button, action, mods, cell))
    } else {
        encode_legacy(button, action, mods, cell)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const C: Cell = Cell { col: 9, row: 4 };

    #[test]
    fn sgr_wheel_up_and_down() {
        let none = MouseMods::default();
        assert_eq!(
            encode_sgr(MouseButtonKind::WheelUp, MouseAction::Press, none, C),
            b"\x1b[<64;10;5M"
        );
        assert_eq!(
            encode_sgr(MouseButtonKind::WheelDown, MouseAction::Press, none, C),
            b"\x1b[<65;10;5M"
        );
    }

    #[test]
    fn sgr_click_press_and_release() {
        let none = MouseMods::default();
        let c = Cell { col: 0, row: 0 };
        assert_eq!(
            encode_sgr(MouseButtonKind::Left, MouseAction::Press, none, c),
            b"\x1b[<0;1;1M"
        );
        assert_eq!(
            encode_sgr(MouseButtonKind::Left, MouseAction::Release, none, c),
            b"\x1b[<0;1;1m"
        );
        assert_eq!(
            encode_sgr(MouseButtonKind::Right, MouseAction::Press, none, C),
            b"\x1b[<2;10;5M"
        );
    }

    #[test]
    fn sgr_modifiers_and_drag() {
        let m = MouseMods {
            shift: true,
            alt: false,
            ctrl: true,
        };
        assert_eq!(
            encode_sgr(MouseButtonKind::Left, MouseAction::Press, m, C),
            b"\x1b[<20;10;5M"
        );
        assert_eq!(
            encode_sgr(
                MouseButtonKind::Left,
                MouseAction::Drag,
                MouseMods::default(),
                C
            ),
            b"\x1b[<32;10;5M"
        );
    }

    #[test]
    fn legacy_encoding_and_limit() {
        let none = MouseMods::default();
        assert_eq!(
            encode_legacy(MouseButtonKind::Left, MouseAction::Press, none, C).unwrap(),
            vec![0x1b, b'[', b'M', 32, 42, 37]
        );
        assert_eq!(
            encode_legacy(MouseButtonKind::Left, MouseAction::Release, none, C).unwrap()[3],
            35
        );
        assert!(
            encode_legacy(
                MouseButtonKind::Left,
                MouseAction::Press,
                none,
                Cell { col: 300, row: 0 }
            )
            .is_none()
        );
    }
}
