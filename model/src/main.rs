//! Sigil model tests. Run with `tear test model/Cargo.toml`.

mod apps;
#[cfg(feature = "native-blood")]
mod blood_driver;
mod registry;

fn main() {
    #[allow(unused_mut)]
    let mut tests: Vec<Box<dyn tear_host::ErasedTest>> = vec![
        Box::new(registry::RegistryTest),
        Box::new(apps::AppsScanTest),
    ];
    #[cfg(feature = "native-blood")]
    tests.push(Box::new(blood_driver::BloodDriverTest));
    if let Err(err) = tear_host::serve_tests(tests) {
        eprintln!("sigil model host error: {err}");
        std::process::exit(1);
    }
}
