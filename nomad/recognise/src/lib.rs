//! Reads handwriting. Pen strokes of a page go in; words with their places and other possible
//! readings come out.
//!
//! The strokes are sorted into lines, each line is drawn as a small picture, and a text model
//! (PP-OCRv6, an ONNX file that is not part of this crate) reads the pictures.
pub mod ctc;
pub mod lines;
pub mod picture;
pub mod words;

use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::{prelude::*, NdTensor, Tensor};
use std::sync::Arc;

/// A pen stroke: its points in page pixels, y downwards.
pub type Points = [(f32, f32)];

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// Left, top, right, bottom, in the pixels of the strokes.
    pub area: [f32; 4],
    /// The numbers of the strokes the word was written with.
    pub strokes: Vec<usize>,
    /// What it may say, likeliest first, never empty, with the chance of each.
    pub readings: Vec<(String, f32)>,
}

pub struct Reader {
    model: Model,
    /// Which of the model's columns are letters we take; column 0, "no new letter", comes first.
    columns: Vec<usize>,
    letters: Vec<char>,
    words: words::Words,
    pool: Arc<ThreadPool>,
}

/// The height of the pictures the model was made for, and how many of their pixels go into a frame.
const HEIGHT: usize = 48;
const FRAME: f32 = 8.0;
// Tuned on half of the test lines: pen width, stretch, longest piece in line heights.
const PEN: f32 = 2.0;
const WIDEN: f32 = 1.2;
const LONGEST: f32 = 9.0;

impl Reader {
    /// `model` is the ONNX file, `letters` the model's letters in order, one per line; only
    /// those `wanted` says yes to are ever read. `words` is a list for `words::Words`; it may be empty.
    /// The model runs on `threads` threads, which take over the priority (`nice`) of the calling one.
    pub fn new(model: Vec<u8>, letters: &str, words: &str, threads: usize, wanted: impl Fn(char) -> bool) -> Result<Reader, String> {
        let model = Model::load(model).map_err(|e| e.to_string())?;
        let (mut columns, mut kept) = (vec![0], vec![]);
        // The model knows a space as well, after the letters of its list.
        for (n, letter) in letters.lines().chain([" "]).enumerate() {
            let mut chars = letter.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) { if c == ' ' || wanted(c) { columns.push(n + 1); kept.push(c) } }
        }
        Ok(Reader { model, columns, letters: kept, words: words::Words::new(words), pool: Arc::new(ThreadPool::with_num_threads(threads.max(1))) })
    }

    /// Everything written on a page: its lines from top to bottom, their words from left to right.
    pub fn page(&self, strokes: &[&Points]) -> Result<Vec<Vec<Word>>, String> {
        let mut out = vec![];
        for numbers in lines::lines(strokes) {
            let line: Vec<&Points> = numbers.iter().map(|&i| strokes[i]).collect();
            let mut words = self.line(&line)?;
            words.iter_mut().flat_map(|w| &mut w.strokes).for_each(|i| *i = numbers[*i]);
            if !words.is_empty() { out.push(words) }
        }
        Ok(out)
    }

    /// The words of one line of writing.
    pub fn line(&self, strokes: &[&Points]) -> Result<Vec<Word>, String> {
        let Some([_, top, _, bottom]) = picture::bounds(strokes.iter().copied()) else { return Ok(vec![]) };
        // A lone flat dash must not be blown up to the height of a line; 12 pixels are a millimetre.
        let least = (0.4 * (bottom - top)).max(12.0);
        let mut out = vec![];
        for piece in lines::pieces(strokes, LONGEST * (bottom - top)) {
            let ink: Vec<&Points> = piece.iter().map(|&i| strokes[i]).collect();
            let Some(picture) = picture::draw(&ink, HEIGHT, PEN, WIDEN, least) else { continue };
            let rows = self.chances(&picture)?;
            let found = ctc::Chances { rows: &rows, letters: &self.letters, words: &self.words }.words(5);
            let place = |frame: usize| picture.left + frame as f32 * FRAME / picture.scale;
            let mut words: Vec<Word> = found.into_iter().map(|w| Word { area: [place(w.from), top, place(w.to), bottom], strokes: vec![], readings: w.readings }).collect();
            if words.is_empty() { continue }
            for (&number, points) in piece.iter().zip(&ink) {
                let Some([l, _, r, _]) = picture::bounds([*points]) else { continue };
                let mid = (l + r) / 2.0;
                let off = |w: &Word| (w.area[0] - mid).max(mid - w.area[2]);
                let near = words.iter_mut().min_by(|a, b| off(a).total_cmp(&off(b))).unwrap();
                near.strokes.push(number);
            }
            for word in &mut words {
                word.strokes.sort_unstable();
                if let Some(area) = picture::bounds(word.strokes.iter().map(|&i| strokes[i])) { word.area = area }
            }
            out.append(&mut words);
        }
        Ok(out)
    }

    /// The chance of every wanted letter in every frame of `picture`.
    fn chances(&self, picture: &picture::Picture) -> Result<Vec<f32>, String> {
        let input = NdTensor::<f32, 4>::from_fn([1, 3, HEIGHT, picture.width], |[_, _, y, x]| picture.grey[y * picture.width + x] * 2.0 - 1.0);
        let mut options = RunOptions::default();
        options.thread_pool = Some(self.pool.clone());
        let output: Tensor<f32> = self.model.run_one(input.view().into(), Some(options)).map_err(|e| e.to_string())?.try_into().map_err(|_| "not a text model")?;
        let wide = output.shape().last().copied().unwrap_or(0);
        if self.columns.iter().any(|&c| c >= wide) { return Err("the letters are not this model's".into()) }
        let all = output.to_vec();
        Ok(all.chunks_exact(wide).flat_map(|row| self.columns.iter().map(|&c| row[c])).collect())
    }
}
