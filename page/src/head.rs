//! The head: what a device decides a text's label with, fitted on the device to the
//! examples and descriptions its owner gave for each label. The rule:
//!
//! * **The rows.** X is the examples' vectors in the order given, then one row for each
//!   label's description in label order; y the labels likewise; n the number of rows.
//! * **The head.** With m the mean of X's rows and Z = X - m, weights W (labels x 384) and
//!   b (labels) minimise `mean_i CE(Z_i W^T + b, y_i) + |W|^2 / (2 c n)`, CE the
//!   cross-entropy of the softmax, b not penalised. The head is W and `bias = b - W m`. The
//!   problem is convex with one minimum in W, and b is found from zero, where its sum
//!   stays.
//! * **The strength c.** Each row has a fold, 0 to f - 1, with f = min(4, the fewest rows of
//!   any label); here each label's rows are dealt round the folds in the order given. For c
//!   in 1, 10, 100: the head fitted on the rows outside fold k scores the rows in it, for
//!   every k; over 120 factors t (one over each of 120 temperatures from 0.02 to 50, evenly
//!   in the logarithm) the least mean CE of t times those scores is the loss of c. The c
//!   with the least loss wins, the earlier on a tie, and the head is fitted again on all
//!   rows with it. If some label has one row only: c = 10 and no folds.
//! * **The label.** `s = p W^T + bias` for a text's vector p; the label is the one with the
//!   largest score, the first in label order on a tie.
//!
//! Labels are what a head answers with: the best, and after it the next in order, three at
//! the most. No score, no margin, not how sure it is, and not the temperature, which a
//! label does not need and this head does not keep.
//!
//! Everything a head is made of comes from decrypted vectors, so it is the device's as the
//! secret key is: [`Head::kept`] is for the device's own store and for nothing else, and
//! [`Examples`] and [`Head`] are wiped when dropped. A program outside this crate can ask a
//! head for its labels,
//!
//! ```
//! fn labels(head: &blindapi_page::head::Head) -> Vec<String> {
//!     head.labels().to_vec()
//! }
//! ```
//!
//! and not for what it weighs a text with:
//!
//! ```compile_fail
//! fn weights(head: &blindapi_page::head::Head) -> Vec<f64> {
//!     head.weight.to_vec()
//! }
//! ```

use serde_json::Value;

use crate::encoder::{wipe, EncoderModel, Vector};
use crate::model::{bad, words, Error};

/// The most labels a head has, and the most it names in order for one text.
pub const MAX_LABELS: usize = 1024;
pub const MAX_NAMED: usize = 3;
/// The strengths a head is tried at, in the order tried.
pub const STRENGTHS: [f64; 3] = [1.0, 10.0, 100.0];
/// The strength of a head whose labels do not all have two rows.
pub const LONE_STRENGTH: f64 = 10.0;
/// The most folds the rows are dealt into.
pub const FOLDS: usize = 4;

/// The examples and descriptions of a set of labels, as rows for a head to be fitted to.
pub struct Examples {
    encoder: String,
    labels: Vec<String>,
    width: usize,
    x: Vec<f64>,
    y: Vec<usize>,
}

impl Drop for Examples {
    fn drop(&mut self) {
        wipe(&mut self.x);
    }
}

fn check(labels: &[&str]) -> Result<(), Error> {
    let mut seen = std::collections::BTreeSet::new();
    let each_once = labels.iter().all(|label| !label.is_empty() && seen.insert(*label));
    match labels.len() >= 2 && labels.len() <= MAX_LABELS && each_once {
        true => Ok(()),
        false => Err(Error::Text(format!("a head has 2 to {MAX_LABELS} labels, each once and none empty"))),
    }
}

