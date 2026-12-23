//! Makes the chart's sequences (`src/codes.txt`): spreads apart the windows
//! that share a mask phase.
//!
//! cargo run --release -p astrolabel-core --example spreadcodes -- SEED STEPS
//!
//! The mask gives an address modulo its side, so a window has only
//! 2048 / 32 − 1 rivals on its axis: the windows a multiple of 32 away, and
//! their complements. Simulated annealing pushes those apart, for views of
//! several sizes, read whole and by the address cells alone (a chart with a
//! payload is fixed from those), while no two windows of k symbols anywhere
//! come closer than 2 bits. Starts from `search_interleaved`'s sequences;
//! 1,000,000 steps (the default) take a minute or two.
use astrolabel_core::codes::{rival_distance, search_interleaved, CodeSet, Rng};
use astrolabel_core::payload::is_address;

const LEN: usize = 2048;
const IL: usize = 2;
const K: usize = 10;
/// The views: cells across, and whether address cells alone.
const VIEWS: [(usize, bool); 7] = [(12, true), (14, true), (16, true), (20, true), (24, true), (28, true), (K, false)];
/// Cost of two windows of K symbols closer than 2 bits.
const TOO_CLOSE: f64 = 20.0;

struct Search {
    seq: Vec<u8>,
    m: usize,
    /// Per view and start: the window as bits, first cell highest, and how many.
    words: Vec<Vec<(u64, u32)>>,
    /// Per view: cost of a rival at each distance.
    cost: Vec<Vec<f64>>,
    /// How many windows of K symbols read each word.
    count: Vec<u16>,
}

fn reads(view: (usize, bool), i: usize) -> bool {
    !view.1 || is_address(i as i64, 0)
}

impl Search {
    fn new(seq: Vec<u8>, m: usize) -> Self {
        let word = |view: (usize, bool), t: usize| {
            (t..t + view.0).filter(|&i| reads(view, i % LEN)).fold((0u64, 0u32), |(w, n), i| {
                let at = i % LEN * IL;
                (w << 2 | (seq[at] as u64) << 1 | seq[at + 1] as u64, n + 2)
            })
        };
        let words: Vec<Vec<(u64, u32)>> = VIEWS.iter().map(|&v| (0..LEN).map(|t| word(v, t)).collect()).collect();
        let cost = VIEWS.iter().map(|&(w, a)| (0..=64).map(|d| (-1.5 * (d as f64 - if a { w as f64 / 4.0 } else { 4.0 })).exp()).collect()).collect();
        let mut count = vec![0u16; 1 << (K * IL)];
        words[VIEWS.len() - 1].iter().for_each(|w| count[w.0 as usize] += 1);
        Search { seq, m, words, cost, count }
    }

    /// The windows holding bit `r` of symbol `i`: (view, start, the bit).
    fn holding(&self, i: usize, r: usize) -> Vec<(usize, usize, u64)> {
        let mut out = Vec::new();
        for (v, &view) in VIEWS.iter().enumerate().filter(|(_, &view)| reads(view, i)) {
            for back in 0..view.0 {
                // The symbol is `back` cells into the window from `t`.
                let t = (i + LEN - back) % LEN;
                let after = (back + 1..view.0).filter(|c| reads(view, (t + c) % LEN)).count();
                out.push((v, t, 1u64 << (2 * after + 1 - r)));
            }
        }
        out
    }

    /// Windows within 1 bit of `w` or of its complement.
    fn close(&self, w: u64) -> i32 {
        let all = (1u64 << (K * IL)) - 1;
        let near = |w: u64| self.count[w as usize] as i32 + (0..K * IL).map(|b| self.count[(w ^ 1 << b) as usize] as i32).sum::<i32>();
        near(w) + near(!w & all)
    }

    /// Flips a bit and returns the change in cost.
    fn flip(&mut self, i: usize, r: usize) -> f64 {
        let held = self.holding(i, r);
        let mut change = 0.0;
        for &(v, t, f) in &held {
            let (w, n) = self.words[v][t];
            for shift in (self.m..LEN).step_by(self.m) {
                let o = self.words[v][(t + shift) % LEN].0;
                let at = |x: u64| self.cost[v][(x ^ o).count_ones().min(n - (x ^ o).count_ones()) as usize];
                change += at(w ^ f) - at(w);
            }
        }
        for &(_, t, _) in held.iter().filter(|h| h.0 == VIEWS.len() - 1) {
            let w = self.words[VIEWS.len() - 1][t].0;
            self.count[w as usize] -= 1;
            change -= TOO_CLOSE * self.close(w) as f64;
        }
        for &(v, t, f) in &held {
            self.words[v][t].0 ^= f;
            if v == VIEWS.len() - 1 {
                let w = self.words[v][t].0;
                change += TOO_CLOSE * self.close(w) as f64;
                self.count[w as usize] += 1;
            }
        }
        self.seq[i * IL + r] ^= 1;
        change
    }
}

fn main() {
    let arg = |n: usize, or: u64| std::env::args().nth(n).map_or(or, |v| v.parse().expect("a number"));
    let (seed, steps) = (arg(1, 1), arg(2, 1_000_000));
    let m = CodeSet::chart().m;
    let made = std::thread::scope(|s| {
        [("hx", 101), ("hy", 202)]
            .map(|(name, first)| {
                s.spawn(move || {
                    let mut rng = Rng::new(seed + first);
                    let mut x = Search::new(search_interleaved(LEN, IL, K, 2, first, 50_000_000).expect("a start"), m);
                    for step in 0..steps {
                        let heat = 30.0 * 0.0005f64.powf(step as f64 / steps as f64);
                        let at = (rng.f64() * (LEN * IL) as f64) as usize;
                        let change = x.flip(at / IL, at % IL);
                        if change > 0.0 && (-change / heat).exp() <= rng.f64() {
                            x.flip(at / IL, at % IL);
                        }
                    }
                    (name, x.seq)
                })
            })
            .map(|h| h.join().unwrap())
    });
    for (name, seq) in made {
        for (cells, address) in VIEWS {
            println!(
                "# {name}: {cells} cells{}: rivals at least {} bits apart",
                if address { ", address cells" } else { "" },
                rival_distance(&seq, IL, m, cells, address)
            );
        }
        println!("{name} {}", seq.iter().map(|b| char::from(b'0' + b)).collect::<String>());
    }
}
