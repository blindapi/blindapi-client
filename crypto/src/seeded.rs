//! The second of the two rules by which a key's uniform half is drawn from its public seed
//! ([`crate::chain::SeedRule::Library`]):
//!
//! * ChaCha12 in counter mode on the state `expand 32-byte k` (4 words), the seed (8 words),
//!   the block's number, the digit, the prime itself, and one fixed word;
//! * value `s` of a digit on a prime is word `s % 16` of block `s / 16`, taken when it is
//!   below the largest multiple of the prime under 2^32 and reduced modulo the prime; a word
//!   that is not is replaced by the same word of block `s / 16 + t * (n / 16)` for `t` = 1, 2,
//!   up to 15, and the sixteenth is taken as it is;
//! * the values are the polynomial in evaluation form in the order
//!   [`crate::arith::Prime::ntt`] leaves, on the smallest primitive 2n-th root of one.

use crate::sample::Seed;

const CONSTANTS: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];
const DOMAIN: u32 = 0x4b53_4b41;
const ATTEMPTS: u32 = 16;

/// A 32-byte seed as 8 words.
pub fn words_of(seed: &Seed) -> [u32; 8] {
    let mut words = [0u32; 8];
    for (word, bytes) in words.iter_mut().zip(seed.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("4 bytes"));
    }
    words
}

/// One ChaCha12 block: twelve rounds on the state, with the state added word by word.
fn block(seed: &[u32; 8], counter: u32, digit: u32, prime: u32) -> [u32; 16] {
    let mut state = [0u32; 16];
    state[..4].copy_from_slice(&CONSTANTS);
    state[4..12].copy_from_slice(seed);
    state[12..].copy_from_slice(&[counter, digit, prime, DOMAIN]);
    let mut x = state;
    #[inline(always)]
    fn quarter(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(16);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(12);
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(8);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(7);
    }
    for _ in 0..6 {
        quarter(&mut x, 0, 4, 8, 12);
        quarter(&mut x, 1, 5, 9, 13);
        quarter(&mut x, 2, 6, 10, 14);
        quarter(&mut x, 3, 7, 11, 15);
        quarter(&mut x, 0, 5, 10, 15);
        quarter(&mut x, 1, 6, 11, 12);
        quarter(&mut x, 2, 7, 8, 13);
        quarter(&mut x, 3, 4, 9, 14);
    }
    for (word, start) in x.iter_mut().zip(state) {
        *word = word.wrapping_add(start);
    }
    x
}

/// The `n` values of one digit on one prime, in the library's order (evaluation form). `n`
/// is a multiple of 16 and `prime` any prime below 2^32.
pub fn expand(seed: &[u32; 8], digit: u32, prime: u32, n: usize) -> Vec<u32> {
    assert!(n % 16 == 0 && prime > 1, "a ring of whole blocks, and a prime");
    let blocks = (n / 16) as u32;
    let limit = (u32::MAX / prime) * prime;
    let mut out = Vec::with_capacity(n);
    for counter in 0..blocks {
        let first = block(seed, counter, digit, prime);
        for (at, word) in first.into_iter().enumerate() {
            let mut value = word;
            // A word not below the limit is drawn again from a block further on; the last
            // try is taken whatever it is.
            let mut attempt = 1;
            while value >= limit && attempt < ATTEMPTS {
                value = block(seed, counter.wrapping_add(attempt.wrapping_mul(blocks)), digit, prime)[at];
                attempt += 1;
            }
            out.push(value % prime);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_is_its_bytes_as_words() {
        let mut seed = [0u8; 32];
        seed.iter_mut().enumerate().for_each(|(i, byte)| *byte = i as u8);
        assert_eq!(words_of(&seed)[..2], [0x0302_0100, 0x0706_0504]);
    }

    /// A prime just above 2^31 refuses about half the words, so the rule for the second and
    /// later draws is most of what the fixture's last rows test (`tests/seeded.rs`).
    #[test]
    fn some_values_are_drawn_again() {
        let (seed, prime, n) = ([1, 2, 3, 4, 5, 6, 7, 8], 2_147_493_889u32, 1024);
        let limit = (u32::MAX / prime) * prime;
        let refused = (0..n as u32 / 16).flat_map(|counter| block(&seed, counter, 0, prime)).filter(|word| *word >= limit).count();
        assert!(n / 4 < refused && refused < 3 * n / 4, "{refused}");
        assert!(expand(&seed, 0, prime, n).iter().all(|value| *value < prime));
    }
}
