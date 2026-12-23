//! A page's ciphertexts: sealed under the secret key, opened with it, and the `.ct` file form.
//!
//! A ciphertext is two polynomials (c0, c1) over the first few ciphertext primes with
//! c0 + c1 * s = m + e: m the encoded values, e a small error. c1 is uniform, grown from a seed
//! as a key's uniform half is.
//!
//! What comes back from the server is opened on the chain's terms and not on its own
//! ([`Sealer::open_reply`]): a reply's header is the server's to write, and a device that
//! opened whatever a header described would let the server choose the arithmetic its reply
//! is read in.

use crate::chain::Chain;
use crate::encode::Encoder;
use crate::sample::{error, uniform, Seeds};
use crate::secret::{Secret, Transformed};
use std::io::{Read, Write};
use std::ops::Deref;
use zeroize::Zeroize;

const MAGIC: &[u8; 4] = b"BACT";
const VERSION: u32 = 1;
/// A ciphertext that carries more than one row of values says so in a word and is this version.
const VERSION_CARRYING: u32 = 2;

/// What a ciphertext carries beyond one row of values in the real halves of its slots, as bits
/// of its word. None of it is secret.
pub mod carries {
    /// A second row, in the imaginary halves.
    pub const TWO: u32 = 1;
    /// The row's first normalisation in the imaginary halves, both halved by the device.
    pub const NORMED: u32 = 2;
    /// Its rows are pages of their own (the windows of a text).
    pub const APART: u32 = 4;
    pub const KNOWN: u32 = TWO | NORMED | APART;

    /// Whether the imaginary halves hold values.
    pub fn both_halves(word: u32) -> bool {
        word & (TWO | NORMED) != 0
    }
}

pub struct Ciphertext {
    pub n: usize,
    pub slots: usize,
    /// 1 for an ordinary ciphertext; more for a product that still owes a rescale, whose
    /// scale is then the product's.
    pub degree: u32,
    /// The scale its values are encoded at.
    pub scale: f64,
    /// `parts[part][prime]` is n coefficients, each below its prime.
    pub parts: Vec<Vec<Vec<u32>>>,
    /// What it carries ([`carries`]); 0 for one row of values, which is every ciphertext of
    /// version 1.
    pub carries: u32,
}

impl Ciphertext {
    pub fn primes(&self) -> usize {
        self.parts[0].len()
    }

