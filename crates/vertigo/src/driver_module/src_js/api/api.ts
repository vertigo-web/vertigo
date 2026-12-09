import { DriverWebsocket } from "./websocket/websocket";
import { assertNever } from "../assert_never";
import { JsJsonType } from "../jsjson";
import { ModuleControllerType } from "../wasm_init";
import { ExportType } from "../wasm_module";
import { fetchCacheGet } from "./command/fetchCacheGet";
import { fetchExec, FetchRequestType } from "./command/fetchExec";
import { BrowserFiles } from "./command/files";
import { CallbackId } from "./types";
import { Interval } from "./command/interval";
import type { TimerKind } from "./command/interval";
import { AnimationFrames } from "./command/animationFrames";
import { AppLocation } from './location/AppLocation';
import { Cookies } from "./command/cookies";
import { LocalStorage } from "./command/localStorage";
import { FocusReturns } from "./command/focusReturn";
import { getRandom } from "./command/getRandom";
import { languages } from "./command/languages";
import { DriverDom } from "./command/dom/dom";
import { LazyAudio } from "./command/audio_lazy";
import type { AudioOp } from "./command/audio";
import { LazyImages } from "./command/image_lazy";
import type { ImageOp } from "./command/image";
import { scrollToFragmentOnRender } from "./command/dom/injects";
import { Metadata } from "./metadata";

type JsApiCommandType =
    | { Root: { name: string } }
    | { RootElement: { dom_id: number } }
    | { Get: { property: string } }
    | { Set: { property: string, value: JsJsonType } }
    | { Call: { method: string, args: JsJsonType[] } };

type ExecType
    = 'FetchCacheGet'
    | 'IsBrowser'
    | 'GetDateNow'
    | 'TimezoneOffset'
    | 'Languages'
    | 'HistoryBack'
    | 'AnimationFrameStart'
    | 'AnimationFrameStop'
    | {
        FetchExec: {
            callback: CallbackId,
            request: FetchRequestType,
            progress: CallbackId | null,
            idle_timeout: number | null,
        }
    }
    | {
        FilesOf: {
            dom_id: number,
        }
    }
    | {
        FileRelease: {
            id: number,
        }
    }
    | {
        WebsocketRegister: {
            callback: CallbackId,
            host: string,
            connect_timeout: number,
        }
    }
    | {
        WebsocketSendMessage: {
            callback: CallbackId,
            message: JsJsonType,
        }
    }
    | {
        WebsocketUnregister: {
            callback: CallbackId,
        }
    }
    | {
        TimerSet: {
            callback: CallbackId,
            duration: number,
            kind: TimerKind,
        }
    }
    | {
        TimerClear: {
            callback: CallbackId,
        }
    }
    | {
        LocationGet: {
            target: 'Hash' | 'History',
        }
    }
    | {
        LocationCallback: {
            callback: CallbackId,
            mode: 'Add' | 'Remove',
            target: 'Hash' | 'History'
        }
    }
    | {
        LocationSet: {
            mode: 'Push' | 'Replace',
            target: 'Hash' | 'History'
            value: string
        }
    }
    | {
        CookieSet: {
            name: string,
            value: string,
            expires_in: number,
        }
    }
    | {
        CookieGet: {
            name: string,
        }
    }
    | {
        CookieJsonSet: {
            name: string,
            value: JsJsonType,
            expires_in: number,
        }
    }
    | {
        CookieJsonGet: {
            name: string,
        }
    }
    | {
        LocalStorageGet: {
            name: string,
        }
    }
    | {
        LocalStorageSet: {
            name: string,
            value: string,
        }
    }
    | {
        LocalStorageRemove: {
            name: string,
        }
    }
    | {
        GetEnv: {
            name: string
        }
    }
    | {
        Log: {
            arg2: string, //"color: white; padding: 0 3px; background: green;",
            arg3: string, //"font-weight: bold; color: inherit",
            arg4: string, //"background: inherit; color: inherit",
            kind: 'Debug' | 'Info' | 'Log' | 'Warn' | 'Error',
            message: string, //"%cINFO%c crates/vertigo/src/driver_module/api/api_fetch_cache.rs:26%c FetchCache ready"
        }
    }
    | {
        GetRandom: {
            min: number,
            max: number,
        }
    }
    | {
        ImagePreload: {
            url: string,
            callback: CallbackId | null,
        }
    }
    | {
        PointerLock: {
            dom_id: number | null,
        }
    }
    | {
        Fullscreen: {
            dom_id: number | null,
        }
    }
    | {
        FocusRemember: {
            id: number,
        }
    }
    | {
        FocusReturn: {
            id: number,
        }
    }
    | {
        Audio: {
            op: AudioOp,
        }
    }
    | {
        Image: {
            op: ImageOp,
        }
    }
    | {
        JsApiCall: {
            commands: Array<JsApiCommandType>
        }
    };

// The union of `ExecType`'s object variants as [key, payload] pairs, so that switching on the
// key narrows the payload.
type EntryOf<T> = T extends object ? { [K in keyof T]-?: [K, T[K]] }[keyof T] : never;
type ExecEntry = EntryOf<Extract<ExecType, object>>;

