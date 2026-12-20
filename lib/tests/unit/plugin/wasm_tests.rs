use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use super::*;
use crate::plugin::script::new_script_engine;

const SAMPLE_WASM: &[u8] = include_bytes!("../../../../plugins/std/wasm/analyze.wasm");

fn wait_for_terminal(pool: &WasmWorkerPool, owner: &str, id: u64) -> JobState {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let state = pool.status(owner, id).expect("job should exist");
        match state {
            JobState::Queued | JobState::Running => {
                assert!(Instant::now() < deadline, "job {id} did not finish in time");
                std::thread::sleep(Duration::from_millis(5));
            }
            terminal => return terminal,
        }
    }
}

fn samples_bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

#[test]
fn sample_job_computes_peak_rms_and_zero_crossings() {
    let pool = WasmWorkerPool::new().expect("pool should start");
    let input = samples_bytes(&[0.5, -0.5, 0.25, -0.25]);
    let id = pool
        .submit("std", SAMPLE_WASM.to_vec(), input)
        .expect("submit should succeed");

    // 他プラグインからは見えない
    assert!(pool.status("other", id).is_err());

    assert_eq!(wait_for_terminal(&pool, "std", id), JobState::Done);
    let output = pool.take_result("std", id).expect("result should exist");
    assert_eq!(output.len(), 16);
    let peak = f32::from_le_bytes(output[0..4].try_into().expect("peak bytes"));
    let rms = f32::from_le_bytes(output[4..8].try_into().expect("rms bytes"));
    let zero_crossings = u32::from_le_bytes(output[8..12].try_into().expect("zc bytes"));
    let count = u32::from_le_bytes(output[12..16].try_into().expect("count bytes"));
    assert_eq!(peak, 0.5);
    assert!((rms - 0.3952847).abs() < 1e-6, "unexpected rms {rms}");
    assert_eq!(zero_crossings, 3);
    assert_eq!(count, 4);

    // 取り出し後のスロットは解放される
    assert!(pool.status("std", id).is_err());
}

#[test]
fn infinite_loop_job_fails_on_fuel_exhaustion() {
    let pool = WasmWorkerPool::new().expect("pool should start");
    let wat = r#"(module
        (memory (export "memory") 1)
        (func (export "esotereel_alloc") (param i32) (result i32) i32.const 0)
        (func (export "esotereel_job") (param i32 i32) (result i64)
            (loop $l (br $l))
            i64.const 0)
    )"#;
    let id = pool
        .submit("std", wat.as_bytes().to_vec(), Vec::new())
        .expect("submit should succeed");
    match wait_for_terminal(&pool, "std", id) {
        JobState::Failed(reason) => {
            assert!(
                reason.to_lowercase().contains("fuel"),
                "failure should name fuel exhaustion, got: {reason}"
            );
        }
        other => panic!("expected fuel failure, got {other:?}"),
    }
}

#[test]
fn module_exceeding_memory_cap_fails() {
    let pool = WasmWorkerPool::new().expect("pool should start");
    // 600 ページ = 39 MiB > 32 MiB 上限
    let wat = r#"(module
        (memory (export "memory") 600)
        (func (export "esotereel_alloc") (param i32) (result i32) i32.const 0)
        (func (export "esotereel_job") (param i32 i32) (result i64) i64.const 0)
    )"#;
    let id = pool
        .submit("std", wat.as_bytes().to_vec(), Vec::new())
        .expect("submit should succeed");
    match wait_for_terminal(&pool, "std", id) {
        JobState::Failed(reason) => {
            assert!(!reason.is_empty(), "failure should carry a reason");
        }
        other => panic!("expected memory-cap failure, got {other:?}"),
    }
}

#[test]
fn module_with_imports_fails_to_instantiate() {
    let pool = WasmWorkerPool::new().expect("pool should start");
    let wat = r#"(module
        (import "env" "missing" (func $missing))
        (memory (export "memory") 1)
        (func (export "esotereel_alloc") (param i32) (result i32) i32.const 0)
        (func (export "esotereel_job") (param i32 i32) (result i64) i64.const 0)
    )"#;
    let id = pool
        .submit("std", wat.as_bytes().to_vec(), Vec::new())
        .expect("submit should succeed");
    assert!(matches!(
        wait_for_terminal(&pool, "std", id),
        JobState::Failed(_)
    ));
}

#[test]
fn rhai_api_runs_sample_job_end_to_end() {
    let plugin_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plugins/std");
    let mut engine = new_script_engine();
    let manifest = PluginManifest {
        id: "std".to_string(),
        name: "std".to_string(),
        version: "0.0.0".to_string(),
        permissions: vec![],
        panels: Vec::new(),
    };
    register_wasm_api(&mut engine, &manifest, &plugin_dir);

    // samples [0.5, -0.5] を f32 LE バイトで組み立てる
    let job_id: i64 = engine
        .eval(
            r#"
            let input = blob(8, 0);
            input[3] = 63;
            input[7] = 191;
            wasm_submit("analyze", input)
            "#,
        )
        .expect("wasm_submit should succeed from Rhai");

    let pool = shared_pool();
    assert_eq!(
        wait_for_terminal(&pool, "std", job_id as u64),
        JobState::Done
    );

    let output: rhai::Blob = engine
        .eval(&format!("wasm_take_result({job_id})"))
        .expect("wasm_take_result should succeed from Rhai");
    assert_eq!(output.len(), 16);
    let peak = f32::from_le_bytes(output[0..4].try_into().expect("peak bytes"));
    assert_eq!(peak, 0.5);
}

#[test]
fn rhai_api_is_absent_without_registration() {
    // wasm 権限のないプラグインのエンジンには関数自体が存在しない
    let engine = new_script_engine();
    let result: Result<i64, _> = engine.eval("wasm_submit(\"analyze\", blob(0, 0))");
    assert!(result.is_err());
}
