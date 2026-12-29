use clap::Args;
use derive_more::Display;
use include_dir::{Dir, File, include_dir};
use std::{
    fs,
    io::{self, Write},
    path::{self, Path, PathBuf},
};

use crate::commons::ErrorCode;

#[derive(clap::ValueEnum, Clone, Default, Display)]
pub enum Template {
    #[display("fullstack")]
    Fullstack,
    #[display("frontend")]
    #[default]
    Frontend,
}

impl Template {
    pub fn get_dir(&self) -> Dir<'_> {
        match self {
            Template::Fullstack => include_dir!("$CARGO_MANIFEST_DIR/src/new/fs_template"),
            Template::Frontend => include_dir!("$CARGO_MANIFEST_DIR/src/new/fe_template"),
        }
    }
}

/// Notes for coding agents, at the root of every template.
const AGENT_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

const CARGO_TOML: &str = "Cargo.toml";
const GITIGNORE: &str = ".gitignore";

#[derive(Args)]
pub struct NewOpts {
    /// Name of the project and of its directory, which may have files already (`.` for the
    /// current one)
    pub project_name: String,
    #[arg(short, long, default_value_t = {Template::default()})]
    pub template: Template,
    #[arg(long, default_value_t = {"./".to_string()})]
    pub dest_dir: String,
    /// Leave out AGENTS.md and CLAUDE.md, the notes for coding agents
    #[arg(long)]
    pub no_agent_files: bool,
}

pub fn run(opts: NewOpts) -> Result<(), ErrorCode> {
    let target_path = Path::new(&opts.dest_dir).join(&opts.project_name);

    let Some(package_name) = package_name(&target_path) else {
        log::error!(
            "Can't name the project after its directory ({})",
            target_path.display()
        );
        return Err(ErrorCode::NewProjectCantCreateCargoToml);
    };

    log::info!("Creating {package_name}");

    let template = opts.template.get_dir();
    let files = project_files(&template, &package_name, opts.no_agent_files);

    // The directory may have files already, f. ex. of a repository just cloned. All is checked
    // before the first file is written, so as not to leave half a project there.
    check_none_is_there(&target_path, &files)?;
    write_files(&target_path, &files)
}

/// The project is named after its directory: `my_app` also for `my_app/`, as a shell completes
/// it, and for `.` in `my_app`. `None` for `..` and `/`.
fn package_name(target_path: &Path) -> Option<String> {
    let path = path::absolute(target_path).ok()?;
    Some(path.file_name()?.to_string_lossy().into_owned())
}

/// A file of the new project, its path relative to the project's directory.
struct ProjectFile {
    path: PathBuf,
    contents: Vec<u8>,
}

/// The files of `template` as the project `package_name` has them.
///
/// Every `Cargo.toml_` (cargo packaging does not permit adding second Cargo.toml file) becomes
/// `Cargo.toml`, with "my_app" replaced with `package_name` and "my-app" with its kebab-case form
/// (cargo wants binary names in kebab-case).
fn project_files(template: &Dir, package_name: &str, no_agent_files: bool) -> Vec<ProjectFile> {
    let kebab_name = package_name.replace('_', "-");

    files_of(template)
        .into_iter()
        .filter(|file| !(no_agent_files && is_agent_file(file.path())))
        .map(|file| {
            if !file.path().ends_with("Cargo.toml_") {
                return ProjectFile {
                    path: file.path().to_path_buf(),
                    contents: file.contents().to_vec(),
                };
            }

            let contents = String::from_utf8_lossy(file.contents())
                .replace("my_app", package_name)
                .replace("my-app", &kebab_name);
            ProjectFile {
                path: file.path().with_file_name(CARGO_TOML),
                contents: contents.into_bytes(),
            }
        })
        .collect()
}

/// All the files of `dir`, also those of its subdirectories.
fn files_of<'a>(dir: &Dir<'a>) -> Vec<&'a File<'a>> {
    dir.files().chain(dir.dirs().flat_map(files_of)).collect()
}

fn is_agent_file(path: &Path) -> bool {
    AGENT_FILES.iter().any(|name| path == Path::new(name))
}