// `console.debug`/`info`/`log`/`warn`/`error`, keyed by the Rust `ConsoleLogLevel` variant.
// Those five spellings are fixed by the wire format.
//
// Method *names*, not captured functions, and that is deliberate,
// because app can install its own console.error recorder
const CONSOLE_METHOD = {
    Debug: 'debug',
    Info: 'info',
    Log: 'log',
    Warn: 'warn',
    Error: 'error',
} as const;

export class Api {
    public readonly dom: DriverDom;
    private readonly websocket: DriverWebsocket;
    private readonly interval: Interval;
    private readonly animationFrames: AnimationFrames;
    private readonly location: AppLocation;
    private readonly cookie: Cookies;
    private readonly localStorage: LocalStorage;
    private readonly focusReturns: FocusReturns;
    private readonly audio: LazyAudio;
    private readonly images: LazyImages;
    private readonly files: BrowserFiles;


    constructor(private readonly metadata: Metadata, private readonly getWasm: () => ModuleControllerType<ExportType>) {
        const appLocation = new AppLocation(getWasm, metadata.getEnv('vertigo-mount-point') ?? '/');

        this.dom = new DriverDom(metadata, appLocation, getWasm);
        this.websocket = new DriverWebsocket(getWasm);
        this.interval = new Interval(getWasm);
        this.animationFrames = new AnimationFrames(getWasm);
        this.location = appLocation;
        this.cookie = new Cookies();
        this.localStorage = new LocalStorage(() => window.localStorage);
        this.focusReturns = new FocusReturns(() => document);
        this.audio = new LazyAudio((callback_id, event) => {
            getWasm().wasmCommand({ CallbackCall: { callback_id, value: event } });
        });
        this.images = new LazyImages((callback_id, answer) => {
            getWasm().wasmCommand({ CallbackCall: { callback_id, value: answer } });
        });
        this.files = new BrowserFiles();
    }

    exec(arg: JsJsonType): JsJsonType {

        //@ts-expect-error - //TODO Add safe type checking
        const safeArg: ExecType = arg;

        // console.info('exec arg', safeArg);

        if (safeArg === 'FetchCacheGet') {
            return fetchCacheGet(this.metadata);
        }

        if (safeArg === 'IsBrowser') {
            return {
                value: true
            };
        }

        if (safeArg === 'GetDateNow') {
            return {
                value: Date.now(),
            };
        }

        if (safeArg === 'TimezoneOffset') {
            return {
                value: new Date().getTimezoneOffset()
            };
        }

        if (safeArg === 'Languages') {
            return {
                value: languages(navigator),
            };
        }

        if (safeArg === 'HistoryBack') {
            window.history.back();
            return null;
        }

        if (safeArg === 'AnimationFrameStart') {
            this.animationFrames.start();
            return null;
        }

        if (safeArg === 'AnimationFrameStop') {
            this.animationFrames.stop();
            return null;
        }

        // Exhaustiveness check for the half of `ExecType` that is a bare string: add one
        // without a branch above and this assignment stops compiling.
        const objectArg: Extract<ExecType, object> = safeArg;

        // Every remaining variant is `{ Name: payload }` with exactly one key - that is how
        // `AutoJsJson` encodes an enum - so pulling that one entry out lets each FFI name be
        // written once, in a `case` label, instead of once per payload access.
        //
        // `?? []` is not decoration: a number or a bare string that is not handled above
        // should reach `default` and produce the same 'exec_command: Arg' line it produces
        // today, rather than throwing out of `Object.entries`.
        //
        // `Object.entries` types the key as any string, it can't tell that it is the one that
        // goes with the payload.
        // eslint-disable-next-line @typescript-eslint/consistent-type-assertions -- see above
        const [command, params] = (Object.entries(objectArg)[0] ?? []) as ExecEntry;

        switch (command) {
            case 'FetchExec':
                // It hands wasm its errors too.
                void fetchExec(this.getWasm, params.callback, params.request, params.progress, params.idle_timeout, this.files);
                return null;

            case 'FilesOf':
                return {
                    value: this.files.of(this.dom.nodes.getAnyOption(params.dom_id)),
                };

            case 'FileRelease':
                this.files.release(params.id);
                return null;

            case 'WebsocketRegister':
                this.websocket.websocket_register_callback(params.host, params.callback, params.connect_timeout);
                return null;

            case 'WebsocketSendMessage':
                this.websocket.websocket_send_message(params.callback, params.message);
                return null;

            case 'WebsocketUnregister':
                this.websocket.websocket_unregister_callback(params.callback);
                return null;

            case 'TimerSet':
                this.interval.timerSet(params.callback, params.duration, params.kind);
                return null;

            case 'TimerClear':
                this.interval.timerClear(params.callback);
                return null;

            case 'LocationGet':
                return {
                    value: this.location.get(params.target)
                };

            case 'LocationCallback':
                this.location.callback(params.target, params.mode, params.callback);
                return null;

            case 'LocationSet':
                this.location.set(params.target, params.mode, params.value);
                if (params.target === 'History') {
                    // the address as the browser resolved it, the way a pending fragment compares it
                    scrollToFragmentOnRender(this.location.get('History'));
                }
                return null;

            case 'CookieGet':
                return {
                    value: this.cookie.get(params.name)
                };

            case 'CookieSet':
                this.cookie.set(params.name, params.value, params.expires_in);
                return null;

            case 'CookieJsonGet':
                return {
                    value: this.cookie.getJson(params.name)
                };

            case 'CookieJsonSet':
                this.cookie.setJson(params.name, params.value, params.expires_in);
                return null;

            case 'LocalStorageGet':
                return {
                    value: this.localStorage.get(params.name)
                };

            case 'LocalStorageSet':
                this.localStorage.set(params.name, params.value);
                return null;

            case 'LocalStorageRemove':
                this.localStorage.remove(params.name);
                return null;

            case 'GetEnv':
                return {
                    value: this.metadata.getEnv(params.name),
                };

            case 'Log':
                console[CONSOLE_METHOD[params.kind]](params.message, params.arg2, params.arg3, params.arg4);
                return null;

            case 'GetRandom':
                return {
                    value: getRandom(params.min, params.max)
                };

            case 'ImagePreload': {
                const callback_id = params.callback;
                this.dom.preloadImage(params.url, callback_id === null ? undefined : (value) => {
                    this.getWasm().wasmCommand({ CallbackCall: { callback_id, value } });
                });
                return null;
            }

            case 'PointerLock':
                this.dom.pointerLock(params.dom_id);
                return null;

            case 'Fullscreen':
                this.dom.fullscreen(params.dom_id);
                return null;

            case 'FocusRemember':
                this.focusReturns.remember(params.id);
                return null;

            case 'FocusReturn':
                this.focusReturns.giveBack(params.id);
                return null;

            case 'Audio':
                this.audio.run(params.op);
                return null;

            case 'Image':
                this.images.run(params.op);
                return null;

            case 'JsApiCall':
                return this.executeJsApiCall(params.commands);

            default:
                console.info('exec_command: Arg', safeArg);
                // Exhaustiveness check for the object half. `CommandForBrowser::SetStatus`
                // (`crates/vertigo/src/dev/command.rs`) is deliberately absent from
                // `ExecType` - `Driver::set_status` only does anything on the server - so it
                // is not checked here and, were wasm ever to send it, it would land here.
                return assertNever(command);
        }
    }

