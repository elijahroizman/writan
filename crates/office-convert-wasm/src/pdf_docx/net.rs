//! Finds the tables on a page, and the cell each of their words is in, with a small network that
//! sees only where the words and drawn lines are. `docs/internals/pdf-to-word.md` describes it.
use super::grid::Place;
use super::{median, BBox, Piece, Rule};

const SPANS: usize = 32;
const LINK: usize = 32;
const INPUTS: usize = 16;
/// What's known of a run's letters: its length, how much of it is digits, letters and capitals, and its words.
const CHARS: usize = 5;
const PAIRS: usize = 12;
/// More words or lines than this on a page aren't read together.
pub(super) const MOST_WORDS: usize = 1400;
const MOST_LINES: usize = 300;
/// The link of two runs that can't be in one row, or one column.
const PARTED: f32 = -1000.0;

/// A layer's weights, a row for each input, and its biases.
pub(crate) struct Linear {
    pub(super) w: Vec<f32>,
    pub(super) b: Vec<f32>,
    inputs: usize,
}

pub(crate) struct Norm {
    w: Vec<f32>,
    b: Vec<f32>,
}

struct Block {
    n1: Norm,
    qkv: Linear,
    mix: Linear,
    n2: Norm,
    up: Linear,
    down: Linear,
}

pub(super) struct Net {
    heads: usize,
    inp: Linear,
    inp2: Linear,
    rel1: Linear,
    rel2: Linear,
    blocks: Vec<Block>,
    norm: Norm,
    links: Linear,
    labels: Linear,
}

pub(crate) struct Reader<'a>(pub &'a [u8]);

impl Reader<'_> {
    pub(crate) fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub(crate) fn floats(&mut self, n: usize) -> Option<Vec<f32>> {
        Some(self.take(n * 4)?.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
    }
    /// Each row's weights are bytes, times a scale of its own.
    pub(crate) fn linear(&mut self, inputs: usize, outputs: usize) -> Option<Linear> {
        let scale = self.floats(outputs)?;
        let b = self.floats(outputs)?;
        let mut w = vec![0.0; inputs * outputs];
        for (o, row) in self.take(inputs * outputs)?.chunks_exact(inputs).enumerate() {
            for (i, v) in row.iter().enumerate() {
                w[i * outputs + o] = *v as i8 as f32 * scale[o];
            }
        }
        Some(Linear { w, b, inputs })
    }
    pub(crate) fn norm(&mut self, n: usize) -> Option<Norm> {
        Some(Norm { w: self.floats(n)?, b: self.floats(n)? })
    }
    /// Rows of numbers `width` long, each its bytes times a scale of its own.
    pub(crate) fn rows(&mut self, count: usize, width: usize) -> Option<Vec<f32>> {
        let scale = self.floats(count)?;
        Some(
            self.take(count * width)?
                .chunks_exact(width)
                .zip(scale)
                .flat_map(|(row, k)| row.iter().map(move |v| *v as i8 as f32 * k))
                .collect(),
        )
    }
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0.0f32; 16];
    let (a8, ar) = a.as_chunks::<16>();
    let (b8, br) = b.as_chunks::<16>();
    for (x, y) in a8.iter().zip(b8) {
        for i in 0..16 {
            sum[i] += x[i] * y[i];
        }
    }
    sum.iter().sum::<f32>() + ar.iter().zip(br).map(|(x, y)| x * y).sum::<f32>()
}

/// Adds `rows`, each `out.len()` long and `stride` after the last, to `out`, each times its number
/// in `by`. Four at a time, and never a sum across a row, which processors are slow at.
pub(crate) fn blend(out: &mut [f32], by: &[f32], rows: &[f32], stride: usize) {
    let n = out.len();
    let (fours, rest) = by.as_chunks::<4>();
    for (k, [a, b, c, d]) in fours.iter().enumerate() {
        let row = |i: usize| &rows[(k * 4 + i) * stride..][..n];
        let (p, q, r, s) = (row(0), row(1), row(2), row(3));
        for i in 0..n {
            out[i] += a * p[i] + b * q[i] + c * r[i] + d * s[i];
        }
    }
    for (k, a) in rest.iter().enumerate() {
        out.iter_mut().zip(&rows[(fours.len() * 4 + k) * stride..]).for_each(|(o, v)| *o += a * v);
    }
}

impl Linear {
    pub(crate) fn outputs(&self) -> usize {
        self.b.len()
    }

    pub(crate) fn run(&self, x: &[f32]) -> Vec<f32> {
        // A strip of outputs at a time, whose weights stay in the processor's cache.
        const STRIP: usize = 64;
        let outputs = self.b.len();
        let mut out = vec![0.0; x.len() / self.inputs * outputs];
        for from in (0..outputs).step_by(STRIP) {
            let to = (from + STRIP).min(outputs);
            for (row, out) in x.chunks_exact(self.inputs).zip(out.chunks_exact_mut(outputs)) {
                let out = &mut out[from..to];
                out.copy_from_slice(&self.b[from..to]);
                blend(out, row, &self.w[from..], outputs);
            }
        }
        out
    }

