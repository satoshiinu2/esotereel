//! Wasm ワーカープール。プラグイン同梱の Wasm モジュールをホストから隔離して
//! 実行し、重いオフライン解析を Rhai スクリプトから非同期ジョブとして扱えるようにする。
//!
//! ジョブ ABI（v1）: モジュールは `memory`、`esotereel_alloc(size) -> ptr`、
//! `esotereel_job(ptr, len) -> (out_ptr << 32) | out_len` をエクスポートする。
//! ホストはインポートを一切提供しない（WASI なし）ため、ジョブが見られるのは
//! 入力バイト列だけで、効果は出力バイト列だけに限られる。
//!
//! 制限: CPU は fuel（`DEFAULT_FUEL`）、線形メモリは `MEMORY_LIMIT_BYTES`、
//! 入力／出力にも上限がある。超過はトラップとなり、ジョブは理由付きで
//! `Failed` になる（黙って切り捨てない）。

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

use wasmtime::{Config, Engine, Instance, Module, Store, StoreLimitsBuilder};

use crate::{
    plugin::PluginManifest,
    util::result::{LockExt, MutexExt},
};

/// ジョブ 1 件あたりの fuel 上限。おおよそ命令数に比例する決定的な CPU 上限で、
/// ウォールクロックのタイムアウトは約束しない。
pub const DEFAULT_FUEL: u64 = 50_000_000;
/// 線形メモリの上限（バイト）。
pub const MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
/// 入力バイト列の上限（バイト）。
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// 出力バイト列の上限（バイト）。
pub const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;

const WORKER_COUNT: usize = 2;

/// ジョブの状態。`Failed` は失敗理由を持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug)]
enum SlotState {
    Queued,
    Running,
    Done(Vec<u8>),
    Failed(String),
}

struct JobSlot {
    owner: String,
    state: SlotState,
    cancelled: bool,
}

struct JobRequest {
    id: u64,
    module_bytes: Arc<Vec<u8>>,
    input: Vec<u8>,
}

struct PoolShared {
    slots: RwLock<HashMap<u64, JobSlot>>,
    modules: RwLock<HashMap<(usize, u64), Module>>,
}

/// Wasm ジョブのワーカープール。ワーカースレッドがキューからジョブを取り、
/// ジョブごとに新しい `Store` とインスタンスで実行する（状態はジョブ間で漏れない）。
pub struct WasmWorkerPool {
    sender: mpsc::Sender<JobRequest>,
    shared: Arc<PoolShared>,
    next_id: AtomicU64,
}

