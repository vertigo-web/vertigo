import { CallbackId } from "../types";
import { ModuleControllerType } from "../../wasm_init";
import { ExportType } from "../../wasm_module";

type TimerResourceId = ReturnType<typeof setTimeout>;

export type TimerKind = 'Interval' | 'Timeout' | 'Immediate';

type TimerId =
    | {
        kind: 'Interval' | 'Timeout',
        timerId: TimerResourceId,
    }
    | {
        kind: 'Immediate',
    };

export class Interval {
    private readonly getWasm: () => ModuleControllerType<ExportType>;
    private readonly data: Map<CallbackId, TimerId>;
    /// Where an `Immediate` goes, as a message the page sends itself. The browser takes it up as
    /// soon as it is done with what it does now - an event, with its default action - as it would
    /// a timeout of 0, but also in a background tab, where it runs a timeout a second or more late.
    /// Each in a task of its own, so between two the page takes input and draws.
    private readonly immediates: MessagePort;

    constructor(getWasm: () => ModuleControllerType<ExportType>) {
        this.getWasm = getWasm;
        this.data = new Map();

        const channel = new MessageChannel();
        channel.port1.onmessage = (event: MessageEvent<CallbackId>) => {
            // One cleared before it comes doesn't
            if (this.data.has(event.data)) {
                this.timerCall(event.data);
            }
        };
        this.immediates = channel.port2;
    }

    private timerCall = (callback: CallbackId) => {
        this.getWasm().wasmCommand({
            'TimerCall': {
                callback,
            },
        });
    }

    timerSet = (callback: CallbackId, duration: number, kind: TimerKind) => {
        const call = () => {
            this.timerCall(callback);
        };

        switch (kind) {
            case 'Interval': {
                this.data.set(callback, {
                    kind,
                    timerId: setInterval(call, duration),
                });
                break;
            }
            case 'Timeout': {
                this.data.set(callback, {
                    kind,
                    timerId: setTimeout(call, duration),
                });
                break;
            }
            case 'Immediate': {
                this.data.set(callback, {
                    kind,
                });
                this.immediates.postMessage(callback);
                break;
            }
        }
    }

    timerClear = (callback: CallbackId) => {
        const timerResource = this.data.get(callback);

        if (timerResource === undefined) {
            throw Error('panic');
        }

        // or each timer ever set would stay here
        this.data.delete(callback);

        switch (timerResource.kind) {
            case 'Interval': {
                clearInterval(timerResource.timerId);
                break;
            }
            case 'Timeout': {
                clearTimeout(timerResource.timerId);
                break;
            }
            case 'Immediate': {
                // Its message finds it gone
                break;
            }
        }
    }
}
