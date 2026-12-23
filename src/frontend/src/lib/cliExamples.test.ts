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
import { CLI_EXAMPLES, CLI_EXAMPLE_TOPICS, type CliTopicId } from "./cliExamples.gen.ts";
import { EXAMPLE_FORWARD_VALUES, FORWARD_VIA, type ForwardKind } from "./cliExplain.ts";
import { linePieces } from "./cliParts.ts";
import { SPOT_TITLE, TOPIC_SCENES, topicWhat, type SceneTopic } from "./topicScenes.ts";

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

// ---------------------------------------------------------------- the CLI's explained examples

/**
 * CLI 的互動範例頁（`src/cli/src/examples/explain.gen.json`）：每行指令每一段是什麼（`lineParts`）、每個主題的路徑圖
 * （`TOPIC_SCENES`），與埠轉發的三種方向（`ForwardKinds.tsx` 畫的那張）。文字是這裡字典的三種語言、變數都填好了。
 * The CLI's interactive example page (`src/cli/src/examples/explain.gen.json`): what each part of each line is
 * (`lineParts`), each topic's path (`TOPIC_SCENES`) and the three forwarding directions (what `ForwardKinds.tsx`
 * draws). Texts are this dictionary's three languages with every variable filled in.
 */
const EXPLAIN = new URL("../../../cli/src/examples/explain.gen.json", import.meta.url);
const FORWARD_KINDS_TSX = new URL("../components/flow/ForwardKinds.tsx", import.meta.url);

type T = { en: string; "zh-TW": string; ja: string };
interface ExNode { title: T; sub?: T; port?: string; starts?: true }
interface ExLink { label?: T; back?: true; tunnel?: true }
interface ExPath { nodes: ExNode[]; links: ExLink[] }
interface ExPiece { text: string; space: boolean; label?: T; command?: true }
interface Explained {
    topics: Record<string, { what: T; path: ExPath }>;
    forward: { kinds: Record<ForwardKind, { title: T; what: T; via: string; path: ExPath }>; of: Record<string, ForwardKind>; paths: Record<string, { what: T; path: ExPath }> };
    /** 圖上自己的字。/ The diagrams' own words. */
    words: { starts: T };
    examples: Record<string, ExPiece[][]>;
}

const LANGS = { en, "zh-TW": zhTW, ja } as const;
const same = (text: string): T => ({ en: text, "zh-TW": text, ja: text });

/** 一個 key 的三種語言，變數照 `lib/i18n.tsx` 的 `t()` 填（`{name}` 全部換掉）；少一種語言就失敗，不退回英文。
 * A key in the three languages, variables filled the way `t()` in `lib/i18n.tsx` does (every `{name}` replaced);
 * a language without the key fails, never falls back to English. */
function tr(key: string, vars: Record<string, string> = {}): T {
    const out = {} as T;
    for (const [lang, dict] of Object.entries(LANGS) as [keyof T, Record<string, string>][]) {
        assert.ok(Object.hasOwn(dict, key) && dict[key], `${key}: missing in ${lang}`);
        let text = dict[key];
        for (const [name, value] of Object.entries(vars)) text = text.split(`{${name}}`).join(value);
        out[lang] = text;
    }
    return out;
}

/** 範例行的一段：`linePieces` 加上翻好的說明。/ A piece of a line: `linePieces` with its label translated. */
const pieces = (line: string): ExPiece[] =>
    linePieces(line).map((p) => ({ text: p.text, space: p.space, ...(p.label ? { label: tr(p.label.key, p.label.vars) } : {}), ...(p.command ? { command: true as const } : {}) }));

function scenePath(id: SceneTopic): ExPath {
    const scene = TOPIC_SCENES[id];
    return {
        nodes: scene.nodes.map((n) => ({ title: n.spot === "telepy" ? same("Telepy") : tr(SPOT_TITLE[n.spot]), sub: tr(n.sub) })),
        links: scene.links.map((k) => ({ label: tr(k) })),
    };
}

/**
 * 從 `ForwardKinds.tsx` 讀出它每種畫的那一列（`<Node …/>`、`<Link …/>`、`<Telepy />`），所以圖只有那一份。
 * 兩個節點之間的線與 Telepy 小框合成一段：有 Telepy 就是 `tunnel` + 標 Telepy，箭頭往回就是 `back`。
 * Reads from `ForwardKinds.tsx` the row it draws for each kind, so the drawing exists once. The links and the
 * Telepy pill between two nodes become one link: with the pill it is `tunnel` labelled Telepy, an arrow back is `back`.
 */