/// Refuse when one of `files` is in `target_path` already: none gets overwritten. A `.gitignore`
/// may be there, see [`write_file`].
fn check_none_is_there(target_path: &Path, files: &[ProjectFile]) -> Result<(), ErrorCode> {
    let there = files
        .iter()
        .map(|file| file.path.as_path())
        .filter(|path| !path.ends_with(GITIGNORE))
        .filter(|path| fs::symlink_metadata(target_path.join(path)).is_ok())
        .collect::<Vec<_>>();

    if there.is_empty() {
        return Ok(());
    }

    let hint = if there.iter().all(|path| is_agent_file(path)) {
        ". Add --no-agent-files to keep yours"
    } else {
        ""
    };
    let there = there
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>();
    log::error!(
        "Nothing written, as destination dir ({}) already has {}{hint}",
        target_path.display(),
        there.join(", ")
    );
    Err(ErrorCode::NewProjectDirNotEmpty)
}

fn write_files(target_path: &Path, files: &[ProjectFile]) -> Result<(), ErrorCode> {
    // The directories first: a file in the place of one stops it before any file is written
    for file in files {
        let path = target_path.join(&file.path);
        if let Some(dir) = path.parent()
            && let Err(err) = fs::create_dir_all(dir)
        {
            log::error!("Can't create directory {}: {err}", dir.display());
            return Err(ErrorCode::NewProjectCantCreateDir);
        }
    }

    for file in files {
        let path = target_path.join(&file.path);
        if let Err(err) = write_file(&path, &file.contents) {
            log::error!("Can't write {}: {err}", path.display());
            return Err(if path.ends_with(CARGO_TOML) {
                ErrorCode::NewProjectCantWriteToCargoToml
            } else {
                ErrorCode::NewProjectCantUnpackStub
            });
        }
    }

    Ok(())
}

/// Write a file that isn't there yet. Only a `.gitignore` may be, and gets the lines it lacks.
fn write_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    if path.ends_with(GITIGNORE) && path.exists() {
        return extend_gitignore(path, &String::from_utf8_lossy(contents));
    }

    // Fails when the file is there after all
    fs::File::create_new(path)?.write_all(contents)
}

