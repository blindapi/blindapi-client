//! Everything random: where seeds come from, and the polynomials grown from them.
//!
//! The same seed gives the same polynomial everywhere, to the last bit.

use crate::arith::Prime;
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::Shake256;
use zeroize::Zeroize;

pub type Seed = [u8; 32];

/// Where 32-byte seeds come from. Every seed is asked for by a label saying what it is for.
pub enum Seeds {
    /// The system's randomness; the label is not used. The only source for real keys.
    System,
    /// Every seed grown from one root by its label, so that two implementations given the same
    /// root make the same keys. The root is as secret as the key: half the seeds are for errors.
    Root(Seed),
}

impl Seeds {
    /// The seeds of one key bundle, grown from `root` for the chain of one `params.txt` and
    /// for no other, and for one secret key and no other: the root a device draws for an
    /// upload is mixed with that file's hash and with the key before any seed is grown
    /// from it.
    ///
    /// A secret key serves every file of one set of parameters ([`Chain::secret_id`]), so
    /// two bundles can be made from one secret. Made from one root too, a key for the same
    /// rotation would get the same error polynomial in both, and where the two files
    /// expand a key's public seed differently its uniform half would differ: the
    /// difference of the two published keys is then `(a1 - a2) * s`, which gives the
    /// secret key away. Bound to the file, a root that is reused for another file (by a
    /// mistake in the device's own book-keeping, since it draws a new one for every
    /// upload) grows other seeds there, errors included.
    ///
    /// The key is bound for the same reason. A device renews its secret key, and for a
    /// moment two programs on one store may be sending keys made from two secrets. One
    /// root for both would put one error and one uniform half under each, and the
    /// difference of the two published keys would be `a * (s2 - s1)`, with `a` public:
    /// both secrets, near enough. Bound to the key, the same root grows other seeds for
    /// another secret, whatever the store hands back and however a server times its
    /// answers.
    ///
    /// The programs' `--root`, which is
    /// for comparing two implementations of the key program, is the root itself
    /// ([`Seeds::Root`]) and is no part of anything a user's device does.
    pub fn for_bundle(root: &Seed, chain: &crate::Chain, secret: &crate::Secret) -> Seeds {
        Seeds::Root(root_of_key(root, chain.id(), secret))
    }

    pub fn draw(&self, label: &str) -> Seed {
        let mut seed = [0u8; 32];
        match self {
            Seeds::System => getrandom::getrandom(&mut seed).expect("the system gave no randomness"),
            Seeds::Root(root) => stream(root, label).read(&mut seed),
        }
        seed
    }
}

/// A bundle's root as its seeds are grown from it: the SHA-256 of a fixed line, the root,
/// the hash of the chain's `params.txt` (64 hex digits, as text) and the secret key as it
/// is kept (a byte a coefficient).
pub fn root_of_key(root: &Seed, chain_id: &str, secret: &crate::Secret) -> Seed {
    let mut key = secret.to_bytes();
    // Room for all of it at once, so that no copy is left behind by a growing buffer.
    let mut said = Vec::with_capacity(128 + key.len());
    said.extend_from_slice(b"blindapi key bundle root, 2\n");
    said.extend_from_slice(root);
    said.extend_from_slice(chain_id.as_bytes());
    said.extend_from_slice(&key);
    key.zeroize();
    let bound = <sha2::Sha256 as sha2::Digest>::digest(&said).into();
    said.zeroize();
    bound
}

impl Drop for Seeds {
    fn drop(&mut self) {
        if let Seeds::Root(root) = self {
            root.zeroize();
        }
    }
}

fn stream(seed: &Seed, label: &str) -> impl XofReader {
    let mut hash = Shake256::default();
    hash.update(seed);
    hash.update(label.as_bytes());
    hash.finalize_xof()
}

/// Reads the stream of `seed` and `label` eight bytes at a time, as little-endian numbers.
fn words(seed: &Seed, label: &str, count: usize, mut each: impl FnMut(usize, u64)) {
    let mut reader = stream(seed, label);
    let mut block = [0u8; 8 * 1024];
    let mut at = 0;
    while at < count {
        let take = (count - at).min(block.len() / 8);
        reader.read(&mut block[..8 * take]);
        for chunk in block[..8 * take].chunks_exact(8) {
            each(at, u64::from_le_bytes(chunk.try_into().unwrap()));
            at += 1;
        }
    }
    block.zeroize();
}

