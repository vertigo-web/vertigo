use std::{fs, process::Command, sync::OnceLock};

use super::wasm_path::WasmPath;
use crate::serve::brotli_compress;

/// Features that rustc enables by default for the `wasm32-unknown-unknown` target.
///
/// Normally `wasm-opt` picks these up from the `target_features` custom section emitted
/// by LLVM, but that section is dropped whenever the binary is stripped
/// (`strip = true` in the cargo profile, which is a very common setting for wasm builds).
/// Without it `wasm-opt` falls back to its own default feature set and refuses to validate
/// the module, e.g.:
///
/// ```text
/// [wasm-validator error in function 1765] unexpected false: memory.copy operations
/// require bulk memory operations [--enable-bulk-memory-opt]
/// ```
///
/// So we always pass them explicitly.
const WASM_FEATURES: &[&str] = &[
    "--enable-bulk-memory",
    "--enable-bulk-memory-opt",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-reference-types",
    "--enable-multivalue",
];

/// Optimization level passed to `wasm-opt`.
///
/// `-Os` rather than a speed level, and measured rather than assumed. Running the whole
/// `tests/dom-bench` suite three times at each level, same source tree, `-O4` came out 0.5%
/// slower at the median with every single workload's ratio inside its own run-to-run spread
/// and 0.25% larger (262000 bytes against 261351). There is little left for `wasm-opt` to
/// do once rustc has run LTO over the crate graph, so size is the only axis where the choice
/// still shows up, and `-Os` is the one that wins it.
const OPT_LEVEL: &str = "-Os";

/// What `-Os` is told not to do, for less to download.
///
/// It counts the bytes of the file, but a visitor downloads it compressed, and code compresses
/// the better the more it repeats. Two of its passes save bytes and make the code repeat less:
///
/// * a function with a single caller goes into that caller, where its locals get other numbers.
///   A function no longer than a call still does.
/// * `local-cse` keeps in a new local what the code reads twice.
///
/// Without them six apps, from 0.2 to 5 MB, came out 2-8% smaller after gzip and 3-8% smaller
/// after brotli, and up to 3% larger on the disk. The `tests/dom-bench` suite runs as fast.
/// `-Oz` instead of `-Os` is smaller on the disk and larger after brotli.
const LESS_TO_DOWNLOAD: &[&str] = &[
    "--one-caller-inline-max-function-size=10",
    "--skip-pass=local-cse",
];

/// Optimizes the wasm in place.
///
/// `log_brotli` - log the size the wasm would have precompressed, when the build doesn't save it
/// precompressed anyway.
pub fn run_wasm_opt(path: &WasmPath, log_brotli: bool) -> bool {
    let path = path.as_string();
    let in_size = size(&path);

    let mut wasm_opt_command = Command::new("wasm-opt");
    wasm_opt_command.args(supported(WASM_FEATURES, wasm_opt_help()));
    wasm_opt_command.arg(OPT_LEVEL);
    wasm_opt_command.args(supported(LESS_TO_DOWNLOAD, wasm_opt_help()));
    wasm_opt_command.args(["--strip-debug", "-o", &path, &path]);

    log::info!("Running: {wasm_opt_command:?}");

    let wasm_opt_status = wasm_opt_command.status();

    match wasm_opt_status {
        Ok(status) if status.success() => {
            let out_size = size(&path);
            let percent = format_percent(out_size, in_size);
            log::info!("WASM optimized: {in_size}K -> {out_size}K ({percent}%)");
            if log_brotli {
                log_precompressed_size(&path, in_size);
            }
            true
        }
        Ok(_) => {
            log::error!("WASM optimization failed");
            false
        }
        Err(error) => {
            log::error!(
                r#"

                WARNING: Can't perform wasm-opt: {error}
                Your WASM package will be left unoptimized.

                HINT: If you don't have "wasm-opt" command in your system,
                install Binaryen package: https://github.com/WebAssembly/binaryen

            "#
            );

            false
        }
    }
}

