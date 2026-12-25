/**
 * OpenSSH 公鑰的前端解析：新增金鑰時即時顯示類型、位元數與 SHA256 指紋（和 `ssh-keygen -lf` 一樣）。
 * 只是預覽；真正的檢查（格式、強度、重複）在後端用 russh 做。
 * Client-side OpenSSH public-key parsing for the live preview in the add dialog (type, size and the
 * same SHA256 fingerprint `ssh-keygen -lf` prints). The backend (russh) remains the authority.
 */

export type KeyLabel = "ED25519" | "SK-ED25519" | "ECDSA" | "SK-ECDSA" | "RSA" | "DSA";

export interface ParsedPublicKey {
    algorithm: string;
    label: KeyLabel;
    bits: number | null;
    blob: Uint8Array;
    comment: string;
}

export type KeyProblem = "invalid" | "multiline" | "dsa" | "rsaShort";

const LABELS: [string, KeyLabel][] = [
    ["ssh-ed25519", "ED25519"],
    ["sk-ssh-ed25519@openssh.com", "SK-ED25519"],
    ["sk-ecdsa-sha2-nistp256@openssh.com", "SK-ECDSA"],
    ["ecdsa-sha2-nistp256", "ECDSA"],
    ["ecdsa-sha2-nistp384", "ECDSA"],
    ["ecdsa-sha2-nistp521", "ECDSA"],
    ["ssh-rsa", "RSA"],
    ["ssh-dss", "DSA"],
];

function decodeBase64(text: string): Uint8Array | null {
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(text)) return null;
    try {
        const bin = atob(text);
        const out = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
        return out;
    } catch {
        return null;
    }
}

/** 讀 SSH wire format 的 string（u32 長度 + 內容）。/ Read one SSH wire-format string. */
function readString(buf: Uint8Array, offset: number): [Uint8Array, number] | null {
    if (offset + 4 > buf.length) return null;
    const len = ((buf[offset] << 24) | (buf[offset + 1] << 16) | (buf[offset + 2] << 8) | buf[offset + 3]) >>> 0;
    const start = offset + 4;
    if (start + len > buf.length) return null;
    return [buf.subarray(start, start + len), start + len];
}

function rsaBits(blob: Uint8Array): number | null {
    // string "ssh-rsa", mpint e, mpint n
    const name = readString(blob, 0);
    const e = name && readString(blob, name[1]);
    const n = e && readString(blob, e[1]);
    if (!n) return null;
    let bytes = n[0];
    while (bytes.length > 0 && bytes[0] === 0) bytes = bytes.subarray(1);
    if (bytes.length === 0) return 0;
    return (bytes.length - 1) * 8 + (32 - Math.clz32(bytes[0]));
}

/**
 * blob 是不是剛好由完整的欄位組成（每一種公鑰都是一串 SSH string）。被截斷的那一行——網址只開到一半、複製時少了尾巴——
 * 最後一個欄位會比它自己說的短：那不是一把金鑰，預覽不該把它當成一把。
 * Whether the blob is whole fields and nothing else (every public key type is a run of SSH strings). A line that was
 * cut short (half an address opened, a copy that lost its end) has a last field shorter than it says: that is no key,
 * and the preview must not show it as one.
 *
 * 剛好切在兩個欄位中間的也不是：每一種類型有幾個欄位是固定的（`ssh-rsa AAAAB3NzaC1yc2EAAAADAQAB` 是每一把 RSA 金鑰的開頭，
 * 只有類型與 e）。ed25519 的公鑰一定是 32 個位元組。
 * Nor is one cut right between two fields: each type has a fixed number of them (`ssh-rsa AAAAB3NzaC1yc2EAAAADAQAB`
 * starts every RSA key and holds the type and e alone). An ed25519 public key is always 32 bytes.
 */
function wholeFields(blob: Uint8Array, label: KeyLabel): boolean {
    const sizes: number[] = [];
    let offset = 0;
    while (offset < blob.length) {
        const field = readString(blob, offset);
        if (!field) return false;
        sizes.push(field[0].length);
        offset = field[1];
    }
    if (sizes.length !== FIELDS[label]) return false;
    return (label !== "ED25519" && label !== "SK-ED25519") || sizes[1] === 32;
}

/** 類型、接著它自己的欄位。/ The type, then its own fields. */
const FIELDS: Record<KeyLabel, number> = {
    ED25519: 2, // 公鑰 / the public key
    "SK-ED25519": 3, // 公鑰、application / the public key, the application
    ECDSA: 3, // 曲線名稱、點 / the curve's name, the point
    "SK-ECDSA": 4, // 曲線名稱、點、application / the curve's name, the point, the application
    RSA: 3, // e、n
    DSA: 5, // p、q、g、y
};