/// The uniform half of a key or a ciphertext on one prime, as coefficients.
pub fn uniform(seed: &Seed, label: &str, prime: &Prime) -> Vec<u32> {
    let mut out = vec![0u32; prime.n];
    words(seed, label, prime.n, |i, word| out[i] = prime.reduce(word));
    out
}

/// A discrete Gaussian of width 3.2 as a table: entry j is the chance of a magnitude of j or
/// less, times 2^63, rounded down. Magnitudes of 30 and more (chance below 2^-62) never occur.
const MAGNITUDES: [u64; 29] = [
    1149872835429266008,
    3340023666152832877,
    5231742854224525755,
    6713673034491318533,
    7766573326200196558,
    8445050402542556633,
    8841576285654612683,
    9051758678878186096,
    9152802451769415979,
    9196859074767746705,
    9214281206174004120,
    9220529764022708440,
    9222562339745873205,
    9223161995634596963,
    9223322447917711088,
    9223361386320111732,
    9223369956674611011,
    9223371667508612690,
    9223371977254386295,
    9223372028116140532,
    9223372035690845298,
    9223372036713969870,
    9223372036839307001,
    9223372036853232777,
    9223372036854636067,
    9223372036854764319,
    9223372036854774950,
    9223372036854775749,
    9223372036854775804,
];

/// A small error polynomial: one for all the primes of an encryption. Each coefficient takes
/// eight bytes of the stream: the lowest bit is its sign, the other 63 pick its magnitude, the
/// number of table entries they are not below.
pub fn error(seed: &Seed, label: &str, n: usize) -> Vec<i8> {
    let mut out = vec![0i8; n];
    words(seed, label, n, |i, word| {
        let pick = word >> 1;
        // Every entry is looked at, whatever the value: no early way out.
        let magnitude = MAGNITUDES.iter().map(|&edge| (edge <= pick) as i8).sum::<i8>();
        out[i] = if word & 1 == 1 { -magnitude } else { magnitude };
    });
    out
}

/// The fewest and the most bits a wide error's numbers have ([`wide`]).
pub const WIDE_BITS: std::ops::RangeInclusive<usize> = 8..=512;

/// A wide error polynomial, for the one key that may have one: the key down to the
/// sparse helper secret. In whole numbers only, so that it is the same everywhere: each coefficient is four numbers of
/// `bits` bits added, less 2^(bits + 1), which lies in [-2^(bits + 1), 2^(bits + 1) - 4]
/// with a bell-like shape and a standard deviation of 2^bits over the root of three. A
/// number is `ceil(bits / 8)` bytes of the stream of the seed and the label and " wide",
/// little-endian, its top bits masked off; coefficient k takes numbers 4k to 4k + 3.
///
/// A coefficient is far wider than a prime, so what is kept is the numbers themselves, and
/// the polynomial is asked for one prime at a time ([`Wide::modulo`]). Wiped when dropped.
pub struct Wide {
    /// The numbers as the stream gave them, masked.
    raw: Vec<u8>,
    /// Bytes a number.
    size: usize,
    bits: usize,
}

impl Drop for Wide {
    fn drop(&mut self) {
        self.raw.zeroize();
    }
}

pub fn wide(seed: &Seed, label: &str, n: usize, bits: usize) -> Wide {
    assert!(WIDE_BITS.contains(&bits), "a wide error of {bits} bits");
    let size = bits.div_ceil(8);
    let mut raw = vec![0u8; 4 * size * n];
    stream(seed, &format!("{label} wide")).read(&mut raw);
    // The bits of a number's last byte that are its own.
    let top = 0xffu8 >> (8 * size - bits);
    raw.chunks_exact_mut(size).for_each(|number| number[size - 1] &= top);
    Wide { raw, size, bits }
}

impl Wide {
    /// The polynomial at one prime: every coefficient as a number below `p`.
    pub fn modulo(&self, p: u32) -> Vec<u32> {
        let p = p as u64;
        // 2^(bits + 1), which every coefficient has taken off it.
        let centre = (0..=self.bits).fold(1u64, |power, _| power * 2 % p);
        self.raw
            .chunks_exact(4 * self.size)
            .map(|four| {
                // Each number from its last byte down, as it is written.
                let sum: u64 = four.chunks_exact(self.size).map(|number| number.iter().rev().fold(0u64, |r, &byte| (r * 256 + byte as u64) % p)).sum();
                ((sum + p - centre) % p) as u32
            })
            .collect()
    }
}

