// Drawings played back on a canvas, against the bytes `crates/vertigo/src/canvas.rs` makes.

import { Canvases, Context2d, ImageLoaded, play } from "./canvas";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

const same = (got: Array<string>, want: Array<string>, message: string) => {
    const equal = JSON.stringify(got) === JSON.stringify(want);
    if (!equal) {
        console.error('got ', got);
        console.error('want', want);
    }
    assert(equal, message);
};

const round = (value: number): string => `${Number(value.toFixed(4))}`;

// A value as the log shows it: a number rounded, a list as its items one after another.
const shown = (value: unknown): string => {
    if (typeof value === 'number') {
        return round(value);
    }
    return Array.isArray(value) ? value.map(shown).join(',') : String(value);
};

// The browser's `Path2D`, which a drawing makes its paths with: it writes down what it is made of.
class FakePath2D {
    private readonly parts: Array<string>;
    constructor(svg = '') { this.parts = svg === '' ? [] : [`svg:${svg}`]; }
    moveTo(...args: Array<number>) { this.parts.push(`M${shown(args)}`); }
    lineTo(...args: Array<number>) { this.parts.push(`L${shown(args)}`); }
    quadraticCurveTo(...args: Array<number>) { this.parts.push(`Q${shown(args)}`); }
    bezierCurveTo(...args: Array<number>) { this.parts.push(`C${shown(args)}`); }
    // As a browser's, which throws on a radius below zero.
    arcTo(...args: Array<number>) {
        if ((args[4] ?? 0) < 0) { throw new Error('IndexSizeError: arcTo'); }
        this.parts.push(`A${shown(args)}`);
    }
    ellipse(...args: Array<number | boolean>) {
        if (Number(args[2]) < 0 || Number(args[3]) < 0) { throw new Error('IndexSizeError: ellipse'); }
        this.parts.push(`E${shown(args)}`);
    }
    closePath() { this.parts.push('Z'); }
    toString() { return `path(${this.parts.join(' ')})`; }
}
(globalThis as unknown as Record<string, unknown>)['Path2D'] = FakePath2D;

// A 2D context that writes down every call and every property set, in order. It keeps its
// transform and its properties, saved and restored, as a drawing reads some back.
const recording = (log: Array<string>): Context2d => {
    type State = { matrix: Array<number>, values: Map<string, unknown> };
    let state: State = { matrix: [1, 0, 0, 1, 0, 0], values: new Map() };
    const saved: Array<State> = [];

    // The transform times the matrix [a c e; b d f; 0 0 1], as `transform` of a context.
    const multiply = (a: number, b: number, c: number, d: number, e: number, f: number) => {
        const [m11 = 1, m12 = 0, m21 = 0, m22 = 1, dx = 0, dy = 0] = state.matrix;
        state.matrix = [
            m11 * a + m21 * b, m12 * a + m22 * b, m11 * c + m21 * d, m12 * c + m22 * d,
            m11 * e + m21 * f + dx, m12 * e + m22 * f + dy,
        ];
    };

    const call = (name: string, then: (...args: Array<number>) => void = () => undefined) =>
        (...args: Array<unknown>) => {
            log.push(`${name}(${args.map(shown).join(',')})`);
            then(...args as Array<number>);
        };
    const property = (name: string) => ({
        set: (value: unknown) => {
            log.push(`${name}=${shown(value)}`);
            state.values.set(name, value);
        },
        get: () => state.values.get(name) ?? '',
    });
    // As a browser's, which takes finite numbers only, unlike the shapes.
    const gradient = (name: string, args: Array<number>) => {
        if (!args.every(isFinite)) {
            throw new TypeError(`${name}: non-finite ${args.join(',')}`);
        }
        log.push(`${name}(${args.map(round).join(',')})`);
        return {
            addColorStop: (offset: number, color: string) => {
                if (!(offset >= 0 && offset <= 1)) {
                    throw new Error(`IndexSizeError: ${offset}`);
                }
                if (color === 'no color') {
                    throw new Error(`SyntaxError: ${color}`);
                }
                log.push(`gradient.addColorStop(${round(offset)},${color})`);
            },
            toString: () => 'gradient',
        };
    };

    const context = {
        setTransform: call('setTransform', (a, b, c, d, e, f) => { state.matrix = [a, b, c, d, e, f]; }),
        getTransform: () => {
            const [a, b, c, d, e, f] = state.matrix;
            return { a, b, c, d, e, f };
        },
        translate: call('translate', (x, y) => { multiply(1, 0, 0, 1, x, y); }),
        rotate: call('rotate', (angle) => {
            multiply(Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0);
        }),
        scale: call('scale', (x, y) => { multiply(x, 0, 0, y, 0, 0); }),
        transform: call('transform', multiply),
        save: call('save', () => { saved.push({ matrix: [...state.matrix], values: new Map(state.values) }); }),
        restore: call('restore', () => { state = saved.pop() ?? state; }),
        clearRect: call('clearRect'),
        fillRect: call('fillRect'),
        strokeRect: call('strokeRect'),
        beginPath: call('beginPath'),
        arc: call('arc'),
        moveTo: call('moveTo'),
        lineTo: call('lineTo'),
        fill: call('fill'),
        stroke: call('stroke'),
        clip: call('clip'),
        closePath: call('closePath'),
        setLineDash: call('setLineDash'),
        fillText: call('fillText'),
        strokeText: call('strokeText'),
        drawImage: (image: { name: string }, ...args: Array<number>) => {
            log.push(`drawImage(${[image.name, ...args.map(round)].join(',')})`);
        },
        createLinearGradient: (...args: Array<number>) => gradient('createLinearGradient', args),
        createRadialGradient: (...args: Array<number>) => {
            if ((args[2] ?? 0) < 0 || (args[5] ?? 0) < 0) {
                throw new Error(`IndexSizeError: ${args.join(',')}`);
            }
            return gradient('createRadialGradient', args);
        },
        createConicGradient: (...args: Array<number>) => gradient('createConicGradient', args),
        createPattern: (image: { name: string }, repetition: string) => {
            log.push(`createPattern(${image.name},${repetition})`);
            return {
                setTransform: (matrix: Record<string, number>) => {
                    log.push(`pattern.setTransform(${['a', 'b', 'c', 'd', 'e', 'f'].map((key) => round(matrix[key] ?? 0)).join(',')})`);
                },
                toString: () => `pattern(${image.name})`,
            };
        },
    };
    for (const name of [
        'fillStyle', 'strokeStyle', 'globalAlpha', 'lineWidth', 'lineCap', 'lineJoin', 'miterLimit',
        'lineDashOffset', 'font', 'textAlign', 'textBaseline', 'globalCompositeOperation', 'shadowColor',
        'shadowBlur', 'shadowOffsetX', 'shadowOffsetY', 'filter', 'imageSmoothingEnabled', 'imageSmoothingQuality',
    ]) {
        Object.defineProperty(context, name, property(name));
    }

    return context as unknown as Context2d;
};

