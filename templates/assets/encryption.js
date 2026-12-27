// Client-side ("secret") encryption. New uploads use Argon2id and AES-256-GCM.
// Uploads of older versions (AES-CTR with a fixed counter) can still be opened,
// but are never created any more.

const ARGON2_TIME = 3;
const ARGON2_MEMORY_KIB = 128 * 1024;
const ARGON2_PARALLELISM = 4;
const SALT_BYTES = 16;
const IV_BYTES = 12;
const AES_KEY_BYTES = 32;
// one derivation yields the encryption key and the password the server sees
const DERIVED_BYTES = 2 * AES_KEY_BYTES;
// older uploads: hex ciphertext, key padded with '#', text marked with a suffix
const LEGACY_PADDING = "#";
const LEGACY_SUFFIX = "!0K";
const LEGACY_PARAMS = /^[0-9a-f]+$/;

/** WebCrypto only exists on HTTPS and on localhost. */
function canEncryptInThisBrowser() {
    return Boolean(globalThis.crypto && globalThis.crypto.subtle);
}

function toBase64(bytes) {
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary);
}

function fromBase64(text) {
    return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

function fromHex(text) {
    return Uint8Array.from(text.match(/../g) || [], (pair) => parseInt(pair, 16));
}

async function deriveSecretKeys(password, params) {
    const { hash } = await argon2.hash({
        pass: password,
        salt: fromBase64(params.salt),
        time: params.time,
        mem: params.mem,
        parallelism: params.parallelism,
        hashLen: DERIVED_BYTES,
        type: argon2.ArgonType.Argon2id,
    });
    const key = await crypto.subtle.importKey(
        "raw", hash.slice(0, AES_KEY_BYTES), "AES-GCM", false, ["encrypt", "decrypt"]);
    return { key, serverPassword: toBase64(hash.slice(AES_KEY_BYTES)) };
}

function currentSecret(key, serverPassword, kdfParams) {
    const encryptBytes = async (bytes) => {
        const iv = crypto.getRandomValues(new Uint8Array(IV_BYTES));
        const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, bytes);
        const sealed = new Uint8Array(IV_BYTES + ciphertext.byteLength);
        sealed.set(iv);
        sealed.set(new Uint8Array(ciphertext), IV_BYTES);
        return sealed;
    };
    const decryptBytes = async (sealed) => new Uint8Array(await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: sealed.slice(0, IV_BYTES) }, key, sealed.slice(IV_BYTES)));
    return {
        kdfParams,
        serverPassword,
        encryptBytes,
        decryptBytes,
        encryptText: async (text) => toBase64(await encryptBytes(new TextEncoder().encode(text))),
        decryptText: async (text) => new TextDecoder().decode(await decryptBytes(fromBase64(text))),
    };
}

const WRONG_KEY_MESSAGE = "Could not decrypt: wrong key, or the upload is damaged.";

const INSECURE_CONTEXT_MESSAGE =
    "Secret uploads need HTTPS (or localhost): this browser cannot encrypt on an insecure page.";

/**
 * Keys for a new upload, derived from the trimmed password. `kdfParams` is
 * stored with the upload, `serverPassword` sent to the server instead of it.
 */
async function newSecret(password) {
    const params = {
        salt: toBase64(crypto.getRandomValues(new Uint8Array(SALT_BYTES))),
        time: ARGON2_TIME,
        mem: ARGON2_MEMORY_KIB,
        parallelism: ARGON2_PARALLELISM,
    };
    const { key, serverPassword } = await deriveSecretKeys(password.trim(), params);
    return currentSecret(key, serverPassword, btoa(JSON.stringify(params)));
}

async function legacyCipher(password) {
    const padded = new TextEncoder().encode(password.padStart(32, LEGACY_PADDING));
    const key = await crypto.subtle.importKey("raw", padded, "AES-CTR", false, ["decrypt"]);
    const counter = new Uint8Array(16);
    counter[15] = 1;
    const decryptBytes = async (hex) => new Uint8Array(await crypto.subtle.decrypt(
        { name: "AES-CTR", counter, length: 128 }, key, fromHex(hex)));
    // text carries the suffix, files never did
    const decryptText = async (hex) => {
        const text = new TextDecoder().decode(await decryptBytes(hex));
        if (!text.endsWith(LEGACY_SUFFIX)) throw new Error("Wrong password");
        return text.slice(0, -LEGACY_SUFFIX.length);
    };
    return { decryptBytes, decryptText };
}

async function openLegacySecret(password, encryptedRandomKey) {
    // older versions wrapped the random key with the password as typed, and
    // encrypted the contents with it trimmed
    const wrapping = await legacyCipher(password);
    const contents = await legacyCipher(password.trim());
    return {
        serverPassword: await wrapping.decryptText(encryptedRandomKey),
        decryptText: contents.decryptText,
        // the stored file is the hex text of the ciphertext
        decryptBytes: (bytes) => contents.decryptBytes(new TextDecoder().decode(bytes)),
    };
}

/** Keys of an existing upload. A wrong password fails here or at the server. */
async function openSecret(password, kdfParams) {
    if (LEGACY_PARAMS.test(kdfParams)) {
        return openLegacySecret(password, kdfParams);
    }
    const params = JSON.parse(atob(kdfParams));
    const { key, serverPassword } = await deriveSecretKeys(password.trim(), params);
    return currentSecret(key, serverPassword, kdfParams);
}
