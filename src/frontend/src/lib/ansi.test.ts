import { test } from "node:test";
import assert from "node:assert/strict";
import { ansiRuns, isTabular, stripAnsi } from "./ansi.ts";
import { CLI_EXAMPLES } from "./cliExamples.gen.ts";

const E = "\x1b[";

test("plain text is one run", () => {
    assert.deepEqual(ansiRuns("hello"), [{ text: "hello" }]);
    assert.deepEqual(ansiRuns(""), []);
});

test("the CLI's styles become runs, and a reset ends them", () => {
    assert.deepEqual(ansiRuns(`${E}2mNAME${E}0m  ${E}32monline${E}0m`), [{ text: "NAME", dim: true }, { text: "  " }, { text: "online", fg: "green" }]);
    assert.deepEqual(ansiRuns(`${E}1;36m@@${E}0m x`), [{ text: "@@", bold: true, fg: "cyan" }, { text: " x" }]);
    assert.deepEqual(ansiRuns(`${E}91mbright${E}39m plain`), [{ text: "bright", fg: "red" }, { text: " plain" }]);
    // 不認得的碼略過，字照印。/ Unknown codes are skipped; the text stays.
    assert.deepEqual(ansiRuns(`${E}4munder${E}0m`), [{ text: "under" }]);
});

test("the sample outputs strip to their text, and every escape is one the page draws", () => {
    let coloured = 0;
    for (const e of CLI_EXAMPLES) {
        for (const l of e.output) {
            if (l.includes("\x1b")) coloured++;
            const runs = ansiRuns(l);
            assert.equal(runs.map((r) => r.text).join(""), stripAnsi(l), `${e.id}: ${JSON.stringify(l)}`);
            assert.ok(!stripAnsi(l).includes("\x1b"), `${e.id}: only SGR escapes`);
        }
    }
    assert.ok(coloured > 20, `${coloured} coloured lines: the samples are the terminal's look`);
});

test("columns are kept on one line, a finished copy's line wraps", () => {
    for (const [line, tabular] of [["ID  TUNNEL", true], [`${E}2mID${E}0m  ${E}2mTUNNEL${E}0m`, true], [`${E}32m✓${E}0m rsync  ./project → box:~/ (3 files, 22 KB)`, false], ["✓ rsync  a → b  c", true], ["plain words", false]] as const) {
        assert.equal(isTabular(line), tabular, line);
    }
});
