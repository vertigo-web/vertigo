// Whom the browser tells of a new address: the listeners there were when it came, but for the ones
// that an earlier of them has taken off since.

import type { ModuleControllerType } from "../../wasm_init";
import type { ExportType } from "../../wasm_module";
import { CallbackId } from "../types";
import { BrowserLocation } from "./browserLocation";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

/// What the browser runs after Back
let back = () => {};
(globalThis as any).window = {
    addEventListener: (_event: string, listener: () => void) => { back = listener; },
};

let address = '/start';

/// The listeners wasm was told to tell, with the address, since the last `takeTold`
let told: Array<string> = [];
const takeTold = () => {
    const taken = told.join(', ');
    told = [];
    return taken;
};

/// What the app does once listener 1 tells it of the address
let react = () => {};

const wasm = {
    wasmCommand: (command: { LocationCall: { callback: CallbackId, value: string } }) => {
        const { callback, value } = command.LocationCall;
        told.push(`${callback} ${value}`);
        if (callback === 1) {
            react();
        }
    },
} as unknown as ModuleControllerType<ExportType>;

const set = (value: string, trigger: () => void) => { address = value; trigger(); };
const browser = new BrowserLocation(() => wasm, 'popstate', () => address, set, set);

// The router of the app and the one of a page
browser.add(1);
browser.add(2);

browser.push('/users/1');
assert(takeTold() === '1 /users/1, 2 /users/1', 'all hear of a new address, in the order they were added');

browser.push('/users/1');
assert(takeTold() === '', 'none does of the address there is already');

// The address leads to another page, with a router of its own
react = () => { browser.remove(2); browser.add(3); };
browser.push('/orders/1');
assert(
    takeTold() === '1 /orders/1',
    'the router of the page replaced is gone, and that of the new one has read the address itself',
);

react = () => {};
browser.replace('/orders/2');
assert(takeTold() === '1 /orders/2, 3 /orders/2', 'the new page hears of the next address');

react = () => { browser.remove(3); };
address = '/orders/1';
back();
assert(takeTold() === '1 /orders/1', 'the same with an address Back leads to');
