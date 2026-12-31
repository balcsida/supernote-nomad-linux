// SPDX-License-Identifier: Apache-2.0
//! Places in a book as KOReader writes them, "/body/DocFragment[12]/body[1]/div[1]/p[34]/text()[1].57":
//! the 12th file of the book's reading order, in it the way down to a run of text, and how many
//! letters of that come before the place. The rules are those of its engine, crengine
//! (`lvtinydom.cpp`, `lvxml.cpp`): `[n]` counts what has the same name under the same parent, from
//! 1, and may be left out for the first; a run of text goes from tag to tag; white space in it is
//! one space however long; one that is nothing but white space is none at the beginning of a block.
//!
//! shortcut: the book's CSS is not looked at, which can make a block of anything, or keep its white
//! space; a text longer than 8192 letters, which crengine cuts in parts, is one here. The place is
//! then off by some words, or that of what is around it.

use std::collections::HashMap;

/// An element that is open: the way to it (none outside the body), and what was met in it.
struct Open {
    name: String,
    path: String,
    names: HashMap<String, usize>,
    texts: usize,
    /// Nothing is in it yet, and it is a block: white space here is no text.
    bare: bool,
    pre: bool,
}

/// The run of text being read: its letters so far as crengine counts them.
struct Run {
    letters: usize,
    space: bool,
    /// Its number in `Trail::nodes`, once it says something.
    node: Option<usize>,
}

/// Where in a chapter's XHTML its counted things (see `epub::Block`) begin.
#[derive(Default)]
pub struct Trail {
    open: Vec<Open>,
    run: Option<Run>,
    /// Elements and runs of text: the way to each, and the number of the first thing in it or after it.
    nodes: Vec<(String, usize)>,
    /// Things in their order: the number, the node, the letters before it there.
    starts: Vec<(usize, usize, usize)>,
}

/// Elements that have no end tag when a book writes them as HTML does.
const VOID: [&str; 11] = ["area", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "wbr"];

impl Trail {
    /// An element begins, before thing number `next`. `block`: it stands for itself, not in a line.
    pub fn open(&mut self, name: &str, block: bool, next: usize) {
        self.cut();
        let path = match self.open.last_mut() {
            Some(parent) if !parent.path.is_empty() => {
                parent.bare = false;
                let count = parent.names.entry(name.to_string()).or_default();
                *count += 1;
                format!("{}/{name}[{count}]", parent.path)
            }
            _ if name == "body" => "body[1]".to_string(),
            _ => String::new(),
        };
        if !path.is_empty() {
            self.nodes.push((path.clone(), next));
        }
        let pre = name == "pre" || self.open.last().is_some_and(|parent| parent.pre);
        self.open.push(Open { name: name.to_string(), path, names: HashMap::new(), texts: 0, bare: block && !pre, pre });
    }

    /// The element that was just opened is thing number `item`: a picture, a line across.
    pub fn is(&mut self, item: usize) {
        if let Some(node) = self.nodes.len().checked_sub(1) {
            self.begin(item, node, 0);
        }
    }

    /// The end of the element just opened if it can have nothing in it.
    pub fn empty(&mut self, name: &str, empty: bool) {
        if empty || VOID.contains(&name) {
            self.open.pop();
        }
    }

    pub fn close(&mut self, name: &str) {
        self.cut();
        if let Some(at) = self.open.iter().rposition(|open| open.name == name) {
            self.open.truncate(at);
        }
    }

    /// The run of text ends: at a tag, or at a comment.
    pub fn cut(&mut self) {
        if let (Some(run), Some(open)) = (self.run.take(), self.open.last_mut()) {
            if run.node.is_some() || !open.bare {
                open.texts += 1;
                open.bare = false;
            }
        }
    }

    /// A letter of text, before thing number `next`; `entity`: it was written as one. Returns how
    /// many letters of its run come before it.
    pub fn letter(&mut self, letter: char, entity: bool, next: usize) -> usize {
        let Some(open) = self.open.last() else { return 0 };
        let run = self.run.get_or_insert(Run { letters: 0, space: false, node: None });
        let space = matches!(letter, ' ' | '\t' | '\r' | '\n') && !entity;
        let before = run.letters;
        if !(space && run.space && !open.pre) {
            run.letters += 1;
        }
        run.space = space;
        if !space && run.node.is_none() && !open.path.is_empty() {
            self.nodes.push((format!("{}/text()[{}]", open.path, open.texts + 1), next));
            run.node = Some(self.nodes.len() - 1);
        }
        before
    }

    /// Thing number `item` begins in this run of text, after `letters` of it.
    pub fn word(&mut self, item: usize, letters: usize) {
        if let Some(node) = self.run.as_ref().and_then(|run| run.node) {
            self.begin(item, node, letters);
        }
    }

    fn begin(&mut self, item: usize, node: usize, letters: usize) {
        // Words that came to nothing (a paragraph of blanks) had numbers that others have now.
        while self.starts.last().is_some_and(|last| last.0 >= item) {
            self.starts.pop();
        }
        self.starts.push((item, node, letters));
    }

    /// The way to thing number `item`, from the file's body on.
    pub fn way(&self, item: usize) -> Option<String> {
        let (_, node, letters) = self.starts[..self.starts.partition_point(|start| start.0 <= item)].last()?;
        Some(format!("{}.{letters}", self.nodes[*node].0))
    }

    /// The number of the thing at the end of `way`, or of the first one in what is left of it when
    /// steps are taken back until there is something.
    pub fn item(&self, way: &str) -> Option<usize> {
        let (steps, letters) = way.rsplit_once('.').and_then(|(steps, letters)| Some((steps, letters.parse().ok()?))).unwrap_or((way, 0));
        let mut steps: Vec<String> = steps.split('/').filter(|step| !step.is_empty()).map(|step| if step.ends_with(']') { step.to_string() } else { format!("{step}[1]") }).collect();
        while !steps.is_empty() {
            let path = steps.join("/");
            if let Some(node) = self.nodes.iter().position(|node| node.0 == path) {
                let there = self.starts.iter().rfind(|start| start.1 == node && start.2 <= letters);
                return Some(there.map_or(self.nodes[node].1, |start| start.0));
            }
            steps.pop();
        }
        None
    }
}

/// The number of the file in reading order (from 1) and the way in it.
pub fn split(pointer: &str) -> Option<(usize, &str)> {
    let rest = pointer.strip_prefix("/body/DocFragment")?;
    let (number, way) = match rest.strip_prefix('[') {
        Some(rest) => rest.split_once(']').and_then(|(number, way)| Some((number.parse().ok()?, way)))?,
        None => (1, rest),
    };
    Some((number, way))
}
