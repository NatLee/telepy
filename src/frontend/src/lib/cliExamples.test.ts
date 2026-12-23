/**
 * CLI 範例只有一份：`src/cli/src/examples/catalogue.rs`。這個測試讀它、產生 `cliExamples.gen.ts`（`UPDATE_CLI_EXAMPLES=1 npm test`），
 * 檢查產生檔沒過時，並要求 `en.ts` 的範例 / 主題文字跟 Rust 一字不差（繁中、日文由型別保證存在）。
 * 繁中與日文只在這裡的字典裡寫一次：CLI 用的 `src/cli/locales/examples.json` 由同一個指令從它們產生。
 * The CLI examples exist once, in `src/cli/src/examples/catalogue.rs`. This test reads it, writes `cliExamples.gen.ts`
 * (`UPDATE_CLI_EXAMPLES=1 npm test`), checks the generated file is current, and requires `en.ts`'s example and topic
 * texts to equal the Rust ones (zh-TW and ja exist by type). The zh-TW and ja texts are written once, in the
 * dictionaries here: the CLI's `src/cli/locales/examples.json` is generated from them by the same command.
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { en } from "../locales/en.ts";
import { ja } from "../locales/ja.ts";
import { zhTW } from "../locales/zh-TW.ts";
import { CLI_EXAMPLES, CLI_EXAMPLE_TOPICS } from "./cliExamples.gen.ts";

const RS = new URL("../../../cli/src/examples/catalogue.rs", import.meta.url);
const GEN = new URL("./cliExamples.gen.ts", import.meta.url);
const CLI_TEXTS = new URL("../../../cli/locales/examples.json", import.meta.url);

const STRING = /"((?:[^"\\]|\\.)*)"/g;
// Rust 的 `\u{1b}`（範例輸出的顏色碼）先換成字元，其他 `\x` 是跳脫的那個字。/ Rust's `\u{1b}` (the sample output's colour codes) first, then `\x` = x.
const unescape = (s: string) => s.replace(/\\u\{([0-9a-fA-F]+)\}|\\(.)/g, (_, hex: string | undefined, ch: string | undefined) => (hex ? String.fromCodePoint(parseInt(hex, 16)) : ch!));

function str(block: string, name: string): string {
    const m = block.match(new RegExp(`\\n\\s*${name}: "((?:[^"\\\\]|\\\\.)*)",`));
    assert.ok(m, `field ${name} in ${block.slice(0, 80)}`);
    return unescape(m[1]);
}

function list(block: string, name: string): string[] {
    const m = block.match(new RegExp(`\\n\\s*${name}: &\\[(.*)\\],`));
    assert.ok(m, `field ${name} in ${block.slice(0, 80)}`);
    return [...m[1].matchAll(STRING)].map((x) => unescape(x[1]));
}

interface RustTopic {
    id: string;
    title: string;
    intro: string;
}
interface RustExample {
    id: string;
    topic: string;
    title: string;
    note: string;
    lines: string[];
    needs: string[];
    output: string[];
    quiet: string;
}

/** `QUIET` 表：沒有範例輸出時一次執行會看到什麼（id、英文的一句）。/ The `QUIET` table: what a run shows when there is no sample output (id, one English sentence). */
function quietKinds(src: string): { id: string; text: string }[] {
    const part = src.slice(src.indexOf("pub const QUIET"), src.indexOf("];", src.indexOf("pub const QUIET")));
    return [...part.matchAll(/\("((?:[^"\\]|\\.)*)",\s*"((?:[^"\\]|\\.)*)"\)/g)].map((m) => ({ id: unescape(m[1]), text: unescape(m[2]) }));
}

function parse(src: string): { topics: RustTopic[]; examples: RustExample[] } {
    const topicsPart = src.slice(src.indexOf("pub const TOPICS"), src.indexOf("pub const EXAMPLES"));
    const examplesPart = src.slice(src.indexOf("pub const EXAMPLES"));
    const topics = topicsPart.split("Topic {").slice(1).map((b) => ({ id: str(b, "id"), title: str(b, "title"), intro: str(b, "intro") }));
    const examples = examplesPart.split("Example {").slice(1).map((b) => ({
        id: str(b, "id"),
        topic: str(b, "topic"),
        title: str(b, "title"),
        note: str(b, "note"),
        lines: list(b, "lines"),
        needs: list(b, "needs"),
        output: list(b, "output"),
        quiet: str(b, "quiet"),
    }));
    return { topics, examples };
}

const q = (v: unknown) => JSON.stringify(v);