    pub fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(MAGIC)?;
        // One row of values is written as it always was; anything more is version 2.
        let version = if self.carries == 0 { VERSION } else { VERSION_CARRYING };
        for field in [version, self.n as u32, self.primes() as u32, self.parts.len() as u32, self.degree, self.slots as u32] {
            out.write_all(&field.to_le_bytes())?;
        }
        if self.carries != 0 {
            out.write_all(&self.carries.to_le_bytes())?;
        }
        out.write_all(&self.scale.to_le_bytes())?;
        let mut bytes = Vec::with_capacity(4 * self.n);
        for limb in self.parts.iter().flatten() {
            bytes.clear();
            bytes.extend(limb.iter().flat_map(|v| v.to_le_bytes()));
            out.write_all(&bytes)?;
        }
        Ok(())
    }

    /// The next ciphertext of a file or body, or `None` at its end.
    pub fn read(input: &mut impl Read) -> Result<Option<Ciphertext>, String> {
        let mut head = [0u8; 28];
        let mut got = 0;
        while got < head.len() {
            match input.read(&mut head[got..]).map_err(|e| e.to_string())? {
                0 if got == 0 => return Ok(None),
                0 => return Err("a ciphertext is cut short".into()),
                count => got += count,
            }
        }
        let field = |i: usize| u32::from_le_bytes(head[4 + 4 * i..8 + 4 * i].try_into().unwrap());
        if &head[..4] != MAGIC || (field(0) != VERSION && field(0) != VERSION_CARRYING) {
            return Err("not a ciphertext of this version".into());
        }
        let (n, primes, parts, degree, slots) = (field(1) as usize, field(2) as usize, field(3) as usize, field(4), field(5) as usize);
        let mut word = [0u8; 4];
        if field(0) == VERSION_CARRYING {
            input.read_exact(&mut word).map_err(|_| "a ciphertext is cut short")?;
        }
        let carries = u32::from_le_bytes(word);
        if (field(0) == VERSION_CARRYING) != (carries != 0) || carries & !carries::KNOWN != 0 {
            return Err("a ciphertext that carries something this library does not know".into());
        }
        let mut tail = [0u8; 8];
        input.read_exact(&mut tail).map_err(|_| "a ciphertext is cut short")?;
        let scale = f64::from_le_bytes(tail);
        if !n.is_power_of_two() || n > 1 << 17 || primes == 0 || primes > 256 || parts != 2 || degree == 0 || slots != n / 2 {
            return Err("a ciphertext of a shape this library does not open".into());
        }
        if !(scale.is_finite() && scale >= 1.0) {
            return Err("a ciphertext with no usable scale".into());
        }
        let mut bytes = vec![0u8; 4 * n];
        let mut limbs = Vec::with_capacity(parts);
        for _ in 0..parts {
            let mut part = Vec::with_capacity(primes);
            for _ in 0..primes {
                input.read_exact(&mut bytes).map_err(|_| "a ciphertext is cut short")?;
                part.push(bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect());
            }
            limbs.push(part);
        }
        Ok(Some(Ciphertext { n, slots, degree, scale, parts: limbs, carries }))
    }
}

/// Seals and opens with one secret key on one chain. The chain is borrowed (`&Chain`) or
/// shared (`Arc<Chain>`), as the holder likes: something that keeps a sealer between pages
/// shares it.
pub struct Sealer<C: Deref<Target = Chain>> {
    chain: C,
    /// The secret at every ciphertext prime, transformed.
    secret: Transformed,
    encoder: Encoder,
}

/// The second polynomial of anything that was encrypted is spread evenly over its prime. It
/// is counted in this many equal stretches of the prime, and a count this many standard
/// deviations from an even share is not what encryption leaves: an honest ciphertext fails
/// about once in 10^80.
const STRETCHES: usize = 16;
const DEVIATIONS: f64 = 20.0;

impl<C: Deref<Target = Chain>> Sealer<C> {
    pub fn new(chain: C, secret: &Secret) -> Result<Sealer<C>, String> {
        chain.may_hold_a_secret()?;
        if secret.n() != chain.n {
            return Err("the secret key is for another ring".into());
        }
        let (secret, encoder) = (secret.transformed(&chain, chain.q), Encoder::new(chain.slots));
        Ok(Sealer { chain, secret, encoder })
    }

    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    /// One row of values as a page's ciphertext, as `params.txt` says a fresh one is.
    pub fn seal(&self, values: &[f64]) -> Result<Ciphertext, String> {
        self.seal_both(values, &[], 0)
    }

    /// A page's ciphertext that carries more than one row: `values` in the real halves of its
    /// slots, `imaginary` (a second row, or the first row's normalisation; empty for none) in
    /// the imaginary halves, and `word` saying which ([`carries`]). It costs the upload of one.
    pub fn seal_both(&self, values: &[f64], imaginary: &[f64], word: u32) -> Result<Ciphertext, String> {
        let (primes, scale) = self.chain.fresh.ok_or("params.txt has no `fresh` line: the service has not said what a page's ciphertext is")?;
        if word & !carries::KNOWN != 0 || carries::both_halves(word) == imaginary.is_empty() {
            return Err("what a ciphertext is said to carry and what it is given differ".into());
        }
        let mut ct = self.seal_parts(values, imaginary, primes, scale, &Seeds::System, 0)?;
        ct.carries = word;
        Ok(ct)
    }

