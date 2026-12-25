import { test } from "node:test";
import assert from "node:assert/strict";
import { fingerprint, fingerprintForms, keyProblem, md5, parsePublicKey, sha256 } from "./sshKeys.ts";

// 對照值來自 `ssh-keygen -lf` 與 `ssh-keygen -E md5 -lf`。/ Expected values from `ssh-keygen -lf` and `ssh-keygen -E md5 -lf`.
const ED = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFqhvwUoVEQfyNe1go/Uc+efSgk7cBD+5RtjdGjhPz77 natlee@macbook-pro";
const EC = "ecdsa-sha2-nistp384 AAAAE2VjZHNhLXNoYTItbmlzdHAzODQAAAAIbmlzdHAzODQAAABhBFX/etmAvsslKV9RqZSuF97sVEXZRs8Ze5Ae00AYpesA/Wxt4Et36I6wiHACi2utFlrQL+Sn22uauKd6CkTShr6QMtZ3BxuD0mwFYl39NINHF7Y4+LDnM0GEiyKUjYNF/Q== root@home";

const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const bytes = (s: string) => new TextEncoder().encode(s);

test("md5 matches the RFC 1321 test suite", () => {
    assert.equal(hex(md5(bytes(""))), "d41d8cd98f00b204e9800998ecf8427e");
    assert.equal(hex(md5(bytes("abc"))), "900150983cd24fb0d6963f7d28e17f72");
    assert.equal(hex(md5(bytes("message digest"))), "f96b697d7cb7938d525a2f31aaf161d0");
    assert.equal(hex(md5(bytes("12345678901234567890123456789012345678901234567890123456789012345678901234567890"))), "57edf4a22be3c955ac49da2e2107b67a");
    // 補位的邊界：55 / 56 / 64 個位元組。/ The padding edges: 55 / 56 / 64 bytes.
    assert.equal(hex(md5(bytes("a".repeat(55)))), "ef1772b6dff9a122358552954ad0df65");
    assert.equal(hex(md5(bytes("a".repeat(56)))), "3b0c8ac703f828b04c6c197006d17218");
    assert.equal(hex(md5(bytes("a".repeat(64)))), "014842d480b571495a4a0363793f7367");
});

test("the three fingerprint spellings match ssh-keygen", async () => {
    const ed = parsePublicKey(ED)!;
    assert.deepEqual([ed.label, ed.bits, ed.algorithm, ed.comment], ["ED25519", 256, "ssh-ed25519", "natlee@macbook-pro"]);
    const forms = await fingerprintForms(ed);
    assert.equal(forms.sha256, "SHA256:ZX4SLQqxEaqRVFjzX7ZX+yuWm4neVIJ3mlSV1ZRMrzs");
    assert.equal(forms.sha256, await fingerprint(ed));
    assert.equal(forms.md5, "MD5:ca:53:6f:df:9d:00:65:e0:84:40:db:71:80:86:f5:72");
    // 同一個 SHA-256，十六進位寫法。/ The same SHA-256, written in hex.
    const raw = Uint8Array.from(atob("ZX4SLQqxEaqRVFjzX7ZX+yuWm4neVIJ3mlSV1ZRMrzs="), (c) => c.charCodeAt(0));
    assert.equal(forms.sha256Hex, "SHA256:" + Array.from(raw, (b) => b.toString(16).padStart(2, "0")).join(":"));

    const ec = parsePublicKey(EC)!;
    assert.deepEqual([ec.label, ec.bits], ["ECDSA", 384]);
    assert.equal((await fingerprintForms(ec)).md5, "MD5:e6:e2:40:1f:e2:23:b2:79:26:0e:ed:40:9c:6b:f7:42");
});

test("what is not one public key line is refused", () => {
    assert.equal(keyProblem("hello"), "invalid");
    assert.equal(keyProblem(ED + "\n" + EC), "multiline");
    assert.equal(keyProblem(ED), null);
    assert.equal(parsePublicKey("ssh-ed25519 AAAAE2VjZHNhLXNoYTItbmlzdHAzODQ= x"), null, "the blob names another algorithm");
});

