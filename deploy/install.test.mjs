// Tests of deploy/install.sh: the script runs for real, under every POSIX shell found here, against a fake release
// server on localhost and a stub `docker` that records each call and plays the daemon's part.
// Run: node --test deploy/install.test.mjs   (scripts/check runs it when deploy/, docker-compose.yml or .env.example change)
//
// install.sh 的測試：腳本真的跑（這台機器上找得到的每個 POSIX shell 各一遍），對著 localhost 上的假 release 伺服器，
// 和一支記下每次呼叫、扮演 Docker daemon 的假 `docker`。

import { test, describe, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, statSync, readdirSync, chmodSync, cpSync, rmSync } from "node:fs";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..");
const SCRIPT = join(HERE, "install.sh");
const real = (p) => { try { return execFileSync("realpath", [p]).toString().trim(); } catch { return p; } };
const SHELLS = ["/bin/sh", "/bin/dash", "/usr/bin/dash", "/bin/bash", "/bin/ash"]
    .filter((s) => existsSync(s))
    .filter((s, i, all) => all.findIndex((t) => real(t) === real(s)) === i);

// ── a fake release server: versions of this checkout's files, signed with a throwaway key ─────
const WORK = mkdtempSync(join(tmpdir(), "telepy-install-test-"));
const keygen = (name, comment) => {
    const f = join(WORK, name);
    execFileSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f", f]);
    return f;
};
const KEY = keygen("release_key", "telepy-release");
const OTHER = keygen("other_key", "other");
const PUBKEY = readFileSync(`${KEY}.pub`, "utf8").trim();

const RELEASES = {}; // "2.41.0" → { file name → Buffer }
function makeRelease(version, { extraEnv = "", corrupt = false, signWith = KEY, claims = version, unsigned = false } = {}) {
    const src = join(WORK, `src-${version}`);
    mkdirSync(join(src, "src/configs/traefik"), { recursive: true });
    cpSync(join(ROOT, "docker-compose.yml"), join(src, "docker-compose.yml"));
    writeFileSync(join(src, ".env.example"), readFileSync(join(ROOT, ".env.example"), "utf8") + extraEnv);
    cpSync(join(ROOT, "src/configs/traefik/dynamic.yml"), join(src, "src/configs/traefik/dynamic.yml"));
    for (const f of ["LICENSE", "NOTICE"]) cpSync(join(ROOT, f), join(src, f));
    writeFileSync(join(src, "VERSION"), `${claims}\n`);
    const tgz = join(WORK, `bundle-${version}.tar.gz`);
    execFileSync("tar", ["-czf", tgz, "-C", src, "VERSION", "docker-compose.yml", ".env.example", "src/configs/traefik/dynamic.yml", "LICENSE", "NOTICE"]);
    const bundle = readFileSync(tgz);
    const hash = createHash("sha256").update(corrupt ? Buffer.from("not it") : bundle).digest("hex");
    const sums = Buffer.from(`${"0".repeat(64)}  telepy-x86_64-unknown-linux-musl.tar.gz\n${hash}  telepy-server.tar.gz\n`);
    const sumsFile = join(WORK, `SHA256SUMS-${version}`);
    writeFileSync(sumsFile, sums);
    rmSync(`${sumsFile}.sig`, { force: true });
    execFileSync("ssh-keygen", ["-q", "-Y", "sign", "-f", signWith, "-n", "telepy-release", sumsFile]);
    RELEASES[version] = { "telepy-server.tar.gz": bundle, SHA256SUMS: sums };
    if (!unsigned) RELEASES[version]["SHA256SUMS.sig"] = readFileSync(`${sumsFile}.sig`);
}
makeRelease("2.41.0");
makeRelease("2.42.0", { extraEnv: "\n# A setting new in 2.42.0.\nNEW_THING=on\n" });
makeRelease("9.0.0", { corrupt: true });
makeRelease("9.1.0", { signWith: OTHER });
makeRelease("9.2.0", { claims: "2.40.0" }); // an older, correctly signed bundle under a newer version's address
makeRelease("9.3.0", { unsigned: true });
let LATEST = "2.41.0";

let server, BASE;
before(async () => {
    server = createServer((req, res) => {
        if (req.url === "/releases/latest") { res.writeHead(302, { location: `/releases/tag/v${LATEST}` }); return res.end(); }
        if (/^\/releases\/tag\/v[\d.]+$/.test(req.url)) { res.writeHead(200); return res.end("release page"); }
        const m = req.url.match(/^\/releases\/download\/v([\d.]+)\/(.+)$/);
        const body = m && RELEASES[m[1]]?.[m[2]];
        if (!body) { res.writeHead(404); return res.end("no"); }
        res.writeHead(200);
        res.end(body);
    });
    await new Promise((r) => server.listen(0, "127.0.0.1", r));
    BASE = `http://127.0.0.1:${server.address().port}`;
});
after(() => { server?.close(); rmSync(WORK, { recursive: true, force: true }); });