    /// Sealing with everything chosen. Seeds from a root make the same ciphertext every time,
    /// which gives the values away if it is done twice with one root and `index`: tests only.
    pub fn seal_at(&self, values: &[f64], primes: usize, scale: f64, seeds: &Seeds, index: usize) -> Result<Ciphertext, String> {
        self.seal_parts(values, &[], primes, scale, seeds, index)
    }

    fn seal_parts(&self, values: &[f64], imaginary: &[f64], primes: usize, scale: f64, seeds: &Seeds, index: usize) -> Result<Ciphertext, String> {
        let n = self.chain.n;
        if primes == 0 || primes > self.chain.q {
            return Err(format!("{primes} primes, of a chain with {}", self.chain.q));
        }
        let mut message = self.encoder.encode_both(values, imaginary, scale)?;
        let (seed, mut noise) = (seeds.draw(&format!("ct {index} a")), seeds.draw(&format!("ct {index} e")));
        let mut e = error(&noise, "0", n);
        noise.zeroize();
        let (mut c0, mut c1) = (Vec::with_capacity(primes), Vec::with_capacity(primes));
        for i in 0..primes {
            let prime = &self.chain.primes[i];
            let a = uniform(&seed, &i.to_string(), prime);
            let mut b = a.clone();
            prime.ntt(&mut b);
            for (x, &s) in b.iter_mut().zip(&self.secret.0[i]) {
                *x = prime.neg(prime.mul(*x, s));
            }
            prime.intt(&mut b);
            for ((x, &m), &e) in b.iter_mut().zip(&message).zip(&e) {
                let m = match i64::try_from(m) {
                    Ok(small) => prime.signed(small),
                    Err(_) => m.rem_euclid(prime.p as i128) as u32,
                };
                *x = prime.add(prime.add(*x, m), prime.signed(e as i64));
            }
            c0.push(b);
            c1.push(a);
        }
        message.zeroize();
        e.zeroize();
        Ok(Ciphertext { n, slots: self.chain.slots, degree: 1, scale, parts: vec![c0, c1], carries: 0 })
    }

    /// The values a ciphertext holds. Whatever comes out stays on the device, and so does the
    /// fact that something failed or looked wrong: whether a decryption works depends on the
    /// secret key, so a server that learned it could work towards the key.
    pub fn open(&self, ct: &Ciphertext) -> Result<Vec<f64>, String> {
        let (values, mut imaginary) = self.open_both(ct)?;
        imaginary.zeroize();
        Ok(values)
    }

    /// Both halves of a ciphertext's slots: the values in the real halves and those in the
    /// imaginary ones, which are a second row where the ciphertext carries two and nothing but
    /// error where it does not.
    pub fn open_both(&self, ct: &Ciphertext) -> Result<(Vec<f64>, Vec<f64>), String> {
        if ct.n != self.chain.n || ct.slots != self.chain.slots || ct.parts.len() != 2 || ct.primes() > self.chain.q {
            return Err("a ciphertext for another chain".into());
        }
        if ct.parts.iter().flatten().any(|limb| limb.len() != ct.n) {
            return Err("a ciphertext with a part of the wrong size".into());
        }
        self.open_at(ct, ct.scale)
    }

