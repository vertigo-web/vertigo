import { AppLocation } from "../../location/AppLocation";
import { CallbackManager } from "./callbackManager";
import { ExportType } from "../../../wasm_module";
import { hydrate } from "./hydration";
import { hydrateLink, scrollToPendingFragment } from "./injects";
import { CommandCursor, Tag, decodeCommands, readNames } from "./dom_wire";
import { MapNodes } from "./map_nodes";
import { ModuleControllerType } from "../../../wasm_init";
import { Metadata } from "../../metadata";
import { HTML, Namespaces, byName, localName } from "./namespaces";
import { LazyCanvases } from "../canvas_lazy";
import type { Told } from "../canvas";
import { LazyGpus } from "../gpu_lazy";

export type CommandType = {
    CreateNode: {
        id: number,
        name: string,
    }
} | {
    CreateText: {
        id: number,
        value: string
    }
} | {
    UpdateText: {
        id: number,
        value: string
    }
} | {
    SetAttr: {
        id: number,
        name: string,
        value: string
    }
} | {
    RemoveAttr: {
        id: number,
        name: string
    }
} | {
    RemoveNode: {
        id: number,
    }
} | {
    RemoveText: {
        id: number,
    }
} | {
    InsertBefore: {
        parent: number,
        child: number,
        ref_id: number | null,
    }
} | {
    InsertCss: {
        selector: string | null,
        value: string
    }
} | {
    CreateComment: {
        id: number,
        value: string
    }
} | {
    RemoveComment: {
        id: number,
    }
} | {
    CallbackAdd: {
        id: number,
        event_name: string,
        callback_id: number,
    }
} | {
    CallbackRemove: {
        id: number,
        event_name: string,
        callback_id: number,
    }
} | {
    CanvasDraw: {
        id: number,
        drawing: Uint8Array,
    }
} | {
    WebGl: {
        id: number,
        commands: Uint8Array,
    }
} | {
    WebGpu: {
        id: number,
        commands: Uint8Array,
    }
};

const applyFailed = (error: unknown, name: string): void => {
    console.error('bulk_update - item', name, error);
};

/// Position of a name in the batch dictionary, or -1. Compared against the index carried by
/// each command, so the per-command string test it replaces never runs.
const indexOfName = (names: Array<string>, wanted: string): number =>
    names.findIndex((name) => name.toLowerCase() === wanted);

export class DriverDom {
    private appLocation: AppLocation;
    public readonly nodes: MapNodes;
    private readonly namespaces: Namespaces;
    private readonly callbacks: CallbackManager;
    private readonly canvases: LazyCanvases = new LazyCanvases();
    private readonly gpus: LazyGpus;

    public constructor(private readonly metadata: Metadata, appLocation: AppLocation, getWasm: () => ModuleControllerType<ExportType>) {
        this.appLocation = appLocation;
        this.nodes = new MapNodes();
        this.namespaces = new Namespaces(this.nodes);
        this.callbacks = new CallbackManager(getWasm);
        // An image a texture took is one less for the canvases to keep
        this.gpus = new LazyGpus((callback_id, event) => {
            getWasm().wasmCommand({ CallbackCall: { callback_id, value: event } });
        }, (url) => {
            this.canvases.release(url);
        });

        // A canvas the server sent gets a drawing once the wasm runs, so the code drawing it
        // loads meanwhile, see `LazyCanvases`.
        if (document.querySelector('canvas') !== null) {
            this.canvases.prefetch();
        }

        document.addEventListener('dragover', (ev): void => {
            // console.log('File(s) in drop zone');
            ev.preventDefault();
        });
    }

    // `bytes` is the flat command stream - see `dom_wire.ts` and, for the format itself,
    // `crates/vertigo/src/dev/command_wire.rs`. It is a view straight into wasm memory,
    // valid for as long as this call runs, which is why nothing here is deferred.
    // Loads an image for drawings to come, telling `told` what became of it if given, see
    // `Canvases.preload`.
    public preloadImage(url: string, told?: Told) {
        this.canvases.preload(url, told);
    }

