//! The evaluation keys the server needs, as the client uploads them: `bundle.bin`.
//!
//! In short: a key-switching key from `old` to `new` is, per digit,
//! a pair (b, a) with b = -a * new + e + P * old on the digit's own primes and b = -a * new + e
//! on the others; a is uniform and goes up as a 32-byte seed, b goes up packed to the primes'
//! width; each key is made only for the primes it is used at; and for the rotations listed under `model` only
//! a few master keys go up. Two keys to a sparse helper secret and back are made here too, when `params.txt` asks for them;
//! that secret is made, used and wiped.
//!
//! Keys are made a polynomial at a time and only when asked for ([`Stream`]), so memory stays
//! at a few polynomials whatever the bundle's size, and a device can send the first part of a
//! bundle before the next exists.

use crate::chain::{Chain, MASTER_STEPS};
use crate::sample::{error, Seed, Seeds, Wide};
use crate::secret::{Secret, Transformed};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

enum Kind {
    /// From the secret squared to the secret, for multiplying.
    Relinearisation,
    /// For the automorphism X -> X^k.
    Automorphism(usize),
    /// An encryption of zero over the model keys' primes.
    Zero,
    /// For a rotation by this many slots, over the model keys' primes and as many more.
    Master(usize),
    /// From the main secret to the sparse helper one, for the last primes only.
    ToSparse,
    /// From the sparse secret back to the main one.
    FromSparse,
    /// A key made elsewhere, read from its file and passed through.
    Raw(PathBuf),
}

/// One key of the bundle, as its header describes it.
pub struct Entry {
    pub name: String,
    pub q_limbs: usize,
    pub digits: usize,
    /// The seed of the uniform half, or none for a key that carries both halves.
    pub seed: Option<Seed>,
    /// Bytes of the bundle this key takes.
    pub bytes: usize,
    kind: Kind,
}

pub struct KeyMaker<'a> {
    chain: &'a Chain,
    secret: &'a Secret,
    /// The secret at every prime of the chain, transformed.
    s: Transformed,
    /// The sparse helper secret likewise, when the chain asks for its keys.
    sparse: Option<Transformed>,
    seeds: Seeds,
}