test("sha256 matches the FIPS 180-4 examples and WebCrypto at every padding edge", async () => {
    assert.equal(hex(sha256(bytes(""))), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert.equal(hex(sha256(bytes("abc"))), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert.equal(hex(sha256(bytes("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"))), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    // 0…300 個位元組：補位的每一種情況（55 / 56 / 63 / 64 / 119 / 120…），跟瀏覽器自己算的一樣。
    // 0…300 bytes: every padding case (55 / 56 / 63 / 64 / 119 / 120…) equals what the browser's own gives.
    for (let n = 0; n <= 300; n++) {
        const data = Uint8Array.from({ length: n }, (_, i) => (i * 131 + n) & 0xff);
        assert.equal(hex(sha256(data)), hex(new Uint8Array(await crypto.subtle.digest("SHA-256", data))), `${n} bytes`);
    }
});

test("a page opened over plain HTTP still shows the fingerprint", async () => {
    // 純 HTTP 的頁面沒有 crypto.subtle（瀏覽器只在安全環境給）。/ A plain-HTTP page has no crypto.subtle (browsers keep it to secure contexts).
    const subtle = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(crypto), "subtle") ?? Object.getOwnPropertyDescriptor(crypto, "subtle");
    Object.defineProperty(crypto, "subtle", { value: undefined, configurable: true });
    try {
        assert.equal(crypto.subtle, undefined);
        const ed = parsePublicKey(ED)!;
        assert.equal(await fingerprint(ed), "SHA256:ZX4SLQqxEaqRVFjzX7ZX+yuWm4neVIJ3mlSV1ZRMrzs");
        const forms = await fingerprintForms(parsePublicKey(EC)!);
        assert.match(forms.sha256, /^SHA256:[A-Za-z0-9+/]{43}$/);
        assert.equal(forms.md5, "MD5:e6:e2:40:1f:e2:23:b2:79:26:0e:ed:40:9c:6b:f7:42");
    } finally {
        delete (crypto as { subtle?: unknown }).subtle;
        if (subtle && Object.getOwnPropertyDescriptor(crypto, "subtle")) Object.defineProperty(crypto, "subtle", subtle);
    }
    assert.equal(typeof crypto.subtle, "object", "the test left WebCrypto as it found it");
});

// 一把金鑰的 blob：一串 SSH string（u32 長度 + 內容）。/ A key's blob: a run of SSH strings (u32 length + bytes).
function line(algorithm: string, ...fields: (string | number)[]): string {
    const parts = [algorithm, ...fields].map((f) => (typeof f === "number" ? Uint8Array.from({ length: f }, (_, i) => (i * 7 + 1) & 0x7f) : bytes(f)));
    const blob = new Uint8Array(parts.reduce((n, part) => n + 4 + part.length, 0));
    let at = 0;
    for (const part of parts) {
        new DataView(blob.buffer).setUint32(at, part.length, false);
        blob.set(part, at + 4);
        at += 4 + part.length;
    }
    return `${algorithm} ${btoa(String.fromCharCode(...blob))}`;
}

test("a key line that was cut short is not shown as a key", () => {
    // 網址只開到第一行：base64 還解得開，但最後一個欄位不完整。/ Half an address opened: the base64 still decodes, the last field is not whole.
    const [algorithm, b64] = ED.split(" ");
    for (const keep of [20, 24, 28, 40, 64]) {
        const cut = `${algorithm} ${b64.slice(0, keep)}`;
        assert.equal(parsePublicKey(cut), null, `${keep} characters of the blob`);
        assert.equal(keyProblem(cut), "invalid");
    }
    const ec = EC.split(" ");
    assert.equal(parsePublicKey(`${ec[0]} ${ec[1].slice(0, 80)}`), null);
    // 每一種類型：完整的認得（欄位：類型之後各自的那幾個），剛好切在兩個欄位中間的不認得、原因是「不是一把金鑰」。
    // Every type: whole, it is a key (the fields after the type); cut right between two fields, it is none, and the reason is "not a key".
    const kinds: [string, string, (string | number)[]][] = [
        ["ssh-ed25519", "ED25519", [32]],
        ["sk-ssh-ed25519@openssh.com", "SK-ED25519", [32, "ssh:"]],
        ["ecdsa-sha2-nistp256", "ECDSA", ["nistp256", 65]],
        ["ecdsa-sha2-nistp521", "ECDSA", ["nistp521", 133]],
        ["sk-ecdsa-sha2-nistp256@openssh.com", "SK-ECDSA", ["nistp256", 65, "ssh:"]],
        ["ssh-rsa", "RSA", [3, 257]],
        ["ssh-dss", "DSA", [129, 21, 128, 128]],
    ];
    for (const [name, label, fields] of kinds) {
        assert.equal(parsePublicKey(line(name, ...fields))?.label, label, `${name}, whole`);
        for (let kept = 0; kept < fields.length; kept++) {
            const cut = line(name, ...fields.slice(0, kept));
            assert.equal(parsePublicKey(cut), null, `${name} with ${kept} of its ${fields.length} fields`);
            assert.equal(keyProblem(cut), "invalid", `${name} with ${kept} of its ${fields.length} fields`);
        }
        assert.equal(parsePublicKey(line(name, ...fields, 4)), null, `${name} with a field too many`);
    }
    // 每一把 RSA 金鑰（e = 65537）的前 24 個字元：只有類型與 e。/ The first 24 characters of every RSA key (e = 65537): the type and e alone.
    assert.equal(keyProblem("ssh-rsa AAAAB3NzaC1yc2EAAAADAQAB"), "invalid");
    assert.equal(parsePublicKey(line("ssh-ed25519", 5)), null, "an ed25519 key is 32 bytes");
    // 完整的照舊。/ Whole ones as before.
    assert.ok(parsePublicKey(ED) && parsePublicKey(EC));
});