function generate(topics: RustTopic[], examples: RustExample[], quiet: { id: string }[]): string {
    const out = [
        "// 由 src/cli/src/examples/catalogue.rs 產生（`UPDATE_CLI_EXAMPLES=1 npm test`），不要手改。",
        "// Generated from src/cli/src/examples/catalogue.rs (`UPDATE_CLI_EXAMPLES=1 npm test`); don't edit by hand.",
        "",
        `export type CliTopicId = ${topics.map((t) => q(t.id)).join(" | ")};`,
        "",
        "/** 主題順序；`intro` = 有沒有開頭一句（`cli.topic.<id>Intro`）。/ Topic order; `intro` = has an opening sentence. */",
        "export const CLI_EXAMPLE_TOPICS = [",
        ...topics.map((t) => `    { id: ${q(t.id)}, intro: ${t.intro !== ""} },`),
        "] as const satisfies readonly { id: CliTopicId; intro: boolean }[];",
        "",
        "/** 沒有範例輸出時，一次執行會看到什麼（`cli.quiet.<id>`）。/ What a run shows when there is no sample output (`cli.quiet.<id>`). */",
        `export type CliQuietId = ${quiet.map((k) => q(k.id)).join(" | ")};`,
        "",
        "/** 範例：`cli.ex.<id>` / `cli.ex.<id>Note` 是標題與說明；`output` = 終端機印出來的樣子（`$ ` 開頭的是指令），沒有輸出的有 `quiet`。/ Examples; `cli.ex.<id>` / `cli.ex.<id>Note` are the title and note; `output` = what the terminal prints (`$ ` lines are commands); one without output has `quiet`. */",
        "export const CLI_EXAMPLES = [",
        ...examples.map((e) => `    { id: ${q(e.id)}, topic: ${q(e.topic)}, lines: [${e.lines.map(q).join(", ")}], needs: [${e.needs.map(q).join(", ")}], output: [${e.output.map(q).join(", ")}], quiet: ${q(e.quiet)} },`),
        "] as const satisfies readonly { id: string; topic: CliTopicId; lines: readonly string[]; needs: readonly string[]; output: readonly string[]; quiet: CliQuietId | \"\" }[];",
        "",
    ];
    return out.join("\n");
}

const { topics, examples } = parse(readFileSync(RS, "utf8"));
const quiet = quietKinds(readFileSync(RS, "utf8"));

test("the generated examples are current", () => {
    const want = generate(topics, examples, quiet);
    if (process.env.UPDATE_CLI_EXAMPLES) writeFileSync(GEN, want);
    assert.equal(readFileSync(GEN, "utf8"), want, "run UPDATE_CLI_EXAMPLES=1 npm test after changing src/cli/src/examples/catalogue.rs");
    assert.equal(examples.length, CLI_EXAMPLES.length);
    assert.deepEqual(CLI_EXAMPLE_TOPICS.map((t) => t.id), topics.map((t) => t.id));
});

/** CLI 的翻譯檔：英文原句 → 這裡字典的繁中與日文。/ The CLI's translation file: the English sentence → this dictionary's zh-TW and ja. */
function cliTexts(): string {
    const said = new Map<string, { "zh-TW": string; ja: string }>();
    const add = (english: string, key: string) => {
        if (!english) return;
        const entry = { "zh-TW": (zhTW as Record<string, string>)[key], ja: (ja as Record<string, string>)[key] };
        const before = said.get(english);
        // 同一句英文只能有一種譯法：CLI 是用英文找翻譯的。/ One English sentence, one translation: the CLI finds it by the English.
        if (before) assert.deepEqual(entry, before, `${key}: "${english}" is translated in two ways`);
        said.set(english, entry);
    };
    for (const k of quiet) add(k.text, `cli.quiet.${k.id}`);
    for (const t of topics) {
        add(t.title, `cli.topic.${t.id}`);
        add(t.intro, `cli.topic.${t.id}Intro`);
    }
    for (const e of examples) {
        add(e.title, `cli.ex.${e.id}`);
        add(e.note, `cli.ex.${e.id}Note`);
    }
    return JSON.stringify(Object.fromEntries(said), null, 2) + "\n";
}

test("the CLI's translated examples are current", () => {
    const want = cliTexts();
    if (process.env.UPDATE_CLI_EXAMPLES) writeFileSync(CLI_TEXTS, want);
    assert.equal(readFileSync(CLI_TEXTS, "utf8"), want, "run UPDATE_CLI_EXAMPLES=1 npm test after changing the cli.ex / cli.topic / cli.quiet texts");
});

test("en.ts says exactly what the CLI says", () => {
    const dict = en as Record<string, string>;
    for (const t of topics) {
        assert.equal(dict[`cli.topic.${t.id}`], t.title, `cli.topic.${t.id}`);
        if (t.intro) assert.equal(dict[`cli.topic.${t.id}Intro`], t.intro, `cli.topic.${t.id}Intro`);
    }
    for (const e of examples) {
        assert.equal(dict[`cli.ex.${e.id}`], e.title, `cli.ex.${e.id}`);
        assert.equal(dict[`cli.ex.${e.id}Note`], e.note, `cli.ex.${e.id}Note`);
    }
});

test("every example shows a run: sample output, or a known reason there is none", () => {
    const dict = en as Record<string, string>;
    assert.ok(quiet.length > 0);
    for (const k of quiet) assert.equal(dict[`cli.quiet.${k.id}`], k.text, `cli.quiet.${k.id}`);
    for (const e of examples) {
        if (e.output.length > 0) assert.equal(e.quiet, "", `${e.id}: output, so no quiet kind`);
        else assert.ok(quiet.some((k) => k.id === e.quiet), `${e.id}: no output and no known quiet kind`);
    }
});

test("example ids never take the page's own cli.ex keys", () => {
    const own = ["title", "description", "topic", "for", "offlineOption", "placeholder", "ciActions", "output", "outputHint", "outputMore", "outputLess"];
    for (const e of examples) assert.ok(!own.includes(e.id), `${e.id} is one of the page's own keys`);
});
