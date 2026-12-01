// Canvases, in a chunk of their own loaded the first time a page needs it, so that a page
// without canvases never downloads the code drawing on them.
//
// The chunk is `canvas.ts`, and nothing else: rollup makes a chunk of what is imported
// dynamically, and `rollup.config.mjs` fails the build when it imports anything from
// `wasm_run.js`, which vertigo-cli renames. It is fetched when the first drawing comes, or
// earlier when the server sent the page with a canvas, see `DriverDom`. Drawings coming before
// it are kept, the last one of each canvas, and drawn when it is in. So are the images loaded
// beforehand, with who waits to be told of them; a chunk that fails tells them the images failed.

import type { Canvases, Told } from "./canvas";

// What `DriverDom` asks of canvases.
export type CanvasesApi = Pick<Canvases, 'draw' | 'paintDrawn' | 'preload' | 'release' | 'forget'>;

export class LazyCanvases {
    private canvases: CanvasesApi | null = null;
    private loading = false;
    // What came before the chunk, see `loaded`.
    private readonly drawings: Map<HTMLCanvasElement, Uint8Array> = new Map();
    private readonly images: Map<string, Array<Told>> = new Map();
    // Of those images, the ones a texture took meanwhile, see `release`.
    private readonly released: Set<string> = new Set();

    public constructor(
        private readonly load: () => Promise<CanvasesApi> =
            async () => new (await import("./canvas")).Canvases(),
    ) {}

    // Starts loading the chunk, before a drawing comes.
    public prefetch() {
        this.start();
    }

    // `bytes` is good only for the call it came in (see `DriverDom.update`), so it is copied.
    public draw(node: Element, bytes: Uint8Array) {
        if (this.canvases !== null) {
            this.canvases.draw(node, bytes);
            return;
        }

        if (!(node instanceof HTMLCanvasElement)) {
            throw new Error('draw: the element is not a canvas');
        }

        this.drawings.set(node, bytes.slice());
        this.start();
    }

    // A drawing waiting for the chunk is drawn when it is in, see `loaded`.
    public paintDrawn() {
        this.canvases?.paintDrawn();
    }

    public preload(url: string, told?: Told) {
        if (this.canvases !== null) {
            this.canvases.preload(url, told);
            return;
        }

        const waiting = this.images.get(url) ?? [];
        if (told !== undefined) {
            waiting.push(told);
        }
        this.images.set(url, waiting);
        this.start();
    }

    // A texture took the image at `url`, see `Images.release`. One loaded beforehand that waits
    // for the chunk is let go once it is in, after who waits for it is told.
    public release(url: string) {
        if (this.canvases !== null) {
            this.canvases.release(url);
        } else if (this.images.has(url)) {
            this.released.add(url);
        }
    }

    public forget(node: Element | Comment | Text) {
        if (this.canvases !== null) {
            this.canvases.forget(node);
        } else if (node instanceof HTMLCanvasElement) {
            this.drawings.delete(node);
        }
    }

    // Once. A chunk that failed to load is asked for again by the next drawing.
    private start() {
        if (this.loading || this.canvases !== null) {
            return;
        }

        this.loading = true;
        this.load().then(
            (canvases) => this.loaded(canvases),
            (error: unknown) => {
                this.loading = false;
                console.error('canvas: the code drawing on canvases failed to load', error);
                // The images stay to be loaded once it is in
                for (const [url, told] of this.images) {
                    this.images.set(url, []);
                    for (const one of told) {
                        one('Failed');
                    }
                }
            },
        );
    }

    // Draws what waited for the chunk, out of any batch of DOM changes, so with the styles in
    // place, as `Canvases.paintDrawn` needs.
    private loaded(canvases: CanvasesApi) {
        this.canvases = canvases;

        for (const [url, told] of this.images) {
            canvases.preload(url);
            for (const one of told) {
                canvases.preload(url, one);
            }
        }
        for (const url of this.released) {
            canvases.release(url);
        }
        for (const [canvas, drawing] of this.drawings) {
            canvases.draw(canvas, drawing);
        }
        this.images.clear();
        this.released.clear();
        this.drawings.clear();

        canvases.paintDrawn();
    }
}
