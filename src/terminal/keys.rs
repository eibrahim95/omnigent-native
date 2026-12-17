//! What a key press sends to the program in the terminal, as xterm.js
//! encodes it (`TerminalSession.ts:245-299`), and how a paste is framed.

use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// Shift+Enter, which agent TUIs read as a new line in their input
/// (`SHIFT_ENTER_CSI_U`, `TerminalSession.ts:245-262`).
pub const SHIFT_ENTER: &[u8] = b"\x1b[13;2u";

/// The bytes `keystroke` sends, or `None` when the terminal leaves the key
/// to the app.
pub fn bytes(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let modifiers = &keystroke.modifiers;
    if modifiers.platform || modifiers.function {
        return None;
    }
    let (control, alt, shift) = (modifiers.control, modifiers.alt, modifiers.shift);
    let modifier_code = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let application = mode.contains(TermMode::APP_CURSOR);
    let cursor = |letter: char| -> Vec<u8> {
        if modifier_code > 1 {
            format!("\x1b[1;{modifier_code}{letter}").into_bytes()
        } else if application {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |number: u8| -> Vec<u8> {
        if modifier_code > 1 {
            format!("\x1b[{number};{modifier_code}~").into_bytes()
        } else {
            format!("\x1b[{number}~").into_bytes()
        }
    };
    let function = |letter: char| -> Vec<u8> {
        if modifier_code > 1 {
            format!("\x1b[1;{modifier_code}{letter}").into_bytes()
        } else {
            format!("\x1bO{letter}").into_bytes()
        }
    };
    let escaped = |bytes: Vec<u8>| -> Vec<u8> {
        if alt {
            let mut prefixed = vec![0x1b];
            prefixed.extend(bytes);
            prefixed
        } else {
            bytes
        }
    };
    let sent = match keystroke.key.as_str() {
        "enter" if shift && !control && !alt => SHIFT_ENTER.to_vec(),
        "enter" => escaped(vec![b'\r']),
        "backspace" if control => escaped(vec![0x08]),
        "backspace" => escaped(vec![0x7f]),
        "tab" if shift => b"\x1b[Z".to_vec(),
        "tab" => escaped(vec![b'\t']),
        "escape" => escaped(vec![0x1b]),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => function('P'),
        "f2" => function('Q'),
        "f3" => function('R'),
        "f4" => function('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if control => escaped(vec![0]),
        key if control => escaped(vec![control_byte(key)?]),
        key => {
            let text = keystroke
                .key_char
                .clone()
                .or_else(|| (key == "space").then(|| " ".to_owned()))
                .or_else(|| (key.chars().count() == 1).then(|| key.to_owned()))?;
            escaped(text.into_bytes())
        }
    };
    Some(sent)
}

/// The control byte of `key` held with Ctrl: a letter's position in the
/// alphabet, and the symbols xterm maps around it.
fn control_byte(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    match ch.to_ascii_lowercase() {
        letter @ 'a'..='z' => Some(letter as u8 - b'a' + 1),
        '@' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' => Some(0x1f),
        '8' | '?' => Some(0x7f),
        _ => None,
    }
}

/// `text` as a paste: line breaks as Enter, framed for a program that
/// asked for bracketed paste (`?2004`).
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let clean = normalized.replace("\x1b[201~", "");
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        normalized.into_bytes()
    }
}

/// An SGR wheel report for the cell `column`, `row` (from 0): one per line
/// scrolled, up or down (`TerminalSession.ts:439-554`).
pub fn wheel_report(up: bool, column: usize, row: usize) -> Vec<u8> {
    let button = if up { 64 } else { 65 };
    format!("\x1b[<{button};{};{}M", column + 1, row + 1).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    fn typed(text: &'static str, key_char: &str) -> Keystroke {
        let mut keystroke = key(text);
        keystroke.key_char = Some(key_char.to_owned());
        keystroke
    }

    #[test]
    fn text_control_and_alt_keys_send_what_xterm_sends() {
        let none = TermMode::empty();
        assert_eq!(bytes(&typed("a", "a"), none).unwrap(), b"a");
        assert_eq!(bytes(&typed("shift-a", "A"), none).unwrap(), b"A");
        assert_eq!(bytes(&key("ctrl-c"), none).unwrap(), [3]);
        assert_eq!(bytes(&key("ctrl-["), none).unwrap(), [0x1b]);
        assert_eq!(bytes(&key("alt-b"), none).unwrap(), b"\x1bb");
        assert_eq!(bytes(&key("enter"), none).unwrap(), b"\r");
        assert_eq!(bytes(&key("shift-enter"), none).unwrap(), SHIFT_ENTER);
        assert_eq!(bytes(&key("backspace"), none).unwrap(), [0x7f]);
        assert_eq!(bytes(&key("shift-tab"), none).unwrap(), b"\x1b[Z");
        assert_eq!(bytes(&key("space"), none).unwrap(), b" ");
        assert!(bytes(&key("cmd-c"), none).is_none());
    }

    #[test]
    fn cursor_keys_follow_application_mode_and_modifiers() {
        assert_eq!(bytes(&key("up"), TermMode::empty()).unwrap(), b"\x1b[A");
        assert_eq!(bytes(&key("up"), TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        assert_eq!(
            bytes(&key("ctrl-left"), TermMode::empty()).unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(
            bytes(&key("pagedown"), TermMode::empty()).unwrap(),
            b"\x1b[6~"
        );
        assert_eq!(bytes(&key("f1"), TermMode::empty()).unwrap(), b"\x1bOP");
        assert_eq!(bytes(&key("f5"), TermMode::empty()).unwrap(), b"\x1b[15~");
    }

    #[test]
    fn a_paste_sends_enter_for_line_breaks_and_brackets_when_asked() {
        assert_eq!(paste("a\nb\r\nc", TermMode::empty()), b"a\rb\rc");
        assert_eq!(
            paste("x\x1b[201~y", TermMode::BRACKETED_PASTE),
            b"\x1b[200~xy\x1b[201~"
        );
    }

    #[test]
    fn a_wheel_turn_reports_its_cell_from_one() {
        assert_eq!(wheel_report(true, 0, 4), b"\x1b[<64;1;5M");
        assert_eq!(wheel_report(false, 9, 0), b"\x1b[<65;10;1M");
    }
}
