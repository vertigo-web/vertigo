//! The app's wasm compiled ahead of the server's start, in a file.
//! See [`MountConfigBuilder::compiled_wasm`](super::MountConfigBuilder::compiled_wasm).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use wasmtime::{Engine, Module};

use crate::commons::ErrorCode;

/// Compiles the wasm at `wasm` for `engine` into the file `out`.
///
/// The file gets its name only once complete: a server may have the previous one mapped, and one
/// cut short by a killed process must not be taken for a compiled module.
pub(super) fn save(engine: &Engine, wasm: &Path, out: &Path) -> Result<(), ErrorCode> {
    let wasm_content = std::fs::read(wasm).map_err(|err| {
        log::error!("Problem reading the path: wasm_path={wasm:?}, error={err}");
        ErrorCode::ServeWasmReadFailed
    })?;

    let compiled = engine.precompile_module(&wasm_content).map_err(|err| {
        log::error!("Wasm compilation error: error={err}");
        ErrorCode::ServeWasmCompileFailed
    })?;

    let mut partial = out.as_os_str().to_owned();
    partial.push(format!(".{}.partial", std::process::id()));
    let partial = PathBuf::from(partial);

    std::fs::write(&partial, compiled)
        .and_then(|()| std::fs::rename(&partial, out))
        .map_err(|err| {
            log::error!("Can't save the compiled wasm: path={out:?}, error={err}");
            let _ = std::fs::remove_file(&partial);
            ErrorCode::CantWriteOrRemoveFile
        })
}

/// The module in the file `path`, with the time it took to load. `None` when the file can't be
/// used, f. ex. there's none, or another version of wasmtime wrote it.
pub(super) fn load(engine: &Engine, path: &Path) -> Option<(Module, Duration)> {
    let now = Instant::now();

    // SAFETY: the file has to be one `save` wrote, unchanged since. Whoever names it promises
    // that, see `MountConfigBuilder::compiled_wasm`. One from another version of wasmtime, or
    // compiled for another engine configuration, wasmtime refuses by itself.
    match unsafe { Module::deserialize_file(engine, path) } {
        Ok(module) => {
            let elapsed = now.elapsed();
            log::info!("Compiled WASM module loaded in {} ms.", elapsed.as_millis());
            Some((module, elapsed))
        }
        Err(err) => {
            log::warn!(
                "Can't use the compiled wasm, compiling it anew: path={path:?}, error={err}"
            );
            None
        }
    }
}
