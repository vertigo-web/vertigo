#!/bin/bash

# Checks all templates are working
# This should be run from main directory of the repository

set -xe

export MAIN_TARGET_DIR="${PWD}/target"

cargo build --locked --bin vertigo
mkdir -p build/vertigo-cli-test
cp target/debug/vertigo build/vertigo-cli-test/
cd build/vertigo-cli-test

echo "*** Testing agent files***"

./vertigo new agents_app
test -f agents_app/AGENTS.md
test -f agents_app/CLAUDE.md
./vertigo new no_agents_app --no-agent-files
test ! -e no_agents_app/AGENTS.md
test ! -e no_agents_app/CLAUDE.md
test -f no_agents_app/src/lib.rs
rm -r agents_app no_agents_app

echo "*** Testing existing directories***"

mkdir existing_app this_app
echo "mine" > existing_app/README.md
# With the slash a shell completes it with
./vertigo new existing_app/
grep 'name = "existing_app"' existing_app/Cargo.toml
grep "mine" existing_app/README.md
# The project's files are there now, and none gets overwritten
if ./vertigo new existing_app; then exit 1; fi
(cd this_app && ../vertigo new . && grep 'name = "this_app"' Cargo.toml)
rm -r existing_app this_app

echo "*** Testing frontend template***"

./vertigo new frontend_app --template frontend
cd frontend_app
# Use local version of vertigo
sed -i.bak "s/vertigo = .*/vertigo = { path = \"..\/..\/..\/crates\/vertigo\" }/" Cargo.toml
# Intercept workspace detection (fullstack template already got it)
echo "[workspace]" >> Cargo.toml
ln -s "${MAIN_TARGET_DIR}" target
../vertigo build --release-mode false --wasm-opt true
du -sh build/*
cd ..

echo "*** Testing fullstack template***"

./vertigo new fullstack_app --template fullstack
cd fullstack_app
sed -i.bak "s/vertigo = .*/vertigo = { path = \"..\/..\/..\/..\/crates\/vertigo\" }/" frontend/Cargo.toml
sed -i.bak "s/vertigo = .*/vertigo = { path = \"..\/..\/..\/..\/crates\/vertigo\" }/" backend/Cargo.toml
sed -i.bak "s/vertigo-cli = .*/vertigo-cli = { path = \"..\/..\/..\/..\/crates\/vertigo-cli\" }/" backend/Cargo.toml

ln -s "${MAIN_TARGET_DIR}" target
../vertigo build --release-mode false --wasm-opt true
cargo check --locked
du -sh build/*
cd ..

cd ..
rm -r vertigo-cli-test
cd ..
