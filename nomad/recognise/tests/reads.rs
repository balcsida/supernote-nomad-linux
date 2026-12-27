//! Reads two real lines with the real model. The model is not part of the crate: RECOGNISE_MODEL
//! names the folder with model.onnx, letters.txt and words.tsv; without it nothing is tested here.
use recognise::Reader;

/// Page pixels, one stroke per line: a Hungarian sentence put together from single letters of one
/// writer of the UJI pen characters, version 2 (F. Prat and others, CC BY 4.0).
fn strokes(text: &str) -> Vec<Vec<(f32, f32)>> {
    text.lines().map(|l| l.split_whitespace().map(|p| p.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect()).collect()
}

#[test]
fn reads_a_page_of_two_lines() {
    let Ok(dir) = std::env::var("RECOGNISE_MODEL") else { return eprintln!("RECOGNISE_MODEL is not set: not tested") };
    let file = |name: &str| std::fs::read(format!("{dir}/{name}")).unwrap();
    let text = |name: &str| String::from_utf8(file(name)).unwrap();
    let reader = Reader::new(file("model.onnx"), &text("letters.txt"), &text("words.tsv"), 2, |c| c.is_ascii() || "áéíóöőúüűÁÉÍÓÖŐÚÜŰ".contains(c)).unwrap();
    let mut page = strokes(include_str!("line.txt"));
    let first = page.len();
    page.extend(strokes(include_str!("line.txt")).into_iter().map(|s| s.into_iter().map(|(x, y)| (x + 40.0, y + 150.0)).collect()));
    let view: Vec<&recognise::Points> = page.iter().map(|s| &s[..]).collect();
    let lines = reader.page(&view).unwrap();
    assert_eq!(lines.len(), 2);
    for (n, line) in lines.iter().enumerate() {
        assert_eq!(line.iter().map(|w| &w.readings[0].0[..]).collect::<Vec<_>>().join(" ").trim_end_matches('.'), include_str!("line.expected").trim().trim_end_matches('.'), "line {n}");
        assert!(line.windows(2).all(|w| w[0].area[2] < w[1].area[0] + 5.0), "words stand next to each other");
        let strays = line.iter().flat_map(|w| &w.strokes).filter(|&&s| (s >= first) != (n == 1)).count();
        assert_eq!(strays, 0, "line {n}");
        assert!(line.iter().all(|w| w.readings.iter().all(|r| (0.0..=1.0).contains(&r.1))));
    }
}
