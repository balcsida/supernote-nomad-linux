// SPDX-License-Identifier: Apache-2.0
//! What is typed on a keyboard with real keys (one over Bluetooth, say), from what a Wayland
//! compositor says of it: the keys go by the layout the compositor uses, and one that is held
//! repeats. [`crate::window`] does this for every [`crate::App`]; a program with a window of its
//! own hands its `wl_keyboard` events to a [`Typed`].

use crate::Key;
use kbvm::{lookup::LookupTable, syms, xkb::Context, GroupIndex, Keycode, Keysym, ModifierMask};
use std::{
    fs::File,
    os::fd::OwnedFd,
    os::unix::fs::FileExt,
    time::{Duration, Instant},
};

/// A keyboard's layout, and the key that is held on it.
#[derive(Default)]
pub struct Typed {
    /// The compositor's description of the layout, and that worked out: only once a key is
    /// pressed, as most starts of a program see none.
    keymap: Vec<u8>,
    table: Option<LookupTable>,
    group: GroupIndex,
    mods: ModifierMask,
    /// How long a key is held until it repeats, and the time between two repeats; no repeats if
    /// the compositor gave none.
    rate: Option<(Duration, Duration)>,
    /// The key that is held, what it types, and when it does so again.
    held: Option<(u32, Key, Instant)>,
}

impl Typed {
    /// `wl_keyboard.keymap`. The same one comes again and again: whenever a program starts to
    /// be typed into, and when another of the tablet's devices with keys was used in between.
    pub fn keymap(&mut self, fd: OwnedFd, size: u32) {
        let mut keymap = vec![0; size as usize];
        if let Err(e) = File::from(fd).read_exact_at(&mut keymap, 0) {
            return eprintln!("keyboard: its layout cannot be read: {e}");
        }
        self.layout(keymap);
    }

    fn layout(&mut self, keymap: Vec<u8>) {
        if keymap != self.keymap {
            (self.keymap, self.table, self.held) = (keymap, None, None);
        }
    }

    /// `wl_keyboard.modifiers`.
    pub fn modifiers(&mut self, pressed: u32, latched: u32, locked: u32, group: u32) {
        (self.mods, self.group) = (ModifierMask(pressed | latched | locked), GroupIndex(group));
    }

    /// `wl_keyboard.repeat_info`: repeats a second, and the milliseconds before the first.
    pub fn repeat_info(&mut self, rate: i32, delay: i32) {
        self.rate = (rate > 0).then(|| (Duration::from_millis(delay.max(0) as u64), Duration::from_secs(1) / rate as u32));
    }

    /// The key with this number (as `wl_keyboard.key` gives it) was pressed: what that types.
    pub fn press(&mut self, code: u32) -> Option<Key> {
        if self.table.is_none() {
            // The description ends with a zero byte.
            let text = self.keymap.strip_suffix(&[0]).unwrap_or(&self.keymap);
            // Without a layout that makes sense nothing is typed.
            match Context::default().keymap_from_bytes(Vec::new(), None, text) {
                Ok(keymap) => self.table = Some(keymap.to_builder().build_lookup_table()),
                Err(e) => eprintln!("keyboard: its layout: {e}"),
            }
        }
        let table = self.table.as_ref()?;
        let found = table.lookup(self.group, self.mods, Keycode::from_evdev(code)).with_ctrl_transform(false);
        // Together with Ctrl, Alt or the logo key a letter is an order, and there are none here.
        let order = self.mods.0 & (ModifierMask::CONTROL | ModifierMask::ALT | ModifierMask::SUPER).0 != 0;
        // shortcut: a dead key (an accent that waits for its letter) types nothing. The Hungarian
        // layout has them only for other languages' letters; feed them to kbvm's `compose` when a layout needs them.
        let key = found.into_iter().find_map(|sym| named(sym.keysym()).or(sym.char().filter(|c| !order && !c.is_control()).map(Key::Char)));
        // Shift and its like do not stop the key that is held.
        if let (Some(key), Some((delay, _)), true) = (key, self.rate, found.repeats()) {
            self.held = Some((code, key, Instant::now() + delay));
        }
        key
    }

    pub fn release(&mut self, code: u32) {
        self.held.take_if(|held| held.0 == code);
    }

    /// `wl_keyboard.leave`: what is typed from now on is another program's.
    pub fn leave(&mut self) {
        self.held = None;
    }

    /// How long until the held key types again; for ever if none is held.
    pub fn wait(&self) -> Option<Duration> {
        self.held.map(|held| held.2.saturating_duration_since(Instant::now()))
    }

    /// The held key, if it is time that it types again. However late this is asked, it is once:
    /// a page that took long to draw is not followed by all the keys of that time.
    pub fn again(&mut self) -> Option<Key> {
        let (now, (_, every)) = (Instant::now(), self.rate?);
        let held = self.held.as_mut().filter(|held| held.2 <= now)?;
        held.2 = now + every;
        Some(held.1)
    }
}

