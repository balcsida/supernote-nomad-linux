// SPDX-License-Identifier: Apache-2.0
//! A mouse (one over Bluetooth, say) for programs that know fingers: its left button is a finger, its
//! wheel turns pages. [`crate::window`] does this for every [`crate::App`]; a program with a window of
//! its own hands its `wl_pointer` events to a [`Mouse`].
//!
//! The arrow is there only once the mouse moves: sway tells of a pointer also where there is none but
//! the pen, which must not change the screen by hovering. It goes when sway hides the pointer.

use crate::{window, Key};
use std::{io::Write, os::fd::AsFd};
use wayland_client::{
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_pointer::{Axis, ButtonState, Event, WlPointer},
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
    Dispatch, QueueHandle, WEnum,
};

/// The number of the finger that the button is: a touch screen counts its own from 0.
pub const FINGER: i32 = -1;
/// The number of the left button (BTN_LEFT), and what one step of a wheel is worth.
const LEFT: u32 = 0x110;
const STEP: f64 = 15.0;
/// The arrow's picture is a square with sides that long: 4 mm.
const SIDE: i32 = 48;

/// What the mouse does, in a finger's words and a keyboard's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Down((i32, i32)),
    Motion((i32, i32)),
    Up,
    /// The pointer was taken away with the button down.
    Cancel,
    Key(Key),
}

pub struct Mouse {
    compositor: WlCompositor,
    shm: WlShm,
    /// Made when the mouse first moves.
    arrow: Option<(WlSurface, WlBuffer)>,
    hand: Hand,
}

/// Where the mouse is and what is held on it.
#[derive(Default)]
struct Hand {
    at: (i32, i32),
    down: bool,
    wheel: f64,
    /// The pointer's last coming in, which the arrow is asked for with; and whether it was.
    serial: u32,
    shown: bool,
}

impl Mouse {
    pub fn new(compositor: WlCompositor, shm: WlShm) -> Self {
        Self { compositor, shm, arrow: None, hand: Hand::default() }
    }

    /// Takes one event of the pointer, on a screen with `scale` pixels to one of the compositor's.
    pub fn event<S>(&mut self, pointer: &WlPointer, event: &Event, scale: i32, qh: &QueueHandle<S>) -> Option<Does>
    where
        S: Dispatch<WlSurface, ()> + Dispatch<WlBuffer, ()> + Dispatch<WlShmPool, ()> + 'static,
    {
        let does = self.hand.event(event, scale);
        match event {
            Event::Motion { .. } if !self.hand.shown => {
                self.hand.shown = true;
                if self.arrow.is_none() {
                    self.arrow = picture(&self.shm, qh).map(|buffer| (self.compositor.create_surface(qh, ()), buffer));
                }
                if let Some((surface, buffer)) = &self.arrow {
                    pointer.set_cursor(self.hand.serial, Some(surface), 0, 0);
                    surface.attach(Some(buffer), 0, 0);
                    surface.set_buffer_scale(scale);
                    surface.damage_buffer(0, 0, SIDE, SIDE);
                    surface.commit();
                }
            }
            // Else sway would show it again when the pen comes near.
            Event::Leave { .. } => {
                if let Some((surface, _)) = &self.arrow {
                    surface.attach(None, 0, 0);
                    surface.commit();
                }
            }
            _ => {}
        }
        does
    }
}