impl<'a> KeyMaker<'a> {
    pub fn new(chain: &'a Chain, secret: &'a Secret, seeds: Seeds) -> Result<KeyMaker<'a>, String> {
        chain.may_hold_a_secret()?;
        if secret.n() != chain.n {
            return Err("the secret key is for another ring".into());
        }
        let sparse = chain.sparse.map(|sparse| {
            let mut seed = seeds.draw("sparse");
            let transformed = Secret::sparse(&seed, chain.n, sparse.weight).turned(1, &chain.primes);
            seed.zeroize();
            transformed
        });
        Ok(KeyMaker { chain, secret, s: secret.turned(1, &chain.primes), sparse, seeds })
    }

    /// The keys the chain asks for, in the bundle's order, with their seeds drawn. `raw` is
    /// the folder holding the files of the keys made elsewhere (`raw-<k>.key`).
    pub fn plan(&self, raw: &Path) -> Result<Vec<Entry>, String> {
        let chain = self.chain;
        let seeded = |name: String, q_limbs: usize, digits: usize, positions: &[usize], kind: Kind| Entry {
            seed: Some(self.seeds.draw(&format!("{name} a"))),
            bytes: digits * positions.iter().map(|&i| chain.packed_bytes(i)).sum::<usize>(),
            name,
            q_limbs,
            digits,
            kind,
        };
        let all = chain.limbs(chain.q);
        let mut entries = vec![seeded("relin".into(), chain.q, chain.digits(chain.q), &all, Kind::Relinearisation)];
        for &k in &chain.full {
            entries.push(seeded(format!("auto-{k}"), chain.q, chain.digits(chain.q), &all, Kind::Automorphism(k)));
        }
        if chain.derives() {
            let limbs = chain.model_limbs;
            entries.push(seeded("zero".into(), limbs, 1, &chain.limbs(limbs), Kind::Zero));
            let (target, extra) = chain.master_limbs(limbs)?;
            let both = [target, extra].concat();
            for step in MASTER_STEPS.into_iter().filter(|&m| m < chain.n / 2) {
                entries.push(seeded(format!("master-{step}"), limbs, 1, &both, Kind::Master(step)));
            }
        }
        if let Some(sparse) = chain.sparse {
            let (down, digits) = (chain.limbs(sparse.primes), chain.digits(sparse.primes));
            entries.push(seeded(format!("auto-{}", sparse.down), sparse.primes, digits, &down, Kind::ToSparse));
            entries.push(seeded(format!("auto-{}", sparse.up), chain.q, chain.digits(chain.q), &all, Kind::FromSparse));
        }
        for &k in &chain.raw {
            let path = raw.join(format!("raw-{k}.key"));
            let head = raw_head(&path, chain)?;
            entries.push(Entry {
                name: format!("auto-{k}"),
                q_limbs: head.q_limbs,
                digits: head.digits,
                seed: None,
                bytes: 2 * head.digits * chain.limbs(head.q_limbs).iter().map(|&i| chain.packed_bytes(i)).sum::<usize>(),
                kind: Kind::Raw(path),
            });
        }
        Ok(entries)
    }

    /// The rest of a bundle whose first part was made for `first`, this maker's chain being
    /// the whole file: one key for each
    /// automorphism the whole file lists under `full` and `first` does not, in the whole
    /// file's order, each made exactly as it is made in a bundle for the whole file, and
    /// nothing else. Not the multiplication key, the masters, the encryption of zero or
    /// the two keys of the sparse-secret step, which the first part brought, and no key
    /// the first part holds: a key is made and sent once. The entries are laid out and
    /// streamed as a bundle's are ([`KeyMaker::header`], [`KeyMaker::stream`],
    /// [`KeyMaker::range`], [`KeyMaker::size`]).
    ///
    /// This maker's seeds are the rest's own: a root drawn for it and bound to the whole
    /// file ([`Seeds::for_bundle`]), never the root the first part was made from.
    pub fn rest(&self, first: &Chain) -> Result<Vec<Entry>, String> {
        self.chain.has_first(first)?;
        let all = self.plan(Path::new(""))?;
        Ok(all.into_iter().filter(|entry| matches!(entry.kind, Kind::Automorphism(k) if !first.full.contains(&k))).collect())
    }

    /// The bundle's first line: what Python's `json.dumps` writes for the same entries.
    pub fn header(entries: &[Entry]) -> Vec<u8> {
        let one = |e: &Entry| {
            let seed = match &e.seed {
                Some(seed) => format!("\"{}\"", seed.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                None => "null".into(),
            };
            format!("{{\"name\": \"{}\", \"q_limbs\": {}, \"digits\": {}, \"seed\": {seed}, \"bytes\": {}}}", e.name, e.q_limbs, e.digits, e.bytes)
        };
        format!("[{}]\n", entries.iter().map(one).collect::<Vec<_>>().join(", ")).into_bytes()
    }

    /// One key's part of the bundle.
    pub fn write_key(&self, entry: &Entry, out: &mut impl Write) -> Result<(), String> {
        let mut stream = Stream::over(self, std::slice::from_ref(entry), false);
        while let Some(piece) = stream.next_piece()? {
            out.write_all(piece).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The whole bundle. Returns its size in bytes.
    pub fn write_bundle(&self, raw: &Path, out: &mut impl Write) -> Result<u64, String> {
        let entries = self.plan(raw)?;
        let mut stream = self.stream(&entries);
        while let Some(piece) = stream.next_piece()? {
            out.write_all(piece).map_err(|e| e.to_string())?;
        }
        Ok(Self::size(&entries))
    }

    /// The size in bytes of the bundle these entries make, known before a key is made.
    pub fn size(entries: &[Entry]) -> u64 {
        Self::header(entries).len() as u64 + entries.iter().map(|e| e.bytes as u64).sum::<u64>()
    }

    /// The bundle as a stream: its first line, then every key's polynomials, each made when
    /// it is asked for. Whoever reads it decides where the bytes go and when the next are
    /// made, so a device can send a part while the one after it does not exist yet.
    pub fn stream<'m>(&'m self, entries: &'m [Entry]) -> Stream<'m, 'a> {
        Stream::over(self, entries, true)
    }

    /// The bundle's bytes from `start` up to `end`, and nothing made that lies wholly outside
    /// them. Only for seeds grown from a root: a second maker with the same secret and root
    /// then makes any other stretch of the same bundle, in any order and at the same time.
    pub fn range<'m>(&'m self, entries: &'m [Entry], start: u64, end: u64) -> Result<Stream<'m, 'a>, String> {
        if !matches!(self.seeds, Seeds::Root(_)) {
            return Err("a stretch of a bundle can only be made from a root: the system's seeds are new every time".into());
        }
        if start > end || end > Self::size(entries) {
            return Err(format!("no bytes {start} to {end} in a bundle of {}", Self::size(entries)));
        }
        let mut stream = Stream::over(self, entries, true);
        stream.left = end - start;
        let header = stream.header.as_ref().map_or(0, |h| h.len() as u64);
        if start < header {
            stream.skip = start as usize;
            return Ok(stream);
        }
        stream.header = None;
        let mut before = header;
        while stream.key < entries.len() && before + entries[stream.key].bytes as u64 <= start {
            before += entries[stream.key].bytes as u64;
            stream.key += 1;
        }
        let mut within = (start - before) as usize;
        if let Some(entry) = entries.get(stream.key).filter(|e| !matches!(e.kind, Kind::Raw(_))) {
            // The polynomial `start` falls in: the key is entered at its digit and prime.
            let recipe = self.recipe(entry)?;
            let digit_bytes: usize = recipe.positions.iter().map(|&i| self.chain.packed_bytes(i)).sum();
            let (digit, mut at) = (within / digit_bytes, 0);
            within %= digit_bytes;
            while within >= self.chain.packed_bytes(recipe.positions[at]) {
                within -= self.chain.packed_bytes(recipe.positions[at]);
                at += 1;
            }
            stream.work = Some(self.work(entry, recipe, digit, at));
        }
        stream.skip = within;
        Ok(stream)
    }

    /// P modulo prime `i`, if that prime belongs to digit `d`: what the old secret is
    /// multiplied by on a digit's own primes.
    fn own(&self, d: usize, i: usize) -> Option<u32> {
        (i < self.chain.q && i / self.chain.digit == d).then(|| self.chain.product_modulo(self.chain.q..self.chain.primes.len(), i))
    }

    /// What a key's polynomials are made from.
    fn recipe(&self, entry: &Entry) -> Result<Recipe, String> {
        let chain = self.chain;
        let all = || chain.limbs(entry.q_limbs);
        let needs_sparse = |recipe: Recipe| self.sparse.as_ref().map(|_| recipe).ok_or_else(|| "no sparse secret".to_string());
        match &entry.kind {
            Kind::Relinearisation => {
                let squared = Transformed(
                    self.s.0.iter().zip(&chain.primes).map(|(limb, prime)| limb.iter().map(|&x| prime.mul(x, x)).collect()).collect(),
                );
                Ok(Recipe { positions: all(), new: Side::Main, old: Some(Side::Made), carries: Carries::Digit, made: Some(squared) })
            }
            Kind::Automorphism(k) => {
                if k % 2 == 0 || *k >= 2 * chain.n {
                    return Err(format!("{k} is not an automorphism of this ring"));
                }
                let new = self.secret.turned(chain.inverse(*k), &chain.primes);
                Ok(Recipe { positions: all(), new: Side::Made, old: Some(Side::Main), carries: Carries::Digit, made: Some(new) })
            }
            Kind::Zero => Ok(Recipe { positions: all(), new: Side::Main, old: None, carries: Carries::Nothing, made: None }),
            Kind::Master(step) => {
                let (target, extra) = chain.master_limbs(entry.q_limbs)?;
                let moved = self.secret.turned(chain.index(*step), &chain.primes);
                let positions = [target.clone(), extra.clone()].concat();
                Ok(Recipe { positions, new: Side::Main, old: Some(Side::Made), carries: Carries::Lift(target, extra), made: Some(moved) })
            }
            Kind::ToSparse => needs_sparse(Recipe { positions: all(), new: Side::Sparse, old: Some(Side::Main), carries: Carries::Digit, made: None }),
            Kind::FromSparse => needs_sparse(Recipe { positions: all(), new: Side::Main, old: Some(Side::Sparse), carries: Carries::Digit, made: None }),
            Kind::Raw(_) => Err("a key the library made has no recipe".into()),
        }
    }

    fn side<'r>(&'r self, recipe: &'r Recipe, side: &Side) -> &'r Transformed {
        match side {
            Side::Main => &self.s,
            Side::Sparse => self.sparse.as_ref().expect("checked when the recipe was made"),
            Side::Made => recipe.made.as_ref().expect("a recipe that names its own secret has one"),
        }
    }

    /// A key entered at one of its digits and primes, its error for that digit drawn.
    fn work(&self, entry: &Entry, recipe: Recipe, digit: usize, at: usize) -> Work {
        let noise = self.seeds.draw(&format!("{} e", entry.name));
        // The key down to the sparse secret, and no other, has a wide error where the
        // chain asks for one.
        let wide = match entry.kind {
            Kind::ToSparse => self.chain.sparse.map_or(0, |sparse| sparse.wide),
            _ => 0,
        };
        let e = Noise::draw(&noise, digit, self.chain.n, wide);
        Work { recipe, noise, digit, at, e, wide }
    }

    /// The b half of one key at digit `d` and prime `i`, packed: -a * new + e, plus what the
    /// key carries of the old secret there.
    fn polynomial(&self, seed: &Seed, recipe: &Recipe, d: usize, i: usize, e: &Noise, bytes: &mut Vec<u8>) {
        let chain = self.chain;
        let prime = &chain.primes[i];
        let new = self.side(recipe, &recipe.new);
        let factor = match &recipe.carries {
            Carries::Digit => self.own(d, i),
            Carries::Nothing => None,
            Carries::Lift(target, extra) => target.contains(&i).then(|| chain.product_modulo(extra.iter().copied(), i)),
        };
        // (Under the library's rule the seed gives the half already transformed: two
        // transforms a prime instead of three.)
        let mut b = chain.half(seed, d, i);
        match (recipe.old.as_ref().map(|side| self.side(recipe, side)), factor) {
            (Some(old), Some(c)) => {
                for ((x, &s), &o) in b.iter_mut().zip(&new.0[i]).zip(&old.0[i]) {
                    *x = prime.sub(prime.mul(o, c), prime.mul(*x, s));
                }
            }
            _ => {
                for (x, &s) in b.iter_mut().zip(&new.0[i]) {
                    *x = prime.neg(prime.mul(*x, s));
                }
            }
        }
        prime.intt(&mut b);
        match e {
            Noise::Narrow(e) => b.iter_mut().zip(e).for_each(|(x, &e)| *x = prime.add(*x, prime.signed(e as i64))),
            Noise::Wide(e) => {
                let mut at_this_prime = e.modulo(prime.p);
                b.iter_mut().zip(&at_this_prime).for_each(|(x, &e)| *x = prime.add(*x, e));
                at_this_prime.zeroize();
            }
        }
        pack(&b, chain.packed(i), bytes);
    }
}

