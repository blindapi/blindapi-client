//! What the two programs around the library do: `blindapi-crypto` (`main.rs`) and, in a
//! build for tests, `blindapi-crypto-test` (`bin/blindapi-crypto-test.rs`). They differ in
//! what [`Build`] says and in nothing else.
//!
//!     PROGRAM keygen PARAMS OUT_DIR [--secret FILE] [--root HEX]      (--root: blindapi-crypto-test only)
//!     PROGRAM seal PARAMS SECRET ROWS OUT.ct
//!     PROGRAM open PARAMS SECRET IN.ct ROWS
//!     PROGRAM secret-id PARAMS
//!
//! `keygen` writes `OUT_DIR/bundle.bin` and, unless a secret is given with `--secret`, a new
//! secret to `OUT_DIR/secret.bin` (it stops rather than write over one that is there). Keys made elsewhere (`raw` in PARAMS) are read from
//! `raw-<k>.key` beside PARAMS. `--root` grows every seed from 64 hex digits, to compare this
//! program with another implementation: never for a real key, since a root that is known
//! gives the keys away. `blindapi-crypto` refuses it; only `blindapi-crypto-test` takes it.
//!
//! `secret-id` prints what a device names its secret key by for PARAMS: the hash of the
//! lines the key's security rests on (`Chain::secret_id`). A device keeps the key as
//! `secret-<that>.bin`; a test that needs its made-up key's name asks here
//! where the device will put it.
//!
//! `PARAMS` is a file the program's operator names, and is taken on those terms: it is held
//! to the hard bounds (`Chain::parse`) and not to the list of chains a device accepts, which
//! is for a chain a server hands out (`Chain::pinned`). The program for tests reads any
//! made-up chain.
//!
//! `ROWS` is text: one ciphertext a line, its numbers separated by spaces. A ciphertext that
//! carries more than one row of values is a line that begins with
//! `c` and its word, and where the imaginary halves of its slots hold values, their numbers
//! follow the real ones'. The secret and the opened numbers go only to the files named;
//! nothing of them is printed.