impl Hand {
    fn event(&mut self, event: &Event, scale: i32) -> Option<Does> {
        let place = |x: f64, y: f64| ((x * scale as f64) as i32, (y * scale as f64) as i32);
        match *event {
            Event::Enter { serial, surface_x, surface_y, .. } => {
                (self.serial, self.shown, self.at) = (serial, false, place(surface_x, surface_y));
                None
            }
            Event::Leave { .. } => std::mem::take(&mut self.down).then_some(Does::Cancel),
            Event::Motion { surface_x, surface_y, .. } => {
                self.at = place(surface_x, surface_y);
                self.down.then_some(Does::Motion(self.at))
            }
            Event::Button { button: LEFT, state: WEnum::Value(ButtonState::Pressed), .. } => {
                self.down = true;
                Some(Does::Down(self.at))
            }
            Event::Button { button: LEFT, state: WEnum::Value(ButtonState::Released), .. } => std::mem::take(&mut self.down).then_some(Does::Up),
            // Fine wheels send a step in many parts.
            Event::Axis { axis: WEnum::Value(Axis::VerticalScroll), value, .. } => {
                self.wheel += value;
                (self.wheel.abs() >= STEP).then(|| Does::Key(if std::mem::take(&mut self.wheel) > 0.0 { Key::PageDown } else { Key::PageUp }))
            }
            _ => None,
        }
    }
}

/// The arrow: black in a white edge, so that it is seen on a black button, too.
fn arrow() -> Vec<u32> {
    // A triangle with its tip at the top left, its left side upright.
    let inside = |x: i32, y: i32| x >= 0 && x <= y && 3 * x + 7 * y <= 7 * SIDE;
    let black = |x: i32, y: i32| (-3..=3).all(|by| inside(x + by, y) && inside(x, y + by));
    let dot = |x, y| if black(x, y) { 0xff00_0000 } else if inside(x, y) { 0xffff_ffff } else { 0 };
    (0..SIDE * SIDE).map(|n| dot(n % SIDE, n / SIDE)).collect()
}

fn picture<S: Dispatch<WlBuffer, ()> + Dispatch<WlShmPool, ()> + 'static>(shm: &WlShm, qh: &QueueHandle<S>) -> Option<WlBuffer> {
    let bytes: Vec<u8> = arrow().into_iter().flat_map(u32::to_ne_bytes).collect();
    let mut file = window::memory(c"arrow")?;
    file.write_all(&bytes).ok()?;
    let pool = shm.create_pool(file.as_fd(), bytes.len() as i32, qh, ());
    let buffer = pool.create_buffer(0, SIDE, SIDE, SIDE * 4, Format::Argb8888, qh, ());
    pool.destroy();
    Some(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_is_a_finger_and_the_wheel_turns_pages() {
        let mut hand = Hand::default();
        let button = |button, state| Event::Button { serial: 1, time: 0, button, state: WEnum::Value(state) };
        let wheel = |value| Event::Axis { time: 0, axis: WEnum::Value(Axis::VerticalScroll), value };
        let motion = |surface_x, surface_y| Event::Motion { time: 0, surface_x, surface_y };
        let mut said = |event| hand.event(&event, 2);
        // Without the button held it only moves; the right button is nothing.
        assert_eq!((said(motion(10.5, 20.0)), said(button(0x111, ButtonState::Pressed))), (None, None));
        assert_eq!(said(button(LEFT, ButtonState::Pressed)), Some(Does::Down((21, 40))));
        assert_eq!(said(motion(11.0, 21.0)), Some(Does::Motion((22, 42))));
        // Let go once, however often it is said.
        assert_eq!((said(button(LEFT, ButtonState::Released)), said(button(LEFT, ButtonState::Released))), (Some(Does::Up), None));
        // One page for a step, in one part or in many.
        assert_eq!((said(wheel(15.0)), said(wheel(-15.0))), (Some(Does::Key(Key::PageDown)), Some(Does::Key(Key::PageUp))));
        assert_eq!([said(wheel(6.0)), said(wheel(6.0)), said(wheel(6.0)), said(wheel(6.0))], [None, None, Some(Does::Key(Key::PageDown)), None]);
    }

    #[test]
    fn the_arrow_has_a_black_heart_and_a_white_edge() {
        let (arrow, at) = (arrow(), |x: i32, y: i32| (y * SIDE + x) as usize);
        assert_eq!((arrow[at(0, 0)], arrow[at(5, 20)], arrow[at(SIDE - 1, 0)]), (0xffff_ffff, 0xff00_0000, 0));
    }
}