impl Examples {
    /// No rows yet, for vectors of `model`. The labels are the caller's own words: at least
    /// two, each once.
    pub fn new(model: &EncoderModel, labels: &[&str]) -> Result<Examples, Error> {
        check(labels)?;
        Ok(Examples {
            encoder: model.name.clone(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            width: model.width,
            x: Vec::new(),
            y: Vec::new(),
        })
    }

    /// One more row: an example's vector, or a description's. The order rows are added in
    /// is the order of the rule: the examples as given, then the descriptions.
    pub fn add(&mut self, label: usize, vector: &Vector) -> Result<(), Error> {
        if label >= self.labels.len() || vector.values().len() != self.width {
            return Err(Error::Text("no such label, or a vector of another model".into()));
        }
        self.x.extend_from_slice(vector.values());
        self.y.push(label);
        Ok(())
    }

    /// How many rows each label has, in the labels' order.
    pub fn taught(&self) -> Vec<u32> {
        let mut counts = vec![0; self.labels.len()];
        self.y.iter().for_each(|label| counts[*label] += 1);
        counts
    }

    /// The head fitted to the rows, or `None` while some label has no row at all: such a
    /// head could never name it.
    pub fn fit(&self) -> Option<Head> {
        let taught = self.taught();
        if taught.contains(&0) {
            return None;
        }
        let problem = Problem { x: &self.x, y: &self.y, width: self.width, labels: self.labels.len() };
        let c = match dealt(&self.y, self.labels.len()) {
            Some(folds) => problem.chosen(&folds).0,
            None => LONE_STRENGTH,
        };
        let (weight, bias) = problem.fit(c);
        Some(Head { encoder: self.encoder.clone(), labels: self.labels.clone(), taught, width: self.width, weight, bias })
    }
}

/// A fold for each row, every label's rows dealt round the folds in the order given, or
/// `None` when some label has fewer than two rows.
fn dealt(y: &[usize], labels: usize) -> Option<Vec<usize>> {
    let mut counts = vec![0usize; labels];
    y.iter().for_each(|label| counts[*label] += 1);
    let folds = FOLDS.min(counts.iter().copied().min()?);
    if folds < 2 {
        return None;
    }
    let mut next = vec![0usize; labels];
    Some(
        y.iter()
            .map(|label| {
                let fold = next[*label] % folds;
                next[*label] += 1;
                fold
            })
            .collect(),
    )
}

/// The factors scores are tried at when a strength's held-out loss is taken: one over each
/// of 120 temperatures from 0.02 to 50, evenly in the logarithm.
fn factors() -> Vec<f64> {
    let (low, high) = (0.02f64.ln(), 50.0f64.ln());
    (0..120).map(|i| (-(low + (high - low) * i as f64 / 119.0)).exp()).collect()
}

/// `log(sum(exp(row)))`, with the largest taken out first.
fn log_sum_exp(row: &[f64]) -> f64 {
    let most = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    most + row.iter().map(|v| (v - most).exp()).sum::<f64>().ln()
}

/// Rows and their labels, as a head is fitted to them.
struct Problem<'a> {
    x: &'a [f64],
    y: &'a [usize],
    width: usize,
    labels: usize,
}

impl Problem<'_> {
    /// The strength with the least held-out loss over `folds`, the earlier on a tie, and
    /// the loss at each.
    fn chosen(&self, folds: &[usize]) -> (f64, [f64; 3]) {
        let (d, k, n) = (self.width, self.labels, self.y.len());
        let count = folds.iter().max().map_or(0, |most| most + 1);
        let factors = factors();
        let mut losses = [0.0; 3];
        for (loss, c) in losses.iter_mut().zip(STRENGTHS) {
            // Every row's scores from the head fitted without its fold.
            let mut held = vec![0.0; n * k];
            for fold in 0..count {
                let (mut x, mut y) = (Vec::new(), Vec::new());
                for i in (0..n).filter(|i| folds[*i] != fold) {
                    x.extend_from_slice(&self.x[i * d..(i + 1) * d]);
                    y.push(self.y[i]);
                }
                let (mut weight, bias) = Problem { x: &x, y: &y, width: d, labels: k }.fit(c);
                for i in (0..n).filter(|i| folds[*i] == fold) {
                    scores(&weight, &bias, &self.x[i * d..(i + 1) * d], &mut held[i * k..(i + 1) * k]);
                }
                wipe(&mut x);
                wipe(&mut weight);
            }
            *loss = factors
                .iter()
                .map(|t| {
                    let mut total = 0.0;
                    let mut row = vec![0.0; k];
                    for i in 0..n {
                        row.iter_mut().zip(&held[i * k..(i + 1) * k]).for_each(|(v, h)| *v = t * h);
                        total += log_sum_exp(&row) - row[self.y[i]];
                    }
                    total / n as f64
                })
                .fold(f64::INFINITY, f64::min);
            wipe(&mut held);
        }
        let mut best = 0;
        for at in 1..3 {
            if losses[at] < losses[best] {
                best = at;
            }
        }
        (STRENGTHS[best], losses)
    }

    /// The head at strength `c`: W, a row a label, and `bias = b - W m`. The minimum is
    /// found by L-BFGS from zero in 64-bit, to a gradient with no part larger than 1e-9.
    fn fit(&self, c: f64) -> (Vec<f64>, Vec<f64>) {
        let (d, k, n) = (self.width, self.labels, self.y.len());
        let mut mean = vec![0.0; d];
        for row in self.x.chunks_exact(d) {
            mean.iter_mut().zip(row).for_each(|(m, v)| *m += v / n as f64);
        }
        let mut z: Vec<f64> = self.x.to_vec();
        for row in z.chunks_exact_mut(d) {
            row.iter_mut().zip(&mean).for_each(|(v, m)| *v -= m);
        }
        // The parameters: W, then b.
        let size = k * d + k;
        let mut row = vec![0.0; k];
        let mut value = |theta: &[f64], gradient: &mut [f64]| -> f64 {
            let (w, b) = theta.split_at(k * d);
            gradient.iter_mut().for_each(|g| *g = 0.0);
            let mut loss = 0.0;
            for (zi, label) in z.chunks_exact(d).zip(self.y) {
                scores(w, b, zi, &mut row);
                let total = log_sum_exp(&row);
                loss += total - row[*label];
                for j in 0..k {
                    let share = ((row[j] - total).exp() - f64::from(u8::from(j == *label))) / n as f64;
                    gradient[j * d..(j + 1) * d].iter_mut().zip(zi).for_each(|(g, v)| *g += share * v);
                    gradient[k * d + j] += share;
                }
            }
            let ridge = 1.0 / (c * n as f64);
            gradient.iter_mut().zip(w).for_each(|(g, v)| *g += ridge * v);
            loss / n as f64 + 0.5 * ridge * w.iter().map(|v| v * v).sum::<f64>()
        };
        let mut theta = minimum(size, &mut value);
        let (w, b) = theta.split_at(k * d);
        let weight = w.to_vec();
        let bias = (0..k)
            .map(|j| b[j] - weight[j * d..(j + 1) * d].iter().zip(&mean).map(|(a, m)| a * m).sum::<f64>())
            .collect();
        wipe(&mut theta);
        wipe(&mut z);
        wipe(&mut mean);
        (weight, bias)
    }
}