    /// The same over columns `n` long, one for each input.
    fn columns(&self, x: &[f32], n: usize) -> Vec<f32> {
        let outputs = self.b.len();
        let mut out = vec![0.0; outputs * n];
        for (o, out) in out.chunks_exact_mut(n).enumerate() {
            out.fill(self.b[o]);
            let by: Vec<f32> = (0..self.inputs).map(|i| self.w[i * outputs + o]).collect();
            blend(out, &by, x, n);
        }
        out
    }
}

impl Norm {
    pub(crate) fn run(&self, x: &[f32]) -> Vec<f32> {
        let n = self.w.len();
        let mut out = Vec::with_capacity(x.len());
        for row in x.chunks_exact(n) {
            let mean = row.iter().sum::<f32>() / n as f32;
            let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n as f32;
            let k = 1.0 / (var + 1e-5).sqrt();
            out.extend(row.iter().zip(self.w.iter().zip(&self.b)).map(|(v, (w, b))| (v - mean) * k * w + b));
        }
        out
    }
}

/// `e` to the power of `x`, for `x` up to 0, and 0 below -16. Made of steps the compiler can do
/// for many numbers at once, unlike the standard library's.
pub(crate) fn exp(x: f32) -> f32 {
    // Adding this leaves the whole part in the low bits, rounded.
    const ROUND: f32 = 12_582_912.0;
    let t = x.max(-20.0) * std::f32::consts::LOG2_E;
    let whole = t + ROUND;
    let part = t - (whole - ROUND);
    let power =
        1.0 + part * (std::f32::consts::LN_2 + part * (0.240_226_5 + part * (0.055_504_11 + part * (0.009_618_13 + part * 0.001_333_36))));
    let scale = f32::from_bits((whole.to_bits() << 23).wrapping_add(127 << 23));
    if x < -16.0 {
        0.0
    } else {
        power * scale
    }
}

pub(crate) fn relu(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v = v.max(0.0));
}

pub(crate) fn add(x: &mut [f32], y: &[f32]) {
    x.iter_mut().zip(y).for_each(|(a, b)| *a += b);
}

/// What the network says about a page's words.
pub(super) struct Scores {
    /// For each word: whether it's in a table, then how likely each count of rows and of columns is.
    labels: Vec<f32>,
    /// For each pair of words: whether they share a table, a row and a column.
    links: [Vec<f32>; 3],
    n: usize,
}

impl Net {
    pub(super) fn read(bytes: &[u8]) -> Option<Net> {
        let mut r = Reader(bytes);
        let head = r.take(8)?;
        if &head[..4] != b"WTN1" {
            return None;
        }
        let (width, heads, layers) = (head[4] as usize * 8, head[5] as usize, head[6] as usize);
        // A damaged file says anything.
        if width == 0 || heads == 0 || width % heads != 0 {
            return None;
        }
        let net = Net {
            heads,
            inp: r.linear(INPUTS, width)?,
            inp2: r.linear(width, width)?,
            rel1: r.linear(PAIRS, 24)?,
            rel2: r.linear(24, heads + 3)?,
            blocks: (0..layers)
                .map(|_| {
                    Some(Block {
                        n1: r.norm(width)?,
                        qkv: r.linear(width, 3 * width)?,
                        mix: r.linear(width, width)?,
                        n2: r.norm(width)?,
                        up: r.linear(width, 4 * width)?,
                        down: r.linear(4 * width, width)?,
                    })
                })
                .collect::<Option<_>>()?,
            norm: r.norm(width)?,
            links: r.linear(width, 6 * LINK)?,
            labels: r.linear(width, 1 + 2 * SPANS)?,
        };
        r.0.is_empty().then_some(net)
    }