    /// A ciphertext of a reply, opened on the chain's terms: both halves of its slots, or an
    /// error for anything that is not what an honest reply on this chain is. `place` is where
    /// in the chain's list of scales its own is, when the model's file says.
    ///
    /// What is refused, none of which a real reply has:
    ///
    /// * a degree other than 1 (a product that still owes a rescale);
    /// * a scale that is not the chain's own for that place, or, where the place is not
    ///   known, not one of the chain's scales at all (the chain's list, or a fresh
    ///   ciphertext's for a chain without one). It is opened at the chain's number, not at
    ///   the header's;
    /// * a number of primes other than the fewest that hold that scale and the headroom,
    ///   which is what the service sends;
    /// * a second polynomial that is not spread over its prime as encryption leaves it:
    ///   all zero, nearly so, or a handful of values. With a second polynomial of zero a
    ///   file anyone can write opens to whatever its writer chose under every key; with a
    ///   small one it opens to that give or take nothing.
    ///
    /// Every one of these is judged on the bytes that arrived, before the secret key is
    /// used and without it: whether a reply passes says nothing about the key. None of them
    /// makes a reply honest (nothing can); they take away the server's free choice of how a
    /// reply it wrote is read. As with [`Sealer::open`], which of them failed stays here.
    pub fn open_reply(&self, ct: &Ciphertext, place: Option<usize>) -> Result<(Vec<f64>, Vec<f64>), String> {
        let chain = &*self.chain;
        if ct.n != chain.n || ct.slots != chain.slots || ct.parts.len() != 2 || ct.primes() > chain.q {
            return Err("a ciphertext for another chain".into());
        }
        if ct.degree != 1 {
            return Err("a reply that owes a rescale".into());
        }
        let own = match place {
            // The model's file names a place: that entry of the chain's list and no other. A
            // chain without a list has one scale, a fresh ciphertext's, for every place.
            Some(k) if !chain.scales.is_empty() => chain.scales.get(k).copied().filter(|own| (ct.scale / own - 1.0).abs() <= crate::chain::SCALE_TOLERANCE),
            _ => chain.reply_scale(ct.scale),
        }
        .ok_or("a reply at a scale that is not the chain's")?;
        if ct.primes() != chain.primes_to_open(own, chain.q) {
            return Err("a reply on other primes than the ones that open it".into());
        }
        if ct.parts.iter().flatten().any(|limb| limb.len() != ct.n) {
            return Err("a ciphertext with a part of the wrong size".into());
        }
        for (i, limb) in ct.parts[1].iter().enumerate() {
            let p = chain.primes[i].p as u64;
            let mut counts = [0usize; STRETCHES];
            for &value in limb {
                if value as u64 >= p {
                    return Err("a ciphertext with a value outside its prime".into());
                }
                counts[(value as u64 * STRETCHES as u64 / p) as usize] += 1;
            }
            let share = ct.n as f64 / STRETCHES as f64;
            let allowed = DEVIATIONS * (share * (1.0 - 1.0 / STRETCHES as f64)).sqrt();
            if counts.iter().any(|&count| (count as f64 - share).abs() > allowed) {
                return Err("a reply whose second polynomial is not an encryption's".into());
            }
        }
        self.open_at(ct, own)
    }

    /// Both halves of a ciphertext's slots, its values taken to be encoded at `scale`.
    fn open_at(&self, ct: &Ciphertext, scale: f64) -> Result<(Vec<f64>, Vec<f64>), String> {
        // c0 + c1 * s is the message modulo every prime; the first few are enough to know it.
        let count = self.chain.primes_to_open(scale, ct.primes());
        let mut limbs = Vec::with_capacity(count);
        for i in 0..count {
            let prime = &self.chain.primes[i];
            if ct.parts.iter().any(|part| part[i].iter().any(|&v| v >= prime.p)) {
                return Err("a ciphertext with a value outside its prime".into());
            }
            let mut d = ct.parts[1][i].clone();
            prime.ntt(&mut d);
            for (x, &s) in d.iter_mut().zip(&self.secret.0[i]) {
                *x = prime.mul(*x, s);
            }
            prime.intt(&mut d);
            for (x, &c) in d.iter_mut().zip(&ct.parts[0][i]) {
                *x = prime.add(*x, c);
            }
            limbs.push(d);
        }
        // The residues as digits t with x = t0 + p0 * (t1 + p1 * (t2 + ...)), one prime at a
        // time; then the number nearest zero with those residues, as a real number.
        let primes: Vec<u32> = (0..count).map(|i| self.chain.primes[i].p).collect();
        let inverses: Vec<u32> = (0..count).map(|i| self.inverse_of_product(i)).collect();
        let mut coefficients = vec![0f64; ct.n];
        let mut digits = vec![0u32; count];
        for (j, out) in coefficients.iter_mut().enumerate() {
            for i in 0..count {
                let prime = &self.chain.primes[i];
                // What the digits so far come to modulo this prime.
                let have = (0..i).rev().fold(0u32, |acc, k| prime.add(prime.mul(acc, prime.reduce(primes[k] as u64)), prime.reduce(digits[k] as u64)));
                digits[i] = prime.mul(prime.sub(limbs[i][j], have), inverses[i]);
            }
            // Above half the product means a negative number: p - 1 - t are the digits of
            // one less than its size.
            let negative = digits[count - 1] > (primes[count - 1] - 1) / 2;
            let size = (0..count).rev().fold(0f64, |acc, k| {
                let digit = if negative { primes[k] - 1 - digits[k] } else { digits[k] };
                acc * primes[k] as f64 + digit as f64
            });
            *out = if negative { -(size + 1.0) } else { size } / scale;
        }
        digits.zeroize();
        for limb in limbs.iter_mut() {
            limb.zeroize();
        }
        let values = self.encoder.decode_both(&coefficients);
        coefficients.zeroize();
        Ok(values)
    }

