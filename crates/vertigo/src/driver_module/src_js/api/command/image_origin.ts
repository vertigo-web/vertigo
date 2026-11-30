// The CORS mode of an image going into a texture. One of another origin goes there only with
// CORS, so it is asked for with it. One of the page's own needs none, and asked for without it
// it is the image the browser has already for the canvases or loaded beforehand
// (`Driver::preload_image`), not a download of its own, which on a slow link waits behind them
// or, without the cache, fetches it all again.
//
// The URL is read as the image reads it, against the page's `<base>`. The page's origin is its
// document's, which in a sandbox, or of a file, is opaque - the same as no other - where
// `location.origin` would give its URL's. An address of the page's own may still answer with an
// image of another origin, after a redirect, which then can't go into a texture: see `tainted`.
export const crossOriginOf = (url: string): string | null => {
    let address: URL;
    try {
        address = new URL(url, document.baseURI);
    } catch (error) {
        if (error instanceof TypeError) {
            return 'anonymous';
        }
        throw error;
    }
    const own = globalThis.origin;
    return own !== 'null' && address.origin === own ? null : 'anonymous';
};

// Whether `error`, thrown putting an image into a texture, says the image is of another origin
// and was loaded without CORS: then it goes in loaded again with it.
export const tainted = (error: unknown): boolean =>
    error instanceof DOMException && error.name === 'SecurityError';