// ── the stub docker: one line per call (argv, then two variables as compose would see them) ───
const STUB = `#!/bin/sh
log="$STUB_DIR/calls.log"
printf '%s\\037' "$@" >>"$log"
printf 'SECRET_KEY=%s\\037PROXY_BIND=%s\\n' "\${SECRET_KEY-<unset>}" "\${PROXY_BIND-<unset>}" >>"$log"
# Reads stdin, as "docker compose run" does: under curl | sh that would eat the rest of the script.
cat >/dev/null
case "$1 $2" in
  "info --format") echo "\${STUB_ARCH:-x86_64}"; exit 0 ;;
  "compose version") echo "\${STUB_COMPOSE:-2.29.1}"; exit 0 ;;
  "image inspect") exit 0 ;;
esac
if [ "$1" = inspect ]; then
  if [ "$2" = --format ]; then echo "\${STUB_HEALTH:-healthy}"; exit 0; fi
  [ -n "\${STUB_EXISTING:-}" ] && exit 0
  exit 1
fi
if [ "$1" = run ]; then
  # docker run … -v DIR:/telepy:ro -v DIR/backups:/out -w /telepy IMAGE -c SCRIPT ARGS…: SCRIPT runs in DIR, /out = DIR/backups.
  [ -n "\${STUB_BACKUP_FAILS:-}" ] && { echo "no space left on device" >&2; exit 1; }
  shift; dir=''
  while [ $# -gt 0 ]; do
    case "$1" in
      -v) [ -z "$dir" ] && dir=\${2%%:*}; shift 2 ;;
      --entrypoint|-w|--pull|--network) shift 2 ;;
      --rm) shift ;;
      -c) shift; break ;;
      *) echo "$1" >>"$STUB_DIR/images.log"; shift ;;
    esac
  done
  script=$(printf '%s' "$1" | sed "s#/out/#$dir/backups/#g"); shift
  cd "$dir" && exec sh -c "$script" "$@"
fi
if [ "$1" = compose ]; then
  for a in "$@"; do
    case "$a" in
      pull) [ -n "\${STUB_PULL_FAILS:-}" ] && { echo "pull access denied" >&2; exit 1; }; exit 0 ;;
      migrate) echo "schema is up to date: /data/db.sqlite3"; exit 0 ;;
      create-user)
        if [ -f "$STUB_DIR/admin-exists" ]; then echo "An account named \\"admin\\" already exists." >&2; exit 1; fi
        touch "$STUB_DIR/admin-exists"
        [ -n "\${STUB_LINK_FAILS:-}" ] && { echo "database is locked" >&2; exit 1; }
        echo "Created admin. Setup link (works once, until 2026-12-22 10:00 UTC):"
        echo "/account-setup#tok_created"
        echo "PUBLIC_URL is not set: put Telepy's web address in front of it."
        exit 0 ;;
      reset-password) echo "A new link for admin:"; echo "/account-setup#tok_reset"; exit 0 ;;
      up) [ -n "\${STUB_UP_FAILS:-}" ] && { echo "port is already allocated" >&2; exit 1; }; exit 0 ;;
      doctor) echo "all good"; exit 0 ;;
    esac
  done
  exit 0
fi
exit 0
`;
const QUIET = "#!/bin/sh\nexit 1\n"; // ss / lsof / netstat: no port is busy
// curl: the installed site (through "Traefik" on 127.0.0.1) answers unless STUB_WEB_DOWN; everything else is real curl.
const CURL = `#!/bin/sh
for a in "$@"; do
  case "$a" in
    http://127.0.0.1:*/api/auth/setup-status|http://127.0.0.1:*/login)
      case "$a" in http://127.0.0.1:${"$"}{STUB_RELEASE_PORT}/*) ;; *) [ -n "${"$"}{STUB_WEB_DOWN:-}" ] && exit 22; exit 0 ;; esac ;;
  esac
done
exec /usr/bin/curl "$@"
`;
const BUSY = "#!/bin/sh\necho 'LISTEN 0 4096 0.0.0.0:8787 0.0.0.0:*'\n"; // ss -ltnH as Linux prints it

