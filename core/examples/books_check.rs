//! Manual check: print the chapters Wavy reads from audiobook files.
//! cargo run --release -p wavy-core --example books_check -- book.m4b [more files…]
fn main() {
    for p in std::env::args().skip(1) {
        let chs = wavy_core::books::chapters(std::path::Path::new(&p));
        println!("{p}: {} chapter(s)", chs.len());
        for c in chs { println!("  {:>9.3}  {}", c.start, c.title); }
    }
}
