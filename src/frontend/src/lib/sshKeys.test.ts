import { test } from "node:test";
import assert from "node:assert/strict";
import { fingerprint, fingerprintForms, keyProblem, md5, parsePublicKey } from "./sshKeys.ts";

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