/** 一個範例自己的數字；讀不出來的那一項就沒有（那個埠不寫、用它當名字的那一站不畫）。/ An example's own numbers; one that cannot be read is absent (its port is not written, a stop named after it is not drawn). */
type Known = Partial<Record<string, string>>;

function forwardPath(src: string, kind: ForwardKind, known: Known = EXAMPLE_FORWARD_VALUES[kind]): ExPath {
    const vars = Object.fromEntries([...src.matchAll(/const (\w+) = values\.(\w+);/g)].map((m) => [m[1], m[2] === kind ? known : (EXAMPLE_FORWARD_VALUES[m[2] as ForwardKind] as Known)]));
    const value = (expr: string): string | undefined => {
        const m = expr.match(/^(\w+)\.(\w+)$/);
        assert.ok(m && vars[m[1]] && Object.hasOwn(EXAMPLE_FORWARD_VALUES[kind], m[2]), `ForwardKinds.tsx: can't read ${expr}`);
        return vars[m[1]][m[2]];
    };
    const at = src.indexOf(`kind: "${kind}",`);
    assert.ok(at >= 0, `ForwardKinds.tsx: no lane ${kind}`);
    const row = src.slice(src.indexOf("row: (", at), src.indexOf("</>", at));
    const nodes: ExNode[] = [];
    const links: ExLink[] = [];
    let between: { back: boolean[]; tunnel: boolean; telepy: boolean } = { back: [], tunnel: false, telepy: false };
    let drawn = 0;
    let skipped = false;
    // `[\s\S]`：排版把一個標籤折成幾行也讀得到。/ `[\s\S]`: a tag folded over several lines is still read.
    for (const m of row.matchAll(/<(Node|Link|Telepy)\b([\s\S]*?)\/>/g)) {
        const attrs = m[2];
        if (m[1] === "Link") {
            between.back.push(/\bback\b/.test(attrs));
            between.tunnel ||= /\btunnel\b/.test(attrs);
            continue;
        }
        if (m[1] === "Telepy") {
            between.telepy = true;
            continue;
        }
        drawn += 1;
        const label = attrs.match(/label=\{(?:t\("([^"]+)"\)|([\w.]+))\}/);
        assert.ok(label, `ForwardKinds.tsx ${kind}: a node without a label: ${m[0]}`);
        const port = attrs.match(/port=\{`([^`]*)`\}/);
        // 用數字當名字的那一站（`localhost`）在不知道那個數字時不畫，連同到它的那一段。
        // A stop named after a value (`localhost`) is not drawn when the value is not known, nor is the stretch that leads to it.
        if (label[2] && value(label[2]) === undefined) {
            between = { back: [], tunnel: false, telepy: false };
            skipped = true;
            continue;
        }
        // 只有最後一站可以不畫：中間少一站的話，它兩邊的那兩段就接錯了。/ Only the last stop may go: without one in the middle, the stretches on either side of it would be joined wrongly.
        assert.ok(!skipped, `ForwardKinds.tsx ${kind}: a stop after one that was left out`);
        const parts = port ? [...port[1].matchAll(/\$\{([\w.]+)\}/g)].map((p) => value(p[1])) : [];
        if (nodes.length > 0) {
            assert.ok(between.back.length > 0, `ForwardKinds.tsx ${kind}: two nodes without a link`);
            assert.ok(between.back.every((b) => b === between.back[0]), `ForwardKinds.tsx ${kind}: arrows both ways between two nodes`);
            links.push({ ...(between.telepy ? { label: same("Telepy") } : {}), ...(between.back[0] ? { back: true as const } : {}), ...(between.tunnel ? { tunnel: true as const } : {}) });
        } else assert.equal(between.back.length, 0, `ForwardKinds.tsx ${kind}: a link before the first node`);
        between = { back: [], tunnel: false, telepy: false };
        nodes.push({
            title: label[1] ? tr(label[1]) : same(value(label[2]) ?? ""),
            ...(port && parts.every((v) => v !== undefined) ? { port: port[1].replace(/\$\{([\w.]+)\}/g, (_, e: string) => value(e) ?? "") } : {}),
            ...(/\bstarts\b/.test(attrs) ? { starts: true as const } : {}),
        });
    }
    assert.equal((row.match(/<Node\b/g) ?? []).length, drawn, `ForwardKinds.tsx ${kind}: a node this could not read`);
    if (!skipped) assert.equal(between.back.length + Number(between.telepy), 0, `ForwardKinds.tsx ${kind}: a link after the last node`);
    return { nodes, links };
}

/** 埠轉發的範例是哪一種：有 ` -R ` 是 remote、` -D ` 是 socks，其他（`telepy forward`、`-L`）是 local。
 * Which kind a forwarding example shows: ` -R ` = remote, ` -D ` = socks, anything else (`telepy forward`, `-L`) = local. */
const forwardKindOf = (lines: readonly string[]): ForwardKind => (lines.some((l) => / -R /.test(l)) ? "remote" : lines.some((l) => / -D /.test(l)) ? "socks" : "local");

/**
 * 這個範例的指令裡自己的數字：`telepy forward <目標> <主機:埠> [--local N]`、`-L 本機:主機:埠`、`-R 裝置埠:主機:本機埠`、
 * `-D 埠`。一次轉好幾個的（兩個 `-L`）沒有「那一組」數字，就一個都不給：圖只畫方向。
 * The numbers of this example's own command. One that forwards several at once (two `-L`) has no single set of them,
 * so none is given: the picture shows the direction only.
 */
function forwardKnown(lines: readonly string[], kind: ForwardKind): Known {
    const all = (re: RegExp) => lines.flatMap((l) => [...l.matchAll(re)]);
    if (kind === "remote") {
        // 回到的是這台電腦自己（localhost）才畫得出「你的電腦 :埠」；指到別台主機的就不給數字。
        // Only one that comes back to this computer itself (localhost) can be drawn as "your computer :port"; one that names another host gets no numbers.
        const r = all(/ -R (\d+):(localhost|127\.0\.0\.1):(\d+)(?=\s|$)/g);
        return r.length === 1 && all(/ -R /g).length === 1 ? { remote: r[0][1], local: r[0][3] } : {};
    }
    if (kind === "socks") {
        // 後面要是空白或行尾：`-D 127.0.0.1:1080` 的 127 不是埠。/ A blank or the line's end has to follow: the 127 of `-D 127.0.0.1:1080` is no port.
        const d = all(/ -D (\d+)(?=\s|$)/g);
        return d.length === 1 && all(/ -D /g).length === 1 ? { local: d[0][1] } : {};
    }
    const l = all(/ -L (\d+):([^:\s]+):(\d+)/g);
    if (l.length > 0) return l.length === 1 ? { local: l[0][1], host: l[0][2], port: l[0][3] } : {};
    const to = all(/^telepy forward \S+ ([^:\s]+):(\d+)/g);
    const local = all(/ --local (\d+)/g);
    return to.length === 1 ? { host: to[0][1], port: to[0][2], ...(local.length === 1 ? { local: local[0][1] } : {}) } : {};
}

function explained(): Explained {
    const src = readFileSync(FORWARD_KINDS_TSX, "utf8");
    const kinds = Object.fromEntries((["local", "remote", "socks"] as const).map((k) => [k, { title: tr(`fwdKinds.${k}`), what: tr(`fwdKinds.${k}What`, EXAMPLE_FORWARD_VALUES[k]), via: FORWARD_VIA[k], path: forwardPath(src, k) }])) as Explained["forward"]["kinds"];
    const forwards = examples.filter((e) => e.topic === "forward");
    const topicsOut: Explained["topics"] = {};
    for (const t of topics) {
        if (t.id !== "forward") assert.ok(Object.hasOwn(TOPIC_SCENES, t.id), `topic ${t.id} has no TOPIC_SCENES entry`);
        topicsOut[t.id] = { what: tr(topicWhat(t.id as CliTopicId)), path: t.id === "forward" ? kinds.local.path : scenePath(t.id as SceneTopic) };
    }
    return {
        topics: topicsOut,
        forward: {
            kinds,
            of: Object.fromEntries(forwards.map((e) => [e.id, forwardKindOf(e.lines)])),
            // 每個範例自己的圖與那一句：數字是它指令裡的；那一句要的數字不齊就用不帶數字的標題。
            // Each example's own picture and sentence, with the numbers of its command; when the sentence's numbers are not all there, the title without numbers is said.
            paths: Object.fromEntries(
                forwards.map((e) => {
                    const kind = forwardKindOf(e.lines);
                    const known = forwardKnown(e.lines, kind);
                    const whole = Object.keys(EXAMPLE_FORWARD_VALUES[kind]).every((k) => known[k] !== undefined);
                    return [e.id, { what: whole ? tr(`fwdKinds.${kind}What`, known as Record<string, string>) : tr(`fwdKinds.${kind}`), path: forwardPath(src, kind, known) }];
                }),
            ),
        },
        words: { starts: tr("fwdKinds.starts") },
        examples: Object.fromEntries(examples.map((e) => [e.id, e.lines.map(pieces)])),
    };
}

test("the CLI's explained examples are current", () => {
    const want = JSON.stringify(explained(), null, 2) + "\n";
    if (process.env.UPDATE_CLI_EXAMPLES) writeFileSync(EXPLAIN, want);
    assert.equal(readFileSync(EXPLAIN, "utf8"), want, "run UPDATE_CLI_EXAMPLES=1 npm test after changing the examples, cliParts.ts, topicScenes.ts, ForwardKinds.tsx or their texts");
});

test("the CLI's explained examples are whole", () => {
    const data = explained();
    const texts: T[] = [];
    const checkPath = (where: string, p: ExPath) => {
        assert.ok(p.nodes.length >= 2, `${where}: fewer than two nodes`);
        assert.equal(p.links.length, p.nodes.length - 1, `${where}: links and nodes`);
        for (const n of p.nodes) texts.push(n.title, ...(n.sub ? [n.sub] : []));
        for (const l of p.links) if (l.label) texts.push(l.label);
    };
    assert.deepEqual(Object.keys(data.topics), topics.map((t) => t.id));
    for (const [id, t] of Object.entries(data.topics)) {
        checkPath(`topic ${id}`, t.path);
        texts.push(t.what);
    }
    for (const [k, kind] of Object.entries(data.forward.kinds)) {
        checkPath(`forward ${k}`, kind.path);
        assert.equal(kind.path.nodes.filter((n) => n.starts).length, 1, `forward ${k}: one node starts`);
        assert.ok(kind.path.links.some((l) => l.tunnel), `forward ${k}: no tunnel`);
        texts.push(kind.title, kind.what);
    }
    assert.deepEqual(Object.keys(data.forward.of), examples.filter((e) => e.topic === "forward").map((e) => e.id));
    // 每個埠轉發範例自己的圖：圖上與那一句裡的每個數字，都是它指令裡有的（圖就畫在指令正上方）。
    // Each forwarding example's own picture: every number in it and in its sentence is one its command has (the picture sits right above the command).
    assert.deepEqual(Object.keys(data.forward.paths), Object.keys(data.forward.of));
    for (const e of examples.filter((x) => x.topic === "forward")) {
        const own = data.forward.paths[e.id];
        checkPath(`forward example ${e.id}`, own.path);
        assert.equal(own.path.nodes.filter((n) => n.starts).length, 1, `${e.id}: one node starts`);
        texts.push(own.what);
        const shown = [...own.path.nodes.map((n) => n.port ?? ""), own.what.en].join(" ");
        for (const number of shown.match(/\d+/g) ?? []) assert.ok(e.lines.some((l) => new RegExp(`(^|\\D)${number}(\\D|$)`).test(l)), `${e.id}: ${number} is in its picture but not in its command`);
    }
    texts.push(data.words.starts);
    assert.deepEqual(Object.keys(data.examples), examples.map((e) => e.id));
    for (const e of examples) {
        const lines = data.examples[e.id];
        assert.equal(lines.length, e.lines.length, `${e.id}: one list of pieces per line`);
        e.lines.forEach((line, i) => {
            const joined = lines[i].map((p, j) => (j > 0 && p.space ? " " : "") + p.text).join("");
            assert.equal(joined.replace(/\s+/g, " "), line.replace(/\s+/g, " "), `${e.id}: the pieces give the line back`);
            if (/(^|[\s(])telepy(\s|$)/.test(line)) assert.ok(lines[i].some((p) => p.label), `${e.id}: "${line}" has no explained part`);
            for (const p of lines[i]) if (p.label) texts.push(p.label);
        });
    }
    for (const t of texts) {
        assert.deepEqual(Object.keys(t), ["en", "zh-TW", "ja"]);
        for (const s of Object.values(t)) {
            assert.ok(s.trim() !== "", `an empty text in ${JSON.stringify(t)}`);
            assert.ok(!s.includes("{"), `an unfilled variable in ${JSON.stringify(t)}`);
        }
    }
});