/// Which secret one side of a switching key is.
enum Side {
    Main,
    /// The sparse helper one.
    Sparse,
    /// The key's own: the main secret turned, or squared.
    Made,
}

/// What a key carries of its old secret at a prime.
enum Carries {
    /// P times it, on a digit's own primes.
    Digit,
    Nothing,
    /// The product of the second list's primes times it, on the first list's.
    Lift(Vec<usize>, Vec<usize>),
}

struct Recipe {
    /// The primes the key has polynomials at, in the bundle's order.
    positions: Vec<usize>,
    new: Side,
    old: Option<Side>,
    carries: Carries,
    made: Option<Transformed>,
}

/// A key in the making: where it has got to, and its error for the digit in hand.
struct Work {
    recipe: Recipe,
    noise: Seed,
    digit: usize,
    /// Which of the recipe's positions comes next.
    at: usize,
    e: Noise,
    /// The bits of the key's wide error, or 0 for the narrow one.
    wide: usize,
}

/// A key's error for one digit: small numbers, one for all the primes, or for the one key
/// that may have it a wide one, asked for a prime at a time. Wiped when it goes.
enum Noise {
    Narrow(Vec<i8>),
    Wide(Wide),
}

impl Noise {
    fn draw(noise: &Seed, digit: usize, n: usize, wide: usize) -> Noise {
        match wide {
            0 => Noise::Narrow(error(noise, &digit.to_string(), n)),
            bits => Noise::Wide(crate::sample::wide(noise, &digit.to_string(), n, bits)),
        }
    }
}

