// What sends a form with files, and what tells how much of a body has gone. The files and the
// decoding of the answer stay with the caller, `fetchExec`.

import type { FormPart } from "./files";

/// A `multipart/form-data` body of `parts`, with the files `file` gives by their numbers, or
/// slices of them, under their names.
export const formData = (parts: Array<FormPart>, file: (id: number) => File | undefined): FormData => {
    const data = new FormData();

    for (const part of parts) {
        if ('Text' in part) {
            data.append(part.Text.name, part.Text.value);
            continue;
        }

        const { name, file: id, start, end } = part.File;
        const picked = file(id);
        if (picked === undefined) {
            throw new Error(`The file ${id} of the form ${name} is gone`);
        }

        // A slice goes with the type of the file, as the whole file does - without it, as
        // `application/octet-stream`
        const blob = start === null ? picked : picked.slice(start, end ?? picked.size, picked.type);
        data.append(name, blob, picked.name);
    }

    return data;
};

/// How much of the body went, as `UploadProgress` in Rust.
export type UploadProgress = { sent: number, total: number };

/// The answer, not decoded yet, or why there is none.
export type Answer = { status: number, contentType: string | null, text: string } | { error: string };

/// `fetch` can't tell how much of the body it has sent, nor that it stopped going, `XMLHttpRequest`
/// can. `progress` hears each step of the upload. After `idleTimeout` milliseconds with no byte
/// going up nor coming in - the wait for the answer included - the request is given up.
export const sendWithProgress = (
    method: string,
    url: string,
    headers: Array<{ k: string, v: string }>,
    body: string | FormData | undefined,
    progress: ((sent: UploadProgress) => void) | null,
    idleTimeout: number | null,
): Promise<Answer> => new Promise((resolve) => {
    const xhr = new XMLHttpRequest();
    xhr.open(method, url);
    for (const { k, v } of headers) {
        xhr.setRequestHeader(k, v);
    }

    let timer: ReturnType<typeof setTimeout> | undefined;
    const settle = (answer: Answer) => {
        clearTimeout(timer);
        resolve(answer);
    };
    // Each byte going up or coming in winds the clock back
    const moved = () => {
        if (idleTimeout === null) {
            return;
        }
        clearTimeout(timer);
        timer = setTimeout(() => {
            settle({ error: `Nothing went or came for ${idleTimeout} ms` });
            xhr.abort();
        }, idleTimeout);
    };

    // A listener of the upload, even one only winding the clock back, makes a request to another
    // origin checked with the server first (CORS preflight)
    xhr.upload.onprogress = (event) => {
        moved();
        progress?.({ sent: event.loaded, total: event.total });
    };
    // The answer's headers and each piece of its body
    xhr.onreadystatechange = moved;
    xhr.onload = () => {
        settle({ status: xhr.status, contentType: xhr.getResponseHeader('Content-Type'), text: xhr.responseText });
    };
    const failed = (error: string) => () => {
        settle({ error });
    };
    xhr.onerror = failed('Network error');
    xhr.onabort = failed('Aborted');
    xhr.ontimeout = failed('Timeout');

    xhr.send(body ?? null);
    moved();
});
