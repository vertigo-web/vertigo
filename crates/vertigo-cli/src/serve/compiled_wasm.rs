//! The app's wasm compiled ahead of the server's start, in a file.
//! See [`MountConfigBuilder::compiled_wasm`](super::MountConfigBuilder::compiled_wasm).

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use wasmtime::{Engine, Module};

use crate::commons::ErrorCode;

use super::{
    mount_path::MountConfig,
    server_state::{read_wasm, ssr_engine},
};

/// Compiles the build's wasm into the file `out`.
///
/// The file gets its name only once complete: one cut short by a killed process must not be taken
/// for a compiled module.
pub(super) fn save(mount_config: &MountConfig, out: &Path) -> Result<(), ErrorCode> {
    let wasm = read_wasm(mount_config)?;

    let compiled = ssr_engine(&wasm)?.precompile_module(&wasm).map_err(|err| {
        log::error!("Wasm compilation error: error={err:#}");
        ErrorCode::ServeWasmCompileFailed
    })?;

    let mut partial = out.as_os_str().to_owned();
    // Two containers sharing the directory can both have this process id
    partial.push(format!(
        ".{}-{}.partial",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    let partial = PathBuf::from(partial);

    write_and_rename(&partial, &compiled, out).map_err(|err| {
        log::error!("Can't save the compiled wasm: path={out:?}, error={err}");
        ErrorCode::CantWriteOrRemoveFile
    })
}

/// Writes `content` to the file `partial`, which can't be there yet, down to the disk, and gives it
/// the name `out`. If that fails it leaves no file, except a `partial` another process made.
fn write_and_rename(partial: &Path, content: &[u8], out: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);

    // Machine code the server runs: writable by its user alone, whatever the umask
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);

    let mut file = options.open(partial)?;
    let written = file.write_all(content).and_then(|()| file.sync_all());
    drop(file);

    written
        .and_then(|()| std::fs::rename(partial, out))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(partial);
        })
}

/// The module in the file `path`, with the time it took to load. `None` when the file can't be
/// used, f. ex. there's none, or another version of wasmtime wrote it.
pub(super) fn load(engine: &Engine, path: &Path) -> Option<(Module, Duration)> {
    let now = Instant::now();

    // Read whole, not mapped: a file changed in place later would change the running module.
    // SAFETY: the bytes have to be ones `save` wrote. Whoever names the file promises that, see
    // `MountConfigBuilder::compiled_wasm`. Ones from another version of wasmtime, another wasm or
    // another engine configuration wasmtime refuses by itself.
    let module = std::fs::read(path)
        .map_err(wasmtime::Error::from)
        .and_then(|bytes| unsafe { Module::deserialize(engine, bytes) });

    match module {
        Ok(module) => {
            let elapsed = now.elapsed();
            log::info!(
                "Compiled WASM module loaded from {path:?} in {} ms.",
                elapsed.as_millis()
            );
            Some((module, elapsed))
        }
        Err(err) => {
            log::warn!(
                "Can't use the compiled wasm, compiling it anew: path={path:?}, error={err:#}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::write_and_rename;

    #[test]
    fn a_save_that_fails_leaves_the_files_of_others() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("vertigo-partial-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let (partial, out) = (dir.join("partial"), dir.join("out"));

        std::fs::write(&partial, "another process")?;
        assert!(write_and_rename(&partial, b"mine", &out).is_err());
        assert_eq!(std::fs::read(&partial)?, b"another process");
        assert!(!out.exists());

        // Its own it removes: a directory can't be replaced by a file
        std::fs::remove_file(&partial)?;
        std::fs::create_dir(&out)?;
        assert!(write_and_rename(&partial, b"mine", &out).is_err());
        assert!(!partial.exists());

        std::fs::remove_dir_all(&dir)
    }
}