use blindapi_crypto::ct::carries;
use blindapi_crypto::{Chain, Ciphertext, KeyMaker, Sealer, Secret, Seeds};
use std::io::{BufRead, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

/// What one of the two programs is.
pub struct Build {
    /// The program's name, for its usage.
    pub name: &'static str,
    /// How it reads the chain its operator names.
    pub read: fn(&Path) -> Result<Chain, String>,
    /// What it adds to a chain it refuses: where a test's made-up chain goes instead.
    pub hint: &'static str,
    /// Whether `keygen --root` is taken. A root that anyone knows gives the keys made from
    /// it away, so only the program built for tests takes one.
    pub roots: bool,
}

pub fn run(build: &Build) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let chain = |params: &str| (build.read)(Path::new(params)).map_err(|why| format!("{why}{}", build.hint));
    let result = match words.as_slice() {
        ["keygen", params, out, options @ ..] => chain(params).and_then(|chain| keygen(build, &chain, Path::new(params), Path::new(out), options)),
        ["seal", params, secret, rows, out] => chain(params).and_then(|chain| seal(&chain, Path::new(secret), Path::new(rows), Path::new(out))),
        ["open", params, secret, input, rows] => chain(params).and_then(|chain| open(&chain, Path::new(secret), Path::new(input), Path::new(rows))),
        ["secret-id", params] => chain(params).map(|chain| println!("{}", chain.secret_id())),
        _ => Err(format!(
            "usage: {0} keygen PARAMS OUT_DIR [--secret FILE]{1}\n       {0} seal PARAMS SECRET ROWS OUT.ct\n       {0} open PARAMS SECRET IN.ct ROWS\n       {0} secret-id PARAMS",
            build.name,
            if build.roots { " [--root HEX]" } else { "" }
        )),
    };
    if let Err(message) = result {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn keygen(build: &Build, chain: &Chain, params: &Path, out: &Path, options: &[&str]) -> Result<(), String> {
    let started = Instant::now();
    let (mut given, mut seeds) = (None, Seeds::System);
    for pair in options.chunks(2) {
        match pair {
            ["--secret", file] => given = Some(Path::new(file)),
            ["--root", _] if !build.roots => {
                return Err(format!(
                    "{}: --root makes keys from a root its caller knows, which is for comparing this program with another and never for a key anyone relies on; only the program built for tests takes it (cargo build --release -p blindapi-crypto --features test-only --bin blindapi-crypto-test)",
                    build.name
                ));
            }
            ["--root", hex] => {
                let digits: Vec<u8> = hex.bytes().filter_map(|b| (b as char).to_digit(16).map(|d| d as u8)).collect();
                if digits.len() != 64 || hex.len() != 64 {
                    return Err("--root takes 64 hex digits".into());
                }
                let mut root = [0u8; 32];
                root.iter_mut().zip(digits.chunks(2)).for_each(|(byte, pair)| *byte = pair[0] << 4 | pair[1]);
                seeds = Seeds::Root(root);
            }
            _ => return Err(format!("unknown option {}", pair[0])),
        }
    }
    std::fs::create_dir_all(out).map_err(io(out))?;
    let secret = match given {
        Some(file) => Secret::read(file, chain.n)?,
        None => {
            let secret = Secret::fresh(chain.n);
            secret.write(&out.join("secret.bin"))?;
            secret
        }
    };
    let maker = KeyMaker::new(chain, &secret, seeds)?;
    let raw = params.parent().unwrap_or(Path::new("."));
    let entries = maker.plan(raw)?;
    let bundle = out.join("bundle.bin");
    let mut file = BufWriter::with_capacity(1 << 20, std::fs::File::create(&bundle).map_err(io(&bundle))?);
    let header = KeyMaker::header(&entries);
    file.write_all(&header).map_err(io(&bundle))?;
    let mut size = header.len() as u64;
    eprintln!("ready to make keys after {:.2} s", started.elapsed().as_secs_f64());
    for entry in &entries {
        let one = Instant::now();
        maker.write_key(entry, &mut file)?;
        size += entry.bytes as u64;
        eprintln!("{:<14} {:>2} digits over {:>2} ciphertext primes, {:>7.1} MB, {:.2} s", entry.name, entry.digits, entry.q_limbs, entry.bytes as f64 / 1e6, one.elapsed().as_secs_f64());
    }
    file.flush().map_err(io(&bundle))?;
    eprintln!("{} keys in the bundle, {:.1} MB to upload, {:.1} s", entries.len(), size as f64 / 1e6, started.elapsed().as_secs_f64());
    Ok(())
}

fn seal(chain: &Chain, secret: &Path, rows: &Path, out: &Path) -> Result<(), String> {
    let started = Instant::now();
    let sealer = Sealer::new(chain, &Secret::read(secret, chain.n)?)?;
    let ready = started.elapsed().as_secs_f64();
    let mut file = BufWriter::with_capacity(1 << 20, std::fs::File::create(out).map_err(io(out))?);
    let (mut count, mut sealing) = (0, 0.0);
    for line in std::io::BufReader::new(std::fs::File::open(rows).map_err(io(rows))?).lines() {
        let line = line.map_err(io(rows))?;
        if line.trim().is_empty() {
            continue;
        }
        let mut words = line.split_whitespace().peekable();
        let word = match words.peek().and_then(|w| w.strip_prefix('c')) {
            Some(digits) => {
                words.next();
                digits.parse::<u32>().ok().filter(|w| *w != 0).ok_or_else(|| format!("{}: row {} does not say what it carries", rows.display(), count + 1))?
            }
            None => 0,
        };
        let values = words.map(|w| w.parse::<f64>().map_err(|_| format!("{}: row {} has something that is not a number", rows.display(), count + 1))).collect::<Result<Vec<_>, _>>()?;
        // With both halves of the slots in use the line is the real ones, then the imaginary.
        let slots = chain.slots;
        if carries::both_halves(word) && values.len() != 2 * slots {
            return Err(format!("{}: row {} carries two rows and is not {} numbers", rows.display(), count + 1, 2 * slots));
        }
        let (real, imaginary) = if carries::both_halves(word) { values.split_at(slots) } else { (&values[..], &values[..0]) };
        let one = Instant::now();
        let ct = sealer.seal_both(real, imaginary, word)?;
        sealing += one.elapsed().as_secs_f64();
        ct.write(&mut file).map_err(io(out))?;
        count += 1;
    }
    file.flush().map_err(io(out))?;
    eprintln!("{count} ciphertexts sealed: {ready:.3} s to get ready, {:.3} s a ciphertext, {:.3} s in all", sealing / (count.max(1)) as f64, started.elapsed().as_secs_f64());
    Ok(())
}

fn open(chain: &Chain, secret: &Path, input: &Path, rows: &Path) -> Result<(), String> {
    let started = Instant::now();
    let sealer = Sealer::new(chain, &Secret::read(secret, chain.n)?)?;
    let ready = started.elapsed().as_secs_f64();
    let mut file = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(input).map_err(io(input))?);
    let mut out = BufWriter::with_capacity(1 << 20, std::fs::File::create(rows).map_err(io(rows))?);
    let (mut count, mut opening) = (0, 0.0);
    while let Some(ct) = Ciphertext::read(&mut file)? {
        let one = Instant::now();
        let (values, imaginary) = sealer.open_both(&ct)?;
        opening += one.elapsed().as_secs_f64();
        let mut line: Vec<String> = Vec::with_capacity(1 + 2 * values.len());
        if ct.carries != 0 {
            line.push(format!("c{}", ct.carries));
        }
        line.extend(values.iter().map(|v| v.to_string()));
        if carries::both_halves(ct.carries) {
            line.extend(imaginary.iter().map(|v| v.to_string()));
        }
        writeln!(out, "{}", line.join(" ")).map_err(io(rows))?;
        count += 1;
    }
    out.flush().map_err(io(rows))?;
    eprintln!("{count} ciphertexts opened: {ready:.3} s to get ready, {:.3} s a ciphertext, {:.3} s in all", opening / (count.max(1)) as f64, started.elapsed().as_secs_f64());
    Ok(())
}
