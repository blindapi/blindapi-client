//! Numbers to a polynomial and back: CKKS packed encoding at full packing.
//!
//! Slot j of a polynomial m is m at the (5^j)-th power of the first 4·slots-th root of one.
//! With w_i = m_i + i·m_(i + slots), that is the sum of w_i times the root to the power
//! 5^j · i, which a transform of `slots` complex numbers computes. The order of the slots is
//! part of the format.

use std::f64::consts::PI;

#[derive(Clone, Copy)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    fn times(self, w: Complex) -> Complex {
        Complex { re: self.re * w.re - self.im * w.im, im: self.re * w.im + self.im * w.re }
    }
}

pub struct Encoder {
    slots: usize,
    /// For each stage of half-length h (1, 2, 4, ...), at h - 1: the root of order 8h to the
    /// powers 5^j modulo 8h, j below h.
    twiddles: Vec<Complex>,
}

impl Encoder {
    pub fn new(slots: usize) -> Encoder {
        assert!(slots.is_power_of_two());
        let mut twiddles = Vec::with_capacity(slots);
        let mut h = 1;
        while h < slots.max(2) {
            let order = 8 * h;
            let mut power = 1usize;
            for _ in 0..h {
                let angle = 2.0 * PI * power as f64 / order as f64;
                twiddles.push(Complex { re: angle.cos(), im: angle.sin() });
                power = power * 5 % order;
            }
            h *= 2;
        }
        Encoder { slots, twiddles }
    }

    fn reorder(&self, values: &mut [Complex]) {
        let bits = self.slots.trailing_zeros();
        if bits == 0 {
            return;
        }
        for i in 0..self.slots {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                values.swap(i, j);
            }
        }
    }

    /// The polynomial whose slots are `values` at `scale`: its 2·slots coefficients as whole
    /// numbers. Fewer values than slots leaves the rest zero.
    pub fn encode(&self, values: &[f64], scale: f64) -> Result<Vec<i128>, String> {
        self.encode_both(values, &[], scale)
    }

    /// The same with a second row of values in the imaginary halves of the slots: slot j is
    /// `values[j] + i · imaginary[j]`. A slot is a complex number, and a row of real values
    /// uses half of it.
    pub fn encode_both(&self, values: &[f64], imaginary: &[f64], scale: f64) -> Result<Vec<i128>, String> {
        if values.len() > self.slots || imaginary.len() > self.slots {
            return Err(format!("{} values for {} slots", values.len().max(imaginary.len()), self.slots));
        }
        if values.iter().chain(imaginary).any(|v| !v.is_finite()) {
            return Err("a value is not a finite number".into());
        }
        let mut w: Vec<Complex> =
            (0..self.slots).map(|i| Complex { re: values.get(i).copied().unwrap_or(0.0), im: imaginary.get(i).copied().unwrap_or(0.0) }).collect();
        let mut len = self.slots;
        while len >= 2 {
            let h = len / 2;
            let twiddles = &self.twiddles[h - 1..2 * h - 1];
            for block in w.chunks_exact_mut(len) {
                let (low, high) = block.split_at_mut(h);
                for j in 0..h {
                    let (u, v) = (low[j], high[j]);
                    low[j] = Complex { re: u.re + v.re, im: u.im + v.im };
                    let conjugate = Complex { re: twiddles[j].re, im: -twiddles[j].im };
                    high[j] = Complex { re: u.re - v.re, im: u.im - v.im }.times(conjugate);
                }
            }
            len = h;
        }
        self.reorder(&mut w);
        let factor = scale / self.slots as f64;
        let mut out = vec![0i128; 2 * self.slots];
        for (i, x) in w.iter().enumerate() {
            let (re, im) = ((x.re * factor).round(), (x.im * factor).round());
            if re.abs() >= 1e36 || im.abs() >= 1e36 {
                return Err("values too large for the scale".into());
            }
            out[i] = re as i128;
            out[i + self.slots] = im as i128;
        }
        Ok(out)
    }

    /// The slots of a polynomial given as real coefficients (already divided by the scale):
    /// their real halves.
    pub fn decode(&self, coefficients: &[f64]) -> Vec<f64> {
        self.slots_of(coefficients).iter().map(|x| x.re).collect()
    }

    /// Both halves of the slots: the real ones and the imaginary ones.
    pub fn decode_both(&self, coefficients: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let w = self.slots_of(coefficients);
        (w.iter().map(|x| x.re).collect(), w.iter().map(|x| x.im).collect())
    }

    fn slots_of(&self, coefficients: &[f64]) -> Vec<Complex> {
        assert_eq!(coefficients.len(), 2 * self.slots);
        let mut w: Vec<Complex> = (0..self.slots).map(|i| Complex { re: coefficients[i], im: coefficients[i + self.slots] }).collect();
        self.reorder(&mut w);
        let mut len = 2;
        while len <= self.slots {
            let h = len / 2;
            let twiddles = &self.twiddles[h - 1..2 * h - 1];
            for block in w.chunks_exact_mut(len) {
                let (low, high) = block.split_at_mut(h);
                for j in 0..h {
                    let (u, v) = (low[j], high[j].times(twiddles[j]));
                    low[j] = Complex { re: u.re + v.re, im: u.im + v.im };
                    high[j] = Complex { re: u.re - v.re, im: u.im - v.im };
                }
            }
            len *= 2;
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_the_polynomial_at_powers_of_five() {
        // The definition, the slow way, on a ring of 32 coefficients.
        let slots = 16;
        let encoder = Encoder::new(slots);
        let values: Vec<f64> = (0..slots).map(|i| ((i * 37 % 11) as f64 - 5.0) / 3.0).collect();
        let scale = (1u64 << 40) as f64;
        let m = encoder.encode(&values, scale).unwrap();
        let order = 4 * slots;
        let mut power = 1usize;
        for j in 0..slots {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, &c) in m.iter().enumerate() {
                let angle = 2.0 * PI * ((power * i) % order) as f64 / order as f64;
                re += c as f64 * angle.cos();
                im += c as f64 * angle.sin();
            }
            assert!((re / scale - values[j]).abs() < 1e-9, "slot {j}: {} for {}", re / scale, values[j]);
            assert!((im / scale).abs() < 1e-9);
            power = power * 5 % order;
        }
    }

    #[test]
    fn decoding_undoes_encoding() {
        let slots = 1 << 15;
        let encoder = Encoder::new(slots);
        let values: Vec<f64> = (0..slots).map(|i| ((i * 7919 % 2003) as f64 - 1001.0) / 250.0).collect();
        let scale = 2f64.powi(54);
        let m = encoder.encode(&values, scale).unwrap();
        let back = encoder.decode(&m.iter().map(|&c| c as f64 / scale).collect::<Vec<_>>());
        let worst = values.iter().zip(&back).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(worst < 1e-9, "off by {worst}");
        assert!(encoder.encode(&vec![0.0; slots + 1], scale).is_err());
        assert!(encoder.encode(&[f64::NAN], scale).is_err());
    }
}