    /// Locks the pointer to the element of `id`, or lets it go with `null`. Asked for in the
    /// listener of a click or a key, as the browser locks it only then. A browser that won't -
    /// without the click, or right after the user let it go - says why in the console, and the
    /// page goes on.
    public pointerLock(id: number | null) {
        if (id === null) {
            if (document.pointerLockElement !== null) {
                document.exitPointerLock();
            }
            return;
        }

        const element = this.nodes.getAnyOption(id);
        if (!(element instanceof Element)) {
            console.error(`request_pointer_lock: no element id=${id}`);
            return;
        }

        // A promise in today's browsers. Older ones return nothing, and tell a refusal by
        // `pointerlockerror`.
        const asked: unknown = element.requestPointerLock();
        if (asked instanceof Promise) {
            asked.catch((error: unknown) => { console.warn('request_pointer_lock', error); });
        }
    }

    /// Shows the element of `id` on the whole screen, or leaves it with `null`. Asked for in the
    /// listener of a click or a key, as the browser does it only then. A refusal goes to the
    /// console, and the page goes on.
    public fullscreen(id: number | null) {
        if (id === null) {
            if (document.fullscreenElement !== null) {
                document.exitFullscreen().catch((error: unknown) => { console.warn('exit_fullscreen', error); });
            }
            return;
        }

        const element = this.nodes.getAnyOption(id);
        if (!(element instanceof Element)) {
            console.error(`request_fullscreen: no element id=${id}`);
            return;
        }

        element.requestFullscreen().catch((error: unknown) => { console.warn('request_fullscreen', error); });
    }

