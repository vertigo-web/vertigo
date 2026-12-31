//! The app's wasm compiled ahead of the server's start, in a file.
//! See [`MountConfigBuilder::compiled_wasm`](super::MountConfigBuilder::compiled_wasm).

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use wasmtime::{Engine, Module};

use crate::commons::ErrorCode;

use super::{
    mount_path::MountConfig,
    server_state::{read_wasm, ssr_engine},
};

/// Set in the process that [`compile_wasm_ahead`] starts, to the mount point of an app the call was
/// given: how the process knows that call from the program's others.
const FOR_APP_ENV: &str = "VERTIGO_COMPILE_WASM_AHEAD";

/// Compiles the wasm of the apps for SSR in a process of its own, each into the file named with
/// [`MountConfigBuilder::compiled_wasm`](super::MountConfigBuilder::compiled_wasm), so that the
/// memory the compiler takes goes back to the system instead of staying with the server.
///
/// The process is this program started again, with the same arguments. It gets to this call the
/// same way, so it has the server's configuration and logger, saves the files and ends here, while
/// the server waits. Missing directories of the files are created.
///
/// An app whose file fits already is skipped, and so is one with no file named. With none left,
/// f. ex. when the server is only restarted, no process is started. If the process fails, the
/// server logs a warning, and [`ServerState::init`](super::ServerState::init) compiles the wasm.
///
/// What the program does before the call, it does twice. So call it early: once the logger is set
/// up, but before the server takes its port or a lock, migrates the database or starts a job.
///
/// In a test the program is the test binary, which would run its tests again: name no file there.
///
/// ```no_run
/// use vertigo_cli::serve::{MountConfigBuilder, ServerState, compile_wasm_ahead};
///
/// let site = MountConfigBuilder::new("/", "./build")
///     .compiled_wasm("./cache/site.cwasm")
///     .build()
///     .unwrap();
/// let panel = MountConfigBuilder::new("/panel", "./build_panel")
///     .compiled_wasm("./cache/panel.cwasm")
///     .build()
///     .unwrap();
///
/// compile_wasm_ahead([&site, &panel]);
///
/// ServerState::init(&site).unwrap();
/// ServerState::init(&panel).unwrap();
/// ```
pub fn compile_wasm_ahead<'a>(mount_configs: impl IntoIterator<Item = &'a MountConfig>) {
    let apps = mount_configs
        .into_iter()
        .filter_map(|app| Some((app, app.compiled_wasm.as_deref()?)))
        .collect::<Vec<_>>();

    if let Ok(mount_point) = std::env::var(FOR_APP_ENV) {
        if apps.iter().any(|(app, _)| app.mount_point() == mount_point) {
            let saved = save_missing(&apps);
            log::logger().flush();
            std::process::exit(saved.map_or_else(|err| err as i32, |()| 0));
        }
        // Another call started this process, which has yet to get there
        return;
    }

    let Some((app, _)) = apps.iter().find(|(app, path)| needs_compiling(app, path)) else {
        return;
    };

    log::info!("Starting this program again, to compile the wasm in a process of its own.");

    let status = std::env::current_exe().and_then(|this_program| {
        Command::new(this_program)
            .args(std::env::args_os().skip(1))
            .env(FOR_APP_ENV, app.mount_point())
            .status()
    });
    let failure = match status {
        Ok(status) if status.success() => return,
        Ok(status) => status.to_string(),
        Err(err) => format!("can't start the program: {err}"),
    };
    log::warn!("Compiling the wasm ahead failed, so the server compiles it: {failure}");
}

/// Saves the files of those of `apps` that need it. One that fails doesn't stop the others.
fn save_missing(apps: &[(&MountConfig, &Path)]) -> Result<(), ErrorCode> {
    apps.iter()
        .filter(|(app, path)| needs_compiling(app, path))
        .map(|(app, path)| create_dir_of(path).and_then(|()| save(app, path)))
        .fold(Ok(()), Result::and)
}

/// Whether the app has a wasm that the module in the file `path` doesn't fit. One that can't be
/// read is left to [`ServerState::init`](super::ServerState::init), which fails.
fn needs_compiling(mount_config: &MountConfig, path: &Path) -> bool {
    read_wasm(mount_config)
        .and_then(|wasm| ssr_engine(&wasm))
        .is_ok_and(|engine| read_module(&engine, path).is_err())
}