// `fixture()` in canvas.rs: a view box of -8, -5, 16 x 10 and one of every operation.
const FIXTURE = new Uint8Array([
    1, 0, 0, 0, 193, 0, 0, 160, 192, 0, 0, 128, 65, 0, 0, 32, 65, 1, 7, 0, 35, 102, 102, 100, 50,
    55, 102, 2, 8, 0, 197, 188, 195, 179, 197, 130, 196, 135, 3, 0, 0, 0, 63, 4, 0, 0, 0, 64, 5, 0,
    0, 192, 63, 6, 1, 12, 2, 7, 0, 0, 0, 193, 0, 0, 160, 192, 0, 0, 128, 65, 0, 0, 32, 65, 8, 0, 0,
    128, 63, 0, 0, 0, 64, 0, 0, 64, 64, 9, 0, 0, 128, 191, 0, 0, 0, 192, 0, 0, 128, 64, 10, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 192, 64, 11, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63, 0, 0, 128,
    63, 0, 0, 0, 64, 0, 0, 0, 0, 13, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 191, 0, 0, 0, 64, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 128, 63, 0, 0, 0, 192, 0, 0, 0, 0, 14, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128,
    191, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63, 15, 7, 0, 99, 97, 116, 46, 112, 110,
    103, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 64, 64, 0, 0, 128, 64, 0, 0, 128, 191, 0, 0, 0, 192, 0,
    0, 0, 64, 0, 0, 128, 63, 16, 0, 7, 0, 99, 97, 116, 46, 112, 110, 103, 0, 0, 0, 63, 16, 1, 7, 0,
    99, 97, 116, 46, 112, 110, 103, 0, 0, 0, 64, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0,
    64, 17, 0, 0, 0, 0, 0, 0, 0, 128, 191, 0, 0, 0, 64, 0, 0, 128, 63, 2, 0, 0, 0, 0, 0, 3, 0, 114,
    101, 100, 0, 0, 128, 63, 4, 0, 35, 48, 48, 102, 17, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    128, 63, 1, 0, 0, 0, 0, 63, 4, 0, 108, 105, 109, 101, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 64, 0,
    0, 0, 64, 18, 20, 7, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 128, 63, 21, 19, 20, 22,
    0, 0, 128, 63, 0, 0, 0, 64, 23, 0, 0, 0, 63, 24, 0, 0, 0, 64, 0, 0, 0, 64, 25, 0, 0, 128, 63, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63, 0, 0, 64, 64, 0, 0, 128, 64, 5, 0, 0, 128, 63, 26, 21, 27,
    1, 7, 0, 0, 0, 77, 48, 32, 48, 32, 72, 49, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 128,
    63, 0, 0, 0, 0, 2, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 0, 0, 0, 0, 128, 63, 3, 0, 0, 0, 0, 0, 0,
    0, 64, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 128, 63, 0, 0, 64, 64, 4, 0, 0, 0, 64, 0, 0, 64, 64, 0,
    0, 0, 64, 0, 0, 128, 64, 0, 0, 0, 63, 5, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 128,
    63, 0, 0, 0, 63, 0, 0, 0, 0, 0, 0, 128, 63, 1, 6, 28, 7, 0, 0, 0, 77, 48, 32, 48, 32, 72, 49, 7,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 128, 63, 0, 0, 0, 0, 2, 0, 0, 128, 63, 0, 0, 128,
    63, 0, 0, 0, 0, 0, 0, 128, 63, 3, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0,
    128, 63, 0, 0, 64, 64, 4, 0, 0, 0, 64, 0, 0, 64, 64, 0, 0, 0, 64, 0, 0, 128, 64, 0, 0, 0, 63, 5,
    0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 128, 63, 0, 0, 0, 63, 0, 0, 0, 0, 0, 0, 128,
    63, 1, 6, 29, 0, 7, 0, 0, 0, 77, 48, 32, 48, 32, 72, 49, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 0, 0, 128, 63, 0, 0, 0, 0, 2, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 0, 0, 0, 0, 128, 63, 3, 0,
    0, 0, 0, 0, 0, 0, 64, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 128, 63, 0, 0, 64, 64, 4, 0, 0, 0, 64,
    0, 0, 64, 64, 0, 0, 0, 64, 0, 0, 128, 64, 0, 0, 0, 63, 5, 0, 0, 128, 63, 0, 0, 128, 63, 0, 0, 0,
    64, 0, 0, 128, 63, 0, 0, 0, 63, 0, 0, 0, 0, 0, 0, 128, 63, 1, 6, 30, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 128, 63, 0, 0, 128, 63, 31, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63, 0, 0, 128, 63, 32, 14, 0,
    98, 111, 108, 100, 32, 50, 112, 120, 32, 115, 101, 114, 105, 102, 33, 10, 0, 49, 50, 112, 120,
    32, 115, 101, 114, 105, 102, 34, 6, 0, 99, 101, 110, 116, 101, 114, 35, 6, 0, 109, 105, 100,
    100, 108, 101, 36, 0, 2, 0, 72, 105, 0, 0, 128, 63, 0, 0, 0, 64, 36, 1, 2, 0, 72, 105, 0, 0,
    128, 63, 0, 0, 0, 64, 37, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    128, 63, 1, 0, 0, 0, 0, 0, 3, 0, 114, 101, 100, 38, 1, 0, 0, 0, 63, 0, 0, 128, 63, 0, 0, 128,
    63, 2, 0, 0, 0, 0, 0, 3, 0, 114, 101, 100, 0, 0, 128, 63, 4, 0, 98, 108, 117, 101, 39, 0, 2, 0,
    0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 0, 63, 39, 1, 1, 0, 0, 0, 128, 64, 0, 0, 0, 64, 40, 0, 0, 128,
    64, 41, 8, 0, 109, 117, 108, 116, 105, 112, 108, 121, 42, 5, 0, 98, 108, 97, 99, 107, 0, 0, 0,
    64, 0, 0, 128, 63, 0, 0, 128, 191, 43, 9, 0, 98, 108, 117, 114, 40, 50, 112, 120, 41, 44, 0, 45,
    1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63, 0, 0, 128, 63, 255, 0, 0, 255,
    20,
]);

// Every style a drawing starts from, and a drawing appended too.
const STYLES = [
    'globalAlpha=1', 'fillStyle=#000', 'strokeStyle=#000', 'lineWidth=1', 'lineCap=butt', 'lineJoin=miter',
    'miterLimit=10', 'setLineDash()', 'lineDashOffset=0', 'font=10px sans-serif', 'textAlign=start',
    'textBaseline=alphabetic', 'globalCompositeOperation=source-over', 'shadowColor=rgba(0, 0, 0, 0)',
    'shadowBlur=0', 'shadowOffsetX=0', 'shadowOffsetY=0', 'filter=none', 'imageSmoothingEnabled=true',
    'imageSmoothingQuality=low',
];