const CURVE_BITS: Record<string, number> = { "ecdsa-sha2-nistp256": 256, "ecdsa-sha2-nistp384": 384, "ecdsa-sha2-nistp521": 521 };

/** 解析一行公鑰；格式不對回 null。/ Parse one public-key line; null when it is not one. */
export function parsePublicKey(text: string): ParsedPublicKey | null {
    const line = text.trim();
    if (!line || line.includes("\n")) return null;
    const [algorithm, b64, ...rest] = line.split(/\s+/);
    const label = LABELS.find(([name]) => name === algorithm)?.[1];
    const blob = b64 ? decodeBase64(b64) : null;
    if (!label || !blob) return null;
    // blob 裡的第一個欄位必須和宣告的類型一致。/ The blob must start with the declared algorithm.
    const inner = readString(blob, 0);
    if (!inner || new TextDecoder().decode(inner[0]) !== algorithm) return null;
    if (!wholeFields(blob, label)) return null;
    const bits = label === "RSA" ? rsaBits(blob) : label === "ED25519" || label === "SK-ED25519" ? 256 : CURVE_BITS[algorithm] ?? (label === "SK-ECDSA" ? 256 : null);
    return { algorithm, label, bits, blob, comment: rest.join(" ") };
}

/** 與後端相同的強度規則（後端會再擋一次）。/ Same strength rules as the backend. */
export function keyProblem(text: string): KeyProblem | null {
    if (text.trim().includes("\n")) return "multiline";
    const k = parsePublicKey(text);
    if (!k) return "invalid";
    if (k.label === "DSA") return "dsa";
    if (k.label === "RSA" && (k.bits ?? 0) < 2048) return "rsaShort";
    return null;
}

/**
 * SHA-256（FIPS 180-4）。瀏覽器只在安全環境（https、localhost）才給 `crypto.subtle`；用純 HTTP 開的 Telepy（一行安裝的預設）
 * 沒有它，指紋就算不出來——而加金鑰的視窗正叫人對照指紋。只算公開的公鑰，不拿來保護任何東西。
 * SHA-256 (FIPS 180-4). A browser hands out `crypto.subtle` in a secure context only (https, localhost); a Telepy
 * opened over plain HTTP (what the one-command install gives) has none, so no fingerprint could be worked out, while
 * the add dialog asks the person to compare it. It hashes public keys only and protects nothing.
 */
export function sha256(data: Uint8Array): Uint8Array {
    const K = SHA256_K;
    const padded = new Uint8Array((((data.length + 8) >> 6) + 1) << 6);
    padded.set(data);
    padded[data.length] = 0x80;
    const view = new DataView(padded.buffer);
    view.setUint32(padded.length - 8, Math.floor(data.length / 2 ** 29), false);
    view.setUint32(padded.length - 4, (data.length << 3) >>> 0, false);
    const h = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    const w = new Uint32Array(64);
    const rotr = (x: number, n: number) => (x >>> n) | (x << (32 - n));
    for (let off = 0; off < padded.length; off += 64) {
        for (let i = 0; i < 16; i++) w[i] = view.getUint32(off + i * 4, false);
        for (let i = 16; i < 64; i++) {
            const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
            const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
            w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
        }
        let [a, b, c, d, e, f, g, hh] = h;
        for (let i = 0; i < 64; i++) {
            const t1 = (hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i]) >>> 0;
            const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
            hh = g;
            g = f;
            f = e;
            e = (d + t1) >>> 0;
            d = c;
            c = b;
            b = a;
            a = (t1 + t2) >>> 0;
        }
        [a, b, c, d, e, f, g, hh].forEach((v, i) => (h[i] = (h[i] + v) >>> 0));
    }
    const out = new Uint8Array(32);
    const o = new DataView(out.buffer);
    h.forEach((v, i) => o.setUint32(i * 4, v, false));
    return out;
}

// 前 64 個質數立方根的小數部分。/ The fractional parts of the cube roots of the first 64 primes.
const SHA256_K = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
    0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/** 金鑰 blob 的 SHA-256：有 WebCrypto 就用它，沒有（純 HTTP）就自己算。/ A key blob's SHA-256: WebCrypto where there is one, our own where there is none (plain HTTP). */
async function blobDigest(blob: Uint8Array): Promise<Uint8Array> {
    const subtle = typeof crypto === "undefined" ? undefined : crypto.subtle;
    return subtle ? new Uint8Array(await subtle.digest("SHA-256", blob as BufferSource)) : sha256(blob);
}

