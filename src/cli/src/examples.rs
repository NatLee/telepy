//! 範例：`telepy` 唯一一份。`<指令> --help` 結尾的 Examples、`telepy examples [主題|指令]`、網頁 CLI 頁的範例與指令表
//! 都從這裡來：網頁的 `src/frontend/src/lib/cliExamples.gen.ts` 由它產生（`UPDATE_CLI_EXAMPLES=1 npm test`），
//! `en.ts` 的 `cli.ex.<id>` / `cli.ex.<id>Note` / `cli.topic.<id>` 要跟這裡的英文一字不差（網頁的測試會比），指令速查頁的
//! telepy 指令也要跟這裡的轉發範例一樣（同一個測試）。每一行都會被 clap 解析一次（下面的測試），參數改了範例就跟著壞。
//! 佔位字：`<tunnel>`、`<account>`、`<tunnel2>`、`<label>`、`<group>`、`<snippet>`、`<url>`；網頁換成這個人自己的。
//! 改這個檔要守的格式（網頁的測試用正規表示式讀它）：每個欄位一行、字串用一般的 `"…"`（不用 raw string）。
//!
//! The examples, once: the Examples at the end of `<command> --help`, `telepy examples [topic|command]`, and the web
//! CLI page's examples and command list all come from here. The web's `lib/cliExamples.gen.ts` is generated from it
//! (`UPDATE_CLI_EXAMPLES=1 npm test`), `en.ts`'s `cli.ex.<id>` / `cli.ex.<id>Note` / `cli.topic.<id>` must equal the
//! English here (the web test compares them), and the command sheet's telepy commands must match the forwarding
//! examples (same test). Every line is parsed by clap (tests below), so a changed flag breaks its examples.
//! Placeholders: `<tunnel>`, `<account>`, `<tunnel2>`, `<label>`, `<group>`, `<snippet>`, `<url>`; the web fills in
//! the person's own. Keep the format the web test reads with regexes: one field per line, plain `"…"` strings.

use crate::color;
use anyhow::{bail, Result};
use std::fmt::Write as _;

pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    /// 開頭一句（網頁的 `cli.topic.<id>Intro`）；空字串 = 沒有。/ An opening sentence (the web's `cli.topic.<id>Intro`); "" = none.
    pub intro: &'static str,
}

pub struct Example {
    /// 網頁的翻譯 key：`cli.ex.<id>`、`cli.ex.<id>Note`。/ The web's keys.
    pub id: &'static str,
    pub topic: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    /// 一行一條指令（shell 語法）。/ One shell line each.
    pub lines: &'static [&'static str],
    /// 要什麼：scope、`ssh-key`（系統的 OpenSSH 用你的金鑰）或 `tunnels:manage`（只有 API token 有）。
    /// What it needs: a scope, `ssh-key` (the system's OpenSSH logs in with your key) or `tunnels:manage` (tokens only).
    pub needs: &'static [&'static str],
    /// 終端機印出來的樣子（一行一個字串；空 = 沒有可看的輸出，例如互動式的指令）。真的跑出來的：SSH lab 上的
    /// `office-pi` / `nas-box`、帳號 `pi`、使用者 `alice`，路徑與伺服器位址換成示意的，太長的用 `…` 省略。
    /// 取樣的終端機是 78 格寬（句子在那裡折行、放不下的表格一筆一段）：印在範例底下縮兩格，剛好是 80 格的終端機。
    /// 範例有好幾行指令時，`$ ` 開頭的那行是指令。
    /// What the terminal prints (a string per line; empty = nothing worth showing, e.g. an interactive command). From
    /// real runs on the SSH lab (`office-pi` / `nas-box`, account `pi`, user `alice`) with paths and the server address
    /// made generic and long output cut with `…`. The sampling terminal is 78 columns wide (sentences wrap there and a
    /// table that does not fit becomes one block per row): printed under its example, indented two cells, that is an
    /// 80-column terminal. It is the layout for people, in its colours: SGR escapes
    /// (`\u{1b}[…m`, nothing else) as the CLI prints them in a terminal; `tests/samples.rs` takes the runs again
    /// after a layout change. `telepy examples --output` strips them when colour is off, the web draws them. With several commands, a line starting with `$ ` is a command.
    pub output: &'static [&'static str],
    /// 沒有範例輸出時，一次執行會看到什麼：`QUIET` 裡的一種（`shell`、`silent`…）；有輸出就是空字串。每個範例一定有
    /// 其中一個——有輸出，或說得出為什麼沒有。網頁照這個 id 顯示翻譯過的那句（`cli.quiet.<id>`）。
    /// What a run shows when there is no sample output: one kind from `QUIET` (`shell`, `silent`…); "" when there is
    /// output. Every example has one or the other: output, or the reason there is none. The web shows the translated
    /// sentence for the id (`cli.quiet.<id>`).
    pub quiet: &'static str,
}

/// 沒有範例輸出的幾種原因（id、英文的一句）。順序 = 網頁產生檔裡的順序。
/// Why an example has no sample output (id, one English sentence). The order is the web's generated order.
pub const QUIET: &[(&str, &str)] = &[
    ("shell", "Opens a session on the device: what you see next is the device's own prompt."),
    ("silent", "Prints nothing when it works: it keeps running until you press Ctrl+C."),
    ("browser", "Continues in your browser: you finish there, and the terminal says when it is done."),
    ("asks", "Asks in the terminal first (a password or a code); what it prints depends on your answers."),
    ("admin", "Needs admin rights on this computer first, lists what it routes and stays up until you press Ctrl+C."),
    ("service", "Needs the remote browser service on the Telepy server; it prints the browser's id, or what the page says."),
    ("replay", "Replays the recording in this terminal: what you see is what that session showed."),
];

/// `quiet` 那一句（英文）。/ The sentence for a `quiet` kind.
pub fn quiet_text(kind: &str) -> Option<&'static str> {
    QUIET.iter().find(|(id, _)| *id == kind).map(|(_, text)| *text)
}

/// 範例輸出取樣時終端機的寬度（`tests/samples.rs` 用同一個數字）。/ How wide the terminal is while the sample output is taken (`tests/samples.rs` uses the same number).
pub const SAMPLE_COLUMNS: usize = 78;

/// 順序 = 網頁的主題順序。/ The web's topic order.
pub const TOPICS: &[Topic] = &[
    Topic {
        id: "everyday",
        title: "Everyday",
        intro: "",
    },
    Topic {
        id: "forward",
        title: "Port forwarding",
        intro: "One port: telepy forward waits until it answers and prints the address (--open opens it). Several ports, the other direction (-R) or a SOCKS proxy (-D): telepy ssh -N with the flags ssh uses. A whole network: telepy vpn. The device makes the connection to the host, so only the device has to reach it.",
    },
    Topic {
        id: "vpn",
        title: "VPN",
        intro: "telepy vpn reaches the network behind a device by its own addresses: every host and every port, without one forward per port. It needs admin rights on this computer for the network device and its routes; --check tries it first, without admin rights.",
    },
    Topic {
        id: "many",
        title: "Many devices",
        intro: "",
    },
    Topic {
        id: "files",
        title: "Files",
        intro: "",
    },
    Topic {
        id: "sessions",
        title: "Sessions & recordings",
        intro: "",
    },
    Topic {
        id: "toolbox",
        title: "Toolbox",
        intro: "",
    },
    Topic {
        id: "network",
        title: "Network & browser",
        intro: "",
    },
    Topic {
        id: "ci",
        title: "Scripts & CI",
        intro: "",
    },
    Topic {
        id: "setup",
        title: "Sign-in & upkeep",
        intro: "",
    },
];