/// `p W^T + bias` for one vector, into `out`.
fn scores(weight: &[f64], bias: &[f64], p: &[f64], out: &mut [f64]) {
    let d = p.len();
    for (j, slot) in out.iter_mut().enumerate() {
        *slot = bias[j] + weight[j * d..(j + 1) * d].iter().zip(p).map(|(a, v)| a * v).sum::<f64>();
    }
}

/// How small every part of the gradient is at what [`minimum`] calls the minimum, and the
/// most steps it takes to get there.
const FLAT: f64 = 1.0e-9;
const STEPS: usize = 20_000;
const MEMORY: usize = 30;

/// The minimum of a smooth convex function of `size` numbers, from zero: L-BFGS with a
/// line search that halves the step until the value has fallen as far as the slope says
/// it should. `value` gives the function and fills in its gradient.
fn minimum(size: usize, value: &mut dyn FnMut(&[f64], &mut [f64]) -> f64) -> Vec<f64> {
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let mut x = vec![0.0; size];
    let mut gradient = vec![0.0; size];
    let mut f = value(&x, &mut gradient);
    let mut kept: std::collections::VecDeque<(Vec<f64>, Vec<f64>, f64)> = Default::default();
    let (mut trial, mut trial_gradient) = (vec![0.0; size], vec![0.0; size]);
    for _ in 0..STEPS {
        if gradient.iter().all(|g| g.abs() < FLAT) {
            break;
        }
        // The two-loop recursion: the direction the kept steps say is downhill.
        let mut direction: Vec<f64> = gradient.iter().map(|g| -g).collect();
        let mut alphas = Vec::with_capacity(kept.len());
        for (s, y, rho) in kept.iter().rev() {
            let alpha = rho * dot(s, &direction);
            direction.iter_mut().zip(y).for_each(|(q, y)| *q -= alpha * y);
            alphas.push(alpha);
        }
        if let Some((s, y, _)) = kept.back() {
            let scale = dot(s, y) / dot(y, y);
            direction.iter_mut().for_each(|q| *q *= scale);
        }
        for ((s, y, rho), alpha) in kept.iter().zip(alphas.iter().rev()) {
            let beta = rho * dot(y, &direction);
            direction.iter_mut().zip(s).for_each(|(q, s)| *q += (alpha - beta) * s);
        }
        let mut slope = dot(&gradient, &direction);
        if slope >= 0.0 {
            // Not downhill (rounding, at the very end): the gradient's own direction.
            direction = gradient.iter().map(|g| -g).collect();
            slope = -dot(&gradient, &gradient);
            kept.clear();
        }
        let mut step = if kept.is_empty() { 1.0 / (-slope).sqrt().max(1.0) } else { 1.0 };
        let mut moved = false;
        for _ in 0..60 {
            trial.iter_mut().zip(&x).zip(&direction).for_each(|((t, x), p)| *t = x + step * p);
            let now = value(&trial, &mut trial_gradient);
            // Far enough down by the value, or, where the value can no longer tell (the last
            // digits of a 64-bit number), a slope along the step that has flattened.
            let by_value = now <= f + 1.0e-4 * step * slope;
            let by_slope = now <= f + 1.0e-13 * f.abs() && dot(&trial_gradient, &direction).abs() <= 0.9 * slope.abs();
            if by_value || by_slope {
                let s: Vec<f64> = direction.iter().map(|p| step * p).collect();
                let y: Vec<f64> = trial_gradient.iter().zip(&gradient).map(|(a, b)| a - b).collect();
                let sy = dot(&s, &y);
                if sy > 1.0e-300 {
                    if kept.len() == MEMORY {
                        kept.pop_front();
                    }
                    kept.push_back((s, y, 1.0 / sy));
                }
                std::mem::swap(&mut x, &mut trial);
                std::mem::swap(&mut gradient, &mut trial_gradient);
                f = now;
                moved = true;
                break;
            }
            step *= 0.5;
        }
        if !moved {
            break;
        }
    }
    for (s, y, _) in kept.iter_mut() {
        wipe(s);
        wipe(y);
    }
    wipe(&mut trial);
    x
}

