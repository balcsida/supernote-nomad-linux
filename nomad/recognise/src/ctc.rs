//! Reads text out of what the model says about each narrow strip ("frame") of a line.
use crate::words::Words;

/// Chances of every letter in every frame: `frames` rows of `letters.len() + 1`; number 0 is "no new letter".
pub struct Chances<'a> {
    pub rows: &'a [f32],
    pub letters: &'a [char],
    pub words: &'a Words,
}

/// A word with the frames it covers and its other readings, likeliest first.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub from: usize,
    pub to: usize,
    pub readings: Vec<(String, f32)>,
}

/// A beginning of the text, and how good it is.
#[derive(Clone)]
struct Start {
    /// The numbers of its letters and the frame each came in.
    text: Vec<(u16, u32)>,
    /// Its chance if the last frame was "no new letter", and if it was the last letter again.
    rest: f32,
    letter: f32,
    /// What the word list has to say about it: the finished words, and the one being written.
    done: f32,
    now: f32,
    /// Where the word being written stands in the word list; nothing if it is not on it.
    node: Option<u32>,
}

const WIDTH: usize = 40;

/// How much the word list counts next to the picture; `unknown` is what a word that is not on it costs.
/// Tuned on half of the test lines.
fn weigh(log: f32) -> f32 { 0.4 * (log + 8.0) }

