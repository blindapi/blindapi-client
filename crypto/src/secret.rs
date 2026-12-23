//! The secret key: n coefficients of -1, 0 or 1. It lives only on the device, is written only
//! where the caller says, and is wiped from memory when dropped.

use crate::arith::{turn, Prime};
use crate::chain::Chain;
use std::path::Path;
use zeroize::Zeroize;

pub struct Secret {
    coefficients: Vec<i8>,
}

/// A secret (or a turned or squared one) as values at the chain's primes, wiped when dropped.
pub struct Transformed(pub(crate) Vec<Vec<u32>>);

impl Drop for Secret {
    fn drop(&mut self) {
        self.coefficients.zeroize();
    }
}

impl Drop for Transformed {
    fn drop(&mut self) {
        for limb in self.0.iter_mut() {
            limb.zeroize();
        }
    }
}

impl Secret {
    /// A new secret from the system's randomness.
    pub fn fresh(n: usize) -> Secret {
        Secret { coefficients: crate::sample::secret(n) }
    }

    /// The sparse helper secret, from its seed (see `sample::sparse`).
    pub(crate) fn sparse(seed: &crate::sample::Seed, n: usize, weight: usize) -> Secret {
        Secret { coefficients: crate::sample::sparse(seed, n, weight) }
    }

    /// From the file form: one signed byte a coefficient.
    pub fn from_bytes(bytes: &[u8], n: usize) -> Result<Secret, String> {
        if bytes.len() != n || bytes.iter().any(|&b| !matches!(b as i8, -1..=1)) {
            return Err("not a secret key for this ring".into());
        }
        Ok(Secret { coefficients: bytes.iter().map(|&b| b as i8).collect() })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.coefficients.iter().map(|&x| x as u8).collect()
    }

    pub fn read(path: &Path, n: usize) -> Result<Secret, String> {
        let mut bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let secret = Secret::from_bytes(&bytes, n);
        bytes.zeroize();
        secret
    }

    /// Written for its owner only to read. A file already there is never written over: a
    /// secret lost is every key made from it lost.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let mut bytes = self.to_bytes();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let result = options.open(path).and_then(|mut file| std::io::Write::write_all(&mut file, &bytes));
        bytes.zeroize();
        result.map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn n(&self) -> usize {
        self.coefficients.len()
    }

    /// s(X^k) at the given primes, transformed.
    pub(crate) fn turned(&self, k: usize, primes: &[Prime]) -> Transformed {
        let mut moved = turn(&self.coefficients, k);
        let out = primes
            .iter()
            .map(|prime| {
                let mut limb = prime.small(&moved);
                prime.ntt(&mut limb);
                limb
            })
            .collect();
        moved.zeroize();
        Transformed(out)
    }

    /// The secret at the first `count` primes of the chain, transformed.
    pub(crate) fn transformed(&self, chain: &Chain, count: usize) -> Transformed {
        self.turned(1, &chain.primes[..count])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_form_round_trips_and_rejects_others() {
        let secret = Secret::fresh(64);
        let bytes = secret.to_bytes();
        assert_eq!(Secret::from_bytes(&bytes, 64).unwrap().coefficients, secret.coefficients);
        assert!(Secret::from_bytes(&bytes, 128).is_err());
        assert!(Secret::from_bytes(&[2u8; 64], 64).is_err());
    }
}
