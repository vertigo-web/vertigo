import { JsJsonType, parseJson, stringifyJson } from "../../jsjson";
import { ModuleControllerType } from "../../wasm_init";
import { ExportType } from "../../wasm_module";
import { CallbackId } from "../types";
import type { BrowserFiles, FormPart } from "./files";
import { formData, sendWithProgress, UploadProgress } from "./upload";

export interface FetchRequestType {
    method: string,
    url: string,
    headers: Array<{ k: string, v: string }>,
    body: 'None' | {
        Data: {
            data: JsJsonType
        }
    } | {
        Form: {
            parts: Array<FormPart>
        }
    }
}

type FetchResponseContent = {
    Text: string
} | {
    Json: JsJsonType,
};

type FetchResponseType = {
    Ok: {
        status: number,
        response: FetchResponseContent,
    }
} | {
    Err: {
        message: string,
    }
};

const getHeaders = (headers: Array<{ k: string, v: string }>): Record<string, string> => {
    const result: Record<string, string> = {};

    for (const { k, v } of headers) {
        result[k] = v;
    }

    return result;
};

const getBody = (body: FetchRequestType['body'], files: BrowserFiles): string | FormData | undefined => {
    if (body === 'None') {
        return undefined;
    }

    if ('Form' in body) {
        return formData(body.Form.parts, (id) => files.get(id));
    }

    return stringifyJson(body.Data.data);
};

// 204/205 carry no body, and any other response with an empty body
// would crash response.json(). Treat both as Json: null so the caller
// sees a successful response with the real status code.
export const parseJsonBody = (bodyText: string): JsJsonType | null =>
    bodyText.length === 0 ? null : parseJson(bodyText);

const isTextPlain = (contentType: string | null): boolean =>
    contentType?.split(';')[0]?.trim().toLowerCase() === 'text/plain';

// A body that isn't JSON falls back to Text rather than failing.
// Mirrors `decode_body` in vertigo-cli's SSR fetch.
export const decodeBody = (contentType: string | null, bodyText: string): FetchResponseContent => {
    if (isTextPlain(contentType)) {
        return { Text: bodyText };
    }

    try {
        return { Json: parseJsonBody(bodyText) };
    } catch {
        return { Text: bodyText };
    }
};

const processResponse = async (response: Response): Promise<FetchResponseType> => {
    const status = response.status;
    const contentType = response.headers.get("Content-Type");

    try {
        return {
            Ok: {
                status,
                response: decodeBody(contentType, await response.text()),
            }
        };
    } catch (error) {
        return {
            Err: {
                message: String(error),
            }
        };
    }
};


export const fetchExec = async (
    getWasm: () => ModuleControllerType<ExportType>,
    callback_id: CallbackId,
    request: FetchRequestType,
    progress_id: CallbackId | null,
    idle_timeout: number | null,
    files: BrowserFiles,
): Promise<void> => {
    const wasm = getWasm();

    const send = (response: FetchResponseType) => {
        wasm.wasmCommand({
            'FetchExecResponse': {
                response,
                callback: callback_id,
            }
        });
    };

    try {
        const body = getBody(request.body, files);

        if (progress_id === null && idle_timeout === null) {
            const response = await fetch(request.url, {
                method: request.method,
                headers: getHeaders(request.headers),
                body,
            });

            send(await processResponse(response));
            return;
        }

        // How much of the body has gone, and that nothing moves any more, which only
        // `XMLHttpRequest` tells
        const progress = progress_id === null ? null : (value: UploadProgress) => {
            wasm.wasmCommand({ CallbackCall: { callback_id: progress_id, value } });
        };
        const answer = await sendWithProgress(
            request.method, request.url, request.headers, body, progress, idle_timeout,
        );
        send('error' in answer
            ? { Err: { message: answer.error } }
            : { Ok: { status: answer.status, response: decodeBody(answer.contentType, answer.text) } });
    } catch (err) {
        console.error('fetch error (1)', err);
        const responseMessage = new String(err).toString();

        send({
            'Err': {
                message: responseMessage
            }
        });
    }
};