    private executeJsApiCall(commands: Array<JsApiCommandType>): JsJsonType {
        /* eslint-disable @typescript-eslint/no-explicit-any, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access, @typescript-eslint/no-unsafe-call --
           Whatever wasm names, on whatever object it got to: nothing here is known before it runs. */
        let current: any = null;

        for (const command of commands) {
            if ('Root' in command) {
                if (command.Root.name === 'window') {
                    current = window;
                } else if (command.Root.name === 'document') {
                    current = document;
                } else {
                    console.error(`Unknown root: ${command.Root.name}`);
                    return null;
                }
            } else if ('RootElement' in command) {
                const domId = command.RootElement.dom_id;
                const node = this.dom.nodes.getAnyOption(domId);
                if (node === undefined) {
                    console.error(`Element not found: ${domId}`);
                    return null;
                }
                current = node;
            } else if ('Get' in command) {
                if (current === null) {
                    console.error('Get called on null');
                    return null;
                }
                current = current[command.Get.property];
            } else if ('Set' in command) {
                if (current === null) {
                    console.error('Set called on null');
                    return null;
                }
                current[command.Set.property] = command.Set.value;
                current = undefined;
            } else if ('Call' in command) {
                if (current === null) {
                    console.error('Call called on null');
                    return null;
                }
                current = current[command.Call.method](...command.Call.args);
            }
        }
        /* eslint-enable @typescript-eslint/no-explicit-any, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access, @typescript-eslint/no-unsafe-call -- the result is sanitized below */

        // Convert result to JsJson - sanitize host objects (Window, Element, Function, etc.)
        const isPlainObject = (obj: unknown): obj is Record<string, unknown> => {
            if (obj === null) return false;
            if (typeof obj !== 'object') return false;
            const proto: unknown = Object.getPrototypeOf(obj);
            return proto === Object.prototype || proto === null;
        };

        const sanitize = (value: unknown): JsJsonType => {
            if (value === null || value === undefined) {
                return null;
            }
            if (typeof value === 'boolean') {
                return value;
            }
            if (typeof value === 'string') {
                return value;
            }
            if (typeof value === 'number') {
                return value;
            }
            if (value instanceof Uint8Array) {
                // A copy, which can't be on a `SharedArrayBuffer`.
                return value.slice();
            }
            if (Array.isArray(value)) {
                return value.map((v) => sanitize(v));
            }
            if (isPlainObject(value)) {
                const out: { [k: string]: JsJsonType } = {};
                for (const k of Object.keys(value)) {
                    out[k] = sanitize(value[k]);
                }
                return out;
            }

            // Host objects (Window, Element, DOM nodes, functions, class instances, etc.)
            // are not serializable to JsJson. Return null for safety.
            return null;
        };

        return sanitize(current);
    }
}
