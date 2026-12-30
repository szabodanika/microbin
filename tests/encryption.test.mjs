// Tests of the browser-side encryption, run with: node --test tests/
// The legacy ciphertexts were produced by the aes.js code older versions shipped.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createContext, runInContext } from "node:vm";

const ASSETS = new URL("../templates/assets/", import.meta.url);
// the scripts run as in a page: browser globals only, so that the Argon2
// bundle loads its embedded WebAssembly instead of looking for a Node file
const page = createContext({
    atob, btoa, crypto, TextEncoder, TextDecoder, WebAssembly, setTimeout, console,
});
page.self = page.window = page;
for (const script of ["argon2-bundled-1.18.0.min.js", "encryption.js"]) {
    runInContext(readFileSync(new URL(script, ASSETS), "utf8"), page);
}
const { newSecret, openSecret, toBase64, fromBase64 } = page;

const PASSWORD = "pw é";
const TEXT = "secret text é 🙂";
const FILE = Uint8Array.from({ length: 1000 }, (_, i) => i % 256);

const LEGACY_PASSWORD = "legacy pass";
const LEGACY_RANDOM_KEY = "abc123randomkey0";
const LEGACY_ENCRYPTED_KEY = "b21373e692a124f5c8a4ba84cbf32903c29aef";
const LEGACY_TEXT = "old secret text é";
const LEGACY_TEXT_HEX = "bc1d74f7d3f735e6c3b4f59dc5ee241320038547ed";
const LEGACY_FILE = "old secret file bytes, longer than one AES block";
const LEGACY_FILE_HEX =
    "bc1d74f7d3f735e6c3b4f58fc9fa351381d3d012d51dd5c17b30b101d01c32de5a8696e81b124c3e56c5dee3df063052";

test("a new upload opens again with its password only", async () => {
    const created = await newSecret(PASSWORD);
    const text = await created.encryptText(TEXT);
    const file = await created.encryptBytes(FILE);

    const opened = await openSecret(PASSWORD, created.kdfParams);
    assert.equal(opened.serverPassword, created.serverPassword);
    assert.equal(await opened.decryptText(text), TEXT);
    // copied: the page's arrays are of another JavaScript realm
    assert.deepEqual(Uint8Array.from(await opened.decryptBytes(file)), FILE);

    const wrong = await openSecret(`${PASSWORD}!`, created.kdfParams);
    assert.notEqual(wrong.serverPassword, created.serverPassword);
    await assert.rejects(wrong.decryptText(text));
});

test("salt and IV are fresh every time, and tampering is detected", async () => {
    const first = await newSecret(PASSWORD);
    const second = await newSecret(PASSWORD);
    assert.notEqual(first.kdfParams, second.kdfParams);
    assert.notEqual(first.serverPassword, second.serverPassword);
    assert.notEqual(await first.encryptText(TEXT), await first.encryptText(TEXT));

    const sealed = fromBase64(await first.encryptText(TEXT));
    sealed[sealed.length - 1] ^= 1;
    await assert.rejects(first.decryptText(toBase64(sealed)));
});

test("an upload of an older version still opens, files with every byte", async () => {
    const opened = await openSecret(LEGACY_PASSWORD, LEGACY_ENCRYPTED_KEY);
    assert.equal(opened.serverPassword, LEGACY_RANDOM_KEY);
    assert.equal(await opened.decryptText(LEGACY_TEXT_HEX), LEGACY_TEXT);

    const stored = new TextEncoder().encode(LEGACY_FILE_HEX);
    const file = await opened.decryptBytes(stored);
    assert.equal(new TextDecoder().decode(file), LEGACY_FILE);
});

test("an older upload rejects a wrong password", async () => {
    await assert.rejects(openSecret("wrong pass", LEGACY_ENCRYPTED_KEY));
});
