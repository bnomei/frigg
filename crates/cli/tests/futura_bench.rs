#![allow(clippy::panic)]

//! Exercise MCP handlers against dogfood, synthetic, and language fixtures (`futura-bench` feature).
//! Stdout uses `FUTURA_BENCH` for scenarios and `FUTURA_BENCH_SUMMARY` for the final report.
//! `FUTURA_BENCH_OUT` optionally saves the summary to disk.

#[path = "futura_bench/dogfood.rs"]
mod dogfood;
#[path = "futura_bench/harness.rs"]
mod harness;
#[path = "futura_bench/lang.rs"]
mod lang;
#[path = "futura_bench/slo.rs"]
mod slo;
#[path = "futura_bench/synth.rs"]
mod synth;

use std::sync::Mutex;

#[tokio::test(flavor = "multi_thread")]
async fn frigg_futura_bench() {
    let report = Mutex::new(harness::BenchReport::default());

    println!("FUTURA_BENCH harness=frigg-futura-bench starting");
    dogfood::run_all(&report).await;
    synth::run_all(&report).await;
    lang::run_all(&report).await;

    report
        .into_inner()
        .expect("bench report mutex")
        .emit_and_assert();
}