pub const EXAMPLES: &[Example] = &[
    // ---------------------------------------------------------------- everyday
    Example {
        id: "ls",
        topic: "everyday",
        title: "Your tunnels",
        note: "Every tunnel you can use, with health, latency, accounts and labels.",
        lines: &["telepy ls"],
        needs: &["tunnels:read"],
        output: &["\u{1b}[2mNAME\u{1b}[0m       \u{1b}[2mHEALTH\u{1b}[0m  \u{1b}[2mLATENCY\u{1b}[0m  \u{1b}[2mACCOUNTS\u{1b}[0m  \u{1b}[2mLABELS\u{1b}[0m    \u{1b}[2mGROUP\u{1b}[0m  \u{1b}[2mSEEN\u{1b}[0m", "office-pi  \u{1b}[32monline\u{1b}[0m  \u{1b}[2m-\u{1b}[0m        pi        env=prod         now", "nas-box    \u{1b}[32monline\u{1b}[0m  \u{1b}[2m-\u{1b}[0m        admin     env=prod         now", "\u{1b}[2m2 tunnels, 2 online\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "lsJson",
        topic: "everyday",
        title: "Only the online ones, as JSON",
        note: "For scripts: pipe it into jq.",
        lines: &["telepy ls --online --json"],
        needs: &["tunnels:read"],
        output: &["[", "  {", "    \"accounts\": [", "      \"pi\"", "    ],", "    \"group\": null,", "    \"health\": \"online\",", "    \"id\": 1,", "    \"labels\": [", "      \"env=prod\"", "    ],", "    \"last_seen_at\": null,", "    \"latency_ms\": null,", "    \"name\": \"office-pi\",", "    \"permission\": \"owner\",", "    \"pinned\": false", "  },", "  …", "]"],
        quiet: "",
    },
    Example {
        id: "status",
        topic: "everyday",
        title: "One device's status and IP addresses",
        note: "Health, latency, its public and LAN addresses, hostname, uptime, device facts and warnings.",
        lines: &["telepy status <tunnel>"],
        needs: &["tunnels:read"],
        output: &["\u{1b}[1mTunnel\u{1b}[0m", "  \u{1b}[2mname\u{1b}[0m        \u{1b}[1moffice-pi\u{1b}[0m", "  \u{1b}[2mhealth\u{1b}[0m      \u{1b}[32monline\u{1b}[0m", "  \u{1b}[2mlatency\u{1b}[0m     -", "  \u{1b}[2maccounts\u{1b}[0m    pi", "  \u{1b}[2mlabels\u{1b}[0m      env=prod", "  \u{1b}[2mpermission\u{1b}[0m  owner", "", "\u{1b}[1mAddresses\u{1b}[0m", "  \u{1b}[2maddress\u{1b}[0m     203.0.113.7", "  \u{1b}[2mseen from\u{1b}[0m   172.19.0.1", "  \u{1b}[2mlan\u{1b}[0m         192.168.1.20/24 (eth0)", "              10.0.0.5/24 (wlan0)", "  \u{1b}[2mconnected\u{1b}[0m   since 2026-12-12 22:38 (just now)", "", "\u{1b}[1mDevice\u{1b}[0m", "  \u{1b}[2mhostname\u{1b}[0m    office-pi", "  …", "", "\u{1b}[1mUptime\u{1b}[0m", "  \u{1b}[2m24 hours\u{1b}[0m    100.0%", "  \u{1b}[2m7 days\u{1b}[0m      100.0%"],
        quiet: "",
    },
    Example {
        id: "ssh",
        topic: "everyday",
        title: "A shell on the device",
        note: "With the tunnel's default account. Nothing to set up in ~/.ssh first.",
        lines: &["telepy ssh <tunnel>"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "shell",
    },
    Example {
        id: "sshAccount",
        topic: "everyday",
        title: "Another account, one command",
        note: "<tunnel>@<account> picks the account; after -- comes a command instead of a shell.",
        lines: &["telepy ssh <tunnel>@<account> -- uname -a"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["Linux office-pi 7.2.12… #1 SMP PREEMPT Thu Oct 22 22:17:17 UTC 2026 aarch64 GNU/Linux"],
        quiet: "",
    },
    Example {
        id: "sshVia",
        topic: "everyday",
        title: "Keep to one of Telepy's ports",
        note: "telepy ssh, scp, sftp and the blocks config install writes try Telepy's SSH port first and use its web port when that doesn't answer, without asking. --via ssh or --via web keeps to one port and fails when it can't be reached; telepy doctor shows which port is in use.",
        lines: &["telepy ssh <tunnel> --via ssh", "telepy config install --all --via web"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["$ telepy config install --all --via web", "\u{1b}[32m✓\u{1b}[0m Added `Include telepy.d/*.conf` at the top of ~/.ssh/config, so ssh reads", "  Telepy's hosts before your own `Host *` defaults.", "\u{1b}[32m✓\u{1b}[0m Wrote 2 host(s) to ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf:", "  nas-box, office-pi. Connect with: ssh nas-box", "\u{1b}[32m✓\u{1b}[0m They reach Telepy only through its web port (carried by telepy)."],
        quiet: "",
    },
    Example {
        id: "keysAdd",
        topic: "everyday",
        title: "Add this computer's SSH key",
        note: "Opens the Keys page with the key filled in; you confirm it there (a sign-in from the terminal can't add keys on its own). No key yet? It makes one with ssh-keygen first.",
        lines: &["telepy keys add"],
        needs: &[],
        output: &["Adding ~/.ssh/id_ed25519.pub to Telepy as \"laptop\". Confirm it in the browser;", "the fingerprint there should read \u{1b}[1mSHA256:sigzmRBuFLjHZDhgRnm4y4FqNz0WSpPG5RdLZDjlMrs\u{1b}[0m.", "  Open this in your browser:", "  https://telepy.example.com/tunnels/keys?add=", "  ssh-ed25519%20AAAAC3NzaC1lZDI1NTE5AAAAIACFRsjgvKF3KnuJxEpT7cJfd%2FYYqJR%2FY", "  5Eok%2BUHlZLu%20alice%40laptop&name=laptop&from=cli", "\u{1b}[2m…\u{1b}[0m Waiting for you to add it (Ctrl+C to stop)…", "\u{1b}[32m✓\u{1b}[0m Added \"laptop\" to Telepy."],
        quiet: "",
    },
    Example {
        id: "keysCheck",
        topic: "everyday",
        title: "Why won't ssh get in?",
        note: "Checks each hop (your key in Telepy, the account, step-up, the device online, the key on the device) and with --yes puts your key on the device's list for that account.",
        lines: &["telepy keys check <tunnel>@<account> --yes"],
        needs: &["tunnels:read", "ssh:exec"],
        output: &["  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mthis computer\u{1b}[0m  offers 1 key(s): ~/.ssh/id_ed25519", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mTelepy\u{1b}[0m         knows your key \"laptop\"", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2moffice-pi\u{1b}[0m      online", "  \u{1b}[31m✗\u{1b}[0m \u{1b}[2mpi@office-pi\u{1b}[0m   your key isn't in authorized_keys", "\u{1b}[2m…\u{1b}[0m On the list; waiting for Telepy to install it on office-pi for pi…", "\u{1b}[32m✓\u{1b}[0m \"laptop\" is installed on office-pi for pi.", "", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mthis computer\u{1b}[0m  offers 1 key(s): ~/.ssh/id_ed25519", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mTelepy\u{1b}[0m         knows your key \"laptop\"", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2moffice-pi\u{1b}[0m      online", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mpi@office-pi\u{1b}[0m   your key is installed"],
        quiet: "",
    },
    Example {
        id: "keysLs",
        topic: "everyday",
        title: "Your SSH keys in Telepy",
        note: "Your keys, and which of them this computer has.",
        lines: &["telepy keys ls"],
        needs: &[],
        output: &["\u{1b}[2mNAME\u{1b}[0m          \u{1b}[2mTYPE\u{1b}[0m     \u{1b}[2mFINGERPRINT\u{1b}[0m      \u{1b}[2mEXPIRES\u{1b}[0m  \u{1b}[2mLAST USED\u{1b}[0m  \u{1b}[2mON THIS COMPUTER\u{1b}[0m", "alice-laptop  ED25519  SHA256:t499wl7…  never    -", "laptop        ED25519  SHA256:sigzmRB…  never    -          \u{1b}[32m~/.ssh/id_ed25519\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "keysAddDevice",
        topic: "everyday",
        title: "A particular key, straight onto a device",
        note: "Adds the key file you name (you confirm it in the browser), then puts it on that device's key list for the account.",
        lines: &["telepy keys add ~/.ssh/id_work.pub --device <tunnel>@<account>"],
        needs: &["tunnels:read", "ssh:exec"],
        output: &[],
        quiet: "browser",
    },
    Example {
        id: "configInstall",
        topic: "everyday",
        title: "Put every device in ~/.ssh/config",
        note: "The hosts get a file of their own in ~/.ssh/telepy.d, included at the top of ~/.ssh/config, so your own Host * defaults can't override them. Plain ssh, rsync and VS Code Remote reach the devices too; telepy config update keeps the file current.",
        lines: &["telepy config install --all"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["\u{1b}[32m✓\u{1b}[0m Added `Include telepy.d/*.conf` at the top of ~/.ssh/config, so ssh reads", "  Telepy's hosts before your own `Host *` defaults.", "\u{1b}[32m✓\u{1b}[0m Wrote 2 host(s) to ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf:", "  nas-box, office-pi. Connect with: ssh nas-box", "\u{1b}[32m✓\u{1b}[0m They reach Telepy on its SSH port, and through its web port when that", "  doesn't answer (carried by telepy)."],
        quiet: "",
    },
    Example {
        id: "configInstallWeb",
        topic: "everyday",
        title: "Open a device in VS Code or VSCodium",
        note: "Remote-SSH (VS Code) or Open Remote - SSH (VSCodium) then lists every device. The blocks try Telepy's SSH port first and use its web port when that doesn't answer, with telepy itself as the carrier: no python3 needed, and it still works where only HTTPS gets out.",
        lines: &["telepy config install --all"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["\u{1b}[32m✓\u{1b}[0m Wrote 2 host(s) to ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf:", "  nas-box, office-pi. Connect with: ssh nas-box", "\u{1b}[32m✓\u{1b}[0m They reach Telepy on its SSH port, and through its web port when that", "  doesn't answer (carried by telepy)."],
        quiet: "",
    },
    Example {
        id: "configUpdate",
        topic: "everyday",
        title: "Keep ~/.ssh/config current",
        note: "New, renamed and deleted tunnels and changed accounts or keys reach the file config install wrote; nothing else in your ssh config is touched. --check only reports (exit 1 when something would change), for a login script or a cron job.",
        lines: &["telepy config update"],
        needs: &["tunnels:read"],
        output: &["\u{1b}[32m✓\u{1b}[0m Updated ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf:", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mcam\u{1b}[0m  added"],
        quiet: "",
    },
    Example {
        id: "configRemove",
        topic: "everyday",
        title: "Take a device out of ~/.ssh/config",
        note: "Only the file config install wrote changes; config update leaves the tunnel out from then on. --all removes the whole file.",
        lines: &["telepy config remove <tunnel>"],
        needs: &[],
        output: &["\u{1b}[32m✓\u{1b}[0m Removed cam from ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf.", "  \u{1b}[2m`telepy config update` leaves it out from now on;\u{1b}[0m", "  \u{1b}[2m`telepy config install <tunnel>` brings it back.\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "configTidy",
        topic: "everyday",
        title: "Simplify your ~/.ssh/config",
        note: "Lines several hosts share are written once and repeats ssh never reads go; every name is checked to read the same. Shows the diff and asks first; no sign-in needed.",
        lines: &["telepy config tidy"],
        needs: &[],
        output: &["\u{1b}[32m✓\u{1b}[0m ~/.ssh/config: 34 -> 32 lines (28 -> 24 settings)", "  \u{1b}[2mChecked 3 names: ssh reads each one exactly as before.\u{1b}[0m", "", "\u{1b}[1mWhat changed\u{1b}[0m", "  \u{1b}[2m-\u{1b}[0m HostName, Port, Compression, StrictHostKeyChecking, UserKnownHostsFile", "    written once for office-pi nas-box (10 lines moved into one telepy shared", "    block)", "", "\u{1b}[1m--- ~/.ssh/config\u{1b}[0m", "\u{1b}[1m+++ simplified\u{1b}[0m", "\u{1b}[36m@@\u{1b}[0m", " # >>> telepy office-pi >>>", " Host office-pi", "\u{1b}[31m-    HostName office-pi\u{1b}[0m", "\u{1b}[31m-    Port 22\u{1b}[0m", "…", "\u{1b}[32m+# >>> telepy shared telepy-telepy.example.com-24242 >>>\u{1b}[0m", "\u{1b}[32m+Host office-pi nas-box\u{1b}[0m", "\u{1b}[32m+    HostName %h\u{1b}[0m", "…", "", "\u{1b}[2m-\u{1b}[0m Not written.", "  \u{1b}[2mRun again with --yes to write it (the current file is kept as\u{1b}[0m", "  \u{1b}[2m~/.ssh/config.bak).\u{1b}[0m"],
        quiet: "",
    },
    // ---------------------------------------------------------------- port forwarding
    // 指令速查頁「用 telepy」的預設值產生的就是這幾行（網頁測試比對）。/ The command sheet's telepy way builds exactly these with its defaults.
    Example {
        id: "lanWeb",
        topic: "forward",
        title: "A LAN web page in your own browser",
        note: "Forwards the port through the device to localhost and opens it; the host can also be its label from telepy lan ls. Ctrl+C stops it.",
        lines: &["telepy forward <tunnel>@<account> 192.168.1.20:8080 --open"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["http://localhost:8080/", "\u{1b}[32m✓\u{1b}[0m Forwarding http://localhost:8080/ → 192.168.1.20:8080 behind office-pi", "  \u{1b}[2mPress Ctrl+C to stop.\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "forward",
        topic: "forward",
        title: "Forward a port",
        note: "The device's port 80 shows up as http://localhost:8080 on your computer.",
        lines: &["telepy forward <tunnel>@<account> localhost:80 --local 8080"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["http://localhost:8080/", "\u{1b}[32m✓\u{1b}[0m Forwarding http://localhost:8080/ → localhost:80 behind office-pi", "  \u{1b}[2mPress Ctrl+C to stop.\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "forwardLan",
        topic: "forward",
        title: "A port on a machine behind the device",
        note: "Its page at https://localhost:8443. The device opens the connection, so only the device has to reach 192.168.1.1.",
        lines: &["telepy forward <tunnel>@<account> 192.168.1.1:443 --local 8443"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["https://localhost:8443/", "\u{1b}[32m✓\u{1b}[0m Forwarding https://localhost:8443/ → 192.168.1.1:443 behind office-pi", "  \u{1b}[2mPress Ctrl+C to stop.\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "forwardMany",
        topic: "forward",
        title: "Several ports at once",
        note: "-L <local port>:<host>:<port> as in ssh, once per port. -N only forwards; leave it out to get a shell as well. Ctrl+C stops it.",
        lines: &["telepy ssh <tunnel>@<account> -N -L 8080:localhost:80 -L 15432:localhost:5432"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "silent",
    },
    Example {
        id: "forwardSocks",
        topic: "forward",
        title: "Everything through the device (SOCKS)",
        note: "Set your browser's SOCKS5 proxy to localhost:1080 and every site loads as if from the device's network.",
        lines: &["telepy ssh <tunnel>@<account> -N -D 1080"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "silent",
    },
    Example {
        id: "forwardRemote",
        topic: "forward",
        title: "Lend the device a port of yours",
        note: "The other way round: localhost:9000 on the device reaches port 3000 on your computer, e.g. a dev server the device should call.",
        lines: &["telepy ssh <tunnel>@<account> -N -R 9000:localhost:3000"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "silent",
    },
    Example {
        id: "forwardRustdesk",
        topic: "forward",
        title: "RustDesk's direct port",
        note: "Then connect the RustDesk app to 127.0.0.1. Direct IP access must be on in RustDesk on the device.",
        lines: &["telepy forward <tunnel>@<account> localhost:21118 --local 21118"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["localhost:21118", "\u{1b}[32m✓\u{1b}[0m Forwarding localhost:21118 → localhost:21118 behind office-pi", "  \u{1b}[2mPress Ctrl+C to stop.\u{1b}[0m"],
        quiet: "",
    },
    // ---------------------------------------------------------------- whole network (vpn)
    Example {
        id: "vpn",
        topic: "vpn",
        title: "A whole network behind the device",
        note: "Every machine on 192.168.1.0/24 answers at its own address on your computer until Ctrl-C (TCP and DNS; ping and UDP too when the device has Telepy's carrier). Nothing is installed on the device: its sshd forwards, and its carrier, when it has one, helps while the VPN runs. Adding the network device here needs admin rights, and the first run asks how: your password (sudo) or Windows' prompt each time, Touch ID on a Mac, or the Telepy VPN service.",
        lines: &["telepy vpn <tunnel>@<account> 192.168.1.0/24"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "admin",
    },
    Example {
        id: "vpnService",
        topic: "vpn",
        title: "No password or prompt every time",
        note: "telepy vpn needs admin rights, and the first run asks how to get them; this service is the way that never asks again (asked once to install). It starts with the computer, only your account can use it, and it follows telepy update. remove takes the service and its files off again; without a word it says what is installed. telepy config vpn-admin switches between the ways.",
        lines: &["telepy vpn-service install", "telepy vpn-service remove"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "vpnAdmin",
        topic: "vpn",
        title: "Choose how it gets admin rights",
        note: "Without a word it shows the way in use. ask asks again at the next run, touchid takes your fingerprint (macOS), password asks every time and service uses the Telepy VPN service.",
        lines: &["telepy config vpn-admin", "telepy config vpn-admin touchid"],
        needs: &[],
        output: &["$ telepy config vpn-admin", "\u{1b}[1mtelepy vpn\u{1b}[0m", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2madmin rights\u{1b}[0m       not chosen yet (telepy vpn asks the first time)", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2mVPN service\u{1b}[0m        not installed", "                       \u{1b}[2mtelepy vpn-service install adds it\u{1b}[0m", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2mTouch ID for sudo\u{1b}[0m  off, and no fingerprint is enrolled on this Mac"],
        quiet: "",
    },
    Example {
        id: "vpnAll",
        topic: "vpn",
        title: "Everything through the device",
        note: "Sites see the device's address, and every network the device can reach is reachable. The Telepy server stays on your own network, your local network stays local, and IPv6 is refused while it runs.",
        lines: &["telepy vpn <tunnel>@<account> --all"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "admin",
    },
    Example {
        id: "vpnCheck",
        topic: "vpn",
        title: "Try it before starting",
        note: "Shows what would be routed and reaches a host through the device, without admin rights. --probe names a host and port to try.",
        lines: &["telepy vpn <tunnel>@<account> --all --check --probe 192.168.1.20:22"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["Would route through office-pi: everything (sites see the device's address)", "  This computer's own networks stay local. IPv6 is refused while it runs.", "  Carried: TCP, and DNS as TCP. With the device's carrier (when it has one)", "  also ping and UDP, and TCP goes through it.", "Trying the device's network through its sshd (the same path the VPN uses)…", "  \u{1b}[32mok\u{1b}[0m 192.168.1.1:56241: reached in 1 ms", "The path works. Start it: telepy vpn office-pi@pi --all"],
        quiet: "",
    },
    Example {
        id: "vpnDns",
        topic: "vpn",
        title: "With the network's own names",
        note: "The device's sshd finds names under corp.lan the device's own way, so http://nas.corp.lan works. Not for Mac devices.",
        lines: &["telepy vpn <tunnel>@<account> 192.168.1.0/24 --dns-domain corp.lan"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "admin",
    },
    Example {
        id: "vpnDnsServer",
        topic: "vpn",
        title: "Names from the network's DNS server",
        note: "Asks 192.168.1.1 for names under corp.lan, over TCP through the device: real answers, Mac devices too.",
        lines: &["telepy vpn <tunnel>@<account> 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "admin",
    },
    Example {
        id: "vpnNoCarrier",
        topic: "vpn",
        title: "Nothing running on the device",
        note: "Leaves the device's carrier out: TCP and DNS only, through the device's sshd, and nothing runs on the device. No ping or other UDP.",
        lines: &["telepy vpn <tunnel>@<account> 192.168.1.0/24 --no-carrier"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "admin",
    },
    Example {
        id: "vpnProxy",
        topic: "vpn",
        title: "Without an SSH key",
        note: "The VPN rides Telepy's device proxy over the web port instead of your own SSH connection, and nothing changes on the device. It needs the proxy:use permission, not an SSH key; a tunnel token always goes this way. The device's carrier needs the SSH way, so it isn't used here.",
        lines: &["telepy vpn <tunnel> --all --over proxy"],
        needs: &["proxy:use"],
        output: &[],
        quiet: "admin",
    },
    // ---------------------------------------------------------------- many devices
    Example {
        id: "exec",
        topic: "many",
        title: "Run a command",
        note: "Through Telepy, so command rules apply and it is audited.",
        lines: &["telepy exec <tunnel> -- uptime"],
        needs: &["ssh:exec"],
        output: &["13:13  up 21 days, 17:24, 1 user, load averages: 2.67 2.07 2.18"],
        quiet: "",
    },
    Example {
        id: "execTwo",
        topic: "many",
        title: "The same command on two devices",
        note: "In parallel; each line starts with the device's name.",
        lines: &["telepy exec <tunnel> <tunnel2> -- df -h /"],
        needs: &["ssh:exec"],
        output: &["\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m Filesystem        Size    Used   Avail Capacity iused ifree %iused  Mounted on", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m /dev/disk3s1s1   460Gi    13Gi   143Gi     9%    484k  1.5G    0%   /", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m Filesystem        Size    Used   Avail Capacity iused ifree %iused  Mounted on", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m /dev/disk3s1s1   460Gi    13Gi   143Gi     9%    484k  1.5G    0%   /", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[32m2 ok\u{1b}[0m, 0 failed"],
        quiet: "",
    },
    Example {
        id: "execLabel",
        topic: "many",
        title: "Every device with a label",
        note: "Labels are set in the tunnel details; repeat --label to require several.",
        lines: &["telepy exec --label <label> -- systemctl is-active nginx"],
        needs: &["ssh:exec"],
        output: &["\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m active", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m active", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[32m2 ok\u{1b}[0m, 0 failed"],
        quiet: "",
    },
    Example {
        id: "execGroup",
        topic: "many",
        title: "Every device in one of your groups",
        note: "Your tunnel groups from the tunnels page.",
        lines: &["telepy exec --group <group> -- free -h"],
        needs: &["ssh:exec"],
        output: &["\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m                total        used        free      shared  buff/cache   available", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m Mem:            11Gi       5.6Gi       5.5Gi       7.0Mi       885Mi       6.2Gi", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m Swap:           12Gi       307Mi        12Gi", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m                total        used        free      shared  buff/cache   available", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m Mem:            11Gi       5.6Gi       5.5Gi       7.0Mi       886Mi       6.2Gi", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m Swap:           12Gi       307Mi        12Gi", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[32m2 ok\u{1b}[0m, 0 failed"],
        quiet: "",
    },
    Example {
        id: "execJson",
        topic: "many",
        title: "Results as JSON",
        note: "One object per device: exit code, output, errors.",
        lines: &["telepy exec --label <label> --json -- hostname"],
        needs: &["ssh:exec"],
        output: &["[", "  {", "    \"account\": \"pi\",", "    \"ok\": true,", "    \"result\": {", "      \"duration_ms\": 4,", "      \"exit_code\": 0,", "      \"reminder\": null,", "      \"signal\": null,", "      \"stderr\": \"\",", "      \"stderr_bytes\": 0,", "      \"stdout\": \"office-pi\\n\",", "      \"stdout_bytes\": 10,", "      \"timed_out\": false,", "      \"truncated\": false", "    },", "    \"tunnel\": \"office-pi\"", "  },", "  …", "]"],
        quiet: "",
    },
    Example {
        id: "execApproval",
        topic: "many",
        title: "Wait for an approval",
        note: "When a command rule asks for approval, keep waiting (up to 10 minutes) instead of failing.",
        lines: &["telepy exec <tunnel> --wait-approval -- sudo systemctl restart nginx"],
        needs: &["ssh:exec"],
        output: &["[office-pi] waiting for approval…"],
        quiet: "",
    },
    // ---------------------------------------------------------------- files
    Example {
        id: "cpUp",
        topic: "files",
        title: "Copy a file to the device",
        note: "Over Telepy's SFTP; write the device side as <tunnel>[@account]:<path>.",
        lines: &["telepy cp ./backup.tar.gz <tunnel>:/tmp/"],
        needs: &["ssh:files"],
        output: &["\u{1b}[32m✓\u{1b}[0m ./backup.tar.gz → office-pi:/tmp/backup.tar.gz"],
        quiet: "",
    },
    Example {
        id: "cpDown",
        topic: "files",
        title: "Copy a file from the device",
        note: "Swap the two sides to download.",
        lines: &["telepy cp <tunnel>:/var/log/syslog ./syslog"],
        needs: &["ssh:files"],
        output: &["\u{1b}[32m✓\u{1b}[0m office-pi:/var/log/syslog → ./syslog (47 KB)"],
        quiet: "",
    },
    Example {
        id: "scp",
        topic: "files",
        title: "Copy a folder with scp",
        note: "Through your system's OpenSSH, so -r and every scp option work.",
        lines: &["telepy scp -r ./project <tunnel>@<account>:~/"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["index.html                                  100%   12    19.4KB/s   00:00", "site.css                                    100% 4096     5.6MB/s   00:00", "app.js                                      100%   18KB  11.1MB/s   00:00"],
        quiet: "",
    },
    Example {
        id: "rsync",
        topic: "files",
        title: "Sync a folder with rsync",
        note: "rsync's own options as usual; only what changed travels. rsync has to be installed on the device too.",
        lines: &["telepy rsync -avz --progress ./project <tunnel>@<account>:~/"],
        needs: &["tunnels:read", "ssh-key"],
        output: &["Transfer starting: 5 files", "project/", "project/app.js", "          18432 100%  195.05MB/s   00:00:00 (xfer#1, to-check=1/5)", "project/index.html", "             12 100%  267.13KB/s   00:00:00 (xfer#2, to-check=2/5)", "project/css/", "project/css/site.css", "           4096 100%   89.04MB/s   00:00:00 (xfer#3, to-check=4/5)", "", "sent 439 bytes  received 98 bytes  130975 bytes/sec", "total size is 22540  speedup is 41.97"],
        quiet: "",
    },
    Example {
        id: "sftp",
        topic: "files",
        title: "An sftp prompt",
        note: "Browse and move files interactively.",
        lines: &["telepy sftp <tunnel>"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "shell",
    },
    // ---------------------------------------------------------------- sessions & recordings
    Example {
        id: "sessions",
        topic: "sessions",
        title: "Live sessions on your tunnels",
        note: "Who is in a terminal, the file manager or a desktop right now; for a laptop's ssh, VIA says which of Telepy's ports it came in on.",
        lines: &["telepy sessions"],
        needs: &["tunnels:read"],
        output: &["\u{1b}[2mID\u{1b}[0m  \u{1b}[2mTUNNEL\u{1b}[0m     \u{1b}[2mUSER\u{1b}[0m   \u{1b}[2mKIND\u{1b}[0m      \u{1b}[2mIP\u{1b}[0m         \u{1b}[2mSINCE\u{1b}[0m   \u{1b}[2mCLIENT\u{1b}[0m  \u{1b}[2mVIA\u{1b}[0m", "11  office-pi  alice  terminal  192.0.2.7  5s ago", "12  office-pi  alice  ssh       192.0.2.7  3s ago          SSH port"],
        quiet: "",
    },
    Example {
        id: "sessionsEnd",
        topic: "sessions",
        title: "End a session",
        note: "Ending isn't revoking: they can reconnect.",
        lines: &["telepy sessions end 42"],
        needs: &["tunnels:manage"],
        output: &["\u{1b}[32m✓\u{1b}[0m Ended session 42."],
        quiet: "",
    },
    Example {
        id: "recordings",
        topic: "sessions",
        title: "Terminal recordings",
        note: "For tunnels that record their web terminals.",
        lines: &["telepy recordings ls --tunnel <tunnel>"],
        needs: &["ssh:exec"],
        output: &["\u{1b}[2mID\u{1b}[0m  \u{1b}[2mTUNNEL\u{1b}[0m     \u{1b}[2mUSER\u{1b}[0m   \u{1b}[2mACCOUNT\u{1b}[0m  \u{1b}[2mSTARTED\u{1b}[0m  \u{1b}[2mLENGTH\u{1b}[0m", "17  office-pi  alice  pi       4s ago   0m02s"],
        quiet: "",
    },
    Example {
        id: "play",
        topic: "sessions",
        title: "Play one in this terminal",
        note: "With its timing, twice as fast; long pauses are shortened.",
        lines: &["telepy recordings play 17 --speed 2"],
        needs: &["ssh:exec"],
        output: &[],
        quiet: "replay",
    },
    // ---------------------------------------------------------------- toolbox
    Example {
        id: "snippets",
        topic: "toolbox",
        title: "Your toolbox snippets",
        note: "Yours, the site's and this device's.",
        lines: &["telepy snippets ls --tunnel <tunnel>"],
        needs: &["ssh:exec"],
        output: &["\u{1b}[2mID\u{1b}[0m  \u{1b}[2mSCOPE\u{1b}[0m  \u{1b}[2mNAME\u{1b}[0m  \u{1b}[2mCOMMAND\u{1b}[0m", "1   user   disk  df -h /"],
        quiet: "",
    },
    Example {
        id: "run",
        topic: "toolbox",
        title: "Run a snippet",
        note: "Variables become --var name=value; snippets marked “ask first” ask unless you add -y.",
        lines: &["telepy run <snippet> <tunnel>"],
        needs: &["ssh:exec"],
        output: &["Filesystem        Size    Used   Avail Capacity iused ifree %iused  Mounted on", "/dev/disk3s1s1   460Gi    13Gi   143Gi     9%    484k  1.5G    0%   /"],
        quiet: "",
    },
    // ---------------------------------------------------------------- network & browser
    Example {
        id: "lanLs",
        topic: "network",
        title: "The LAN behind a device",
        note: "The hosts Telepy knows there, from a scan or added by hand.",
        lines: &["telepy lan ls <tunnel>", "telepy lan map <tunnel>"],
        needs: &["tunnels:read"],
        output: &["$ telepy lan ls office-pi", "\u{1b}[2mID\u{1b}[0m  \u{1b}[2mADDRESS\u{1b}[0m       \u{1b}[2mNAME\u{1b}[0m    \u{1b}[2mWHAT\u{1b}[0m  \u{1b}[2mLOGIN\u{1b}[0m  \u{1b}[2mOPEN PORTS\u{1b}[0m  \u{1b}[2mSOURCE\u{1b}[0m  \u{1b}[2mNOTE\u{1b}[0m", "1   192.168.1.20  nas           admin              manual  \u{1b}[2m#prod, #rack-2\u{1b}[0m", "2   192.168.1.1   router                           manual", "$ telepy lan map office-pi", "192.168.1.0/24  2 used, 254 free", "   .0 \u{1b}[2m.\u{1b}[0m # \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m", "  .16 \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m # \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m", "  .32 \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m \u{1b}[2m.\u{1b}[0m", "…", "", "\u{1b}[2m# host  G gateway  D this device  x not seen this time  - network / broadcast\u{1b}[0m", "\u{1b}[2m. free\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "lanScan",
        topic: "network",
        title: "Scan the LAN and see what each machine is",
        note: "Waits for the scan and lists the hosts with a WHAT column (Proxmox VE, OpenWrt, a printer…); show prints each port's page title, server, certificate or banner. --no-identify skips the one GET / per web port.",
        lines: &["telepy lan scan <tunnel>", "telepy lan show <tunnel> 192.168.1.20"],
        needs: &["network:scan"],
        output: &["$ telepy lan scan office-pi", "Connecting to the device…", "Looking for machines on 192.168.1.20/32 (0/1)", "Done: 1 machine(s).", "\u{1b}[2mID\u{1b}[0m  \u{1b}[2mADDRESS\u{1b}[0m       \u{1b}[2mNAME\u{1b}[0m  \u{1b}[2mWHAT\u{1b}[0m  \u{1b}[2mLOGIN\u{1b}[0m  \u{1b}[2mOPEN PORTS\u{1b}[0m  \u{1b}[2mSOURCE\u{1b}[0m  \u{1b}[2mNOTE\u{1b}[0m", "2   localhost                                    self    \u{1b}[2mthis device\u{1b}[0m", "1   192.168.1.20                     8080        scan    \u{1b}[32mnew\u{1b}[0m", "Since the previous scan: 1 new (192.168.1.20).", "$ telepy lan show office-pi 192.168.1.20", "\u{1b}[1m192.168.1.20\u{1b}[0m", "  \u{1b}[2mlast scan\u{1b}[0m   new", "  \u{1b}[2mweb\u{1b}[0m         http://192.168.1.20:8080/", "", "\u{1b}[1mPorts\u{1b}[0m", "  \u{1b}[2m8080/http\u{1b}[0m  200  title: NAS"],
        quiet: "",
    },
    Example {
        id: "lanWatch",
        topic: "network",
        title: "Rescan on a schedule and watch a machine",
        note: "schedule repeats the scan as you while the device is online (new machines are told to you and the tunnel's Admins); watch tells you when a scan finds that machine gone, back or with other ports; check probes just that machine now.",
        lines: &["telepy lan schedule <tunnel> --every 6h", "telepy lan watch <tunnel> 192.168.1.20", "telepy lan check <tunnel> 192.168.1.20"],
        needs: &["network:scan"],
        output: &["$ telepy lan schedule office-pi --every 6h", "\u{1b}[32m✓\u{1b}[0m Rescans every 6 hours, next 2026-11-25 19:13 (set by alice).", "$ telepy lan watch office-pi 192.168.1.20", "\u{1b}[32m✓\u{1b}[0m Watching 192.168.1.20: you'll be told when a scan finds it gone, back or", "  with other ports."],
        quiet: "",
    },
    Example {
        id: "lanWake",
        topic: "network",
        title: "Wake a machine and see it come up",
        note: "The device sends the Wake-on-LAN packet (wakeonlan, etherwake or python3 on it); it needs the MAC address from an earlier scan. Machines usually take 10–60 s to start.",
        lines: &["telepy lan wake <tunnel> 192.168.1.20", "telepy lan check <tunnel> 192.168.1.20"],
        needs: &["ssh:exec"],
        output: &["$ telepy lan wake office-pi 192.168.1.20", "\u{1b}[32m✓\u{1b}[0m Sent a wake-up packet for 192.168.1.20 (1e:ed:6d:ff:38:8f) to", "  255.255.255.255 with wakeonlan.", "  \u{1b}[2mIt usually takes 10–60 s to start. Then:\u{1b}[0m", "  \u{1b}[2mtelepy lan check office-pi 192.168.1.20\u{1b}[0m", "$ telepy lan check office-pi 192.168.1.20", "Connecting to the device…", "Looking for machines on 192.168.1.20/32 (0/1)", "Done.", "\u{1b}[32m✓\u{1b}[0m 192.168.1.20 answered: ports 8080.", "Nothing changed since the previous scan."],
        quiet: "",
    },
    Example {
        id: "lanOs",
        topic: "network",
        title: "Find out which system a machine runs",
        note: "Only for the machine you name: the device pings it, Telepy reads its SSH greeting and asks its SMB server (no login); nmap -O runs too when the device has nmap and root. lan show prints the stored result.",
        lines: &["telepy lan os <tunnel> 192.168.1.20", "telepy lan show <tunnel> 192.168.1.20"],
        needs: &["network:scan"],
        output: &["$ telepy lan os office-pi 192.168.1.20", "\u{1b}[2mAsking 192.168.1.20 through office-pi…\u{1b}[0m", "\u{1b}[32m✓\u{1b}[0m Ubuntu 22.04 LTS (high confidence)", "", "\u{1b}[1mClues\u{1b}[0m", "  \u{1b}[2m-\u{1b}[0m SSH greeting: OpenSSH_8.9p1 Ubuntu-3ubuntu0.10", "  \u{1b}[2m-\u{1b}[0m ping TTL 64: starts at 64 (Linux, macOS, BSD and most devices), 0 hop(s)", "    away", "  \u{1b}[2mnmap is on the device but needs root (or passwordless sudo) for -O.\u{1b}[0m", "$ telepy lan show office-pi 192.168.1.20", "\u{1b}[1m192.168.1.20\u{1b}[0m", "  \u{1b}[2mos\u{1b}[0m          Ubuntu 22.04 LTS", "              \u{1b}[2mhigh confidence, checked 2026-12-10T01:32:03.113768+08:00 by\u{1b}[0m", "              \u{1b}[2malice\u{1b}[0m", "  \u{1b}[2mlast scan\u{1b}[0m   new", "  \u{1b}[2mweb\u{1b}[0m         http://192.168.1.20:8080/", "", "\u{1b}[1mPorts\u{1b}[0m", "  \u{1b}[2m8080/http\u{1b}[0m  200  title: NAS"],
        quiet: "",
    },
    Example {
        id: "lanShell",
        topic: "network",
        title: "A shell on a machine behind the device",
        note: "The device's own ssh logs in to that machine, with the device's keys or a password prompt; --ssh-opt -t gives it a terminal.",
        lines: &["telepy ssh <tunnel>@<account> --ssh-opt -t -- ssh ubuntu@192.168.1.20"],
        needs: &["tunnels:read", "ssh-key"],
        output: &[],
        quiet: "shell",
    },
    Example {
        id: "lanCp",
        topic: "network",
        title: "Copy files to or from a machine behind the device",
        note: "Write the machine after a slash: <tunnel>/[login@]<host>:<path>, the host by its label, address or id. The device's sshd opens the hop and Telepy logs in with its key; set TELEPY_LAN_PASSWORD to use a password instead (used once, never stored).",
        lines: &["telepy cp <tunnel>/admin@192.168.1.20:/etc/hosts ./hosts", "TELEPY_LAN_PASSWORD=… telepy cp ./backup.tgz <tunnel>/nas:/srv/backup/"],
        needs: &["ssh:files"],
        output: &["$ telepy cp office-pi/admin@192.168.1.20:/etc/hosts ./hosts", "\u{1b}[2madmin@192.168.1.20 through pi@office-pi (Telepy's key)\u{1b}[0m", "\u{1b}[32m✓\u{1b}[0m office-pi/admin@192.168.1.20:/etc/hosts → ./hosts (213 B)", "$ TELEPY_LAN_PASSWORD=… telepy cp ./backup.tgz office-pi/nas:/srv/backup/", "\u{1b}[2mbackup@192.168.1.20 through pi@office-pi (a password)\u{1b}[0m", "\u{1b}[32m✓\u{1b}[0m ./backup.tgz → office-pi/nas:/srv/backup/backup.tgz"],
        quiet: "",
    },
    Example {
        id: "lanAdd",
        topic: "network",
        title: "Add a LAN host",
        note: "With a label, the login for its terminal and the SSH port.",
        lines: &["telepy lan add <tunnel> 192.168.1.20 --label nas --user admin", "telepy lan edit <tunnel> nas --labels rack-2,prod --note \"top shelf, UPS on the left\""],
        needs: &["tunnels:manage"],
        output: &["$ telepy lan add office-pi 192.168.1.20 --label nas --user admin", "\u{1b}[32m✓\u{1b}[0m Added 192.168.1.20 behind office-pi (host 3).", "$ telepy lan edit office-pi nas --labels rack-2,prod --note \"top shelf, UPS on the left\"", "\u{1b}[1m192.168.1.20  nas\u{1b}[0m", "  \u{1b}[2mlabels\u{1b}[0m  prod, rack-2", "  \u{1b}[2mnote\u{1b}[0m    top shelf, UPS on the left"],
        quiet: "",
    },
    Example {
        id: "lanRm",
        topic: "network",
        title: "Remove a LAN host",
        note: "By id, address or label. A later scan finds it again if it is still there.",
        lines: &["telepy lan rm <tunnel> nas"],
        needs: &["tunnels:manage"],
        output: &["\u{1b}[32m✓\u{1b}[0m Removed 192.168.1.20 from office-pi."],
        quiet: "",
    },
    Example {
        id: "proxy",
        topic: "network",
        title: "A proxy through the device, for your own browser",
        note: "A proxy on 127.0.0.1 (HTTP and SOCKS5) whose connections leave from the device: its localhost and network are reachable and sites see its address. --browser opens Chrome with it in a separate profile. No SSH key and no admin rights; needs the proxy:use permission.",
        lines: &["telepy proxy <tunnel> --browser http://localhost:3000/"],
        needs: &["proxy:use"],
        output: &[],
        quiet: "browser",
    },
    Example {
        id: "proxyCurl",
        topic: "network",
        title: "curl and scripts through the device",
        note: "Start the proxy in one terminal, then point any program at it. Without a tunnel, telepy proxy lists the ones you may use.",
        lines: &["telepy proxy <tunnel> --port 8118", "curl -x http://127.0.0.1:8118 https://ifconfig.me"],
        needs: &["proxy:use"],
        output: &["$ telepy proxy office-pi --port 8118", "\u{1b}[32m✓\u{1b}[0m Proxy through office-pi as pi is on http://127.0.0.1:8118", "  \u{1b}[2mHTTP proxy and SOCKS5 on the same port. Press Ctrl+C to stop.\u{1b}[0m", "  \u{1b}[2mConnections leave from the device: its localhost and its network are\u{1b}[0m", "  \u{1b}[2mreachable, and nothing runs on it.\u{1b}[0m", "", "\u{1b}[1mUse it\u{1b}[0m", "  \u{1b}[2mcurl\u{1b}[0m      \u{1b}[36mcurl -x http://127.0.0.1:8118 https://ifconfig.me\u{1b}[0m", "            \u{1b}[2mshows the device's address\u{1b}[0m", "  \u{1b}[2mprograms\u{1b}[0m  \u{1b}[36mexport HTTPS_PROXY=http://127.0.0.1:8118\u{1b}[0m", "            \u{1b}[36mexport HTTP_PROXY=http://127.0.0.1:8118\u{1b}[0m", "            \u{1b}[2mfor programs that read the environment\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "proxyList",
        topic: "network",
        title: "Which tunnels you may leave through",
        note: "Without a tunnel, telepy proxy lists the ones whose device proxy you may use.",
        lines: &["telepy proxy"],
        needs: &["proxy:use"],
        output: &["\u{1b}[2mTUNNEL\u{1b}[0m     \u{1b}[2mACCOUNTS\u{1b}[0m  \u{1b}[2mNOTE\u{1b}[0m", "office-pi  pi", "nas-box    admin", "  \u{1b}[2mStart one: telepy proxy <tunnel>   (apps connect to\u{1b}[0m", "  \u{1b}[2mwss://telepy.example.com/ws/proxy/ with a token that has proxy:use)\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "browsePorts",
        topic: "network",
        title: "What a device serves",
        note: "Lists the ports the device listens on, web pages first, with the URL to open. No need to run ss on it yourself.",
        lines: &["telepy browse ports <tunnel>"],
        needs: &["browser:use"],
        output: &["\u{1b}[2mPORT\u{1b}[0m  \u{1b}[2mURL\u{1b}[0m                \u{1b}[2mWHAT\u{1b}[0m", "80    http://localhost/  usually a web page", "  \u{1b}[2mOpen one through the device: telepy browse office-pi http://localhost/\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "browse",
        topic: "network",
        title: "A browser on the device's network",
        note: "Opens a scripted browser through the device, reads the page, saves a screenshot and closes it.",
        lines: &["ID=$(telepy browse <tunnel> http://192.168.1.1/)", "telepy browse text \"$ID\" --selector main", "telepy browse shot \"$ID\" -o router.png", "telepy browse close \"$ID\""],
        needs: &["browser:use"],
        output: &[],
        quiet: "service",
    },
    Example {
        id: "browseActions",
        topic: "network",
        title: "Click, type and move on in that browser",
        note: "One action at a time, each limited to 30 seconds. Typed text is logged by its length only, unless you add --show; ls lists the browsers you have open.",
        lines: &["telepy browse click \"$ID\" --text \"Status\"", "telepy browse type \"$ID\" \"#q\" \"uptime\" --enter", "telepy browse go \"$ID\" http://192.168.1.1/logs", "telepy browse ls"],
        needs: &["browser:use"],
        output: &[],
        quiet: "service",
    },
    Example {
        id: "ciEnv",
        topic: "ci",
        title: "Run it from a script",
        note: "Two environment variables replace the sign-in; nothing is written to the machine.",
        lines: &["export TELEPY_URL=<url>", "export TELEPY_TOKEN=tpt_…", "telepy exec --label <label> -- uptime"],
        needs: &["ssh:exec"],
        output: &["$ telepy exec --label env=prod -- uptime", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m  1:31  up 36 days,  5:42, 1 user, load averages: 6.92 6.97 6.06", "\u{1b}[36moffice-pi\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m  1:31  up 36 days,  5:42, 1 user, load averages: 6.92 6.97 6.06", "\u{1b}[35mnas-box\u{1b}[0m \u{1b}[2m|\u{1b}[0m \u{1b}[32mexit 0\u{1b}[0m", "\u{1b}[32m2 ok\u{1b}[0m, 0 failed"],
        quiet: "",
    },
    Example {
        id: "ciTunnelToken",
        topic: "ci",
        title: "A tunnel token in a job",
        note: "A tunnel token belongs to one tunnel and one account on it, so the tunnel name can be left out and cp takes :path. TELEPY_TOKEN_FILE reads the token from a secret file; nothing is stored on the runner.",
        lines: &["export TELEPY_URL=<url>", "export TELEPY_TOKEN_FILE=/run/secrets/telepy", "telepy exec -- uptime", "telepy cp ./release.tar.gz :/tmp/"],
        needs: &["ssh:exec", "ssh:files"],
        output: &["$ telepy exec -- uptime", " 1:31  up 36 days,  5:42, 1 user, load averages: 6.92 6.97 6.06", "$ telepy cp ./release.tar.gz :/tmp/", "\u{1b}[32m✓\u{1b}[0m ./release.tar.gz → :/tmp/release.tar.gz"],
        quiet: "",
    },
    Example {
        id: "activity",
        topic: "ci",
        title: "Watch what your tokens do",
        note: "The API page's Activity tab, live in the terminal.",
        lines: &["telepy api activity --since 1h --follow"],
        needs: &[],
        output: &["\u{1b}[2mTIME\u{1b}[0m                 \u{1b}[2mMETHOD\u{1b}[0m  \u{1b}[2mROUTE\u{1b}[0m                          \u{1b}[2mTUNNEL\u{1b}[0m     \u{1b}[2mSTATUS\u{1b}[0m", "2026-12-11 00:22:34  GET     /api/proxy/tunnels             -          \u{1b}[32m200\u{1b}[0m", "2026-12-11 00:22:28  POST    /api/reverse/server/{id}/ssh…  office-pi  \u{1b}[32m200\u{1b}[0m", "2026-12-11 00:22:28  GET     /tunnels/server/config/{id}    office-pi  \u{1b}[32m200\u{1b}[0m", "2026-12-11 00:22:28  GET     /api/reverse/server/{id}/use…  office-pi  \u{1b}[32m200\u{1b}[0m", "\u{1b}[2mLeft out to fit: ip, duration, token (a wider window or --plain shows them).\u{1b}[0m"],
        quiet: "",
    },
    // ---------------------------------------------------------------- sign-in & upkeep
    Example {
        id: "login",
        topic: "setup",
        title: "Sign in",
        note: "Opens your browser to approve it; the sign-in is kept in the system keychain. It asks for everything the CLI can do, and you choose what to allow on the approval page.",
        lines: &["telepy login <url>"],
        needs: &[],
        output: &["Opening Telepy in your browser to approve the CLI. If nothing opens, visit:", "", "  https://telepy.example.com/oauth/authorize?response_type=code&client_id=…", "", "\u{1b}[32m✓\u{1b}[0m Signed in to https://telepy.example.com as alice (credentials in the config", "  file)."],
        quiet: "",
    },
    Example {
        id: "loginToken",
        topic: "setup",
        title: "Sign in with an API token",
        note: "No browser needed, e.g. on a server: make the token on the API page.",
        lines: &["telepy login <url> --with-token tpt_…"],
        needs: &[],
        output: &["\u{1b}[32m✓\u{1b}[0m Signed in to https://telepy.example.com as alice (credentials in the config", "  file)."],
        quiet: "",
    },
    Example {
        id: "loginOptions",
        topic: "setup",
        title: "Print the sign-in URL, or ask for less",
        note: "--no-browser prints the sign-in URL instead of opening a browser; open it on this computer, because the sign-in comes back to it. --scope asks for less than everything the CLI can do.",
        lines: &["telepy login <url> --no-browser", "telepy login <url> --scope \"tunnels:read ssh:exec\""],
        needs: &[],
        output: &["$ telepy login https://telepy.example.com --no-browser", "Opening Telepy in your browser to approve the CLI. If nothing opens, visit:", "", "  https://telepy.example.com/oauth/authorize?response_type=code&client_id=…", "", "\u{1b}[32m✓\u{1b}[0m Signed in to https://telepy.example.com as alice (credentials in the config", "  file)."],
        quiet: "",
    },
    Example {
        id: "whoami",
        topic: "setup",
        title: "Who am I signed in as?",
        note: "The account, the server and what the sign-in may do.",
        lines: &["telepy whoami"],
        needs: &[],
        output: &["  \u{1b}[2maccount\u{1b}[0m    \u{1b}[1malice\u{1b}[0m", "  \u{1b}[2mserver\u{1b}[0m     https://telepy.example.com", "  \u{1b}[2msigned in\u{1b}[0m  via API token \"laptop\"", "  \u{1b}[2mscopes\u{1b}[0m     tunnels:read  ssh:exec  ssh:files  network:scan", "             browser:use  proxy:use  tunnels:manage", "  \u{1b}[2mtunnels\u{1b}[0m    every tunnel", "  \u{1b}[2mexpires\u{1b}[0m    2027-01-10 07:59 (in 30 days)"],
        quiet: "",
    },
    Example {
        id: "password",
        topic: "setup",
        title: "Change your password",
        note: "Asks for the current password and the new one twice, without showing them. Every browser signed in to your account is signed out; --keep-sign-ins keeps them.",
        lines: &["telepy password"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "mfa",
        topic: "setup",
        title: "Two-step sign-in at a glance",
        note: "Whether the authenticator app is on, your passkeys by name and how many recovery codes are left.",
        lines: &["telepy mfa"],
        needs: &[],
        output: &["  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mtwo-step sign-in\u{1b}[0m   on", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mauthenticator app\u{1b}[0m  on since 2026-12-01 09:30 (7 days ago)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mpasskeys\u{1b}[0m           MacBook Touch ID, last used 3 hours ago", "  \u{1b}[32m✓\u{1b}[0m                    YubiKey 5C, not used yet", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mrecovery codes\u{1b}[0m     8 left"],
        quiet: "",
    },
    Example {
        id: "mfaTotp",
        topic: "setup",
        title: "Set up an authenticator app",
        note: "Draws a QR code to scan and prints the key for typing in by hand, then asks for a code from the app. The first second factor asks for your Telepy password, later changes for a code. The recovery codes are shown once; --save-codes also writes them to a new file only you can read.",
        lines: &["telepy mfa totp add --save-codes telepy-codes.txt"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "mfaTotpMove",
        topic: "setup",
        title: "Move the authenticator app to a new phone",
        note: "Remove it with a code from the old phone (or a recovery code), then set it up again on the new one.",
        lines: &["telepy mfa totp remove", "telepy mfa totp add"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "mfaCodes",
        topic: "setup",
        title: "A new set of recovery codes",
        note: "Asks for a code from your authenticator app or a recovery code first; the codes you had stop working.",
        lines: &["telepy mfa recovery-codes --save-codes telepy-codes.txt"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "mfaPasskey",
        topic: "setup",
        title: "Add a passkey",
        note: "A terminal can't make a passkey, so this opens Preferences → Security in your browser, shows the link as a QR code for your phone, and waits until the new passkey is there.",
        lines: &["telepy mfa passkey add"],
        needs: &[],
        output: &[],
        quiet: "browser",
    },
    Example {
        id: "adminUsers",
        topic: "setup",
        title: "Every account, for administrators",
        note: "Name, email, administrator or not, two-step sign-in, last sign-in and what each one waits for. Administrators only, signed in with telepy login: an API token can't manage accounts.",
        lines: &["telepy admin users ls"],
        needs: &[],
        output: &["\u{1b}[2mNAME\u{1b}[0m   \u{1b}[2mEMAIL\u{1b}[0m  \u{1b}[2mADMIN\u{1b}[0m  \u{1b}[2mACTIVE\u{1b}[0m  \u{1b}[2mTWO-STEP\u{1b}[0m  \u{1b}[2mLAST SIGN-IN\u{1b}[0m  \u{1b}[2mWAITING FOR\u{1b}[0m", "admin  -      \u{1b}[1myes\u{1b}[0m    yes     \u{1b}[2moff\u{1b}[0m       never         -", "alice  -      -      yes     \u{1b}[2moff\u{1b}[0m       never         -", "\u{1b}[2m2 accounts, 1 administrator\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "adminUsersPending",
        topic: "setup",
        title: "Sign-ups waiting for approval",
        note: "Who asked, how (a password or Google), their email and note, when, and from which address.",
        lines: &["telepy admin users ls --pending"],
        needs: &[],
        output: &["\u{1b}[2m-\u{1b}[0m No sign-ups are waiting for approval."],
        quiet: "",
    },
    Example {
        id: "adminUsersCreate",
        topic: "setup",
        title: "Create an account with a setup link",
        note: "Asks for a code from your authenticator app, then prints a one-time setup link and draws it as a QR code. Telepy doesn't email it. Roles and groups go by name.",
        lines: &["telepy admin users create alice --email alice@example.com --role ops --group sre"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "adminUsersGoogle",
        topic: "setup",
        title: "An account that signs in with Google",
        note: "The account is linked to the Google account with exactly that email at their first Google sign-in.",
        lines: &["telepy admin users create bob --email bob@example.com --google"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "adminUsersTemporary",
        topic: "setup",
        title: "An account with a temporary password",
        note: "The password is made on your computer and shown once; they choose their own at the first sign-in.",
        lines: &["telepy admin users create carol --temporary-password"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "adminUsersReset",
        topic: "setup",
        title: "Reset someone's password",
        note: "A one-time link: they choose the new password and keep their two-step sign-in. Their browsers are signed out unless --keep-sign-ins; --temporary sets a temporary password instead, which also removes their two-step sign-in.",
        lines: &["telepy admin users reset-password bob", "telepy admin users reset-password bob --temporary"],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "adminUsersApprove",
        topic: "setup",
        title: "Approve or decline a sign-up",
        note: "Approving lets them sign in, into roles and groups by name if you like. A declined account is deleted after 7 days, and the reason is shown to them.",
        lines: &["telepy admin users approve dave --role ops", "telepy admin users decline erin --reason \"Not on the team\""],
        needs: &[],
        output: &[],
        quiet: "asks",
    },
    Example {
        id: "doctor",
        topic: "setup",
        title: "Something's off?",
        note: "Checks the server, the sign-in, its scopes and the local ssh, says which of Telepy's ports ssh uses right now, and whether a newer telepy is out.",
        lines: &["telepy doctor"],
        needs: &[],
        output: &["\u{1b}[1mtelepy\u{1b}[0m", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mversion\u{1b}[0m         2.36.0 (latest)", "", "\u{1b}[1mSign-in\u{1b}[0m", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mserver\u{1b}[0m          https://telepy.example.com", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2msign-in\u{1b}[0m         alice (Token in the file)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mssh key\u{1b}[0m         \"alice-laptop\"", "                    (SHA256:DcD5dMD6v8dn6mUsQrsRcqYNVHcnBLKRIKRw5ZFzK+0) is", "                    in Telepy", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mscopes\u{1b}[0m          tunnels:read  ssh:exec  ssh:files  network:scan", "                    browser:use  proxy:use  tunnels:manage", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mexpiry\u{1b}[0m          2027-01-13 07:59 (in 30 days)", "", "\u{1b}[1mThis computer\u{1b}[0m", "  …", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mtelepy ssh\u{1b}[0m      on its SSH port, and through its web port when that", "                    doesn't answer (carried by telepy)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mssh config\u{1b}[0m      on its SSH port, and through its web port when that", "                    doesn't answer (carried by telepy)", "                    (~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mssh hosts\u{1b}[0m       ~/.ssh/telepy.d/telepy.example.com-43a4bc5b.conf lists", "                    Telepy's tunnels as they are (2)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mright now\u{1b}[0m       the SSH port telepy.example.com:24242 (the web port only", "                    when it doesn't answer)"],
        quiet: "",
    },
    Example {
        id: "completions",
        topic: "setup",
        title: "Tab completion",
        note: "Prints the line to add for your shell. Tunnel names, accounts and labels complete too.",
        lines: &["telepy completions"],
        needs: &[],
        output: &["Tab completion for zsh: add this line to ~/.zshrc and open a new terminal.", "", "  \u{1b}[36meval \"$(telepy completions zsh)\"\u{1b}[0m", "", "\u{1b}[1mOther shells\u{1b}[0m", "  \u{1b}[2mbash\u{1b}[0m        ~/.bashrc (macOS: ~/.bash_profile)", "              \u{1b}[36meval \"$(telepy completions bash)\"\u{1b}[0m", "  \u{1b}[2mfish\u{1b}[0m        ~/.config/fish/config.fish", "              \u{1b}[36mtelepy completions fish | source\u{1b}[0m", "  \u{1b}[2mpowershell\u{1b}[0m  $PROFILE", "              \u{1b}[36mtelepy completions powershell | Out-String | Invoke-Expression\u{1b}[0m", "  \u{1b}[2melvish\u{1b}[0m      ~/.config/elvish/rc.elv", "              \u{1b}[36meval (telepy completions elvish | slurp)\u{1b}[0m", "", "\u{1b}[2mTab then completes commands and flags, and also your tunnel names, accounts\u{1b}[0m", "\u{1b}[2m(box@<Tab>), labels, groups and snippets.\u{1b}[0m", "\u{1b}[2mPlain sh, dash and BusyBox ash have no programmable completion, so there is\u{1b}[0m", "\u{1b}[2mnothing to add there.\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "update",
        topic: "setup",
        title: "Keep telepy up to date",
        note: "--check only says whether a newer release is out. The update is checked against the release's SHA-256 and rolled back if the new binary doesn't start; --to v2.9.0 installs a given release.",
        lines: &["telepy update --check", "telepy update"],
        needs: &[],
        output: &["$ telepy update --check", "\u{1b}[33m!\u{1b}[0m telepy 2.33.0 is out (you have 2.30.0): run `telepy update`.", "$ telepy update", "\u{1b}[1mtelepy\u{1b}[0m \u{1b}[2m2.30.0\u{1b}[0m → \u{1b}[1m2.33.0\u{1b}[0m  \u{1b}[2m(aarch64-apple-darwin)\u{1b}[0m", "\u{1b}[32m✓\u{1b}[0m Downloaded telepy-aarch64-apple-darwin.tar.gz (4.0 MB in 0.1 s)", "\u{1b}[32m✓\u{1b}[0m Signed by a Telepy release key, and the checksum matches", "\u{1b}[32m✓\u{1b}[0m Updated ~/.local/bin/telepy from 2.30.0 to 2.33.0 (telepy 2.33.0).", "  \u{1b}[2mWhat's new: https://github.com/NatLee/telepy/releases/tag/v2.33.0\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "updateTo",
        topic: "setup",
        title: "A given release, also to go back",
        note: "Installs that release instead of the latest, checked against its SHA-256 like every update.",
        lines: &["telepy update --to v2.30.0"],
        needs: &[],
        output: &["\u{1b}[1mtelepy\u{1b}[0m \u{1b}[2m2.33.0\u{1b}[0m → \u{1b}[1m2.30.0\u{1b}[0m  \u{1b}[2m(aarch64-apple-darwin)\u{1b}[0m", "\u{1b}[32m✓\u{1b}[0m Downloaded telepy-aarch64-apple-darwin.tar.gz (4.0 MB in 0.1 s)", "\u{1b}[32m✓\u{1b}[0m Signed by a Telepy release key, and the checksum matches", "\u{1b}[32m✓\u{1b}[0m Updated ~/.local/bin/telepy from 2.33.0 to 2.30.0 (telepy 2.30.0).", "  \u{1b}[2mWhat's new: https://github.com/NatLee/telepy/releases/tag/v2.30.0\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "uninstall",
        topic: "setup",
        title: "Remove telepy from this computer",
        note: "Shows everything telepy put on this computer first, each ssh host on its own row, and asks. The hosts stay usable without telepy (the server block drops the telepy hop); --purge removes them instead; --yes doesn't ask.",
        lines: &["telepy uninstall --dry-run", "telepy uninstall"],
        needs: &[],
        output: &["\u{1b}[1mSSH config\u{1b}[0m", "  \u{1b}[33m!\u{1b}[0m \u{1b}[2mtelepy-telepy.example.com-24242\u{1b}[0m  kept; reaches Telepy on its SSH port", "                                     directly (the `telepy _carrier` hop", "                                     goes)", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2mnas-box\u{1b}[0m                          kept, works without telepy", "  \u{1b}[32m✓\u{1b}[0m \u{1b}[2moffice-pi\u{1b}[0m                        kept, works without telepy", "", "\u{1b}[1mThis computer\u{1b}[0m", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2msign-in\u{1b}[0m                          https://telepy.example.com (the API token", "                                     keeps working until you revoke it on the", "                                     API page)", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2msettings\u{1b}[0m                         ~/.config/telepy", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2mworking files\u{1b}[0m                    ~/.ssh/telepy", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2mshell\u{1b}[0m                            ~/.zshrc line 1:", "                                     eval \"$(telepy completions zsh)\" (backed", "                                     up first)", "  \u{1b}[2m-\u{1b}[0m \u{1b}[2mtelepy\u{1b}[0m                           ~/.local/bin/telepy", "", "Nothing was changed (--dry-run). With --purge Telepy's hosts would leave your", "ssh config instead."],
        quiet: "",
    },
    Example {
        id: "apiTokens",
        topic: "setup",
        title: "Your API tokens",
        note: "Each token with a summary of its calls; telepy api activity lists the calls themselves.",
        lines: &["telepy api tokens"],
        needs: &[],
        output: &["\u{1b}[1mlaptop\u{1b}[0m", "  \u{1b}[2mprefix\u{1b}[0m     tpt_fXjjtN…", "  \u{1b}[2mscopes\u{1b}[0m     tunnels:read ssh:exec ssh:files network:scan browser:use", "             proxy:use tunnels:manage", "  \u{1b}[2mtunnels\u{1b}[0m    all", "  \u{1b}[2mexpires\u{1b}[0m    2026-11-27", "  \u{1b}[2mlast used\u{1b}[0m  0s ago", "  \u{1b}[2m24h\u{1b}[0m        0", "  \u{1b}[2m7d\u{1b}[0m         0", "  \u{1b}[2merrors 7d\u{1b}[0m  0", "  \u{1b}[2mstate\u{1b}[0m      \u{1b}[32mactive\u{1b}[0m"],
        quiet: "",
    },
    Example {
        id: "examples",
        topic: "setup",
        title: "These examples in the terminal",
        note: "By topic or by command: telepy examples forward, telepy examples lan.",
        lines: &["telepy examples forward"],
        needs: &[],
        output: &["\u{1b}[1mPort forwarding\u{1b}[0m", "One port: telepy forward waits until it answers and prints the address", "(--open opens it). Several ports, the other direction (-R) or a SOCKS proxy", "(-D): telepy ssh -N with the flags ssh uses. A whole network: telepy vpn. The", "device makes the connection to the host, so only the device has to reach it.", "", "  \u{1b}[1mA LAN web page in your own browser\u{1b}[0m", "  \u{1b}[2mForwards the port through the device to localhost and opens it; the host\u{1b}[0m", "  \u{1b}[2mcan also be its label from telepy lan ls. Ctrl+C stops it.\u{1b}[0m", "  \u{1b}[2m$\u{1b}[0m telepy forward <tunnel>@<account> 192.168.1.20:8080 --open", "", "  \u{1b}[1mForward a port\u{1b}[0m", "  \u{1b}[2mThe device's port 80 shows up as http://localhost:8080 on your computer.\u{1b}[0m", "  \u{1b}[2m$\u{1b}[0m telepy forward <tunnel>@<account> localhost:80 --local 8080", "", "  \u{1b}[1mA port on a machine behind the device\u{1b}[0m", "  \u{1b}[2mIts page at https://localhost:8443. The device opens the connection, so\u{1b}[0m", "  \u{1b}[2monly the device has to reach 192.168.1.1.\u{1b}[0m", "  \u{1b}[2m$\u{1b}[0m telepy forward <tunnel>@<account> 192.168.1.1:443 --local 8443", "", "  …"],
        quiet: "",
    },
    Example {
        id: "logout",
        topic: "setup",
        title: "Sign out",
        note: "Forgets the sign-in here and revokes it on the server.",
        lines: &["telepy logout"],
        needs: &[],
        output: &["\u{1b}[32m✓\u{1b}[0m Signed out of https://telepy.example.com.", "  \u{1b}[2mThe API token itself still works until you revoke it in Telepy (the API\u{1b}[0m", "  \u{1b}[2mpage → Your tokens).\u{1b}[0m"],
        quiet: "",
    },
];

// ---------------------------------------------------------------- reading the lines

/// 一行裡每個 `telepy …` 的參數（`$(…)` 裡的也算；在 `|`、`;`、`&&`、不成對的 `)` 停）。佔位字照原樣。
/// The arguments of each `telepy …` in a line (inside `$(…)` too; stops at `|`, `;`, `&&` or an unmatched `)`).
pub fn invocations(line: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some((before, args)) = rest.split_once("telepy ") {
        if !before.is_empty() && !before.ends_with([' ', '(', '\t']) {
            rest = args;
            continue;
        }
        let (words, end) = split_words(args);
        out.push(words);
        let Some(next) = args.get(end..) else { break };
        rest = next;
    }
    out
}

/// shell 式拆字：單引號、雙引號、反斜線；遇到命令的結尾就停，回傳讀到哪。/ Shell-style words up to the end of the command.
fn split_words(s: &str) -> (Vec<String>, usize) {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some((_, n)) = chars.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                has = true;
            }
            (None, '\\') => {
                if let Some((_, n)) = chars.next() {
                    cur.push(n);
                    has = true;
                }
            }
            (None, ' ' | '\t') => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, '|' | ';' | ')') => {
                if has {
                    words.push(cur);
                }
                return (words, i);
            }
            (None, '&') if matches!(chars.peek(), Some((_, '&'))) => {
                if has {
                    words.push(cur);
                }
                return (words, i);
            }
            (None, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        words.push(cur);
    }
    (words, s.len())
}

/// 一個範例碰到的子指令路徑（`["lan", "wake"]`…），照 clap 的指令樹找。/ The subcommand paths an example invokes.
fn paths(cmd: &clap::Command, ex: &Example) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for line in ex.lines {
        for argv in invocations(line) {
            let mut cur = cmd;
            let mut path = Vec::new();
            for w in &argv {
                match cur.find_subcommand(w) {
                    Some(sub) => {
                        path.push(sub.get_name().to_string());
                        cur = sub;
                    }
                    None => break,
                }
            }
            if !path.is_empty() && !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// 某個子指令（含它下面的）的範例。/ The examples of a subcommand and the ones below it.
fn examples_under(cmd: &clap::Command, prefix: &[String]) -> Vec<&'static Example> {
    EXAMPLES.iter().filter(|ex| paths(cmd, ex).iter().any(|p| p.starts_with(prefix))).collect()
}

// ---------------------------------------------------------------- --help

/// 每個有範例的子指令說明結尾加上 Examples；要參數卻什麼都沒給的子指令（`telepy forward`）印說明（含範例）而不是只報錯。
/// Adds Examples to the end of every subcommand's help, and makes a subcommand called without its required arguments
/// (`telepy forward`) print that help (examples included) instead of only an error.
pub fn attach(cmd: clap::Command, width: usize) -> clap::Command {
    let root = cmd.clone();
    attach_at(cmd, &root, &[], width)
}

fn attach_at(mut cmd: clap::Command, root: &clap::Command, path: &[String], width: usize) -> clap::Command {
    let names: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in names {
        let mut sub_path = path.to_vec();
        sub_path.push(name.clone());
        cmd = cmd.mut_subcommand(&name, |sub| {
            let sub = attach_at(sub, root, &sub_path, width);
            let needs_input = sub.is_subcommand_required_set() || sub.get_arguments().any(|a| a.is_required_set() && a.is_positional());
            let found = examples_under(root, &sub_path);
            let sub = if needs_input { sub.arg_required_else_help(true) } else { sub };
            if found.is_empty() {
                sub
            } else {
                // 範例寫進說明的模板、不用 `after_help`：clap 會把 after_help 照寬度折行，折過的指令複製下來就斷成兩條了；
                // 模板裡的字它原樣印（太長的那一行交給終端機自己折，複製得到整行）。
                // The examples go into the help template, not `after_help`: clap wraps after_help to the width, and a
                // wrapped command copies as two broken ones; template text is printed as it is (a line that is too long
                // is folded by the terminal itself, and still copies whole).
                sub.help_template(format!("{HELP_TEMPLATE}\n\n{}", help_text(&found, &sub_path, width)))
            }
        });
    }
    cmd
}

/// clap 預設的說明模板，少了結尾的 `{after-help}`（範例接在後面）。/ clap's default help template without its closing `{after-help}` (the examples follow).
const HELP_TEMPLATE: &str = "{before-help}{about-with-newline}\n{usage-heading} {usage}\n\n{all-args}";

fn help_text(found: &[&Example], path: &[String], width: usize) -> String {
    let header = color::styles().get_header().to_owned();
    let dim = color::DIM;
    let mut s = String::new();
    let _ = writeln!(s, "{}Examples:{}", header.render(), header.render_reset());
    for (i, ex) in found.iter().enumerate() {
        if i > 0 {
            s.push('\n');
        }
        let _ = writeln!(s, "  {}# {}{}", dim.render(), ex.title, dim.render_reset());
        for line in ex.lines {
            let _ = writeln!(s, "  {}${} {line}", dim.render(), dim.render_reset());
        }
    }
    // 這個指令的全部範例，與第一個範例所屬的主題（同名就只寫一次）。/ All of this command's, and the first one's topic.
    let here = path.join(" ");
    let topic = found.first().map(|ex| ex.topic).unwrap_or("everyday");
    // 兩個放不下一行（窄的終端機）就各佔一行。/ When the two don't fit one line (a narrow terminal), one line each.
    let more = if topic == here {
        format!("telepy examples {here}")
    } else if "More: telepy examples  · telepy examples ".len().saturating_add(here.len()).saturating_add(topic.len()) > width {
        format!("telepy examples {here}\n      telepy examples {topic}")
    } else {
        format!("telepy examples {here} · telepy examples {topic}")
    };
    let _ = write!(s, "\n{}More: {more}{}", dim.render(), dim.render_reset());
    s
}

// ---------------------------------------------------------------- telepy examples

/// `telepy examples [主題|指令]`。/ `telepy examples [topic|command]`.
pub fn run(query: &[String], output: bool, root: &clap::Command) -> Result<i32> {
    let q: Vec<String> = query.iter().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
    if q.is_empty() {
        out!("{}", list_topics());
        return Ok(0);
    }
    if q.len() == 1 {
        if let Some(topic) = TOPICS.iter().find(|t| q.first().is_some_and(|w| t.id == *w || t.title.to_lowercase() == *w)) {
            let found: Vec<&Example> = EXAMPLES.iter().filter(|e| e.topic == topic.id).collect();
            out!("{}", render(topic.title, topic.intro, &found, width(), output));
            return Ok(0);
        }
    }
    // 指令（`lan`、`lan wake`、別名也行）。/ A command (`lan`, `lan wake`, aliases too).
    let mut cur = root;
    let mut path = Vec::new();
    for w in &q {
        match cur.find_subcommand(w) {
            Some(sub) => {
                path.push(sub.get_name().to_string());
                cur = sub;
            }
            None => break,
        }
    }
    if path.len() == q.len() {
        let found = examples_under(root, &path);
        if found.is_empty() {
            bail!("No examples for `telepy {}` yet; try `telepy {} --help`.", path.join(" "), path.join(" "));
        }
        out!("{}", render(&format!("telepy {}", path.join(" ")), "", &found, width(), output));
        return Ok(0);
    }
    let topics: Vec<&str> = TOPICS.iter().map(|t| t.id).collect();
    bail!("'{}' is neither a topic ({}) nor a command.", q.join(" "), topics.join(", "))
}

fn list_topics() -> String {
    let width = TOPICS.iter().map(|t| t.id.len()).max().unwrap_or(0);
    let mut s = String::new();
    let _ = writeln!(s, "{}", color::out(color::BOLD, "Examples by topic"));
    for t in TOPICS {
        let n = EXAMPLES.iter().filter(|e| e.topic == t.id).count();
        let _ = writeln!(s, "  {:width$}  {} {}", t.id, t.title, color::out(color::DIM, &format!("({n})")));
    }
    let _ = writeln!(s, "\n{}", color::out(color::DIM, "telepy examples <topic>, or by command: telepy examples lan wake"));
    s
}

/// 說明折到幾格（跟其他給人看的句子一樣：留最後一格、最多 100 格）；不是終端機就不折。
/// How wide the notes wrap (like every other sentence for people: the last column free, 100 at most); no terminal = no wrapping.
fn width() -> Option<usize> {
    crate::tapi::columns(crate::tapi::Out::Stdout).map(crate::ui::fit_prose)
}

/// 一組範例：標題、開頭一句、每個範例的標題、說明（照 `cols` 折行、縮排）、指令（不折，複製得到整行）。
/// A set of examples: heading, intro, then each example's title, note (wrapped to `cols`, indented) and commands
/// (never wrapped, so they copy whole).
/// `output` = 每個範例底下再印它的範例輸出（縮排，照終端機上的顏色；沒顏色時去掉顏色碼。多行指令的範例輸出裡自己帶
/// `$ ` 行，就不重複印指令）。
/// `output` = each example's sample output under it (indented, in the terminal's colours, which are stripped when
/// colour is off; a several-command example's output carries its own `$ ` lines, so the commands aren't printed twice).
pub fn render(heading: &str, intro: &str, found: &[&Example], cols: Option<usize>, output: bool) -> String {
    let wrapped = |text: &str, indent: usize| -> Vec<String> {
        match cols {
            Some(c) => crate::ui::wrap(text, c.saturating_sub(indent).max(20)),
            None => vec![text.to_string()],
        }
    };
    let mut s = String::new();
    let _ = writeln!(s, "{}", color::out(color::BOLD, heading));
    if !intro.is_empty() {
        for l in wrapped(intro, 0) {
            let _ = writeln!(s, "{l}");
        }
    }
    for ex in found {
        let _ = writeln!(s);
        let _ = writeln!(s, "  {}", color::out(color::BOLD, ex.title));
        for l in wrapped(ex.note, 2) {
            let _ = writeln!(s, "  {}", color::out(color::DIM, &l));
        }
        let transcript = output && ex.output.iter().any(|l| l.starts_with("$ "));
        if !transcript {
            for line in ex.lines {
                let _ = writeln!(s, "  {} {line}", color::out(color::DIM, "$"));
            }
        }
        if output {
            for l in ex.output {
                match l.strip_prefix("$ ") {
                    Some(cmd) => {
                        let _ = writeln!(s, "  {} {cmd}", color::out(color::DIM, "$"));
                    }
                    None => {
                        let line = if color::enabled(color::Stream::Out) { l.to_string() } else { crate::tapi::strip_ansi(l) };
                        let _ = if line.is_empty() { writeln!(s) } else { writeln!(s, "  {}", line.trim_end()) };
                    }
                }
            }
            // 沒有可以貼的輸出：在輸出的位置說一次執行會看到什麼。/ Nothing to paste: say what a run shows, where the output would be.
            if ex.output.is_empty() {
                if let Some(text) = quiet_text(ex.quiet) {
                    for l in wrapped(text, 2) {
                        let _ = writeln!(s, "  {}", color::out(color::DIM, &l));
                    }
                }
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::FromArgMatches;

    /// 佔位字換成能解析的值。/ Placeholders become parseable values.
    fn sample(line: &str) -> String {
        line.replace("<tunnel>", "box")
            .replace("<account>", "pi")
            .replace("<tunnel2>", "nas")
            .replace("<label>", "env=prod")
            .replace("<group>", "lab")
            .replace("<snippet>", "df")
            .replace("<url>", "https://telepy.example.com")
    }

    #[test]
    fn every_example_parses_with_the_real_command() {
        for ex in EXAMPLES {
            let mut seen = 0;
            for line in ex.lines {
                for argv in invocations(&sample(line)) {
                    seen += 1;
                    let mut args = vec!["telepy".to_string()];
                    args.extend(argv);
                    let m = crate::command().try_get_matches_from(&args).unwrap_or_else(|e| panic!("example {} does not parse: {}\n{e}", ex.id, args.join(" ")));
                    crate::Cli::from_arg_matches(&m).unwrap_or_else(|e| panic!("example {}: {e}", ex.id));
                }
            }
            assert!(seen > 0, "example {} runs no telepy command", ex.id);
        }
    }

    #[test]
    fn ids_topics_and_texts_are_well_formed() {
        let mut ids: Vec<&str> = EXAMPLES.iter().map(|e| e.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "example ids are unique");
        for ex in EXAMPLES {
            assert!(TOPICS.iter().any(|t| t.id == ex.topic), "{} has a known topic", ex.id);
            assert!(ex.id.chars().all(|c| c.is_ascii_alphanumeric()) && ex.id.starts_with(|c: char| c.is_ascii_lowercase()), "{}: camelCase id (it is a translation key)", ex.id);
            assert!(!ex.title.ends_with('.'), "{}: a title, not a sentence", ex.id);
            // 標題與指令會寫進 clap 的說明模板：大括號在那裡是標籤。/ Titles and commands go into clap's help template, where a brace starts a tag.
            assert!(!ex.title.contains(['{', '}']) && ex.lines.iter().all(|l| !l.contains(['{', '}'])), "{}: no braces in a title or a command", ex.id);
            assert!(ex.note.ends_with('.') || ex.note.ends_with('?'), "{}: the note is a sentence", ex.id);
            for need in ex.needs {
                assert!(["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage", "ssh-key"].contains(need), "{}: unknown need {need}", ex.id);
            }
        }
        for t in TOPICS {
            assert!(EXAMPLES.iter().any(|e| e.topic == t.id), "topic {} has examples", t.id);
        }
    }

    #[test]
    fn every_visible_command_has_an_example() {
        let cmd = crate::command();
        for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set()) {
            let found = examples_under(&cmd, &[sub.get_name().to_string()]);
            assert!(!found.is_empty(), "`telepy {}` has no example", sub.get_name());
        }
    }

    /// 子指令也一樣：每個看得到的都要有範例，網頁的指令頁才不會漏掉新功能。裸指令自己就會跑的那個（`telepy mfa` =
    /// `mfa status`、`telepy browse <tunnel>` = `browse open`）算有。
    /// The same one level down: every visible subcommand has an example, so the web's command page cannot miss a new
    /// one. What the bare command already runs (`telepy mfa` = `mfa status`, `telepy browse <tunnel>` = `browse open`) counts.
    #[test]
    fn every_visible_subcommand_has_an_example() {
        const BARE: &[&[&str]] = &[&["mfa", "status"], &["browse", "open"]];
        fn walk(root: &clap::Command, cmd: &clap::Command, path: &mut Vec<String>, missing: &mut Vec<String>) {
            for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help") {
                path.push(sub.get_name().to_string());
                let bare = BARE.iter().any(|b| b.iter().map(|w| w.to_string()).collect::<Vec<_>>() == *path);
                if !bare && examples_under(root, path).is_empty() {
                    missing.push(path.join(" "));
                }
                walk(root, sub, path, missing);
                path.pop();
            }
        }
        let cmd = crate::command();
        let mut missing = Vec::new();
        walk(&cmd, &cmd, &mut Vec::new(), &mut missing);
        assert!(missing.is_empty(), "no example for: telepy {}", missing.join(", telepy "));
    }

    #[test]
    fn invocations_are_found_inside_substitutions_and_quotes() {
        assert_eq!(invocations("telepy ls"), vec![vec!["ls".to_string()]]);
        assert_eq!(invocations("ID=$(telepy browse box http://x/)"), vec![vec!["browse", "box", "http://x/"].into_iter().map(String::from).collect::<Vec<_>>()]);
        assert_eq!(invocations("telepy lan edit box nas --note \"top shelf, UPS\""), vec![vec!["lan", "edit", "box", "nas", "--note", "top shelf, UPS"].into_iter().map(String::from).collect::<Vec<_>>()]);
        assert_eq!(invocations("export TELEPY_URL=x"), Vec::<Vec<String>>::new());
        assert_eq!(invocations("TELEPY_LAN_PASSWORD=… telepy cp a b | tee log").len(), 1);
        assert_eq!(invocations("telepy ls --json && telepy whoami").len(), 2);
        assert!(invocations("mytelepy ls").is_empty(), "only the word telepy");
    }

    #[test]
    fn help_shows_the_commands_examples_and_a_missing_argument_shows_help() {
        let mut cmd = crate::command().color(clap::ColorChoice::Never);
        let fwd = cmd.find_subcommand_mut("forward").unwrap();
        let help = fwd.render_long_help().to_string();
        assert!(help.contains("Examples:"));
        assert!(help.contains("$ telepy forward <tunnel>@<account> 192.168.1.20:8080 --open"));
        assert!(help.contains("More: telepy examples forward"));
        // 子指令的子指令：只有它自己的。/ A nested subcommand gets only its own.
        let wake = cmd.find_subcommand_mut("lan").unwrap().find_subcommand_mut("wake").unwrap().render_long_help().to_string();
        assert!(wake.contains("telepy lan wake <tunnel> 192.168.1.20"));
        assert!(!wake.contains("lan scan"));
        let err = crate::command().try_get_matches_from(["telepy", "forward"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand);
    }

    #[test]
    fn the_examples_command_finds_topics_and_commands() {
        let root = crate::command();
        assert!(run(&["forward".into()], false, &root).is_ok());
        assert!(run(&["lan".into(), "wake".into()], false, &root).is_ok());
        assert!(run(&["Port forwarding".into()], false, &root).is_ok());
        assert!(run(&["nonsense".into()], false, &root).is_err());
        let text = render("Port forwarding", "", &EXAMPLES.iter().filter(|e| e.topic == "forward").collect::<Vec<_>>(), Some(40), false);
        assert!(text.contains("$ telepy ssh <tunnel>@<account> -N -R 9000:localhost:3000"), "commands are never wrapped");
        assert!(text.lines().all(|l| l.contains("$ telepy") || crate::tapi::visible_width(l) <= 40), "notes are wrapped to the width");
    }

    /// 只有 SGR、而且結尾回到預設。/ SGR only, ending back at the default.
    fn sgr_only(l: &str) -> bool {
        let mut open = false;
        let mut rest = l;
        while let Some(at) = rest.find('\x1b') {
            let after = &rest[at + 1..];
            let Some(body) = after.strip_prefix('[') else { return false };
            let Some(end) = body.find('m') else { return false };
            let code = &body[..end];
            if !code.chars().all(|c| c.is_ascii_digit() || c == ';') {
                return false;
            }
            open = !(code.is_empty() || code == "0");
            rest = &body[end + 1..];
        }
        !open
    }

    #[test]
    /// 範例輸出：沒有本機路徑、沒有尾端空白、不會太長；有好幾行指令的範例，輸出裡的 `$ ` 行就是它自己的指令（照順序）。
    /// Sample output: no local paths, no trailing spaces, not too long; in an example with several commands the
    /// `$ ` lines are its own commands, in order.
    fn sample_outputs_are_clean_and_follow_their_commands() {
        let mut with = 0;
        for ex in EXAMPLES {
            if ex.output.is_empty() {
                continue;
            }
            with += 1;
            assert!(ex.output.len() <= 24, "{}: cut it with … ({} lines)", ex.id, ex.output.len());
            for l in ex.output {
                // 顏色只能是 SGR（`ESC[…m`），而且每一段都收回來（`ESC[0m`）；拿掉之後的字照舊規矩。
                // Colour is SGR only (`ESC[…m`), every run closed (`ESC[0m`); the text without it keeps the old rules.
                assert!(sgr_only(l), "{}: only `\\u{{1b}}[…m` escapes, each closed: {l:?}", ex.id);
                let l = &crate::tapi::strip_ansi(l);
                assert_eq!(l.trim_end(), *l, "{}: trailing space in {l:?}", ex.id);
                assert!(!l.contains('\t'), "{}: {l:?}", ex.id);
                for bad in ["/var/folders", "/Users/", "/private/", "127.0.0.1:5", "mac-mini"] {
                    assert!(!l.contains(bad), "{}: {bad} in {l:?}", ex.id);
                }
                // 取樣的終端機是 78 格寬：telepy 自己排的每一行都放得下（縮兩格印在範例底下 = 80 格）。裝置印的東西
                // （exec、run、rsync）與要照抄的指令不歸 telepy 折。
                // The sampling terminal is 78 columns wide: every line telepy lays out itself fits (printed under its
                // example, indented two cells, that is 80). What a device printed (exec, run, rsync) and commands to
                // copy are not telepy's to wrap.
                // `keysAdd`：指紋那一行 telepy 不折（指紋要能整段對照）。/ `keysAdd`: telepy never wraps the fingerprint line (it is there to be compared whole).
                let devices_own = ["exec", "execTwo", "run", "rsync", "sshAccount", "execGroup", "ciEnv", "ciTunnelToken", "scp", "keysAdd"].contains(&ex.id);
                if !devices_own && !l.starts_with("$ ") {
                    assert!(crate::table::width(l) <= SAMPLE_COLUMNS, "{}: wider than the {SAMPLE_COLUMNS}-column terminal it was sampled in: {l:?}", ex.id);
                }
            }
            let shown: Vec<String> = ex.output.iter().filter_map(|l| l.strip_prefix("$ ")).map(str::to_string).collect();
            if !shown.is_empty() {
                assert!(ex.lines.len() > 1, "{}: one command needs no `$ ` line", ex.id);
                let own: Vec<String> = ex.lines.iter().map(|l| sample(l).replace("box", "office-pi")).collect();
                let mut at = 0;
                for cmd in &shown {
                    let found = own[at..].iter().position(|o| o == cmd);
                    assert!(found.is_some(), "{}: `{cmd}` is not one of its commands (in order): {own:?}", ex.id);
                    at += found.unwrap() + 1;
                }
            } else {
                assert!(ex.output.iter().all(|l| !l.starts_with('$')), "{}", ex.id);
            }
        }
        assert!(with >= 20, "{with} examples have output");
    }

    #[test]
    fn examples_print_their_output_only_when_asked() {
        let found: Vec<&Example> = EXAMPLES.iter().filter(|e| e.id == "ls" || e.id == "lanLs").collect();
        let plain = render("x", "", &found, None, false);
        assert!(plain.contains("$ telepy ls") && !plain.contains("NAME       HEALTH"), "{plain}");
        let with = render("x", "", &found, None, true);
        // 測試裡沒有終端機：顏色碼拿掉，排版不變。/ No terminal in a test: the escapes go, the layout stays.
        assert!(with.contains("$ telepy ls\n  NAME       HEALTH  LATENCY") && !with.contains('\x1b'), "{with}");
        assert!(with.contains("  2 tunnels, 2 online"), "{with}");
        // 多行指令的範例：輸出裡自己帶指令，不重複印 `<tunnel>` 那幾行。/ A several-command example: its output carries the commands.
        assert!(with.contains("$ telepy lan map office-pi") && !with.contains("telepy lan map <tunnel>"), "{with}");
        // 沒有輸出的範例：在輸出的位置說一次執行會看到什麼；不加 --output 就不說。/ An example without output says what a run shows, only with --output.
        let none: Vec<&Example> = EXAMPLES.iter().filter(|e| e.id == "ssh").collect();
        let shell = quiet_text("shell").unwrap();
        assert!(render("x", "", &none, None, true).contains(&format!("$ telepy ssh <tunnel>\n  {shell}")), "{}", render("x", "", &none, None, true));
        assert!(!render("x", "", &none, None, false).contains(shell));
        let wrapped = render("x", "", &none, Some(40), true);
        assert!(wrapped.lines().all(|l| l.contains("$ telepy") || crate::tapi::visible_width(l) <= 40), "the sentence wraps to the width: {wrapped}");
    }

    /// 每個範例都說得出一次執行會看到什麼：有範例輸出，或 `QUIET` 裡的一種——不會兩個都有，也不會都沒有。
    /// Every example says what a run shows: sample output, or one kind from `QUIET`; never both and never neither.
    #[test]
    fn every_example_has_output_or_says_why_not() {
        for ex in EXAMPLES {
            if ex.output.is_empty() {
                assert!(quiet_text(ex.quiet).is_some(), "{}: no output and no known quiet kind ({:?})", ex.id, ex.quiet);
            } else {
                assert_eq!(ex.quiet, "", "{}: it has output, so no quiet kind", ex.id);
            }
        }
        let mut ids: Vec<&str> = QUIET.iter().map(|(id, _)| *id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "quiet kinds are unique");
        for (id, text) in QUIET {
            assert!(id.chars().all(|c| c.is_ascii_lowercase()), "{id}: a translation key");
            assert!(text.ends_with('.') && !text.contains('\n'), "{id}: one sentence");
            assert!(EXAMPLES.iter().any(|e| e.quiet == *id), "{id}: no example uses it");
        }
    }
}
