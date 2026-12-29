#!/bin/bash

# Checks that two builds of one workspace, running at the same time, don't mix up their files
# This should be run from main directory of the repository

set -e

export MAIN_TARGET_DIR="${PWD}/target"

cargo build --locked --bin vertigo
rm -rf build/overlapping-builds-test
mkdir -p build/overlapping-builds-test
cp target/debug/vertigo Cargo.lock build/overlapping-builds-test/
cd build/overlapping-builds-test
ln -s "${MAIN_TARGET_DIR}" target

# Two apps and a library they share, each with a static file and a tailwind class of its own

cat > Cargo.toml <<EOF
[workspace]
members = ["shared", "site", "panel"]
resolver = "2"
EOF

make_crate() {
    mkdir -p "$1/src"
    echo "<svg xmlns=\"http://www.w3.org/2000/svg\"><title>$1</title></svg>" > "$1/src/$1.svg"
    cat > "$1/Cargo.toml" <<EOF
[package]
name = "$1"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["$2"]

[dependencies]
vertigo = { path = "../../../crates/vertigo" }
EOF
}

make_crate shared rlib
cat > shared/src/lib.rs <<EOF
use vertigo::{DomNode, dom, include_static};

pub fn shared() -> DomNode {
    dom! { <img tw="shared-class" src={include_static!("shared.svg")} /> }
}
EOF

for app in site panel; do
    make_crate $app cdylib
    echo 'shared = { path = "../shared" }' >> $app/Cargo.toml
    cat > $app/src/lib.rs <<EOF
use vertigo::{DomNode, dom, include_static};

fn page() -> DomNode {
    dom! {
        <html>
            <head />
            <body>
                <img tw="$app-class" src={include_static!("$app.svg")} />
                {shared::shared()}
            </body>
        </html>
    }
}

#[vertigo::main]
fn app() -> DomNode {
    page()
}
EOF
done

# In place of the Tailwind CLI, which a build runs when the macros have collected everything.
# Told to, it holds the build there until another one has got as far as running cargo.

export VERTIGO_TAILWIND_VERSION="overlapping-builds-test"
tailwind_dir="target/wasm32-unknown-unknown/debug/tailwind_cli_cache/${VERTIGO_TAILWIND_VERSION}"
mkdir -p "${tailwind_dir}"
cat > "${tailwind_dir}/tailwindcss" <<'EOF'
#!/bin/sh
if [ -n "${HOLD_UNTIL_CARGO_IN}" ]; then
    touch "${HOLD_UNTIL_CARGO_IN}.awaited"
    tries=0
    until grep -q "cargo build" "${HOLD_UNTIL_CARGO_IN}" || [ $tries -ge 600 ]; do
        tries=$((tries + 1))
        sleep 0.1
    done
fi
sed 's/.*/.&{color:red}/' classes.html
EOF
chmod +x "${tailwind_dir}/tailwindcss"

build() {
    ./vertigo build "$1" --release-mode false --wasm-opt false --precompress false \
        --dest-dir "build/$1" > "$1.log" 2>&1
}

fail() {
    echo "$1"
    tail -n 40 site.log panel.log
    exit 1
}

touch panel.log
HOLD_UNTIL_CARGO_IN="${PWD}/panel.log" build site &
site_build=$!

until [ -e panel.log.awaited ]; do
    kill -0 $site_build 2> /dev/null || fail "The build of site ended before it ran tailwind"
    sleep 0.1
done

build panel || fail "The build of panel failed"
wait $site_build || fail "The build of site failed"

# What a build has to have: the files and classes of its app and of the library

check() {
    for name in "$1" shared; do
        ls "build/$1/$name".*.svg > /dev/null || fail "$1 lacks $name.svg"
        grep -qaF ".$name-class{color:red}" "build/$1/$1".*.wasm || fail "$1 lacks $name-class"
    done
    if ls "build/$1/$2".*.svg 2> /dev/null; then fail "$1 has $2.svg"; fi
    if grep -qaF ".$2-class{" "build/$1/$1".*.wasm; then fail "$1 has $2-class"; fi
}

check site panel
check panel site

rm -r "${tailwind_dir}"
cd ../..
rm -r build/overlapping-builds-test

echo "Builds overlapping OK"