impl WasmWorkerPool {
    pub fn new() -> anyhow::Result<Arc<Self>> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)?;

        let shared = Arc::new(PoolShared {
            slots: RwLock::new(HashMap::new()),
            modules: RwLock::new(HashMap::new()),
        });
        let (sender, receiver) = mpsc::channel::<JobRequest>();
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..WORKER_COUNT {
            let engine = engine.clone();
            let shared = Arc::clone(&shared);
            let receiver = Arc::clone(&receiver);
            std::thread::spawn(move || worker_loop(engine, shared, receiver));
        }

        Ok(Arc::new(Self {
            sender,
            shared,
            next_id: AtomicU64::new(1),
        }))
    }

    /// ジョブを投入する。所有プラグイン以外からは参照できない。
    pub fn submit(
        &self,
        owner: &str,
        module_bytes: Vec<u8>,
        input: Vec<u8>,
    ) -> anyhow::Result<u64> {
        if input.len() > MAX_INPUT_BYTES {
            anyhow::bail!(
                "wasm job input is {} bytes, exceeding the {} byte limit",
                input.len(),
                MAX_INPUT_BYTES
            );
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut slots = self.shared.slots.write_or_err()?;
            slots.insert(
                id,
                JobSlot {
                    owner: owner.to_string(),
                    state: SlotState::Queued,
                    cancelled: false,
                },
            );
        }
        let request = JobRequest {
            id,
            module_bytes: Arc::new(module_bytes),
            input,
        };
        if let Err(error) = self.sender.send(request) {
            if let Ok(mut slots) = self.shared.slots.write_or_err() {
                slots.remove(&id);
            }
            return Err(anyhow::anyhow!("wasm worker pool is shut down: {error}"));
        }
        Ok(id)
    }

    /// ジョブの状態を返す。他プラグインのジョブは存在しないものとして扱う。
    pub fn status(&self, owner: &str, id: u64) -> anyhow::Result<JobState> {
        let slots = self.shared.slots.read_or_err()?;
        let slot = slots
            .get(&id)
            .filter(|slot| slot.owner == owner)
            .ok_or_else(|| anyhow::anyhow!("wasm job {id} not found"))?;
        Ok(match &slot.state {
            SlotState::Queued => JobState::Queued,
            SlotState::Running => JobState::Running,
            SlotState::Done(_) => JobState::Done,
            SlotState::Failed(reason) => JobState::Failed(reason.clone()),
        })
    }

    /// 完了したジョブの結果を取り出す。スロットは解放される。
    /// 完了以外の状態では現在の状態を名指ししてエラーにする。
    pub fn take_result(&self, owner: &str, id: u64) -> anyhow::Result<Vec<u8>> {
        let mut slots = self.shared.slots.write_or_err()?;
        let slot = slots
            .get(&id)
            .filter(|slot| slot.owner == owner)
            .ok_or_else(|| anyhow::anyhow!("wasm job {id} not found"))?;
        match &slot.state {
            SlotState::Done(_) => {
                let slot = slots
                    .remove(&id)
                    .ok_or_else(|| anyhow::anyhow!("wasm job {id} not found"))?;
                match slot.state {
                    SlotState::Done(bytes) => Ok(bytes),
                    _ => Err(anyhow::anyhow!("wasm job {id} changed state")),
                }
            }
            SlotState::Failed(reason) => {
                let reason = reason.clone();
                slots.remove(&id);
                Err(anyhow::anyhow!("wasm job {id} failed: {reason}"))
            }
            SlotState::Queued => Err(anyhow::anyhow!("wasm job {id} is still queued")),
            SlotState::Running => Err(anyhow::anyhow!("wasm job {id} is still running")),
        }
    }

    /// プラグインのアンロード時に呼ぶ。キュー待ちジョブは破棄し、実行中ジョブは
    /// 結果を捨てて `Failed` にする。古いハンドルへの poll は失敗として見える。
    pub fn cancel_plugin(&self, owner: &str) {
        if let Ok(mut slots) = self.shared.slots.write_or_err() {
            for slot in slots.values_mut() {
                if slot.owner != owner {
                    continue;
                }
                slot.cancelled = true;
                if matches!(slot.state, SlotState::Queued) {
                    slot.state = SlotState::Failed("plugin unloaded".to_string());
                }
            }
        }
    }
}

/// プロセス共有のプール。クライアント／サーバーの両ホストで共有する。
pub fn shared_pool() -> Arc<WasmWorkerPool> {
    static POOL: LazyLock<Arc<WasmWorkerPool>> =
        LazyLock::new(|| WasmWorkerPool::new().expect("failed to create the wasm worker pool"));
    Arc::clone(&POOL)
}