function sandbox() {
    const dir = mkdtempSync(join(WORK, "case-"));
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "docker"), STUB);
    writeFileSync(join(bin, "curl"), CURL);
    for (const t of ["ss", "lsof", "netstat"]) writeFileSync(join(bin, t), QUIET);
    for (const f of readdirSync(bin)) chmodSync(join(bin, f), 0o755);
    return { dir, bin, home: join(dir, "home"), linkFile: join(dir, "link.txt") };
}
// What a running Telepy leaves behind: a database, its secret key and host keys (the stub's containers write nothing).
function seedState(dir) {
    writeFileSync(join(dir, "telepy-data/db.sqlite3"), "db");
    writeFileSync(join(dir, "telepy-data/secret_key"), "secret");
    writeFileSync(join(dir, "ssh/ssh_host_keys/ssh_host_ed25519_key"), "key");
    writeFileSync(join(dir, "ssh/ssh_host_keys/ssh_host_ed25519_key.pub"), "pub");
    writeFileSync(join(dir, "ssh/ssh_host_keys/ssh_host_rsa_key"), "key");
}

// Asynchronous on purpose: the fake release server lives in this process and must answer while the script runs.
// TELEPY_YES=1: no questions (a test run may still have a /dev/tty to block on).
function run(shell, box, args = [], env = {}, { piped = false } = {}) {
    mkdirSync(box.home, { recursive: true });
    return new Promise((resolve) => {
        const child = spawn(shell, piped ? ["-s", "--", ...args] : [SCRIPT, ...args], {
            env: {
                PATH: `${box.bin}:/usr/bin:/bin:/usr/sbin:/sbin`,
                HOME: box.home,
                STUB_DIR: box.dir,
                TELEPY_RELEASES_URL: `${BASE}/releases`,
                TELEPY_RELEASE_KEYS: PUBKEY,
                TELEPY_HEALTH_WAIT: "6",
                TELEPY_WEB_WAIT: "3",
                STUB_RELEASE_PORT: String(server.address().port),
                TELEPY_YES: "1",
                NO_COLOR: "1",
                ...env,
            },
            stdio: [piped ? "pipe" : "ignore", "pipe", "pipe"],
        });
        if (piped) child.stdin.end(readFileSync(SCRIPT));
        let out = "";
        child.stdout.on("data", (d) => (out += d));
        child.stderr.on("data", (d) => (out += d));
        const timer = setTimeout(() => child.kill("SIGKILL"), 60_000);
        child.on("close", (code) => { clearTimeout(timer); resolve({ code, out }); });
    });
}

function calls(box) {
    const p = join(box.dir, "calls.log");
    if (!existsSync(p)) return [];
    return readFileSync(p, "utf8").split("\n").filter(Boolean).map((line) => {
        const parts = line.split("\x1f");
        const env = Object.fromEntries(parts.slice(-2).map((kv) => kv.split(/=(.*)/s).slice(0, 2)));
        return { argv: parts.slice(0, -2).join(" "), env };
    });
}
const isCompose = (c) => c.argv.startsWith("compose ") && !c.argv.startsWith("compose version");
const composeCalls = (box) => calls(box).filter(isCompose);
// "compose --project-directory D --env-file E -f F [-f G] pull" → "pull"
const verb = (c) => c.argv.replace(/^compose (--project-directory \S+ )?(--env-file \S+ )?(-f \S+ )+/, "");
const envOf = (file) => Object.fromEntries(readFileSync(file, "utf8").split("\n").filter((l) => /^[A-Z][A-Z0-9_]*=/.test(l)).map((l) => l.split(/=(.*)/s).slice(0, 2)));
const clearCalls = (box) => writeFileSync(join(box.dir, "calls.log"), "");
const FRESH = [
    "pull",
    "run --rm --no-deps -T backend migrate",
    "run --rm --no-deps -T backend create-user --admin --expires 24h -- admin",
    "up -d --no-build",
    "exec -T backend telepy-server doctor",
];

