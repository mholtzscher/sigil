//! Sigil model tests. Run with `tear test model/Cargo.toml`.

mod apps;
mod registry;

fn main() {
    if let Err(err) = tear_host::serve_tests(vec![
        Box::new(registry::RegistryTest),
        Box::new(apps::AppsScanTest),
    ]) {
        eprintln!("sigil model host error: {err}");
        std::process::exit(1);
    }
}
