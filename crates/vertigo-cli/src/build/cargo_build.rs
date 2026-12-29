use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{
    build::find_target::{BuildProfile, resolve_target_root},
    commons::{ErrorCode, command::CommandRun},
};

use super::{Workspace, remap_paths::remap_paths};

pub(super) const TARGET: &str = "wasm32-unknown-unknown";

/// Value for `VERTIGO_BUILD_ID`, the variable the bundling macros pull via `option_env!` into
/// the dep-info of each crate they bundle something from - the app and any library with
/// `include_static!` or tailwind classes.
///
/// Cargo can't see that the bundling macros read `VERTIGO_BUNDLE` and write asset files, so
/// left alone it would call those crates fresh and we'd bundle nothing. Handing it a value
/// that differs from last time makes cargo re-expand them - and unlike dropping the
/// crate's artifacts (`cargo clean -p`), the incremental cache survives, which is the
/// difference between a ~1s and a ~7s watch-mode rebuild.
///
/// It's the time the build began, in nanoseconds.
fn build_id() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since_epoch| since_epoch.as_nanos())
        .unwrap_or_default()
}

const TAILWIND_DIR_PREFIX: &str = "tailwind-";

/// The directory for the tailwind classes of one build, right in the target directory of the
/// profile. Tailwind runs in it, so relative paths in an app's own `tailwind.css` depend on how
/// deep it is.
fn tailwind_dir_name(build_id: u128) -> String {
    format!("{TAILWIND_DIR_PREFIX}{build_id}")
}

/// Removes the directories left by builds that got killed, when they are a day old. A younger
/// one may belong to a build still running.
fn remove_old_tailwind_dirs(target_dir: &Path, now: u128) {
    const DAY: u128 = Duration::from_secs(24 * 60 * 60).as_nanos();

    // None in a fresh checkout
    let Ok(entries) = fs::read_dir(target_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let build_id = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(TAILWIND_DIR_PREFIX))
            .and_then(|build_id| build_id.parse::<u128>().ok());

        if build_id.is_some_and(|began| now.saturating_sub(began) > DAY) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The variables of our environment that cargo sets for a process it runs, a test binary or
/// `cargo run`: that package's `CARGO_PKG_*` and `CARGO_MANIFEST_*`.
///
/// A cargo started from such a process must go without them. Build scripts track some of them
/// with `rerun-if-env-changed` (ring does), and cargo compares them with its own environment,
/// so that build and the next one from a shell would each find them changed and rebuild those
/// crates, and everything on them.
pub fn inherited_package_env() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.starts_with("CARGO_PKG_") || name.starts_with("CARGO_MANIFEST_"))
        .collect()
}

