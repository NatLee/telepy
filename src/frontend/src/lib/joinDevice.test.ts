import { test } from "node:test";
import assert from "node:assert/strict";
import { PLATFORMS } from "./devicePlatforms.ts";
import { DEFAULT_CHOICE, JOIN_DEVICES, joinDeviceOf, kindOf, parseChoice, storedChoice, usesSudo, type JoinChoice } from "./joinDevice.ts";

test("each choice gives its own kind of command, and only a system with sudo asks for it", () => {
    const seen = JOIN_DEVICES.flatMap((device) => (["docker", "compose"] as const).map((container) => ({ device, container, sudo: true }))).map((c) => `${storedChoice(c)}: ${kindOf(c)}${usesSudo(c) ? " sudo" : ""}`);
    assert.deepEqual([...new Set(seen)], ["linux: posix sudo", "macos: posix sudo", "openwrt: openwrt", "windows: windows", "docker: docker", "compose: compose", "unix: posix sudo"]);
    assert.equal(usesSudo({ ...DEFAULT_CHOICE, sudo: false }), false);
});

test("the choice is remembered without sudo, and anything unknown is the default", () => {
    for (const c of [{ device: "docker", container: "compose", sudo: false }, { device: "openwrt", container: "docker", sudo: false }] satisfies JoinChoice[]) {
        assert.deepEqual(parseChoice(storedChoice(c)), { ...c, sudo: true });
    }
    for (const bad of [null, "", "raspberrypi", "{}"]) assert.deepEqual(parseChoice(bad), DEFAULT_CHOICE);
});

test("every platform the one command supports has a tile", () => {
    for (const p of PLATFORMS) assert.equal(JOIN_DEVICES.includes(joinDeviceOf(p.id)), p.join !== "no", p.id);
    assert.deepEqual(PLATFORMS.map((p) => `${p.id}: ${joinDeviceOf(p.id)}`).filter((x) => x.split(": ")[0] !== x.split(": ")[1]), ["raspberrypi: linux"], "each its own tile, but a Raspberry Pi is Linux");
});