/** `SHA256:…`（無 padding 的 base64，與 ssh-keygen 相同）。/ OpenSSH-style SHA256 fingerprint. */
export async function fingerprint(key: ParsedPublicKey): Promise<string> {
    const digest = await blobDigest(key.blob);
    let bin = "";
    digest.forEach((b) => (bin += String.fromCharCode(b)));
    return `SHA256:${btoa(bin).replace(/=+$/, "")}`;
}

/**
 * MD5（RFC 1321）。WebCrypto 沒有 MD5；只用來算舊式的十六進位指紋（`ssh-keygen -E md5 -lf` 印的那種），不拿來做任何安全判斷。
 * MD5 (RFC 1321). WebCrypto has none; used only for the legacy hex fingerprint (`ssh-keygen -E md5 -lf`), never for a
 * security decision.
 */
export function md5(data: Uint8Array): Uint8Array {
    const S = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    const K = Array.from({ length: 64 }, (_, i) => Math.floor(Math.abs(Math.sin(i + 1)) * 2 ** 32) >>> 0);
    // 補上 0x80、補零到 56 mod 64，再接 64 位元的位元長度（小端）。/ Pad with 0x80, zeros to 56 mod 64, then the bit length (little-endian).
    const padded = new Uint8Array((((data.length + 8) >> 6) + 1) << 6);
    padded.set(data);
    padded[data.length] = 0x80;
    const view = new DataView(padded.buffer);
    view.setUint32(padded.length - 8, (data.length << 3) >>> 0, true);
    view.setUint32(padded.length - 4, Math.floor(data.length / 2 ** 29), true);
    let a0 = 0x67452301, b0 = 0xefcdab89, c0 = 0x98badcfe, d0 = 0x10325476;
    for (let off = 0; off < padded.length; off += 64) {
        let a = a0, b = b0, c = c0, d = d0;
        for (let i = 0; i < 64; i++) {
            const round = i >> 4;
            const f = round === 0 ? (b & c) | (~b & d) : round === 1 ? (d & b) | (~d & c) : round === 2 ? b ^ c ^ d : c ^ (b | ~d);
            const g = round === 0 ? i : round === 1 ? (5 * i + 1) % 16 : round === 2 ? (3 * i + 5) % 16 : (7 * i) % 16;
            const sum = (a + f + K[i] + view.getUint32(off + g * 4, true)) >>> 0;
            const shift = S[round * 4 + (i % 4)];
            a = d;
            d = c;
            c = b;
            b = (b + ((sum << shift) | (sum >>> (32 - shift)))) >>> 0;
        }
        a0 = (a0 + a) >>> 0;
        b0 = (b0 + b) >>> 0;
        c0 = (c0 + c) >>> 0;
        d0 = (d0 + d) >>> 0;
    }
    const out = new Uint8Array(16);
    const o = new DataView(out.buffer);
    [a0, b0, c0, d0].forEach((w, i) => o.setUint32(i * 4, w, true));
    return out;
}

/** `aa:bb:cc`：OpenSSH 印十六進位指紋的樣子。/ `aa:bb:cc`, how OpenSSH prints a hex fingerprint. */
function colonHex(bytes: Uint8Array): string {
    return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join(":");
}

/**
 * 同一把金鑰的三種指紋寫法，各家工具顯示的不一樣：`sha256` = `ssh-keygen -lf`（現在的預設，base64）；`sha256Hex` = 同一個
 * SHA-256 用十六進位寫；`md5` = `ssh-keygen -E md5 -lf`（舊式，一些主控台與舊版用戶端還在顯示）。
 * The three spellings of one key's fingerprint that tools show: `sha256` = `ssh-keygen -lf` (today's default, base64);
 * `sha256Hex` = the same SHA-256 in hex; `md5` = `ssh-keygen -E md5 -lf` (legacy; some consoles and older clients
 * still show it).
 */
export interface FingerprintForms {
    sha256: string;
    sha256Hex: string;
    md5: string;
}

export async function fingerprintForms(key: ParsedPublicKey): Promise<FingerprintForms> {
    const digest = await blobDigest(key.blob);
    let bin = "";
    digest.forEach((b) => (bin += String.fromCharCode(b)));
    return {
        sha256: `SHA256:${btoa(bin).replace(/=+$/, "")}`,
        sha256Hex: `SHA256:${colonHex(digest)}`,
        md5: `MD5:${colonHex(md5(key.blob))}`,
    };
}

/** 指紋太長時的短版：`SHA256:abcd…wxyz`。/ Shortened fingerprint for tight spots. */
export function shortFingerprint(fp: string | null | undefined): string {
    if (!fp) return "—";
    const body = fp.replace(/^SHA256:/, "");
    return body.length > 14 ? `SHA256:${body.slice(0, 6)}…${body.slice(-6)}` : fp;
}