impl Drop for Noise {
    fn drop(&mut self) {
        if let Noise::Narrow(e) = self {
            e.zeroize();
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.noise.zeroize();
    }
}

/// A bundle, or a stretch of one, a piece at a time: the first line, then one polynomial of
/// one key after another, each made when it is asked for. Memory stays at the key in hand's
/// secret and one polynomial whatever is read. See [`KeyMaker::stream`] and
/// [`KeyMaker::range`]. It is a `Read` too, for whoever wants bytes by the count.
pub struct Stream<'m, 'a> {
    maker: &'m KeyMaker<'a>,
    entries: &'m [Entry],
    /// The bundle's first line, until it has gone out.
    header: Option<Vec<u8>>,
    /// The key in the making, or the next to make.
    key: usize,
    work: Option<Work>,
    /// The piece in hand, and what `read` has still to hand out of it.
    piece: Vec<u8>,
    unread: std::ops::Range<usize>,
    /// Bytes of the next piece that lie before the stretch asked for.
    skip: usize,
    /// Bytes of the stretch still to come.
    left: u64,
}

impl<'m, 'a> Stream<'m, 'a> {
    fn over(maker: &'m KeyMaker<'a>, entries: &'m [Entry], with_header: bool) -> Stream<'m, 'a> {
        let header = with_header.then(|| KeyMaker::header(entries));
        Stream { maker, entries, header, key: 0, work: None, piece: Vec::with_capacity(8 * maker.chain.n), unread: 0..0, skip: 0, left: u64::MAX }
    }

    /// How many of the keys are wholly made.
    pub fn keys_made(&self) -> usize {
        self.key
    }

    /// The next piece, or `None` at the end.
    pub fn next_piece(&mut self) -> Result<Option<&[u8]>, String> {
        Ok(self.advance()?.then(|| {
            let whole = std::mem::replace(&mut self.unread, 0..0);
            &self.piece[whole]
        }))
    }

    /// Makes the next piece that has bytes of the stretch in it. False at the end.
    fn advance(&mut self) -> Result<bool, String> {
        while self.left > 0 && self.make()? {
            let from = self.skip.min(self.piece.len());
            self.skip -= from;
            let count = ((self.piece.len() - from) as u64).min(self.left) as usize;
            self.left -= count as u64;
            if count > 0 {
                self.unread = from..from + count;
                return Ok(true);
            }
        }
        self.work = None;
        Ok(false)
    }

    /// The next piece of the bundle into `piece`, whole. False when there are no more.
    fn make(&mut self) -> Result<bool, String> {
        if let Some(header) = self.header.take() {
            self.piece = header;
            return Ok(true);
        }
        let entries = self.entries;
        let Some(entry) = entries.get(self.key) else {
            return Ok(false);
        };
        if let Kind::Raw(path) = &entry.kind {
            // Read from its file, so there is nothing to make it from piece by piece.
            self.piece.clear();
            pass_raw(path, self.maker.chain, &mut self.piece)?;
            self.key += 1;
            return Ok(true);
        }
        if self.work.is_none() {
            self.work = Some(self.maker.work(entry, self.maker.recipe(entry)?, 0, 0));
        }
        let work = self.work.as_mut().expect("just made");
        let seed = entry.seed.as_ref().ok_or("a key to make has no seed")?;
        self.maker.polynomial(seed, &work.recipe, work.digit, work.recipe.positions[work.at], &work.e, &mut self.piece);
        work.at += 1;
        if work.at == work.recipe.positions.len() {
            (work.digit, work.at) = (work.digit + 1, 0);
            if work.digit < entry.digits {
                work.e = Noise::draw(&work.noise, work.digit, self.maker.chain.n, work.wide);
            } else {
                self.work = None;
                self.key += 1;
            }
        }
        Ok(true)
    }
}

impl Read for Stream<'_, '_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if self.unread.is_empty() && !self.advance().map_err(std::io::Error::other)? {
            return Ok(0);
        }
        let count = into.len().min(self.unread.len());
        into[..count].copy_from_slice(&self.piece[self.unread.start..self.unread.start + count]);
        self.unread.start += count;
        Ok(count)
    }
}

/// 28 bits a value when the prime allows it (two values in seven bytes), else eight bytes each.
fn pack(values: &[u32], packed: bool, bytes: &mut Vec<u8>) {
    bytes.clear();
    if packed {
        for pair in values.chunks_exact(2) {
            let joined = pair[0] as u64 | (pair[1] as u64) << 28;
            bytes.extend_from_slice(&joined.to_le_bytes()[..7]);
        }
    } else {
        bytes.extend(values.iter().flat_map(|&v| (v as u64).to_le_bytes()));
    }
}

struct RawHead {
    digits: usize,
    q_limbs: usize,
    width: usize,
}

/// The first 16 bytes of such a key's file.
fn raw_head(path: &Path, chain: &Chain) -> Result<RawHead, String> {
    let mut head = [0u8; 16];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| format!("{}: {e}", path.display()))?;
    let field = |i: usize| u32::from_le_bytes(head[4 * i..4 * i + 4].try_into().unwrap()) as usize;
    let (digits, q_limbs, specials, width) = (field(0), field(1), field(2), field(3));
    if specials != chain.specials() || q_limbs == 0 || q_limbs > chain.q || digits == 0 || digits > chain.digits(chain.q) || !(width == 4 || width == 8) {
        return Err(format!("{}: not a key file for this chain", path.display()));
    }
    Ok(RawHead { digits, q_limbs, width })
}

