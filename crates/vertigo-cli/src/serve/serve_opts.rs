use std::path::PathBuf;

use clap::Args;

use crate::commons::models::CommonOpts;
use crate::commons::parse_key_val;

#[derive(Args, Clone, Debug)]
pub struct ServeOpts {
    #[clap(flatten)]
    pub inner: ServeOptsInner,
    #[clap(flatten)]
    pub common: CommonOpts,
}

#[derive(Args, Clone, Debug)]
pub struct ServeOptsInner {
    #[arg(long, default_value_t = {"127.0.0.1".into()})]
    pub host: String,
    #[arg(long, default_value_t = {4444})]
    pub port: u16,

    /// sets up proxy: `--proxy /path=http://domain.com/path`
    ///
    /// Websockets under the path go through as well.
    #[arg(long, value_parser = parse_key_val::<String, String>)]
    pub proxy: Vec<(String, String)>,

    /// Define a mount point for the app in public url.
    ///
    /// (For example an nginx's location in which proxy_pass to the app was defined)
    #[arg(long, default_value_t = {"/".to_string()})]
    pub mount_point: String,

    /// Setting the parameters `--env api=http://domain.com/api --env api2=http://domain.com/api2`
    #[arg(long, value_parser = parse_key_val::<String, String>)]
    pub env: Vec<(String, String)>,

    /// Whether to start downloading and compiling WASM while the page loads, instead of after
    /// (at low priority, so images and styles take precedence)
    #[arg(long, default_value_t = {false})]
    pub wasm_preload: bool,

    /// Disable hydration on page load (will re-create DOM instead of claiming existing nodes from SSR)
    #[arg(long, default_value_t = {false})]
    pub disable_hydration: bool,

    /// Origin for resolving relative fetch URLs during SSR: `--ssr-fetch-base http://127.0.0.1:8080`
    ///
    /// (default: this server's address)
    #[arg(long)]
    pub ssr_fetch_base: Option<String>,

    /// A cookie the app may read during SSR too, f. ex. the language the user picked:
    /// `--ssr-cookie lang --ssr-cookie theme`
    ///
    /// (only one the browser shows the app too, not `HttpOnly`: the server would render what the
    /// browser can't; the log warns of another the app reads)
    #[arg(long)]
    pub ssr_cookie: Vec<String>,

    /// A cookie that goes out with the SSR fetches to this server's own origin, f. ex. the session:
    /// `--ssr-fetch-cookie session`
    ///
    /// (default: all of them. Once one is named the others stay behind, and a visitor with only
    /// those is rendered as a guest, which a cache on the way may keep)
    #[arg(long)]
    pub ssr_fetch_cookie: Vec<String>,

    /// Indent the server-rendered HTML, to read it in the page source
    ///
    /// (the indentation is whitespace between elements: until the app starts, it shows as gaps
    /// between inline ones, which hydration then takes out)
    #[arg(long, default_value_t = {false})]
    pub pretty_html: bool,

    /// Disable gzip/brotli/zstd compression of served responses
    ///
    /// (useful behind a proxy or CDN that already compresses)
    #[arg(long, default_value_t = {false})]
    pub disable_compression: bool,

    /// Compress the wasm, `wasm_run.js` and other text files of the build with brotli at its
    /// highest level once, at startup, for the browsers that accept brotli
    ///
    /// (about a quarter smaller than compressing each response, for about a second of startup
    /// per megabyte - none for the files `vertigo build` saved compressed next to them)
    #[arg(long, default_value_t = {false})]
    pub precompress: bool,

    /// Only for a program calling [`run`](super::run), no option of the command: see
    /// [`MountConfigBuilder::compiled_wasm`](super::MountConfigBuilder::compiled_wasm)
    #[arg(skip)]
    pub compiled_wasm: Option<PathBuf>,

    /// Number of threads to use for processing requests
    ///
    /// (default: number of CPU cores, 2 for watch mode)
    #[arg(long)]
    pub threads: Option<usize>,
}
