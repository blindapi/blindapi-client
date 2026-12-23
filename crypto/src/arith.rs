//! Arithmetic modulo one prime below 2^31, and the transform that turns a polynomial's
//! coefficients into its values at the odd powers of a 2n-th root of one (and back), so that
//! products in the ring of polynomials modulo X^n + 1 are taken value by value.
//!
//! The root is the smallest primitive 2n-th root of one modulo the prime and the values come
//! in bit-reversed order (value `s` is the polynomial at the root to the power
//! `2 * reverse(s) + 1`). The file formats hold coefficients; the order matters where a key's
//! uniform half is drawn as values ([`crate::seeded`]).

/// One prime p = 1 mod 2n with its tables for polynomials of n coefficients.
#[derive(Clone)]
pub struct Prime {
    pub p: u32,
    pub n: usize,
    /// floor(2^64 / p), for reducing any 64-bit number.
    ratio: u64,
    /// Powers of a 2n-th root of one in bit-reversed order, each with floor(w * 2^32 / p).
    forward: Vec<(u32, u32)>,
    /// The same for the root's inverse.
    backward: Vec<(u32, u32)>,
    /// 1 / n, with its quotient.
    inverse_n: (u32, u32),
    /// The 2n-th root of one the transform is on: the smallest primitive one.
    pub root: u32,
}

fn power(mut base: u64, mut exponent: u64, p: u64) -> u64 {
    let mut out = 1u64;
    base %= p;
    while exponent > 0 {
        if exponent & 1 == 1 {
            out = out * base % p;
        }
        base = base * base % p;
        exponent >>= 1;
    }
    out
}

/// Whether a number below 2^32 is a prime: Miller and Rabin's test on the bases 2, 7 and 61,
/// which between them are wrong about no number of that size.
pub fn is_prime(p: u64) -> bool {
    debug_assert!(p < 1 << 32);
    if p < 2 || p % 2 == 0 {
        return p == 2;
    }
    let twos = (p - 1).trailing_zeros();
    let odd = (p - 1) >> twos;
    [2u64, 7, 61].into_iter().filter(|base| base % p != 0).all(|base| {
        let mut x = power(base, odd, p);
        if x == 1 || x == p - 1 {
            return true;
        }
        (1..twos).any(|_| {
            x = x * x % p;
            x == p - 1
        })
    })
}

fn reversed(i: usize, bits: u32) -> usize {
    if bits == 0 {
        0
    } else {
        i.reverse_bits() >> (usize::BITS - bits)
    }
}

impl Prime {
    pub fn new(p: u64, n: usize) -> Result<Prime, String> {
        if p >= 1 << 31 {
            return Err(format!("prime {p} is not below 2^31"));
        }
        if !n.is_power_of_two() || (p - 1) % (2 * n as u64) != 0 {
            return Err(format!("prime {p} is not 1 modulo twice the ring dimension {n}"));
        }
        // The chain comes from the server. A modulus with a small factor would be a weaker
        // one than its size says, so a number is taken for a prime only when it is one.
        if !is_prime(p) {
            return Err(format!("{p} is not a prime"));
        }
        // A 2n-th root of one whose n-th power is -1; then the smallest of them: every primitive 2n-th root is an odd power of
        // any one.
        let found = (2..1000u64)
            .map(|g| power(g, (p - 1) / (2 * n as u64), p))
            .find(|&r| power(r, n as u64, p) == p - 1)
            .ok_or_else(|| format!("no 2n-th root of one found modulo {p}"))?;
        let step = found * found % p;
        let (mut psi, mut value) = (found, found);
        for _ in 1..n {
            value = value * step % p;
            psi = psi.min(value);
        }
        let psi_inverse = power(psi, p - 2, p);
        let bits = n.trailing_zeros();
        let quotient = |w: u64| ((w << 32) / p) as u32;
        let table = |root: u64| {
            let mut powers = vec![(0u32, 0u32); n];
            let mut x = 1u64;
            for i in 0..n {
                powers[reversed(i, bits)] = (x as u32, quotient(x));
                x = x * root % p;
            }
            powers
        };
        let inverse_n = power(n as u64, p - 2, p);
        Ok(Prime {
            p: p as u32,
            n,
            ratio: u64::MAX / p, // p is odd, so this is floor(2^64 / p)
            forward: table(psi),
            backward: table(psi_inverse),
            inverse_n: (inverse_n as u32, quotient(inverse_n)),
            root: psi as u32,
        })
    }

