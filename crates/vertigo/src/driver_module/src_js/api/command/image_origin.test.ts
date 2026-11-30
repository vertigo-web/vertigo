// How an image for a texture is asked for, by the page it is on.

import { crossOriginOf, tainted } from "./image_origin";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

const global = globalThis as unknown as Record<string, unknown>;

// The CORS mode of each URL, on a page of `origin` reading its URLs against `base`.
const modes = (origin: string, base: string, urls: Array<string>): string => {
    global['origin'] = origin;
    global['document'] = { baseURI: base };
    return urls.map((url) => `${url} ${crossOriginOf(url) ?? 'none'}`).join(', ');
};

console.log("\n--- Test image_origin: the CORS mode of an image ---");
{
    assert(modes('https://app.test', 'https://app.test/game', [
        '/a.png', 'a.png', 'https://app.test/a.png', 'https://cdn.test/a.png', '//cdn.test/a.png', 'http://app.test/a.png',
    ]) === '/a.png none, a.png none, https://app.test/a.png none, https://cdn.test/a.png anonymous, '
        + '//cdn.test/a.png anonymous, http://app.test/a.png anonymous',
    'of the page\'s origin without CORS, of another - another host or scheme - with it');

    assert(modes('https://app.test', 'https://cdn.test/', ['a.png', '/a.png', 'https://app.test/a.png'])
        === 'a.png anonymous, /a.png anonymous, https://app.test/a.png none',
    'read against the page\'s <base>, as the image reads it');

    assert(modes('null', 'https://app.test/game', ['/a.png']) === '/a.png anonymous',
        'with CORS on a sandboxed page, whose origin is opaque whatever its URL');
    assert(modes('null', 'file:///home/game/index.html', ['a.png']) === 'a.png anonymous',
        'and on a page of a file, where an opaque origin is the same as no other');

    assert(modes('https://app.test', 'https://app.test/game', ['http://[']) === 'http://[ anonymous',
        'with CORS when the URL doesn\'t parse, which the image then fails to load');

    delete global['document'];
    let thrown = '';
    try {
        crossOriginOf('/a.png');
    } catch (error) {
        thrown = String(error);
    }
    assert(thrown.includes('ReferenceError'), 'without a page, an error, not a mode');
}

console.log("\n--- Test image_origin: an image refused ---");
{
    assert(tainted(new DOMException('cross-origin data', 'SecurityError')), 'an image of another origin without CORS');
    assert(!tainted(new DOMException('not decoded', 'InvalidStateError')), 'not another error of the browser');
    assert(!tainted(new Error('SecurityError')), 'nor any other');
}