fn worker_loop(
    engine: Engine,
    shared: Arc<PoolShared>,
    receiver: Arc<Mutex<mpsc::Receiver<JobRequest>>>,
) {
    loop {
        let request = {
            let guard = match receiver.lock_or_err() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            guard.recv()
        };
        let request = match request {
            Ok(request) => request,
            Err(_) => return,
        };
        {
            if let Ok(mut slots) = shared.slots.write_or_err() {
                if let Some(slot) = slots.get_mut(&request.id) {
                    if slot.cancelled {
                        continue;
                    }
                    slot.state = SlotState::Running;
                } else {
                    continue;
                }
            } else {
                continue;
            }
        }
        let result = execute(&engine, &shared, &request.module_bytes, &request.input);
        if let Ok(mut slots) = shared.slots.write_or_err() {
            if let Some(slot) = slots.get_mut(&request.id) {
                if slot.cancelled {
                    slot.state = SlotState::Failed("plugin unloaded".to_string());
                } else {
                    slot.state = match result {
                        Ok(bytes) => SlotState::Done(bytes),
                        Err(error) => SlotState::Failed(format!("{error:#}")),
                    };
                }
            }
        }
    }
}

fn get_or_compile_module(
    engine: &Engine,
    shared: &PoolShared,
    module_bytes: &[u8],
) -> anyhow::Result<Module> {
    let mut hasher = DefaultHasher::new();
    module_bytes.hash(&mut hasher);
    let key = (module_bytes.len(), hasher.finish());
    if let Ok(modules) = shared.modules.read_or_err() {
        if let Some(module) = modules.get(&key) {
            return Ok(module.clone());
        }
    }
    let module = Module::new(engine, module_bytes)?;
    if let Ok(mut modules) = shared.modules.write_or_err() {
        modules.insert(key, module.clone());
    }
    Ok(module)
}