    /// Any 64-bit number modulo p.
    #[inline(always)]
    pub fn reduce(&self, x: u64) -> u32 {
        let q = ((x as u128 * self.ratio as u128) >> 64) as u64;
        let mut r = x - q * self.p as u64; // below 2p: q is the true quotient or one less
        if r >= self.p as u64 {
            r -= self.p as u64;
        }
        r as u32
    }

    /// A signed number modulo p.
    #[inline(always)]
    pub fn signed(&self, x: i64) -> u32 {
        let r = self.reduce(x.unsigned_abs());
        if x < 0 && r != 0 {
            self.p - r
        } else {
            r
        }
    }

    #[inline(always)]
    pub fn mul(&self, a: u32, b: u32) -> u32 {
        self.reduce(a as u64 * b as u64)
    }

    #[inline(always)]
    pub fn add(&self, a: u32, b: u32) -> u32 {
        let s = a + b; // both below 2^31
        if s >= self.p {
            s - self.p
        } else {
            s
        }
    }

    #[inline(always)]
    pub fn sub(&self, a: u32, b: u32) -> u32 {
        if a >= b {
            a - b
        } else {
            a + self.p - b
        }
    }

    #[inline(always)]
    pub fn neg(&self, a: u32) -> u32 {
        if a == 0 {
            0
        } else {
            self.p - a
        }
    }

    /// x * w modulo p, for a w that comes with floor(w * 2^32 / p).
    #[inline(always)]
    fn mul_by(&self, x: u32, w: (u32, u32)) -> u32 {
        let q = ((x as u64 * w.1 as u64) >> 32) as u32;
        let r = (x.wrapping_mul(w.0)).wrapping_sub(q.wrapping_mul(self.p)); // below 2p
        if r >= self.p {
            r - self.p
        } else {
            r
        }
    }

    /// Coefficients to values, in place.
    pub fn ntt(&self, a: &mut [u32]) {
        assert_eq!(a.len(), self.n);
        let (mut t, mut m) = (self.n, 1);
        while m < self.n {
            t >>= 1;
            for (i, block) in a.chunks_exact_mut(2 * t).enumerate() {
                let w = self.forward[m + i];
                let (low, high) = block.split_at_mut(t);
                for (x, y) in low.iter_mut().zip(high.iter_mut()) {
                    let (u, v) = (*x, self.mul_by(*y, w));
                    *x = self.add(u, v);
                    *y = self.sub(u, v);
                }
            }
            m <<= 1;
        }
    }

    /// Values to coefficients, in place.
    pub fn intt(&self, a: &mut [u32]) {
        assert_eq!(a.len(), self.n);
        let (mut t, mut m) = (1, self.n);
        while m > 1 {
            let h = m >> 1;
            for (i, block) in a.chunks_exact_mut(2 * t).enumerate() {
                let w = self.backward[h + i];
                let (low, high) = block.split_at_mut(t);
                for (x, y) in low.iter_mut().zip(high.iter_mut()) {
                    let (u, v) = (*x, *y);
                    *x = self.add(u, v);
                    *y = self.mul_by(self.sub(u, v), w);
                }
            }
            t <<= 1;
            m = h;
        }
        for x in a.iter_mut() {
            *x = self.mul_by(*x, self.inverse_n);
        }
    }

    /// Small signed coefficients to residues.
    pub fn small(&self, values: &[i8]) -> Vec<u32> {
        values.iter().map(|&v| self.signed(v as i64)).collect()
    }
}

