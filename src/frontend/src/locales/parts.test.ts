/**
 * 字典按 namespace 分檔：三個語言的目錄裡要有同樣的檔，每個檔只放自己 namespace 的 key、不是空的、
 * 跟英文那個檔的 key 完全一樣，而且都被合進字典。少了一行 import / 展開，這個測試會指出是哪個檔。
 * The dictionaries are one file per namespace: the three language directories hold the same files; a file is not
 * empty, holds only its own namespace's keys and exactly the keys of its English file; and every key reaches the
 * dictionary. A missing import / spread line in en.ts, zh-TW.ts or ja.ts shows up here with the file's name.
 * (The types catch a missing key and, in a file written as the others are, an extra one; they do not see an
 * extra key that arrives through the spread, which is why the keys are compared here as well.)
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { en } from "./en.ts";
import { zhTW } from "./zh-TW.ts";
import { ja } from "./ja.ts";

const here = new URL(".", import.meta.url);
const files = (lang: string) =>
    readdirSync(new URL(`${lang}/`, here))
        .filter((name) => name.endsWith(".ts"))
        .sort();
const DICTIONARIES: [string, Record<string, string>][] = [
    ["en", en],
    ["zh-TW", zhTW],
    ["ja", ja],
];

test("every language has the same namespace files", () => {
    assert.deepEqual(files("zh-TW"), files("en"));
    assert.deepEqual(files("ja"), files("en"));
});

test("a translated namespace has exactly the keys of its English file", async () => {
    for (const file of files("en")) {
        const name = file.replace(/\.ts$/, "");
        const source = Object.keys((await import(new URL(`en/${file}`, here).href))[name]).sort();
        for (const lang of ["zh-TW", "ja"]) {
            const translated = Object.keys((await import(new URL(`${lang}/${file}`, here).href))[name] ?? {}).sort();
            assert.deepEqual(translated, source, `${lang}/${file} and en/${file} do not hold the same keys`);
        }
    }
});

test("a namespace file holds only its own keys, and all of them reach the dictionary", async () => {
    for (const [lang, whole] of DICTIONARIES) {
        let count = 0;
        for (const file of files(lang)) {
            const name = file.replace(/\.ts$/, "");
            const part: Record<string, string> | undefined = (await import(new URL(`${lang}/${file}`, here).href))[name];
            assert.ok(part, `${lang}/${file} exports a constant named ${name}`);
            assert.ok(Object.keys(part).length > 0, `${lang}/${file} is empty: delete it in all three languages and drop its lines from the dictionaries`);
            for (const [key, value] of Object.entries(part)) {
                assert.ok(key.startsWith(`${name}.`), `${key} is in ${lang}/${file}; it belongs in ${lang}/${key.split(".")[0]}.ts`);
                assert.equal(whole[key], value, `${lang}.ts does not spread ${lang}/${file} (add its import and its ...${name} line)`);
                count += 1;
            }
        }
        assert.equal(count, Object.keys(whole).length, `${lang}: keys in the namespace files vs keys in the dictionary`);
    }
});