/// The keys that do something rather than write a letter, those of the number block among them.
fn named(sym: Keysym) -> Option<Key> {
    Some(match sym {
        syms::BackSpace => Key::Backspace,
        syms::Return | syms::KP_Enter => Key::Enter,
        syms::Tab | syms::ISO_Left_Tab | syms::KP_Tab => Key::Tab,
        syms::Escape => Key::Escape,
        syms::Left | syms::KP_Left => Key::Left,
        syms::Right | syms::KP_Right => Key::Right,
        syms::Up | syms::KP_Up => Key::Up,
        syms::Down | syms::KP_Down => Key::Down,
        syms::Home | syms::KP_Home => Key::Home,
        syms::End | syms::KP_End => Key::End,
        syms::Page_Up | syms::KP_Page_Up => Key::PageUp,
        syms::Page_Down | syms::KP_Page_Down => Key::PageDown,
        syms::Delete | syms::KP_Delete => Key::Delete,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few keys of the Hungarian layout, by the numbers the tablet knows them by, and 8.
    const HU: &str = r#"xkb_keymap {
        xkb_keycodes { <Q> = 24; <O2> = 34; <U2> = 51; <ESC> = 9; <LEFT> = 113; <KP1> = 87; <DEAD> = 13; <SHIFT> = 50; };
        xkb_types {
            virtual_modifiers NumLock = Mod2, LevelThree = Mod5;
            type "KEYPAD" { modifiers = NumLock; map[NumLock] = Level2; };
            type "FOUR" {
                modifiers = Shift+Lock+LevelThree;
                map[Shift] = Level2; map[Lock] = Level2; map[LevelThree] = Level3; map[Shift+LevelThree] = Level4;
            };
        };
        xkb_compat { };
        xkb_symbols {
            key <Q> { type = "FOUR", [ q, Q, backslash, Greek_OMEGA ] };
            key <O2> { type = "FOUR", [ odoubleacute, Odoubleacute, division, multiply ] };
            key <U2> { type = "FOUR", [ udoubleacute, Udoubleacute, currency, breve ] };
            key <DEAD> { type = "FOUR", [ 4, exclam, dead_breve, breve ] };
            key <KP1> { type = "KEYPAD", [ KP_End, KP_1 ] };
            key <ESC> { [ Escape ] };
            key <LEFT> { [ Left ] };
            key <SHIFT> { repeat = false, [ Shift_L ] };
        };
    };"#;

    fn keyboard() -> Typed {
        let mut keyboard = Typed::default();
        keyboard.layout([HU.as_bytes(), &[0]].concat());
        keyboard
    }

    #[test]
    fn keys_type_what_the_layout_says() {
        let mut keyboard = keyboard();
        let mut typed = |mods: ModifierMask, codes: &[u32]| {
            keyboard.modifiers(mods.0, 0, 0, 0);
            codes.iter().map(|&code| keyboard.press(code)).collect::<Vec<_>>()
        };
        let char = |letter| Some(Key::Char(letter));
        assert_eq!(typed(ModifierMask::NONE, &[16, 26, 43, 5, 1, 105, 79]), [char('q'), char('ő'), char('ű'), char('4'), Some(Key::Escape), Some(Key::Left), Some(Key::End)]);
        assert_eq!(typed(ModifierMask::SHIFT, &[16, 26, 43, 5]), [char('Q'), char('Ő'), char('Ű'), char('!')]);
        assert_eq!(typed(ModifierMask::MOD5, &[16, 5]), [char('\\'), None], "AltGr");
        assert_eq!(typed(ModifierMask::MOD2, &[79]), [char('1')], "the number block");
        // Orders to other programs are not typed, but a cursor key is one all the same.
        for order in [ModifierMask::CONTROL, ModifierMask::ALT, ModifierMask::SUPER] {
            assert_eq!(typed(order, &[16, 105]), [None, Some(Key::Left)]);
        }
        // Shift itself, and a key that is not in the layout.
        assert_eq!(typed(ModifierMask::NONE, &[42, 200]), [None, None]);
    }

    #[test]
    fn a_layout_that_makes_no_sense_types_nothing() {
        let mut keyboard = Typed::default();
        assert_eq!(keyboard.press(16), None);
        keyboard.layout(b"xkb_keymap { what?".to_vec());
        assert_eq!(keyboard.press(16), None);
        keyboard.layout(HU.into());
        assert_eq!(keyboard.press(16), Some(Key::Char('q')));
    }

    #[test]
    fn a_held_key_repeats_until_it_is_released() {
        let mut keyboard = keyboard();
        // The compositor has not said how fast: no repeats.
        keyboard.press(16);
        assert_eq!((keyboard.wait(), keyboard.again()), (None, None));
        keyboard.repeat_info(50, 30);
        keyboard.press(16);
        assert!(keyboard.wait().is_some_and(|wait| wait > Duration::from_millis(5)) && keyboard.again().is_none());
        // Late by many repeats: one comes, and the next in its time.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!((keyboard.wait(), keyboard.again()), (Some(Duration::ZERO), Some(Key::Char('q'))));
        assert!(keyboard.again().is_none() && keyboard.wait().is_some_and(|wait| wait <= Duration::from_millis(20)));
        // Shift does not stop it; the release of another key neither; the next key takes over.
        keyboard.press(42);
        keyboard.release(42);
        assert!(keyboard.wait().is_some());
        keyboard.press(26);
        keyboard.release(16);
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(keyboard.again(), Some(Key::Char('ő')));
        keyboard.release(26);
        assert_eq!((keyboard.wait(), keyboard.again()), (None, None));
        // The same layout again (another device was used in between) changes nothing; another program's turn does.
        keyboard.press(26);
        keyboard.layout([HU.as_bytes(), &[0]].concat());
        assert!(keyboard.wait().is_some());
        keyboard.leave();
        assert_eq!(keyboard.wait(), None);
    }
}
