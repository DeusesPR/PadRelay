//! Shared action IDs for layouts, editor choices, preview and gameplay.
//! Files use stable names. Compact indices stay inside the running process.

pub const EDITOR: u8 = 18;
pub const MOUSE: u8 = 19;
pub const KEYBOARD: u8 = 26;
pub const LEGACY_END: u8 = 139;
pub const KEYBOARD_END: u8 = 148;
pub const TOGGLE_OSK: u8 = 148;
pub const OPEN_BIG_PICTURE: u8 = 149;
pub const OPEN_APP: u8 = 150;
// Store overlay shortcuts as editable key pairs, just like keyboard capture.
pub const STEAM_OVERLAY: (u8, u8) = (29, 31);
pub const GAME_BAR: (u8, u8) = (53, 139);
pub const XBOX_MASK: u64 = (1 << 18) - 2;

pub const fn is_mouse(id: u8) -> bool {
    id >= MOUSE && id < KEYBOARD
}

pub const fn is_keyboard(id: u8) -> bool {
    id >= KEYBOARD && id < KEYBOARD_END
}

pub const fn is_padrelay(id: u8) -> bool {
    id == EDITOR || id == TOGGLE_OSK || id == OPEN_BIG_PICTURE || id == OPEN_APP
}

pub const fn is_desktop(id: u8) -> bool {
    (id >= MOUSE && id < KEYBOARD_END) || id == TOGGLE_OSK
}

pub const fn is_v2_only(id: u8) -> bool {
    id >= LEGACY_END
}

macro_rules! actions {
    ($(($id:literal, $label:literal, $vk:literal)),+ $(,)?) => {
        pub const IDS: [&str; 151] = [$($id),+];
        pub const LABELS: [&str; IDS.len()] = [$($label),+];
        pub const VKS: [u8; IDS.len()] = [$($vk),+];
    };
}