// What a drawing does first: saves the state, which it gives back at its end, clears the bitmap
// and sets the defaults.
const DEFAULTS = (width: number, height: number) => [
    'save()', 'setTransform(1,0,0,1,0,0)', `clearRect(0,0,${width},${height})`, ...STYLES,
];

const TAU = round(2 * Math.PI);

console.log("\n--- Test canvas: the cross-language fixture ---");
{
    const log: Array<string> = [];
    // 160 x 100 CSS pixels at two device pixels each: the box fits exactly, 20 device
    // pixels to a unit, so a CSS pixel is a tenth of a unit.
    const cat = { name: 'cat' } as unknown as CanvasImageSource;
    const bitmap = (pixels: Uint8Array, width: number, height: number) =>
        ({ name: `pixels(${[...pixels].join(' ')} ${width}x${height})` }) as unknown as CanvasImageSource;
    play(recording(log), FIXTURE, 320, 200, 2, (url) => url === 'cat.png' ? cat : null, bitmap);

    const PATH = 'path(svg:M0 0 H1 M0,0 L1,0 Q1,1,0,1 C0,2,1,2,1,3 A2,3,2,4,0.5 E1,1,2,1,0.5,0,1,true Z)';
    same(log, [
        ...DEFAULTS(320, 200),
        'setTransform(20,0,0,20,160,100)',
        'fillStyle=#ffd27f',
        'strokeStyle=żółć',
        'globalAlpha=0.5',
        'lineWidth=2',
        'lineWidth=0.15',
        'lineCap=round',
        'lineJoin=bevel',
        'fillRect(-8,-5,16,10)',
        'beginPath()', `arc(1,2,3,0,${TAU})`, 'fill()',
        'beginPath()', `arc(-1,-2,0.4,0,${TAU})`, 'fill()',
        'beginPath()', `arc(0,0,6,0,${TAU})`, 'stroke()',
        'beginPath()', 'moveTo(0,0)', 'lineTo(1,1)', 'lineTo(2,0)', 'stroke()',
        'beginPath()', 'moveTo(0,-1)', 'lineTo(2,0)', 'lineTo(0,1)', 'lineTo(-2,0)', 'closePath()',
        'fill()',
        'beginPath()', 'moveTo(0,-1)', 'lineTo(2,0)', 'lineTo(0,1)', 'closePath()', 'stroke()',
        'drawImage(cat,1,2,3,4,-1,-2,2,1)',
        'createPattern(cat,repeat)', 'pattern.setTransform(0.5,0,0,0.5,0,0)', 'fillStyle=pattern(cat)',
        'createPattern(cat,repeat)', 'pattern.setTransform(2,0,0,2,0,0)', 'strokeStyle=pattern(cat)',
        'fillRect(0,0,2,2)',
        'createLinearGradient(0,-1,2,1)', 'gradient.addColorStop(0,red)', 'gradient.addColorStop(1,#00f)',
        'fillStyle=gradient',
        'createLinearGradient(0,0,0,1)', 'gradient.addColorStop(0.5,lime)', 'strokeStyle=gradient',
        'fillRect(0,0,2,2)',
        // A drawing appended, which left a save open.
        'save()', ...STYLES, 'save()', 'fillRect(1,1,1,1)', 'restore()', 'restore()',
        'save()', 'translate(1,2)', 'rotate(0.5)', 'scale(2,2)', 'transform(1,0,0,1,3,4)',
        // A CSS pixel under them: 2 / (20 * 2) of a unit.
        'lineWidth=0.05',
        'setTransform(20,0,0,20,160,100)',
        'restore()',
        `fill(${PATH},evenodd)`, `stroke(${PATH})`, `clip(${PATH},nonzero)`,
        'strokeRect(0,0,1,1)', 'clearRect(0,0,1,1)',
        'font=bold 2px serif',
        // 12 CSS pixels, a tenth of a unit each.
        'font=1.2000000000000002px serif',
        'textAlign=center', 'textBaseline=middle',
        // Text in device pixels, with the scale of the units taken out.
        'save()', 'translate(1,2)', 'scale(0.05,0.05)', 'font=24.000000000000004px serif', 'fillText(Hi,0,0)',
        'restore()',
        'save()', 'translate(1,2)', 'scale(0.05,0.05)', 'font=24.000000000000004px serif', 'lineWidth=3',
        'strokeText(Hi,0,0)', 'restore()',
        'createRadialGradient(0,0,0,0,0,1)', 'gradient.addColorStop(0,red)', 'fillStyle=gradient',
        'createConicGradient(0.5,1,1)', 'gradient.addColorStop(0,red)', 'gradient.addColorStop(1,blue)',
        'strokeStyle=gradient',
        'setLineDash(1,2)', 'lineDashOffset=0.5',
        'setLineDash(0.4)', 'lineDashOffset=0.2',
        'miterLimit=4',
        'globalCompositeOperation=multiply',
        // In bitmap pixels, two to a CSS pixel.
        'shadowColor=black', 'shadowBlur=4', 'shadowOffsetX=2', 'shadowOffsetY=-2',
        'filter=blur(4px)',
        'imageSmoothingEnabled=false', 'imageSmoothingQuality=low',
        'drawImage(pixels(255 0 0 255 1x1),0,0,1,1)',
        'save()',
        // The end restores the save left open, and the state from before the drawing.
        'restore()', 'restore()',
    ], 'every operation, in order, in the units of the view box');
}

console.log("\n--- Test canvas: an image not there ---");
{
    const log: Array<string> = [];
    play(recording(log), FIXTURE, 320, 200, 2, () => null, () => null);
    assert(!log.some((line) => line.startsWith('drawImage')), 'an image not loaded is left out');
    assert(!log.some((line) => line.includes('attern')), 'and so is a pattern of it');
    const filled = log.indexOf('fillRect(0,0,2,2)');
    assert(filled > 0 && log.slice(0, filled).filter((line) => line.startsWith('fillStyle')).length === 2,
        'and the drawing goes on without it, filling with the fill style it had');
}

