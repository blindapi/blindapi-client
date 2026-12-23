//! The binary `blindapi`: the library's own program ([`blindapi::program`], whose first
//! comment is the usage `blindapi --help` prints), started from a command line.

fn main() {
    let again = std::env::current_exe().map(|path| vec![path.to_string_lossy().into_owned()]).unwrap_or_default();
    std::process::exit(blindapi::program::run(std::env::args().skip(1).collect(), again));
}