    public update = (bytes: Uint8Array) => {
        // First flush only, so the object form is worth building here and nowhere else.
        const hydration = this.nodes.hasInitNodes() && this.metadata.getEnabledHydration()
            ? hydrate(decodeCommands(bytes), this.nodes, this.appLocation)
            : null;

        // When hydration adopted the server's nodes, it puts the batch's nodes in place itself
        // once they exist, rather than having each insert move an adopted node - see `place`.
        // Without a root it adopted nothing, and the batch builds the page as any other would.
        const placing = hydration?.report.rootFound ? hydration : null;

        const cursor = new CommandCursor(bytes);
        const names = readNames(cursor);

        // Names arrive as dictionary indices, so the two tests that used to run per command -
        // "is this attribute autofocus" and "is this element an anchor" - are resolved once
        // for the whole batch and then compared as integers. They used to call
        // `toLocaleLowerCase()` on every SetAttr and on every created node.
        const autofocusName = indexOfName(names, 'autofocus');
        const anchorName = indexOfName(names, 'a');
        const svgAnchorName = indexOfName(names, 'svg:a');

        // Not with `map`. Once V8 has compiled it into this function, it makes an array of another
        // kind than it did before, which the code compiled for the loop below isn't made for: V8
        // threw that code away three times over, just as a page builds itself.
        const localNames: Array<string> = [];
        const htmlNames: Array<boolean> = [];
        const mathml = this.namespaces.hasMathml(names);
        for (const name of names) {
            localNames.push(localName(name));
            htmlNames.push(!mathml && byName(name) === HTML);
        }

        const setFocus: Set<number> = new Set();

        // Two levels of failure, and they are not the same.
        //
        // Reading a command's fields happens outside the guard: those reads are what advance
        // the cursor, so a throw from one leaves it at an unknown offset with no way to find
        // the next command. That aborts the batch (`decodeFailed`) rather than applying
        // whatever the following bytes happen to look like.
        //
        // Applying a command is guarded per command, exactly as it was before this format
        // existed: one missing node id is logged and the rest of the batch still lands.
        try {
            let namespaceOf: ((id: number) => string) | null = null;

            while (!cursor.isEmpty()) {
                const tag = cursor.byte();

                switch (tag) {
                    case Tag.CreateNode: {
                        const id = cursor.varint();
                        const name = cursor.varint();
                        const isAnchor = name === anchorName || name === svgAnchorName;
                        // Read ahead: an element is created before the batch tells where it goes
                        const namespace = htmlNames[name]
                            ? HTML
                            : (namespaceOf ??= this.namespaces.read(cursor.copy(), names, htmlNames, id, name))(id);
                        try {
                            this.createNode(id, localNames[name] ?? '', isAnchor, namespace);
                        } catch (error) { applyFailed(error, 'CreateNode'); }
                        break;
                    }
                    case Tag.CreateText: {
                        const id = cursor.varint();
                        const value = cursor.string();
                        try { this.createText(id, value); }
                        catch (error) { applyFailed(error, 'CreateText'); }
                        break;
                    }
                    case Tag.UpdateText: {
                        const id = cursor.varint();
                        const value = cursor.string();
                        try { this.updateText(id, value); }
                        catch (error) { applyFailed(error, 'UpdateText'); }
                        break;
                    }
                    case Tag.SetAttr: {
                        const id = cursor.varint();
                        const name = cursor.varint();
                        const value = cursor.string();

                        if (name === autofocusName) {
                            setFocus.add(id);
                        }

                        try { this.writeAttr("set_attribute", id, names[name] ?? '', value); }
                        catch (error) { applyFailed(error, 'SetAttr'); }
                        break;
                    }
                    case Tag.RemoveAttr: {
                        const id = cursor.varint();
                        const name = cursor.varint();
                        try { this.writeAttr("remove_attribute", id, names[name] ?? '', null); }
                        catch (error) { applyFailed(error, 'RemoveAttr'); }
                        break;
                    }
                    case Tag.RemoveNode: {
                        const id = cursor.varint();
                        try { this.removeNode(id); }
                        catch (error) { applyFailed(error, 'RemoveNode'); }
                        break;
                    }
                    case Tag.RemoveText: {
                        const id = cursor.varint();
                        try { this.removeText(id); }
                        catch (error) { applyFailed(error, 'RemoveText'); }
                        break;
                    }
                    case Tag.InsertBefore: {
                        const parent = cursor.varint();
                        const child = cursor.varint();
                        const ref = cursor.optionalId();
                        if (placing === null) {
                            try { this.nodes.insertBefore(parent, child, ref); }
                            catch (error) { applyFailed(error, 'InsertBefore'); }
                        }
                        break;
                    }
                    case Tag.InsertCss: {
                        const selector = cursor.byte() === 0 ? null : cursor.string();
                        const value = cursor.string();
                        try { this.nodes.insertCss(selector, value); }
                        catch (error) { applyFailed(error, 'InsertCss'); }
                        break;
                    }
                    case Tag.CreateComment: {
                        const id = cursor.varint();
                        const value = cursor.string();
                        try { this.nodes.set(id, document.createComment(value)); }
                        catch (error) { applyFailed(error, 'CreateComment'); }
                        break;
                    }
                    case Tag.RemoveComment: {
                        const id = cursor.varint();
                        try { this.nodes.delete("remove_comment", id).remove(); }
                        catch (error) { applyFailed(error, 'RemoveComment'); }
                        break;
                    }
                    case Tag.CallbackAdd: {
                        const id = cursor.varint();
                        const eventName = cursor.string();
                        const callbackId = cursor.varint();
                        try { this.callbacks.add(this.nodes, id, eventName, callbackId); }
                        catch (error) { applyFailed(error, 'CallbackAdd'); }
                        break;
                    }
                    case Tag.CallbackRemove: {
                        const id = cursor.varint();
                        const eventName = cursor.string();
                        const callbackId = cursor.varint();
                        try { this.callbacks.remove(this.nodes, id, eventName, callbackId); }
                        catch (error) { applyFailed(error, 'CallbackRemove'); }
                        break;
                    }
                    case Tag.CanvasDraw: {
                        const id = cursor.varint();
                        const drawing = cursor.bytesView();
                        try { this.canvases.draw(this.nodes.getNode("canvas_draw", id), drawing); }
                        catch (error) { applyFailed(error, 'CanvasDraw'); }
                        break;
                    }
                    case Tag.WebGl: {
                        const id = cursor.varint();
                        const commands = cursor.bytesView();
                        // A context's last calls, letting its objects go, may come after its canvas.
                        const node = this.nodes.getAnyOption(id);
                        try { if (node instanceof Element) this.gpus.run('webgl', node, commands); }
                        catch (error) { applyFailed(error, 'WebGl'); }
                        break;
                    }
                    case Tag.WebGpu: {
                        const id = cursor.varint();
                        const commands = cursor.bytesView();
                        const node = this.nodes.getAnyOption(id);
                        try { if (node instanceof Element) this.gpus.run('webgpu', node, commands); }
                        catch (error) { applyFailed(error, 'WebGpu'); }
                        break;
                    }
                    default:
                        throw new Error(`bulk_update: unknown command tag ${tag}`);
                }
            }
        } catch (error) {
            console.error(
                `bulk_update - stream is unreadable at ${cursor.where()}, dropping the rest of the batch`,
                error
            );
        }

        placing?.place();
        this.nodes.renumber();

        if (setFocus.size > 0) {
            setTimeout(() => {
                for (const id of setFocus) {
                    // A render in between can have removed the element already - there is
                    // nothing to focus then, and the rest of the set still gets its turn
                    const node = this.nodes.getAnyOption(id);
                    if (node instanceof HTMLElement) {
                        node.focus();
                    }
                }
            }, 0);
        }

        this.nodes.removeInitNodes();
        this.callbacks.deliverEarlyMessages();

        // Make sure that the client-side generated styles are always the last element of the head
        this.nodes.addStyles();

        // With the batch in place, styles included: see `Canvases.paintDrawn`.
        this.canvases.paintDrawn();

        // A link followed a moment ago may point at an element that has only now arrived
        scrollToPendingFragment();
    }