console.log("\n--- Test canvas: patterns ---");
{
    // units: pixels, then for each of `uses` a pattern of `url` for its target (0 fills, 1
    // strokes) at its scale, and a rectangle filled
    const patterned = (url: string, uses: Array<[number, number]>): Uint8Array => {
        const name = new TextEncoder().encode(url);
        const one = 1 + 1 + 2 + name.length + 4 + 1 + 16;
        const bytes = new Uint8Array(1 + one * uses.length);
        const data = new DataView(bytes.buffer);
        uses.forEach(([target, scale], index) => {
            const at = 1 + one * index;
            bytes[at] = 16;
            bytes[at + 1] = target;
            data.setUint16(at + 2, name.length, true);
            bytes.set(name, at + 4);
            data.setFloat32(at + 4 + name.length, scale, true);
            bytes[at + 8 + name.length] = 7;
            [0, 0, 4, 4].forEach((value, i) => data.setFloat32(at + 9 + name.length + 4 * i, value, true));
        });
        return bytes;
    };
    const fills = (...scales: Array<number>) => scales.map((scale): [number, number] => [0, scale]);
    const grass = { name: 'grass' };
    let asked = 0;
    const log: Array<string> = [];
    play(recording(log), patterned('grass.webp', fills(0.25, 0.25, 2)), 100, 100, 1, (url) => {
        asked += 1;
        return url === 'grass.webp' ? grass as unknown as CanvasImageSource : null;
    });
    assert(log.filter((line) => line.startsWith('createPattern')).length === 2 && asked === 2,
        'a pattern is made once a scale for a drawing, however many shapes it fills');
    same(log.slice(DEFAULTS(100, 100).length + 1).filter((line) => line.startsWith('pattern.setTransform') || line.startsWith('fill')), [
        'pattern.setTransform(0.25,0,0,0.25,0,0)', 'fillStyle=pattern(grass)', 'fillRect(0,0,4,4)',
        'fillStyle=pattern(grass)', 'fillRect(0,0,4,4)',
        'pattern.setTransform(2,0,0,2,0,0)', 'fillStyle=pattern(grass)', 'fillRect(0,0,4,4)',
    ], 'each fill gets the scale it asked for');

    // A style holds the pattern itself: one made for a stroke must not move the fill's to its
    // scale.
    const both: Array<string> = [];
    play(recording(both), patterned('grass.webp', [[0, 0.5], [1, 2]]), 100, 100, 1,
        () => grass as unknown as CanvasImageSource);
    same(both.filter((line) => line.includes('attern')), [
        'createPattern(grass,repeat)', 'pattern.setTransform(0.5,0,0,0.5,0,0)', 'fillStyle=pattern(grass)',
        'createPattern(grass,repeat)', 'pattern.setTransform(2,0,0,2,0,0)', 'strokeStyle=pattern(grass)',
    ], 'a pattern for strokes, of a scale of its own, leaves the one of fills as it was');

    // A browser's pattern so scaled fills nothing.
    const unscaled: Array<string> = [];
    play(recording(unscaled), patterned('grass.webp', fills(0, Number.NaN, Number.POSITIVE_INFINITY)), 100, 100, 1,
        () => grass as unknown as CanvasImageSource);
    assert(!unscaled.some((line) => line.startsWith('pattern.setTransform') || line.includes('=pattern'))
        && unscaled.filter((line) => line === 'fillRect(0,0,4,4)').length === 3,
        'a scale of 0, NaN or infinity leaves the fill style as it was');
}

console.log("\n--- Test canvas: a view box that fits nothing ---");
{
    // units: the view box `box`, then a filled rectangle
    const boxed = (box: Array<number>): Uint8Array => {
        const bytes = new Uint8Array(1 + 16 + 1 + 16);
        const data = new DataView(bytes.buffer);
        bytes[0] = 1;
        box.forEach((value, index) => { data.setFloat32(1 + 4 * index, value, true); });
        bytes[17] = 7;
        [0, 0, 1, 1].forEach((value, index) => { data.setFloat32(18 + 4 * index, value, true); });
        return bytes;
    };
    const fills = (box: Array<number>): boolean => {
        const log: Array<string> = [];
        play(recording(log), boxed(box), 100, 100, 1);
        return log.includes('fillRect(0,0,1,1)');
    };
    for (const box of [[0, 0, 0, 10], [0, 0, 10, -1], [Number.NaN, 0, 10, 10], [0, 0, Number.POSITIVE_INFINITY, 10]]) {
        assert(!fills(box), `a view box of ${box.join(',')} draws nothing`);
    }
    assert(fills([0, 0, 10, 10]), 'and one with a width and a height draws');
}

console.log("\n--- Test canvas: gradients ---");
{
    // units: pixels, then a gradient for `target` (0 fills, 1 strokes) between `ends` of `stops`,
    // and a rectangle filled
    const graded = (ends: Array<number>, stops: Array<[number, string]>, target = 0): Uint8Array => {
        const encoder = new TextEncoder();
        const parts: Array<number> = [0, 17, target];
        const float = (value: number) => {
            const four = new Uint8Array(4);
            new DataView(four.buffer).setFloat32(0, value, true);
            parts.push(...four);
        };
        ends.forEach(float);
        parts.push(stops.length & 255, stops.length >> 8);
        for (const [offset, color] of stops) {
            float(offset);
            const name = encoder.encode(color);
            parts.push(name.length & 255, name.length >> 8, ...name);
        }
        parts.push(7);
        [0, 0, 4, 4].forEach(float);
        return new Uint8Array(parts);
    };
    // What the drawing did between its defaults and units and the end giving back the state.
    const played = (bytes: Uint8Array): Array<string> => {
        const log: Array<string> = [];
        play(recording(log), bytes, 100, 100, 1);
        return log.slice(DEFAULTS(100, 100).length + 1, -1);
    };

    same(played(graded([0, 0, 10, 0], [[-0.5, 'red'], [0.5, 'no color'], [Number.NaN, 'lime'], [2, 'blue']])), [
        'createLinearGradient(0,0,10,0)', 'gradient.addColorStop(0,red)', 'gradient.addColorStop(1,blue)',
        'fillStyle=gradient', 'fillRect(0,0,4,4)',
    ], 'an offset outside 0 to 1 counts as the nearer end, and a stop without one or without a color is left out');

    same(played(graded([5, 5, 5, 5], [[1, 'lime'], [0, 'red'], [1, 'blue'], [1, 'no color']])), [
        'createLinearGradient(5,5,5,5)', 'gradient.addColorStop(1,lime)', 'gradient.addColorStop(0,red)',
        'gradient.addColorStop(1,blue)', 'fillStyle=blue', 'fillRect(0,0,4,4)',
    ], 'a gradient with its ends at one point fills with its last stop, as in SVG');

    same(played(graded([5, 5, 5, 5], [[0.5, 'no color']])), [
        'createLinearGradient(5,5,5,5)', 'fillStyle=gradient', 'fillRect(0,0,4,4)',
    ], 'and with nothing when it took no stop, as any gradient without stops');

    for (const ends of [[0, Number.NaN, 10, 0], [0, 0, Number.POSITIVE_INFINITY, 0]]) {
        same(played(graded(ends, [[0, 'red'], [1, 'blue']])), ['fillRect(0,0,4,4)'],
            `an end that is not a finite number leaves the fill style as it was: ${ends.join(',')}`);
    }

    same(played(graded([0, 0, 10, 0], [[0, 'red']], 1)), [
        'createLinearGradient(0,0,10,0)', 'gradient.addColorStop(0,red)', 'strokeStyle=gradient',
        'fillRect(0,0,4,4)',
    ], 'a gradient for strokes is the stroke style');
    same(played(graded([5, 5, 5, 5], [[1, 'blue']], 1)).filter((line) => line.startsWith('stroke')),
        ['strokeStyle=blue'], 'and with its ends at one point, its last stop is');
}