for (const shell of SHELLS) {
    describe(`install.sh under ${shell}`, () => {
        test("a new install: checked bundle, .env, the admin before anything is published, then up", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain", "telepy.example.com", "--link-file", box.linkFile]);
            assert.equal(r.code, 0, r.out);
            const dir = join(box.home, "telepy");
            const env = envOf(join(dir, ".env"));
            assert.equal(env.SERVER_DOMAIN, "telepy.example.com");
            assert.equal(env.TELEPY_VERSION, "2.41.0", "the newest release, through /releases/latest");
            assert.equal(env.TELEPY_IMAGE_PREFIX, "ghcr.io/natlee/telepy-");
            assert.equal(env.COMPOSE_PROJECT_NAME, "telepy-main");
            assert.match(env.INTERNAL_API_TOKEN, /^[0-9a-f]{64}$/);
            assert.equal(env.SOCIAL_GOOGLE_CLIENT_ID, "");
            assert.equal(env.SECRET_KEY, "", "the backend generates it into the data directory");
            assert.equal(env.WEB_BIND_IP, "");
            for (const f of [".env", "telepy-data", "ssh/ssh_host_keys", "backups"]) {
                assert.equal(statSync(join(dir, f)).mode & 0o077, 0, `${f} is closed to other users`);
            }
            assert.equal(readFileSync(join(dir, "VERSION"), "utf8").trim(), "2.41.0");
            const marker = readFileSync(join(dir, ".telepy-install"), "utf8");
            assert.match(marker, /^version=2\.41\.0$/m);
            assert.match(marker, /^phase=ready$/m);
            assert.deepEqual(composeCalls(box).map(verb), FRESH);
            assert.ok(composeCalls(box).filter((c) => / run /.test(c.argv)).every((c) => /-f \S+no-logs\.yml/.test(c.argv)), "the bootstrap containers are not logged");
            assert.equal(readFileSync(box.linkFile, "utf8").trim(), "http://telepy.example.com:8787/account-setup#tok_created");
            assert.equal(statSync(box.linkFile).mode & 0o077, 0);
            assert.doesNotMatch(r.out, /tok_created/, "the link is a password: not in ordinary output");
            assert.match(r.out, /signed with Telepy's release key/);
            assert.ok(!existsSync(join(dir, ".telepy-install.lock")));
        });

        test("piped as `curl … | sh -s --`: a command reading stdin doesn't eat the script", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain", "t.example.com"], {}, { piped: true });
            assert.equal(r.code, 0, r.out);
            assert.deepEqual(composeCalls(box).map(verb), FRESH);
            assert.doesNotMatch(r.out, /tok_created/);
            const file = join(box.home, "telepy", "admin-setup-link.txt");
            // Without a terminal the link is in a private file; with one it is printed there instead.
            if (existsSync(file)) {
                assert.match(readFileSync(file, "utf8"), /tok_created/);
                assert.equal(statSync(file).mode & 0o077, 0);
            }
        });

        test("options reach .env; the link takes the public URL", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain=10.0.0.5", "--ssh-domain", "ssh.example.com", "--public-url", "https://t.example.com/",
                "--dir", join(box.dir, "srv"), "--name", "second", "--web-port", "9000", "--ssh-port", "2200", "--local-only",
                "--admin", "boss", "--version", "v2.42.0", "--link-file", box.linkFile]);
            assert.equal(r.code, 0, r.out);
            const env = envOf(join(box.dir, "srv/.env"));
            assert.deepEqual(
                [env.SERVER_DOMAIN, env.SSH_SERVER_DOMAIN, env.PUBLIC_URL, env.PROJECT_NAME, env.COMPOSE_PROJECT_NAME, env.WEB_SERVER_PORT, env.REVERSE_SERVER_SSH_PORT, env.WEB_BIND_IP, env.TELEPY_VERSION],
                ["10.0.0.5", "ssh.example.com", "https://t.example.com", "second", "telepy-second", "9000", "2200", "127.0.0.1", "2.42.0"],
            );
            assert.equal(readFileSync(box.linkFile, "utf8").trim(), "https://t.example.com/account-setup#tok_created");
            assert.ok(composeCalls(box).some((c) => verb(c).endsWith("create-user --admin --expires 24h -- boss")));
        });

        test("--local-only without a public URL: the link points at localhost", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain", "t.example.com", "--local-only", "--link-file", box.linkFile]);
            assert.equal(r.code, 0, r.out);
            assert.equal(readFileSync(box.linkFile, "utf8").trim(), "http://localhost:8787/account-setup#tok_created");
        });

        test("an exported variable never reaches compose (one in .env, one only in the compose file)", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain", "t.example.com"], { SECRET_KEY: "from-my-profile", PROXY_BIND: "0.0.0.0:1" });
            assert.equal(r.code, 0, r.out);
            for (const c of composeCalls(box)) assert.deepEqual(c.env, { SECRET_KEY: "<unset>", PROXY_BIND: "<unset>" }, c.argv);
        });

        // Each refusal leaves nothing behind: no .env, no compose call.
        const refusals = [
            ["no name and no terminal", [], {}, /--domain/],
            ["a name that isn't one", ["--domain", "bad name"], {}, /not a host name/],
            ["an IPv6 literal", ["--domain", "2001:db8::1"], {}, /not a host name/],
            ["a port out of range", ["--domain", "t.example.com", "--web-port", "70000"], {}, /--web-port/],
            ["a port with a leading zero", ["--domain", "t.example.com", "--web-port", "08787"], {}, /--web-port/],
            ["the same port twice", ["--domain", "t.example.com", "--web-port", "2222", "--ssh-port", "2222"], {}, /must differ/],
            ["a public URL with a path", ["--domain", "t.example.com", "--public-url", "https://t.example.com/telepy"], {}, /no path/],
            ["an admin name that is an option", ["--domain", "t.example.com", "--admin", "--help"], {}, /--admin/],
            ["an uppercase --name", ["--domain", "t.example.com", "--name", "Prod"], {}, /--name/],
            ["a four-part version", ["--domain", "t.example.com", "--version", "2.4.1.9"], {}, /release number/],
            ["a checksum that doesn't match", ["--domain", "t.example.com", "--version", "9.0.0"], {}, /does not match its checksum/],
            ["a signature by another key", ["--domain", "t.example.com", "--version", "9.1.0"], {}, /NOT signed/],
            ["no signature at all", ["--domain", "t.example.com", "--version", "9.3.0"], {}, /SHA256SUMS\.sig/],
            ["an older bundle under a newer version", ["--domain", "t.example.com", "--version", "9.2.0"], {}, /is Telepy 2\.40\.0/],
            ["a release that doesn't exist", ["--domain", "t.example.com", "--version", "3.0.0"], {}, /could not download/],
            ["an unknown option", ["--domian", "t.example.com"], {}, /unknown option/],
            ["32-bit ARM Docker", ["--domain", "t.example.com"], { STUB_ARCH: "armv7l" }, /amd64 and arm64/],
            ["Compose 2.17", ["--domain", "t.example.com"], { STUB_COMPOSE: "v2.17.3" }, /too old/],
            ["a Telepy already on this host", ["--domain", "t.example.com"], { STUB_EXISTING: "1" }, /--name/],
            ["--upgrade with nothing installed", ["--upgrade"], {}, /no Telepy installed/],
        ];
        for (const [what, args, env, why] of refusals) {
            test(`refuses: ${what}`, async () => {
                const box = sandbox();
                const r = await run(shell, box, args, env);
                assert.notEqual(r.code, 0, r.out);
                assert.match(r.out, why);
                assert.equal(composeCalls(box).length, 0, "no compose call");
                assert.ok(!existsSync(join(box.home, "telepy", ".env")), "no .env written");
            });
        }

        test("a backend that is healthy but not reachable through Traefik is not a finished install", async () => {
            const box = sandbox();
            const r = await run(shell, box, ["--domain", "t.example.com"], { STUB_WEB_DOWN: "1" });
            assert.notEqual(r.code, 0);
            assert.match(r.out, /does not answer through Traefik/);
            assert.match(readFileSync(join(box.home, "telepy", ".telepy-install"), "utf8"), /^phase=prepared$/m, "the next run continues it");
        });

        test("refuses a busy port", async () => {
            const box = sandbox();
            writeFileSync(join(box.bin, "ss"), BUSY);
            const r = await run(shell, box, ["--domain", "t.example.com"]);
            assert.notEqual(r.code, 0);
            assert.match(r.out, /port 8787 is already in use/);
        });

        test("no random bytes, no install: od failing or short, and no openssl", async () => {
            for (const od of ["#!/bin/sh\nexit 1\n", "#!/bin/sh\necho ' 01 02 03'\n"]) {
                const box = sandbox();
                writeFileSync(join(box.bin, "od"), od);
                writeFileSync(join(box.bin, "openssl"), "#!/bin/sh\nexit 1\n");
                chmodSync(join(box.bin, "od"), 0o755);
                chmodSync(join(box.bin, "openssl"), 0o755);
                const r = await run(shell, box, ["--domain", "t.example.com"]);
                assert.notEqual(r.code, 0);
                assert.match(r.out, /32 random bytes/);
                assert.equal(composeCalls(box).length, 0);
                assert.ok(!existsSync(join(box.home, "telepy", ".env")));
                // Nothing half-written blocks the next try.
                const left = existsSync(join(box.home, "telepy")) ? readdirSync(join(box.home, "telepy")) : [];
                assert.deepEqual(left, []);
            }
        });

        test("an existing link file is replaced by a private one", async () => {
            const box = sandbox();
            writeFileSync(box.linkFile, "old");
            chmodSync(box.linkFile, 0o644);
            const r = await run(shell, box, ["--domain", "t.example.com", "--link-file", box.linkFile]);
            assert.equal(r.code, 0, r.out);
            assert.equal(statSync(box.linkFile).mode & 0o077, 0);
            assert.match(readFileSync(box.linkFile, "utf8"), /tok_created/);
        });

        test("a resumed install takes the port from .env as it is now", async () => {
            const box = sandbox();
            assert.notEqual((await run(shell, box, ["--domain", "t.example.com"], { STUB_UP_FAILS: "1" })).code, 0);
            const dir = join(box.home, "telepy");
            writeFileSync(join(dir, ".env"), readFileSync(join(dir, ".env"), "utf8").replace(/^WEB_SERVER_PORT=8787$/m, "WEB_SERVER_PORT=9090"));
            const r = await run(shell, box, ["--link-file", box.linkFile]);
            assert.equal(r.code, 0, r.out);
            assert.equal(readFileSync(box.linkFile, "utf8").trim(), "http://t.example.com:9090/account-setup#tok_reset");
        });

        test("refuses a directory with other things in it, and a git checkout", async () => {
            for (const [files, why] of [[["notes.txt"], /not empty/], [["docker-compose.yml", ".env"], /not set up by this installer/]]) {
                const box = sandbox();
                const dir = join(box.home, "telepy");
                mkdirSync(dir, { recursive: true });
                for (const f of files) writeFileSync(join(dir, f), "x");
                const r = await run(shell, box, ["--domain", "t.example.com"]);
                assert.notEqual(r.code, 0);
                assert.match(r.out, why);
                assert.equal(composeCalls(box).length, 0);
            }
        });

        test("an install stopped by a failed pull is continued by the same command", async () => {
            const box = sandbox();
            const first = await run(shell, box, ["--domain", "t.example.com"], { STUB_PULL_FAILS: "1" });
            assert.notEqual(first.code, 0);
            assert.deepEqual(composeCalls(box).map(verb), ["pull"], "nothing after the failed pull");
            const dir = join(box.home, "telepy");
            const env1 = readFileSync(join(dir, ".env"), "utf8");
            clearCalls(box);
            const again = await run(shell, box, ["--domain", "t.example.com", "--link-file", box.linkFile]);
            assert.equal(again.code, 0, again.out);
            assert.match(again.out, /Continuing the install/);
            assert.equal(readFileSync(join(dir, ".env"), "utf8"), env1, "same secrets, same .env");
            assert.deepEqual(composeCalls(box).map(verb), FRESH);
        });

        test("an admin created by a run that stopped gets a new link, never a second account", async () => {
            const box = sandbox();
            const first = await run(shell, box, ["--domain", "t.example.com"], { STUB_LINK_FAILS: "1" });
            assert.notEqual(first.code, 0);
            clearCalls(box);
            const again = await run(shell, box, ["--link-file", box.linkFile]);
            assert.equal(again.code, 0, again.out);
            assert.ok(composeCalls(box).some((c) => verb(c).endsWith("reset-password --expires 24h -- admin")));
            assert.equal(readFileSync(box.linkFile, "utf8").trim(), "http://t.example.com:8787/account-setup#tok_reset");
        });

        test("two installs in folders of the same name are two Compose projects", async () => {
            const box = sandbox();
            const a = join(box.dir, "a/telepy"), b = join(box.dir, "b/telepy");
            assert.equal((await run(shell, box, ["--domain", "t.example.com", "--dir", a])).code, 0);
            assert.equal((await run(shell, box, ["--domain", "t.example.com", "--dir", b, "--name", "second", "--web-port", "8788", "--ssh-port", "24243"])).code, 0);
            assert.equal(envOf(join(a, ".env")).COMPOSE_PROJECT_NAME, "telepy-main");
            assert.equal(envOf(join(b, ".env")).COMPOSE_PROJECT_NAME, "telepy-second");
            for (const c of composeCalls(box)) assert.match(c.argv, /--env-file \S+\/\.env /, "every call names its .env");
        });

        test("running it again on the same version only makes sure it runs", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            seedState(dir);
            const before = readFileSync(join(dir, ".env"), "utf8");
            clearCalls(box);
            const r = await run(shell, box, ["--domain", "ignored.example.com"]);
            assert.equal(r.code, 0, r.out);
            assert.equal(readFileSync(join(dir, ".env"), "utf8"), before, ".env untouched");
            assert.deepEqual(composeCalls(box).map(verb), ["up -d --no-build"]);
            assert.match(r.out, /--domain is ignored/);
        });

        // A finished install with its state gone or out of step is not started: an empty database lets the next
        // visitor sign up as admin, new host keys or a new secret key break every device and stored secret.
        const broken = [
            ["no database", (d) => rmSync(join(d, "telepy-data/db.sqlite3")), /db\.sqlite3 is missing/],
            ["an empty database", (d) => writeFileSync(join(d, "telepy-data/db.sqlite3"), ""), /db\.sqlite3 is missing or empty/],
            ["only public host keys", (d) => rmSync(join(d, "ssh/ssh_host_keys/ssh_host_ed25519_key")), /ssh_host_ed25519_key is missing/],
            ["one of the two host keys", (d) => rmSync(join(d, "ssh/ssh_host_keys/ssh_host_rsa_key")), /ssh_host_rsa_key is missing/],
            ["no secret key", (d) => rmSync(join(d, "telepy-data/secret_key")), /secret_key is missing/],
            ["an empty INTERNAL_API_TOKEN", (d) => writeFileSync(join(d, ".env"), readFileSync(join(d, ".env"), "utf8").replace(/^INTERNAL_API_TOKEN=.*$/m, "INTERNAL_API_TOKEN=")), /64 hex/],
            ["a restored .env of another version", (d) => writeFileSync(join(d, ".env"), readFileSync(join(d, ".env"), "utf8").replace(/^TELEPY_VERSION=.*$/m, "TELEPY_VERSION=2.40.0")), /asks for Telepy 2\.40\.0/],
        ];
        for (const [what, breakIt, why] of broken) {
            test(`a finished install is not started with ${what}`, async () => {
                const box = sandbox();
                assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
                const dir = join(box.home, "telepy");
                seedState(dir);
                breakIt(dir);
                clearCalls(box);
                const r = await run(shell, box, []);
                assert.notEqual(r.code, 0);
                assert.match(r.out, why);
                assert.equal(composeCalls(box).length, 0);
            });
        }

        test("an upgrade stopped halfway whose backup is gone makes no new backup of half-upgraded data", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            seedState(dir);
            assert.notEqual((await run(shell, box, ["--version", "2.42.0"], { STUB_UP_FAILS: "1" })).code, 0);
            for (const f of readdirSync(join(dir, "backups"))) rmSync(join(dir, "backups", f));
            clearCalls(box);
            const r = await run(shell, box, []);
            assert.notEqual(r.code, 0);
            assert.match(r.out, /backup .* is gone/);
            assert.equal(calls(box).filter((c) => c.argv.startsWith("run ") || / stop/.test(c.argv)).length, 0);
        });

        test("--upgrade: pull first, then stop, back up, new files, .env merged, up", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            writeFileSync(join(dir, ".env"), readFileSync(join(dir, ".env"), "utf8").replace(/^TRUSTED_PROXY_IPS=$/m, "TRUSTED_PROXY_IPS=172.18.0.1"));
            seedState(dir);
            clearCalls(box);
            LATEST = "2.42.0";
            const r = await run(shell, box, ["--upgrade"]);
            LATEST = "2.41.0";
            assert.equal(r.code, 0, r.out);
            const order = calls(box).map((c) => (isCompose(c) ? verb(c) : c.argv.split(" ").slice(0, 2).join(" ")))
                .filter((v) => !/^(info|inspect|compose version)/.test(v));
            assert.deepEqual(order, ["ps -a", "pull", "image inspect", "stop", "run --rm", "up -d --no-build --remove-orphans", "exec -T backend telepy-server doctor"], "the project's containers are checked to be ours first");
            const pull = composeCalls(box).find((c) => verb(c) === "pull");
            assert.match(pull.argv, /--env-file \S+env\.next -f \S+bundle\/docker-compose\.yml/, "the new version's images, before anything stops");
            assert.deepEqual(readFileSync(join(box.dir, "images.log"), "utf8").trim().split("\n"), ["ghcr.io/natlee/telepy-server:2.41.0"], "the backup runs on the image already here");
            const env = envOf(join(dir, ".env"));
            assert.equal(env.TELEPY_VERSION, "2.42.0");
            assert.equal(env.TRUSTED_PROXY_IPS, "172.18.0.1", "the person's value is kept");
            assert.match(readFileSync(join(dir, ".env"), "utf8"), /^# NEW_THING=$/m, "a new variable comes in commented out");
            const marker = readFileSync(join(dir, ".telepy-install"), "utf8");
            assert.match(marker, /^version=2\.42\.0$/m);
            assert.doesNotMatch(marker, /^upgrading_to=/m);
            const backups = readdirSync(join(dir, "backups"));
            assert.equal(backups.length, 1);
            assert.match(backups[0], /^telepy-2\.41\.0-\d{8}-\d{6}\.tar\.gz$/);
            const archive = join(dir, "backups", backups[0]);
            const listed = execFileSync("tar", ["-tzf", archive]).toString().split("\n").map((l) => l.replace(/^\.\//, ""));
            for (const f of ["telepy-data/db.sqlite3", "telepy-data/secret_key", "ssh/ssh_host_keys/ssh_host_ed25519_key", ".env", "docker-compose.yml", ".telepy-install", "VERSION", ".env.example"]) {
                assert.ok(listed.includes(f), `${f} in the backup`);
            }
            const oldMarker = execFileSync("tar", ["-xzOf", archive, ".telepy-install"]).toString();
            assert.match(oldMarker, /^version=2\.41\.0$/m, "restoring the backup restores 2.41.0's marker");
            assert.doesNotMatch(oldMarker, /upgrading_to/);
        });

        test("--upgrade with a failed pull changes nothing", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            seedState(dir);
            const before = readFileSync(join(dir, ".env"), "utf8");
            clearCalls(box);
            const r = await run(shell, box, ["--version", "2.42.0"], { STUB_PULL_FAILS: "1" });
            assert.notEqual(r.code, 0);
            assert.match(r.out, /nothing was changed/);
            assert.deepEqual(composeCalls(box).map(verb), ["pull"]);
            assert.equal(readFileSync(join(dir, ".env"), "utf8"), before);
            assert.deepEqual(readdirSync(join(dir, "backups")), []);
        });

        test("--upgrade whose backup fails starts the old version again", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            seedState(dir);
            const before = readFileSync(join(dir, ".env"), "utf8");
            clearCalls(box);
            const r = await run(shell, box, ["--version", "2.42.0"], { STUB_BACKUP_FAILS: "1" });
            assert.notEqual(r.code, 0);
            assert.match(r.out, /started again/);
            assert.deepEqual(composeCalls(box).map(verb), ["pull", "stop", "up -d --no-build"]);
            assert.equal(readFileSync(join(dir, ".env"), "utf8"), before);
            assert.doesNotMatch(readFileSync(join(dir, ".telepy-install"), "utf8"), /upgrading_to/);
        });

        test("an upgrade stopped after its backup is finished by the next run, with that backup", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com"])).code, 0);
            const dir = join(box.home, "telepy");
            seedState(dir);
            const first = await run(shell, box, ["--version", "2.42.0"], { STUB_UP_FAILS: "1" });
            assert.notEqual(first.code, 0);
            assert.match(readFileSync(join(dir, ".telepy-install"), "utf8"), /^upgrading_to=2\.42\.0$/m);
            clearCalls(box);
            const again = await run(shell, box, []);
            assert.equal(again.code, 0, again.out);
            assert.match(again.out, /Continuing the upgrade to 2\.42\.0/);
            assert.ok(!calls(box).some((c) => c.argv.startsWith("run ")), "no second backup");
            assert.equal(readdirSync(join(dir, "backups")).length, 1);
            assert.match(readFileSync(join(dir, ".telepy-install"), "utf8"), /^version=2\.42\.0$/m);
        });

        test("refuses to go back to an older release", async () => {
            const box = sandbox();
            assert.equal((await run(shell, box, ["--domain", "t.example.com", "--version", "2.42.0"])).code, 0);
            seedState(join(box.home, "telepy"));
            clearCalls(box);
            const r = await run(shell, box, ["--version", "2.41.0"]);
            assert.notEqual(r.code, 0);
            assert.match(r.out, /older than the installed 2\.42\.0/);
            assert.equal(composeCalls(box).length, 0);
        });
    });
}

