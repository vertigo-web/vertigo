use std::path::PathBuf;

use crate::{utils::build_profile, wasm_path::WasmPath};

/// Set by vertigo-cli to the target directory reported by `cargo metadata`.
const VERTIGO_TARGET_DIR: &str = "VERTIGO_TARGET_DIR";

/// Set by vertigo-cli to the directory the build goes to.
const VERTIGO_DEST_DIR: &str = "VERTIGO_DEST_DIR";

/// Set by vertigo-cli to a directory for the tailwind classes of this build alone.
const VERTIGO_TAILWIND_DIR: &str = "VERTIGO_TAILWIND_DIR";

/// Directory cargo writes the build's artifacts into, the same one for every build of a
/// profile. Two of them can run at the same time, f. ex. of a site and of its panel, so what
/// a macro collects for its own build doesn't go here - see [`get_static_path`] and
/// [`get_tailwind_dir`].
///
/// Cargo tells build scripts where the target directory is (`OUT_DIR`), but tells proc
/// macros nothing, so we can't derive it here. Instead vertigo-cli - which asks cargo
/// for the authoritative path via `cargo metadata` - passes it down in
/// `VERTIGO_TARGET_DIR`, next to the `VERTIGO_BUNDLE` flag that gates all writing.
///
/// The fallback only guesses, and only matters when something other than vertigo-cli
/// sets `VERTIGO_BUNDLE`: it is relative to rustc's cwd and hardcodes both the triple
/// and the stock profile names, so it disagrees with the real target directory under
/// `CARGO_TARGET_DIR`, `--target-dir`, a custom profile, or a non-wasm target.
pub fn get_target_dir() -> PathBuf {
    if let Ok(dir) = std::env::var(VERTIGO_TARGET_DIR) {
        return PathBuf::from(dir);
    }

    PathBuf::from(format!("target/wasm32-unknown-unknown/{}", build_profile()))
}

/// Where `include_static!` saves a file: in the build itself.
///
/// A vertigo-cli up to 0.15.3 doesn't tell where that is, and copies the files into the build
/// from the target directory.
pub fn get_static_path(file_name: &str) -> WasmPath {
    WasmPath::new(match std::env::var(VERTIGO_DEST_DIR) {
        Ok(dir) => PathBuf::from(dir).join(file_name),
        Err(_) => get_target_dir()
            .join("static")
            .join("included")
            .join(file_name),
    })
}

/// Where the tailwind classes are collected and tailwind runs.
///
/// A vertigo-cli up to 0.15.3 doesn't tell, and empties the same directory before each build.
pub fn get_tailwind_dir() -> PathBuf {
    match std::env::var(VERTIGO_TAILWIND_DIR) {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => get_target_dir().join("tailwind"),
    }
}
