// SPDX-License-Identifier: Apache-2.0
//! What can be set of how a page looks: one table that the panel is drawn from, the files are
//! read and written by, and `layout` asks.

/// One thing that can be set, in the order of [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    /// The text size, in half points.
    Size,
    /// White at the sides, and above and below, in millimetres; 0: what suits the screen.
    Sides,
    Ends,
    /// From one line to the next, in percent of the text size.
    Lines,
    /// White between two paragraphs, in percent of a line.
    Apart,
    /// Two columns on a lying screen; lines flush at the right too; words divided; bold and italic letters;
    /// letters with soft (grey) edges.
    Columns,
    Flush,
    Divide,
    Faces,
    Smooth,
}

pub struct Kind {
    pub set: Set,
    /// Its name in the files, and on the screen.
    pub name: &'static str,
    pub label: &'static str,
    least: i32,
    most: i32,
    step: i32,
    usual: i32,
}

const fn steps(set: Set, name: &'static str, label: &'static str, [least, most, step, usual]: [i32; 4]) -> Kind {
    Kind { set, name, label, least, most, step, usual }
}

const fn switch(set: Set, name: &'static str, label: &'static str, usual: i32) -> Kind {
    Kind { set, name, label, least: 0, most: 1, step: 1, usual }
}

pub const KINDS: [Kind; 10] = [
    steps(Set::Size, "half_points", "Text size", [12, 48, 1, 21]),
    steps(Set::Sides, "sides", "Side margin", [0, 41, 2, 0]),
    steps(Set::Ends, "ends", "Top/bottom margin", [0, 41, 2, 0]),
    steps(Set::Lines, "lines", "Line spacing", [100, 220, 5, 145]),
    steps(Set::Apart, "apart", "Paragraph spacing", [0, 200, 25, 0]),
    switch(Set::Columns, "columns", "Two columns in landscape", 0),
    switch(Set::Flush, "flush", "Justify text", 1),
    switch(Set::Divide, "divide", "Hyphenation", 1),
    switch(Set::Faces, "faces", "Bold and italics", 1),
    // (Files with "smooth" are from when it was on for everybody, chosen or not: not read any more.)
    switch(Set::Smooth, "smoothing", "Font smoothing", 0),
];

impl Kind {
    pub fn is_switch(&self) -> bool {
        self.most == 1
    }

    pub fn is_margin(&self) -> bool {
        matches!(self.set, Set::Sides | Set::Ends)
    }
}

/// The value of each of [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style([i32; KINDS.len()]);

impl Default for Style {
    fn default() -> Self {
        Self(std::array::from_fn(|n| KINDS[n].usual))
    }
}

impl Style {
    pub fn get(&self, set: Set) -> i32 {
        self.0[set as usize]
    }

    pub fn on(&self, set: Set) -> bool {
        self.get(set) != 0
    }

    /// The same with `set` at `value`, or as near to it as it goes.
    pub fn with(mut self, set: Set, value: i32) -> Self {
        let kind = &KINDS[set as usize];
        self.0[set as usize] = value.clamp(kind.least, kind.most);
        self
    }

    /// One step up or down from here, if there is one. A margin that suits the screen steps from
    /// the 11 mm that it about is, and never back to it: that is what "Set all to default" is for.
    pub fn step(self, set: Set, up: bool) -> Option<Self> {
        let kind = &KINDS[set as usize];
        let margin = kind.is_margin();
        let from = if margin && !self.on(set) { 11 } else { self.get(set) };
        let to = from + if up { kind.step } else { -kind.step };
        (kind.least + margin as i32..=kind.most).contains(&to).then(|| self.with(set, to))
    }

    /// The value in words.
    pub fn shown(&self, set: Set) -> String {
        let value = self.get(set);
        match set {
            Set::Size => format!("{}{} pt", value / 2, if value % 2 > 0 { ".5" } else { "" }),
            Set::Sides | Set::Ends if value == 0 => "Default".into(),
            Set::Sides | Set::Ends => format!("{value} mm"),
            Set::Apart if value == 0 => "None".into(),
            _ => format!("{value} %"),
        }
    }

    /// The text size in the panel's pixels, 300 to the inch.
    pub fn px(&self) -> i32 {
        (self.get(Set::Size) * 300 + 72) / 144
    }

    /// Takes over a line of a file, if it is one of these.
    pub fn read(&mut self, name: &str, value: &str) {
        if let (Some(kind), Ok(value)) = (KINDS.iter().find(|kind| kind.name == name), value.parse()) {
            *self = self.with(kind.set, value);
        }
    }

    /// The lines for a file.
    pub fn lines(&self) -> String {
        KINDS.iter().map(|kind| format!("{}={}\n", kind.name, self.get(kind.set))).collect()
    }
}
