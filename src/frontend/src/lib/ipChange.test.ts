// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";
import { ipChangeNotice } from "./ipChange.ts";

const geo = (country: string | null, org: string | null, asn: number | null) => ({ scope: "public", country, org, asn, source: "DB-IP" });

test("the sentence follows how the address moved, with each place when known", () => {
    const base = { tunnel_name: "office-pi", ip: "203.0.113.9", previous_ip: "198.51.100.1" };
    assert.deepEqual(ipChangeNotice(base, "en"), { key: "tunnels.ipChangedToast", vars: { name: "office-pi", ip: "203.0.113.9", previous: "198.51.100.1" } });
    assert.equal(ipChangeNotice({ ...base, change: "unknown" }, "en")?.key, "tunnels.ipChangedToast");
    const network = ipChangeNotice({ ...base, change: "network", geo: geo("TW", "Example Mobile", 64501), previous_geo: geo("TW", "Example Net", 64500) }, "en");
    assert.deepEqual(network, { key: "tunnels.ipChangedNetworkToast", vars: { name: "office-pi", ip: "203.0.113.9, Taiwan · Example Mobile", previous: "198.51.100.1, Taiwan · Example Net" } });
    const country = ipChangeNotice({ ...base, change: "country", geo: geo("JP", null, null), previous_geo: null }, "zh-TW");
    assert.deepEqual(country, { key: "tunnels.ipChangedCountryToast", vars: { name: "office-pi", ip: "203.0.113.9, 日本", previous: "198.51.100.1" } });
});

test("a message without both addresses says nothing", () => {
    assert.equal(ipChangeNotice({ tunnel_name: "office-pi", ip: "203.0.113.9" }, "en"), null);
    assert.equal(ipChangeNotice({ ip: 1, previous_ip: "198.51.100.1" }, "en"), null);
    assert.equal(ipChangeNotice({ ip: "203.0.113.9", previous_ip: "198.51.100.1" }, "en")?.vars.name, "");
});
