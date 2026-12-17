import { test } from "node:test";
import assert from "node:assert/strict";
import { portGlyph } from "./portGlyph.ts";

const web = { url: "http://localhost:1/", title: null, proto: null };
const other = { url: null, title: null, proto: null };

test("a port's drawing follows the service its name or title says", () => {
    assert.equal(portGlyph({ ...web, title: "noVNC" }, "noVNC"), "screen");
    assert.equal(portGlyph({ ...web, title: "pve - Proxmox Virtual Environment" }, null), "server");
    assert.equal(portGlyph(web, "Portainer"), "box");
    assert.equal(portGlyph(web, "Vite + React + TS"), "code");
    assert.equal(portGlyph(web, "Grafana"), "chart");
    assert.equal(portGlyph(web, "Home Assistant"), "home");
    assert.equal(portGlyph(web, "Plex"), "media");
    assert.equal(portGlyph(web, "Pi-hole Admin Console"), "network");
    assert.equal(portGlyph(web, "Nextcloud"), "folder");
    assert.equal(portGlyph({ ...other, proto: "ssh" }, "SSH"), "terminal");
    assert.equal(portGlyph(other, "PostgreSQL"), "database");
    assert.equal(portGlyph(other, "Printer"), "printer");
});

test("an unknown port is a page when the browser can open it, else a jack", () => {
    assert.equal(portGlyph(web, null), "page");
    assert.equal(portGlyph(web, "My dashboard"), "page");
    assert.equal(portGlyph(other, null), "socket");
    assert.equal(portGlyph(other, "SOMETHING"), "socket");
});

test("whole words only for short service names", () => {
    // 「ilo」不能吃掉 Pilot，「ssh」不能吃掉 Classhub。/ "ilo" must not match Pilot, nor "ssh" Classhub.
    assert.equal(portGlyph(web, "Pilot"), "page");
    assert.equal(portGlyph(web, "Classhub"), "page");
    assert.equal(portGlyph(web, "Perplexica"), "page");
    assert.equal(portGlyph(web, "Jellyfin Invite"), "media");
});
