// Files picked into a file input, kept for wasm, and the forms sending them - whole or a slice -
// with an upload that tells how much has gone.

import { BrowserFiles } from "./files";
import { formData, sendWithProgress, UploadProgress } from "./upload";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

/// A file input of the page, with what is picked into it
class FakeInput {
    constructor(public files: Array<File> | null) {}
}

// The page's class, which node lacks
(globalThis as any).HTMLInputElement = FakeInput;

const notes = new File(['Ala ma kota'], 'notes.txt', { type: 'text/plain' });

function testFilesOfAnInput() {
    const files = new BrowserFiles();

    const picked = files.of(new FakeInput([notes, new File(['x'], 'x.bin')]));
    assert(picked.length === 2, "both picked files are kept");
    assert(picked[0]?.name === 'notes.txt' && picked[0].size === 11 && picked[0].mime === 'text/plain',
        "a file comes with its name, size and type");
    assert(picked[0]?.id !== picked[1]?.id, "each file under a number of its own");

    assert(files.of({ files: [notes] }).length === 0, "an element of another kind has none");
    assert(files.of(new FakeInput(null)).length === 0, "an input with nothing picked has none");
}

async function testFormOfTextAndFiles() {
    const files = new BrowserFiles();
    const id = files.keep(notes).id;

    const data = formData([
        { Text: { name: 'title', value: 'Zażółć gęślą jaźń' } },
        { File: { name: 'whole', file: id, start: null, end: null } },
        { File: { name: 'slice', file: id, start: 4, end: 7 } },
        { File: { name: 'tail', file: id, start: 7, end: 100 } },
    ], (id) => files.get(id));

    assert(data.get('title') === 'Zażółć gęślą jaźń', "a text field goes as it is");

    const whole = data.get('whole');
    assert(whole instanceof File && whole.name === 'notes.txt' && await whole.text() === 'Ala ma kota',
        "a whole file goes under its name");

    const slice = data.get('slice');
    assert(slice instanceof File && slice.name === 'notes.txt' && await slice.text() === 'ma ',
        "a slice goes with the bytes of its range, under the name of the file");
    assert(slice instanceof File && slice.type === 'text/plain',
        "a slice goes with the type of the file, as the whole file does");

    const tail = data.get('tail');
    assert(tail instanceof File && await tail.text() === 'kota', "a range past the end stops at the end");
}

function testReleasedFileIsGone() {
    const files = new BrowserFiles();
    const id = files.keep(notes).id;
    files.release(id);

    let error = '';
    try {
        formData([{ File: { name: 'file', file: id, start: null, end: null } }], (id) => files.get(id));
    } catch (err) {
        error = String(err);
    }
    assert(error.includes(`${id}`), "a form with a released file fails, naming it");
}

/// `XMLHttpRequest` sending a body in two steps and answering `status` with `body`
class FakeXhr {
    static last: FakeXhr | null = null;
    method = '';
    url = '';
    headers: Array<[string, string]> = [];
    sent: unknown = undefined;
    status = 0;
    responseText = '';
    contentType: string | null = null;
    upload: { onprogress: ((event: { loaded: number, total: number }) => void) | null } = { onprogress: null };
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    onabort: (() => void) | null = null;
    ontimeout: (() => void) | null = null;

    constructor() {
        FakeXhr.last = this;
    }

    open(method: string, url: string) {
        this.method = method;
        this.url = url;
    }

    setRequestHeader(name: string, value: string) {
        this.headers.push([name, value]);
    }

    getResponseHeader(name: string): string | null {
        return name === 'Content-Type' ? this.contentType : null;
    }

    send(body: unknown) {
        this.sent = body;
    }

    answer(steps: Array<number>, total: number, status: number, contentType: string, body: string) {
        for (const loaded of steps) {
            this.upload.onprogress?.({ loaded, total });
        }
        this.status = status;
        this.contentType = contentType;
        this.responseText = body;
        this.onload?.();
    }
}

// The browser's class, which node lacks
(globalThis as any).XMLHttpRequest = FakeXhr;

const headers = [{ k: 'Accept', v: 'application/json' }];

async function testProgressAndAnswer() {
    const seen: Array<UploadProgress> = [];
    const form = new FormData();
    const response = sendWithProgress('POST', '/upload', headers, form, (progress) => seen.push(progress));

    const xhr = FakeXhr.last;
    assert(xhr !== null && xhr.method === 'POST' && xhr.url === '/upload', "the request goes where it's sent");
    assert(xhr?.headers[0]?.[0] === 'Accept' && xhr.headers[0][1] === 'application/json', "with its headers");
    assert(xhr?.sent === form, "with its body");

    xhr?.answer([100, 250], 250, 200, 'application/json', '{"received":250}');
    const answer = await response;

    assert(seen.length === 2 && seen[0]?.sent === 100 && seen[1]?.sent === 250 && seen[1].total === 250,
        "each step of the upload is told");
    assert('status' in answer && answer.status === 200 && answer.contentType === 'application/json'
        && answer.text === '{"received":250}', "the answer comes with its status, type and text");
}

async function testNetworkError() {
    const response = sendWithProgress('POST', '/upload', headers, undefined, () => {});
    FakeXhr.last?.onerror?.();
    const answer = await response;
    assert('error' in answer, "a broken connection is an error");
}

async function main() {
    console.log("\n--- Test files of an input ---");
    testFilesOfAnInput();

    console.log("\n--- Test forms ---");
    await testFormOfTextAndFiles();
    testReleasedFileIsGone();

    console.log("\n--- Test upload with progress ---");
    await testProgressAndAnswer();
    await testNetworkError();
}

void main();