/// ジョブを 1 件実行する。新しい `Store` に fuel とメモリ上限を設定し、
/// インポートなしでインスタンス化する。
fn execute(
    engine: &Engine,
    shared: &PoolShared,
    module_bytes: &[u8],
    input: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let module = get_or_compile_module(engine, shared, module_bytes)?;

    let limits = StoreLimitsBuilder::new()
        .memory_size(MEMORY_LIMIT_BYTES)
        .build();
    let mut store = Store::new(engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(DEFAULT_FUEL)?;

    let instance = Instance::new(&mut store, &module, &[])?;
    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or_else(|| anyhow::anyhow!("wasm module does not export `memory`"))?;
    let alloc = instance
        .get_typed_func::<u32, u32>(&mut store, "esotereel_alloc")
        .map_err(|_| {
            anyhow::anyhow!("wasm module does not export `esotereel_alloc(u32) -> u32`")
        })?;
    let job = instance
        .get_typed_func::<(u32, u32), u64>(&mut store, "esotereel_job")
        .map_err(|_| {
            anyhow::anyhow!("wasm module does not export `esotereel_job(u32, u32) -> u64`")
        })?;

    let input_len = u32::try_from(input.len())
        .map_err(|_| anyhow::anyhow!("wasm job input does not fit in u32"))?;
    let input_ptr = alloc.call(&mut store, input_len)?;
    let memory_size = memory.data_size(&store);
    if (input_ptr as usize).saturating_add(input.len()) > memory_size {
        anyhow::bail!("esotereel_alloc returned an out-of-bounds region for the input");
    }
    memory.write(&mut store, input_ptr as usize, input)?;

    let packed = job.call(&mut store, (input_ptr, input_len))?;
    let output_ptr = (packed >> 32) as u32 as usize;
    let output_len = packed as u32 as usize;
    if output_len > MAX_OUTPUT_BYTES {
        anyhow::bail!(
            "wasm job output is {output_len} bytes, exceeding the {MAX_OUTPUT_BYTES} byte limit"
        );
    }
    let memory_size = memory.data_size(&store);
    if output_ptr.saturating_add(output_len) > memory_size {
        anyhow::bail!("esotereel_job returned an out-of-bounds output region");
    }
    let mut output = vec![0u8; output_len];
    memory.read(&store, output_ptr, &mut output)?;
    Ok(output)
}

/// プラグインの `wasm/<name>.wasm` を解決する。名前は単一のファイル名だけを
/// 許し、区切り文字や `..` を含むものは拒否する（自プラグインの外は実行できない）。
fn resolve_module_path(plugin_dir: &Path, name: &str) -> Result<PathBuf, Box<rhai::EvalAltResult>> {
    let valid = !name.is_empty()
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if !valid {
        return Err(Box::<rhai::EvalAltResult>::from(format!(
            "invalid wasm module name `{name}`"
        )));
    }
    Ok(plugin_dir.join("wasm").join(format!("{name}.wasm")))
}

/// Wasm ジョブ API をエンジンへ登録する。`wasm` 権限を宣言したプラグインの
/// エンジンにだけ呼び出すこと（未宣言のプラグインには関数自体が存在しない）。
pub fn register_wasm_api(engine: &mut rhai::Engine, manifest: &PluginManifest, plugin_dir: &Path) {
    let pool = shared_pool();

    {
        let pool = Arc::clone(&pool);
        let plugin_dir = plugin_dir.to_path_buf();
        let plugin_id = manifest.id.clone();
        engine.register_fn(
            "wasm_submit",
            move |module: &str, input: rhai::Blob| -> Result<i64, Box<rhai::EvalAltResult>> {
                let path = resolve_module_path(&plugin_dir, module)?;
                let bytes = std::fs::read(&path).map_err(|error| {
                    Box::<rhai::EvalAltResult>::from(format!(
                        "failed to read wasm module `{}`: {error}",
                        path.display()
                    ))
                })?;
                let id = pool
                    .submit(&plugin_id, bytes, input)
                    .map_err(|error| Box::<rhai::EvalAltResult>::from(format!("{error:#}")))?;
                i64::try_from(id)
                    .map_err(|_| Box::<rhai::EvalAltResult>::from("wasm job id out of range"))
            },
        );
    }

    {
        let pool = Arc::clone(&pool);
        let plugin_id = manifest.id.clone();
        engine.register_fn(
            "wasm_poll",
            move |job: i64| -> Result<String, Box<rhai::EvalAltResult>> {
                let id = u64::try_from(job).map_err(|_| {
                    Box::<rhai::EvalAltResult>::from(format!("invalid wasm job id {job}"))
                })?;
                match pool.status(&plugin_id, id) {
                    Ok(JobState::Queued) => Ok("queued".to_string()),
                    Ok(JobState::Running) => Ok("running".to_string()),
                    Ok(JobState::Done) => Ok("done".to_string()),
                    Ok(JobState::Failed(_)) => Ok("failed".to_string()),
                    Err(error) => Err(Box::<rhai::EvalAltResult>::from(format!("{error:#}"))),
                }
            },
        );
    }

    {
        let pool = Arc::clone(&pool);
        let plugin_id = manifest.id.clone();
        engine.register_fn(
            "wasm_job_error",
            move |job: i64| -> Result<String, Box<rhai::EvalAltResult>> {
                let id = u64::try_from(job).map_err(|_| {
                    Box::<rhai::EvalAltResult>::from(format!("invalid wasm job id {job}"))
                })?;
                match pool.status(&plugin_id, id) {
                    Ok(JobState::Failed(reason)) => Ok(reason),
                    Ok(_) => Ok(String::new()),
                    Err(error) => Err(Box::<rhai::EvalAltResult>::from(format!("{error:#}"))),
                }
            },
        );
    }

    {
        let pool = Arc::clone(&pool);
        let plugin_id = manifest.id.clone();
        engine.register_fn(
            "wasm_take_result",
            move |job: i64| -> Result<rhai::Blob, Box<rhai::EvalAltResult>> {
                let id = u64::try_from(job).map_err(|_| {
                    Box::<rhai::EvalAltResult>::from(format!("invalid wasm job id {job}"))
                })?;
                pool.take_result(&plugin_id, id)
                    .map_err(|error| Box::<rhai::EvalAltResult>::from(format!("{error:#}")))
            },
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/wasm_tests.rs"]
mod tests;