console.log("\n--- Test canvas: a drawing appended ---");
{
    // units: pixels, a red fill, then a drawing appended, filling a rectangle, and one more
    const rect = (x: number): Array<number> => {
        const bytes = new Uint8Array(17);
        bytes[0] = 7;
        [x, 0, 1, 1].forEach((value, index) => { new DataView(bytes.buffer).setFloat32(1 + 4 * index, value, true); });
        return [...bytes];
    };
    const bytes = new Uint8Array([0, 1, 3, 0, ...new TextEncoder().encode('red'), 18, ...rect(1), 19, ...rect(2)]);
    const log: Array<string> = [];
    play(recording(log), bytes, 100, 100, 1);
    same(log.slice(DEFAULTS(100, 100).length + 1), [
        'fillStyle=red',
        'save()', ...STYLES, 'fillRect(1,0,1,1)', 'restore()',
        'fillRect(2,0,1,1)',
        'restore()',
    ], 'a drawing appended starts from the defaults, and the state from before it comes back after it');
}

// units: pixels, then `ops`
const drawn = (...ops: Array<Array<number>>): Uint8Array => new Uint8Array([0, ...ops.flat()]);
const float = (...values: Array<number>): Array<number> => values.flatMap((value) => {
    const four = new Uint8Array(4);
    new DataView(four.buffer).setFloat32(0, value, true);
    return [...four];
});
const short = (value: string): Array<number> => {
    const bytes = new TextEncoder().encode(value);
    return [bytes.length & 255, bytes.length >> 8, ...bytes];
};
// What `bytes` did, played on `width` x `height` pixels at `ratio`, between its units and the
// end giving back the state.
const playing = (bytes: Uint8Array, width = 100, height = 100, ratio = 1): Array<string> => {
    const log: Array<string> = [];
    play(recording(log), bytes, width, height, ratio, () => null, () => null);
    return log.slice(DEFAULTS(width, height).length + 1, -1);
};

console.log("\n--- Test canvas: text ---");
{
    // A box of a unit, 100 device pixels each: a font of 10 CSS pixels is a tenth of a unit,
    // which a browser leaves out, so the text is written in device pixels.
    const box = [1, ...float(0, 0, 1, 1)];
    const log: Array<string> = [];
    play(recording(log), new Uint8Array([...box, 33, ...short('10px sans-serif'), 36, 0, ...short('A'),
        ...float(0.5, 0.5)]), 100, 100, 1);
    same(log.slice(DEFAULTS(100, 100).length + 1), [
        'font=0.1px sans-serif',
        'save()', 'translate(0.5,0.5)', 'scale(0.01,0.01)', 'font=10px sans-serif', 'fillText(A,0,0)', 'restore()',
        'restore()',
    ], 'text is as big as its font says, however small the units are');

    same(playing(drawn([36, 0, ...short('A'), ...float(Number.NaN, 0)])), [],
        'text at a place that is not a number is left out');
}

console.log("\n--- Test canvas: saves and restores ---");
{
    same(playing(drawn([21], [20], [20], [21])), ['save()', 'save()', 'restore()', 'restore()'],
        'a restore without a save does nothing, and a save left open is restored at the end');

    // Under a scale, a CSS pixel is fewer units, and back as many after the restore.
    same(playing(drawn([20], [24, ...float(4, 4)], [5, ...float(1)], [21], [5, ...float(1)]), 100, 100, 2), [
        'save()', 'scale(4,4)', 'lineWidth=0.25', 'restore()', 'lineWidth=1',
    ], 'sizes in CSS pixels follow the transform, and come back with a restore');
}

console.log("\n--- Test canvas: radial and conic gradients ---");
{
    const stops = [1, 0, ...float(1), ...short('blue')];
    same(playing(drawn([37, 0, ...float(0, 0, -1, 0, 0, 1), ...stops])), [],
        'a radial gradient with a radius below zero leaves the style as it was');
    same(playing(drawn([37, 1, ...float(5, 5, 2, 5, 5, 2), ...stops])), [
        'createRadialGradient(5,5,2,5,5,2)', 'gradient.addColorStop(1,blue)', 'strokeStyle=blue',
    ], 'and one of two circles that are one fills with its last stop');
    same(playing(drawn([38, 0, ...float(Number.NaN, 0, 0), ...stops])), [],
        'a conic gradient at an angle that is not a number leaves the style as it was');
}

console.log("\n--- Test canvas: paths and pixels ---");
{
    let thrown = '';
    try {
        playing(drawn([27, 0, ...[0, 0, 0, 0], ...[1, 0, 0, 0], 9]));
    } catch (error) {
        thrown = String(error);
    }
    assert(thrown.includes('unknown path command 9'), 'an unknown command of a path is an error');

    // An arc and a corner of a radius below zero, after SVG data.
    same(playing(drawn([28, ...[1, 0, 0, 0], 77, ...[2, 0, 0, 0], 4, ...float(1, 0, 1, 1, -1),
        5, ...float(0, 0, -2, 1, 0, 0, 1), 0])), ['stroke(path(svg:M A1,0,1,1,0 E0,0,0,1,0,0,1,false))'],
        'a radius below zero counts as zero, where the context would throw');

    same(playing(drawn([45, ...[1, 0, 0, 0], ...[1, 0, 0, 0], ...float(0, 0, 1, 1), 1, 2, 3, 4], [7, ...float(0, 0, 1, 1)])),
        ['fillRect(0,0,1,1)'], 'pixels nothing can be made of are left out, and the drawing goes on');
}

console.log("\n--- Test canvas: fitting the view box ---");
{
    const log: Array<string> = [];
    // Wider than the box: the height decides, and the box stands in the middle.
    play(recording(log), FIXTURE, 400, 200, 1, () => null, () => null);
    const units = log[DEFAULTS(400, 200).length];
    assert(units === 'setTransform(20,0,0,20,200,100)', `a wide canvas centers the box: ${units}`);
    // A CSS pixel is now a twentieth of a unit.
    assert(log.includes(`arc(-1,-2,0.2,0,${TAU})`), 'a radius in pixels follows the scale');
}

const pixels = (...values: Array<number>): Uint8Array => {
    // units: pixels, then a filled circle
    const bytes = new Uint8Array(2 + 4 * values.length);
    const data = new DataView(bytes.buffer);
    bytes[0] = 0;
    bytes[1] = 8;
    values.forEach((value, index) => data.setFloat32(2 + 4 * index, value, true));
    return bytes;
};

console.log("\n--- Test canvas: CSS pixels ---");
{
    const log: Array<string> = [];
    play(recording(log), pixels(10, 20, 3), 100, 100, 2);
    same(log, [
        ...DEFAULTS(100, 100),
        'setTransform(2,0,0,2,0,0)',
        'beginPath()', `arc(10,20,3,0,${TAU})`, 'fill()',
        'restore()',
    ], 'units are CSS pixels from the top left corner');
}