impl Chances<'_> {
    fn row(&self, frame: usize) -> &[f32] {
        let wide = self.letters.len() + 1;
        &self.rows[frame * wide..][..wide]
    }

    fn unknown(&self, letters: usize) -> f32 { if self.words.is_empty() { 0.0 } else { -3.0 - letters as f32 } }

    /// The words of the line, each with at most `most` readings.
    pub fn words(&self, most: usize) -> Vec<Found> {
        let frames = self.rows.len() / (self.letters.len() + 1);
        let Some(line) = self.search(0, frames, true).into_iter().next() else { return vec![] };
        // The frames a word covers reach halfway to its neighbours.
        let mut spans: Vec<(usize, usize)> = vec![];
        let mut open = false;
        for &(n, frame) in &line.text {
            let frame = frame as usize;
            if self.letters[n as usize - 1] == ' ' { open = false; continue }
            if open { spans.last_mut().unwrap().1 = frame + 1 } else { spans.push((frame, frame + 1)); open = true }
        }
        let texts: Vec<String> = line.text.iter().map(|&(n, _)| self.letters[n as usize - 1]).collect::<String>().split(' ').filter(|w| !w.is_empty()).map(Into::into).collect();
        (0..spans.len()).map(|i| {
            let from = if i == 0 { 0 } else { (spans[i - 1].1 + spans[i].0).div_ceil(2) };
            let to = spans.get(i + 1).map_or(frames, |next| (spans[i].1 + next.0).div_ceil(2));
            let found = self.search(from, to, false);
            let score = |s: &Start| (s.rest + s.letter).ln() + s.done;
            let top = found.first().map_or(0.0, score);
            let all: f32 = found.iter().map(|s| (score(s) - top).exp()).sum();
            let mut readings: Vec<(String, f32)> = found.iter().map(|s| (s.text.iter().map(|&(n, _)| self.letters[n as usize - 1]).collect::<String>(), (score(s) - top).exp() / all)).collect();
            // The whole line knows best which one is right.
            let own = readings.iter().position(|r| r.0 == texts[i]).map_or((texts[i].clone(), 0.0), |n| readings.remove(n));
            readings.insert(0, own);
            readings.truncate(most);
            readings.retain(|r| r.0 == texts[i] || r.1 > 0.002);
            Found { from: spans[i].0, to: spans[i].1, readings }
        }).collect()
    }

    /// `start` with one more letter.
    fn longer(&self, start: &Start, n: u16, frame: usize) -> Start {
        let mut next = Start { text: start.text.clone(), rest: 0.0, letter: 0.0, ..*start };
        next.text.push((n, frame as u32));
        let letter = self.letters[n as usize - 1];
        if letter.is_alphabetic() || (letter == '\'' && start.node != Some(0)) {
            // Lower case letters are looked up; "ẞ" and the like have more than one and are not on the list.
            next.node = start.node.and_then(|at| self.words.next(at, letter.to_lowercase().next()?));
            next.now = match next.node { Some(at) => weigh(self.words.best(at)), None => self.unknown(self.word(&next.text)) };
        } else {
            next.done += self.finish(start);
            next.now = 0.0;
            next.node = Some(0);
        }
        next
    }
    /// How many letters the last word of `text` has.
    fn word(&self, text: &[(u16, u32)]) -> usize { text.iter().rev().take_while(|(n, _)| self.letters[*n as usize - 1].is_alphabetic()).count() }
    /// What the word list says of the last word of `start`, now that it is finished.
    fn finish(&self, start: &Start) -> f32 {
        match (start.node, self.word(&start.text)) {
            (_, 0) => 0.0,
            (Some(at), long) => self.words.ends(at).map_or(self.unknown(long), weigh).max(self.unknown(long)),
            (None, long) => self.unknown(long),
        }
    }

    /// The best texts of a stretch of frames, best first; `done` holds all the word list says.
    fn search(&self, from: usize, to: usize, spaces: bool) -> Vec<Start> {
        let score = |s: &Start| (s.rest + s.letter).max(f32::MIN_POSITIVE).ln() + s.done + s.now;
        let mut beam = vec![Start { text: vec![], rest: 1.0, letter: 0.0, done: 0.0, now: 0.0, node: Some(0) }];
        for frame in from..to {
            let row = self.row(frame);
            let likely: Vec<u16> = (1..row.len()).filter(|&n| row[n] > 0.002 && (spaces || self.letters[n - 1] != ' ')).map(|n| n as u16).collect();
            let mut next: Vec<Start> = beam.iter().map(|s| Start {
                rest: (s.rest + s.letter) * row[0],
                letter: s.text.last().map_or(0.0, |&(n, _)| s.letter * row[n as usize]),
                ..s.clone()
            }).collect();
            for start in &beam {
                let last = start.text.last().map(|l| l.0);
                for &n in &likely {
                    if self.letters[n as usize - 1] == ' ' && last.is_none_or(|l| self.letters[l as usize - 1] == ' ') { continue }
                    let chance = if last == Some(n) { start.rest } else { start.rest + start.letter } * row[n as usize];
                    if chance <= 0.0 { continue }
                    let same = |s: &&mut Start| s.text.len() == start.text.len() + 1 && s.text.last().unwrap().0 == n && s.text.iter().zip(&start.text).all(|(a, b)| a.0 == b.0);
                    // Only what was in the beam before can already be there.
                    match next[..beam.len()].iter_mut().find(same) {
                        Some(s) => s.letter += chance,
                        None => next.push(Start { letter: chance, ..self.longer(start, n, frame) }),
                    }
                }
            }
            next.sort_by(|a, b| score(b).total_cmp(&score(a)));
            next.truncate(WIDTH);
            // Keeps the numbers in range on long lines.
            let top = next.iter().map(|s| s.rest + s.letter).fold(f32::MIN_POSITIVE, f32::max);
            next.iter_mut().for_each(|s| { s.rest /= top; s.letter /= top });
            beam = next;
        }
        beam.retain(|s| !s.text.is_empty());
        for s in &mut beam { s.done += self.finish(s); s.now = 0.0 }
        beam.sort_by(|a, b| score(b).total_cmp(&score(a)));
        beam
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[rustfmt::skip]
    const ROWS: [f32; 35] = [ // a | a | - | a | space | b | á or a
        0.1, 0.0, 0.9, 0.0, 0.0,
        0.1, 0.0, 0.9, 0.0, 0.0,
        0.9, 0.0, 0.1, 0.0, 0.0,
        0.1, 0.0, 0.9, 0.0, 0.0,
        0.1, 0.9, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.4, 0.0, 0.6,
    ];
    const LETTERS: [char; 4] = [' ', 'a', 'b', 'á'];

    #[test]
    fn words_doubles_and_other_readings() {
        let words = Chances { rows: &ROWS, letters: &LETTERS, words: &Words::default() }.words(3);
        assert_eq!(words.len(), 2);
        assert_eq!((words[0].from, &words[0].readings[0].0[..], words[1].from), (0, "aa", 5));
        assert_eq!(words[1].readings.iter().map(|r| &r.0[..]).collect::<Vec<_>>(), ["bá", "ba"]);
        assert!((words[1].readings[0].1 - 0.6).abs() < 1e-3, "{:?}", words[1].readings);
        assert!(Chances { rows: &[], letters: &LETTERS, words: &Words::default() }.words(3).is_empty());
    }

    #[test]
    fn a_known_word_wins_over_a_slightly_better_looking_one() {
        let words = Chances { rows: &ROWS, letters: &LETTERS, words: &Words::new("ba\t500\n") }.words(3);
        assert_eq!(words[1].readings.iter().map(|r| &r.0[..]).collect::<Vec<_>>(), ["ba", "bá"]);
    }
}