    /// `boxes` are `[left, top, right, bottom]`, the runs' of words first and then the lines'.
    pub(super) fn run(&self, boxes: &[[f32; 4]], chars: &[[f32; CHARS]]) -> Scores {
        let (n, words) = (boxes.len(), chars.len());
        let unit = median(boxes[..words].iter().map(|b| (b[3] - b[1]) as f64)).unwrap_or(1.0).max(0.01) as f32;
        let mut start = [f32::MAX; 2];
        let mut end = [f32::MIN; 2];
        for b in &boxes[..words] {
            for k in 0..2 {
                start[k] = start[k].min(b[k]);
                end[k] = end[k].max(b[k + 2]);
            }
        }
        let ext = [(end[0] - start[0]).max(0.01), (end[1] - start[1]).max(0.01)];
        let mut x = Vec::with_capacity(n * INPUTS);
        for (i, b) in boxes.iter().enumerate() {
            let at = |v: f32, k: usize| ((v - start[k]) / ext[k]).clamp(-1.0, 2.0);
            x.extend([at(b[0], 0), at(b[1], 1), at(b[2], 0), at(b[3], 1)]);
            x.extend([0, 1].map(|k| ((b[k] + b[k + 2]) * 0.5 - start[k]) / unit * 0.02));
            x.extend([0, 1].map(|k| ((b[k + 2] - b[k]).max(0.0) / unit).ln_1p()));
            x.extend(chars.get(i).copied().unwrap_or_default());
            let level = b[2] - b[0] > b[3] - b[1];
            x.extend([i < words, i >= words && level, i >= words && !level].map(|v| v as u8 as f32));
        }
        // How each pair of boxes lies, as a bias on each head's attention and the final links.
        // A row of pairs at a time, one measure after another, which the compiler can do in bulk.
        let outs = self.heads + 3;
        let mut rel: Vec<Vec<f32>> = vec![vec![0.0; n * n]; outs];
        let side: [Vec<f32>; 4] = [0, 1, 2, 3].map(|k| boxes.iter().map(|b| b[k] / unit).collect());
        let mut pairs = vec![0.0f32; PAIRS * n];
        for i in 0..n {
            for k in 0..2 {
                let (lo, hi) = (side[k][i], side[k + 2][i]);
                let near = |d: f32| 1.0 / (1.0 + d * d * 4.0);
                let soft = |d: f32| d / (1.0 + d.abs());
                let (los, his) = (&side[k][..n], &side[k + 2][..n]);
                let mut fill = |at: usize, f: &dyn Fn(&mut [f32])| f(&mut pairs[(at + k) * n..][..n]);
                fill(0, &|out| out.iter_mut().zip(los).for_each(|(o, l)| *o = near(lo - l)));
                fill(2, &|out| out.iter_mut().zip(his).for_each(|(o, h)| *o = near(hi - h)));
                fill(4, &|out| out.iter_mut().zip(los.iter().zip(his)).for_each(|(o, (l, h))| *o = near((lo + hi - l - h) * 0.5)));
                fill(6, &|out| out.iter_mut().zip(los.iter().zip(his)).for_each(|(o, (l, h))| *o = soft((lo + hi - l - h) * 0.25)));
                fill(8, &|out| out.iter_mut().zip(los.iter().zip(his)).for_each(|(o, (l, h))| *o = soft(lo.max(*l) - hi.min(*h))));
                fill(10, &|out| out.iter_mut().zip(los.iter().zip(his)).for_each(|(o, (l, h))| *o = soft((lo.max(*l) - hi.min(*h)) * 0.1)));
            }
            let mut mid = self.rel1.columns(&pairs, n);
            relu(&mut mid);
            for (rel, out) in rel.iter_mut().zip(self.rel2.columns(&mid, n).chunks_exact(n)) {
                rel[i * n..][..n].copy_from_slice(out);
            }
        }
        let mut z = self.inp.run(&x);
        relu(&mut z);
        let mut z = self.inp2.run(&z);
        let width = self.inp2.b.len();
        let size = width / self.heads;
        let scale = 1.0 / (size as f32).sqrt();
        for block in &self.blocks {
            let qkv = block.qkv.run(&block.n1.run(&z));
            let mut mixed = vec![0.0f32; n * width];
            let mut p = vec![0.0f32; n];
            for h in 0..self.heads {
                let part = |i: usize, which: usize| &qkv[i * 3 * width + which * width + h * size..][..size];
                // Every box's key, one number of them all after another, and their values in turn.
                let mut keys = vec![0.0f32; size * n];
                for i in 0..n {
                    part(i, 1).iter().enumerate().for_each(|(d, v)| keys[d * n + i] = *v);
                }
                let values: Vec<f32> = (0..n).flat_map(|i| part(i, 2)).copied().collect();
                for i in 0..n {
                    let q: Vec<f32> = part(i, 0).iter().map(|v| v * scale).collect();
                    p.copy_from_slice(&rel[h][i * n..][..n]);
                    blend(&mut p, &q, &keys, n);
                    let top = p.iter().copied().fold(f32::MIN, f32::max);
                    // Those far below the top are too small to matter, and most of them are.
                    p.iter_mut().for_each(|p| *p = exp(*p - top));
                    let sum: f32 = p.iter().sum();
                    p.iter_mut().for_each(|p| *p /= sum);
                    blend(&mut mixed[i * width + h * size..][..size], &p, &values, size);
                }
            }
            add(&mut z, &block.mix.run(&mixed));
            let mut up = block.up.run(&block.n2.run(&z));
            relu(&mut up);
            add(&mut z, &block.down.run(&up));
        }
        let z = self.norm.run(&z[..words * width]);
        let ends = self.links.run(&z);
        let k = 1.0 / (LINK as f32).sqrt();
        let links = [0, 1, 2].map(|t| {
            let part = |i: usize, which: usize| &ends[i * 6 * LINK + t * 2 * LINK + which * LINK..][..LINK];
            let mut e = vec![0.0f32; words * words];
            for i in 0..words {
                for j in 0..=i {
                    let one = dot(part(i, 0), part(j, 1)) * k + rel[self.heads + t][i * n + j];
                    let two = dot(part(j, 0), part(i, 1)) * k + rel[self.heads + t][j * n + i];
                    e[i * words + j] = (one + two) * 0.5;
                    e[j * words + i] = e[i * words + j];
                }
            }
            e
        });
        Scores { labels: self.labels.run(&z), links, n: words }
    }
}

