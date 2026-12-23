//! The two programs around the library (`src/program.rs`): `blindapi-crypto`, which is what
//! anyone is given, and `blindapi-crypto-test`, which only a build for tests has.

// The programs are run as programs, which a WebAssembly test run does not do.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::process::Command;

/// A made-up chain: on the real ring and within every bound.
fn params() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../e2e/params.txt")
}

fn scratch(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("blindapi-crypto-program-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// A root that its caller knows gives away every key made from it, so the program
/// anyone is given makes keys from the system's randomness only. It refuses `--root`
/// before it makes anything, and says where a test's root goes.
#[test]
fn the_program_makes_no_keys_from_a_root_its_caller_names() {
    let out = scratch("root");
    let run = Command::new(env!("CARGO_BIN_EXE_blindapi-crypto"))
        .args(["keygen".as_ref(), params().as_os_str(), out.as_os_str(), "--root".as_ref(), "5a".repeat(32).as_ref()])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{said}");
    assert!(said.contains("--root") && said.contains("blindapi-crypto-test"), "{said}");
    assert!(!out.join("bundle.bin").exists() && !out.join("secret.bin").exists(), "something was made");
    // Without the root it makes its keys, as ever.
    let run = Command::new(env!("CARGO_BIN_EXE_blindapi-crypto")).args([Path::new("keygen"), &params(), &out]).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(out.join("bundle.bin").is_file() && out.join("secret.bin").is_file());
    std::fs::remove_dir_all(&out).unwrap();
}

/// The same program does not read a chain on another ring: a secret key is used within the
/// hard bounds, whoever names the file.
#[test]
fn the_program_reads_no_chain_outside_the_bounds() {
    let out = scratch("ring");
    let small = out.join("params.txt");
    std::fs::write(&small, blindapi_crypto::chain::made_up(256, 6, 2, 2)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_blindapi-crypto")).args([Path::new("keygen"), &small, &out]).output().unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success() && said.contains("ring") && said.contains("blindapi-crypto-test"), "{said}");
    assert!(!out.join("secret.bin").exists());
    std::fs::remove_dir_all(&out).unwrap();
}

/// The program for tests takes both: a made-up chain on a small ring, and a root, from
/// which it makes the same bundle every time.
#[test]
fn the_program_for_tests_takes_a_made_up_chain_and_a_root() {
    let Some(program) = option_env!("CARGO_BIN_EXE_blindapi-crypto-test") else {
        println!("SKIPPED: blindapi-crypto-test is built only with the test-only feature");
        return;
    };
    let out = scratch("test-program");
    let small = out.join("params.txt");
    std::fs::write(&small, blindapi_crypto::chain::made_up(256, 6, 2, 2)).unwrap();
    let root = "5a".repeat(32);
    let mut bundles = Vec::new();
    for name in ["one", "two"] {
        let folder = out.join(name);
        let mut command = Command::new(program);
        command.args([Path::new("keygen"), &small, &folder]);
        if name == "two" {
            command.arg("--secret").arg(out.join("one/secret.bin"));
        }
        let run = command.args(["--root", &root]).output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        bundles.push(std::fs::read(folder.join("bundle.bin")).unwrap());
    }
    assert!(!bundles[0].is_empty() && bundles[0] == bundles[1]);
    std::fs::remove_dir_all(&out).unwrap();
}