    private createNode(id: number, name: string, isAnchor: boolean, namespace: string) {
        // Root nodes (html/head/body) already exist in the real DOM
        if (id === 1 || id === 2 || id === 3) {
            return;
        }

        if (this.nodes.has(id)) {
            return;
        }

        const node = namespace === HTML
            ? document.createElement(name)
            : document.createElementNS(namespace, name);
        this.nodes.set(id, node);

        if (isAnchor) {
            hydrateLink(node, this.appLocation);
        }
    }

    // Both attribute commands: `value === null` means remove. Once the replacement text is
    // `value ?? ""` the `value` property fix-up below is the same either way - setting the
    // attribute does not update the live property on an input or a textarea, so it is done
    // by hand. The same goes for `checked`: the attribute is only the default, which
    // a checkbox or a radio button stops following once the user has clicked it.
    private writeAttr(label: string, id: number, name: string, value: string | null) {
        const node = this.nodes.getNode(label, id);
        const unchanged = node.getAttribute(name) === value;

        if (value === null) {
            node.removeAttribute(name);
        } else if (!unchanged) {
            // Not set again when it already has it: an iframe's `src` or `srcdoc` set to the
            // value it has reloads the frame. A node hydration adopted has its attributes already.
            node.setAttribute(name, value);
        }

        // An input whose attribute is as it was shows what the visitor did with it: the text
        // typed into it and whether it's checked are theirs, f. ex. from before the app started,
        // on an input hydration adopted with the attributes of the server's page. Not so
        // a textarea: the server renders its `value` as an attribute, which the textarea doesn't
        // show, so it gets its text here in any case.
        if (unchanged && node instanceof HTMLInputElement) {
            return;
        }

        if (name == "value") {
            const text = value ?? "";

            if (node instanceof HTMLInputElement) {
                node.value = text;
                return;
            }

            if (node instanceof HTMLTextAreaElement) {
                node.value = text;
                node.defaultValue = text;
                return;
            }
        }

        // Any value checks it, `checked=""` too, as the attribute does in HTML
        if (name == "checked" && node instanceof HTMLInputElement) {
            node.checked = value !== null;
        }
    }

    private removeNode(id: number) {
        // Never remove real document roots
        if (id === 1 || id === 2 || id === 3) {
            return;
        }

        const node = this.nodes.delete("remove_node", id);
        this.canvases.forget(node);
        this.gpus.forget(node);
        node.remove();
    }

    private createText(id: number, value: string) {
        if (this.nodes.has(id)) {
            return;
        }

        const text = document.createTextNode(value);
        this.nodes.set(id, text);
    }

    private removeText(id: number) {
        const text = this.nodes.delete("remove_node", id);
        text.remove();
    }

    private updateText(id: number, value: string) {
        const text = this.nodes.getText("set_attribute", id);
        text.textContent = value;
    }

}
