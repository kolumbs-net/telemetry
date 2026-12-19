use std::process::exit;

fn main() {
    let config = collector::Config::from_env().unwrap_or_else(|e| {
        eprintln!("{e}");
        exit(1)
    });
    if let Err(e) = collector::run(config) {
        eprintln!("{e}");
        exit(1);
    }
}
