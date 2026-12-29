# vertigo-cli

A packaging tool and server for vertigo library

[![crates.io](https://img.shields.io/crates/v/vertigo-cli)](https://crates.io/crates/vertigo-cli)
[![Documentation](https://docs.rs/vertigo-cli/badge.svg)](https://docs.rs/vertigo-cli)
![MIT or Apache 2.0 licensed](https://img.shields.io/crates/l/vertigo-cli.svg)
[![Dependency Status](https://deps.rs/crate/vertigo-cli/0.3.1/status.svg)](https://deps.rs/crate/vertigo-cli/0.3.1s)
[![downloads](https://img.shields.io/crates/d/vertigo-cli.svg)](https://crates.io/crates/vertigo-cli)

This package provides `vertigo` binary that allows to _create_, _build_, _serve_ and _watch_ vertigo-based projects.

Packaging steps performed during _build_ command:

1. Runs cargo build, for a release with the paths of your machine mapped out of the wasm
   (`--remap-path-prefix`)
2. Gathers artifacts produced during the build and by `vertigo` / `vertigo-macro` libraries:
    - `index.html`
    - `wasm_run.js` and the chunks it imports
    - `your_project.wasm`
    - _included static files_
3. Optimizes your .wasm file using `wasm-opt`
4. Adds hashes to filenames[^hashes] (to bypass browser's cache)
5. Places everything in the `build` dictionary
6. Saves the text files (the wasm, `wasm_run.js`, styles…) compressed with brotli next to them
   (`name.ext.br`), for `vertigo serve --precompress` to start at once (`--precompress false`
   skips it)

## Installation

```sh
cargo install --force vertigo-cli
```

## Example usage (pure frontend)

### Generate new project

```sh
vertigo new my_blog
```

The project comes with an `AGENTS.md` and a `CLAUDE.md` for coding agents. Add
`--no-agent-files` to leave them out.

The directory may exist already, f. ex. a repository you have just cloned, and `vertigo new .`
makes the project in the current one. No file there gets overwritten: if one is in the way,
nothing is written and the error names it. An existing `.gitignore` gets the lines it lacks.

### Build the project

```sh
cd my_blog
vertigo build
```

### Serve project

```sh
vertigo serve --host 0.0.0.0 --port 8000
```

### Watch project

```sh
vertigo watch
```

[^hashes]: Except hashes for included static files - these are computed by vertigo-macro library

## Mounting in actix (fullstack)

Vertigo-cli provides a simple way to mount vertigo app in actix-web.
To see an example generate a fullstack project:

```sh
vertigo new --template fullstack my_blog
```

And run the backend with [just](https://just.systems) (builds frontend automatically as
a dependency):

```sh
cd my_blog
just run-be
```

`just` alone lists the project's other recipes.

## Error codes returned from `vertigo-cli` commands

`1` Cant Open Workspace

`2` Cant Parse Workspace

`3` Cant Find Cdylib Member

`4` Package Name Not Found

`5` Build Failed

`6` Build Prerequisites Failed

`7` Watcher Error

`8` Cant Add Watch Dir

`9` Other Process Already Running

`10` Cant Read Wasm Run From Statics

`11` Cant Read Static File

`12` Cant Write Or Remove File

`13` Cant Spawn Child Process

`14` Couldn't Wait For Child Process

`15` *...removed...*

`16` Watch Pipe Broken

`17` New Project Dir Not Empty (it has some of the project's files already)

`18` New Project Can't Create Dir

`19` New Project Can't Unpack Stub

`20` New Project Can't Create Cargo Toml

`21` New Project Can't Write To Cargo Toml

`22` Serve Can't Find Http Base Path

`23` Serve Can't Read Index File

`24` Serve Can't Open Port

`25` Serve Wasm Read Failed

`26` Serve Wasm Compile Failed

`27` Serve Wasm Instance Failed
