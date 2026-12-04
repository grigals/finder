//! A combination of keys that works in every program, such as "Ctrl+Alt+Space".
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

/// No keys at all is `OFF`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

pub const OFF: Hotkey = Hotkey { mods: 0, vk: 0 };

const SPACE: u32 = VK_SPACE as u32;

/// Combinations that are usually free, and the one other launchers use.
pub const SUGGESTED: [Hotkey; 5] = [
    Hotkey {
        mods: MOD_CONTROL | MOD_ALT,
        vk: SPACE,
    },
    Hotkey {
        mods: MOD_ALT,
        vk: SPACE,
    },
    Hotkey {
        mods: MOD_CONTROL,
        vk: SPACE,
    },
    Hotkey {
        mods: MOD_CONTROL | MOD_SHIFT,
        vk: SPACE,
    },
    Hotkey {
        mods: MOD_ALT | MOD_SHIFT,
        vk: b'F' as u32,
    },
];

const MODS: [(u32, &str); 4] = [
    (MOD_CONTROL, "Ctrl"),
    (MOD_ALT, "Alt"),
    (MOD_SHIFT, "Shift"),
    (MOD_WIN, "Win"),
];

const NAMES: [(u16, &str); 17] = [
    (VK_SPACE, "Space"),
    (VK_TAB, "Tab"),
    (VK_RETURN, "Enter"),
    (VK_BACK, "Backspace"),
    (VK_INSERT, "Insert"),
    (VK_DELETE, "Delete"),
    (VK_HOME, "Home"),
    (VK_END, "End"),
    (VK_PRIOR, "PageUp"),
    (VK_NEXT, "PageDown"),
    (VK_LEFT, "Left"),
    (VK_RIGHT, "Right"),
    (VK_UP, "Up"),
    (VK_DOWN, "Down"),
    (VK_PAUSE, "Pause"),
    (VK_SNAPSHOT, "PrintScreen"),
    (VK_SCROLL, "ScrollLock"),
];

fn function_key(vk: u32) -> bool {
    (VK_F1 as u32..=VK_F24 as u32).contains(&vk)
}

impl Hotkey {
    /// Wouldn't get in the way of ordinary typing.
    pub fn usable(self) -> bool {
        let alone =
            function_key(self.vk) || [VK_PAUSE, VK_SCROLL, VK_SNAPSHOT].contains(&(self.vk as u16));
        self.vk != 0 && (alone || self.mods & (MOD_CONTROL | MOD_ALT | MOD_WIN) != 0)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == OFF {
            return f.write_str("Off");
        }
        for (_, n) in MODS.iter().filter(|m| self.mods & m.0 != 0) {
            write!(f, "{n}+")?;
        }
        let vk = self.vk;
        if let Some(n) = NAMES.iter().find(|n| n.0 as u32 == vk) {
            f.write_str(n.1)
        } else if function_key(vk) {
            write!(f, "F{}", vk - VK_F1 as u32 + 1)
        } else {
            match char::from_u32(vk) {
                Some(c) if c.is_ascii_uppercase() || c.is_ascii_digit() => write!(f, "{c}"),
                _ => write!(f, "Key{vk}"),
            }
        }
    }
}

impl FromStr for Hotkey {
    type Err = String;

    fn from_str(s: &str) -> Result<Hotkey, String> {
        let bad = || format!("{s:?} is not a combination of keys");
        // The last three are what earlier versions saved.
        match s.trim().to_lowercase().as_str() {
            "off" | "" => return Ok(OFF),
            "altspace" => return "Alt+Space".parse(),
            "ctrlspace" => return "Ctrl+Space".parse(),
            "ctrlaltspace" => return "Ctrl+Alt+Space".parse(),
            _ => {}
        }
        let mut k = OFF;
        for part in s.split('+').map(str::trim) {
            if let Some(m) = MODS.iter().find(|m| m.1.eq_ignore_ascii_case(part)) {
                k.mods |= m.0;
                continue;
            }
            if k.vk != 0 {
                return Err(bad());
            }
            let up = part.to_ascii_uppercase();
            let number = |t: Option<&str>| t.and_then(|t| t.parse::<u32>().ok());
            k.vk = if let Some(n) = NAMES.iter().find(|n| n.1.eq_ignore_ascii_case(part)) {
                n.0 as u32
            } else if let [c] = up.as_bytes()
                && c.is_ascii_alphanumeric()
            {
                *c as u32
            } else if let Some(n) = number(up.strip_prefix('F')).filter(|n| (1..=24).contains(n)) {
                VK_F1 as u32 + n - 1
            } else if let Some(n) = number(up.strip_prefix("KEY")).filter(|n| (1..255).contains(n))
            {
                n
            } else {
                return Err(bad());
            };
        }
        if k.usable() { Ok(k) } else { Err(bad()) }
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Hotkey, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// The next keys pressed in the main window are to be chosen, rather than acted on.
pub static CAPTURE: AtomicBool = AtomicBool::new(false);
static CAUGHT: AtomicU32 = AtomicU32::new(0);

/// What was pressed while choosing.
pub fn caught() -> Option<Hotkey> {
    match CAUGHT.swap(0, SeqCst) {
        0 => None,
        v => Some(Hotkey {
            mods: v >> 16,
            vk: v & 0xffff,
        }),
    }
}

/// Takes a key while choosing. The keys that only go with others are waited for.
pub fn catch(vk: u32) {
    let alone = [
        VK_SHIFT,
        VK_CONTROL,
        VK_MENU,
        VK_LWIN,
        VK_RWIN,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_CAPITAL,
        VK_NUMLOCK,
    ];
    if vk == 0 || alone.contains(&(vk as u16)) {
        return;
    }
    let down = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
    let mut mods = 0;
    for (m, on) in [
        (MOD_CONTROL, down(VK_CONTROL)),
        (MOD_ALT, down(VK_MENU)),
        (MOD_SHIFT, down(VK_SHIFT)),
        (MOD_WIN, down(VK_LWIN) || down(VK_RWIN)),
    ] {
        if on {
            mods |= m;
        }
    }
    CAUGHT.store(mods << 16 | (vk & 0xffff), SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for k in SUGGESTED {
            assert_eq!(k.to_string().parse(), Ok(k));
        }
        for t in [
            "Off",
            "Ctrl+Alt+Space",
            "Win+Shift+9",
            "F12",
            "Ctrl+PageUp",
            "Alt+Key186",
        ] {
            let k: Hotkey = t.parse().unwrap();
            assert_eq!(k.to_string().parse(), Ok(k), "{t}");
        }
        let k: Hotkey = " ctrl + alt + q ".parse().unwrap();
        assert_eq!(k.to_string(), "Ctrl+Alt+Q");
        for (old, new) in [
            ("CtrlAltSpace", "Ctrl+Alt+Space"),
            ("AltSpace", "Alt+Space"),
        ] {
            assert_eq!(old.parse::<Hotkey>().unwrap().to_string(), new);
        }
        let json = serde_json::to_string(&SUGGESTED[0]).unwrap();
        assert_eq!(json, "\"Ctrl+Alt+Space\"");
    }

    #[test]
    fn refuses_keys_people_type_with() {
        for t in [
            "A",
            "Shift+A",
            "Space",
            "Ctrl",
            "Ctrl+A+B",
            "Ctrl+Nope",
            "Ctrl+F25",
            "+",
        ] {
            assert!(t.parse::<Hotkey>().is_err(), "{t}");
        }
    }
}