/// A set of labels as a device sorts texts into them: weights and a bias a label.
pub struct Head {
    /// The encoder the vectors are of. A head answers for no other.
    pub encoder: String,
    labels: Vec<String>,
    /// Rows each label was fitted with.
    taught: Vec<u32>,
    width: usize,
    weight: Vec<f64>,
    bias: Vec<f64>,
}

impl Drop for Head {
    fn drop(&mut self) {
        wipe(&mut self.weight);
        wipe(&mut self.bias);
    }
}

impl std::fmt::Debug for Head {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Head({} labels for {})", self.labels.len(), self.encoder)
    }
}

const HEAD_MAGIC: &[u8; 4] = b"BAPH";
const HEAD_VERSION: u32 = 2;

impl Head {
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// How many rows each label was fitted with, in the labels' order.
    pub fn taught(&self) -> &[u32] {
        &self.taught
    }

    /// The labels of `vector`, best first: `most` of them, and never more than
    /// [`MAX_NAMED`], since every further place tells more of the vector. Of equal scores
    /// the label named first comes first. Labels alone: no score leaves here.
    pub fn nearest(&self, vector: &Vector, most: usize) -> Vec<&str> {
        if vector.values().len() != self.width {
            return Vec::new();
        }
        let mut found = vec![0.0; self.labels.len()];
        scores(&self.weight, &self.bias, vector.values(), &mut found);
        let mut order: Vec<usize> = (0..found.len()).collect();
        order.sort_by(|a, b| found[*b].total_cmp(&found[*a]).then(a.cmp(b)));
        wipe(&mut found);
        order.iter().take(most.clamp(1, MAX_NAMED)).map(|label| self.labels[*label].as_str()).collect()
    }

    /// The head as the device keeps it in its own store, beside the secret key and as
    /// closely: it is made of decrypted values. Not for a caller, and nothing a binding
    /// returns.
    pub fn kept(&self) -> Vec<u8> {
        let header = serde_json::json!({"encoder": self.encoder, "labels": self.labels, "taught": self.taught, "width": self.width});
        let header = header.to_string().into_bytes();
        let mut out = HEAD_MAGIC.to_vec();
        out.extend(HEAD_VERSION.to_le_bytes());
        out.extend((header.len() as u32).to_le_bytes());
        out.extend(header);
        out.extend(self.weight.iter().chain(&self.bias).flat_map(|v| v.to_le_bytes()));
        out
    }

    /// A head read back from the device's store.
    pub fn from_kept(bytes: &[u8]) -> Result<Head, Error> {
        let whole = || bad("what is kept as a head is not one");
        if bytes.len() < 12 || &bytes[..4] != HEAD_MAGIC || bytes[4..8] != HEAD_VERSION.to_le_bytes() {
            return Err(whole());
        }
        let length = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")) as usize;
        let header: Value = bytes.get(12..12 + length).and_then(|h| serde_json::from_slice(h).ok()).ok_or_else(whole)?;
        let labels: Vec<String> = serde_json::from_value(header["labels"].clone()).map_err(|_| whole())?;
        let taught: Vec<u32> = serde_json::from_value(header["taught"].clone()).map_err(|_| whole())?;
        let width = header["width"].as_u64().ok_or_else(whole)? as usize;
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut numbers = words(&bytes[12 + length..], f64::from_le_bytes);
        let fits = width > 0
            && taught.len() == labels.len()
            && numbers.len() == labels.len() * (width + 1)
            && bytes.len() == 12 + length + 8 * numbers.len()
            && numbers.iter().all(|v| v.is_finite());
        if check(&names).is_err() || !fits {
            wipe(&mut numbers);
            return Err(whole());
        }
        let bias = numbers.split_off(labels.len() * width);
        Ok(Head { encoder: header["encoder"].as_str().ok_or_else(whole)?.to_string(), labels, taught, width, weight: numbers, bias })
    }
}