console.log("\n--- Test canvas: polygons of too few points ---");
{
    // units: pixels, then a filled and a stroked polygon of two points each
    const bytes = new Uint8Array(1 + 2 * (1 + 4 + 2 * 8));
    const data = new DataView(bytes.buffer);
    [13, 14].forEach((op, index) => {
        const at = 1 + index * (1 + 4 + 2 * 8);
        bytes[at] = op;
        data.setUint32(at + 1, 2, true);
        data.setFloat32(at + 5 + 8, 1, true);
    });
    const log: Array<string> = [];
    play(recording(log), bytes, 10, 10, 1);
    assert(!log.includes('fill()') && !log.includes('stroke()'), 'two points enclose nothing');
}

console.log("\n--- Test canvas: a bad operation ---");
{
    let thrown = '';
    try {
        play(recording([]), new Uint8Array([0, 200]), 10, 10, 1);
    } catch (error) {
        thrown = String(error);
    }
    assert(thrown.includes('unknown operation 200'), 'an unknown operation is an error');
}

console.log("\n--- Test canvas: size and resize ---");
{
    // On the page, 160 x 100 CSS pixels, unless it is as big as its bitmap.
    class FakeCanvas {
        public width = 300;
        public height = 150;
        public isConnected = true;
        public css: { width: number, height: number } | null = { width: 160, height: 100 };
        public readonly log: Array<string> = [];
        get clientWidth() { return this.isConnected ? this.css?.width ?? this.width : 0; }
        get clientHeight() { return this.isConnected ? this.css?.height ?? this.height : 0; }
        getContext() { return recording(this.log); }
    }

    // What the observer calls with the sizes it sees.
    const watchers: Array<(entries: Array<unknown>) => void> = [];
    const observed: Array<unknown> = [];
    const boxes: Array<unknown> = [];
    const unobserved: Array<unknown> = [];

    class FakeObserver {
        constructor(callback: (entries: Array<unknown>) => void) { watchers.push(callback); }
        observe(target: unknown, options?: { box?: string }) { observed.push(target); boxes.push(options?.box); }
        unobserve(target: unknown) { unobserved.push(target); }
    }

    const global = globalThis as unknown as Record<string, unknown>;
    global['HTMLCanvasElement'] = FakeCanvas;
    global['ResizeObserver'] = FakeObserver;
    const page = { devicePixelRatio: 2 };
    global['window'] = page;

    const resized = (canvas: FakeCanvas, width: number, height: number) => {
        watchers[0]?.([{ target: canvas, contentRect: { width, height } }]);
    };

    const canvases = new Canvases();
    // The end of a batch of DOM changes.
    const batchApplied = () => canvases.paintDrawn();

    // What `console.error` got while `run` ran.
    const logged = (run: () => void): Array<unknown> => {
        const error = console.error;
        const errors: Array<unknown> = [];
        console.error = (...args: Array<unknown>) => { errors.push(args); };
        try {
            run();
        } finally {
            console.error = error;
        }
        return errors;
    };

    const canvas = new FakeCanvas();
    const log = canvas.log;
    const drawing = pixels(10, 20, 3);

    canvases.draw(canvas as unknown as Element, drawing);
    assert(canvas.width === 300 && log.length === 0, 'drawn only once the batch is in place');
    batchApplied();
    assert(canvas.width === 320 && canvas.height === 200, 'the bitmap is the size on the screen times the pixel ratio');
    assert(log.includes(`arc(10,20,3,0,${TAU})`), 'drawn then');
    log.length = 0;
    batchApplied();
    assert(log.length === 0, 'and not again with the next batch');
    assert(observed.length === 1 && observed[0] === canvas, 'its size is watched');
    assert(boxes[0] === 'device-pixel-content-box', 'in device pixels, which a sharper screen changes too');

    // Whatever the batch the bytes came in does to them afterwards, the canvas keeps its own.
    drawing.fill(0);
    log.length = 0;
    canvas.css = { width: 50, height: 40 };
    resized(canvas, 50, 40);
    assert(canvas.width === 100 && canvas.height === 80, 'a new size makes a new bitmap');
    assert(log.includes('clearRect(0,0,100,80)') && log.includes(`arc(10,20,3,0,${TAU})`),
        'and the last drawing is drawn on it again');

    log.length = 0;
    canvas.css = { width: 500, height: 500 };
    canvases.draw(canvas as unknown as Element, pixels(1, 2, 3));
    batchApplied();
    assert(observed.length === 1, 'a canvas is watched once however often it is drawn');
    assert(canvas.width === 100 && log.includes('clearRect(0,0,100,80)'),
        'the size seen last is used, without measuring again');

    // The pixels the page's ratio says, whatever the browser counts on its screen.
    log.length = 0;
    canvas.css = { width: 75.6, height: 40 };
    watchers[0]?.([{ target: canvas, contentRect: { width: 75.6, height: 40 }, devicePixelContentBoxSize: [{ inlineSize: 76, blockSize: 40 }] }]);
    assert(canvas.width === 151 && canvas.height === 80, `the CSS size times the ratio: ${canvas.width}x${canvas.height}`);
    assert(log.includes('clearRect(0,0,151,80)'), 'and the drawing on it');

    // A browser that watches only the CSS size tells nothing when just the ratio changes.
    log.length = 0;
    page.devicePixelRatio = 1;
    canvases.draw(canvas as unknown as Element, pixels(1, 2, 3));
    batchApplied();
    assert(canvas.width === 151 && log.includes('setTransform(2,0,0,2,0,0)'),
        'a drawing goes on at the ratio its bitmap was sized by');
    page.devicePixelRatio = 2;

    canvases.forget(canvas as unknown as Element);
    assert(unobserved.length === 1 && unobserved[0] === canvas, 'a canvas gone is not watched any more');
    log.length = 0;
    resized(canvas, 10, 10);
    assert(log.length === 0 && canvas.width === 151, 'nor drawn again');

    let thrown = '';
    try {
        canvases.draw({} as Element, pixels(1, 2, 3));
    } catch (error) {
        thrown = String(error);
    }
    assert(thrown.includes('not a canvas'), 'a drawing for anything else is an error');

    // A drawing comes in the batch that makes its canvas, before the canvas is on the page.
    const coming = new FakeCanvas();
    coming.isConnected = false;
    canvases.draw(coming as unknown as Element, pixels(10, 20, 3));
    batchApplied();
    assert(coming.width === 300 && coming.height === 150 && coming.log.length === 0,
        'a canvas off the page is neither measured nor drawn');
    coming.isConnected = true;
    resized(coming, 160, 100);
    assert(coming.width === 320 && coming.log.includes(`arc(10,20,3,0,${TAU})`),
        'the observer draws it once it has a size');

    // Hidden, a canvas has no size: it keeps its bitmap until it has one again.
    coming.log.length = 0;
    resized(coming, 0, 0);
    assert(coming.width === 320 && coming.height === 200 && coming.log.length === 0,
        'a canvas of no size keeps its bitmap');

    // Without a size in CSS a canvas is as big as its bitmap: at a ratio of 2 every drawing
    // would make it twice as big.
    const loose = new FakeCanvas();
    loose.css = null;
    canvases.draw(loose as unknown as Element, pixels(10, 20, 3));
    batchApplied();
    assert(loose.width === 300 && loose.height === 150, `it keeps its size: ${loose.width}x${loose.height}`);
    assert(loose.log.includes('setTransform(1,0,0,1,0,0)') && loose.log.includes('clearRect(0,0,300,150)'),
        'drawn a pixel to a CSS pixel');
    resized(loose, 300, 150);
    canvases.draw(loose as unknown as Element, pixels(10, 20, 3));
    batchApplied();
    assert(loose.width === 300 && loose.height === 150, 'and keeps it');

    // A drawing that fails leaves the other canvases to their sizes.
    const broken = new FakeCanvas();
    const fine = new FakeCanvas();
    canvases.draw(broken as unknown as Element, new Uint8Array([0, 200]));
    canvases.draw(fine as unknown as Element, pixels(10, 20, 3));
    const failed = logged(batchApplied);
    assert(failed.length === 1 && String(failed[0]).includes('unknown operation 200'),
        'a drawing that fails is logged');
    assert(fine.width === 320 && fine.log.includes(`arc(10,20,3,0,${TAU})`),
        'and the next canvas of the batch is drawn');
    broken.css = fine.css = { width: 40, height: 30 };
    const errors = logged(() => watchers[0]?.([
        { target: broken, contentRect: { width: 40, height: 30 } },
        { target: fine, contentRect: { width: 40, height: 30 } },
    ]));
    assert(errors.length === 1 && fine.width === 80 && fine.height === 60,
        'a drawing that fails on a new size is logged, and the next canvas gets its own');

    // In the first batch, a canvas is on the page before the styles the app made: until the
    // batch is in place, CSS gives it no size.
    const styled = new FakeCanvas();
    styled.css = null;
    canvases.draw(styled as unknown as Element, pixels(10, 20, 3));
    styled.css = { width: 160, height: 100 };
    batchApplied();
    assert(styled.width === 320 && styled.height === 200,
        `a canvas drawn in the batch that styles it gets the size of its styles: ${styled.width}x${styled.height}`);

    const gone = new FakeCanvas();
    canvases.draw(gone as unknown as Element, pixels(10, 20, 3));
    canvases.forget(gone as unknown as Element);
    batchApplied();
    assert(gone.width === 300 && gone.log.length === 0, 'a canvas removed in the batch that drew it is not drawn');
}

