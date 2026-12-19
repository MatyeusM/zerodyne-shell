//! SCTK input -> egui event translation: keysyms to `egui::Key`,
//! evdev button codes to `egui::PointerButton`, modifier state.

use egui::{Key, Modifiers, PointerButton};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers as SctkModifiers};

const LETTERS: [Key; 26] = [
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
];
const DIGITS: [Key; 10] = [
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];
const FKEYS: [Key; 12] = [
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
];

/// Map an X keysym (raw `u32`) to an egui logical key. Modifier keys
/// themselves return `None` (state arrives via `ModifiersChanged`).
pub fn egui_key(keysym: Keysym) -> Option<Key> {
    let raw = keysym.raw();
    Some(match raw {
        0xFF1B => Key::Escape,
        0xFF08 => Key::Backspace,
        0xFF09 => Key::Tab,
        0xFE20 => Key::Tab, // ISO_Left_Tab; egui sees Tab + shift modifier
        0xFF0D | 0xFF8D => Key::Enter, // Return, KP_Enter
        0x0020 => Key::Space,
        0xFFFF => Key::Delete,
        0xFF63 => Key::Insert,
        0xFF50 => Key::Home,
        0xFF57 => Key::End,
        0xFF51 => Key::ArrowLeft,
        0xFF52 => Key::ArrowUp,
        0xFF53 => Key::ArrowRight,
        0xFF54 => Key::ArrowDown,
        0xFF55 => Key::PageUp,
        0xFF56 => Key::PageDown,
        0xFF61 => Key::PrintScreen,
        0xFF13 => Key::Pause,
        0xFF14 => Key::ScrollLock,
        0xFFE5 => Key::CapsLock,
        0xFF67 => Key::Menu,
        0x2D => Key::Minus,
        0x3D => Key::Equals,
        0x5B => Key::OpenBracket,
        0x5D => Key::CloseBracket,
        0x3B => Key::Semicolon,
        0x27 => Key::Quote,
        0x2C => Key::Comma,
        0x2E => Key::Period,
        0x2F => Key::Slash,
        0x5C => Key::Backslash,
        0x60 => Key::Backtick,
        0xFFAB => Key::Plus,
        0xFFAD => Key::Minus,
        0xFFAF => Key::Slash,
        0xFFAE => Key::Period,
        0x61..=0x7A => LETTERS[(raw - 0x61) as usize],
        0x41..=0x5A => LETTERS[(raw - 0x41) as usize],
        0x30..=0x39 => DIGITS[(raw - 0x30) as usize],
        0xFFB0..=0xFFB9 => DIGITS[(raw - 0xFFB0) as usize],
        0xFFBE..=0xFFC9 => FKEYS[(raw - 0xFFBE) as usize],
        _ => return None,
    })
}

pub fn modifiers_from_sctk(m: &SctkModifiers) -> Modifiers {
    Modifiers {
        alt: m.alt,
        ctrl: m.ctrl,
        shift: m.shift,
        mac_cmd: false,
        command: m.logo,
    }
}

/// Linux evdev button codes (BTM_LEFT=0x110 et al., as in SCTK).
pub fn pointer_button(code: u32) -> PointerButton {
    match code {
        0x110 => PointerButton::Primary,
        0x111 => PointerButton::Secondary,
        0x112 => PointerButton::Middle,
        0x113 => PointerButton::Extra1,
        _ => PointerButton::Extra2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(raw: u32) -> Keysym {
        Keysym::new(raw)
    }

    #[test]
    fn keysym_mapping() {
        assert_eq!(egui_key(ks(0xFF1B)), Some(Key::Escape));
        assert_eq!(egui_key(ks(0xFF0D)), Some(Key::Enter));
        assert_eq!(egui_key(ks(0x61)), Some(Key::A));
        assert_eq!(egui_key(ks(0x5A)), Some(Key::Z));
        assert_eq!(egui_key(ks(0x35)), Some(Key::Num5));
        assert_eq!(egui_key(ks(0xFFBE)), Some(Key::F1));
        assert_eq!(egui_key(ks(0xFFC9)), Some(Key::F12));
        assert_eq!(egui_key(ks(0xFFE1)), None); // Shift_L: modifiers only
        assert_eq!(egui_key(ks(0x10FFFF)), None);
    }

    #[test]
    fn buttons_map() {
        assert_eq!(pointer_button(0x110), PointerButton::Primary);
        assert_eq!(pointer_button(0x111), PointerButton::Secondary);
        assert_eq!(pointer_button(0x112), PointerButton::Middle);
    }
}