/// The options out of `options` that `wasm-opt` with this `--help` knows.
///
/// Older Binaryen releases reject unknown options, so the ones missing from `--help`
/// are filtered out instead of failing the whole optimization step.
fn supported(options: &[&'static str], help: &str) -> Vec<&'static str> {
    options
        .iter()
        .copied()
        .filter(|option| {
            // `--help` lists an option without its value
            let name = option.split_once('=').map_or(*option, |(name, _)| name);
            help.contains(name)
        })
        .collect()
}

/// What the installed `wasm-opt` answers to `--help`
fn wasm_opt_help() -> &'static str {
    static HELP: OnceLock<String> = OnceLock::new();

    HELP.get_or_init(|| {
        let help = Command::new("wasm-opt").arg("--help").output();

        match help {
            Ok(output) => {
                let mut help = String::from_utf8_lossy(&output.stdout).into_owned();
                help.push_str(&String::from_utf8_lossy(&output.stderr));
                help
            }
            // wasm-opt is missing or unusable - run_wasm_opt will report it
            Err(_) => String::new(),
        }
    })
}

/// What `serve --precompress` would send, to show it's worth it
fn log_precompressed_size(path: &str, in_size: u64) {
    let Ok(content) = fs::read(path) else {
        return;
    };

    match brotli_compress(&content) {
        Ok(brotli) => {
            let out_size = content.len() as u64 / 1_024;
            let brotli_size = brotli.len() as u64 / 1_024;
            let percent = format_percent(brotli_size, out_size);
            let total_percent = format_percent(brotli_size, in_size);
            log::info!(
                "When pre-compressed: {brotli_size}K ({percent}%, {total_percent}% in total) - serve with --precompress"
            );
        }
        Err(error) => log::warn!("Can't compress the WASM with brotli: {error}"),
    }
}

/// With a decimal place below 10%, where a whole number would round a big shrink to 0%
fn format_percent(part: u64, whole: u64) -> String {
    let percent = 100.0 * part as f64 / whole.max(1) as f64;

    if percent < 9.95 {
        format!("{percent:.1}")
    } else {
        format!("{percent:.0}")
    }
}

fn size(path: &str) -> u64 {
    fs::metadata(path)
        .map(|md| md.len() / 1_024)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From `wasm-opt --help` of Binaryen 108, the one of Ubuntu 24.04
    const HELP_108: &str = "
  --one-caller-inline-max-function-size,-ocimfs Max size of functions that are
                                                inlined when there is only one
                                                caller (default -1, which means
                                                all such functions are inlined)
  --enable-sign-ext                             Enable sign extension operations
  --enable-mutable-globals                      Enable mutable globals
  --enable-nontrapping-float-to-int             Enable nontrapping float-to-int
                                                operations
  --enable-bulk-memory                          Enable bulk memory operations
  --enable-reference-types                      Enable reference types
  --enable-multivalue                           Enable multivalue functions
";

    #[test]
    fn an_option_that_wasm_opt_does_not_know_is_left_out() {
        assert_eq!(
            supported(LESS_TO_DOWNLOAD, HELP_108),
            ["--one-caller-inline-max-function-size=10"]
        );
        assert!(!supported(WASM_FEATURES, HELP_108).contains(&"--enable-bulk-memory-opt"));
    }

    #[test]
    fn an_option_that_wasm_opt_knows_keeps_its_value() {
        let help = format!("{HELP_108}\n  --skip-pass,-sp   Skip a pass (do not run it)");
        assert_eq!(supported(LESS_TO_DOWNLOAD, &help), LESS_TO_DOWNLOAD);
    }

    #[test]
    fn a_wasm_opt_without_help_gets_no_options() {
        assert!(supported(WASM_FEATURES, "").is_empty());
        assert!(supported(LESS_TO_DOWNLOAD, "").is_empty());
    }
}
