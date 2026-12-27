import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { loadScript } from "./loadScript.ts";

interface Tag {
    src: string;
    onload: () => void;
    onerror: () => void;
    removed: boolean;
    remove: () => void;
}
const tags: Tag[] = [];
beforeEach(() => void tags.splice(0));
// 只有用到的那幾樣。/ Only what is used.
Object.assign(globalThis, {
    document: {
        createElement: () => {
            const tag = { removed: false } as Tag;
            tag.remove = () => void (tag.removed = true);
            return tag;
        },
        head: { appendChild: (tag: Tag) => tags.push(tag) },
    },
});
const failed = (p: Promise<unknown>) => assert.rejects(p, /\/lib\//);

test("a script is loaded once: whoever asks while it is on its way gets the same answer", async () => {
    const page: { core?: string } = {};
    const ask = () => loadScript("/lib/once.js", () => page.core);
    const early = [ask(), ask()];
    assert.deepEqual(tags.map((t) => t.src), ["/lib/once.js"]);
    page.core = "core";
    tags[0].onload();
    assert.deepEqual(await Promise.all([...early, ask()]), ["core", "core", "core"]);
    assert.equal(tags.length, 1);
});

test("one that couldn't be loaded is tried again by the next who asks", async () => {
    const page: { core?: string } = {};
    const ask = () => loadScript("/lib/again.js", () => page.core);
    const first = ask();
    tags[0].onerror();
    await failed(first);
    assert.ok(tags[0].removed);
    // 載到了、卻沒裝好要的東西，也是沒載到。/ Loaded without installing what was wanted: not loaded either.
    const second = ask();
    tags[1].onload();
    await failed(second);
    const third = ask();
    page.core = "core";
    tags[2].onload();
    assert.equal(await third, "core");
});

test("one that is already there needs no tag", async () => {
    assert.equal(await loadScript("/lib/there.js", () => "core"), "core");
    assert.equal(tags.length, 0);
});