/// Groups `ids` so that the members of a group are, on average, more likely linked than not: the
/// two closest groups join until none are close enough (average linkage, by nearest-neighbor chains).
fn groups(links: &[f32], n: usize, ids: &[usize]) -> Vec<Vec<usize>> {
    let m = ids.len();
    let mut d = vec![0.0f32; m * m];
    for i in 0..m {
        for j in 0..m {
            let link = links[ids[i] * n + ids[j]];
            // Runs with a line drawn between them stay apart, whatever the others in their groups say.
            d[i * m + j] = if link <= PARTED { 4.0 } else { 1.0 / (1.0 + link.clamp(-30.0, 30.0).exp()) };
        }
    }
    let mut size = vec![1usize; m];
    let mut parent: Vec<usize> = (0..m).collect();
    let mut live: Vec<bool> = vec![true; m];
    let mut chain: Vec<usize> = Vec::new();
    let mut joins: Vec<(f32, usize, usize)> = Vec::new();
    for _ in 1..m {
        if chain.is_empty() {
            chain.push(live.iter().position(|l| *l).unwrap());
        }
        loop {
            let a = *chain.last().unwrap();
            let before = chain.len().checked_sub(2).map(|i| chain[i]);
            let mut best = before.unwrap_or(usize::MAX);
            let mut least = before.map_or(f32::INFINITY, |b| d[a * m + b]);
            for b in 0..m {
                if live[b] && b != a && d[a * m + b] < least {
                    (least, best) = (d[a * m + b], b);
                }
            }
            if Some(best) != before {
                chain.push(best);
                continue;
            }
            chain.truncate(chain.len() - 2);
            joins.push((least, a, best));
            // `best` takes `a` in.
            let (sa, sb) = (size[a] as f32, size[best] as f32);
            for k in 0..m {
                if live[k] && k != a && k != best {
                    let v = (d[a * m + k] * sa + d[best * m + k] * sb) / (sa + sb);
                    d[best * m + k] = v;
                    d[k * m + best] = v;
                }
            }
            size[best] += size[a];
            live[a] = false;
            break;
        }
    }
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (at, a, b) in joins {
        if at <= 0.5 {
            let (a, b) = (root(&mut parent, a), root(&mut parent, b));
            parent[a] = b;
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, &id) in ids.iter().enumerate() {
        let r = root(&mut parent, i);
        match out.iter_mut().find(|g| g.0 == r) {
            Some(g) => g.1.push(id),
            None => out.push((r, vec![id])),
        }
    }
    out.into_iter().map(|g| g.1).collect()
}

impl Scores {
    /// Two runs with a drawn line between them aren't in one row, or in one column.
    pub(super) fn part(&mut self, boxes: &[[f32; 4]]) {
        let n = self.n;
        let mid = |i: usize, axis: usize| (boxes[i][axis] + boxes[i][axis + 2]) * 0.5;
        for axis in 0..2 {
            // `axis` is the one the lines lie across: 0 for uprights, which part columns.
            let along = 1 - axis;
            let mut lines: Vec<[f32; 3]> = boxes[n..]
                .iter()
                .filter(|b| (b[2] - b[0] > b[3] - b[1]) == (axis == 1))
                .map(|b| [(b[axis] + b[axis + 2]) * 0.5, b[along], b[along + 2]])
                .collect();
            lines.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            // A line is often drawn a cell at a time.
            let mut whole: Vec<[f32; 3]> = Vec::new();
            for l in lines {
                match whole.iter_mut().rev().take(40).find(|w| (w[0] - l[0]).abs() <= 1.5 && l[1] <= w[2] + 3.0 && l[2] >= w[1] - 3.0) {
                    Some(w) => (w[1], w[2]) = (w[1].min(l[1]), w[2].max(l[2])),
                    None => whole.push(l),
                }
            }
            for [at, from, to] in whole {
                let (mut before, mut after) = (Vec::new(), Vec::new());
                for i in (0..n).filter(|&i| mid(i, along) > from && mid(i, along) < to) {
                    if mid(i, axis) < at {
                        before.push(i)
                    } else {
                        after.push(i)
                    }
                }
                for &i in &before {
                    for &j in &after {
                        self.links[2 - axis][i * n + j] = PARTED;
                        self.links[2 - axis][j * n + i] = PARTED;
                    }
                }
            }
        }
    }

    fn spans(&self, i: usize, axis: usize) -> &[f32] {
        &self.labels[i * (1 + 2 * SPANS) + 1 + axis * SPANS..][..SPANS]
    }

    /// The cell each word is in; none for words outside tables.
    pub(super) fn places(&self, boxes: &[[f32; 4]]) -> Vec<Option<Place>> {
        let mut out: Vec<Option<Place>> = vec![None; self.n];
        let ids: Vec<usize> = (0..self.n).filter(|&i| self.labels[i * (1 + 2 * SPANS)] >= 0.0).collect();
        if ids.is_empty() {
            return out;
        }
        for (table, members) in groups(&self.links[0], self.n, &ids).into_iter().enumerate() {
            let mut at = vec![[0usize; 2]; self.n];
            for axis in 0..2 {
                let single = |i: usize| {
                    let s = self.spans(i, axis);
                    s.iter().all(|v| *v <= s[0])
                };
                let mid = |i: usize| (boxes[i][1 - axis] + boxes[i][3 - axis]) as f64 * 0.5;
                let mut lines: Vec<(f64, Vec<usize>)> = groups(&self.links[axis + 1], self.n, &members)
                    .into_iter()
                    .map(|g| {
                        let one: Vec<f64> = g.iter().filter(|&&i| single(i)).map(|&i| mid(i)).collect();
                        let m = median(if one.is_empty() { g.iter().map(|&i| mid(i)).collect() } else { one });
                        (m.unwrap_or(0.0), g)
                    })
                    .collect();
                lines.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (k, (_, g)) in lines.iter().enumerate() {
                    g.iter().for_each(|&i| at[i][axis] = k);
                }
            }
            let rows = members.iter().map(|&i| at[i][0] + 1).max().unwrap_or(0);
            let cols = members.iter().map(|&i| at[i][1] + 1).max().unwrap_or(0);
            let mut cells: std::collections::BTreeMap<[usize; 2], Vec<usize>> = Default::default();
            members.iter().for_each(|&i| cells.entry(at[i]).or_default().push(i));
            let mut used = vec![false; rows * cols];
            cells.keys().for_each(|c| used[c[0] * cols + c[1]] = true);
            for ([r, c], ids) in &cells {
                // The likeliest size that covers no other cell.
                let mean = |axis: usize, k: usize| ids.iter().map(|&i| self.spans(i, axis)[k]).sum::<f32>() / ids.len() as f32;
                used[r * cols + c] = false;
                let mut best = (f32::MIN, 1, 1);
                let mut wide = (cols - c).min(SPANS);
                for h in 1..=(rows - r).min(SPANS) {
                    wide = (0..wide).position(|k| used[(r + h - 1) * cols + c + k]).unwrap_or(wide);
                    if wide == 0 {
                        break;
                    }
                    for w in 1..=wide {
                        let v = mean(0, h - 1) + mean(1, w - 1);
                        if v > best.0 {
                            best = (v, h, w);
                        }
                    }
                }
                let (_, h, w) = best;
                for y in *r..r + h {
                    used[y * cols + c..y * cols + c + w].fill(true);
                }
                for &i in ids {
                    out[i] = Some(Place { row: *r, col: *c, rows: h, cols: w, table });
                }
            }
        }
        out
    }
}

/// Mends what the network left out of its tables, by where things are: `boxes` are the runs' and
/// then the drawn lines'.
pub(super) fn adopt(places: &mut [Option<Place>], boxes: &[[f32; 4]]) {
    let count = places.iter().flatten().map(|p| p.table + 1).max().unwrap_or(0);
    // A single column isn't a table: it's one's labels, or nothing.
    for table in 0..count {
        if places.iter().flatten().filter(|p| p.table == table).all(|p| p.col + p.cols < 2) {
            places.iter_mut().filter(|p| p.is_some_and(|p| p.table == table)).for_each(|p| *p = None);
        }
    }
    for table in 0..count {
        side(places, boxes, table);
        fill(places, boxes, table);
        in_order(places, boxes, table);
    }
}

fn middle(b: [f32; 4]) -> [f32; 2] {
    [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5]
}

fn members(places: &[Option<Place>], table: usize) -> Vec<(usize, Place)> {
    places.iter().enumerate().filter_map(|(i, p)| p.filter(|p| p.table == table).map(|p| (i, p))).collect()
}

fn around(own: &[(usize, Place)], boxes: &[[f32; 4]]) -> Option<[f32; 4]> {
    own.iter().map(|m| boxes[m.0]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// A column of labels beside the table, with one on most of its lines, is its first column.
fn side(places: &mut [Option<Place>], boxes: &[[f32; 4]], table: usize) {
    let own = members(places, table);
    let Some(area) = around(&own, boxes) else { return };
    let rows = own.iter().map(|m| m.1.row + 1).max().unwrap_or(0);
    let mut line: Vec<Option<usize>> = vec![None; rows];
    for m in own.iter().filter(|m| m.1.rows == 1) {
        line[m.1.row].get_or_insert(m.0);
    }
    let lines = line.iter().flatten().count();
    let mut labels: Vec<(usize, usize)> = Vec::new();
    let mut zone = 0;
    for i in (0..places.len()).filter(|&i| places[i].is_none()) {
        let (b, y) = (boxes[i], middle(boxes[i])[1]);
        let height = b[3] - b[1];
        if b[2] > area[0] + height || b[2] < area[0] - height * 12.0 {
            continue;
        }
        if y < area[1] || y > area[3] {
            continue;
        }
        zone += 1;
        let on = (0..rows).find(|&r| line[r].is_some_and(|m| (middle(boxes[m])[1] - y).abs() < height * 0.15));
        if let Some(r) = on {
            labels.push((i, r));
        }
    }
    let mut filled: Vec<usize> = labels.iter().map(|l| l.1).collect();
    filled.sort_unstable();
    filled.dedup();
    // Prose beside the table has lines of its own, which meet the table's only now and then.
    if lines < 3 || filled.len() * 5 < lines * 3 || labels.len() * 20 < zone * 17 {
        return;
    }
    places.iter_mut().flatten().filter(|p| p.table == table).for_each(|p| p.col += 1);
    for (i, row) in labels {
        places[i] = Some(Place { row, col: 0, rows: 1, cols: 1, table });
    }
}

/// Runs inside the table, or between it and the line drawn over it, join it: beside others on
/// their line, or else as a row of their own.
fn fill(places: &mut [Option<Place>], boxes: &[[f32; 4]], table: usize) {
    let own = members(places, table);
    let Some(mut area) = around(&own, boxes) else { return };
    let runs = places.len();
    let height = median(own.iter().map(|m| (boxes[m.0][3] - boxes[m.0][1]) as f64)).unwrap_or(10.0) as f32;
    let wide = area[2] - area[0];
    // The line over the headings. A title stands above it.
    let reach = |y: f32| y < area[1] - height * 0.3 && y > area[1] - height * 5.0;
    let mut tops: Vec<(f32, f32, f32)> = Vec::new();
    for b in boxes[runs..].iter().filter(|b| b[2] - b[0] > b[3] - b[1] && reach(b[1])) {
        match tops.iter_mut().find(|t| (t.0 - b[1]).abs() < 1.5 && b[0] < t.2 + 3.0 && b[2] > t.1 - 3.0) {
            Some(t) => (t.1, t.2) = (t.1.min(b[0]), t.2.max(b[2])),
            None => tops.push((b[1], b[0], b[2])),
        }
    }
    let top =
        tops.iter().filter(|t| t.2.min(area[2]) - t.1.max(area[0]) > wide * 0.8 && t.2 - t.1 < wide * 1.3).map(|t| t.0).reduce(f32::min);
    let mut above = 0;
    if let Some(top) = top {
        let between = |i: &usize| {
            let [x, y] = middle(boxes[*i]);
            y > top && y < area[1] && x > area[0] - height && x < area[2] + height
        };
        let found: Vec<usize> = (0..runs).filter(between).collect();
        if !found.is_empty() && found.iter().all(|&i| places[i].is_none() && boxes[i][2] - boxes[i][0] < wide * 0.6) {
            above = found.len();
            area[1] = top;
        }
    }
    let inside = |i: usize| {
        let [x, y] = middle(boxes[i]);
        x > area[0] - height && x < area[2] + height && y > area[1] && y < area[3]
    };
    let mut left: Vec<usize> = (0..runs).filter(|&i| places[i].is_none() && inside(i)).collect();
    // Many of them is another table, or text that only stands beside this one.
    if left.is_empty() || (left.len() - above.min(left.len())) * 4 > own.len() || above > own.len() {
        return;
    }
    left.sort_by(|&a, &b| middle(boxes[b])[1].total_cmp(&middle(boxes[a])[1]));
    let cols = own.iter().map(|m| m.1.col + m.1.cols).max().unwrap_or(1);
    let extent: Vec<Option<[f32; 2]>> = (0..cols)
        .map(|c| {
            let column = own.iter().filter(|m| m.1.col == c && m.1.cols == 1).map(|m| [boxes[m.0][0], boxes[m.0][2]]);
            column.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
        })
        .collect();
    let under =
        |from: f32, to: f32| -> Vec<usize> { (0..cols).filter(|&c| extent[c].is_some_and(|e| e[0].max(from) < e[1].min(to))).collect() };
    for i in left {
        let own = members(places, table);
        let b = boxes[i];
        let [x, y] = middle(b);
        let half = (b[3] - b[1]) * 0.5;
        let below = under(b[0], b[2]);
        let beside = own.iter().filter(|m| m.1.rows == 1 && (middle(boxes[m.0])[1] - y).abs() < half);
        if let Some((_, by)) = beside.min_by(|a, b| (middle(boxes[a.0])[0] - x).abs().total_cmp(&(middle(boxes[b.0])[0] - x).abs())) {
            let col = below.first().copied().unwrap_or(by.col);
            let holds = |p: &Place| p.col <= col && p.col + p.cols > col;
            let there = own.iter().find(|m| m.1.row == by.row && holds(&m.1));
            if !own.iter().any(|m| m.1.row < by.row && m.1.row + m.1.rows > by.row && holds(&m.1)) {
                places[i] = Some(there.map_or(Place { row: by.row, col, rows: 1, cols: 1, table }, |m| m.1));
            }
            continue;
        }
        let row = own.iter().filter(|m| middle(boxes[m.0])[1] < y).map(|m| m.1.row + 1).max().unwrap_or(0);
        if own.iter().any(|m| m.1.row < row && m.1.row + m.1.rows > row) {
            continue;
        }
        // The columns a heading is over: those its own line covers, or those under it.
        let ruled = boxes[runs..]
            .iter()
            .filter(|l| l[2] - l[0] > l[3] - l[1] && l[1] > y && l[1] < y + half * 5.0 && l[0] <= b[0] + 2.0 && l[2] >= b[2] - 2.0);
        let span = match ruled.min_by(|a, b| (a[2] - a[0]).total_cmp(&(b[2] - b[0]))) {
            Some(l) => under(l[0], l[2]),
            None if below.len() == 1 || y < own.iter().map(|m| boxes[m.0][1]).fold(f32::MAX, f32::min) => below,
            None => Vec::new(),
        };
        for p in places.iter_mut().flatten().filter(|p| p.table == table && p.row >= row) {
            p.row += 1;
        }
        let (col, wide) = match (span.first(), span.last()) {
            (Some(a), Some(z)) => (*a, z - a + 1),
            _ => (0, cols),
        };
        places[i] = Some(Place { row, col, rows: 1, cols: wide, table });
    }
}

/// Cells of a column read from the top down. Two the network has the other way around are lines of
/// one cell.
fn in_order(places: &mut [Option<Place>], boxes: &[[f32; 4]], table: usize) {
    for _ in 0..4 {
        let own = members(places, table);
        let found = own.iter().find_map(|(i, p)| {
            let under = own.iter().find(|(j, q)| {
                q.row > p.row
                    && q.col == p.col
                    && q.cols == p.cols
                    && middle(boxes[*j])[1] < middle(boxes[*i])[1] - (boxes[*i][3] - boxes[*i][1]) * 0.4
            })?;
            Some((*p, under.1))
        });
        let Some((a, z)) = found else { return };
        let rows = (z.row + z.rows).max(a.row + a.rows) - a.row;
        let held = |p: &Place| p.col < a.col + a.cols && p.col + p.cols > a.col && p.row < a.row + rows && p.row + p.rows > a.row;
        if own.iter().any(|(_, p)| held(p) && *p != a && *p != z) {
            return;
        }
        for p in places.iter_mut().flatten().filter(|p| **p == a || **p == z) {
            *p = Place { rows, ..a };
        }
    }
}

/// A page as the network takes it.
pub(super) struct Page {
    pub boxes: Vec<[f32; 4]>,
    pub chars: Vec<[f32; CHARS]>,
    /// The run each word is in.
    pub run_of: Vec<usize>,
}

/// Joins words a space apart into runs, which are the network's units: whole lines of prose and
/// labels of cells. Two numbers stay apart, as they can be two columns.
pub(super) fn inputs(words: &[Piece], strokes: &[Rule], area: BBox) -> Page {
    let boxes: Vec<[f64; 4]> = words.iter().map(|w| [w.b.x, w.baseline - w.size * 0.75, w.b.right(), w.baseline + w.size * 0.2]).collect();
    let letters: Vec<[f64; 4]> = words
        .iter()
        .map(|w| {
            let text = w.text();
            // A formula counts as a letter.
            let shown = |c: char| if super::math::stands_for(c).is_some() { 'x' } else { c };
            let count = |f: fn(char) -> bool| text.trim().chars().filter(|c| f(shown(*c))).count() as f64;
            [count(|_| true).max(1.0), count(char::is_numeric), count(char::is_alphabetic), count(char::is_uppercase)]
        })
        .collect();
    let unit = median(boxes.iter().map(|b| b[3] - b[1])).unwrap_or(1.0);
    let mid = |i: usize| (boxes[i][1] + boxes[i][3]) * 0.5;
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by(|&a, &b| mid(a).total_cmp(&mid(b)));
    let mut line = vec![0usize; words.len()];
    let (mut at, mut lines) = (f64::MIN, 0);
    for &i in &order {
        if mid(i) - at > 0.35 * unit {
            at = mid(i);
            lines += 1;
        }
        line[i] = lines;
    }
    order.sort_by(|&a, &b| line[a].cmp(&line[b]).then(boxes[a][0].total_cmp(&boxes[b][0])));
    let number = |i: usize| letters[i][1] >= letters[i][0] * 0.4;
    let uprights: Vec<BBox> = strokes.iter().map(|r| r.b).filter(|b| b.h > b.w).collect();
    let walled = |from: f64, to: f64, y: f64| {
        let (from, to) = (from.min(to) - 1.0, from.max(to) + 1.0);
        uprights.iter().any(|b| b.x + b.w * 0.5 > from && b.x + b.w * 0.5 < to && b.y < y && b.bottom() > y)
    };
    let mut run_of = vec![0; words.len()];
    let mut runs: Vec<([f64; 4], [f64; 5])> = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        let joins = k > 0 && {
            let p = order[k - 1];
            let gap = boxes[i][0] - boxes[p][2];
            line[p] == line[i]
                && gap < 0.4 * unit
                && gap > -0.6 * unit
                && !(number(p) && number(i))
                && !walled(boxes[p][2], boxes[i][0], mid(i))
        };
        if !joins {
            runs.push(([f64::MAX, f64::MAX, f64::MIN, f64::MIN], [0.0; 5]));
        }
        run_of[i] = runs.len() - 1;
        let (b, n) = runs.last_mut().unwrap();
        for side in 0..4 {
            b[side] = if side < 2 { b[side].min(boxes[i][side]) } else { b[side].max(boxes[i][side]) };
            n[side] += letters[i][side];
        }
        n[4] += 1.0;
    }
    let chars = runs
        .iter()
        .map(|(_, n)| [n[0].ln_1p() / 4.0, n[1] / n[0], n[2] / n[0], n[3] / n[0], n[4].ln_1p() / 3.0].map(|v| v as f32))
        .collect();
    let mut boxes: Vec<[f32; 4]> = runs.iter().map(|(b, _)| b.map(|v| v as f32)).collect();
    let mut lines: Vec<[f32; 4]> = strokes
        .iter()
        .map(|r| r.b)
        .filter(|b| b.right() > area.x && b.x < area.right() && b.bottom() > area.y && b.y < area.bottom())
        .map(|b| [b.x, b.y, b.right(), b.bottom()].map(|v| v as f32))
        .collect();
    lines.sort_by(|a, b| (b[2] - b[0] + b[3] - b[1]).total_cmp(&(a[2] - a[0] + a[3] - a[1])));
    lines.truncate(MOST_LINES);
    boxes.extend(lines);
    Page { boxes, chars, run_of }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny network with random weights, a page, and the scores PyTorch gives it.
    #[test]
    fn a_damaged_file_is_turned_down() {
        let whole = include_bytes!("../../../../src/lib/tableModel.bin");
        assert!(Net::read(whole).is_some());
        for at in 4..8 {
            for damage in [0, 3, u8::MAX] {
                let mut bytes = whole.to_vec();
                bytes[at] = damage;
                if let Some(net) = Net::read(&bytes) {
                    net.run(&[[0.0; 4]; 3], &[[0.0; CHARS]; 3]);
                }
            }
        }
    }

    #[test]
    fn scores_match_the_network_as_trained() {
        let file = include_bytes!("net_test.bin");
        let count = |i: usize| u32::from_le_bytes(file[i * 4..][..4].try_into().unwrap()) as usize;
        let (size, words, lines) = (count(0), count(1), count(2));
        let net = Net::read(&file[16..16 + size]).unwrap();
        let mut rest = Reader(&file[16 + size..]);
        let boxes: Vec<[f32; 4]> = rest.floats((words + lines) * 4).unwrap().chunks(4).map(|c| c.try_into().unwrap()).collect();
        let chars: Vec<[f32; CHARS]> = rest.floats(words * CHARS).unwrap().chunks(CHARS).map(|c| c.try_into().unwrap()).collect();
        let scores = net.run(&boxes, &chars);
        let close = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-3);
        assert!(close(&scores.labels, &rest.floats(words * (1 + 2 * SPANS)).unwrap()));
        for link in &scores.links {
            assert!(close(link, &rest.floats(words * words).unwrap()));
        }
    }

    fn at(row: usize, col: usize) -> Option<Place> {
        Some(Place { row, col, rows: 1, cols: 1, table: 0 })
    }

    #[test]
    fn a_heading_left_out_of_a_table_joins_it() {
        // Two columns of three rows, a section title between the second and third, and a note below.
        let cell = |x: f32, y: f32| [x, y, x + 30.0, y + 9.0];
        let boxes = [
            cell(0.0, 0.0),
            cell(80.0, 0.0),
            cell(0.0, 12.0),
            cell(80.0, 12.0),
            [20.0, 24.0, 90.0, 33.0],
            cell(0.0, 36.0),
            cell(80.0, 36.0),
            cell(0.0, 60.0),
        ];
        let mut places = [at(0, 0), at(0, 1), at(1, 0), at(1, 1), None, at(2, 0), at(2, 1), None];
        adopt(&mut places, &boxes);
        assert_eq!(places[4], Some(Place { row: 2, col: 0, rows: 1, cols: 2, table: 0 }));
        assert_eq!((places[5], places[7]), (at(3, 0), None));
    }

    #[test]
    fn prose_beside_a_table_is_not_its_labels() {
        let mut boxes: Vec<[f32; 4]> =
            (0..6).flat_map(|r| [100.0, 160.0].map(|x| [x, 12.0 * r as f32, x + 30.0, 12.0 * r as f32 + 9.0])).collect();
        let mut places: Vec<Option<Place>> = (0..6).flat_map(|r| [at(r, 0), at(r, 1)]).collect();
        let table = places.clone();
        // Lines a little closer than the table's rows meet them only now and then.
        boxes.extend((0..7).map(|r| [40.0, 10.4 * r as f32, 98.0, 10.4 * r as f32 + 9.0]));
        places.extend([None; 7]);
        adopt(&mut places, &boxes);
        assert_eq!(places[..12], table);
        // One on each row is a column of labels.
        let labels: Vec<[f32; 4]> = (0..6).map(|r| [40.0, 12.0 * r as f32, 90.0, 12.0 * r as f32 + 9.0]).collect();
        boxes.splice(12.., labels);
        places.truncate(18);
        adopt(&mut places, &boxes);
        assert_eq!((places[0], places[12], places[17]), (at(0, 1), at(0, 0), at(5, 0)));
    }

    #[test]
    fn exp_is_close_to_the_real_one() {
        for i in 0..1600 {
            let x = -(i as f32) / 100.0;
            assert!((exp(x) - x.exp()).abs() <= 2e-6 + x.exp() * 1e-5, "{x}: {} {}", exp(x), x.exp());
        }
        assert_eq!(exp(-17.0), 0.0);
    }

    #[test]
    fn groups_join_by_their_average_link() {
        // 0-1-2 belong together although 0 and 2 are a weak pair; 3 has one strong link among weak ones.
        let mut links = vec![-4.0f32; 16];
        for (a, b, v) in [(0, 1, 5.0), (1, 2, 5.0), (0, 2, -0.5), (2, 3, 0.3)] {
            links[a * 4 + b] = v;
            links[b * 4 + a] = v;
        }
        let mut found = groups(&links, 4, &[0, 1, 2, 3]);
        found.iter_mut().for_each(|g| g.sort());
        found.sort();
        assert_eq!(found, [vec![0, 1, 2], vec![3]]);
    }
}