actions! {
    ("", "Unassigned", 0),
    ("a", "Xbox A", 0),
    ("b", "Xbox B", 0),
    ("x", "Xbox X", 0),
    ("y", "Xbox Y", 0),
    ("lb", "Xbox LB", 0),
    ("rb", "Xbox RB", 0),
    ("ls", "Xbox Left Stick Click", 0),
    ("rs", "Xbox Right Stick Click", 0),
    ("back", "Xbox View", 0),
    ("start", "Xbox Menu", 0),
    ("guide", "Xbox Guide", 0),
    ("up", "Xbox D-pad Up", 0),
    ("down", "Xbox D-pad Down", 0),
    ("left", "Xbox D-pad Left", 0),
    ("right", "Xbox D-pad Right", 0),
    ("lt", "Xbox LT", 0),
    ("rt", "Xbox RT", 0),
    ("open-editor", "Open PadRelay editor", 0),
    ("mouse-left", "Mouse left", 0),
    ("mouse-right", "Mouse right", 0),
    ("mouse-middle", "Mouse middle", 0),
    ("mouse-back", "Mouse back", 0),
    ("mouse-forward", "Mouse forward", 0),
    ("wheel-up", "Mouse wheel up", 0),
    ("wheel-down", "Mouse wheel down", 0),
    ("key-32", "Key Space", 32),
    ("key-13", "Key Enter", 13),
    ("key-27", "Key Escape", 27),
    ("key-9", "Key Tab", 9),
    ("key-8", "Key Backspace", 8),
    ("key-160", "Key Left Shift", 160),
    ("key-161", "Key Right Shift", 161),
    ("key-162", "Key Left Ctrl", 162),
    ("key-163", "Key Right Ctrl", 163),
    ("key-164", "Key Left Alt", 164),
    ("key-165", "Key Right Alt", 165),
    ("key-38", "Key Up", 38),
    ("key-40", "Key Down", 40),
    ("key-37", "Key Left", 37),
    ("key-39", "Key Right", 39),
    ("key-45", "Key Insert", 45),
    ("key-46", "Key Delete", 46),
    ("key-36", "Key Home", 36),
    ("key-35", "Key End", 35),
    ("key-33", "Key Page Up", 33),
    ("key-34", "Key Page Down", 34),
    ("key-65", "Key A", 65),
    ("key-66", "Key B", 66),
    ("key-67", "Key C", 67),
    ("key-68", "Key D", 68),
    ("key-69", "Key E", 69),
    ("key-70", "Key F", 70),
    ("key-71", "Key G", 71),
    ("key-72", "Key H", 72),
    ("key-73", "Key I", 73),
    ("key-74", "Key J", 74),
    ("key-75", "Key K", 75),
    ("key-76", "Key L", 76),
    ("key-77", "Key M", 77),
    ("key-78", "Key N", 78),
    ("key-79", "Key O", 79),
    ("key-80", "Key P", 80),
    ("key-81", "Key Q", 81),
    ("key-82", "Key R", 82),
    ("key-83", "Key S", 83),
    ("key-84", "Key T", 84),
    ("key-85", "Key U", 85),
    ("key-86", "Key V", 86),
    ("key-87", "Key W", 87),
    ("key-88", "Key X", 88),
    ("key-89", "Key Y", 89),
    ("key-90", "Key Z", 90),
    ("key-48", "Key 0", 48),
    ("key-49", "Key 1", 49),
    ("key-50", "Key 2", 50),
    ("key-51", "Key 3", 51),
    ("key-52", "Key 4", 52),
    ("key-53", "Key 5", 53),
    ("key-54", "Key 6", 54),
    ("key-55", "Key 7", 55),
    ("key-56", "Key 8", 56),
    ("key-57", "Key 9", 57),
    ("key-112", "Key F1", 112),
    ("key-113", "Key F2", 113),
    ("key-114", "Key F3", 114),
    ("key-115", "Key F4", 115),
    ("key-116", "Key F5", 116),
    ("key-117", "Key F6", 117),
    ("key-118", "Key F7", 118),
    ("key-119", "Key F8", 119),
    ("key-120", "Key F9", 120),
    ("key-121", "Key F10", 121),
    ("key-122", "Key F11", 122),
    ("key-123", "Key F12", 123),
    ("key-124", "Key F13", 124),
    ("key-125", "Key F14", 125),
    ("key-126", "Key F15", 126),
    ("key-127", "Key F16", 127),
    ("key-128", "Key F17", 128),
    ("key-129", "Key F18", 129),
    ("key-130", "Key F19", 130),
    ("key-131", "Key F20", 131),
    ("key-132", "Key F21", 132),
    ("key-133", "Key F22", 133),
    ("key-134", "Key F23", 134),
    ("key-135", "Key F24", 135),
    ("key-96", "Key Numpad 0", 96),
    ("key-97", "Key Numpad 1", 97),
    ("key-98", "Key Numpad 2", 98),
    ("key-99", "Key Numpad 3", 99),
    ("key-100", "Key Numpad 4", 100),
    ("key-101", "Key Numpad 5", 101),
    ("key-102", "Key Numpad 6", 102),
    ("key-103", "Key Numpad 7", 103),
    ("key-104", "Key Numpad 8", 104),
    ("key-105", "Key Numpad 9", 105),
    ("key-106", "Key Numpad *", 106),
    ("key-107", "Key Numpad +", 107),
    ("key-108", "Key Numpad Separator", 108),
    ("key-109", "Key Numpad -", 109),
    ("key-110", "Key Numpad .", 110),
    ("key-111", "Key Numpad /", 111),
    ("key-20", "Key Caps Lock", 20),
    ("key-19", "Key Pause", 19),
    ("key-144", "Key Num Lock", 144),
    ("key-145", "Key Scroll Lock", 145),
    ("key-93", "Key Menu", 93),
    ("key-186", "Key ;", 186),
    ("key-187", "Key =", 187),
    ("key-188", "Key ,", 188),
    ("key-189", "Key -", 189),
    ("key-190", "Key .", 190),
    ("key-191", "Key /", 191),
    ("key-192", "Key Grave", 192),
    ("key-219", "Key [", 219),
    ("key-220", "Key \\", 220),
    ("key-221", "Key ]", 221),
    ("key-222", "Key '", 222),
    ("key-91", "Key Left Win", 91),
    ("key-92", "Key Right Win", 92),
    ("key-173", "Key Volume Mute", 173),
    ("key-174", "Key Volume Down", 174),
    ("key-175", "Key Volume Up", 175),
    ("key-176", "Key Media Next", 176),
    ("key-177", "Key Media Previous", 177),
    ("key-178", "Key Media Stop", 178),
    ("key-179", "Key Media Play/Pause", 179),
    ("toggle-osk", "On-Screen Keyboard (Windows)", 0),
    ("open-big-picture", "Open Steam Big Picture", 0),
    ("open-app", "Open local app", 0),
}

