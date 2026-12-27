//! A list of known words, so that a likely word can win over a slightly better looking non-word.

#[derive(Clone, Copy, Default)]
struct Node {
    letter: char,
    /// Its children are `nodes[from..to]`.
    from: u32,
    to: u32,
    /// The log chance of the word that ends here, and of the likeliest word from here on.
    ends: f32,
    best: f32,
}

#[derive(Default)]
pub struct Words { nodes: Vec<Node> }

impl Words {
    /// `list` has a lower-case word, a tab and how often it comes per million words on each line.
    pub fn new(list: &str) -> Words {
        let mut words: Vec<(Vec<char>, f32)> = list.lines().filter_map(|l| {
            let (word, count) = l.split_once('\t')?;
            Some((word.chars().collect(), (count.trim().parse::<f32>().ok().filter(|c| *c > 0.0)? / 1e6).ln()))
        }).collect();
        words.sort_by(|a, b| a.0.cmp(&b.0));
        let mut nodes = vec![Node { ends: f32::NEG_INFINITY, best: f32::NEG_INFINITY, ..Node::default() }];
        // Each entry: a node, and the words that go through it.
        let mut todo = std::collections::VecDeque::from([(0usize, 0usize..words.len(), 0usize)]);
        while let Some((node, range, depth)) = todo.pop_front() {
            nodes[node].from = nodes.len() as u32;
            let mut at = range.start;
            while at < range.end {
                let Some(&letter) = words[at].0.get(depth) else { nodes[node].ends = nodes[node].ends.max(words[at].1); at += 1; continue };
                let end = at + words[at..range.end].partition_point(|w| w.0[depth] == letter);
                let best = words[at..end].iter().map(|w| w.1).fold(f32::NEG_INFINITY, f32::max);
                todo.push_back((nodes.len(), at..end, depth + 1));
                nodes.push(Node { letter, ends: f32::NEG_INFINITY, best, ..Node::default() });
                at = end;
            }
            nodes[node].to = nodes.len() as u32;
        }
        nodes[0].best = 0.0;
        Words { nodes }
    }

    pub fn is_empty(&self) -> bool { self.nodes.len() < 2 }

    /// Where `letter` leads from `node`; the start is 0.
    pub fn next(&self, node: u32, letter: char) -> Option<u32> {
        let at = self.nodes.get(node as usize)?;
        (at.from..at.to).find(|&n| self.nodes[n as usize].letter == letter)
    }
    /// The log chance of the word that ends at `node`, if one does.
    pub fn ends(&self, node: u32) -> Option<f32> { self.nodes.get(node as usize).map(|n| n.ends).filter(|e| e.is_finite()) }
    /// The log chance of the likeliest word that goes on from `node`.
    pub fn best(&self, node: u32) -> f32 { self.nodes.get(node as usize).map_or(0.0, |n| n.best) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words_and_their_beginnings() {
        let w = Words::new("a\t1000\nalma\t100\nalmák\t10\nbad line\nzero\t0\n");
        let walk = |t: &str| t.chars().try_fold(0, |n, c| w.next(n, c));
        assert!(w.ends(walk("a").unwrap()) > w.ends(walk("alma").unwrap()));
        assert_eq!(w.ends(walk("al").unwrap()), None);
        assert_eq!(w.best(walk("alm").unwrap()), w.ends(walk("alma").unwrap()).unwrap());
        assert!(walk("almák").is_some() && walk("almb").is_none() && walk("zero").is_none());
        assert_eq!(Words::default().next(0, 'a'), None);
    }
}
