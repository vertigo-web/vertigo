// Builds the JS tests of rollup.test.config.mjs and runs each file in node.
//
// A file whose checks all pass prints nothing: the run ends with one line counting them. One that
// fails prints all it printed, its `PASS:` lines too, as they tell how far it got, and the other
// files still run. The warnings of the build are printed, the files it created not.
//
// `npm run test -- --verbose` prints the output of every file. It is also kept, in
// `build/<name>.test.log`.
import { closeSync, openSync, readdirSync, readFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { rollup } from 'rollup';
import { loadConfigFile } from 'rollup/loadConfigFile';

const verbose = process.argv.includes('--verbose');

// A test still waiting for a timer or a port when it's done keeps node running: it fails
// instead of holding up the run.
const TIMEOUT_MS = 60_000;

const { options, warnings } = await loadConfigFile(resolve('rollup.test.config.mjs'));

// A test missing from the config would never run, and nothing would tell
const SRC = 'crates/vertigo/src/driver_module/src_js';
const built = new Set(options.flatMap((input) => [input.input].flat()).map((path) => resolve(path)));
const leftOut = readdirSync(SRC, { recursive: true })
    .filter((name) => name.endsWith('.test.ts'))
    .map((name) => `${SRC}/${name}`)
    .filter((path) => !built.has(resolve(path)));

if (leftOut.length > 0) {
    for (const path of leftOut) {
        console.error(`ERROR: ${path} isn't in rollup.test.config.mjs, so it doesn't run`);
    }
    process.exit(1);
}

try {
    for (const input of options) {
        const bundle = await rollup(input);
        await Promise.all(input.output.map((output) => bundle.write(output)));
        await bundle.close();
    }
} catch (err) {
    warnings.flush();
    console.error(`ERROR: building the JS tests failed: ${err.message}`);
    if (err.frame) {
        console.error(err.frame);
    }
    process.exit(1);
}

warnings.flush();

const files = options.flatMap((input) => input.output.map((output) => output.file));
const failed = [];
let checks = 0;

for (const file of files) {
    const name = basename(file);

    // One file for both streams, so that what a test printed and its errors stay in order
    const log = file.replace(/\.js$/, '.log');
    const fd = openSync(log, 'w');
    const run = spawnSync(process.execPath, [file], {
        stdio: ['ignore', fd, fd],
        timeout: TIMEOUT_MS,
    });
    closeSync(fd);

    const output = readFileSync(log, 'utf8');
    checks += output.match(/^PASS: /gm)?.length ?? 0;
    const passed = run.status === 0;

    if (verbose || !passed) {
        console.log(`\n=== ${name} ===`);
        process.stdout.write(output);
    }

    if (!passed) {
        const why = run.error?.code === 'ETIMEDOUT'
            ? `still running after ${TIMEOUT_MS / 1000} s`
            : run.signal
                ? `killed by ${run.signal}`
                : `exit code ${run.status}`;
        console.log(`FAIL: ${name}, ${why}`);
        failed.push(name);
    }
}

if (failed.length > 0) {
    console.log(`\nERROR: ${failed.length} of ${files.length} JS test files failed: ${failed.join(', ')}`);
    process.exit(1);
}

console.log(`OK: ${files.length} JS test files, ${checks} checks passed`);
