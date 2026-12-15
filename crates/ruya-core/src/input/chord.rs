use std::fmt;

/// Hotkey modifiers; values equal Win32 MOD_ALT/MOD_CONTROL/MOD_SHIFT/MOD_WIN.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Modifiers(pub u32);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const ALT: Modifiers = Modifiers(1);
    pub const CTRL: Modifiers = Modifiers(2);
    pub const SHIFT: Modifiers = Modifiers(4);
    pub const WIN: Modifiers = Modifiers(8);

    pub fn contains(self, m: Modifiers) -> bool {
        self.0 & m.0 == m.0
    }

    pub fn intersects(self, m: Modifiers) -> bool {
        self.0 & m.0 != 0
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, o: Modifiers) -> Modifiers {
        Modifiers(self.0 | o.0)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, o: Modifiers) {
        self.0 |= o.0;
    }
}

/// Win32 virtual-key codes used by Ruya, plus name mapping for hotkey text.
pub mod vk {
    pub const TAB: u32 = 0x09;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const LSHIFT: u32 = 0xA0;
    pub const RSHIFT: u32 = 0xA1;
    pub const LCONTROL: u32 = 0xA2;
    pub const RCONTROL: u32 = 0xA3;
    pub const LMENU: u32 = 0xA4;
    pub const RMENU: u32 = 0xA5;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
    pub const F1: u32 = 0x70;
    pub const F12: u32 = 0x7B;
    pub const F24: u32 = 0x87;

    /// In the C# dictionary's order, which `name` relies on for the first match.
    const NAMED: [(&str, u32); 17] = [
        ("Space", 0x20),
        ("Enter", 0x0D),
        ("Tab", 0x09),
        ("Esc", 0x1B),
        ("Backspace", 0x08),
        ("PageUp", 0x21),
        ("PageDown", 0x22),
        ("End", 0x23),
        ("Home", 0x24),
        ("Left", 0x25),
        ("Up", 0x26),
        ("Right", 0x27),
        ("Down", 0x28),
        ("Insert", 0x2D),
        ("Delete", 0x2E),
        ("Pause", 0x13),
        ("PrintScreen", 0x2C),
    ];

    pub fn from_name(name: &str) -> Option<u32> {
        let mut chars = name.chars();
        let first = chars.next()?;
        if chars.next().is_none() {
            let c = first.to_ascii_uppercase();
            return (c.is_ascii_uppercase() || c.is_ascii_digit()).then_some(c as u32);
        }
        if matches!(first, 'F' | 'f')
            && let Ok(n) = name[1..].parse::<u32>()
            && (1..=24).contains(&n)
            && name[1..].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(F1 + n - 1);
        }
        let b = name.as_bytes();
        if matches!(first, 'D' | 'd') && b.len() == 2 && b[1].is_ascii_digit() {
            return Some(b[1] as u32);
        }
        NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, v)| v)
    }

    pub fn name(vk: u32) -> String {
        if (b'A' as u32..=b'Z' as u32).contains(&vk) || (b'0' as u32..=b'9' as u32).contains(&vk) {
            return char::from(vk as u8).to_string();
        }
        if (F1..=F24).contains(&vk) {
            return format!("F{}", vk - F1 + 1);
        }
        if let Some((n, _)) = NAMED.iter().find(|&&(_, v)| v == vk) {
            return n.to_string();
        }
        format!("0x{vk:02X}")
    }
}

/// A global hotkey such as "Ctrl+Alt+Shift+L".
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct HotkeyChord {
    pub modifiers: Modifiers,
    pub virtual_key: u32,
}

impl HotkeyChord {
    pub const fn new(modifiers: Modifiers, virtual_key: u32) -> Self {
        Self { modifiers, virtual_key }
    }