console.log("\n--- Test canvas: loading images ---");
{
    class FakeCanvas {
        public width = 300;
        public height = 150;
        public isConnected = true;
        public readonly log: Array<string> = [];
        get clientWidth() { return 160; }
        get clientHeight() { return 100; }
        getContext() { return recording(this.log); }
    }

    // An image the test loads or fails by hand.
    class FakeImage {
        static made: Array<FakeImage> = [];
        public onload: (() => void) | null = null;
        public onerror: (() => void) | null = null;
        public complete = false;
        public naturalWidth = 0;
        public naturalHeight = 0;
        public src = '';
        get name() { return this.src; }
        constructor() { FakeImage.made.push(this); }
        load() { this.complete = true; this.naturalWidth = 32; this.naturalHeight = 16; this.onload?.(); }
        fail() { this.complete = true; this.onerror?.(); }
    }

    const global = globalThis as unknown as Record<string, unknown>;
    global['HTMLCanvasElement'] = FakeCanvas;
    global['Image'] = FakeImage;
    global['ResizeObserver'] = undefined;
    global['window'] = { devicePixelRatio: 1 };

    // units: pixels, then the part 0, 0, 32 x 16 of the image at `url` into 10, 20, 32 x 16
    const image = (url: string): Uint8Array => {
        const name = new TextEncoder().encode(url);
        const bytes = new Uint8Array(1 + 1 + 2 + name.length + 8 * 4);
        const data = new DataView(bytes.buffer);
        bytes[1] = 15;
        data.setUint16(2, name.length, true);
        bytes.set(name, 4);
        [0, 0, 32, 16, 10, 20, 32, 16].forEach((value, index) => {
            data.setFloat32(4 + name.length + 4 * index, value, true);
        });
        return bytes;
    };
    const drew = (canvas: FakeCanvas, url: string) =>
        canvas.log.includes(`drawImage(${url},0,0,32,16,10,20,32,16)`);

    const canvases = new Canvases();
    const draw = (canvas: FakeCanvas, bytes: Uint8Array) => {
        canvases.draw(canvas as unknown as Element, bytes);
        canvases.paintDrawn();
    };

    const first = new FakeCanvas();
    draw(first, image('atlas.webp'));
    assert(FakeImage.made.length === 1 && FakeImage.made[0]?.src === 'atlas.webp', 'the image is loaded');
    assert(first.log.length > 0 && !drew(first, 'atlas.webp'), 'the canvas is drawn without it meanwhile');

    const second = new FakeCanvas();
    draw(second, image('atlas.webp'));
    assert(FakeImage.made.length === 1, 'an image is loaded once, whoever asks for it');

    const gone = new FakeCanvas();
    draw(gone, image('atlas.webp'));
    canvases.forget(gone as unknown as Element);
    gone.log.length = 0;

    FakeImage.made[0]?.load();
    assert(drew(first, 'atlas.webp') && drew(second, 'atlas.webp'), 'the canvases waiting are drawn again with it');
    assert(gone.log.length === 0, 'but not a canvas gone meanwhile');

    const third = new FakeCanvas();
    draw(third, image('atlas.webp'));
    assert(drew(third, 'atlas.webp') && FakeImage.made.length === 1, 'an image loaded is drawn at once');

    // An image that fails to load.
    const broken = new FakeCanvas();
    draw(broken, image('missing.webp'));
    const error = console.error;
    const errors: Array<unknown> = [];
    console.error = (...args: Array<unknown>) => { errors.push(args); };
    try {
        FakeImage.made[1]?.fail();
    } finally {
        console.error = error;
    }
    assert(errors.length === 1 && String(errors[0]).includes('missing.webp'), 'an image that fails is logged');
    broken.log.length = 0;
    draw(broken, image('missing.webp'));
    assert(broken.log.length > 0 && !drew(broken, 'missing.webp') && FakeImage.made.length === 2,
        'and left out, without loading it again');

    // An image loaded beforehand.
    canvases.preload('large.webp');
    assert(FakeImage.made.length === 3 && FakeImage.made[2]?.src === 'large.webp', 'an image asked for beforehand is loaded');
    canvases.preload('large.webp');
    canvases.preload('atlas.webp');
    assert(FakeImage.made.length === 3, 'once, and not again if a drawing loaded it');
    const early = new FakeCanvas();
    draw(early, image('large.webp'));
    assert(!drew(early, 'large.webp'), 'a drawing asking for it before it comes is drawn without it');
    FakeImage.made[2]?.load();
    assert(drew(early, 'large.webp'), 'and again with it');
    const later = new FakeCanvas();
    draw(later, image('large.webp'));
    assert(drew(later, 'large.webp') && FakeImage.made.length === 3, 'a drawing asking for it once it came has it at once');

    // Told what became of an image loaded beforehand.
    const answers: Array<string> = [];
    const told = (name: string) => (answer: ImageLoaded) => { answers.push(`${name} ${JSON.stringify(answer)}`); };
    canvases.preload('told.webp', told('first'));
    canvases.preload('told.webp', told('second'));
    assert(FakeImage.made.length === 4 && answers.length === 0, 'who waits for an image is told nothing while it loads');
    FakeImage.made[3]?.load();
    same(answers, ['first {"Loaded":{"width":32,"height":16}}', 'second {"Loaded":{"width":32,"height":16}}'],
        'and of its size once it comes, each of them once');
    canvases.preload('missing.webp', told('broken'));
    canvases.preload('torn.webp', told('torn'));
    const silenced = console.error;
    console.error = () => undefined;
    try {
        FakeImage.made[4]?.fail();
    } finally {
        console.error = silenced;
    }
    canvases.preload('told.webp', told('late'));
    assert(answers.length === 3 && answers[2] === 'torn "Failed"' && FakeImage.made.length === 5,
        'of an image that fails as failed, and of one there already not in the call');
    queueMicrotask(() => {
        same(answers.slice(3).sort(), ['broken "Failed"', 'late {"Loaded":{"width":32,"height":16}}'],
            'but right after it, failed or of its size');
    });

    // Of the images no drawing uses any more, two are kept here.
    const few = new Canvases(2);
    const drawFew = (canvas: FakeCanvas, url: string) => {
        few.draw(canvas as unknown as Element, image(url));
        few.paintDrawn();
    };
    const made = (url: string) => FakeImage.made.filter((one) => one.src === url).length;
    const moving = new FakeCanvas();
    const through = (...urls: Array<string>) => { urls.forEach((url) => { drawFew(moving, url); }); };

    through('u1', 'u2', 'u3', 'u4');
    drawFew(moving, 'u3');
    assert(made('u3') === 1, 'an image no drawing uses any more is kept, among the last few');
    drawFew(moving, 'u1');
    assert(made('u1') === 2, 'an older one is let go, and loads again when a drawing asks for it');

    const still = new FakeCanvas();
    drawFew(still, 's1');
    through('s1', 'm1', 'm2', 'm3');
    drawFew(still, 's1');
    assert(made('s1') === 1, 'an image another drawing still uses is never let go');

    few.preload('p1');
    through('n1', 'n2', 'n3', 'p1');
    assert(made('p1') === 1, 'an image loaded beforehand is kept until a drawing asks for it');
    through('r1', 'r2');
    few.preload('r1');
    through('r3', 'r4', 'r5', 'r1');
    assert(made('r1') === 1, 'and so is one no drawing used any more, loaded beforehand again');

    // Taken by a texture (see `WebGls`), which needs it no more.
    few.preload('t1');
    few.release('t1');
    through('t2', 't3', 't4');
    drawFew(moving, 't1');
    assert(made('t1') === 2, 'an image loaded beforehand that a texture took is let go as the others');
    const showing = new FakeCanvas();
    drawFew(showing, 'd1');
    few.release('d1');
    through('d2', 'd3', 'd4');
    drawFew(showing, 'd1');
    assert(made('d1') === 1, 'but not one a drawing uses');
    few.release('nowhere.webp');
    assert(made('nowhere.webp') === 0, 'and one never loaded is not loaded for it');

    const closed = new FakeCanvas();
    drawFew(closed, 'g1');
    few.forget(closed as unknown as Element);
    through('o1', 'o2', 'o3', 'g1');
    assert(made('g1') === 2, 'the images of a canvas gone are let go as the others');

    // Let go while it loads, and asked for again before it comes.
    const toldOf: Array<ImageLoaded> = [];
    few.preload('w1', (answer) => { toldOf.push(answer); });
    through('w1', 'w2', 'w3', 'w4', 'w5');
    FakeImage.made.find((one) => one.src === 'w1')?.load();
    assert(toldOf.length === 1 && made('w1') === 1, 'an image somebody waits for is not let go while it loads');

    const waiting = new FakeCanvas();
    drawFew(waiting, 'l1');
    const letGo = FakeImage.made.find((one) => one.src === 'l1');
    ['q1', 'q2', 'q3', 'l1'].forEach((url) => { drawFew(waiting, url); });
    waiting.log.length = 0;
    letGo?.load();
    assert(made('l1') === 2 && waiting.log.length === 0,
        'an image let go while it loads draws nothing when it comes');
    FakeImage.made.filter((one) => one.src === 'l1')[1]?.load();
    assert(drew(waiting, 'l1'), 'and the one loading anew is drawn when it comes');
}