/// A key file's two halves, packed as the bundle has them.
fn pass_raw(path: &Path, chain: &Chain, out: &mut impl Write) -> Result<(), String> {
    let head = raw_head(path, chain)?;
    let short = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(short)?);
    file.read_exact(&mut [0u8; 16]).map_err(short)?;
    let mut raw = vec![0u8; head.width * chain.n];
    let mut bytes = Vec::new();
    for _half in 0..2 {
        for _digit in 0..head.digits {
            for i in chain.limbs(head.q_limbs) {
                file.read_exact(&mut raw).map_err(short)?;
                let mut values = Vec::with_capacity(chain.n);
                for chunk in raw.chunks_exact(head.width) {
                    let mut wide = [0u8; 8];
                    wide[..head.width].copy_from_slice(chunk);
                    let value = u64::from_le_bytes(wide);
                    if value >= chain.primes[i].p as u64 {
                        return Err(format!("{}: a value outside its prime", path.display()));
                    }
                    values.push(value as u32);
                }
                pack(&values, chain.packed(i), &mut bytes);
                out.write_all(&bytes).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arith::turn;
    use crate::chain::tests::small;

    /// A bundle's key, unpacked: per digit and prime, the b half as coefficients.
    fn unpack(blob: &[u8], chain: &Chain, positions: &[usize], digits: usize) -> Vec<Vec<Vec<u32>>> {
        let mut at = 0;
        (0..digits)
            .map(|_| {
                positions
                    .iter()
                    .map(|&i| {
                        let size = chain.packed_bytes(i);
                        let raw = &blob[at..at + size];
                        at += size;
                        if chain.packed(i) {
                            raw.chunks_exact(7)
                                .flat_map(|c| {
                                    let mut wide = [0u8; 8];
                                    wide[..7].copy_from_slice(c);
                                    let joined = u64::from_le_bytes(wide);
                                    [(joined & 0xfff_ffff) as u32, (joined >> 28) as u32]
                                })
                                .collect()
                        } else {
                            raw.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()) as u32).collect()
                        }
                    })
                    .collect()
            })
            .collect()
    }

    fn times(chain: &Chain, i: usize, a: &[u32], b: &[u32]) -> Vec<u32> {
        let prime = &chain.primes[i];
        let (mut x, mut y) = (a.to_vec(), b.to_vec());
        prime.ntt(&mut x);
        prime.ntt(&mut y);
        let mut out: Vec<u32> = x.iter().zip(&y).map(|(&u, &v)| prime.mul(u, v)).collect();
        prime.intt(&mut out);
        out
    }

    fn centred(x: u32, p: u32) -> i64 {
        if x > p / 2 {
            x as i64 - p as i64
        } else {
            x as i64
        }
    }

    /// Every key of a small bundle decrypts to what it should: b + a * new is a small error,
    /// plus P * old on a digit's own primes (or the lift times the turned secret, for a master).
    #[test]
    fn keys_encrypt_what_they_should() {
        keys_encrypt_under("");
    }

    /// The same with every uniform half drawn by the second rule (`seeded.rs`).
    #[test]
    fn keys_encrypt_what_they_should_with_seeds_the_librarys_way() {
        keys_encrypt_under("seeds library\n");
    }

    fn keys_encrypt_under(seeds: &str) {
        let n = 64;
        let text = small(n, 12, 2, 2).replace("full\n", "full 127 5 25\n").replace("model 0\n", "model 2 1:5 3:125 -1:77\n") + "sparse 8 126:2 124\n" + seeds;
        let chain = Chain::parse_made_up(&text).unwrap();
        let secret = Secret::fresh(n);
        let s = secret.to_bytes().iter().map(|&b| b as i8).collect::<Vec<_>>();
        let maker = KeyMaker::new(&chain, &secret, Seeds::Root([9; 32])).unwrap();
        let mut bundle = Vec::new();
        let size = maker.write_bundle(Path::new("."), &mut bundle).unwrap();
        assert_eq!(size as usize, bundle.len());
        let entries = maker.plan(Path::new(".")).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["relin", "auto-127", "auto-5", "auto-25", "zero", "master-1", "master-4", "master-16", "auto-126", "auto-124"]);
        assert_eq!((entries[8].q_limbs, entries[8].digits, entries[9].q_limbs, entries[9].digits), (2, 1, 12, 6));
        // The sparse helper secret, made again from the same root.
        let sparse = crate::sample::sparse(&Seeds::Root([9; 32]).draw("sparse"), n, 8);
        assert_eq!(sparse.iter().filter(|&&x| x != 0).count(), 8);
        let header = KeyMaker::header(&entries);
        assert_eq!(&bundle[..header.len()], &header[..]);
        assert!(header.starts_with(b"[{\"name\": \"relin\", \"q_limbs\": 12, \"digits\": 6, \"seed\": \""));

        let mut at = header.len();
        for entry in &entries {
            let blob = &bundle[at..at + entry.bytes];
            at += entry.bytes;
            let master = entry.name.strip_prefix("master-").map(|r| r.parse::<usize>().unwrap());
            let (target, extra) = chain.master_limbs(chain.model_limbs).unwrap();
            let positions = if master.is_some() { [target.clone(), extra.clone()].concat() } else { chain.limbs(entry.q_limbs) };
            let b = unpack(blob, &chain, &positions, entry.digits);
            // What the key switches from and to, as signed coefficients.
            let k = entry.name.strip_prefix("auto-").map(|k| k.parse::<usize>().unwrap());
            let new = match k {
                Some(126) => sparse.clone(),
                Some(124) => s.clone(),
                Some(k) => turn(&s, chain.inverse(k)),
                None => s.clone(),
            };
            for d in 0..entry.digits {
                for (at, &i) in positions.iter().enumerate() {
                    let prime = &chain.primes[i];
                    let a = chain.half_coefficients(entry.seed.as_ref().unwrap(), d, i);
                    let mut rest = times(&chain, i, &a, &prime.small(&new));
                    for (x, &y) in rest.iter_mut().zip(&b[d][at]) {
                        *x = prime.add(*x, y);
                    }
                    // Take off what the key should carry at this prime.
                    let carried: Option<(Vec<u32>, u32)> = match (entry.name.as_str(), master) {
                        ("zero", _) => None,
                        (_, Some(step)) => target
                            .contains(&i)
                            .then(|| (prime.small(&turn(&s, chain.index(step))), chain.product_modulo(extra.iter().copied(), i))),
                        ("relin", _) => maker.own(d, i).map(|c| (times(&chain, i, &prime.small(&s), &prime.small(&s)), c)),
                        ("auto-124", _) => maker.own(d, i).map(|c| (prime.small(&sparse), c)),
                        _ => maker.own(d, i).map(|c| (prime.small(&s), c)),
                    };
                    if let Some((old, c)) = carried {
                        for (x, &o) in rest.iter_mut().zip(&old) {
                            *x = prime.sub(*x, prime.mul(o, c));
                        }
                    }
                    let largest = rest.iter().map(|&x| centred(x, prime.p).abs()).max().unwrap();
                    assert!(largest <= 29, "{} digit {d} prime {i}: error {largest}", entry.name);
                    assert!(largest > 0);
                }
            }
        }
        assert_eq!(at, bundle.len());

        // The same root gives the same bundle; another gives another.
        let again = KeyMaker::new(&chain, &secret, Seeds::Root([9; 32])).unwrap();
        let mut second = Vec::new();
        again.write_bundle(Path::new("."), &mut second).unwrap();
        assert!(second == bundle);
        let other = KeyMaker::new(&chain, &secret, Seeds::Root([8; 32])).unwrap();
        let mut third = Vec::new();
        other.write_bundle(Path::new("."), &mut third).unwrap();
        assert!(third != bundle);

        // The stream is the same bundle however it is read: by pieces, by odd counts of
        // bytes, and as stretches made apart from each other by makers that share a root.
        let mut read = Vec::new();
        let mut stream = maker.stream(&entries);
        let mut few = [0u8; 1000];
        loop {
            match stream.read(&mut few).unwrap() {
                0 => break,
                count => read.extend_from_slice(&few[..count]),
            }
        }
        assert!(read == bundle);
        assert_eq!(stream.keys_made(), entries.len());
        assert_eq!(KeyMaker::size(&entries) as usize, bundle.len());
        let cuts = [0, 1, header.len() - 1, header.len(), header.len() + 1, 5000, 5001, bundle.len() / 2, bundle.len() - 1, bundle.len()];
        for pair in cuts.windows(2).rev() {
            let apart = KeyMaker::new(&chain, &secret, Seeds::Root([9; 32])).unwrap();
            let planned = apart.plan(Path::new(".")).unwrap();
            let mut stretch = Vec::new();
            apart.range(&planned, pair[0] as u64, pair[1] as u64).unwrap().read_to_end(&mut stretch).unwrap();
            assert!(stretch == bundle[pair[0]..pair[1]], "bytes {} to {}", pair[0], pair[1]);
        }
        assert!(maker.range(&entries, 2, 1).is_err() && maker.range(&entries, 0, bundle.len() as u64 + 1).is_err());
        let system = KeyMaker::new(&chain, &secret, Seeds::System).unwrap();
        assert!(system.range(&system.plan(Path::new(".")).unwrap(), 0, 10).is_err());
    }

    #[test]
    fn packing_is_two_values_in_seven_bytes() {
        let mut bytes = Vec::new();
        pack(&[0x0abc_def1, 0x0123_4567], true, &mut bytes);
        assert_eq!(bytes, [0xf1, 0xde, 0xbc, 0x7a, 0x56, 0x34, 0x12]);
        pack(&[0x7fff_ffff], false, &mut bytes);
        assert_eq!(bytes, [0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0]);
    }

    /// The invariant that sharing a secret key across files rests on: the same error
    /// polynomial is never published under two different uniform halves. A key is
    /// `b = -a * s + e`; two keys with one `e` and two `a` differ by `(a1 - a2) * s`,
    /// which gives `s` away. A secret key serves every file of one set of parameters
    /// (`Chain::secret_id`), so two bundles of one secret exist; each is made from a root
    /// bound to its own file (`Seeds::for_bundle`), and then no error polynomial of one is
    /// an error polynomial of the other. On the files the library carries.
    #[test]
    fn two_bundles_of_one_secret_never_put_one_error_under_two_halves() {
        use crate::chain::SeedRule;
        use sha2::{Digest, Sha256};
        use std::collections::HashMap;

        let file = |name: &str| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/chains/params-{name}.txt"));
            Chain::pinned(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let secret = Secret::fresh(crate::chain::RING);
        let root = [0x5au8; 32];
        // Every error polynomial a bundle's keys are made with, by its hash: the key and
        // digit it belongs to, and what its uniform half is grown from (the key's public
        // seed and the rule that expands it; the digit is the same on both sides).
        let published = |chain: &Chain, seeds: Seeds| -> HashMap<[u8; 32], (String, usize, Seed, SeedRule)> {
            let maker = KeyMaker::new(chain, &secret, seeds).unwrap();
            let mut all = HashMap::new();
            for entry in maker.plan(Path::new("")).unwrap() {
                let noise = maker.seeds.draw(&format!("{} e", entry.name));
                for digit in 0..entry.digits {
                    let e = error(&noise, &digit.to_string(), chain.n);
                    let hash: [u8; 32] = Sha256::digest(e.iter().map(|&x| x as u8).collect::<Vec<u8>>()).into();
                    let before = all.insert(hash, (entry.name.clone(), digit, entry.seed.expect("a key made here has a seed"), chain.seeds));
                    assert!(before.is_none(), "one bundle uses an error polynomial twice");
                }
            }
            all
        };
        for (first, second) in [("shake-2-2", "shake-8-8"), ("shake-8-8", "library-8-8")] {
            let (a, b) = (file(first), file(second));
            assert_eq!(a.secret_id(), b.secret_id(), "one secret key serves both");
            // As a device makes them, each from the root bound to its own file: nothing shared,
            // not even where the same key is in both.
            let (one, two) = (published(&a, Seeds::for_bundle(&root, &a, &secret)), published(&b, Seeds::for_bundle(&root, &b, &secret)));
            assert!(one.len() > 60 && two.len() > 60);
            assert!(one.keys().all(|e| !two.contains_key(e)), "{first} and {second} share an error polynomial");

            // What the binding is there for: the same root as it is, for both files. Every
            // key that is in both then has one error polynomial in both.
            let (one, two) = (published(&a, Seeds::Root(root)), published(&b, Seeds::Root(root)));
            let shared: Vec<_> = one.iter().filter_map(|(e, mine)| two.get(e).map(|theirs| (mine, theirs))).collect();
            assert!(shared.len() > 60, "{first} and {second}: the unbound root shares nothing?");
            let same_half = |(mine, theirs): &(&(String, usize, Seed, SeedRule), &(String, usize, Seed, SeedRule))| mine == theirs;
            if a.seeds == b.seeds {
                // Files that differ only in the keys they ask for: the shared ones are the
                // same key with the same uniform half, byte for byte, which tells nobody
                // anything. (Harmless, and still not what a device does.)
                assert!(shared.iter().all(same_half), "{first} and {second}");
            } else {
                // Files that expand a seed differently: one error under two halves, for
                // every key. This is the failure, and why a root is bound to its file.
                assert!(shared.iter().all(|pair| !same_half(pair)), "{first} and {second}");
            }
        }
    }

    /// The same invariant across a renewal of the secret key: a root that two secrets came
    /// to share (two programs on one store, a server that chooses when each hears back)
    /// grows other seeds for each. With one root for both, a key of the old secret and the
    /// same key of the new one would have one uniform half and one error, and their
    /// difference would be `a * (s2 - s1)` plus a multiple of the difference of the secrets.
    #[test]
    fn one_root_never_grows_the_same_seeds_for_two_secrets() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chains/params-library-8-8.txt");
        let chain = Chain::pinned(&std::fs::read_to_string(path).unwrap()).unwrap();
        let root = [0x5au8; 32];
        let (old, new) = (Secret::fresh(crate::chain::RING), Secret::fresh(crate::chain::RING));
        let drawn = |seeds: &Seeds| ["", " e", " a"].map(|what| seeds.draw(&format!("relin{what}")));
        let (one, two) = (Seeds::for_bundle(&root, &chain, &old), Seeds::for_bundle(&root, &chain, &new));
        assert!(drawn(&one).iter().zip(drawn(&two)).all(|(a, b)| *a != b));
        // The same secret, chain and root make the same seeds: an upload can be carried on.
        assert_eq!(drawn(&one), drawn(&Seeds::for_bundle(&root, &chain, &old)));
        // And the public seeds of the keys themselves differ, as published.
        let published = |secret: &Secret| -> Vec<Option<Seed>> {
            let maker = KeyMaker::new(&chain, secret, Seeds::for_bundle(&root, &chain, secret)).unwrap();
            maker.plan(Path::new("")).unwrap().iter().map(|entry| entry.seed).collect()
        };
        let (one, two) = (published(&old), published(&new));
        assert!(one.len() > 10 && one.iter().zip(&two).all(|(a, b)| a.is_some() && a != b));
    }

    /// Keys in two parts: the rest holds one key for each automorphism the whole file adds
    /// and nothing the first part has, each key byte for byte the one a whole bundle from
    /// the same seeds holds, so the first part and the rest are between them a whole
    /// bundle's keys. On a small chain, where the bytes can be held side by side.
    #[test]
    fn the_rest_of_a_bundle_is_the_keys_the_whole_file_adds_and_no_other() {
        let base = small(256, 12, 2, 2);
        let line = |full: &str| base.replace("full\n", &format!("full {full}\n")).replace("model 0\n", "model 2 1:5 3:125 7:13\n") + "sparse 32 510:2 508\n";
        let (whole, first) = (Chain::parse_made_up(&line("511 5 25 125 77")).unwrap(), Chain::parse_made_up(&line("511 25")).unwrap());
        let secret = Secret::fresh(whole.n);
        let root = [7u8; 32];
        let maker = KeyMaker::new(&whole, &secret, Seeds::Root(root)).unwrap();
        let rest = maker.rest(&first).unwrap();
        let names: Vec<&str> = rest.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["auto-5", "auto-125", "auto-77"], "the whole file's order, without what the first has");

        // The whole bundle from the same seeds, cut into its keys.
        let entries = maker.plan(Path::new("")).unwrap();
        let mut whole_bundle = Vec::new();
        maker.write_bundle(Path::new(""), &mut whole_bundle).unwrap();
        let mut at = KeyMaker::header(&entries).len();
        let mut keys = std::collections::HashMap::new();
        for entry in &entries {
            keys.insert(entry.name.clone(), &whole_bundle[at..at + entry.bytes]);
            at += entry.bytes;
        }
        // The rest as a file: a bundle's first line for its own keys, then their bytes.
        let mut file = Vec::new();
        let mut stream = maker.stream(&rest);
        while let Some(piece) = stream.next_piece().unwrap() {
            file.extend_from_slice(piece);
        }
        assert_eq!(file.len() as u64, KeyMaker::size(&rest));
        let header = KeyMaker::header(&rest);
        assert!(file.starts_with(&header) && header.starts_with(b"[{\"name\": \"auto-5\""));
        let mut at = header.len();
        for entry in &rest {
            assert_eq!(&file[at..at + entry.bytes], keys[&entry.name], "{} is not the whole bundle's key", entry.name);
            at += entry.bytes;
        }
        assert_eq!(at, file.len());
        // Any stretch of it is made by itself, as a bundle's is: an upload is taken up
        // where it stopped.
        let (from, to) = (header.len() as u64 + 1000, file.len() as u64 - 77);
        let mut stretch = Vec::new();
        let mut stream = maker.range(&rest, from, to).unwrap();
        while let Some(piece) = stream.next_piece().unwrap() {
            stretch.extend_from_slice(piece);
        }
        assert_eq!(stretch, file[from as usize..to as usize]);

        // The first part's own bundle and the rest have no key in common, and between them
        // every key of the whole file.
        let first_maker = KeyMaker::new(&first, &secret, Seeds::Root([9u8; 32])).unwrap();
        let first_names: Vec<String> = first_maker.plan(Path::new("")).unwrap().into_iter().map(|entry| entry.name).collect();
        assert!(names.iter().all(|name| !first_names.iter().any(|have| have == name)));
        let mut both: Vec<&str> = first_names.iter().map(String::as_str).chain(names.iter().copied()).collect();
        let mut all: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        both.sort_unstable();
        all.sort_unstable();
        assert_eq!(both, all);

        // Files that are not a release's two: another model line, the same list, a key the
        // whole file lacks, other parameters.
        for (other, why) in [
            (line("511 25").replace("model 2 1:5 3:125 7:13", "model 2 1:5 7:13"), "more than the keys"),
            (line("511 5 25 125 77"), "all of them"),
            (line("511 25 3"), "does not"),
            (line("511 25").replace("digit 2", "digit 3"), "more than the keys"),
            (line("511 25") + "seeds library\n", "more than the keys"),
        ] {
            let refused = maker.rest(&Chain::parse_made_up(&other).unwrap()).err().unwrap_or_else(|| panic!("{other} was taken for a first file"));
            assert!(refused.contains(why), "{refused}");
        }
        // And a whole file with every rotation of the model at full size, where the first
        // asks for masters the whole file never asks for.
        let all = Chain::parse_made_up(&line("511 5 125 13 25")).unwrap();
        assert!(!all.derives() && first.derives());
        assert!(all.has_first(&first).unwrap_err().contains("derived"));
    }

    /// The files the library carries, as a release pairs them: the first part is 899.6 MB, the
    /// rest 18 keys and 1,560.7 MB, the whole bundle 2,460.3 MB. And the invariant of two uploads from one secret: the
    /// first part, from its root bound to the short file, and the rest, from another root
    /// bound to the whole file, share no error polynomial, since they share no key.
    #[test]
    fn the_real_files_first_part_and_rest() {
        use sha2::{Digest, Sha256};
        let file = |name: &str| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/chains/params-{name}.txt"));
            Chain::pinned(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        for rule in ["shake", "library"] {
            let (whole, first) = (file(&format!("{rule}-8-8")), file(&format!("{rule}-2-2")));
            let secret = Secret::fresh(whole.n);
            let first_maker = KeyMaker::new(&first, &secret, Seeds::for_bundle(&[1u8; 32], &first, &secret)).unwrap();
            let rest_maker = KeyMaker::new(&whole, &secret, Seeds::for_bundle(&[2u8; 32], &whole, &secret)).unwrap();
            let (part, rest, all) = (first_maker.plan(Path::new("")).unwrap(), rest_maker.rest(&first).unwrap(), rest_maker.plan(Path::new("")).unwrap());
            let megabytes = |entries: &[Entry]| KeyMaker::size(entries) as f64 / 1e6;
            assert_eq!(rest.len(), 18, "{rule}");
            assert!((megabytes(&part) - 899.6).abs() < 0.06 && (megabytes(&rest) - 1560.7).abs() < 0.06 && (megabytes(&all) - 2460.3).abs() < 0.06, "{rule}: {} {} {}", megabytes(&part), megabytes(&rest), megabytes(&all));
            assert!(rest.iter().all(|entry| entry.name.starts_with("auto-") && !part.iter().any(|have| have.name == entry.name)));
            // Every error polynomial of each upload: none is in both.
            let errors = |maker: &KeyMaker, entries: &[Entry]| -> std::collections::HashSet<[u8; 32]> {
                let mut all = std::collections::HashSet::new();
                for entry in entries {
                    let noise = maker.seeds.draw(&format!("{} e", entry.name));
                    for digit in 0..entry.digits {
                        let e = error(&noise, &digit.to_string(), whole.n);
                        all.insert(Sha256::digest(e.iter().map(|&x| x as u8).collect::<Vec<u8>>()).into());
                    }
                }
                all
            };
            let (one, two) = (errors(&first_maker, &part), errors(&rest_maker, &rest));
            assert!(one.len() > 60 && two.len() == 18 * 6);
            assert!(one.is_disjoint(&two), "{rule}: the first part and the rest share an error polynomial");
            // The pairs a release may not make: the two seed rules, and the files the wrong way round.
            assert!(rest_maker.rest(&file(&format!("{}-2-2", if rule == "shake" { "library" } else { "shake" }))).is_err());
            assert!(first_maker.rest(&whole).is_err());
        }
    }
}