pub fn index(id: &str) -> Option<u8> {
    IDS.iter().position(|&name| name == id).map(|n| n as u8)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outputs([u64; IDS.len().div_ceil(64)]);
impl Outputs {
    pub fn pair(primary: u8, secondary: u8) -> Self {
        let mut mask = Self::default();
        for n in [primary as usize, secondary as usize] {
            if n > 0 && n < IDS.len() {
                mask.0[n / 64] |= 1 << (n % 64);
            }
        }
        mask
    }

    #[inline]
    pub fn low(self) -> u64 {
        self.0[0]
    }

    pub fn contains(self, id: u8) -> bool {
        let n = id as usize;
        n < IDS.len() && self.0[n / 64] & (1 << (n % 64)) != 0
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub fn iter(self) -> impl Iterator<Item = u8> {
        self.0
            .into_iter()
            .enumerate()
            .flat_map(|(index, mut word)| {
                std::iter::from_fn(move || {
                    if word == 0 {
                        return None;
                    }
                    let n = word.trailing_zeros();
                    word &= word - 1;
                    Some((index * 64 + n as usize) as u8)
                })
            })
    }
}
impl std::ops::BitOrAssign for Outputs {
    fn bitor_assign(&mut self, other: Self) {
        for (dst, src) in self.0.iter_mut().zip(other.0) {
            *dst |= src;
        }
    }
}
impl std::ops::BitOr for Outputs {
    type Output = Self;
    fn bitor(mut self, other: Self) -> Self {
        self |= other;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_ids_cross_word_boundaries_without_collisions() {
        assert_eq!(&IDS[..18], &crate::layout::OUTPUTS[..18]);
        assert_eq!(IDS[OPEN_APP as usize], "open-app");
        for ((key, modifier), keys) in [(STEAM_OVERLAY, (9, 160)), (GAME_BAR, (71, 91))] {
            assert_eq!((VKS[key as usize], VKS[modifier as usize]), keys);
        }
        assert_eq!(IDS[EDITOR as usize], "open-editor");
        assert_eq!(IDS[TOGGLE_OSK as usize], "toggle-osk");
        assert_eq!(IDS[OPEN_BIG_PICTURE as usize], "open-big-picture");
        let mut all = Outputs::default();
        for (n, id) in IDS.iter().enumerate().skip(1) {
            assert_eq!(index(id), Some(n as u8));
            if is_keyboard(n as u8) {
                assert_eq!(*id, format!("key-{}", VKS[n]));
            } else {
                assert_eq!(VKS[n], 0);
            }
            let pair = Outputs::pair(n as u8, (IDS.len() - n) as u8);
            assert!(pair.contains(n as u8));
            all |= pair;
        }
        assert_eq!(
            all.iter().collect::<Vec<_>>(),
            (1..IDS.len() as u8).collect::<Vec<_>>()
        );
        assert!(Outputs::pair(0, 255).is_empty());
    }
}