console.log("\n--- Test canvas: fonts that load ---");
{
    class FakeCanvas {
        public width = 300;
        public height = 150;
        public isConnected = true;
        public readonly log: Array<string> = [];
        get clientWidth() { return 160; }
        get clientHeight() { return 100; }
        getContext() { return recording(this.log); }
    }

    // What `loadingdone` of `document.fonts` calls.
    const loaded: Array<() => void> = [];
    const global = globalThis as unknown as Record<string, unknown>;
    global['HTMLCanvasElement'] = FakeCanvas;
    global['ResizeObserver'] = undefined;
    global['window'] = { devicePixelRatio: 1 };
    global['document'] = {
        fonts: { addEventListener: (_type: string, listener: () => void) => { loaded.push(listener); } },
    };

    const canvases = new Canvases();
    const draw = (canvas: FakeCanvas, bytes: Uint8Array) => {
        canvases.draw(canvas as unknown as Element, bytes);
        canvases.paintDrawn();
    };
    const fontsLoaded = () => { loaded.forEach((listener) => { listener(); }); };

    const words = drawn([36, 0, ...short('A'), ...float(1, 2)]);
    const shapes = drawn([7, ...float(0, 0, 1, 1)]);

    const writing = new FakeCanvas();
    const drawing = new FakeCanvas();
    const gone = new FakeCanvas();
    draw(writing, words);
    draw(drawing, shapes);
    draw(gone, words);
    canvases.forget(gone as unknown as Element);
    assert(loaded.length === 1, 'the fonts are listened to once text is written');

    for (const canvas of [writing, drawing, gone]) {
        canvas.log.length = 0;
    }
    fontsLoaded();
    assert(writing.log.includes('fillText(A,0,0)'), 'a canvas that wrote text is drawn again when a font loads');
    assert(drawing.log.length === 0 && gone.log.length === 0, 'but not one without text, nor one gone');

    draw(writing, shapes);
    writing.log.length = 0;
    fontsLoaded();
    assert(writing.log.length === 0, 'nor one whose last drawing has no text any more');

    draw(drawing, words);
    draw(writing, words);
    assert(loaded.length === 1, 'and the fonts are listened to once');
}