/// A secret with exactly `weight` coefficients that are not zero, the +1s within one of half of
/// them. The stream of the seed and "sparse" is read
/// eight bytes a draw: the lowest bit is the sign (set for +1), the rest modulo n the place; a
/// place already taken is passed over. When `weight` are placed and the +1s are too many or too
/// few, everything is cleared and the draws go on from where the stream is.
pub fn sparse(seed: &Seed, n: usize, weight: usize) -> Vec<i8> {
    assert!(n.is_power_of_two() && weight <= n);
    let mut reader = stream(seed, "sparse");
    let mut out = vec![0i8; n];
    loop {
        out.fill(0);
        let (mut placed, mut plus) = (0, 0);
        while placed < weight {
            let mut draw = [0u8; 8];
            reader.read(&mut draw);
            let word = u64::from_le_bytes(draw);
            let place = (word >> 1) as usize & (n - 1);
            if out[place] == 0 {
                out[place] = if word & 1 == 1 { 1 } else { -1 };
                placed += 1;
                plus += (word & 1) as usize;
            }
        }
        if plus + 1 >= weight / 2 && plus <= weight / 2 + 1 {
            return out;
        }
    }
}

/// A fresh secret: n coefficients, each -1, 0 or 1 with equal chance, from the system.
pub fn secret(n: usize) -> Vec<i8> {
    let mut out = Vec::with_capacity(n);
    let mut bytes = [0u8; 256];
    while out.len() < n {
        getrandom::getrandom(&mut bytes).expect("the system gave no randomness");
        // Two bits at a time; the fourth value is thrown away so the three are equally likely.
        for byte in bytes {
            for shift in [0, 2, 4, 6] {
                let two = (byte >> shift) & 3;
                if two < 3 && out.len() < n {
                    out.push(two as i8 - 1);
                }
            }
        }
    }
    bytes.zeroize();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_from_a_root_depend_on_the_label() {
        let seeds = Seeds::Root([7; 32]);
        assert_eq!(seeds.draw("relin a"), seeds.draw("relin a"));
        assert_ne!(seeds.draw("relin a"), seeds.draw("relin e"));
        assert_ne!(Seeds::System.draw("x"), Seeds::System.draw("x"));
    }

    #[test]
    fn uniform_is_the_stream_reduced() {
        let chain = crate::chain::Chain::parse_made_up(&crate::chain::tests::small(64, 1, 1, 1)).unwrap();
        let prime = &chain.primes[0];
        let seed = [1u8; 32];
        let got = uniform(&seed, "0.3", prime);
        let mut raw = [0u8; 8 * 64];
        stream(&seed, "0.3").read(&mut raw);
        for (i, chunk) in raw.chunks_exact(8).enumerate() {
            assert_eq!(got[i] as u64, u64::from_le_bytes(chunk.try_into().unwrap()) % prime.p as u64);
        }
    }

    #[test]
    fn errors_have_the_right_width() {
        let e = error(&[2u8; 32], "0", 1 << 16);
        let mean = e.iter().map(|&x| x as f64).sum::<f64>() / e.len() as f64;
        let variance = e.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / e.len() as f64;
        assert!(mean.abs() < 0.05, "mean {mean}");
        assert!((variance.sqrt() - 3.2).abs() < 0.05, "width {}", variance.sqrt());
        assert!(e.iter().all(|x| x.abs() <= 29));
        assert_eq!(error(&[2u8; 32], "0", 64), e[..64]);
        assert_ne!(error(&[2u8; 32], "1", 64), e[..64]);
    }

    #[test]
    fn sparse_secrets_have_their_weight() {
        for salt in 0..50u8 {
            let s = sparse(&[salt; 32], 1 << 12, 32);
            let plus = s.iter().filter(|&&x| x == 1).count();
            let minus = s.iter().filter(|&&x| x == -1).count();
            assert_eq!(plus + minus, 32);
            assert!((15..=17).contains(&plus), "{plus} of 32 are +1");
            assert_eq!(s, sparse(&[salt; 32], 1 << 12, 32));
        }
        assert_ne!(sparse(&[1; 32], 1 << 12, 32), sparse(&[2; 32], 1 << 12, 32));
    }

    #[test]
    fn secrets_are_ternary_and_balanced() {
        let s = secret(1 << 16);
        assert_eq!(s.len(), 1 << 16);
        for value in [-1i8, 0, 1] {
            let share = s.iter().filter(|&&x| x == value).count() as f64 / s.len() as f64;
            assert!((share - 1.0 / 3.0).abs() < 0.02, "{value}: {share}");
        }
    }

    /// A coefficient of a wide error in full, as decimal digits: for holding it to the
    /// reference's own numbers. Limbs of 32 bits, the least first.
    fn decimal(wide: &Wide, k: usize) -> String {
        let limbs = wide.size.div_ceil(4) + 1;
        let mut sum = vec![0u64; limbs];
        for number in wide.raw[4 * wide.size * k..4 * wide.size * (k + 1)].chunks_exact(wide.size) {
            for (i, four) in number.chunks(4).enumerate() {
                sum[i] += four.iter().rev().fold(0u64, |word, &byte| word << 8 | byte as u64);
            }
        }
        // Carries; then the sum against 2^(bits + 1), the larger less the smaller.
        (0..limbs - 1).for_each(|i| {
            sum[i + 1] += sum[i] >> 32;
            sum[i] &= 0xffff_ffff;
        });
        let mut centre = vec![0u64; limbs];
        centre[(wide.bits + 1) / 32] = 1 << ((wide.bits + 1) % 32);
        let negative = sum.iter().rev().lt(centre.iter().rev());
        let (mut large, small) = if negative { (centre, sum) } else { (sum, centre) };
        let mut borrow = 0;
        for i in 0..limbs {
            let taken = small[i] + borrow;
            borrow = (large[i] < taken) as u64;
            large[i] = large[i] + (borrow << 32) - taken;
        }
        // To decimal, nine digits at a time.
        let mut digits = Vec::new();
        while large.iter().any(|&limb| limb != 0) {
            let mut rest = 0u64;
            for limb in large.iter_mut().rev() {
                let whole = rest << 32 | *limb;
                (*limb, rest) = (whole / 1_000_000_000, whole % 1_000_000_000);
            }
            digits.push(rest);
        }
        let Some(first) = digits.pop() else { return "0".into() };
        let rest: String = digits.iter().rev().map(|nine| format!("{nine:09}")).collect();
        format!("{}{first}{rest}", if negative { "-" } else { "" })
    }

    /// Recorded vectors (`tests/fixtures/wide-error.json`): three short cases coefficient for coefficient, and
    /// 65,536 coefficients of 141 bits by the hash of their decimal lines. And at a prime
    /// each coefficient is that number's residue.
    #[test]
    fn wide_errors_are_the_references() {
        use sha3::{Digest, Sha3_256};
        let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/wide-error.json")).unwrap();
        let file: serde_json::Value = serde_json::from_slice(&file).unwrap();
        let cases = file["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 4);
        let (mut held, mut hashed) = (0, 0);
        for case in cases {
            let text = |name: &str| case[name].as_str().unwrap().to_string();
            let number = |name: &str| case[name].as_u64().unwrap() as usize;
            let seed: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&text("seed")[2 * i..2 * i + 2], 16).unwrap()).collect();
            let (n, bits) = (number("n"), number("bits"));
            let e = wide(&seed.try_into().unwrap(), &text("label"), n, bits);
            let listed: Vec<String> = (0..n).map(|k| decimal(&e, k)).collect();
            match case.get("coefficients") {
                Some(wanted) => {
                    let wanted: Vec<&str> = wanted.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
                    assert_eq!(listed, wanted, "{bits} bits");
                    held += n;
                }
                None => {
                    let digest: String = Sha3_256::digest(listed.join("\n").as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
                    assert_eq!(digest, text("sha3_256_of_the_decimal_coefficients_a_line_each"));
                    hashed += n;
                }
            }
            // At a prime: the residue of the number itself, worked out from its digits.
            for p in [134_215_681u32, 2_147_352_577, 97] {
                let residues = e.modulo(p);
                for (k, number) in listed.iter().enumerate().take(64) {
                    let (sign, digits) = number.strip_prefix('-').map_or((false, number.as_str()), |digits| (true, digits));
                    let r = digits.bytes().fold(0u64, |r, digit| (r * 10 + (digit - b'0') as u64) % p as u64);
                    let wanted = if sign && r != 0 { p as u64 - r } else { r };
                    assert_eq!(residues[k] as u64, wanted, "coefficient {k} modulo {p}");
                }
            }
        }
        assert_eq!((held, hashed), (22, 65_536));
        // Another label, another polynomial; the same again, the same.
        let (a, b) = (wide(&[5; 32], "0", 64, 60), wide(&[5; 32], "1", 64, 60));
        assert_ne!(a.modulo(97), b.modulo(97));
        assert_eq!(a.modulo(2_147_352_577), wide(&[5; 32], "0", 64, 60).modulo(2_147_352_577));
    }
}