pub fn run_cargo_build(
    package_name: &str,
    vertigo_public_path: &str,
    dest_dir: &Path,
    ws: &Workspace,
    allow_error: bool,
    release: bool,
    cargo_opts: &[String],
) -> Result<Result<PathBuf, String>, ErrorCode> {
    log::info!("Building {package_name}");

    // The macros get absolute paths: rustc runs in another directory than cargo for a crate from
    // outside of the workspace
    let current_dir = std::env::current_dir().map_err(|err| {
        log::error!("Can't read the current directory: {err}");
        ErrorCode::CantOpenWorkspace
    })?;

    // `--target-dir` and `--profile` can arrive through the caller's own cargo options, and
    // then they - not `cargo metadata`, not `release` - decide where the build lands. Get
    // this wrong and we wipe, clean and read a directory the build never touches.
    let profile = BuildProfile::resolve(release, cargo_opts);
    let target_dir = current_dir
        .join(resolve_target_root(ws.get_target_dir(), cargo_opts))
        .join(TARGET)
        .join(&profile.dir);

    let build_id = build_id();

    // Another build of the profile can run at the same time, f. ex. the panel's next to the
    // site's, and cargo has them share the target directory. So what the macros collect during
    // expansion goes to places of this build alone: the static files right into it, and the
    // tailwind classes here.
    let tailwind_dir = target_dir.join(tailwind_dir_name(build_id));
    remove_old_tailwind_dirs(&target_dir, build_id);

    // The macros of vertigo up to 0.15.3 collect it all here, whichever build it is for. Note
    // we wipe `static/included` and not `static` itself - the latter also holds wasm_run.js,
    // written by vertigo's build script, which only reruns when the js actually changes.
    let _ = fs::remove_dir_all(target_dir.join("tailwind"));
    let _ = fs::remove_dir_all(target_dir.join("static").join("included"));

    let mut command = CommandRun::new("cargo").add_param("build");

    if release {
        command = command.add_param("--locked");

        // A `--profile` in cargo_opts already selects the profile, and cargo refuses to
        // take both it and `--release`.
        if !profile.from_cargo_opts {
            command = command.add_param("--release");
        }
    }

    command = command
        .add_param("--target")
        .add_param(TARGET)
        .add_param("--package")
        .add_param(package_name)
        .env("VERTIGO_PUBLIC_PATH", vertigo_public_path)
        // Tell macros that we're bundling so it will produce artifacts
        .env("VERTIGO_BUNDLE", "true")
        // Cargo tells proc macros nothing about the target directory, so hand them the
        // path we got from `cargo metadata`
        .env("VERTIGO_TARGET_DIR", target_dir.to_string_lossy())
        .env(
            "VERTIGO_DEST_DIR",
            current_dir.join(dest_dir).to_string_lossy(),
        )
        .env("VERTIGO_TAILWIND_DIR", tailwind_dir.to_string_lossy())
        // ...and force the macros to run again, as each build starts with nothing collected
        .env("VERTIGO_BUILD_ID", build_id.to_string());

    for opt in cargo_opts {
        command = command.add_param(opt);
    }

    // A release goes to everybody, a debug build keeps the paths a debugger finds sources by
    if release {
        command = remap_paths(command, cargo_opts);
    }

    for name in inherited_package_env() {
        command = command.env_remove(name);
    }

    if allow_error {
        command = command.allow_error();
    } else {
        command = command.set_error_code(ErrorCode::BuildFailed);
    }

    let result = command.output_with_status();

    // A build that gets killed leaves it behind, to `remove_old_tailwind_dirs` of a later one
    let _ = fs::remove_dir_all(&tailwind_dir);

    let (status, output) = result?;

    if status.success() {
        Ok(Ok(target_dir))
    } else {
        Ok(Err(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run by cargo, so with the variables it sets for a test binary
    #[test]
    fn inherited_package_env_is_the_package_identity() {
        let names = inherited_package_env();
        assert!(names.iter().any(|name| name == "CARGO_PKG_NAME"));
        assert!(names.iter().any(|name| name == "CARGO_MANIFEST_DIR"));
        assert!(!names.iter().any(|name| name == "CARGO"));
    }

    #[test]
    fn only_tailwind_dirs_older_than_a_day_are_removed() -> std::io::Result<()> {
        let target_dir =
            std::env::temp_dir().join(format!("vertigo-tailwind-dirs-{}", std::process::id()));
        let now = build_id();
        let hours_ago =
            |hours: u64| tailwind_dir_name(now - Duration::from_secs(hours * 60 * 60).as_nanos());

        let kept = [
            hours_ago(0),
            hours_ago(23),
            "tailwind-app".to_string(),
            "tailwind_cli_cache".to_string(),
        ];
        for name in kept.iter().chain([&hours_ago(25), &hours_ago(1000)]) {
            fs::create_dir_all(target_dir.join(name))?;
            fs::write(target_dir.join(name).join("classes.html"), "flex")?;
        }

        remove_old_tailwind_dirs(&target_dir, now);

        let left = fs::read_dir(&target_dir)?.count();
        let kept_left = kept.iter().filter(|name| target_dir.join(name).exists());
        assert_eq!((kept_left.count(), left), (kept.len(), kept.len()));

        // Not there yet, in a fresh checkout
        fs::remove_dir_all(&target_dir)?;
        remove_old_tailwind_dirs(&target_dir, now);
        assert!(!target_dir.exists());
        Ok(())
    }
}
