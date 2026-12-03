import { test } from "node:test";
import assert from "node:assert/strict";
import { createElement as h, Fragment } from "react";
import {
    decodeValue,
    EMPTY_VALUE,
    encodeValue,
    flatOptions,
    isOptionGroup,
    readOptions,
    selectedOption,
} from "./selectOptions.ts";

test("options keep their order, values become strings", () => {
    const entries = readOptions([
        h("option", { key: "a", value: "" }, "All"),
        h("option", { key: "b", value: 7 }, "Seven"),
        h("option", { key: "c", value: "x", disabled: true }, "Off"),
    ]);
    assert.deepEqual(
        flatOptions(entries).map((o) => [o.value, o.label, o.disabled]),
        [["", "All", false], ["7", "Seven", false], ["x", "Off", true]],
    );
});

test("arrays, fragments and conditionals are flattened; anything else is skipped", () => {
    const entries = readOptions([
        false,
        null,
        h(Fragment, { key: "f" }, h("option", { value: "1" }, "One"), [h("option", { key: "2", value: "2" }, "Two")]),
        h("div", { key: "d" }, "not an option"),
        "stray text",
        [h("option", { key: "3", value: "3" }, "Three")],
    ]);
    assert.deepEqual(flatOptions(entries).map((o) => o.value), ["1", "2", "3"]);
});

test("an option without a value uses its text", () => {
    const [entry] = readOptions(h("option", null, "Port ", 22));
    assert.equal(isOptionGroup(entry), false);
    assert.equal((entry as { value: string }).value, "Port 22");
});

test("groups keep their label and pass disabled down", () => {
    const entries = readOptions([
        h("option", { key: "top", value: "top" }, "Top"),
        h("optgroup", { key: "g1", label: "Roles" }, h("option", { value: "r1" }, "Admin")),
        h("optgroup", { key: "g2", label: "Groups", disabled: true }, h("option", { value: "g1" }, "Ops")),
    ]);
    assert.equal(entries.length, 3);
    const [, roles, groups] = entries;
    assert.ok(isOptionGroup(roles) && isOptionGroup(groups));
    assert.equal(roles.label, "Roles");
    assert.deepEqual(roles.options.map((o) => [o.value, o.disabled]), [["r1", false]]);
    assert.deepEqual(groups.options.map((o) => [o.value, o.disabled]), [["g1", true]]);
    assert.deepEqual(flatOptions(entries).map((o) => o.value), ["top", "r1", "g1"]);
});

test("keys are unique across groups and fragments, with or without a key of their own", () => {
    const entries = readOptions([
        ...["a", "b", "c"].map((v) => h("option", { key: v, value: v }, v)),
        h("optgroup", { key: "g1", label: "One" }, h("option", { value: "1" }, "1"), h("option", { value: "2" }, "2")),
        h("optgroup", { key: "g2", label: "Two" }, h("option", { value: "3" }, "3"), h("option", { value: "4" }, "4")),
        h(Fragment, { key: "f" }, h("option", { value: "5" }, "5")),
    ]);
    const keys = flatOptions(entries).map((o) => o.key);
    assert.equal(new Set(keys).size, keys.length);
});

test("the selected option: first match, none when the value is not listed", () => {
    const entries = readOptions([
        h("option", { key: "a", value: "" }, "All"),
        h("option", { key: "b", value: "1" }, "First"),
        h("option", { key: "c", value: "1" }, "Second"),
    ]);
    assert.equal(selectedOption(entries, "")?.label, "All");
    assert.equal(selectedOption(entries, "1")?.label, "First");
    assert.equal(selectedOption(entries, "9"), undefined);
    assert.equal(selectedOption(entries, undefined), undefined);
});

test("the empty value survives the round trip", () => {
    assert.equal(encodeValue(""), EMPTY_VALUE);
    assert.equal(decodeValue(encodeValue("")), "");
    assert.equal(encodeValue("view"), "view");
    assert.equal(decodeValue("view"), "view");
});