    pub fn parse(text: &str) -> Option<HotkeyChord> {
        if text.trim().is_empty() {
            return None;
        }
        let mut mods = Modifiers::NONE;
        let mut key = None;
        for raw in text.split('+') {
            let t = raw.trim();
            match t.to_ascii_lowercase().as_str() {
                "" => return None,
                "ctrl" | "control" => mods |= Modifiers::CTRL,
                "alt" => mods |= Modifiers::ALT,
                "shift" => mods |= Modifiers::SHIFT,
                "win" => mods |= Modifiers::WIN,
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(vk::from_name(t)?);
                }
            }
        }
        Some(HotkeyChord::new(mods, key?))
    }

    /// The canonical text of `text` when it parses ("win+alt+q" → "Alt+Win+Q"), else `text` itself.
    pub fn canonical(text: &str) -> String {
        HotkeyChord::parse(text).map_or_else(|| text.to_string(), |c| c.to_string())
    }

    /// Safe as a system-wide hotkey: needs Ctrl, Alt or Win (Shift alone would hijack typing), and
    /// the main key must not itself be a modifier.
    pub fn is_usable_global(&self) -> bool {
        self.modifiers.intersects(Modifiers::CTRL | Modifiers::ALT | Modifiers::WIN)
            && !(vk::LSHIFT..=vk::RMENU).contains(&self.virtual_key)
            && !matches!(self.virtual_key, vk::LWIN | vk::RWIN | vk::SHIFT | vk::CONTROL | vk::MENU)
    }
}

impl fmt::Display for HotkeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        for (flag, name) in [(Modifiers::CTRL, "Ctrl"), (Modifiers::ALT, "Alt"), (Modifiers::SHIFT, "Shift"), (Modifiers::WIN, "Win")] {
            if m.contains(flag) {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&vk::name(self.virtual_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const CTRL: Modifiers = Modifiers::CTRL;
    const ALT: Modifiers = Modifiers::ALT;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const WIN: Modifiers = Modifiers::WIN;

    #[rstest]
    #[case("Ctrl+Alt+Shift+L", Modifiers(2 | 1 | 4), 'L' as u32)]
    #[case("shift+control+f9", Modifiers(2 | 4), 0x78)]
    #[case("Win+Alt+7", Modifiers(8 | 1), 0x37)]
    #[case(" Ctrl + X ", CTRL, 'X' as u32)]
    fn parse(#[case] s: &str, #[case] m: Modifiers, #[case] key: u32) {
        assert_eq!(Some(HotkeyChord::new(m, key)), HotkeyChord::parse(s));
    }

    #[rstest]
    #[case("")]
    #[case("Ctrl+Alt")]
    #[case("Ctrl+A+B")]
    #[case("Hyper+K")]
    #[case("Ctrl++")]
    #[case("Ctrl+F+1")]
    fn parse_rejects(#[case] s: &str) {
        assert_eq!(None, HotkeyChord::parse(s));
    }

    #[test]
    fn to_string_is_canonical() {
        assert_eq!("Ctrl+Alt+Shift+C", HotkeyChord::parse("shift+alt+ctrl+c").unwrap().to_string());
        assert_eq!("Ctrl+Win+F12", HotkeyChord::parse("win+ctrl+f12").unwrap().to_string());
        assert_eq!("Alt+Win+Q", HotkeyChord::canonical("Win+Alt+Q"));
        assert_eq!("Ctrl+Enter", HotkeyChord::canonical("ctrl+ENTER"));
        assert_eq!("not a chord", HotkeyChord::canonical("not a chord"));
    }

    #[test]
    fn modifier_values_match_win32() {
        assert_eq!((1, 2, 4, 8), (ALT.0, CTRL.0, SHIFT.0, WIN.0));
    }

    #[rstest]
    #[case("Ctrl+Alt+Shift+L", true)]
    #[case("Win+F9", true)]
    #[case("Alt+X", true)]
    #[case("Shift+L", false)]
    #[case("F9", false)]
    fn is_usable_global(#[case] text: &str, #[case] expected: bool) {
        assert_eq!(expected, HotkeyChord::parse(text).unwrap().is_usable_global());
    }

    #[test]
    fn modifier_as_main_key_not_usable() {
        assert!(!HotkeyChord::new(CTRL, vk::LSHIFT).is_usable_global());
    }

    #[test]
    fn named_keys_and_digit_forms() {
        assert_eq!(Some(0x31), vk::from_name("D1"));
        assert_eq!(Some(0x87), vk::from_name("f24"));
        assert_eq!(None, vk::from_name("F25"));
        assert_eq!(None, vk::from_name("F+1"));
        assert_eq!(Some(0x2C), vk::from_name("printscreen"));
        assert_eq!("0xBA", vk::name(0xBA));
    }
}
