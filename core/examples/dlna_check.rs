//! Manual check: list DLNA players on the LAN. cargo run --release -p wavy-core --example dlna_check
fn main() {
    for r in wavy_core::dlna::discover(std::time::Duration::from_secs(3)) { println!("{} — {} (volume: {})", r.name, r.av, r.rc.is_some()); }
}
