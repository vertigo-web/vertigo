// The timers wasm sets: when an immediate comes, that a cleared one doesn't, and that a timer
// cleared leaves nothing behind.

import type { ModuleControllerType } from "../../wasm_init";
import type { ExportType } from "../../wasm_module";
import { CallbackId } from "../types";
import { Interval } from "./interval";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

/// What happened, in order: the timers that came to wasm, and marks of the test's own
const happened: Array<string> = [];

const wasm = {
    wasmCommand: (command: { TimerCall: { callback: CallbackId } }) => {
        happened.push(`timer ${command.TimerCall.callback}`);
    },
} as unknown as ModuleControllerType<ExportType>;

const timers = new Interval(() => wasm);

/// How many timers the driver keeps
const kept = () => (timers as unknown as { data: Map<CallbackId, unknown> }).data.size;

/// Until `count` things happened, for a second at most
const until = async (count: number) => {
    const end = Date.now() + 1000;
    while (happened.length < count && Date.now() < end) {
        await new Promise((resolve) => setTimeout(resolve, 1));
    }
};

async function main() {
    timers.timerSet(1, 0, 'Immediate');
    timers.timerSet(2, 0, 'Immediate');
    // What the browser runs right after a listener, before the event's default action, and
    // before the listener of the parent
    queueMicrotask(() => happened.push('microtask'));
    happened.push('end of the event');
    await until(4);
    assert(
        happened.join(', ') === 'end of the event, microtask, timer 1, timer 2',
        'immediates come after the event and its microtasks, in the order they were set',
    );

    timers.timerClear(1);
    timers.timerClear(2);
    assert(kept() === 0, 'timers cleared after they came leave nothing behind');

    happened.length = 0;
    timers.timerSet(3, 0, 'Immediate');
    timers.timerClear(3);
    timers.timerSet(4, 0, 'Immediate');
    // 3 would come before 4
    await until(1);
    assert(happened.join(', ') === 'timer 4', 'an immediate cleared before it comes doesn\'t');

    timers.timerClear(4);
    assert(kept() === 0, 'nor does it stay');
}

// The port of the immediates keeps node running
void main().then(() => (globalThis as any).process.exit(0));