/// a(X^k) for odd k, on signed coefficients.
pub fn turn(a: &[i8], k: usize) -> Vec<i8> {
    let n = a.len();
    let mut out = vec![0i8; n];
    for (i, &x) in a.iter().enumerate() {
        let j = i * k % (2 * n);
        out[j % n] = if j >= n { -x } else { x };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A number with a factor is not taken for a prime, whatever else is right about it: the
    /// chain is the server's to write, and a modulus that factors is weaker than its size.
    #[test]
    fn only_a_prime_is_a_prime() {
        let slow = |x: u64| x > 1 && (2..).take_while(|d| d * d <= x).all(|d| x % d != 0);
        for x in (0..5000).chain((1 << 27) - 2000..(1 << 27) + 2000).chain((1u64 << 32) - 3000..1 << 32) {
            assert_eq!(is_prime(x), slow(x), "{x}");
        }
        // Numbers that fool a test on one base, and a square.
        for x in [2047u64, 3215031751, 4759123141 % (1 << 32), 25326001, 65537 * 65537 % (1 << 32)] {
            assert_eq!(is_prime(x), slow(x), "{x}");
        }
        // 1 modulo twice the ring and below 2^31, with a factor: refused as a modulus.
        let n = 64usize;
        let composite = (1..).map(|k| 1 + k * 2 * n as u64).find(|&x| x > 1 << 20 && !slow(x)).unwrap();
        let refused = Prime::new(composite, n).err().expect("a composite modulus");
        assert!(refused.contains("not a prime"), "{refused}");
    }

    // 27- and 30-bit primes that are 1 modulo 2^17, found by search in the test itself.
    fn primes(n: usize, from: u64, count: usize) -> Vec<u64> {
        let is_prime = |x: u64| (2..).take_while(|d| d * d <= x).all(|d| x % d != 0);
        let step = 2 * n as u64;
        (1..)
            .map(|k| from - from % step + 1 + k * step)
            .filter(|&x| is_prime(x))
            .take(count)
            .collect()
    }

    fn noise(seed: u64, count: usize, below: u64) -> Vec<u64> {
        let mut x = seed;
        (0..count)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 11) % below
            })
            .collect()
    }

    #[test]
    fn reduce_agrees_with_division() {
        for p in primes(1 << 10, 1 << 27, 2).into_iter().chain(primes(1 << 10, (1 << 31) - (1 << 20), 2)) {
            let prime = Prime::new(p, 1 << 10).unwrap();
            for x in noise(p, 20_000, u64::MAX).into_iter().chain([0, 1, p - 1, p, p + 1, u64::MAX, u64::MAX - 1]) {
                assert_eq!(prime.reduce(x) as u64, x % p);
            }
            for pair in noise(p + 1, 20_000, p).chunks(2) {
                assert_eq!(prime.mul(pair[0] as u32, pair[1] as u32) as u64, pair[0] * pair[1] % p);
                assert_eq!(prime.add(pair[0] as u32, pair[1] as u32) as u64, (pair[0] + pair[1]) % p);
                assert_eq!(prime.sub(pair[0] as u32, pair[1] as u32) as u64, (pair[0] + p - pair[1]) % p);
            }
            assert_eq!(prime.signed(-1) as u64, p - 1);
            assert_eq!(prime.signed(i64::MIN) as u64, (p - (1u64 << 63) % p) % p);
        }
    }

    #[test]
    fn transform_multiplies_polynomials() {
        let n = 64;
        for p in primes(n, 1 << 27, 2).into_iter().chain(primes(n, (1 << 31) - (1 << 20), 2)) {
            let prime = Prime::new(p, n).unwrap();
            let a: Vec<u32> = noise(1, n, p).iter().map(|&x| x as u32).collect();
            let b: Vec<u32> = noise(2, n, p).iter().map(|&x| x as u32).collect();
            // The product modulo X^n + 1, the slow way.
            let mut want = vec![0u64; n];
            for i in 0..n {
                for j in 0..n {
                    let term = a[i] as u64 * b[j] as u64 % p;
                    let at = (i + j) % n;
                    want[at] = if i + j >= n { (want[at] + p - term) % p } else { (want[at] + term) % p };
                }
            }
            let (mut x, mut y) = (a.clone(), b.clone());
            prime.ntt(&mut x);
            prime.ntt(&mut y);
            let mut product: Vec<u32> = x.iter().zip(&y).map(|(&u, &v)| prime.mul(u, v)).collect();
            prime.intt(&mut product);
            assert_eq!(product.iter().map(|&v| v as u64).collect::<Vec<_>>(), want);
            prime.intt(&mut x);
            assert_eq!(x, a);
        }
    }

    #[test]
    fn transform_round_trips_at_full_size() {
        let n = 1 << 16;
        let p = primes(n, 1 << 27, 1)[0];
        let prime = Prime::new(p, n).unwrap();
        let a: Vec<u32> = noise(3, n, p).iter().map(|&x| x as u32).collect();
        let mut x = a.clone();
        prime.ntt(&mut x);
        assert_ne!(x, a);
        prime.intt(&mut x);
        assert_eq!(x, a);
    }

    #[test]
    fn turning_matches_the_definition() {
        let a: Vec<i8> = vec![1, -1, 0, 1, 0, 0, -1, 1];
        // a(X^3) modulo X^8 + 1: coefficient i goes to 3i, with a sign for each wrap.
        let mut want = vec![0i8; 8];
        for i in 0..8 {
            let j = 3 * i;
            want[j % 8] = if (j / 8) % 2 == 1 { -a[i] } else { a[i] };
        }
        assert_eq!(turn(&a, 3), want);
        assert_eq!(turn(&turn(&a, 3), 11), a); // 3 * 11 = 1 modulo 16
    }
}