    /// 1 / (the product of the first `i` primes), modulo prime `i`.
    fn inverse_of_product(&self, i: usize) -> u32 {
        let prime = &self.chain.primes[i];
        let product = self.chain.product_modulo(0..i, i);
        // p is prime: the inverse is the (p - 2)-th power.
        let (mut base, mut exponent, mut out) = (product, prime.p - 2, prime.reduce(1));
        while exponent > 0 {
            if exponent & 1 == 1 {
                out = prime.mul(out, base);
            }
            base = prime.mul(base, base);
            exponent >>= 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::tests::small;

    fn values(slots: usize, salt: usize) -> Vec<f64> {
        (0..slots).map(|i| (((i + salt) * 7919 % 2003) as f64 - 1001.0) / 500.0).collect()
    }

    #[test]
    fn what_is_sealed_opens() {
        let chain = Chain::parse_made_up(&small(256, 6, 2, 2)).unwrap();
        let secret = Secret::fresh(chain.n);
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let scale = 2f64.powi(40);
        for primes in [2, 3, 6] {
            let x = values(chain.slots, primes);
            let ct = sealer.seal_at(&x, primes, scale, &Seeds::System, 0).unwrap();
            assert_eq!(ct.primes(), primes);
            let back = sealer.open(&ct).unwrap();
            let worst = x.iter().zip(&back).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            assert!(worst < 1e-9, "{primes} primes: off by {worst}");
        }
        // Another secret opens it to nothing like the values.
        let other = Sealer::new(&chain, &Secret::fresh(chain.n)).unwrap();
        let x = values(chain.slots, 0);
        let back = other.open(&sealer.seal_at(&x, 3, scale, &Seeds::System, 0).unwrap()).unwrap();
        assert!(x.iter().zip(&back).any(|(a, b)| (a - b).abs() > 1.0));
    }

    #[test]
    fn sealing_needs_the_fresh_line() {
        let text = small(256, 6, 2, 2);
        let chain = Chain::parse_made_up(&text).unwrap();
        let secret = Secret::fresh(chain.n);
        assert!(Sealer::new(&chain, &secret).unwrap().seal(&[1.0]).is_err());
        let chain = Chain::parse_made_up(&(text + "fresh 4 18014398509481984\n")).unwrap();
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let ct = sealer.seal(&[1.0, -2.5]).unwrap();
        assert_eq!((ct.primes(), ct.scale), (4, 2f64.powi(54)));
        let back = sealer.open(&ct).unwrap();
        assert!((back[0] - 1.0).abs() < 1e-9 && (back[1] + 2.5).abs() < 1e-9 && back[2].abs() < 1e-9);
    }

    #[test]
    fn the_file_form_round_trips() {
        let chain = Chain::parse_made_up(&small(64, 4, 1, 2)).unwrap();
        let secret = Secret::fresh(chain.n);
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let a = sealer.seal_at(&values(chain.slots, 1), 3, 2f64.powi(50), &Seeds::Root([3; 32]), 0).unwrap();
        let b = sealer.seal_at(&values(chain.slots, 2), 2, 2f64.powi(50), &Seeds::Root([3; 32]), 1).unwrap();
        let mut file = Vec::new();
        a.write(&mut file).unwrap();
        b.write(&mut file).unwrap();
        assert_eq!(&file[..4], b"BACT");
        assert_eq!(file.len(), 2 * 36 + 4 * 64 * 2 * (3 + 2));
        let mut input = &file[..];
        let (first, second) = (Ciphertext::read(&mut input).unwrap().unwrap(), Ciphertext::read(&mut input).unwrap().unwrap());
        assert!(Ciphertext::read(&mut input).unwrap().is_none());
        assert_eq!((first.parts, first.scale, first.slots), (a.parts, a.scale, 32));
        assert_eq!(second.parts, b.parts);
        assert!(Ciphertext::read(&mut &file[..100]).is_err());
        file[0] = b'X';
        assert!(Ciphertext::read(&mut &file[..]).is_err());
    }

    /// A second row of values rides in the imaginary halves of the slots: sealed with the
    /// first in one ciphertext of the same size, opened as two rows, and said in a word that
    /// makes the file form version 2. A ciphertext of one row stays version 1, byte for byte.
    #[test]
    fn two_rows_in_one_ciphertext() {
        let chain = Chain::parse_made_up(&small(256, 6, 2, 2)).unwrap();
        let secret = Secret::fresh(chain.n);
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let (x, y) = (values(chain.slots, 5), values(chain.slots, 11));
        let off = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        let mut two = sealer.seal_parts(&x, &y, 3, 2f64.powi(40), &Seeds::System, 0).unwrap();
        two.carries = carries::TWO | carries::APART;
        let one = sealer.seal_at(&x, 3, 2f64.powi(40), &Seeds::System, 0).unwrap();
        let (real, imaginary) = sealer.open_both(&two).unwrap();
        assert!(off(&real, &x) < 1e-9 && off(&imaginary, &y) < 1e-9);
        // What `open` gives is the first row, and a ciphertext of one row has nothing in the
        // imaginary halves but error.
        assert!(off(&sealer.open(&two).unwrap(), &x) < 1e-9);
        let (alone, nothing) = sealer.open_both(&one).unwrap();
        assert!(off(&alone, &x) < 1e-9 && nothing.iter().all(|v| v.abs() < 1e-9));

        let (mut with, mut without) = (Vec::new(), Vec::new());
        two.write(&mut with).unwrap();
        one.write(&mut without).unwrap();
        assert_eq!(with.len(), without.len() + 4);
        assert_eq!((&with[4..8], &without[4..8]), (&2u32.to_le_bytes()[..], &1u32.to_le_bytes()[..]));
        assert_eq!(&with[28..32], &5u32.to_le_bytes());
        let back = Ciphertext::read(&mut &with[..]).unwrap().unwrap();
        assert_eq!((back.carries, back.scale, &back.parts), (5, two.scale, &two.parts));
        assert_eq!(Ciphertext::read(&mut &without[..]).unwrap().unwrap().carries, 0);
        // A word this library does not know, and a version 2 that carries nothing, are refused.
        let mut unknown = with.clone();
        unknown[28] = 8;
        assert!(Ciphertext::read(&mut &unknown[..]).is_err());
        unknown[28] = 0;
        assert!(Ciphertext::read(&mut &unknown[..]).is_err());
        // What is said and what is given must agree.
        let chain = Chain::parse_made_up(&(small(256, 6, 2, 2) + "fresh 4 18014398509481984\n")).unwrap();
        let sealer = Sealer::new(&chain, &Secret::fresh(chain.n)).unwrap();
        assert!(sealer.seal_both(&x, &[], carries::TWO).is_err());
        assert!(sealer.seal_both(&x, &y, 0).is_err());
        assert!(sealer.seal_both(&x, &y, 8).is_err());
        assert_eq!(sealer.seal_both(&x, &y, carries::NORMED).unwrap().carries, carries::NORMED);
        assert_eq!(sealer.seal_both(&x, &[], carries::APART).unwrap().carries, carries::APART);
        assert_eq!(sealer.seal(&x).unwrap().carries, 0);
    }

    /// A chain on the ring a secret key is used on, with a fresh ciphertext on three primes
    /// at 2^40 and whatever more is said.
    fn reply_chain(more: &str) -> Chain {
        Chain::parse_made_up(&(small(crate::chain::RING, 6, 2, 2) + "fresh 3 1099511627776\nslots 32768\n" + more)).unwrap()
    }

    /// A reply is opened on the chain's terms, not on what its own header says. An
    /// honest reply opens; one that states another scale, comes on other primes or owes a
    /// rescale does not, though every one of them is a well-formed ciphertext that
    /// `open_both` reads without complaint.
    #[test]
    fn a_reply_is_opened_on_the_chains_terms() {
        let chain = reply_chain("");
        let secret = Secret::fresh(chain.n);
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let x = values(chain.slots, 3);
        let off = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        let fresh = 2f64.powi(40);
        // What the service sends: the fewest primes that hold the scale and 40 bits more.
        let honest = sealer.seal_at(&x, 3, fresh, &Seeds::System, 0).unwrap();
        assert!(off(&sealer.open_reply(&honest, None).unwrap().0, &x) < 1e-6);
        assert!(off(&sealer.open_reply(&honest, Some(5)).unwrap().0, &x) < 1e-6, "a chain with one scale has it at every place");
        // The header's scale off by rounding is the chain's scale, and the chain's number is
        // the one the values are read at.
        let mut rounded = sealer.seal_at(&x, 3, fresh, &Seeds::System, 0).unwrap();
        rounded.scale = fresh * (1.0 + 3e-13);
        assert!(off(&sealer.open_reply(&rounded, None).unwrap().0, &x) < 1e-6);

        // A scale of the server's choosing: the same values read a million times larger.
        let mut scaled = sealer.seal_at(&x, 3, fresh, &Seeds::System, 0).unwrap();
        scaled.scale = fresh / 1e6;
        assert!(sealer.open_both(&scaled).unwrap().0.iter().zip(&x).all(|(got, x)| (got - x * 1e6).abs() < 1.0));
        assert!(sealer.open_reply(&scaled, None).unwrap_err().contains("scale"));
        // More primes than open it, or fewer.
        for primes in [2, 4, 6] {
            let other = sealer.seal_at(&x, primes, fresh, &Seeds::System, 0).unwrap();
            assert!(sealer.open_both(&other).is_ok());
            assert!(sealer.open_reply(&other, None).unwrap_err().contains("primes"), "{primes} primes");
        }
        // A product that still owes its rescale.
        let mut owing = sealer.seal_at(&x, 3, fresh, &Seeds::System, 0).unwrap();
        owing.degree = 2;
        assert!(sealer.open_reply(&owing, None).unwrap_err().contains("rescale"));
    }

    /// A forgery that needs no key: a file with nothing in its second polynomial opens to
    /// whatever its writer chose, under any key, and one with next to nothing there opens
    /// to the same give or take nothing. Neither is a reply. An honest one always is.
    #[test]
    fn a_reply_nobody_encrypted_is_not_opened() {
        let chain = reply_chain("");
        let (first, second) = (Secret::fresh(chain.n), Secret::fresh(chain.n));
        let sealers = [Sealer::new(&chain, &first).unwrap(), Sealer::new(&chain, &second).unwrap()];
        let chosen = vec![0.4375; chain.slots];
        let fresh = 2f64.powi(40);
        // The values, encoded as anyone can encode them, with no key anywhere.
        let message = sealers[0].encoder.encode_both(&chosen, &[], fresh).unwrap();
        let written = |second: &dyn Fn(usize, u32) -> u32| {
            let (mut c0, mut c1) = (Vec::new(), Vec::new());
            for prime in &chain.primes[..3] {
                c0.push(message.iter().map(|&m| prime.signed(m as i64)).collect::<Vec<u32>>());
                c1.push((0..chain.n).map(|j| second(j, prime.p)).collect::<Vec<u32>>());
            }
            Ciphertext { n: chain.n, slots: chain.slots, degree: 1, scale: fresh, parts: vec![c0, c1], carries: 0 }
        };
        let forgeries: [(&str, Box<dyn Fn(usize, u32) -> u32>); 4] = [
            ("nothing", Box::new(|_, _| 0)),
            ("a constant", Box::new(|j, _| (j == 0) as u32)),
            ("plus and minus one", Box::new(|j, p| if j % 2 == 0 { 1 } else { p - 1 })),
            ("small numbers", Box::new(|j, p| if j % 3 == 0 { (j % 7) as u32 } else { p - 1 - (j % 5) as u32 })),
        ];
        for (what, second) in &forgeries {
            let forged = written(second.as_ref());
            for sealer in &sealers {
                // Read on its own terms it is the writer's numbers under either key, to
                // four places and better.
                let read = sealer.open_both(&forged).unwrap().0;
                assert!(read.iter().all(|v| (v - 0.4375).abs() < 1e-4), "{what}");
                assert!(sealer.open_reply(&forged, None).unwrap_err().contains("second polynomial"), "{what}");
            }
        }
        // An encryption is never taken for one of these.
        for round in 0..40 {
            let honest = sealers[0].seal_at(&values(chain.slots, round), 3, fresh, &Seeds::System, 0).unwrap();
            assert!(sealers[0].open_reply(&honest, None).is_ok(), "round {round}");
        }
    }

    /// A chain whose scale differs from place to place lists its scales, and a reply states
    /// the one of its own place.
    #[test]
    fn a_reply_states_the_scale_of_its_place_in_the_chain() {
        let text = include_str!("../tests/fixtures/chains/params-shake-8-8.txt");
        let chain = Chain::parse(text).unwrap();
        let secret = Secret::fresh(chain.n);
        let sealer = Sealer::new(&chain, &secret).unwrap();
        let x = values(chain.slots, 9);
        let off = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        // A reply at place 22: four primes, its place's scale.
        let stated = 12616380150551590.0;
        let reply = sealer.seal_at(&x, 4, stated, &Seeds::System, 0).unwrap();
        assert!(off(&sealer.open_reply(&reply, Some(22)).unwrap().0, &x) < 1e-6);
        assert!(off(&sealer.open_reply(&reply, None).unwrap().0, &x) < 1e-6, "one of the chain's scales, where the place is not known");
        // The scale of another place is not this place's, and a place the chain does not
        // have is no place.
        assert!(sealer.open_reply(&reply, Some(23)).unwrap_err().contains("scale"));
        assert!(sealer.open_reply(&reply, Some(27)).unwrap_err().contains("scale"));
        // A fresh ciphertext's own scale is one of the chain's, but a reply is on the four
        // primes that open it, not on a page's twenty.
        let page = sealer.seal(&x).unwrap();
        assert_eq!(page.primes(), 20);
        assert!(sealer.open_reply(&page, None).unwrap_err().contains("primes"));
        // A scale that is no place's.
        let mut other = sealer.seal_at(&x, 4, stated, &Seeds::System, 0).unwrap();
        other.scale = 2f64.powi(54);
        assert!(sealer.open_reply(&other, None).unwrap_err().contains("scale"));
    }
}