/// Creates the directory of the file `path`, if there's none.
fn create_dir_of(path: &Path) -> Result<(), ErrorCode> {
    let Some(dir) = path.parent() else {
        return Ok(());
    };

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);

    // As the file, see `write_and_rename`: who can write here can put another in its place
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);

    builder.create(dir).map_err(|err| {
        log::error!("Can't create the directory of the compiled wasm: path={path:?}, error={err}");
        ErrorCode::CantWriteOrRemoveFile
    })
}

/// Compiles the build's wasm into the file `out`.
///
/// The file gets its name only once complete: one cut short by a killed process must not be taken
/// for a compiled module.
pub(super) fn save(mount_config: &MountConfig, out: &Path) -> Result<(), ErrorCode> {
    let now = Instant::now();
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
    })?;

    log::info!(
        "Compiled WASM module saved to {out:?} in {} ms.",
        now.elapsed().as_millis()
    );
    Ok(())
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

    match read_module(engine, path) {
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

/// More than 32 MB: an allocation that big glibc always gives back to the system when it's freed.
/// Each smaller one it gives back raises the size from which it does, so files read one after
/// another, to see if they fit and then to load them, would leave the server with megabytes for
/// good. What isn't filled takes no memory.
const READ_BUFFER: usize = 33 << 20;

fn read_module(engine: &Engine, path: &Path) -> wasmtime::Result<Module> {
    // Read whole, not mapped: a file changed in place later would change the running module, and
    // one on a filesystem mounted with `noexec` wouldn't load.
    let mut bytes = Vec::with_capacity(READ_BUFFER);
    File::open(path)?.read_to_end(&mut bytes)?;

    // SAFETY: the bytes have to be ones `save` wrote. Whoever names the file promises that, see
    // `MountConfigBuilder::compiled_wasm`. Ones from another version of wasmtime, another wasm or
    // another engine configuration wasmtime refuses by itself.
    unsafe { Module::deserialize(engine, bytes) }
}

#[cfg(test)]
mod tests {
    use std::{
        error::Error,
        io,
        path::{Path, PathBuf},
        process::Command,
    };

    use crate::commons::ErrorCode;

    use super::{
        super::{MountConfig, MountConfigBuilder, ServerState},
        compile_wasm_ahead, write_and_rename,
    };

    type TestResult<T = ()> = Result<T, Box<dyn Error>>;

    /// Where the server has its apps, set only in the process a test starts it in.
    const SERVER_DIR: &str = "VERTIGO_TEST_SERVER_DIR";

    const AT_ONCE: &str = "serve::compiled_wasm::tests::server_compiling_both_apps_at_once";
    const ONE_BY_ONE: &str = "serve::compiled_wasm::tests::server_compiling_one_app_after_another";

    /// No test, but a server for the tests to start: this test binary with nothing else to run.
    #[test]
    fn server_compiling_both_apps_at_once() -> TestResult {
        server(|apps| {
            compile_wasm_ahead(apps);
            apps.into_iter().try_for_each(ServerState::init)
        })
    }

    /// No test either, but the same server with a call for each app.
    #[test]
    fn server_compiling_one_app_after_another() -> TestResult {
        server(|apps| {
            apps.into_iter().try_for_each(|app| {
                compile_wasm_ahead([app]);
                ServerState::init(app)
            })
        })
    }

    /// Mounts two apps with `mount`, the file of each in the directory `cache`.
    fn server(mount: impl FnOnce([&MountConfig; 2]) -> Result<(), ErrorCode>) -> TestResult {
        let Some(dir) = std::env::var_os(SERVER_DIR) else {
            return Ok(());
        };
        let dir = Path::new(&dir);

        env_logger::Builder::new()
            .filter_level(log::LevelFilter::Info)
            .try_init()?;
        log::info!("The program starts");

        let app = |name: &str| {
            MountConfigBuilder::new(format!("/{name}"), dir.join(name).to_string_lossy())
                .compiled_wasm(dir.join("cache").join(name))
                .build()
        };
        Ok(mount([&app("site")?, &app("panel")?])?)
    }

    /// Starts a server and tells what it did, by its log.
    fn start(server: &str, dir: &Path) -> TestResult<String> {
        let output = Command::new(std::env::current_exe()?)
            .args(["--exact", server, "--nocapture"])
            .env(SERVER_DIR, dir)
            .output()?;
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{log}");

        let count = |message| log.matches(message).count();
        Ok(format!(
            "processes: {}, failed: {}, saved: {}, loaded: {}, compiled by the server: {}",
            count("The program starts"),
            count("Compiling the wasm ahead failed"),
            count("Compiled WASM module saved to"),
            count("Compiled WASM module loaded from"),
            count("WASM module compiled in"),
        ))
    }

    /// A directory with a build of each app.
    fn dir_with_apps(test: &str) -> io::Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("vertigo-ahead-{test}-{}", std::process::id()));
        for app in ["site", "panel"] {
            build(&dir, app, app)?;
        }
        Ok(dir)
    }

    /// Builds an app of nothing but its version, in a custom section of the wasm.
    fn build(dir: &Path, app: &str, version: &str) -> io::Result<()> {
        let wasm_path = dir.join(app).join("app.wasm");
        let len = version.len() as u8;
        let wasm = [
            b"\0asm\x01\0\0\0",
            &[0, len + 1, len][..],
            version.as_bytes(),
        ]
        .concat();

        std::fs::create_dir_all(dir.join(app))?;
        std::fs::write(&wasm_path, wasm)?;
        std::fs::write(
            dir.join(app).join("index.json"),
            serde_json::json!({"run_js": "wasm_run.js", "wasm": wasm_path}).to_string(),
        )
    }

    #[test]
    fn one_process_compiles_the_apps_whose_files_do_not_fit() -> TestResult {
        let dir = dir_with_apps("fit")?;

        assert_eq!(
            start(AT_ONCE, &dir)?,
            "processes: 2, failed: 0, saved: 2, loaded: 2, compiled by the server: 0"
        );
        // Restarted
        assert_eq!(
            start(AT_ONCE, &dir)?,
            "processes: 1, failed: 0, saved: 0, loaded: 2, compiled by the server: 0"
        );
        // With a new build of one app
        build(&dir, "panel", "panel 2")?;
        assert_eq!(
            start(AT_ONCE, &dir)?,
            "processes: 2, failed: 0, saved: 1, loaded: 2, compiled by the server: 0"
        );

        Ok(std::fs::remove_dir_all(&dir)?)
    }

    #[test]
    fn each_call_compiles_its_apps() -> TestResult {
        let dir = dir_with_apps("calls")?;

        // The process started by the second call loads the first app too, on its way there
        assert_eq!(
            start(ONE_BY_ONE, &dir)?,
            "processes: 3, failed: 0, saved: 2, loaded: 3, compiled by the server: 0"
        );
        assert_eq!(
            start(ONE_BY_ONE, &dir)?,
            "processes: 1, failed: 0, saved: 0, loaded: 2, compiled by the server: 0"
        );

        Ok(std::fs::remove_dir_all(&dir)?)
    }

    #[test]
    fn the_server_compiles_what_cannot_be_saved() -> TestResult {
        let dir = dir_with_apps("unsaved")?;

        // A file can't take the place of a directory. The other app gets its file
        std::fs::create_dir_all(dir.join("cache/site"))?;
        assert_eq!(
            start(AT_ONCE, &dir)?,
            "processes: 2, failed: 1, saved: 1, loaded: 1, compiled by the server: 1"
        );

        // Nor can a directory be made in the place of a file
        std::fs::remove_dir_all(dir.join("cache"))?;
        std::fs::write(dir.join("cache"), "")?;
        assert_eq!(
            start(AT_ONCE, &dir)?,
            "processes: 2, failed: 1, saved: 0, loaded: 0, compiled by the server: 2"
        );

        Ok(std::fs::remove_dir_all(&dir)?)
    }

    /// Who can write there can have the server run any machine code
    #[cfg(unix)]
    #[test]
    fn only_the_user_of_the_server_can_write_its_files() -> TestResult {
        use std::os::unix::fs::PermissionsExt;

        let dir = dir_with_apps("rights")?;
        let output = Command::new("sh")
            .args(["-c", r#"umask 0; exec "$0" --exact "$1""#])
            .arg(std::env::current_exe()?)
            .arg(AT_ONCE)
            .env(SERVER_DIR, &dir)
            .output()?;
        assert!(output.status.success());

        for (path, expected) in [("cache", 0o755), ("cache/site", 0o644)] {
            let mode = std::fs::metadata(dir.join(path))?.permissions().mode();
            assert_eq!(mode & 0o777, expected, "{path}");
        }

        Ok(std::fs::remove_dir_all(&dir)?)
    }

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
