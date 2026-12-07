//! S2PA signature benchmarks. `sigbench raw` times signature primitives;
//! `sigbench segment <fmp4>` signs/verifies real MUXL GoPs per algorithm and
//! reports per-segment byte overhead. Set SIGBENCH_MS for the per-measurement budget.

use std::time::Duration;

mod raw;
mod segment;

fn main() {
    let budget = Duration::from_millis(
        std::env::var("SIGBENCH_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1000),
    );
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("raw") => raw::run(budget),
        Some("segment") => {
            let input = std::fs::read(args.get(2).expect("usage: sigbench segment <fmp4>"))
                .expect("read fmp4");
            segment::run(&input, budget);
        }
        _ => eprintln!("usage: sigbench raw | sigbench segment <fmp4>"),
    }
}
