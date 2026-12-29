// Test-only, see `fake_websocket.ts`.
//
// Writes a batch as `encode_dom_commands` of `crates/vertigo/src/dev/command_wire.rs` does.
// `dom_wire.test.ts` holds it to the bytes of that encoder.

import type { CommandType } from "../api/command/dom/dom";
import { Tag } from "../api/command/dom/dom_wire";

/// The fields of a command have to be in the order of `CommandType`, which is the one they are
/// written in.
export const encodeCommands = (commands: Array<CommandType>): Uint8Array => {
    const names: Array<string> = [];

    const varint = (value: number): Array<number> =>
        value < 128 ? [value] : [value % 128 + 128, ...varint(Math.floor(value / 128))];
    const bytes = (value: Uint8Array) => [...varint(value.length), ...value];
    const string = (value: string) => bytes(new TextEncoder().encode(value));
    const name = (value: string) => {
        if (!names.includes(value)) {
            names.push(value);
        }
        return varint(names.indexOf(value));
    };

    const fields: Record<string, (value: any) => Array<number>> = {
        id: varint,
        parent: varint,
        child: varint,
        ref_id: (value) => varint(value ?? 0),
        callback_id: varint,
        name,
        event_name: string,
        value: string,
        selector: (value) => value === null ? [0] : [1, ...string(value)],
        drawing: bytes,
        commands: bytes,
    };

    const body = commands.flatMap((command) => Object.entries(command).flatMap(([key, body]) => [
        Tag[key as keyof typeof Tag],
        ...Object.entries(body).flatMap(([field, value]) => fields[field]!(value)),
    ]));

    return new Uint8Array([...varint(names.length), ...names.flatMap(string), ...body]);
};
