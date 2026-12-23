//! The bundle this crate writes from a small chain, a made-up secret and a fixed root is the
//! recorded one, byte for byte.

use blindapi_crypto::{Chain, KeyMaker, Secret, Seeds};
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::{Digest, Sha3_256, Shake256};

fn stream(input: &[u8], count: usize) -> Vec<u8> {
    let mut hash = Shake256::default();
    hash.update(input);
    let mut out = vec![0u8; count];
    hash.finalize_xof().read(&mut out);
    out
}

/// The first primes above 2^bits that are 1 modulo 2n.
fn primes(n: u64, bits: u32, count: usize) -> Vec<u64> {
    let is_prime = |x: u64| (2..).take_while(|d| d * d <= x).all(|d| x % d != 0);
    (1..).map(|k| (1u64 << bits) + 1 + k * 2 * n).filter(|&x| is_prime(x)).take(count).collect()
}

fn bundle_hash(bits: u32) -> String {
    bundle_hash_with(bits, "")
}

/// `seeds` is the line of `params.txt` that says how keys' public seeds are expanded, or
/// nothing for the key programs' own rule.
fn bundle_hash_with(bits: u32, seeds: &str) -> String {
    bundle_hash_of(bits, seeds, "")
}

/// `wide` is what follows the `sparse` line's three numbers: nothing, or a space and the
/// bits of the wide error of the key down to the sparse secret.
fn bundle_hash_of(bits: u32, seeds: &str, wide: &str) -> String {
    let (n, q, p, digit) = (256usize, 12, 2, 2);
    let found: Vec<String> = primes(n as u64, bits, q + p).iter().map(u64::to_string).collect();
    let (raw_k, raw_digits, raw_limbs) = (2 * n - 3, 1u32, 2u32);
    let back_one = (0..n / 2 - 1).fold(1, |k, _| k * 5 % (2 * n));
    let params = format!(
        "n {n}\nq {}\np {}\ndigit {digit}\nfull {} 5 25\nraw {raw_k}\nmodel 2 1:5 3:125 -1:{back_one}\nsparse 32 {}:2 {}{wide}\n{seeds}",
        found[..q].join(" "),
        found[q..].join(" "),
        2 * n - 1,
        2 * n - 2,
        2 * n - 4
    );
    let chain = Chain::parse_made_up(&params).unwrap();
    let secret: Vec<u8> = stream(b"test secret", n).iter().map(|b| (b % 3).wrapping_sub(1)).collect();
    let secret = Secret::from_bytes(&secret, n).unwrap();

    // A key that is passed through: any numbers below the primes, in its file form.
    // Under the build's own folder, which a run as WebAssembly can reach too (it has no
    // temporary folder and no process number to name one by).
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("blindapi-crypto-bundle-test-{bits}-{}-{}", seeds.len(), wide.len()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut file: Vec<u8> = [raw_digits, raw_limbs, p as u32, 4].iter().flat_map(|x| x.to_le_bytes()).collect();
    for half in 0..2 {
        for d in 0..raw_digits {
            for i in chain.limbs(raw_limbs as usize) {
                let raw = stream(format!("raw key{half}.{d}.{i}").as_bytes(), 8 * n);
                for word in raw.chunks_exact(8) {
                    let value = u64::from_le_bytes(word.try_into().unwrap()) % chain.primes[i].p as u64;
                    file.extend_from_slice(&(value as u32).to_le_bytes());
                }
            }
        }
    }
    std::fs::write(folder.join(format!("raw-{raw_k}.key")), file).unwrap();

    let mut root = [0u8; 32];
    root.iter_mut().enumerate().for_each(|(i, byte)| *byte = i as u8);
    let maker = KeyMaker::new(&chain, &secret, Seeds::Root(root)).unwrap();
    let mut bundle = Vec::new();
    maker.write_bundle(&folder, &mut bundle).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    Sha3_256::digest(&bundle).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_bundle_is_the_recorded_one_with_packed_values() {
    assert_eq!(bundle_hash(27), "568840e4fe873a8394988a7c0de868d04d08a6088ce7976cafdfca0f6b6c90ff");
}

#[test]
fn the_bundle_is_the_recorded_one_with_wide_values() {
    assert_eq!(bundle_hash(30), "6cb3e524a6cb9f6089dc0a1f954b1ead9a26d8af50dcb04d6997fbd3235fe88a");
}

/// With `seeds library` in `params.txt` every key's uniform half is drawn by the
/// second rule (`seeded.rs`).
#[test]
fn the_bundle_is_the_recorded_one_with_seeds_the_librarys_way() {
    assert_eq!(bundle_hash_with(27, "seeds library\n"), "6bc68c7adec99eddd2134aa9eb40eafc0245d3664717f804ada23e92895228d1");
}

/// With a fourth number on the `sparse` line the key down to the sparse helper secret
/// has a wide error of that many bits and every other key is as it was.
#[test]
fn the_bundle_is_the_recorded_one_with_a_wide_error_in_the_key_down() {
    assert_eq!(bundle_hash_of(27, "", " 40"), "9f6a57f12e4ada080ff20eff4aabd38b195fd98880e675d5b34c9c8d45b76b53");
    assert_eq!(bundle_hash_of(30, "", " 40"), "e73ed54ea02869da1ef4e791c3961083d167bc5ec0e9d4ba97aee323ea9549b9");
}