/// Add to the `.gitignore` at `path` those of the `wanted` lines it lacks.
fn extend_gitignore(path: &Path, wanted: &str) -> io::Result<()> {
    let present = fs::read(path)?;
    let present = String::from_utf8_lossy(&present);

    let missing = wanted
        .lines()
        .filter(|line| !present.lines().any(|present| present.trim() == *line))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }

    log::info!("Adding to {}: {}", path.display(), missing.join(", "));

    let mut file = fs::OpenOptions::new().append(true).open(path)?;
    if !present.is_empty() && !present.ends_with('\n') {
        writeln!(file)?;
    }
    writeln!(file, "{}", missing.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::{
        env, fs, io,
        path::{Path, PathBuf},
        process,
    };

    use super::{AGENT_FILES, NewOpts, Template, package_name, run};
    use crate::commons::ErrorCode;

    #[test]
    fn every_template_has_the_agent_files_at_its_root() {
        for template in [Template::Frontend, Template::Fullstack] {
            for name in AGENT_FILES {
                assert!(
                    template.get_dir().get_file(name).is_some(),
                    "{template} template has no {name}, which --no-agent-files leaves out"
                );
            }
        }
    }

    /// `just` alone runs the first recipe, and lists a recipe with the comment right above it.
    #[test]
    fn just_alone_lists_the_recipes_with_descriptions() {
        let template = Template::Fullstack.get_dir();
        let Some(justfile) = template
            .get_file("justfile")
            .and_then(|file| file.contents_utf8())
        else {
            panic!("the fullstack template should have a justfile");
        };

        let mut recipes = vec![];
        let mut line_above = "";
        for line in justfile.lines() {
            if let Some((recipe, _)) = line.split_once(':')
                && !line.starts_with(['#', ' '])
            {
                assert!(line_above.starts_with("# "), "{recipe} has no description");
                recipes.push(recipe);
            }
            line_above = line;
        }

        assert_eq!(recipes.first(), Some(&"default"));
        assert!(justfile.contains("default:\n    @just --list\n"));
    }

    /// A directory with `files` in it.
    fn dir_with(name: &str, files: &[(&str, &str)]) -> io::Result<PathBuf> {
        let dir = env::temp_dir().join(format!("vertigo-new-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (path, contents) in files {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, contents)?;
        }
        Ok(dir)
    }

    fn new_in(dir: &Path, no_agent_files: bool) -> Result<(), ErrorCode> {
        run(NewOpts {
            project_name: dir.to_string_lossy().into_owned(),
            template: Template::Frontend,
            dest_dir: "./".to_string(),
            no_agent_files,
        })
    }

    #[test]
    fn a_project_goes_into_a_directory_with_files() -> io::Result<()> {
        let dir = dir_with(
            "cloned",
            &[
                (".git/HEAD", "ref: refs/heads/master"),
                (".gitignore", ".env\n/target"),
                ("README.md", "mine"),
                ("other/Cargo.toml_", "my_app"),
            ],
        )?;

        assert!(new_in(&dir, false).is_ok());

        let read = |path: &str| fs::read_to_string(dir.join(path));
        assert!(read("Cargo.toml")?.contains("name = \"vertigo-new-cloned-"));
        assert!(read("src/lib.rs")?.contains("#[main]"));
        assert!(!dir.join("Cargo.toml_").exists());
        // What was there stays, `.gitignore` with the line it lacked
        assert_eq!(read(".gitignore")?, ".env\n/target\n/build\n");
        assert_eq!(read("README.md")?, "mine");
        assert_eq!(read("other/Cargo.toml_")?, "my_app");

        fs::remove_dir_all(&dir)
    }

    #[test]
    fn a_file_in_the_way_is_kept_and_nothing_is_written() -> io::Result<()> {
        for taken in ["Cargo.toml", "src/lib.rs"] {
            let dir = dir_with("taken", &[(taken, "mine"), (".gitignore", ".env\n")])?;

            assert!(
                matches!(new_in(&dir, false), Err(ErrorCode::NewProjectDirNotEmpty)),
                "{taken}"
            );

            assert_eq!(fs::read_to_string(dir.join(taken))?, "mine");
            assert_eq!(fs::read_to_string(dir.join(".gitignore"))?, ".env\n");
            for path in ["AGENTS.md", "Cargo.toml", "src/lib.rs"] {
                assert_eq!(dir.join(path).exists(), path == taken, "{path}");
            }

            fs::remove_dir_all(&dir)?;
        }
        Ok(())
    }

    #[test]
    fn a_file_in_the_place_of_a_directory_stops_it_before_any_is_written() -> io::Result<()> {
        let dir = dir_with("src-file", &[("src", "mine")])?;

        assert!(matches!(
            new_in(&dir, false),
            Err(ErrorCode::NewProjectCantCreateDir)
        ));

        assert_eq!(fs::read_to_string(dir.join("src"))?, "mine");
        assert_eq!(fs::read_dir(&dir)?.count(), 1);

        fs::remove_dir_all(&dir)
    }

    #[test]
    fn no_agent_files_keeps_those_already_there() -> io::Result<()> {
        let dir = dir_with("agents", &[("CLAUDE.md", "mine")])?;

        assert!(matches!(
            new_in(&dir, false),
            Err(ErrorCode::NewProjectDirNotEmpty)
        ));
        assert!(new_in(&dir, true).is_ok());

        assert_eq!(fs::read_to_string(dir.join("CLAUDE.md"))?, "mine");
        assert!(!dir.join("AGENTS.md").exists());
        assert!(dir.join("Cargo.toml").exists());

        fs::remove_dir_all(&dir)
    }

    #[test]
    fn a_project_is_named_after_its_directory() {
        // Where cargo runs the tests
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));

        for (path, name) in [
            ("./my_app", Some("my_app")),
            ("./my_app/", Some("my_app")),
            ("apps/my_app", Some("my_app")),
            ("./.", here.file_name().and_then(|name| name.to_str())),
            ("./..", None),
        ] {
            assert_eq!(package_name(Path::new(path)).as_deref(), name, "{path}");
        }
    }
}