test("install.sh trusts the same release keys as the backend (release_key.rs)", () => {
    const rust = readFileSync(join(ROOT, "src/backend-api/src/release_key.rs"), "utf8");
    const start = rust.indexOf("pub const RELEASE_KEYS");
    const backend = [...rust.slice(start, rust.indexOf("];", start)).matchAll(/"(ssh-ed25519 [^"]+)"/g)].map((m) => m[1]);
    const sh = readFileSync(SCRIPT, "utf8").match(/^RELEASE_KEYS="([^"]*)"$/m)?.[1].split("\n");
    assert.ok(backend.length > 0, "found the backend's keys");
    assert.deepEqual(sh, backend);
});

test("the release bundle carries exactly the files install.sh installs", () => {
    const workflow = readFileSync(join(ROOT, ".github/workflows/release-cli.yml"), "utf8");
    const packed = workflow.match(/-cf - (VERSION [^|]+)\|/)?.[1].trim().split(/\s+/);
    const installed = readFileSync(SCRIPT, "utf8").match(/install_files\(\) \{[^\n]*\n\s+for f in ([^;]+); do/)?.[1].trim().split(/\s+/);
    assert.ok(packed && installed, "found both lists");
    assert.deepEqual([...packed].sort(), [...installed].sort());
});

test("at least two shells ran the script", () => {
    assert.ok(SHELLS.length >= 2, `only ${SHELLS.join(", ")}`);
});
