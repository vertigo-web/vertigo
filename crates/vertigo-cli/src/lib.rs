#![doc = include_str!("../README.md")]

use clap::{Parser, Subcommand};
use std::process::exit;

pub mod build;
mod commons;
pub mod new;
pub mod serve;
pub mod watch;

pub use build::BuildOpts;
pub use commons::ErrorCode;
pub use commons::models::CommonOpts;
pub use new::NewOpts;
pub use serve::ServeOpts;
pub use watch::WatchOpts;

// For bundling with custom back-end
pub use serve::{vertigo_files, vertigo_install};

use commons::logging::setup_logging;

#[derive(Parser)]
#[command(author, version, about, long_about = None)]
#[command(propagate_version = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    New(NewOpts),
    Build {
        #[command(flatten)]
        opts: BuildOpts,
        /// Whether to save the build's wasm, `wasm_run.js` and other text files compressed with
        /// brotli at its highest level next to them (`name.ext.br`), for `serve --precompress`
        /// (`MountConfigBuilder::precompress`) to take at startup instead of compressing them then
        ///
        /// (default: true)
        #[arg(long)]
        precompress: Option<bool>,
    },
    Serve(ServeOpts),
    Watch(WatchOpts),
}

#[tokio::main]
pub async fn main() -> Result<(), i32> {
    let cli = Cli::parse();

    setup_logging(&cli.command);

    let ret = match cli.command {
        Command::Build {
            mut opts,
            precompress,
        } => {
            opts.inner.precompress = precompress;
            build::run(opts)
        }
        Command::New(opts) => new::run(opts),
        Command::Serve(opts) => serve::run(opts, None).await,
        Command::Watch(opts) => watch::run(opts).await,
    };

    // Tokio doesn't propagate error codes to shell, so do it manually
    if let Err(err) = ret {
        exit(err as i32);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// What clap checks in a debug build only, f. ex. an option defined twice
    #[test]
    fn test_options_are_consistent() {
        Cli::command().debug_assert();
    }

    /// In `build` it's about the build, in `watch` about the server, as in `serve`
    #[test]
    fn test_precompress_of_each_command() -> Result<(), clap::Error> {
        let parse = |args: &str| {
            Cli::try_parse_from(["vertigo"].into_iter().chain(args.split(' '))).map(|c| c.command)
        };

        assert!(matches!(
            parse("build --precompress false my_app")?,
            Command::Build { opts, precompress: Some(false) }
                if opts.inner.package_name.as_deref() == Some("my_app")
        ));
        assert!(matches!(
            parse("serve --precompress")?,
            Command::Serve(opts) if opts.inner.precompress
        ));
        assert!(matches!(
            parse("watch --precompress my_app")?,
            Command::Watch(opts) if opts.serve.precompress
                && opts.build.precompress.is_none()
                && opts.build.package_name.as_deref() == Some("my_app")
        ));
        Ok(())
    }
}
