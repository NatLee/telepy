//! 編好的 `telepy` 對真的伺服器（同一個 SSH lab：gateway + 裝置 sshd，在測試裡起）：用個人 API token 登入、`ls --json`、
//! `exec`（經後端，結束碼照裝置的）、`cp` 上傳再下載、`ssh` 經 gateway（系統的 OpenSSH + 產生的 config + 釘住的
//! host key）、`whoami`、撤銷之後全部失效。HOME / 設定目錄都在暫存目錄，絕不碰開發者的 ~/.ssh。
//! The built `telepy` against the real server on the SSH lab: token login, `ls --json`, `exec` (the device's exit
//! code), `cp` both ways, `ssh` through the gateway with the generated config and pinned host key, `whoami`, and
//! everything failing after a revoke. HOME and the config dir live in a temp dir, never the developer's ~/.ssh.
#[path = "../../backend-api/tests/common/mod.rs"]
#[allow(unused_imports, clippy::all)]
mod common;
#[cfg(unix)]
mod rig;

use std::path::Path;

use common::lab::{sftp_server_bin, Lab, LabUser, MachineOpts};
use serde_json::{json, Value};

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

async fn telepy(home: &Path, args: &[&str]) -> Out {
    telepy_env(home, args, &[]).await
}

/// 在這台電腦上加入（假的 sudo，不跑腳本、只記下拿到什麼）：沒有終端機要 --yes、token 只在檔案裡、腳本沒做完就取消票、
/// 東西都收掉；SSH 連線裡不重新加入。/ Joining this computer, with a stand-in sudo that runs nothing and notes what it
/// was given: without a terminal it takes --yes, the token is only in a file, a script that stops cancels the ticket,
/// nothing is left; and no rejoin from inside an SSH session.
#[cfg(unix)]
async fn join_on_this_computer(h: &Path, lab: &Lab) {
    // root 不經過 sudo，會跑到真的腳本：不測。/ Root goes past sudo and would run the real script: not tested.
    if String::from_utf8_lossy(&std::process::Command::new("id").arg("-u").output().unwrap().stdout).trim() == "0" {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let o = telepy_env(h, &["join"], &[("SSH_CONNECTION", "")]).await;
    assert!(o.code == 2 && o.stderr.contains("adds this computer") && o.stderr.contains("(signed in as alice)") && o.stderr.contains("--yes") && o.stdout.is_empty(), "no terminal: {} {}", o.code, o.stderr);
    let o = telepy(h, &["join", "--docker"]).await;
    assert!(o.code == 2 && o.stderr.contains("telepy join --print --docker"), "{}", o.stderr);

    let bin = h.join("fake-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let sudo = bin.join("sudo");
    std::fs::write(&sudo, "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$HOME/sudo.args\"\nenv | grep '^TELEPY_TOKEN' > \"$HOME/sudo.env\"\ncat \"$5\" > \"$HOME/sudo.token\"\nhead -n 1 \"$3\" > \"$HOME/sudo.script\"\nexit ${FAKE_EXIT:-1}\n").unwrap();
    std::fs::set_permissions(&sudo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let read = |name: &str| std::fs::read_to_string(h.join(name)).unwrap_or_default();
    for (exit, code, said) in [("1", 1, "The join script stopped"), ("130", 130, "Stopped.")] {
        let o = telepy_env(h, &["join", "--yes", "--name", "here-box", "--via", "web"], &[("PATH", &path), ("FAKE_EXIT", exit), ("SSH_CONNECTION", "192.0.2.1 5 192.0.2.2 22")]).await;
        assert!(o.code == code && o.stderr.contains(said) && o.stderr.contains("was cancelled"), "exit {exit}: {} {}", o.code, o.stderr);
        let args = read("sudo.args");
        assert!(args.starts_with("-n sh ") && args.contains("/install.sh --token-file ") && args.trim_end().ends_with("--via-web") && !args.contains("tpj_"), "{args}");
        assert!(read("sudo.token").starts_with("tpj_") && read("sudo.script").starts_with("#!/bin/sh") && read("sudo.env").is_empty(), "{} {}", read("sudo.script"), read("sudo.env"));
        assert!(!format!("{}{}", o.stdout, o.stderr).contains("tpj_"), "the token is never printed");
        let dir = args.split_whitespace().nth(2).and_then(|p| Path::new(p).parent()).unwrap().to_path_buf();
        assert!(!dir.exists(), "{} is still there", dir.display());
    }
    // 跑到一半關掉終端機（訊號送給整組程序，或沒有 shell 時只送給 telepy），或 telepy 被 `kill`：後兩種由它轉給腳本：等腳本收拾完，票取消、檔案刪掉。
    // The terminal closed half way (the whole process group is told, or telepy alone without a shell), or telepy killed: it
    // passes the last two on. The script gets to clean up, then the ticket is cancelled and the files are gone.
    std::fs::write(&sudo, "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$HOME/sudo.args\"\ntrap 'echo HUP > \"$HOME/sudo.end\"; exit 129' HUP\ntrap 'echo TERM > \"$HOME/sudo.end\"; exit 143' TERM\n: > \"$HOME/sudo.up\"\ni=0; while [ $i -lt 200 ]; do sleep 0.1; i=$((i+1)); done\nexit 1\n").unwrap();
    for (signal, whole_group) in [("HUP", true), ("HUP", false), ("TERM", false)] {
        for f in ["sudo.up", "sudo.end"] {
            let _ = std::fs::remove_file(h.join(f));
        }
        use std::os::unix::process::CommandExt;
        let mut c = telepy_command(h, &["join", "--yes", "--name", "here-box"], &[("PATH", &path), ("SSH_CONNECTION", "")]);
        let child = c.process_group(0).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        for _ in 0..200 {
            if h.join("sudo.up").exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let to = format!("{}{}", if whole_group { "-" } else { "" }, child.id());
        assert!(std::process::Command::new("/bin/kill").args(["-s", signal, "--", &to]).status().unwrap().success());
        let o = tokio::task::spawn_blocking(move || child.wait_with_output()).await.unwrap().unwrap();
        let said = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(o.status.code() == Some(130) && said.contains("Stopped.") && said.contains("was cancelled"), "{signal}: {:?} {said}", o.status);
        assert_eq!(read("sudo.end").trim(), signal, "the script is told the same and ends by itself");
        let dir = read("sudo.args").split_whitespace().nth(2).and_then(|p| Path::new(p).parent()).unwrap().to_path_buf();
        assert!(!dir.exists(), "{signal}: {} is still there", dir.display());
    }
    // 讀輸出的那一頭走了（`telepy join 2>&1 | tee log` 的 tee 被關掉）：不是被 SIGPIPE 結束，結束碼是指令自己的（這裡腳本
    // 失敗 = 1）。票的取消與檔案的刪除本來就在第一句話之前做完，這裡一併確認還是如此。
    // The reader of the output left (the `tee` of `telepy join 2>&1 | tee log` was closed): not ended by SIGPIPE, the
    // exit code is the command's own (1 here: the script failed). The ticket was always cancelled and the files removed
    // before the first message; that is checked to still hold.
    std::fs::write(&sudo, "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$HOME/sudo.args\"\ncat \"$5\" > \"$HOME/sudo.token\"\n: > \"$HOME/sudo.up\"\ni=0; while [ $i -lt 200 ] && [ ! -e \"$HOME/sudo.go\" ]; do sleep 0.1; i=$((i+1)); done\nexit 1\n").unwrap();
    for f in ["sudo.up", "sudo.go", "sudo.token"] {
        let _ = std::fs::remove_file(h.join(f));
    }
    let mut child = telepy_command(h, &["join", "--yes", "--name", "here-box"], &[("PATH", &path), ("SSH_CONNECTION", "")]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    for _ in 0..200 {
        if h.join("sudo.up").exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(h.join("sudo.up").exists(), "the stand-in sudo never started");
    drop((child.stdout.take(), child.stderr.take()));
    std::fs::write(h.join("sudo.go"), "").unwrap();
    let status = tokio::task::spawn_blocking(move || child.wait()).await.unwrap().unwrap();
    assert_eq!(status.code(), Some(1), "the script stopped, and telepy said so to nobody: {status:?}");
    let dir = read("sudo.args").split_whitespace().nth(2).and_then(|p| Path::new(p).parent()).unwrap().to_path_buf();
    assert!(!dir.exists(), "nobody reading: {} is still there", dir.display());
    let token = read("sudo.token");
    assert!(token.starts_with("tpj_"), "{token}");
    assert_eq!(lab.app.get(&format!("/api/join/{}/status", token.trim()), None).await.status.as_u16(), 404, "nobody reading: the join command was not cancelled");

    let o = telepy_env(h, &["rejoin", "box", "--here", "--yes"], &[("PATH", &path), ("SSH_CONNECTION", "192.0.2.1 5 192.0.2.2 22")]).await;
    assert!(o.code == 2 && o.stderr.contains("telepy rejoin box --now"), "over SSH: {} {}", o.code, o.stderr);
}

#[cfg(not(unix))]
async fn join_on_this_computer(_: &Path, _: &Lab) {}

/// 在這個家目錄裡跑 telepy 的指令，開發者自己的設定都不看。/ The command that runs telepy in this home, blind to the developer's own settings.
fn telepy_command(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_telepy"));
    c.args(args)
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        // 連線留不留，只有說要留的測試才留：別的測試不該在背景留下 ssh。/ Connections are kept only by the test that says so: no other test should leave an ssh behind.
        .env("TELEPY_SSH_KEEP", "0")
        .envs(envs.iter().copied())
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_SSH_FALLBACK")
        // 樣本與比對只有 SGR：在 VS Code 之類的終端機裡跑也不要超連結。/ Samples and checks hold only SGR: no hyperlinks even when run inside VS Code and the like.
        .env("FORCE_HYPERLINK", "0")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_EXEC", "1")
        // `--via auto` 記得「最近改走網頁 port」的小檔放這裡，不放系統的暫存目錄。/ auto's memory file lands here, not in the system temp dir.
        .env("TMPDIR", home)
        // 開發者的 ssh-agent 不算這台「電腦」的金鑰。/ The developer's ssh-agent is not this test computer's.
        .env_remove("SSH_AUTH_SOCK")
        .stdin(std::process::Stdio::null());
    #[cfg(unix)]
    rig::signals::from_default(&mut c);
    c
}

async fn telepy_env(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Out {
    let out = tokio::process::Command::from(telepy_command(home, args, envs)).output().await.expect("run telepy");
    Out { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into() }
}

/// shell 按 Tab 時的那一次呼叫（bash 的樣子）：`words` 不含 `telepy`，最後一個是正在打的字。
/// One Tab as bash asks it: `words` without `telepy`, the last one being typed.
async fn tab(home: &Path, words: &[&str]) -> Vec<String> {
    tab_as(home, words, "").await
}

/// 同上，`TELEPY_TOKEN` 設成 `token`。/ The same with `TELEPY_TOKEN` set to `token`.
async fn tab_as(home: &Path, words: &[&str], token: &str) -> Vec<String> {
    let index = words.len().to_string();
    let mut args = vec!["--", "telepy"];
    args.extend_from_slice(words);
    let envs = [("TELEPY_COMPLETE", "bash"), ("_CLAP_COMPLETE_INDEX", index.as_str()), ("_CLAP_IFS", "\n"), ("_CLAP_COMPLETE_COMP_TYPE", "9"), ("TELEPY_TOKEN", token)];
    let o = telepy_env(home, &args, &envs).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    o.stdout.lines().map(str::to_string).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cli_against_the_server() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service, &alice.key])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let r = lab.app.put(&format!("/api/reverse/server/{}/labels", dev.tunnel_id), Some(&alice.token), json!({"labels": ["env=lab"]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let expires = (std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let expires = chrono_like(expires);
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "cli test", "scopes": ["tunnels:read", "ssh:exec", "ssh:files", "tunnels:manage"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let token_id = r.json["token"]["id"].as_i64().unwrap();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();

    let o = telepy(h, &["login", &base, "--token", &secret]).await;
    assert_eq!(o.code, 0, "login: {}", o.stderr);
    assert!(o.stderr.contains("as alice"), "{}", o.stderr);

    let o = telepy(h, &["whoami", "--json"]).await;
    let me: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("whoami: {} {}", o.stdout, o.stderr));
    assert_eq!(me["user"]["credential"]["kind"], "api_token");
    assert_eq!(me["user"]["credential"]["name"], "API token \"cli test\"");

    let o = telepy(h, &["ls", "--json"]).await;
    assert_eq!(o.code, 0, "ls: {}", o.stderr);
    let list: Value = serde_json::from_str(&o.stdout).unwrap();
    let row = &list[0];
    assert_eq!((row["name"].as_str(), row["accounts"].clone()), (Some("box"), json!(["pi"])), "{list}");
    assert_eq!(row["labels"], json!(["env=lab"]));
    assert_eq!(telepy(h, &["ls", "--label", "env=prod", "--json"]).await.stdout.trim(), "[]");
    let table = telepy(h, &["ls"]).await.stdout;
    assert!(table.starts_with("NAME") && table.contains("box"), "{table}");
    // 範例輸出不是另外寫的一份：它的表頭 / 欄位名就是 CLI 現在印的。/ The sample outputs are not a second copy: their header / field names are what the CLI prints now.
    // 範例是終端機上的樣子（給人看的排版、帶顏色）：比的時候拿掉顏色碼。/ Samples are the terminal's look (the layout for people, in colour): compared without the escapes.
    let sample = |id: &str| telepy_cli::examples::EXAMPLES.iter().find(|e| e.id == id).unwrap().output.iter().map(|l| telepy_cli::tapi::strip_ansi(l)).collect::<Vec<_>>();
    // 給人看的不印空著的欄位，範例裡沒有人用群組。/ The layout for people leaves an empty column out, and nobody in the sample uses groups.
    assert_eq!(table.lines().next().unwrap().split_whitespace().filter(|c| *c != "GROUP").collect::<Vec<_>>(), sample("ls")[0].split_whitespace().collect::<Vec<_>>(), "ls header");
    let status = telepy_env(h, &["status", "box"], &[("TELEPY_UI", "human")]).await.stdout;
    // 標籤從第 3 欄開始；更深的縮排是上一列的續行（第二張網卡），組名頂格。/ Labels start at column 3; deeper indents continue the row above, group titles start at 1.
    let keys = |text: &[String]| {
        // `…` 是範例截掉的地方，不是欄位。/ `…` marks what the sample cut, not a field.
        text.iter().filter(|l| l.starts_with("  ") && !l.starts_with("   ") && l.trim() != "…").filter_map(|l| l.trim_start().split("  ").next()).map(|k| k.trim().to_string()).collect::<std::collections::BTreeSet<_>>()
    };
    let real = keys(&status.lines().map(str::to_string).collect::<Vec<_>>());
    let shown = keys(&sample("status"));
    for k in &real {
        assert!(shown.contains(k), "status prints `{k}`, the sample doesn't show it: {status}");
    }
    for k in shown.difference(&real) {
        assert!(["seen from", "lan", "hostname"].contains(&k.as_str()), "the sample shows `{k}`, status didn't print it: {status}");
    }
    // 範例是在 78 格寬的終端機取樣的：`api tokens` 在那裡放不下，一筆一段，每一列的標籤就是小寫的表頭（第一欄是那一段
    // 的標題）。所以拿給腳本的表頭跟範例的標籤比。
    // The samples are taken in a 78-column terminal, where `api tokens` does not fit and each token is a block whose row
    // labels are the headers in lower case (the first column is the block's heading). So the script format's header is
    // compared with the sample's labels.
    let tokens = telepy(h, &["api", "tokens"]).await.stdout;
    let header: std::collections::BTreeSet<String> = tokens.lines().next().unwrap().split("  ").map(str::trim).filter(|c| !c.is_empty()).skip(1).map(str::to_lowercase).collect();
    assert_eq!(header, keys(&sample("apiTokens")), "api tokens columns");
    assert!(!table.contains('\x1b'), "a pipe never gets colour: {table:?}");
    let coloured = telepy(h, &["--color", "always", "ls"]).await.stdout;
    assert!(coloured.starts_with("\x1b[1mNAME\x1b[0m") && coloured.contains("box"), "{coloured:?}");

    // Tab 補完：shell 叫 `TELEPY_COMPLETE=bash telepy -- <字>`。`ls` 已經記下名字和帳號；快取沒了就自己問伺服器。
    // Tab completion: the shell runs `TELEPY_COMPLETE=bash telepy -- <words>`. `ls` noted the names and accounts; without a cache it asks the server.
    assert!(h.join("config").join("completion.json").exists(), "ls fills the cache");
    assert!(tab(h, &["ssh", "b"]).await.contains(&"box".to_string()));
    assert_eq!(tab(h, &["ssh", "box@"]).await, ["box@pi"]);
    assert_eq!(tab(h, &["ls", "--label", "e"]).await, ["env=lab"]);
    assert!(tab(h, &["cp", "bo"]).await.contains(&"box:".to_string()));
    std::fs::remove_file(h.join("config").join("completion.json")).unwrap();
    assert_eq!(tab(h, &["status", "b"]).await, ["box"], "no cache: asked the server");
    assert!(tab(h, &["s"]).await.contains(&"ssh".to_string()));

    // exec：輸出原樣、結束碼是裝置上的；用標籤選也行（多目標 = 前綴）。/ exec: raw output, the device's exit code; by label too.
    let o = telepy(h, &["exec", "box@pi", "--", "echo", "hello-$USER"]).await;
    assert_eq!((o.code, o.stdout.as_str()), (0, "hello-pi\n"), "{}", o.stderr);
    let o = telepy(h, &["exec", "box", "--", "exit 3"]).await;
    assert_eq!(o.code, 3, "{}", o.stderr);
    let o = telepy(h, &["exec", "--label", "env", "box", "--", "echo", "x"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "x\n", "one tunnel matched both ways, so it runs once");
    let o = telepy(h, &["exec", "--json", "box", "--", "echo", "j"]).await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v[0]["result"]["stdout"], "j\n");

    // cp：上傳再下載。/ cp up and back down.
    if sftp_server_bin().is_some() {
        std::fs::write(h.join("up.txt"), "from the laptop\n").unwrap();
        let o = telepy(h, &["cp", h.join("up.txt").to_str().unwrap(), "box@pi:up.txt"]).await;
        assert_eq!(o.code, 0, "cp up: {}", o.stderr);
        let back = h.join("down.txt");
        let o = telepy(h, &["cp", "box@pi:up.txt", back.to_str().unwrap()]).await;
        assert_eq!(o.code, 0, "cp down: {}", o.stderr);
        assert_eq!(std::fs::read_to_string(&back).unwrap(), "from the laptop\n");
        // 目的地是「指向資料夾的連結」（macOS 的 /tmp 就是）：檔案放進那個資料夾，不是去蓋那個連結。
        // The destination is a link to a folder (macOS's /tmp is one): the file goes into the folder, not over the link.
        #[cfg(unix)]
        {
            let pi = m.home.join("pi");
            let base = if pi.is_dir() { pi } else { m.home.clone() };
            std::fs::create_dir_all(base.join("real-dir")).unwrap();
            std::os::unix::fs::symlink(base.join("real-dir"), base.join("inbox")).unwrap();
            let o = telepy(h, &["cp", h.join("up.txt").to_str().unwrap(), "box@pi:inbox/"]).await;
            assert_eq!(o.code, 0, "cp into a linked folder: {}", o.stderr);
            assert_eq!(std::fs::read_to_string(base.join("real-dir").join("up.txt")).unwrap(), "from the laptop\n");
            assert!(base.join("inbox").is_symlink(), "the link is still a link");
        }
    }

    // ssh：系統的 OpenSSH 經 gateway（產生的 config、釘住的 gateway host key）。/ ssh through the gateway with the generated config.
    let o = telepy(h, &["ssh", "box@pi", "-i", alice.key.path.to_str().unwrap(), "--ssh-opt", "-o BatchMode=yes", "--", "echo", "via-ssh"]).await;
    assert_eq!(o.code, 0, "ssh: {}", o.stderr);
    assert!(o.stdout.contains("via-ssh"), "{}", o.stdout);
    // 每一種連法有自己的一份設定：到現在用過的裡面，剛好一份寫著 `these`、沒寫 `not`。
    // Each way of connecting has a config of its own: of those used so far just one says all of `these` and not `not`.
    let config_with = |these: &[&str], not: &str| {
        let files = std::fs::read_dir(h.join("ssh")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("box-"));
        files.map(|e| std::fs::read_to_string(e.path()).unwrap()).filter(|conf| these.iter().all(|w| conf.contains(w)) && !conf.contains(not)).count() == 1
    };
    // 預設 auto：伺服器那一跳是 telepy 自己當載具，先連 SSH 的 port（gateway 記的不是 websocket）。
    // The default, auto: telepy itself carries the server hop and tries the SSH port first (not a websocket at the gateway).
    assert!(config_with(&["StrictHostKeyChecking yes", "ProxyCommand ssh -F", " _carrier --url ws://", " --tcp ", " --prefer ssh ", "ServerAliveInterval 30"], "ControlMaster"));
    // 最後一筆 gateway 的 accepted。/ The last gateway "accepted" event.
    let last_accept = || async {
        sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'accepted' ORDER BY id DESC LIMIT 1").fetch_one(&lab.app.state.db.read).await.unwrap()
    };
    assert!(!last_accept().await.contains("over websocket"), "{}", last_accept().await);
    let ssh_args = ["ssh", "box@pi", "-i", alice.key.path.to_str().unwrap(), "--ssh-opt", "-o BatchMode=yes"];
    // --via ssh：直接連 SSH 的 port，沒有載具。/ --via ssh: the SSH port directly, no carrier.
    let o = telepy(h, &[&ssh_args[..], &["--via", "ssh", "--", "echo", "plain"]].concat()).await;
    assert!(o.code == 0 && o.stdout.contains("plain"), "{}", o.stderr);
    assert!(config_with(&["ProxyCommand ssh -F"], "_carrier"));
    assert!(!last_accept().await.contains("over websocket"), "{}", last_accept().await);
    // --via web：只走網頁 port（那一行沒有 --tcp），gateway 記成 websocket；網頁 port 壞了就失敗，不改走 SSH 的 port。
    // --via web: the web port only (no --tcp on the line), a websocket at the gateway; a dead web port fails, no SSH port.
    let o = telepy(h, &[&ssh_args[..], &["--via", "web", "--", "echo", "web-only"]].concat()).await;
    assert!(o.code == 0 && o.stdout.contains("web-only"), "{}", o.stderr);
    assert!(config_with(&[" _carrier --url ws://"], " --tcp "));
    assert!(last_accept().await.contains("over websocket"), "{}", last_accept().await);
    // 開著的時候，即時 session 說它走網頁 port（lab 沒有 TLS = WS）；`telepy sessions` 的 VIA 欄也是。
    // While it is open the live session says it came through the web port (no TLS in the lab = WS); so does VIA in `telepy sessions`.
    let held = [&ssh_args[..], &["--via", "web", "--", "sleep", "4"]].concat();
    let (_, seen) = tokio::join!(telepy(h, &held), async {
        for _ in 0..60 {
            let o = telepy(h, &["sessions", "--json"]).await;
            let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_default();
            if v.as_array().into_iter().flatten().any(|e| e["kind"] == "ssh" && e["via"] == "ws") {
                return telepy(h, &["sessions"]).await.stdout;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        String::new()
    });
    assert!(seen.contains("VIA") && seen.contains("web port (WS)"), "telepy sessions while a web-port ssh is open: {seen}");
    let dead = [("TELEPY_WS_URL", "ws://127.0.0.1:1/ws/gateway/")];
    let o = telepy_env(h, &[&ssh_args[..], &["--via", "web", "--", "echo", "never-here"]].concat(), &dead).await;
    assert!(o.code != 0 && !o.stdout.contains("never-here") && o.stderr.contains("web port can't be reached"), "{}", o.stderr);
    // 預設 auto 不怕網頁 port 壞掉：SSH 的 port 先，什麼都不問。舊的 --fallback 照收、只說一聲用不到了。
    // The default, auto, doesn't mind a dead web port: the SSH port first, nothing asked. The old --fallback is accepted, with a note.
    let o = telepy_env(h, &[&ssh_args[..], &["--fallback", "never", "--", "echo", "auto-ok"]].concat(), &dead).await;
    assert!(o.code == 0 && o.stdout.contains("auto-ok"), "{}", o.stderr);
    assert!(o.stderr.contains("--fallback (TELEPY_SSH_FALLBACK) does nothing now"), "{}", o.stderr);
    // `config fallback` 藏起來了，還跑得動，說它沒了、改用什麼。/ `config fallback` is hidden, still runs, and says what replaced it.
    let o = telepy(h, &["config", "fallback", "always"]).await;
    assert!(o.code == 0 && o.stderr.contains("telepy config fallback is gone"), "{}{}", o.stdout, o.stderr);

    // config install（預設 auto）：寫進 ~/.ssh/config 的區塊（這裡用 --file），系統的 ssh 直接讀——VS Code / VSCodium 的
    // Remote-SSH 就是這樣連的。伺服器那一跳是 `telepy _carrier --prefer ssh`：先 SSH 的 port，不通就不問、改走網頁 port。
    // config install (auto by default): blocks written for ~/.ssh/config (here --file) read by plain ssh, as VS Code's or
    // VSCodium's Remote-SSH does. The server hop is `telepy _carrier --prefer ssh`: the SSH port, else the web port, unasked.
    let vs = h.join("vscode");
    let vs_cfg = vs.join("config");
    // OpenSSH 的 `~` 是帳號的家目錄、不看 $HOME：測試裡把路徑換成這個暫存目錄，再給兩跳都用 alice 的金鑰。
    // OpenSSH's `~` is the account's home, not $HOME: point the paths at this temp dir, alice's key for both hops.
    let patch = |text: &str| {
        let cfg = vs_cfg.to_str().unwrap();
        text.replace("ProxyCommand ssh -W", &format!("ProxyCommand ssh -F {cfg} -W")).replace("~/.ssh/telepy_known_hosts", h.join(".ssh").join("telepy_known_hosts").to_str().unwrap())
            + &format!("Host *\n    IdentityFile {}\n    IdentitiesOnly yes\n    BatchMode yes\n", alice.key.path.display())
    };
    let plain_ssh = |cmd: &'static str| {
        let vs_cfg = vs_cfg.clone();
        async move {
            let out = tokio::process::Command::new("ssh")
                .arg("-F")
                .arg(&vs_cfg)
                .args(["box", cmd])
                .env("HOME", h)
                .env("TELEPY_CONFIG_DIR", h.join("config"))
                // `--via auto` 記得網頁 port 走通過的小檔放這裡，不放系統的暫存目錄。/ `--via auto`'s memory file lands here, not in the system temp dir.
                .env("TMPDIR", h)
                .env_remove("SSH_AUTH_SOCK")
                .stdin(std::process::Stdio::null())
                .output()
                .await
                .expect("run ssh");
            Out { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into() }
        }
    };
    let o = telepy(h, &["config", "install", "box", "--file", vs_cfg.to_str().unwrap()]).await;
    assert!(o.code == 0 && o.stderr.contains("on its SSH port, and through its web port when that doesn't answer"), "config install: {}", o.stderr);
    let text = std::fs::read_to_string(&vs_cfg).unwrap();
    assert!(text.contains(" _carrier --url ws://") && text.contains(" --prefer ssh ") && !text.contains("--fallback"), "{text}");
    assert!(text.contains("# >>> telepy box >>>") && text.contains("ProxyCommand ssh -W %h:%p "), "{text}");
    let patched = patch(&text);
    std::fs::write(&vs_cfg, &patched).unwrap();
    let o = plain_ssh("echo ssh-port-first").await;
    assert!(o.code == 0 && o.stdout.contains("ssh-port-first") && !o.stderr.contains("web port"), "{}", o.stderr);
    assert!(!last_accept().await.contains("over websocket"), "{}", last_accept().await);
    // `doctor` 說裝的是哪一種、現在走 SSH 的 port。/ `doctor` names the install and says the SSH port is in use.
    let o = telepy(h, &["doctor"]).await;
    assert!(o.stdout.contains("the SSH port") && o.stdout.contains("(the web port only when it doesn't answer)"), "doctor: {}", o.stdout);
    let dead_tcp = regex_like_swap(&patched, " --tcp ", " --prefer", "127.0.0.1:1");
    std::fs::write(&vs_cfg, &dead_tcp).unwrap();
    let o = plain_ssh("echo web-port-next").await;
    assert!(o.code == 0 && o.stdout.contains("web-port-next"), "{}", o.stderr);
    assert!(o.stderr.contains("connected through the web port") && o.stderr.contains("127.0.0.1:1"), "says why: {}", o.stderr);
    assert!(last_accept().await.contains("over websocket"), "{}", last_accept().await);
    // 舊版寫的行（網頁 port 先、有 --tcp、沒有 --prefer）：網頁 port 壞了就不問、改走 SSH 的 port。
    // A line older versions wrote (web port first, --tcp, no --prefer): a dead web port now falls back unasked.
    let older = regex_like_swap(&patched, "_carrier --url ", " --tcp", "ws://127.0.0.1:1/ws/gateway/").replace(" --prefer ssh", " --fallback ask");
    std::fs::write(&vs_cfg, &older).unwrap();
    let o = plain_ssh("echo older-line").await;
    assert!(o.code == 0 && o.stdout.contains("older-line") && o.stderr.contains("connecting on the SSH port"), "{}", o.stderr);
    // 手改過的區塊（上面為了測試改了 ProxyCommand）不再證明得了是 Telepy 寫的：再裝一次不碰它、說名字被佔了。
    // A hand-edited block (the ProxyCommand was patched above for the test) no longer proves it is Telepy's: installing
    // again leaves it alone and says the name is taken.
    let o = telepy(h, &["config", "install", "box", "--via", "web", "--file", vs_cfg.to_str().unwrap()]).await;
    assert!(o.code != 0 && o.stderr.contains("every name is already used") && o.stderr.contains("box"), "{}", o.stderr);
    assert_eq!(std::fs::read_to_string(&vs_cfg).unwrap(), older, "left exactly as it was");
    // config install --via web：只走網頁 port（從原本安裝的樣子開始）。/ config install --via web: the web port only
    // (starting from the file as installed).
    std::fs::write(&vs_cfg, &text).unwrap();
    let o = telepy(h, &["config", "install", "box", "--via", "web", "--file", vs_cfg.to_str().unwrap()]).await;
    assert!(o.code == 0 && o.stderr.contains("only through its web port"), "{}", o.stderr);
    let text = std::fs::read_to_string(&vs_cfg).unwrap();
    assert!(text.contains(" _carrier --url ws://") && !text.contains(" --tcp ") && !text.contains("--fallback"), "{text}");
    std::fs::write(&vs_cfg, patch(&text)).unwrap();
    let o = plain_ssh("echo web-config").await;
    assert!(o.code == 0 && o.stdout.contains("web-config"), "{}", o.stderr);
    assert!(last_accept().await.contains("over websocket"), "{}", last_accept().await);

    // 預設（不給 --file）：區塊寫進 ~/.ssh/telepy.d/<伺服器>-<標記>.conf（整份由 telepy 產生），~/.ssh/config 最上面
    // 引它。以前寫進 config 的區塊：沒有終端機可以問就留著、同名的不寫進新檔；--take-over 才換掉。這裡的 HOME 是暫存目錄。
    // The default (no --file): blocks go to ~/.ssh/telepy.d/<server>-<tag>.conf (generated whole by telepy), included
    // at the top of ~/.ssh/config. Blocks written into the config before: with no terminal to ask they stay and their
    // names are left out of the new file; --take-over replaces them. HOME is a temp dir here.
    let dot = h.join(".ssh");
    std::fs::create_dir_all(&dot).unwrap();
    let o = telepy(h, &["config", "install", "box", "--file", dot.join("config").to_str().unwrap()]).await;
    assert_eq!(o.code, 0, "the old layout, into the config itself: {}", o.stderr);
    let mut old = std::fs::read_to_string(dot.join("config")).unwrap();
    old = format!("# mine\nHost work\n    User me\n{old}Host *\n    StrictHostKeyChecking accept-new\n");
    std::fs::write(dot.join("config"), &old).unwrap();
    let o = telepy(h, &["config", "install", "box"]).await;
    assert_eq!(o.code, 0, "config install (default), no terminal: {}", o.stderr);
    assert!(o.stderr.contains("Left out, older Telepy hosts of the same name") && o.stderr.contains(": box.") && o.stderr.contains("--take-over"), "{}", o.stderr);
    let managed_path = || std::fs::read_dir(dot.join("telepy.d")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "conf")).unwrap();
    assert!(!std::fs::read_to_string(managed_path()).unwrap().contains("Host box\n"), "the older block keeps the name");
    assert!(std::fs::read_to_string(dot.join("config")).unwrap().contains("# >>> telepy box >>>"), "kept as it was");
    let o = telepy(h, &["config", "install", "box", "--take-over"]).await;
    assert_eq!(o.code, 0, "--take-over: {}", o.stderr);
    assert!(o.stderr.contains("Replaced 1 older Telepy host in ~/.ssh/config (kept as ~/config/backups/config.bak): box."), "{}", o.stderr);
    assert!(o.stderr.contains("Wrote 1 host to ~/.ssh/telepy.d/") && o.stderr.contains("Connect with: ssh box"), "{}", o.stderr);
    let cfg = std::fs::read_to_string(dot.join("config")).unwrap();
    let managed = std::fs::read_to_string(managed_path()).unwrap();
    assert!(cfg.starts_with(telepy_cli::managed::INCLUDE_DIR_BLOCK) && !cfg.contains("# >>> telepy box >>>") && !cfg.contains("Host telepy-") && cfg.contains("Host work") && cfg.contains("Host *"), "{cfg}");
    assert!(managed.contains("# >>> telepy box >>>") && managed.contains("# telepy-managed v1") && telepy_cli::managed::parse(&managed).unwrap().intact, "{managed}");
    // ssh 的 Include 相對路徑從真正的家目錄找：測試裡換成完整路徑再問 ssh -G；再真的連一次（兩跳都經這個檔）。
    // ssh resolves a relative Include from the real home: point it at the full path before asking ssh -G; then connect
    // for real (both hops through this file).
    let probe = dot.join("config.probe");
    let hop = |text: &str| text.replace("ProxyCommand ssh -W", &format!("ProxyCommand ssh -F {} -W", probe.display())).replace("~/.ssh/telepy_known_hosts", dot.join("telepy_known_hosts").to_str().unwrap());
    std::fs::write(dot.join("managed.probe"), hop(&managed)).unwrap();
    let probe_text = |cfg: &str| {
        format!("{}Host *\n    IdentityFile {}\n    IdentitiesOnly yes\n    BatchMode yes\n", cfg.replace("Include telepy.d/*.conf", &format!("Include {}", dot.join("managed.probe").display())), alice.key.path.display())
    };
    std::fs::write(&probe, probe_text(&cfg)).unwrap();
    let g = tokio::process::Command::new("ssh").arg("-G").arg("-F").arg(&probe).arg("box").output().await.unwrap();
    let g = String::from_utf8_lossy(&g.stdout).to_lowercase();
    assert!(g.lines().any(|l| l == "stricthostkeychecking true"), "Telepy's pinning wins over Host *: {g}");
    let run = tokio::process::Command::new("ssh").arg("-F").arg(&probe).args(["box", "echo managed-file-ok"]).env("HOME", h).env("TELEPY_CONFIG_DIR", h.join("config")).env("TMPDIR", h).env_remove("SSH_AUTH_SOCK").stdin(std::process::Stdio::null()).output().await.unwrap();
    assert!(String::from_utf8_lossy(&run.stdout).contains("managed-file-ok"), "plain ssh through the managed file: {}", String::from_utf8_lossy(&run.stderr));
    // 再跑一次：什麼都不變；update 說是最新的。/ Again: nothing changes; update says it is current.
    let o = telepy(h, &["config", "install", "box"]).await;
    assert!(o.code == 0 && !o.stderr.contains("Added `Include") && !o.stderr.contains("Replaced"), "{}", o.stderr);
    assert_eq!(std::fs::read_to_string(dot.join("config")).unwrap(), cfg);
    assert_eq!(std::fs::read_to_string(managed_path()).unwrap(), managed);
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("is up to date (1 host)."), "{}", o.stderr);
    let o = telepy(h, &["config", "update", "--check"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    // 管理員後來把這個名稱列進「不給通道用的名稱」：通道照舊，但寫進這台電腦的字還有別的意思，每一種回報都說，並說出路
    // （前綴）。檔案一個字都沒變也說；結束碼與 stdout 不變。拿掉之後就不說了。
    // The administrators later list this name among those no tunnel is given: the tunnel goes on, but the word written
    // on this computer means something else, and every kind of report says so, with the way out (a prefix). Said even
    // when the file does not change by a byte; exit codes and stdout stay as they were. Unlisted, nothing is said.
    let listed = "administrators list it as a name that means something else";
    let list = |change: serde_json::Value| lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({ "tunnel_names_refused": change }));
    assert_eq!(list(json!({ "add": ["box"] })).await.status, axum::http::StatusCode::OK);
    for (args, code) in [(&["config", "update"][..], 0), (&["config", "update", "--check"], 0), (&["config", "install", "box"], 0), (&["config", "install", "box", "--print"], 0), (&["config", "install", "box", "--print", "--file", "/nonexistent/own.conf"], 0)] {
        let o = telepy(h, args).await;
        assert_eq!(o.code, code, "{args:?}: {}", o.stderr);
        assert!(o.stderr.contains(&format!("box: this server's {listed}")) && o.stderr.contains("A name prefix for this server") && o.stderr.contains("then run this command again"), "{args:?}: {}", o.stderr);
        assert!(!o.stdout.contains(listed), "{args:?}: only on stderr: {}", o.stdout);
        if args.contains(&"--print") {
            assert!(o.stdout.contains("Host box\n"), "{args:?}: {}", o.stdout);
        }
    }
    assert_eq!(std::fs::read_to_string(managed_path()).unwrap(), managed, "the file itself did not change");
    let o = telepy(h, &["config", "update", "--json"]).await;
    let said: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", o.stdout));
    assert_eq!((o.code, &said["also"], &said["up_to_date"]), (0, &json!({ "box": "listed" }), &json!(true)), "{}", o.stdout);
    assert_eq!(list(json!({ "remove": ["box"] })).await.status, axum::http::StatusCode::OK);
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("is up to date (1 host).") && !o.stderr.contains(listed) && !o.stderr.contains("A name prefix"), "{}", o.stderr);
    let o = telepy(h, &["config", "update", "--json"]).await;
    assert!(o.stdout.contains("\"also\": {}") || o.stdout.contains("\"also\":{}"), "{}", o.stdout);
    // doctor 拿這個檔跟 Telepy 的通道清單比。/ doctor compares this file with Telepy's tunnel list.
    let o = telepy(h, &["doctor"]).await;
    assert!(o.stdout.contains("lists Telepy's tunnels as they are (1)"), "doctor: {}", o.stdout);
    // `--json`：同一份檢查，`ok` 跟結束碼一樣。/ `--json`: the same checks; `ok` agrees with the exit code.
    let j = telepy(h, &["doctor", "--json"]).await;
    let v: Value = serde_json::from_str(&j.stdout).unwrap_or_else(|_| panic!("doctor --json: {} {}", j.stdout, j.stderr));
    assert_eq!((v["ok"].as_bool(), j.code), (Some(o.code == 0), o.code), "{v}");
    assert!(v["checks"].as_array().unwrap().iter().any(|c| c["state"] == "ok" && c["detail"].as_str().unwrap().contains("as they are (1)")), "{v}");
    // `sessions ls` 就是 `sessions`。/ `sessions ls` is `sessions`.
    let (o, same) = (telepy(h, &["sessions", "ls"]).await, telepy(h, &["sessions"]).await);
    assert_eq!((o.code, &o.stdout), (0, &same.stdout), "{}", o.stderr);

    // lan：手動加一台、列出、用標籤刪掉。/ lan: add one by hand, list, remove it by label.
    let o = telepy(h, &["lan", "add", "box", "192.168.50.9", "--label", "nas", "--user", "pi"]).await;
    assert_eq!(o.code, 0, "lan add: {}", o.stderr);
    let o = telepy(h, &["lan", "ls", "box", "--json"]).await;
    let hosts: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("lan ls: {} {}", o.stdout, o.stderr));
    assert_eq!((hosts[0]["address"].as_str(), hosts[0]["label"].as_str(), hosts[0]["username"].as_str()), (Some("192.168.50.9"), Some("nas"), Some("pi")), "{hosts}");
    assert!(telepy(h, &["lan", "ls", "box"]).await.stdout.contains("192.168.50.9"));
    // 列過之後 Tab 補得出裝置後面的主機。/ Once listed, Tab completes the hosts behind the device.
    for (words, want) in [(&["lan", "show", "box", "n"][..], "nas"), (&["lan", "show", "box", "192"], "192.168.50.9"), (&["cp", "box/"], "box/nas:")] {
        let got = tab(h, words).await;
        assert_eq!(got, [want], "{words:?}");
    }
    // 別的 token 看不到存著的登入的名字；拿掉之後又是自己的。/ Another token never sees the stored sign-in's names; without it they are back.
    assert!(!tab_as(h, &["status", "bo"], "tlp_not_a_token").await.contains(&"box".to_string()));
    assert_eq!(tab(h, &["status", "bo"]).await, ["box"]);
    let o = telepy(h, &["lan", "rm", "box", "nas"]).await;
    assert_eq!(o.code, 0, "lan rm: {}", o.stderr);
    assert_eq!(telepy(h, &["lan", "ls", "box", "--json"]).await.stdout.trim(), "[]");

    // api tokens / activity：用 token 讀自己的呼叫紀錄（上面那些 ls / exec / lan 都在裡面）；--all 不是管理員 → 說清楚。
    // api tokens / activity: the token reads its own call log (the ls / exec / lan calls above); --all as a non-admin says why not.
    lab.app.state.api_calls.flush().await;
    let o = telepy(h, &["api", "activity", "--json", "--limit", "500"]).await;
    assert_eq!(o.code, 0, "api activity: {}", o.stderr);
    let rows: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("api activity: {} {}", o.stdout, o.stderr));
    let rows = rows.as_array().unwrap();
    let has = |m: &str, route: &str| rows.iter().any(|c| c["method"] == m && c["route"] == route && c["token"]["name"] == "cli test" && c["user"]["username"] == "alice");
    assert!(has("GET", "/api/reverse/server/dashboard"), "{rows:?}");
    assert!(has("POST", "/api/ai/sessions/{id}/exec"), "{rows:?}");
    assert!(has("POST", "/api/reverse/server/{id}/lan/hosts"), "{rows:?}");
    let ids: Vec<i64> = rows.iter().map(|c| c["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] > w[1]), "newest first: {ids:?}");
    let o = telepy(h, &["api", "activity", "--api-token", "cli test", "--method", "post", "--json"]).await;
    let posts: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("{} {}", o.stdout, o.stderr));
    assert!(!posts.as_array().unwrap().is_empty() && posts.as_array().unwrap().iter().all(|c| c["method"] == "POST"), "{posts}");
    let o = telepy(h, &["api", "activity", "--limit", "3"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.starts_with("TIME") && o.stdout.contains("cli test"), "{}", o.stdout);
    assert_eq!(o.stdout.lines().count(), 4, "header + 3 rows: {}", o.stdout);
    let o = telepy(h, &["api", "activity", "--since", "1h", "--status", "5xx", "--json"]).await;
    assert_eq!((o.code, o.stdout.trim()), (0, "[]"), "{}", o.stderr);
    let o = telepy(h, &["api", "activity", "--all"]).await;
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("Only admins can see other people's API activity"), "{}", o.stderr);
    let o = telepy(h, &["api", "tokens"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.starts_with("NAME") && o.stdout.contains("cli test") && o.stdout.contains("active"), "{}", o.stdout);
    let o = telepy(h, &["api", "tokens", "--json"]).await;
    let toks: Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(toks[0]["calls"]["calls_24h"].as_i64().unwrap() > 0, "{toks}");

    // 一行指令加入（tunnels:manage 包含 tunnels:join）：stdout 只有那一行指令；--json 只有那幾欄；status / cancel 照 id；
    // 取消之後 Telepy 不認得它（404 說成「不認得」，不是失敗）。/ The one-command join (tunnels:manage includes
    // tunnels:join): stdout holds the command alone; --json only its few fields; status / cancel by id; after a cancel
    // Telepy doesn't know it (a 404 is "unknown", not a failure).
    join_on_this_computer(h, &lab).await;
    let o = telepy(h, &["join", "--print", "--via", "web"]).await;
    assert_eq!(o.code, 0, "join --print: {}", o.stderr);
    assert_eq!(o.stdout.lines().count(), 1, "{}", o.stdout);
    let line = o.stdout.trim_end();
    assert!(line.contains("/api/join/install.sh") && line.contains("--token tpj_") && line.contains("| sudo sh") && line.ends_with("--via-web") && !line.contains('\x1b'), "{line}");
    assert!(!o.stderr.contains("tpj_"), "the token never goes to stderr: {}", o.stderr);
    let id = o.stderr.split("Join command ").nth(1).and_then(|r| r.split(':').next()).unwrap().to_string();
    assert!(o.stderr.contains(&format!("telepy join wait {id}")) && o.stderr.contains("expires"), "{}", o.stderr);
    let o = telepy(h, &["join", "status", &id]).await;
    assert!(o.code == 0 && o.stdout.contains("waiting") && o.stdout.contains("the web port only"), "join status: {} {}", o.stdout, o.stderr);
    let o = telepy(h, &["join", "status", &id, "--json"]).await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("join status --json: {} {}", o.stdout, o.stderr));
    assert_eq!((v["id"].as_str(), v["phase"].as_str(), v["transport"].as_str()), (Some(id.as_str()), Some("waiting"), Some("websocket")), "{v}");
    let o = telepy(h, &["join", "cancel", &id]).await;
    assert!(o.code == 0 && o.stderr.contains("Cancelled join command"), "join cancel: {}", o.stderr);
    let o = telepy(h, &["join", "status", &id]).await;
    assert!(o.code == 1 && o.stderr.contains(&format!("Telepy knows no join command '{id}'")), "after a cancel: {} {}", o.code, o.stderr);
    let o = telepy(h, &["join", "cancel", &id]).await;
    assert!(o.code == 1 && o.stderr.contains("Nothing to cancel"), "{}", o.stderr);
    let o = telepy(h, &["join", "--print", "--no-sudo", "--json", "--name", "new-box"]).await;
    assert_eq!(o.code, 0, "join --json: {}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("join --json: {} {}", o.stdout, o.stderr));
    let keys: std::collections::BTreeSet<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["command", "expires_at", "id", "level", "transport", "tunnel"].into_iter().collect(), "{v}");
    assert!(v["command"].as_str().unwrap().contains("| sh -s -- --token tpj_") && v["transport"] == "auto" && v["tunnel"] == "new-box" && v["level"].is_null(), "{v}");
    assert_eq!(telepy(h, &["join", "cancel", v["id"].as_str().unwrap()]).await.code, 0);
    let o = telepy(h, &["join", "--print", "--windows"]).await;
    assert!(o.code == 0 && o.stdout.starts_with("powershell ") && o.stdout.contains("install.ps1"), "{}", o.stdout);
    let wid = o.stderr.split("Join command ").nth(1).and_then(|r| r.split(':').next()).unwrap().to_string();
    assert_eq!(telepy(h, &["join", "cancel", &wid]).await.code, 0);
    let o = telepy(h, &["join", "--print", "--openwrt"]).await;
    assert!(o.code == 0 && o.stdout.starts_with("wget -O- '") && o.stdout.contains("| sh -s -- --token tpj_"), "{} {}", o.stdout, o.stderr);
    let oid = o.stderr.split("Join command ").nth(1).and_then(|r| r.split(':').next()).unwrap().to_string();
    assert_eq!(telepy(h, &["join", "cancel", &oid]).await.code, 0);
    assert_eq!(telepy(h, &["join", "--openwrt"]).await.code, 2, "only with --print");
    // rejoin：自己的通道；只認那一條通道的金鑰。/ rejoin: an own tunnel; only that tunnel's key is accepted.
    let o = telepy(h, &["rejoin", "box", "--print"]).await;
    assert_eq!(o.code, 0, "rejoin: {}", o.stderr);
    assert_eq!(o.stdout.lines().count(), 1, "{}", o.stdout);
    assert!(o.stdout.contains("--token tpj_") && o.stderr.contains("Rejoin command ") && o.stderr.contains("'box'"), "{} {}", o.stdout, o.stderr);
    let rid = o.stderr.split("Rejoin command ").nth(1).and_then(|r| r.split([' ', ':']).next()).unwrap().to_string();
    let o = telepy(h, &["join", "status", &rid]).await;
    assert!(o.code == 0 && o.stdout.contains("rejoin of a tunnel"), "{}", o.stdout);
    assert_eq!(telepy(h, &["join", "cancel", &rid]).await.code, 0);
    let o = telepy(h, &["rejoin", "box@pi", "--print"]).await;
    assert_eq!(o.code, 2, "a tunnel, not an account: {}", o.stderr);
    // tunnels:join 沒給：說要它、怎麼拿到；結束碼 4（403）。/ No tunnels:join: say so and how to get it; exit 4 (403).
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "read only", "scopes": ["tunnels:read"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let read_only = r.json["secret"].as_str().unwrap().to_string();
    let o = telepy(h, &["--token", &read_only, "join", "--print"]).await;
    assert_eq!(o.code, 4, "{}", o.stderr);
    assert!(o.stderr.contains("API token was not given tunnels:join") && o.stderr.contains(&format!("telepy login {base}")) && o.stdout.is_empty(), "{}", o.stderr);

    // telepy rm：刪除要 tunnels:delete（「管理」不含它）；沒有終端機又沒 --yes 就不刪，但會先列出會帶走什麼；--yes 才刪，
    // 回的是伺服器的報告。/ telepy rm: deleting needs tunnels:delete (not part of "manage"); with no terminal and no
    // --yes nothing is deleted, though what goes with the tunnel is listed first; --yes deletes, and the server's
    // report comes back.
    let r = lab.app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "spare", "key": common::device_key("spare"), "reverse_port": common::lab::free_port()})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let spare = r.json["id"].as_i64().unwrap();
    let o = telepy(h, &["--token", &read_only, "rm", "spare", "--yes"]).await;
    assert_eq!(o.code, 4, "{}", o.stderr);
    assert!(o.stderr.contains("API token was not given tunnels:delete") && o.stdout.is_empty(), "{}", o.stderr);
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "deleter", "scopes": ["tunnels:read", "tunnels:delete"], "confirm": ["tunnels:delete"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let deleter = r.json["secret"].as_str().unwrap().to_string();
    let o = telepy(h, &["--token", &deleter, "rm", "spare@pi"]).await;
    assert_eq!(o.code, 2, "a tunnel, not an account: {}", o.stderr);
    let o = telepy(h, &["--token", &deleter, "rm", "spare"]).await;
    assert!(o.code != 0 && o.stderr.contains("Deleting spare takes with it") && o.stderr.contains("offline, so nothing can be cleaned there") && o.stderr.contains("No terminal to ask in"), "{} {}", o.code, o.stderr);
    assert!(telepy_server::db::tunnels::by_id(&lab.app.state.db, spare).await.unwrap().is_some(), "nobody typed its name, so it is still there");
    let o = telepy(h, &["--token", &deleter, "rm", "spare", "--yes", "--json"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let report: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", o.stdout));
    assert!(report["deleted"] == true && report["steps"].is_array(), "{report}");
    assert!(telepy_server::db::tunnels::by_id(&lab.app.state.db, spare).await.unwrap().is_none());
    let o = telepy(h, &["--token", &deleter, "rm", "spare", "--yes"]).await;
    assert!(o.code != 0 && o.stderr.contains("No tunnel called 'spare'"), "{}", o.stderr);

    // doctor 通過；撤銷 token 之後一切都失效。/ doctor passes; after a revoke everything fails.
    let o = telepy(h, &["doctor"]).await;
    assert!(o.stdout.contains("✓ sign-in: alice"), "{}", o.stdout);
    let r = lab.app.delete(&format!("/api/auth/tokens/{token_id}"), Some(&alice.token)).await;
    assert_eq!(r.status.as_u16(), 204);
    let o = telepy(h, &["ls"]).await;
    assert_eq!(o.code, 3, "a refused sign-in (401) exits 3");
    assert!(o.stderr.contains("HTTP 401"), "{}", o.stderr);
    let o = telepy(h, &["logout"]).await;
    assert_eq!(o.code, 0);
    assert!(!h.join("config").join("completion.json").exists(), "signing out forgets the names");
    assert!(!h.join("config").join("credentials.json").exists() || !std::fs::read_to_string(h.join("config").join("credentials.json")).unwrap().contains("tpt_"));
}

/// Unix 秒 → `YYYY-MM-DD`（UTC）。/ Unix seconds → a UTC date.
/// 金鑰不對時 `telepy ssh` 說清楚是哪一關：這台電腦沒有金鑰 → Telepy 不認得它 → `keys add`（網頁那邊按下去）→
/// 不在裝置的清單上 → `keys check --yes` 放上去、等 Telepy 裝好 → 連得進去 → 有人在裝置上把它拿掉 → `keys check --yes` 說得出來，
/// 等 Telepy 放回去。HOME 是暫存目錄，金鑰都是現做的。
/// When the key is wrong, `telepy ssh` says which hop: no key on this computer → Telepy doesn't know it → `keys add`
/// (confirmed on the web side) → not on the device's list → `keys check --yes` puts it there and waits → it gets in →
/// somebody takes it out on the device → `keys check --yes` says so and waits for Telepy to put it back.
/// 一次對很多台下指令：每人同時能開的 session 有上限（預設 3），超過的目標要排隊等前面的跑完，而不是直接失敗。
/// One command on many devices: a person may hold only so many sessions at once (3 by default); the targets beyond
/// that wait for a free slot instead of failing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exec_on_more_devices_than_the_session_limit_runs_them_all() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("fleet", &[("pi", &[&lab.service, &alice.key])], MachineOpts { shell: true, ..Default::default() }).await;
    let (mut names, mut ids) = (Vec::new(), Vec::new());
    for i in 1..=7 {
        let name = format!("node-{i}");
        let dev = lab.device(&alice, &name, &m).await;
        lab.username(&alice, &dev, "pi").await;
        let r = lab.app.put(&format!("/api/reverse/server/{}/labels", dev.tunnel_id), Some(&alice.token), json!({"labels": ["fleet"]})).await;
        assert!(r.status.is_success(), "{}", r.text);
        names.push(name);
        ids.push(dev.tunnel_id);
    }
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "fleet", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    let o = telepy(h, &["exec", "--label", "fleet", "--", "sleep 0.3; echo ran"]).await;
    assert_eq!(o.code, 0, "stdout: {}\nstderr: {}", o.stdout, o.stderr);
    for name in &names {
        assert!(o.stdout.lines().any(|l| l.starts_with(name.as_str()) && l.ends_with("ran")), "{name} ran: {}\n{}", o.stdout, o.stderr);
    }
    assert!(o.stderr.contains("7 ok, 0 failed"), "{}", o.stderr);
    assert!(lab.app.get("/api/ai/sessions", Some(&secret)).await.json.as_array().unwrap().is_empty(), "every session was closed");

    // Ctrl+C：三台在跑、四台在等，開著的 session 全部關掉，名額馬上空出來。
    // Ctrl+C with three running and four waiting: every open session is closed, and the slots are free at once.
    #[cfg(unix)]
    {
        let mut c = tokio::process::Command::from(telepy_command(h, &["exec", "--label", "fleet", "--", "sleep 30"], &[]));
        let child = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while lab.app.get("/api/ai/sessions", Some(&secret)).await.json.as_array().map_or(0, Vec::len) < 3 {
            assert!(std::time::Instant::now() < end, "three sessions never opened");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        unsafe { libc::kill(child.id().unwrap() as i32, libc::SIGINT) };
        let o = tokio::time::timeout(std::time::Duration::from_secs(15), child.wait_with_output()).await.expect("it ends soon").unwrap();
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(std::os::unix::process::ExitStatusExt::signal(&o.status) == Some(libc::SIGINT) && said.contains("may still finish on its device"), "{:?} {said}", o.status);
        assert!(lab.app.get("/api/ai/sessions", Some(&secret)).await.json.as_array().unwrap().is_empty(), "every session was closed");
    }

    // 名額被別的程式佔滿（不是這次指令自己的）：等不到，就照實說，而且說得出佔了幾個。
    // Every slot is held by something else (not this command): nothing to wait for, so it says so, with the real count.
    let mut held = Vec::new();
    for id in &ids[..3] {
        let r = lab.app.post("/api/ai/sessions", Some(&secret), json!({"tunnel_id": id})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        held.push(r.json["id"].as_str().unwrap().to_string());
    }
    let o = telepy(h, &["exec", "node-4", "node-5", "--", "echo", "ran"]).await;
    assert_eq!(o.code, 1, "{} {}", o.stdout, o.stderr);
    assert!(o.stderr.contains("You already have 3 open AI session(s); the limit is 3"), "{}", o.stderr);
    let r = lab.app.post("/api/ai/sessions", Some(&secret), json!({"tunnel_id": ids[3]})).await;
    assert_eq!((r.status.as_u16(), r.json["code"].as_str()), (400, Some("session_limit")), "{}", r.text);
}

/// 裝置從檔案以外的地方認得這把金鑰（像 `AuthorizedKeysCommand`：這裡是 lab 的 sshd 直接記得它）。Telepy 讀得到的只有檔案，說「不在」；`telepy ssh`
/// 照樣讓 ssh 試，就進去了。
/// A device that knows the key from somewhere else than a file (as with `AuthorizedKeysCommand`; here the lab's sshd simply remembers it). All Telepy can
/// read is the file, so it says "not there"; `telepy ssh` lets ssh try all the same, and it gets in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_takes_keys_from_elsewhere_lets_ssh_in() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let carol = lab.user("carol").await;
    // 她的金鑰只有 sshd 自己記得；檔案裡是 Telepy 登入用的那一把。/ Her key is known to the sshd alone; the file holds the one Telepy signs in with.
    let m = lab.machine_with("box", &[("pi", &[&carol.key])], MachineOpts { shell: true, ..Default::default() }).await;
    m.account_home("pi");
    let dev = lab.device(&carol, "box", &m).await;
    lab.username(&carol, &dev, "pi").await;
    lab.trust_tunnel_key(&dev, "pi").await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let r = lab.app.post("/api/auth/tokens", Some(&carol.token), json!({"name": "laptop cli", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": "2099-01-01T00:00:00Z"})).await;
    let secret = r.json["secret"].as_str().unwrap_or_else(|| panic!("{}", r.text)).to_string();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id), Some(&carol.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    // 這台電腦自己的金鑰：`keys check` 看的就是它。/ This computer's own key, the one `keys check` goes by.
    let key_file = h.join(".ssh").join("id_ed25519");
    std::fs::create_dir_all(key_file.parent().unwrap()).unwrap();
    std::fs::copy(&carol.key.path, &key_file).unwrap();
    std::fs::write(key_file.with_extension("pub"), format!("{}\n", carol.key.public)).unwrap();
    let o = telepy(h, &["ssh", "box@pi", "-i", key_file.to_str().unwrap(), "--via", "ssh", "--ssh-opt", "-o BatchMode=yes", "--", "echo", "let-in"]).await;
    assert!(o.code == 0 && o.stdout.contains("let-in") && o.stderr.contains("isn't in pi's authorized_keys on box"), "{}\n{}", o.stdout, o.stderr);
    // `keys check` 不連線：說的還是檔案裡沒有。/ `keys check` doesn't connect: it still says that the file hasn't got it.
    let o = telepy(h, &["keys", "check", "box@pi"]).await;
    assert!(o.code == 1 && o.stdout.contains("knows your key") && o.stdout.contains("your key isn't in authorized_keys"), "{} {}\n{}", o.code, o.stdout, o.stderr);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ssh_explains_and_fixes_a_missing_key() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    // 正式環境的同步迴圈（lab 沒有起）：放上清單之後才會裝上去。/ The production sync loop (the lab doesn't run it).
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let carol = lab.user("carol").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    m.account_home("pi");
    let dev = lab.device(&carol, "box", &m).await;
    lab.username(&carol, &dev, "pi").await;
    lab.trust_tunnel_key(&dev, "pi").await;
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&carol.token), json!({"name": "laptop cli", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);
    // OpenSSH 展開 `~` 用的是帳號的家目錄、不是 $HOME：測試的 HOME 是暫存目錄，所以金鑰檔明寫（還不存在也行）。
    // OpenSSH expands `~` from the account's home, not $HOME, and this test's HOME is a temp dir: name the key file (it may not exist yet).
    let key_file = h.join(".ssh").join("id_ed25519");
    let key_arg = key_file.to_str().unwrap().to_string();
    let ssh = ["ssh", "box@pi", "-i", key_arg.as_str(), "--via", "ssh", "--ssh-opt", "-o BatchMode=yes", "--", "echo", "in-$USER"];

    // 1) 這台電腦沒有金鑰：說清楚，不交給 OpenSSH。/ No key on this computer: explained, OpenSSH never runs.
    let o = telepy(h, &ssh).await;
    assert_eq!(o.code, 1, "{}", o.stderr);
    assert!(o.stderr.contains("This computer has no SSH key") && o.stderr.contains("telepy keys add"), "{}", o.stderr);
    assert!(!o.stderr.contains("Permission denied") && !o.stderr.contains("telepy: "), "only Telepy's explanation: {}", o.stderr);

    // 2) 有一把，但 Telepy 不認得：指紋與修法。/ A key Telepy doesn't know: its fingerprint and the fix.
    std::fs::create_dir_all(key_file.parent().unwrap()).unwrap();
    let st = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "carol@laptop", "-f"]).arg(&key_file).status().unwrap();
    assert!(st.success());
    let public = std::fs::read_to_string(h.join(".ssh").join("id_ed25519.pub")).unwrap().trim().to_string();
    let fp = telepy_cli::keys::fingerprint(&public).unwrap();
    let o = telepy(h, &ssh).await;
    assert_eq!(o.code, 1, "{}", o.stderr);
    assert!(o.stderr.contains("Telepy doesn't know any SSH key this computer offers") && o.stderr.contains(&fp), "{}", o.stderr);
    // 這次連線用 `-i` 指定了金鑰，說的就是登記那一把。/ This connection named its key with `-i`, so that one is to be registered.
    assert!(o.stderr.contains("belongs to another computer") && o.stderr.contains(&format!("Fix: telepy keys add {key_arg}   (adds ~/.ssh/id_ed25519.pub")), "{}", o.stderr);
    let o = telepy(h, &["keys"]).await;
    assert!(o.stdout.contains("carol-laptop") && o.stdout.contains("None of these is on this computer"), "{}", o.stdout);
    let o = telepy(h, &["doctor"]).await;
    assert!(o.stdout.contains("ssh key: none of this computer's keys is in Telepy"), "{}", o.stdout);

    // 3) `keys add`：印出網頁的網址（公鑰已填好）與指紋，等網頁那邊加好（這裡用 API 代替按下去）。
    // `keys add` prints the web address (key filled in) and the fingerprint, then waits for the web side (the API here).
    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["keys", "add"])
        .env("HOME", h)
        .env("USERPROFILE", h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_SSH_DIR", h.join("ssh"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_BROWSER", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let r = lab.app.post("/api/reverse/user/keys", Some(&carol.token), json!({"host_friendly_name": "carol-mac", "key": public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let out = tokio::time::timeout(std::time::Duration::from_secs(30), child.wait_with_output()).await.expect("keys add finishes").unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("/tunnels/keys?add=ssh-ed25519%20") && err.contains("&from=cli") && err.contains(&fp), "{err}");
    assert!(err.contains("Added \"carol-mac\" to Telepy."), "{err}");
    let o = telepy(h, &["keys", "add"]).await;
    assert!(o.code == 0 && o.stderr.contains("is already in Telepy as \"carol-mac\""), "{}", o.stderr);

    // 4) Telepy 認得了，但裝置的清單上沒有、那個帳號的檔案裡也沒有（先同步一次，讓 Telepy 讀過檔）。沒有終端機可問 → 說明，然後照樣讓 ssh 試：
    // 裝置還是可能從別的地方認得它（見 `a_device_that_takes_keys_from_elsewhere_lets_ssh_in`）。這一台不認得，所以說明的後面是 OpenSSH 的拒絕。
    // Telepy knows it, but neither the device's list nor the account's file has it (synced first, so the file was read). No terminal to ask →
    // explained, and ssh gets its try all the same: the device may know the key from elsewhere (`a_device_that_takes_keys_from_elsewhere_lets_ssh_in`).
    // This one doesn't, so OpenSSH's refusal comes after the explanation.
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id), Some(&carol.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &ssh).await;
    let (why, refused) = (o.stderr.find("Your key \"carol-mac\""), o.stderr.find("Permission denied"));
    assert!(o.code == 255 && why.is_some() && why < refused, "{}", o.stderr);
    assert!(o.stderr.contains("isn't in pi's authorized_keys on box") && o.stderr.contains(&format!("Fix: telepy keys add {key_arg} --device box@pi ")), "{}", o.stderr);

    // 這次的登入不能改金鑰清單，又沒有終端機（腳本）：沒有人會去網頁勾，馬上以 4 結束、說缺了什麼，不開網頁等。裝置在線或離線都一樣。
    // The sign-in can't change key lists and there is no terminal (a script): nobody will tick it in the web, so it ends with 4 at once and says what is missing, instead of opening a page and waiting. The same with the device on line or not.
    let r = lab.app.post("/api/auth/tokens", Some(&carol.token), json!({"name": "reads only", "scopes": ["tunnels:read"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let reads = r.json["secret"].as_str().unwrap().to_string();
    let refused = async |what: &str, args: &[&str]| {
        let o = tokio::time::timeout(std::time::Duration::from_secs(20), telepy(h, args)).await.unwrap_or_else(|_| panic!("keys {what}: it waits for somebody"));
        assert!(o.code == 4 && o.stderr.contains("ssh:exec") && !o.stderr.contains("in the browser") && !o.stderr.contains("Waiting"), "keys {what}: {} {}\n{}", o.code, o.stdout, o.stderr);
    };
    refused("check", &["--token", &reads, "keys", "check", "box@pi", "--yes"]).await;
    refused("add", &["--token", &reads, "keys", "add", &key_arg, "--device", "box@pi"]).await;

    // 5) `keys check --yes`：一關一關列出，放上清單（只到 pi），等裝好。/ Hop by hop, placed (pi only), installed.
    let o = telepy(h, &["keys", "check", "box@pi", "--yes"]).await;
    assert_eq!(o.code, 0, "{}\n{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("knows your key \"carol-mac\"") && o.stdout.contains("your key is installed"), "{}", o.stdout);
    assert!(o.stderr.contains("\"carol-mac\" is installed on box for pi."), "{}", o.stderr);
    assert!(m.authorized_keys("pi").contains(public.split_whitespace().nth(1).unwrap()));

    // 6) 連得進去；檢查沒話說。/ It gets in, and the check has nothing to say.
    let o = telepy(h, &ssh).await;
    assert!(o.code == 0 && o.stdout.contains("in-pi"), "{}\n{}", o.stdout, o.stderr);
    assert!(!o.stderr.contains("✗") && !o.stderr.contains("Telepy hasn't"), "{}", o.stderr);
    let o = telepy(h, &["keys", "check", "box@pi", "--json"]).await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("{} {}", o.stdout, o.stderr));
    assert_eq!((v["check"]["ready"].as_bool(), v["offered"][0]["fingerprint"].as_str()), (Some(true), Some(fp.as_str())), "{v}");
    let o = telepy(h, &["doctor"]).await;
    assert!(o.stdout.contains("ssh key: \"carol-mac\""), "{}", o.stdout);
    // --no-check：不問 Telepy（伺服器太舊時的樣子）。/ --no-check skips it (what an older server looks like).
    let o = telepy(h, &[&ssh[..2], &["--no-check"], &ssh[2..]].concat()).await;
    assert!(o.code == 0 && o.stdout.contains("in-pi"), "{}", o.stderr);

    // 7) 有人在裝置上把那一行拿掉：ssh 被拒絕。`keys check` 現在去看，說它不在了，等 Telepy 放回去，又連得進去。
    // Somebody takes the line out on the device: ssh is refused. `keys check` looks now, says it isn't there, waits for Telepy to put it
    // back, and it gets in again.
    let body = public.split_whitespace().nth(1).unwrap();
    let without: String = m.authorized_keys("pi").lines().filter(|l| !l.contains(body)).map(|l| format!("{l}\n")).collect();
    std::fs::write(m.account_home("pi").join(".ssh").join("authorized_keys"), without).unwrap();
    let o = telepy(h, &ssh).await;
    assert!(o.code == 255 && o.stderr.contains("Permission denied"), "{}\n{}", o.stdout, o.stderr);
    let o = telepy(h, &["keys", "check", "box@pi", "--yes"]).await;
    let (gone, back) = (o.stdout.find("on the key list, not installed yet"), o.stdout.find("your key is installed"));
    assert!(o.code == 0 && gone.is_some() && gone < back, "{}\n{}", o.stdout, o.stderr);
    assert!(m.authorized_keys("pi").contains(body));
    let o = telepy(h, &ssh).await;
    assert!(o.code == 0 && o.stdout.contains("in-pi"), "{}\n{}", o.stdout, o.stderr);

    // 8) `keys add <檔案> --device`：放上裝置、也檢查的，就是說的那一把。這台電腦只有它的公鑰（手機的金鑰），而 ssh 會送的那一把早就在
    // 裝置上了：那一把進得去，不表示這一把放好了。
    // `keys add <file> --device`: the key it was given is the one put on the device, and the one checked. Only its public half is on
    // this computer (a phone's key), and the key ssh offers is on the device already: that one getting in says nothing about this one.
    let phone = h.join("phone");
    let st = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "carol@phone", "-f"]).arg(&phone).status().unwrap();
    assert!(st.success());
    std::fs::remove_file(&phone).unwrap();
    let phone = phone.with_extension("pub");
    let public = std::fs::read_to_string(&phone).unwrap().trim().to_string();
    let r = lab.app.post("/api/reverse/user/keys", Some(&carol.token), json!({"host_friendly_name": "phone", "key": public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["keys", "add", phone.to_str().unwrap(), "--device", "box@pi"]).await;
    assert!(m.authorized_keys("pi").contains(public.split_whitespace().nth(1).unwrap()), "{}\n{}", o.stdout, o.stderr);
    assert!(o.code == 0 && o.stderr.contains("\"phone\" is installed on box for pi."), "{}\n{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("knows your key \"phone\"") && o.stdout.contains("your key is installed"), "{}", o.stdout);
    // 不說是這台電腦會送的：它沒有那把的私鑰。/ Not said to be a key this computer offers: it has no private half of it.
    assert!(o.stdout.contains("~/phone.pub") && !o.stdout.contains("offers") && !o.stdout.contains("id_ed25519"), "{}", o.stdout);

    // 9) 裝置離線：先放上清單，指令就算做完了。裝置回來之後 Telepy 自己把它裝上去，沒有人再打什麼。
    // With the device offline it goes on the list, and that is the command done. Once the device is back Telepy installs it by itself, with nobody typing anything.
    let tablet = h.join("tablet.pub");
    let public = lab.keygen("tablet").public;
    std::fs::write(&tablet, &public).unwrap();
    let r = lab.app.post("/api/reverse/user/keys", Some(&carol.token), json!({"host_friendly_name": "tablet", "key": public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let add = ["keys", "add", tablet.to_str().unwrap(), "--device", "box@pi"];
    lab.disconnect_device(&dev).await;
    refused("add, with the device offline", &[&["--token", &reads], &add[..]].concat()).await;
    let o = telepy(h, &add).await;
    let body = public.split_whitespace().nth(1).unwrap();
    assert!(o.code == 0 && o.stderr.contains("On the list; box is offline, so Telepy installs it once the device is back."), "{} {}\n{}", o.code, o.stdout, o.stderr);
    assert!(!o.stderr.contains("Run this again") && !o.stderr.contains("Fix:") && !o.stderr.contains("--no-check"), "{}", o.stderr);
    assert!(!m.authorized_keys("pi").contains(body), "nothing reached the device while it was away");
    lab.reconnect_device(&dev).await;
    common::wait::until("the key of a device that was away", std::time::Duration::from_secs(60), || m.authorized_keys("pi").contains(body)).await;
    let o = telepy(h, &add).await;
    assert!(o.code == 0 && o.stdout.contains("your key is installed"), "{}\n{}", o.stdout, o.stderr);
}

/// 沒有金鑰的電腦在終端機上 `telepy ssh`，對真的 Telepy 與真的裝置：答一次好，ssh-keygen 做一把，網頁那邊加好（這裡用 API
/// 代替按下去），它就自己把金鑰放上裝置的那個帳號、等 Telepy 裝好、連進去。沒有第二個問題，也不必再跑一次。
/// `telepy ssh` on a terminal from a computer without a key, against the real Telepy and a real device: one yes,
/// ssh-keygen makes a key, the web adds it (the API here, in place of the click), and telepy puts it on the device for
/// that account, waits for Telepy to install it and gets in. No second question, and nothing to run again.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_key_goes_all_the_way_in_after_one_yes() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let carol = lab.user("carol").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    m.account_home("pi");
    let dev = lab.device(&carol, "box", &m).await;
    lab.username(&carol, &dev, "pi").await;
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&carol.token), json!({"name": "laptop cli", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", r.json["secret"].as_str().unwrap()]).await.code, 0);
    // OpenSSH 展開 `~` 用的是帳號的家目錄、不是 $HOME，所以金鑰檔明寫：就是 ssh-keygen 等一下會做出來的那一個。
    // OpenSSH expands `~` from the account's home, not $HOME, so the key file is named: the very one ssh-keygen is about to make.
    let key_file = h.join(".ssh").join("id_ed25519");
    let args = ["ssh", "box@pi", "-i", key_file.to_str().unwrap(), "--via", "ssh", "--ssh-opt", "-o BatchMode=yes", "--", "echo", "in-$USER"];
    let command = telepy_command(h, &args, &[("TERM", "xterm-256color"), ("TELEPY_NO_BROWSER", "1")]);
    let mut screen = rig::Terminal::open(rig::around(&command), rig::window(100, 24));
    let question = tokio::task::block_in_place(|| {
        screen.wait_for("[Y/n]");
        let question = rig::strip(&screen.text());
        screen.press("\r");
        for asks in ["passphrase", "same passphrase"] {
            screen.wait_for(asks);
            screen.press("\r");
        }
        screen.wait_for("Waiting for you to add it");
        question
    });
    assert!(question.contains("This computer has no SSH key") && question.contains("add it to Telepy and put it on box for pi now?"), "{question}");
    let public = std::fs::read_to_string(key_file.with_extension("pub")).unwrap().trim().to_string();
    let r = lab.app.post("/api/reverse/user/keys", Some(&carol.token), json!({"host_friendly_name": "carol-mac", "key": public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let (code, output) = tokio::task::block_in_place(|| screen.end());
    let said = rig::strip(&output);
    assert_eq!((code, said.matches("[Y/n]").count()), (0, 1), "one question, then in: {said}");
    assert!(said.contains("Added \"carol-mac\" to Telepy.") && said.contains("\"carol-mac\" is installed on box for pi.") && said.contains("in-pi"), "{said}");
    assert!(!said.contains("isn't in pi's authorized_keys") && !said.contains("Telepy hasn't put your key"), "what comes next is not a second refusal: {said}");
    assert!(m.authorized_keys("pi").contains(public.split_whitespace().nth(1).unwrap()), "the key is in pi's authorized_keys");
}

/// `telepy ssh <通道>/<主機>`：系統的 ssh 經裝置到它後面的一台機器。那台機器只有裝置到得了（裝置上的一個 port 別名），
/// 所以連得上就是真的經過了裝置。登入它用的是你自己給的金鑰：給 Telepy 那幾跳的 `-i` 不會被帶過去。
/// `telepy ssh <tunnel>/<host>`: the system's ssh through the device to a machine behind it. Only the device reaches that
/// machine (a port alias on the device), so getting in means the device really was the way. Signing in to it takes the
/// key you give for it: the `-i` of the hops to Telepy is not carried along.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ssh_reaches_a_host_behind_the_device() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, nas_owner) = (lab.user("alice").await, lab.user("bob").await);
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", r.json["secret"].as_str().unwrap()]).await.code, 0);
    // 裝置後面的機器：`admin` 只認另一把金鑰，`open` 認 alice 的（用來看 `-i` 有沒有被帶過去）。
    // The machine behind the device: `admin` takes another key only, `open` takes alice's (to see whether `-i` leaks).
    let nas = lab.machine_with("nas", &[("admin", &[&nas_owner.key]), ("open", &[&alice.key]), ("Alice Smith #1", &[&nas_owner.key])], MachineOpts { shell: true, ..Default::default() }).await;
    // 2222 這個 port 只在裝置上通到那台機器；這台電腦上沒有人在聽。/ Port 2222 leads to it on the device only; nothing listens there on this computer.
    let lan_port = 2222;
    assert!(std::net::TcpStream::connect(("127.0.0.1", lan_port)).is_err(), "port {lan_port} must be free on this computer for the test to mean anything");
    let with_jump = MachineOpts { shell: true, allow_jump: true, port_alias: Some((lan_port, nas.port)), ..Default::default() };
    let m = lab.machine_with("box", &[("pi", &[&lab.service, &alice.key]), ("team/user", &[&lab.service, &alice.key])], with_jump).await;
    let closed = lab.machine_with("closed", &[("pi", &[&lab.service, &alice.key])], MachineOpts { shell: true, ..Default::default() }).await;
    // 一台叫 none 的裝置：`ssh -J none` 是「不要跳板」，那樣會直接連這台電腦所在的網路。
    // A device called none: `ssh -J none` means "no jump", which would go straight to the network this computer is on.
    let mut devices = Vec::new();
    for (name, machine) in [("box", &m), ("none", &m), ("closed", &closed)] {
        let dev = lab.device(&alice, name, machine).await;
        lab.username(&alice, &dev, "pi").await;
        let o = telepy(h, &["exec", name, "--", "true"]).await;
        assert_eq!(o.code, 0, "{name}: {}", o.stderr);
        devices.push(dev);
    }
    let (key, nas_key) = (alice.key.path.to_str().unwrap().to_string(), format!("-i {}", nas_owner.key.path.display()));
    let lan = |target: &'static str, login_key: bool, command: &'static str| {
        let (key, nas_key) = (key.clone(), nas_key.clone());
        async move {
            let mut args = vec!["ssh", target, "-i", key.as_str(), "--ssh-opt", "-o BatchMode=yes", "--ssh-opt", "-o StrictHostKeyChecking=accept-new", "--ssh-opt", "-o IdentitiesOnly=yes", "--ssh-opt", "-o IdentityAgent=none"];
            if login_key {
                args.extend(["--ssh-opt", nas_key.as_str()]);
            }
            args.extend(["--", command]);
            telepy(h, &args).await
        }
    };
    let logins_as = |user: &str| nas.logins().iter().filter(|l| l.user == user).count();

    let o = lan("box@pi/admin@127.0.0.1:2222", true, "echo behind-the-device").await;
    assert!(o.code == 0 && o.stdout.contains("behind-the-device"), "{} {} {}", o.code, o.stdout, o.stderr);
    assert_eq!(logins_as("admin"), 1, "it ran on the machine behind the device");
    // 那台機器的主機金鑰記在 telepy 自己、照通道分開的檔裡，不進 ~/.ssh/known_hosts。
    // Its host key is kept in telepy's own file for this tunnel, never in ~/.ssh/known_hosts.
    let kept: Vec<std::path::PathBuf> = std::fs::read_dir(h.join("ssh").join("lan")).unwrap().flatten().flat_map(|server| std::fs::read_dir(server.path()).unwrap().flatten().map(|f| f.path())).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let lan_known = kept[0].clone();
    assert!(lan_known.file_name().unwrap().to_string_lossy().ends_with(".known_hosts") && std::fs::read_to_string(&lan_known).unwrap().contains("[127.0.0.1]:2222"), "{}", lan_known.display());
    assert!(!h.join(".ssh").join("known_hosts").exists(), "nothing went to ~/.ssh/known_hosts");
    // `--ssh-opt` 加得了選項，改不了去哪裡、哪個 port、誰登入、怎麼過去：這幾個寫了也還是到同一台、同一個人。
    // `--ssh-opt` can add options and cannot change where to, which port, who signs in or the way there: with these
    // written it is still the same machine and the same login.
    for reroute in ["-p 9", "-l open", "-o HostName=127.0.0.2", "-o Port=9", "-o User=open", "-o ProxyCommand=none", "-o ProxyJump=none", "-F /dev/null", "-S /nowhere/socket"] {
        let before = logins_as("admin");
        let o = telepy(h, &["ssh", "box@pi/admin@127.0.0.1:2222", "-i", key.as_str(), "--ssh-opt", "-o BatchMode=yes", "--ssh-opt", "-o IdentitiesOnly=yes", "--ssh-opt", "-o IdentityAgent=none", "--ssh-opt", nas_key.as_str(), "--ssh-opt", reroute, "--", "echo still-there"]).await;
        assert!(o.code == 0 && o.stdout.contains("still-there") && logins_as("admin") == before + 1 && logins_as("open") == 0, "{reroute}: {} {} {}", o.code, o.stdout, o.stderr);
    }
    // 登入帳號原樣交給 ssh：有空白、有 `#` 的也是那一個帳號。/ The login reaches ssh as it is: one with a blank and a `#` is that very account.
    let o = lan("box@pi/Alice Smith #1@127.0.0.1:2222", true, "echo as-alice").await;
    assert!(o.code == 0 && o.stdout.contains("as-alice") && logins_as("Alice Smith #1") == 1, "{} {} {}", o.code, o.stdout, o.stderr);
    // 遠端指令的結束狀態照樣回來。/ The remote command's exit status comes back as it is.
    assert_eq!(lan("box@pi/admin@127.0.0.1:2222", true, "exit 7").await.code, 7);
    // 給 Telepy 那幾跳的 `-i` 不會拿去試最後那台：`open` 認得 alice 的金鑰，沒給它的金鑰還是進不去。
    // The `-i` of the hops to Telepy is not tried on the last machine: `open` knows alice's key, and without a key
    // given for it there is still no way in.
    let o = lan("box@pi/open@127.0.0.1:2222", false, "echo leaked").await;
    assert!(o.code == 255 && !o.stdout.contains("leaked") && logins_as("open") == 0, "{} {} {}", o.code, o.stdout, o.stderr);
    // 叫 none 的裝置一樣是跳板。/ A device called none is the jump all the same.
    let o = lan("none@pi/admin@127.0.0.1:2222", true, "echo through-none").await;
    assert!(o.code == 0 && o.stdout.contains("through-none"), "{} {} {}", o.code, o.stdout, o.stderr);
    // 裝置不讓人轉送：連不上，而且不會改成直接連。/ A device that forwards for nobody: no connection, and never a direct one instead.
    let before = logins_as("admin");
    let o = lan("closed@pi/admin@127.0.0.1:2222", true, "echo direct").await;
    assert!(o.code == 255 && !o.stdout.contains("direct") && logins_as("admin") == before, "{} {} {}", o.code, o.stdout, o.stderr);
    // 那台機器的金鑰變了：拒絕，不是悄悄換掉。/ Its host key changed: refused, not quietly replaced.
    std::fs::write(&lan_known, "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJm2x0Zs1YkVQmXz8l1s1V3v2w0Zs1YkVQmXz8l1s1V3\n").unwrap();
    let o = lan("box@pi/admin@127.0.0.1:2222", true, "echo trusted-anyway").await;
    assert!(o.code == 255 && !o.stdout.contains("trusted-anyway"), "{} {} {}", o.code, o.stdout, o.stderr);

    // 寫得不對、不認得的名稱、沒有終端機卻要選：都在連線之前說，不亂連。
    // A wrong form, a name nobody knows, a pick without a terminal: said before anything connects, with no stray connection.
    for (target, said) in [("box/admin@", "the host after the @ is missing"), ("box/nosuch", "No host called 'nosuch' behind box"), ("box/42", "No host with the id 42"), ("box/", "Name the host after the /"), ("box@pi/", "telepy lan ls box lists them")] {
        let o = telepy(h, &["ssh", target, "-i", key.as_str(), "--", "true"]).await;
        assert!(o.code != 0 && o.stderr.contains(said), "{target}: {} {}", o.code, o.stderr);
    }
    // 清單裡的主機：用標籤叫它，登入與 port 用存的。/ A host of the list: called by its label, with the saved login and port.
    let boxed = lab.app.get("/api/reverse/server/keys", Some(&alice.token)).await;
    let box_id = boxed.json.as_array().unwrap().iter().find(|t| t["host_friendly_name"] == "box").unwrap()["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/server/{box_id}/lan/hosts"), Some(&alice.token), json!({"address": "127.0.0.1", "label": "nas", "username": "admin", "ssh_port": 2222})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    std::fs::remove_file(&lan_known).unwrap();
    let o = lan("box@pi/nas", true, "echo by-its-label").await;
    assert!(o.code == 0 && o.stdout.contains("by-its-label"), "{} {} {}", o.code, o.stdout, o.stderr);
    // Tab：斜線後面列出主機，寫法就是指令收的（沒有 cp 的冒號）。/ Tab: the hosts after the slash, written as the command takes them (without cp's colon).
    assert_eq!(tab(h, &["ssh", "box/"]).await, ["box/nas"]);
    assert_eq!(tab(h, &["ssh", "box@pi/admin@1"]).await, ["box@pi/admin@127.0.0.1"]);

    // 原本就說得通的字照舊：帳號裡有 `/` 的，是裝置上的那個帳號，不是它後面叫 user 的主機。
    // A word that made sense before still does: with a `/` in the account it is that account on the device, not the host
    // called user behind it.
    let r = lab.app.post(&format!("/api/reverse/server/{box_id}/lan/hosts"), Some(&alice.token), json!({"address": "127.0.0.9", "label": "user"})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    assert!(telepy(h, &["ssh", "box@team/user", "-i", key.as_str(), "--ssh-opt", "-o BatchMode=yes", "--", "echo as-a-host"]).await.code != 0, "no such account yet: the host");
    lab.username(&alice, &devices[0], "team/user").await;
    let o = telepy(h, &["ssh", "box@team/user", "-i", key.as_str(), "--ssh-opt", "-o BatchMode=yes", "--", "echo on-the-device"]).await;
    assert!(o.code == 0 && o.stdout.contains("on-the-device") && m.logins().iter().any(|l| l.user == "team/user"), "{} {} {}", o.code, o.stdout, o.stderr);
}

/// 同時連兩台：ssh 讀它的設定與主機金鑰時，另一個 telepy 已經寫過自己的了，兩邊都還是連得上。
/// Two devices at the same time: by the time ssh reads its config and host keys another telepy has written its own, and both still get in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_at_the_same_time() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", r.json["secret"].as_str().unwrap()]).await.code, 0);
    let mut machines = Vec::new();
    for name in ["box", "nas"] {
        let m = lab.machine_with(name, &[("pi", &[&lab.service, &alice.key])], MachineOpts { shell: true, ..Default::default() }).await;
        let dev = lab.device(&alice, name, &m).await;
        lab.username(&alice, &dev, "pi").await;
        // Telepy 登入過，才有這台的主機金鑰可以釘；之後 ssh 只認那一把。/ Once Telepy has logged in there is a host key to pin, and from then on ssh takes no other.
        let o = telepy(h, &["exec", name, "--", "true"]).await;
        assert_eq!(o.code, 0, "{name}: {}", o.stderr);
        machines.push(m);
    }
    let key = alice.key.path.to_str().unwrap();
    let ssh = |name: &'static str| async move { telepy(h, &["ssh", name, "-i", key, "--ssh-opt", "-o BatchMode=yes", "--", "echo", name]).await };
    for _ in 0..3 {
        let (one, other) = tokio::join!(ssh("box"), ssh("nas"));
        for (name, o) in [("box", one), ("nas", other)] {
            assert!(o.code == 0 && o.stdout.contains(name), "{name}: {} {}", o.code, o.stderr);
        }
    }
    // 兩台的金鑰真的都釘選了：不然 ssh 看到新的就收下，這個測試什麼都證明不了。
    // Both devices' keys really were pinned: otherwise ssh takes any new one, and this test proves nothing.
    let files = std::fs::read_dir(h.join("ssh")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "conf"));
    let configs: Vec<_> = files.map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    assert!(configs.len() == 2 && configs.iter().all(|c| !c.contains("accept-new")), "{configs:?}");
}

/// 留著的連線，用真的 ssh 經真的伺服器與閘道：第二次不再登入裝置；登出之後沒有留著的，而開著的視窗照常用；被取消分享的人，
/// 留著的那條跟其他連線一樣被切斷。
/// The kept connection with the real ssh through the real server and gateway: the second shell signs in to the device
/// no more; after signing out none is kept while an open window goes on; and for someone whose share was taken away the
/// kept one is cut like any other connection.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shell_is_back_in_without_signing_in_again() {
    let Some(lab) = Lab::start().await else { return };
    // 帳號用跑測試的這個人的名字：裝置上的 `id -G <帳號>` 才查得到，群組才比得出來。
    // The account is named after whoever runs the test, so that `id -G <account>` on the device finds it and the groups can be compared.
    let me = String::from_utf8_lossy(&std::process::Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let m = lab.machine_with("box", &[(&me, &[&lab.service, &alice.key, &bob.key])], MachineOpts { shell: true, login_shell: Some("/bin/sh"), ..Default::default() }).await;
    m.account_home(&me);
    let dev = lab.device(&alice, "box", &m).await;
    let account = lab.username(&alice, &dev, &me).await;
    lab.share(&alice, &dev, &bob, "edit", &[account]).await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let mut homes = Vec::new();
    for person in [&alice, &bob] {
        let r = lab.app.post("/api/auth/tokens", Some(&person.token), json!({"name": "laptop", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        let home = tempfile::tempdir().unwrap();
        assert_eq!(telepy(home.path(), &["login", &base, "--token", r.json["secret"].as_str().unwrap()]).await.code, 0);
        homes.push(home);
    }
    // Telepy 登入過，才有這台的主機金鑰可以釘。/ Once Telepy has logged in there is a host key to pin.
    let o = telepy(homes[0].path(), &["exec", "box", "--", "true"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let shell = |home: &Path, key: &Path| {
        let command = telepy_command(home, &["ssh", "box", "-i", key.to_str().unwrap()], &[("TERM", "xterm-256color"), ("TELEPY_SSH_KEEP", "5")]);
        let mut screen = rig::Terminal::open(rig::around(&command), rig::window(100, 24));
        // 金鑰是實驗室直接放上裝置的，Telepy 的清單上沒有：第一次會問要不要放上去，答「不用，照連」，之後不再問。
        // The lab put the key on the device itself, and Telepy's list doesn't have it: the first run asks whether to put it there, "no, try anyway" is the answer, and it is not asked again.
        screen.wait_until("a question or a prompt", |text| text.contains("[Y/n]") || text.contains("$ "));
        if !screen.text().contains("$ ") {
            screen.press("n\r");
            screen.wait_for("$ ");
        }
        screen
    };
    let kept = |home: &Path| std::fs::read_dir(home.join("ssh")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("k-") && e.path().extension().is_none()).count();
    let leave = |mut screen: rig::Terminal, word: &str| {
        screen.press(&format!("echo {word}-$((40+2))\n"));
        screen.wait_for(&format!("{word}-42"));
        screen.press("exit\n");
        // 結束碼不看：實驗室的裝置對有終端機的 shell 不回結束狀態，不留連線時 ssh 也是回 255。
        // The exit code is not looked at: the lab's device sends no exit status for a shell with a terminal, and ssh returns 255 without a kept connection too.
        rig::strip(&screen.end().1)
    };
    let (h, key) = (homes[0].path(), alice.key.path.as_path());
    tokio::task::block_in_place(|| {
        let said = leave(shell(h, key), "one");
        assert!(said.contains(&format!("Connecting to box as {me}\r\n")) && said.contains("Shared connection to box closed."), "{said:?}");
        assert_eq!((m.login_count(&me, &alice.key), kept(h)), (1, 1), "one sign-in, and it is kept");
        let said = leave(shell(h, key), "two");
        assert!(said.contains(&format!("Connecting to box as {me} (signed in ")) && !said.contains("--new"), "{said:?}");
        assert_eq!((m.login_count(&me, &alice.key), kept(h)), (1, 1), "the second shell did not sign in again");
    });
    // 兩個視窗同時開著：各有各的連線，留著的那條斷了，另一個視窗照常。
    // Two windows open at once: each has its own connection, and when the kept one is cut the other window goes on.
    tokio::task::block_in_place(|| {
        let (first, second) = (shell(h, key), shell(h, key));
        assert_eq!((m.login_count(&me, &alice.key), kept(h)), (2, 1), "the first is on the kept one, the second signed in on its own");
        let sock = std::fs::read_dir(h.join("ssh")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_none() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("k-"))).unwrap();
        let cut = std::process::Command::new("ssh").args(["-F", "/dev/null", "-S"]).arg(&sock).args(["-O", "exit", "telepy"]).output().unwrap();
        assert!(cut.status.success(), "{cut:?}");
        first.end();
        let said = leave(second, "apart");
        assert!(said.contains("apart-42") && !said.contains("(signed in "), "{said:?}");
        // 留著的那條沒了，下一個再登入一條。/ The kept one is gone, and the next signs in another.
        leave(shell(h, key), "next");
        assert_eq!((m.login_count(&me, &alice.key), kept(h)), (3, 1));
    });
    // 開著一個視窗時登出：留著的沒有了，視窗照常。/ Signing out with a window open: none is kept any more, and the window goes on.
    let open = tokio::task::block_in_place(|| shell(h, key));
    assert_eq!(telepy(h, &["logout"]).await.code, 0);
    assert_eq!(kept(h), 0, "signing out ends what was kept");
    tokio::task::block_in_place(|| {
        let said = leave(open, "three");
        assert!(said.contains("three-42"), "{said:?}");
    });
    assert_eq!(m.login_count(&me, &alice.key), 3);
    // 被分享的人留了一條；取消分享，那一條就被切斷，之後也連不進去。/ A sharee keeps one; the share is taken away, that one is cut, and there is no way in afterwards.
    let (h, key) = (homes[1].path(), bob.key.path.as_path());
    tokio::task::block_in_place(|| {
        leave(shell(h, key), "four");
    });
    assert_eq!((m.login_count(&me, &bob.key), kept(h)), (1, 1));
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let mut gone = false;
    for _ in 0..200 {
        gone = kept(h) == 0;
        if gone {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(gone, "the kept connection ends when the share does");
    let o = telepy_env(h, &["ssh", "box", "-i", key.to_str().unwrap(), "--", "true"], &[("TELEPY_SSH_KEEP", "5"), ("TELEPY_NO_KEY_CHECK", "1")]).await;
    assert!(o.code != 0 && m.login_count(&me, &bob.key) == 1, "{} {}", o.code, o.stderr);
}

/// rsync 經 Telepy：系統的 rsync 用 telepy 產生的 ssh（`-e`），裝置上跑真的 `rsync --server`（lab 的串流 exec）；
/// 上傳、改了再傳一次、下載回來，`-e` 被拒。/ rsync through Telepy: the system rsync with telepy's ssh (`-e`), a real
/// `rsync --server` on the device (the lab's streaming exec); upload, sync a change, download back, `-e` refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rsync_syncs_a_folder_through_telepy() {
    if std::process::Command::new("rsync").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipping: no rsync on this computer");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service, &alice.key])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "rsync", "scopes": ["tunnels:read"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    let src = h.join("site");
    std::fs::create_dir_all(src.join("css")).unwrap();
    std::fs::write(src.join("index.html"), "hello\n").unwrap();
    std::fs::write(src.join("css").join("a.css"), "body{}\n").unwrap();
    let key = alice.key.path.to_str().unwrap();
    let sync = |from: String, to: String| {
        let h = h.to_path_buf();
        let key = key.to_string();
        async move { telepy(&h, &["rsync", "--identity", &key, "--ssh-opt", "-o BatchMode=yes", "-a", &from, &to]).await }
    };
    let device = m.account_home("pi").join("site-copy");

    // 上傳：整個資料夾到裝置上。/ Upload: the whole folder onto the device.
    let o = sync(format!("{}/", src.display()), "box@pi:site-copy/".into()).await;
    assert_eq!(o.code, 0, "rsync up: {}{}", o.stdout, o.stderr);
    assert_eq!(std::fs::read_to_string(device.join("index.html")).unwrap(), "hello\n");
    assert_eq!(std::fs::read_to_string(device.join("css").join("a.css")).unwrap(), "body{}\n");
    // 改一個檔再同步：裝置上跟著變。/ Change a file and sync again: the device follows.
    std::fs::write(src.join("index.html"), "hello again\n").unwrap();
    let o = sync(format!("{}/", src.display()), "box@pi:site-copy/".into()).await;
    assert_eq!(o.code, 0, "rsync again: {}{}", o.stdout, o.stderr);
    assert_eq!(std::fs::read_to_string(device.join("index.html")).unwrap(), "hello again\n");
    // 下載回來。/ And back down.
    let back = h.join("back");
    let o = sync("box@pi:site-copy/".into(), format!("{}/", back.display())).await;
    assert_eq!(o.code, 0, "rsync down: {}{}", o.stdout, o.stderr);
    assert_eq!(std::fs::read_to_string(back.join("css").join("a.css")).unwrap(), "body{}\n");
    // 自己給 -e 就繞過 Telepy 了：拒絕，什麼都不跑。/ A user's own -e would bypass Telepy: refused, nothing runs.
    let o = telepy(h, &["rsync", "-a", "-e", "ssh", "./x", "box:y"]).await;
    assert!(o.code != 0 && o.stderr.contains("sets rsync's -e itself"), "{}", o.stderr);
}

fn chrono_like(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    // civil_from_days（Howard Hinnant）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

/// 瀏覽器登入（OAuth + PKCE + loopback）：CLI 印出同意頁網址，測試照前端同意頁的做法核可，再打開導回的
/// loopback 網址；CLI 換到 token，`ls` 照 scope 能用，沒給的 scope 被擋。
/// The browser sign-in: the CLI prints the consent URL, the test approves it the way the consent page does and
/// follows the loopback redirect; the CLI gets its tokens, `ls` works, an ungranted scope is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn browser_sign_in_with_pkce_and_loopback() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path().to_path_buf();

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["login", &base, "--no-browser", "--scope", "tunnels:read"])
        .env("HOME", &h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let url = loop {
        let line = lines.next_line().await.unwrap().expect("the CLI printed the sign-in URL");
        if let Some(u) = line.trim().strip_prefix("http") {
            break format!("http{u}");
        }
    };
    let url = url::Url::parse(&url).unwrap();
    assert_eq!(url.path(), "/oauth/authorize");
    let mut body: serde_json::Map<String, Value> = url.query_pairs().map(|(k, v)| (k.into_owned(), Value::String(v.into_owned()))).collect();
    assert_eq!(body["code_challenge_method"], "S256");
    body.insert("approve".into(), json!(true));
    let r = lab.app.post("/api/oauth/authorize", Some(&alice.token), Value::Object(body)).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    let redirect = r.json["redirect_to"].as_str().unwrap().to_string();
    assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
    // 瀏覽器打開 loopback 網址：CLI 換完 token 才回，把瀏覽器送到伺服器的完成頁。
    // The browser follows the loopback redirect: the CLI answers after the exchange, sending it to the server's done page.
    let page = reqwest_get(&redirect).await;
    let client_id = url.query_pairs().find(|(k, _)| k == "client_id").unwrap().1.into_owned();
    assert!(page.starts_with("HTTP/1.1 303"), "{page}");
    assert!(page.contains(&format!("location: {base}/oauth/done?client_id={client_id}&result=ok\r\n")), "{page}");
    let status = child.wait().await.unwrap();
    let mut rest = String::new();
    while let Ok(Some(l)) = lines.next_line().await {
        rest.push_str(&l);
        rest.push('\n');
    }
    assert!(status.success(), "login failed: {rest}");
    assert!(rest.contains("as alice"), "{rest}");

    let o = telepy(&h, &["ls", "--json"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("\"box\""), "{}", o.stdout);
    let o = telepy(&h, &["whoami", "--json"]).await;
    assert!(o.stdout.contains("oauth_app"), "{}", o.stdout);
    // 只給了 tunnels:read：exec 被擋，訊息說缺哪個 scope。/ Only tunnels:read: exec is refused, naming the scope.
    let o = telepy(&h, &["exec", "box", "--", "id"]).await;
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("ssh:exec"), "{}", o.stderr);

    // 再登入一次、在同意頁按拒絕：完成頁說 denied，CLI 失敗。/ Again, denied on the approval page: the done page says so.
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["login", &base, "--no-browser"])
        .env("HOME", &h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let url = loop {
        let line = lines.next_line().await.unwrap().expect("the CLI printed the sign-in URL");
        if let Some(u) = line.trim().strip_prefix("http") {
            break url::Url::parse(&format!("http{u}")).unwrap();
        }
    };
    let mut body: serde_json::Map<String, Value> = url.query_pairs().map(|(k, v)| (k.into_owned(), Value::String(v.into_owned()))).collect();
    body.insert("approve".into(), json!(false));
    let r = lab.app.post("/api/oauth/authorize", Some(&alice.token), Value::Object(body)).await;
    let page = reqwest_get(r.json["redirect_to"].as_str().unwrap()).await;
    assert!(page.starts_with("HTTP/1.1 303") && page.contains("&result=denied\r\n"), "{page}");
    assert!(!child.wait().await.unwrap().success(), "a denied sign-in fails");
}

/// `telepy login` 在背景跑，stderr 一行一行讀。SSH 與 `BROWSER` 環境變數先拿掉，要的話由 `envs` 給。
/// `telepy login` in the background, its stderr read line by line. The SSH and `BROWSER` variables are removed first;
/// `envs` adds them back.
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // 測試的幫手：失敗就是測試失敗。/ A test helper: a failure is the test failing.
fn login_child(h: &Path, args: &[&str], envs: &[(&str, &str)]) -> (tokio::process::Child, tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStderr>>) {
    use tokio::io::AsyncBufReadExt;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(args)
        .env_remove("SSH_CONNECTION")
        .env_remove("SSH_TTY")
        // VS Code / VSCodium Remote 的終端機有 `BROWSER`：那等於有瀏覽器，SSH 的情境就測不到。/ A VS Code Remote terminal has `BROWSER`, which counts as a browser and would hide the SSH cases.
        .env_remove("BROWSER")
        .envs(envs.iter().copied())
        .env("HOME", h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_BROWSER", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let lines = tokio::io::BufReader::new(child.stderr.take().unwrap()).lines();
    (child, lines)
}

/// stderr 讀到 `until` 那一行為止（含），20 秒內。/ stderr up to and including the line `until` accepts, within 20 s.
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // 測試的幫手：失敗就是測試失敗。/ A test helper: a failure is the test failing.
async fn read_until(lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStderr>>, until: impl Fn(&str) -> bool) -> Vec<String> {
    let mut seen = Vec::new();
    loop {
        let line = tokio::time::timeout(std::time::Duration::from_secs(20), lines.next_line()).await.expect("telepy login printed in time").unwrap();
        let Some(line) = line else { panic!("telepy login ended early: {seen:?}") };
        let done = until(&line);
        seen.push(line);
        if done {
            return seen;
        }
    }
}

/// 用代碼登入（RFC 8628）：站台設定關著時，`--device` 說清楚就停，SSH 連線裡照舊用瀏覽器登入並說管理員能打開；打開之後
/// CLI 印出代碼，測試照 /oauth/device 那一頁的做法查代碼、核可，CLI 拿到 token、`ls` 能用；拒絕 = CLI 失敗；SSH 連線裡
/// 不加旗標也會自己改用代碼。
/// Signing in with a code (RFC 8628): with the site setting off, `--device` stops and says why, and an SSH session
/// keeps the browser sign-in and says an admin can turn it on; once on, the CLI prints a code, the test looks it up
/// and approves it as the /oauth/device page does, the CLI gets its tokens and `ls` works; a denial fails the CLI;
/// an SSH session picks the code without a flag.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sign_in_with_a_code() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path().to_path_buf();
    let ssh = [("SSH_CONNECTION", "203.0.113.9 50022 10.0.0.2 22")];

    // `--device` 加上 token：不會悄悄變成 token 登入。/ `--device` with a token never quietly becomes a token sign-in.
    let o = telepy(&h, &["login", &base, "--device", "--token", "tpt_whatever"]).await;
    assert!(o.code != 0 && o.stderr.contains("(--token)") && o.stderr.contains("Drop --token"), "{}", o.stderr);
    assert!(!h.join("config").join("config.json").exists(), "nothing was signed in");

    // 關著。/ Off.
    let o = telepy(&h, &["login", &base, "--device"]).await;
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("does not offer signing in with a code") && o.stderr.contains("Site settings → Sign-in"), "{}", o.stderr);
    let (mut child, mut lines) = login_child(&h, &["login", &base], &ssh);
    let seen = read_until(&mut lines, |l| l.contains("An admin can turn on")).await.join("\n");
    assert!(seen.contains("Open this address on this computer") && seen.contains("/oauth/authorize?"), "the loopback, no browser started: {seen}");
    let _ = child.kill().await;

    sqlx::query("UPDATE site_settings_sitesettings SET signin_device_code = 1 WHERE id = 1").execute(&lab.app.state.db.write).await.unwrap();

    // 核可。/ Approved.
    let (mut child, mut lines) = login_child(&h, &["login", &base, "--device", "--scope", "tunnels:read"], &[]);
    let seen = read_until(&mut lines, |l| l.starts_with("Waiting for approval")).await;
    assert!(seen.iter().any(|l| l.trim() == format!("{base}/oauth/device")), "{seen:?}");
    let code = seen.iter().find_map(|l| l.trim().strip_prefix("Code: ")).expect("a code").to_string();
    let r = lab.app.post("/api/oauth/device/lookup", Some(&alice.token), json!({"user_code": code})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    assert!(r.json["client"]["client_name"].as_str().is_some_and(|n| n.starts_with("telepy CLI (")), "{}", r.text);
    let scopes: Vec<&str> = r.json["scopes"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
    assert!(scopes.contains(&"tunnels:read") && !scopes.contains(&"ssh:exec"), "only what --scope asked for: {scopes:?}");
    let d = lab.app.post("/api/oauth/device/decide", Some(&alice.token), json!({"request_id": r.json["request_id"], "user_code": code, "approve": true, "scopes": scopes, "opt_in": [], "tunnel_ids": null})).await;
    assert_eq!(d.status.as_u16(), 200, "{}", d.text);
    let status = tokio::time::timeout(std::time::Duration::from_secs(30), child.wait()).await.expect("the CLI finishes after the approval").unwrap();
    let mut rest = String::new();
    while let Ok(Some(l)) = lines.next_line().await {
        rest.push_str(&l);
        rest.push('\n');
    }
    assert!(status.success(), "login failed: {rest}");
    assert!(rest.contains("as alice"), "{rest}");
    let o = telepy(&h, &["ls", "--json"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("\"box\""), "{}", o.stdout);
    let o = telepy(&h, &["exec", "box", "--", "id"]).await;
    assert!(o.code != 0 && o.stderr.contains("ssh:exec"), "only tunnels:read was granted: {}", o.stderr);

    // 拒絕。/ Denied.
    let (mut child, mut lines) = login_child(&h, &["login", &base, "--device"], &[]);
    let seen = read_until(&mut lines, |l| l.starts_with("Waiting for approval")).await;
    let code = seen.iter().find_map(|l| l.trim().strip_prefix("Code: ")).expect("a code").to_string();
    let r = lab.app.post("/api/oauth/device/lookup", Some(&alice.token), json!({"user_code": code})).await;
    let d = lab.app.post("/api/oauth/device/decide", Some(&alice.token), json!({"request_id": r.json["request_id"], "user_code": code, "approve": false, "scopes": [], "opt_in": [], "tunnel_ids": null})).await;
    assert_eq!(d.status.as_u16(), 200, "{}", d.text);
    let status = tokio::time::timeout(std::time::Duration::from_secs(30), child.wait()).await.expect("the CLI stops after the denial").unwrap();
    let mut rest = String::new();
    while let Ok(Some(l)) = lines.next_line().await {
        rest.push_str(&l);
    }
    assert!(!status.success() && rest.contains("denied"), "{rest}");

    // SSH 連線、不加旗標：自己改用代碼，說一行為什麼。/ An SSH session, no flag: a code by itself, saying why in one line.
    let (mut child, mut lines) = login_child(&h, &["login", &base], &ssh);
    let seen = read_until(&mut lines, |l| l.starts_with("Waiting for approval")).await;
    assert_eq!(seen.first().map(String::as_str), Some("Signing in with a code, because this looks like an SSH session."), "{seen:?}");
    assert!(seen.iter().any(|l| l.trim().starts_with("Code: ")), "{seen:?}");
    let _ = child.kill().await;
}

/// 用代碼登入 `base`，伺服器給什麼就要什麼。/ Signs in to `base` with a code, taking every scope the server offers.
async fn signed_in_with_a_code(lab: &Lab, who: &LabUser, h: &Path, base: &str) {
    sqlx::query("UPDATE site_settings_sitesettings SET signin_device_code = 1 WHERE id = 1").execute(&lab.app.state.db.write).await.unwrap();
    let (mut child, mut lines) = login_child(h, &["login", base, "--device"], &[]);
    let seen = read_until(&mut lines, |l| l.starts_with("Waiting for approval")).await;
    let code = seen.iter().find_map(|l| l.trim().strip_prefix("Code: ")).expect("a code");
    let r = lab.app.post("/api/oauth/device/lookup", Some(&who.token), json!({"user_code": code})).await;
    let scopes: Vec<&str> = r.json["scopes"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
    let d = lab.app.post("/api/oauth/device/decide", Some(&who.token), json!({"request_id": r.json["request_id"], "user_code": code, "approve": true, "scopes": scopes, "opt_in": [], "tunnel_ids": null})).await;
    assert_eq!(d.status.as_u16(), 200, "{}", d.text);
    assert!(child.wait().await.unwrap().success());
}

/// 存著的登入再 `secs` 秒就該換了（到期前一分鐘換）。/ The stored sign-in is due for renewal in `secs` seconds (a minute before it expires).
fn due_in(h: &Path, base: &str, secs: u64) {
    let file = h.join("config").join("credentials.json");
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept[base]["expires_at"] = json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 60 + secs);
    std::fs::write(&file, kept.to_string()).unwrap();
}

/// 一直開著的 telepy（這裡是 proxy）要換登入時，別的 telepy 早就換過了：接著用新的，登入還在。拿自己手上用過的那把去換，過了寬限就
/// 是外流，伺服器會讓整個登入作廢。
/// A telepy that has been open all along (the proxy here) is due to renew the sign-in long after another did: it goes on
/// with the new one, and the sign-in is still there. Renewing with the used token it holds counts as leaked once past
/// the grace, and the server ends the whole sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_telepy_open_all_along_keeps_the_sign_in() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = &lab.app.state.db.write;
    signed_in_with_a_code(&lab, &alice, h, &base).await;
    // 代理要在到期之前開好，手上拿的才是之後會被別人換掉的那一份；機器太忙、來不及的話，多給一點時間重來。
    // The proxy has to be up before it is due, so that the one it holds is the one another renews later; on a computer too busy for that, again with more time.
    let mut secs = 3;
    let (_proxy, _lines, port, due) = loop {
        due_in(h, &base, secs);
        let due = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        let (proxy, mut lines) = login_child(h, &["proxy", "box", "--port", "0"], &[]);
        let said = read_until(&mut lines, |l| l.contains(" is on http://127.0.0.1:")).await.pop().unwrap();
        let port: u16 = said.split("127.0.0.1:").nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        if std::time::Instant::now() + std::time::Duration::from_secs(1) < due {
            break (proxy, lines, port, due);
        }
        secs *= 4;
    };
    sqlx::query("DELETE FROM telepy_oauth_refresh_used").execute(db).await.unwrap();
    due_in(h, &base, 0);
    let o = telepy(h, &["ls"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let renewed = sqlx::query("UPDATE telepy_oauth_refresh_used SET rotated_at = '2026-01-01 00:00:00.000000'").execute(db).await.unwrap();
    assert_eq!(renewed.rows_affected(), 1, "it was renewed, and that is long ago now");
    tokio::time::sleep_until((due + std::time::Duration::from_secs(1)).into()).await;
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(b"CONNECT 127.0.0.1:1 HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\n").await.unwrap();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(15), s.read(&mut [0u8; 64])).await.expect("the proxy answers");
    let o = telepy(h, &["ls"]).await;
    assert_eq!(o.code, 0, "the sign-in is gone: {}", o.stderr);
}

/// 站在 CLI 和伺服器中間照樣轉送，只有第一次換登入的回應：到了這裡就不再往下送，連線直接斷掉。回傳它的位址，和那件事發生過了沒有。
/// Stands between the CLI and the server and passes everything on, but for the answer to the first renewal of the sign-in: that gets as far as here, and the connection is
/// cut. Returns its address, and whether that has happened.
async fn losing_the_first_renewal(server: &str) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = server.trim_start_matches("http://").to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (at, lost) = (format!("http://{}", listener.local_addr().unwrap()), std::sync::Arc::new(AtomicBool::new(false)));
    let seen = lost.clone();
    tokio::spawn(async move {
        while let Ok((mut cli, _)) = listener.accept().await {
            let (server, lost) = (server.clone(), lost.clone());
            tokio::spawn(async move {
                let mut server = tokio::net::TcpStream::connect(server).await.unwrap();
                let (mut asked, mut up, mut down) = (Vec::new(), [0u8; 16384], [0u8; 16384]);
                loop {
                    tokio::select! {
                        n = cli.read(&mut up) => match n {
                            Ok(n) if n > 0 && server.write_all(&up[..n]).await.is_ok() => asked.extend_from_slice(&up[..n]),
                            _ => return,
                        },
                        n = server.read(&mut down) => {
                            let renewal = String::from_utf8_lossy(&asked).contains("grant_type=refresh_token");
                            match n {
                                Ok(n) if n > 0 && !(renewal && !lost.swap(true, Ordering::SeqCst)) && cli.write_all(&down[..n]).await.is_ok() => {}
                                _ => return,
                            }
                        }
                    }
                }
            });
        }
    });
    (at, seen)
}

/// 換登入的回應在路上不見了：伺服器那邊換掉了，這裡存著的還是舊的那一把。下一次（一小時以後也好）再拿它去換，登入還在，不必重新登入。
/// The answer to a renewal is lost on the way: the server has replaced the token, and what is stored here is still the old one. Asked with that the next time, be it an hour
/// later, the sign-in is still there and nobody has to sign in again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_renewal_whose_answer_is_lost_keeps_the_sign_in() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let (base, lost) = losing_the_first_renewal(&lab.ws_base().await.replace("ws://", "http://")).await;
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    signed_in_with_a_code(&lab, &alice, h, &base).await;
    due_in(h, &base, 0);
    let o = telepy(h, &["ls"]).await;
    assert!(lost.load(std::sync::atomic::Ordering::SeqCst), "the renewal was asked for: {}", o.stderr);
    assert!(o.code != 0 && !o.stderr.contains("telepy login"), "nothing says to sign in again: {}", o.stderr);
    let long_ago = sqlx::query("UPDATE telepy_oauth_refresh_used SET rotated_at = '2026-01-01 00:00:00.000000'").execute(&lab.app.state.db.write).await.unwrap();
    assert_eq!(long_ago.rows_affected(), 1, "the server did replace the token");
    for _ in 0..2 {
        let o = telepy(h, &["ls"]).await;
        assert_eq!(o.code, 0, "the sign-in is gone: {}", o.stderr);
    }
}

/// 最小的 HTTP GET（測試不想為了一個請求多拉 reqwest 的 async 版）。/ A minimal HTTP GET.
async fn reqwest_get(url: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let u = url::Url::parse(url).unwrap();
    let mut s = tokio::net::TcpStream::connect((u.host_str().unwrap(), u.port().unwrap())).await.unwrap();
    let path = format!("{}?{}", u.path(), u.query().unwrap_or(""));
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

/// `telepy proxy`：這台電腦上的代理，連線經 `/ws/proxy/` 由裝置的 sshd 連出去——不用 SSH 金鑰（裝置上只有 Telepy 的
/// service key），一般 HTTP、CONNECT 與 SOCKS5 三種客戶端都通。
/// `telepy proxy`: a proxy on this computer whose connections ride `/ws/proxy/` and leave from the device's sshd — no SSH
/// key of the person's (the device only holds Telepy's service key); plain HTTP, CONNECT and SOCKS5 clients all work.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn proxy_reaches_the_devices_network_from_this_computer() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    // 「裝置網路上的服務」：回它收到的請求第一行。/ A "service on the device's network": answers with the request line it got.
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = web.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first = text.lines().next().unwrap_or_default().to_string();
                let close = text.to_ascii_lowercase().contains("connection: close");
                let body = format!("got [{first}] close={close}");
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "px", "scopes": ["proxy:use"], "expires_at": expires})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    // 管理員關掉時：說在哪裡開回來。/ Turned off by an administrator: it says where to turn it back on.
    let r = lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": false})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["proxy", "box"]).await;
    assert!(o.code != 0 && o.stderr.contains("Site settings") && o.stderr.contains("Device proxy"), "{}", o.stderr);
    let r = lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": true})).await;
    assert!(r.status.is_success(), "{}", r.text);

    // 沒給通道：列出能代理的。/ Without a tunnel: the ones it may use.
    let o = telepy(h, &["proxy"]).await;
    assert!(o.code == 0 && o.stdout.contains("box") && o.stdout.contains("pi") && o.stderr.contains("/ws/proxy/"), "{} / {}", o.stdout, o.stderr);
    let o = telepy(h, &["proxy", "nope"]).await;
    assert!(o.code != 0 && o.stderr.contains("You can use: box"), "{}", o.stderr);

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["proxy", "box", "--port", "0"])
        .env("HOME", h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = tokio::io::BufReader::new(child.stderr.take().unwrap()).lines();
    let first = tokio::time::timeout(std::time::Duration::from_secs(30), lines.next_line()).await.expect("the proxy says where it listens").unwrap().unwrap();
    assert!(first.contains("Proxy through box as pi is on http://127.0.0.1:"), "{first}");
    let port: u16 = first.split("127.0.0.1:").nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
    let talk = |request: Vec<u8>| async move {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(&request).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(15), s.read_to_end(&mut out)).await;
        String::from_utf8_lossy(&out).into_owned()
    };

    // 1) 一般 HTTP：改成 origin-form、一條連線一個請求。/ Plain HTTP: origin-form, one request per connection.
    let answer = talk(format!("GET http://127.0.0.1:{web_port}/status?x=1 HTTP/1.1\r\nHost: 127.0.0.1:{web_port}\r\nProxy-Connection: keep-alive\r\n\r\n").into_bytes()).await;
    assert!(answer.starts_with("HTTP/1.1 200 OK") && answer.ends_with("got [GET /status?x=1 HTTP/1.1] close=true"), "{answer}");

    // 2) CONNECT：先回 200，之後原樣轉接。/ CONNECT: a 200 first, then bytes as they are.
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(format!("CONNECT 127.0.0.1:{web_port} HTTP/1.1\r\nHost: 127.0.0.1:{web_port}\r\n\r\n").as_bytes()).await.unwrap();
    let mut head = [0u8; 39];
    tokio::time::timeout(std::time::Duration::from_secs(15), s.read_exact(&mut head)).await.expect("the CONNECT answer").unwrap();
    assert_eq!(&head[..], b"HTTP/1.1 200 Connection established\r\n\r\n");
    s.write_all(b"GET /through-connect HTTP/1.1\r\nconnection: close\r\n\r\n").await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(15), s.read_to_end(&mut out)).await;
    assert!(String::from_utf8_lossy(&out).ends_with("got [GET /through-connect HTTP/1.1] close=true"), "{}", String::from_utf8_lossy(&out));

    // 3) SOCKS5（同一個 port）。/ SOCKS5 on the same port.
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0u8; 2];
    s.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0]);
    let mut req = vec![5, 1, 0, 1, 127, 0, 0, 1];
    req.extend_from_slice(&web_port.to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut reply = [0u8; 10];
    tokio::time::timeout(std::time::Duration::from_secs(15), s.read_exact(&mut reply)).await.expect("the SOCKS reply").unwrap();
    assert_eq!(reply[..2], [5, 0]);
    s.write_all(b"GET /through-socks HTTP/1.1\r\nconnection: close\r\n\r\n").await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(15), s.read_to_end(&mut out)).await;
    assert!(String::from_utf8_lossy(&out).ends_with("got [GET /through-socks HTTP/1.1] close=true"), "{}", String::from_utf8_lossy(&out));

    // 3b) 送完、關掉送出端、再等回覆的程式（SOCKS5）：回覆照樣收得到。以前這一頭的結尾會變成整條 WebSocket 的 Close，回覆就沒了。
    // A program that sends, shuts down its sending side and then waits (SOCKS5) still gets its answer. This side's end used to become a Close of the whole WebSocket, and the answer was lost.
    let late = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let late_port = late.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = late.accept().await {
            tokio::spawn(async move {
                let mut got = Vec::new();
                if s.read_to_end(&mut got).await.is_ok() {
                    let _ = s.write_all(&[b"late:", &got[..]].concat()).await;
                }
            });
        }
    });
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    s.read_exact(&mut method).await.unwrap();
    let mut req = vec![5, 1, 0, 1, 127, 0, 0, 1];
    req.extend_from_slice(&late_port.to_be_bytes());
    s.write_all(&req).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), s.read_exact(&mut reply)).await.expect("the SOCKS reply").unwrap();
    assert_eq!(reply[..2], [5, 0]);
    s.write_all(b"question").await.unwrap();
    s.shutdown().await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(15), s.read_to_end(&mut out)).await.expect("the answer to a half-close never came").unwrap();
    assert_eq!(String::from_utf8_lossy(&out), "late:question");

    // 4) 關著的 port：HTTP 客戶端拿到 502 與原因；不是代理請求 = 400。/ A closed port: a 502 with the reason; not a proxy request = 400.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let answer = talk(format!("GET http://127.0.0.1:{dead}/ HTTP/1.1\r\n\r\n").into_bytes()).await;
    assert!(answer.starts_with("HTTP/1.1 502 Bad Gateway") && answer.contains("could not connect"), "{answer}");
    let answer = talk(b"GET /not-a-proxy-request HTTP/1.1\r\n\r\n".to_vec()).await;
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");

    // 裝置上只有 Telepy 的登入；Telepy 記下了這段代理。/ Only Telepy logged in to the device; Telepy recorded the proxy.
    assert!(m.logged_in("pi", &lab.service));
    let r = lab.app.get("/api/proxy/sessions", Some(&alice.token)).await;
    assert_eq!(r.json[0]["client_name"], "API token \"px\"", "{}", r.text);
    assert!(r.json[0]["connections_total"].as_u64().unwrap() >= 3, "{}", r.text);
    child.kill().await.unwrap();
}

/// `telepy vpn` 用通道 token：沒有 SSH 金鑰，自動經 Telepy 的裝置代理走；`--check`（不需要 root）真的經裝置連到它網路上的
/// 服務。缺 `proxy:use`、硬要 `--over ssh`、`--carrier` 都直接說明。人也能用 `--over proxy` 不帶 SSH 金鑰走同一條路。
/// `telepy vpn` with a tunnel token: no SSH key, so it goes through Telepy's device proxy by itself; `--check` (no root
/// needed) really reaches a service on the device's network. A missing `proxy:use`, `--over ssh` and `--carrier` are
/// each explained. A person can take the same path with `--over proxy`, no SSH key either.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vpn_check_goes_through_the_device_proxy_for_a_machine_token() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    // 「裝置網路上的服務」。/ A "service on the device's network".
    let svc = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_port = svc.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = svc.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(b"hello").await;
            });
        }
    });
    let base = lab.ws_base().await.replace("ws://", "http://");
    let machine = |scopes: Value| {
        let (lab, web, id) = (&lab, alice.token.clone(), dev.tunnel_id);
        async move {
            let r = lab.app.post(&format!("/api/reverse/server/{id}/machine-tokens"), Some(&web), json!({"name": "vpn", "scopes": scopes, "account": "pi", "expires_at": "never"})).await;
            assert_eq!(r.status.as_u16(), 201, "{}", r.text);
            r.json["secret"].as_str().unwrap().to_string()
        }
    };
    let probe = format!("127.0.0.1:{svc_port}");
    let check = ["vpn", "box", "127.0.0.1/32", "--check", "--probe", probe.as_str()];

    // 沒有 proxy:use：說要哪一個、去哪裡做。/ Without proxy:use: it says which scope and where to make one.
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let no_proxy = machine(json!(["ssh:exec"])).await;
    assert_eq!(telepy(h, &["login", &base, "--token", &no_proxy]).await.code, 0);
    let o = telepy(h, &check).await;
    assert!(o.code != 0 && o.stderr.contains("lacks proxy:use") && o.stderr.contains("Tunnel tokens"), "{}", o.stderr);

    // 有 proxy:use：自動走裝置代理，真的連到。/ With proxy:use: the device proxy by itself, and it gets through.
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let tok = machine(json!(["proxy:use"])).await;
    assert_eq!(telepy(h, &["login", &base, "--token", &tok]).await.code, 0);
    let o = telepy(h, &check).await;
    assert!(o.stdout.contains("through Telepy's device proxy") && o.stdout.contains(&format!("ok 127.0.0.1:{svc_port}: reached")), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.code, 0, "{}\n{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("The path works. Start it: telepy vpn box 127.0.0.1"), "{}", o.stdout);
    // 沒寫網段：全部流量，IPv6 也擋，跟 `--all` 一樣；那幾個一起寫就說矛盾，省略裝置時也是。
    // No networks: everything, IPv6 refused too, the same as `--all`; written together they are said to contradict, also with the device left out.
    let plan = |o: &Out| o.stdout.lines().take_while(|l| !l.contains("Trying")).map(str::to_string).collect::<Vec<_>>();
    let (bare, all) = (telepy(h, &["vpn", "box", "--check", "--probe", &probe]).await, telepy(h, &["vpn", "box", "--all", "--check", "--probe", &probe]).await);
    assert!(bare.code == 0 && bare.stdout.contains("Would route through box: everything") && bare.stdout.contains("IPv6 is refused") && bare.stdout.contains("Start it: telepy vpn box --all"), "{}\n{}", bare.stdout, bare.stderr);
    assert_eq!(plan(&bare), plan(&all));
    // `--keep-ipv6`：IPv6 不收進來，計畫與開始的指令都這樣說；跟 `--lan-only` 一起寫是矛盾。
    // `--keep-ipv6`: IPv6 is not taken in, and both the plan and the start command say so; with `--lan-only` it contradicts.
    let kept = telepy(h, &["vpn", "box", "--keep-ipv6", "--check", "--probe", &probe]).await;
    assert!(kept.code == 0 && kept.stdout.contains("IPv6 stays on your own network (--keep-ipv6)") && !kept.stdout.contains("IPv6 is refused") && kept.stdout.contains("Start it: telepy vpn box --all --keep-ipv6"), "{}\n{}", kept.stdout, kept.stderr);
    assert!(telepy(h, &["vpn", "box", "--keep-ipv6", "--lan-only", "--check"]).await.code != 0);
    for flag in ["--all", "--lan-only"] {
        let o = telepy(h, &["vpn", "10.9.0.0/24", flag, "--check"]).await;
        assert!(o.code != 0 && o.stderr.contains("not both"), "{flag}: {}\n{}", o.stdout, o.stderr);
    }
    // 關著的 port：說連不到，不是成功。/ A closed port is reported as not reached.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let dead_probe = format!("127.0.0.1:{dead}");
    let o = telepy(h, &["vpn", "box", "127.0.0.1/32", "--check", "--probe", &dead_probe]).await;
    assert!(o.code != 0 && o.stdout.contains("failed"), "{}\n{}", o.stdout, o.stderr);
    // SSH 那條路與 --carrier：通道 token 沒有 SSH，直接說明。/ The SSH path and --carrier: a tunnel token has no SSH.
    let o = telepy(h, &["vpn", "box", "--over", "ssh", "--check"]).await;
    assert!(o.code != 0 && o.stderr.contains("has no SSH key") && o.stderr.contains("device proxy"), "{}", o.stderr);
    let o = telepy(h, &["vpn", "box", "--carrier", "--check"]).await;
    assert!(o.code != 0 && o.stderr.contains("--carrier"), "{}", o.stderr);
    // 其他 SSH 指令會提到 vpn 可以用。/ The other SSH commands point at vpn too.
    let o = telepy(h, &["ssh", "box"]).await;
    assert!(o.code != 0 && o.stderr.contains("telepy vpn box"), "{}", o.stderr);

    // 這段代理記在 Telepy：通道 token 的名稱。/ Telepy recorded the proxy session under the tunnel token's name.
    let r = lab.app.get("/api/proxy/sessions?scope=all", Some(&lab.admin_token)).await;
    assert!(r.json.as_array().unwrap().iter().any(|s| s["client_name"] == "Tunnel token \"vpn\""), "{}", r.text);

    // 人也能不用 SSH 金鑰走同一條路（--over proxy）。/ A person can take the same path without an SSH key (--over proxy).
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "mine", "scopes": ["tunnels:read", "proxy:use"], "expires_at": expires})).await;
    let mine = r.json["secret"].as_str().unwrap().to_string();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &mine]).await.code, 0);
    let o = telepy(h, &["vpn", "box", "127.0.0.1/32", "--check", "--probe", &probe, "--over", "proxy"]).await;
    assert!(o.code == 0 && o.stdout.contains(&format!("ok 127.0.0.1:{svc_port}: reached")), "{}\n{}", o.stdout, o.stderr);
}

/// 通道 token 的小地方：只看得到一條通道，所以通道名稱可以省略（exec、status、cp 的 `:路徑`、vpn 的網段）；token 可以從
/// 檔案（`--token-file` / `TELEPY_TOKEN_FILE`）或標準輸入（`login --with-token -`）來；快到期時 stderr 提醒一次；
/// 被拒的結束碼：401 = 3（換 token）、403 = 4（改權限）。
/// The small things for a tunnel token: one tunnel in sight, so the name may be left out (exec, status, cp's `:path`,
/// vpn's networks); the token may come from a file (`--token-file` / `TELEPY_TOKEN_FILE`) or standard input (`login
/// --with-token -`); a notice on stderr when it ends soon; refusals exit 3 (401: replace the token) and 4 (403: change
/// its permissions).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_token_needs_no_tunnel_name_reads_from_files_and_says_when_it_ends() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let svc = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_port = svc.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = svc.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(b"hi").await;
            });
        }
    });
    let base = lab.ws_base().await.replace("ws://", "http://");
    let in_days = |d: u64| chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(d * 86_400 + 3600)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", dev.tunnel_id), Some(&alice.token), json!({"name": "ci", "scopes": ["ssh:exec", "ssh:files", "proxy:use"], "account": "pi", "expires_at": in_days(3)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let tok = r.json["secret"].as_str().unwrap().to_string();
    let tid = r.json["token"]["id"].as_i64().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();

    // token 從檔案：不必 login。/ The token from a file: no login needed.
    let file = h.join("telepy.token");
    std::fs::write(&file, format!("{tok}\n")).unwrap();
    let f = file.to_str().unwrap();
    let o = telepy(h, &["--server", &base, "--token-file", f, "whoami"]).await;
    assert!(o.code == 0 && o.stdout.contains("tunnel token of box"), "{}\n{}", o.stdout, o.stderr);
    // 快到期：stderr 提醒一次（stdout 給腳本的照舊乾淨）。/ Ending soon: one notice on stderr (stdout stays clean for scripts).
    assert_eq!(o.stderr.matches("this API token expires in").count(), 1, "{}", o.stderr);
    assert!(!o.stdout.contains("expires in"), "{}", o.stdout);
    // 旁邊的 `TELEPY_TOKEN` 是空的（CI 沒填值的變數）就是沒給，讀檔。/ An empty `TELEPY_TOKEN` beside it (a variable CI never filled in) is none at all: the file is read.
    for more in [&[("TELEPY_TOKEN_FILE", f)][..], &[("TELEPY_TOKEN_FILE", f), ("TELEPY_TOKEN", "")]] {
        let o = telepy_env(h, &["--server", &base, "whoami"], more).await;
        assert!(o.code == 0 && o.stdout.contains("tunnel token of box"), "{more:?}: {}\n{}", o.stdout, o.stderr);
    }
    // 只有空白的不是空的，是一個不對的 token：照樣拿去問，被拒絕時說得出是哪裡來的。/ One of blanks alone is not empty but a wrong token: it is sent as it is, and the refusal names where it came from.
    let o = telepy_env(h, &["--server", &base, "whoami"], &[("TELEPY_TOKEN_FILE", f), ("TELEPY_TOKEN", " ")]).await;
    assert!(o.code == 3 && o.stderr.contains("TELEPY_TOKEN"), "{}: {}", o.code, o.stderr);
    std::fs::write(h.join("empty"), "\n").unwrap();
    let o = telepy(h, &["--server", &base, "--token-file", h.join("empty").to_str().unwrap(), "whoami"]).await;
    assert!(o.code != 0 && o.stderr.contains("empty"), "{}", o.stderr);

    // `login --with-token -`：從標準輸入。/ From standard input.
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["login", &base, "--with-token", "-"])
        .env("HOME", h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("TELEPY_TOKEN_FILE")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(format!("{tok}\n").as_bytes()).await.unwrap();
    let out = child.wait_with_output().await.unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // 通道名稱省略。/ The tunnel name left out.
    let o = telepy(h, &["exec", "--", "echo", "hi-from-$USER"]).await;
    assert!(o.code == 0 && o.stdout.trim() == "hi-from-pi", "{}\n{}", o.stdout, o.stderr);
    // config install：通道 token 沒有個人金鑰，裝了也連不上——說清楚，什麼都不寫。
    // config install: a tunnel token has no personal key, so the blocks couldn't log in — said plainly, nothing written.
    let o = telepy(h, &["config", "install", "--all"]).await;
    assert!(o.code != 0 && o.stderr.contains("telepy config install needs a personal SSH key"), "{}", o.stderr);
    assert!(!h.join(".ssh").join("telepy.conf").exists() && !h.join(".ssh").join("config").exists());
    let o = telepy(h, &["status"]).await;
    assert!(o.code == 0 && o.stdout.contains("box"), "{}\n{}", o.stdout, o.stderr);
    if sftp_server_bin().is_some() {
        std::fs::write(h.join("up.txt"), "machine upload").unwrap();
        let up = h.join("up.txt");
        // 裝置就是這台電腦：放進這個測試自己的目錄，不用 /tmp 裡固定的名字（兩份 checkout 同時跑會互蓋）。
        // The device is this computer: into this test's own directory, not a fixed /tmp name two checkouts would share.
        let remote = format!(":{}", h.join("on-device.txt").display());
        let o = telepy(h, &["cp", up.to_str().unwrap(), &remote]).await;
        assert_eq!(o.code, 0, "{}\n{}", o.stdout, o.stderr);
        let back = h.join("back.txt");
        let o = telepy(h, &["cp", &remote, back.to_str().unwrap()]).await;
        assert!(o.code == 0 && std::fs::read_to_string(&back).unwrap() == "machine upload", "{}\n{}", o.stdout, o.stderr);
    }
    let probe = format!("127.0.0.1:{svc_port}");
    let o = telepy(h, &["vpn", "127.0.0.1/32", "--check", "--probe", &probe]).await;
    assert!(o.code == 0 && o.stdout.contains(&format!("ok 127.0.0.1:{svc_port}: reached")) && o.stdout.contains("Start it: telepy vpn box 127.0.0.1"), "{}\n{}", o.stdout, o.stderr);

    // 彩蛋：通道 token 的 `telepy dig` 最後 Tapi 抱著這條通道的鑰匙。/ The egg: with a tunnel token Tapi ends holding the key.
    let o = telepy(h, &["dig"]).await;
    assert!(o.code == 0 && o.stdout.contains("Tapi keeps box's key, day and night."), "{}\n{}", o.stdout, o.stderr);
    // 結束碼：沒有的權限 403 = 4；撤銷後 401 = 3。/ Exit codes: a missing permission (403) = 4; after a revoke (401) = 3.
    let o = telepy(h, &["sessions", "end", "1"]).await;
    assert_eq!(o.code, 4, "{}\n{}", o.stdout, o.stderr);
    let r = lab.app.request(axum::http::Method::DELETE, &format!("/api/reverse/server/{}/machine-tokens/{tid}", dev.tunnel_id), Some(&alice.token), None).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["status"]).await;
    assert_eq!(o.code, 3, "{}\n{}", o.stdout, o.stderr);
}

/// `telepy forward`：區網主機（lab 裡用本機的一個 TCP 服務代替，用標籤找）的 port 經裝置的 sshd 轉到這台電腦；
/// 沒給 port、又不知道它的網頁 port 就說要寫；不是網頁 port 時印 `localhost:<port>`，`--https` 印 https 網址。
/// `telepy forward`: a LAN host's port (a local TCP service here, found by its label) reaches this computer through
/// the device's sshd; without a port and no known web port it says to give one; a non-web port prints
/// `localhost:<port>`, `--https` an https URL.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forward_brings_a_lan_port_to_this_computer() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service, &alice.key])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    // 「區網上的網頁伺服器」：每條連線回同一段 HTTP。/ The "LAN web server": every connection gets the same answer.
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = web.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\ncontent-length: 9\r\n\r\nfrom-lan!").await;
            });
        }
    });
    let r = lab.app.post(&format!("/api/reverse/server/{}/lan/hosts", dev.tunnel_id), Some(&alice.token), json!({"address": "127.0.0.1", "label": "nas"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "fwd", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    // 沒 port、也不知道網頁 port。/ No port and no known web port.
    let o = telepy(h, &["forward", "box@pi", "nas"]).await;
    assert!(o.code != 0 && o.stderr.contains("No port given"), "{}", o.stderr);

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let key = alice.key.path.to_str().unwrap().to_string();
    let to = format!("nas:{web_port}");
    let local = free.to_string();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["forward", "box@pi", &to, "--local", &local, "-i", &key, "--ssh-opt", "-o BatchMode=yes"])
        .env("HOME", h)
        .env("TELEPY_CONFIG_DIR", h.join("config"))
        .env("TELEPY_SSH_DIR", h.join("ssh"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_BROWSER", "1")
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let first = tokio::time::timeout(std::time::Duration::from_secs(40), lines.next_line()).await;
    let first = match first {
        Ok(Ok(Some(l))) => l,
        other => {
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err).await;
            panic!("forward never came up: {other:?} {err}");
        }
    };
    assert_eq!(first, format!("localhost:{free}"), "not a web port: no URL");
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", free)).await.unwrap();
    s.write_all(b"GET / HTTP/1.0\r\n\r\n").await.unwrap();
    let mut body = String::new();
    s.read_to_string(&mut body).await.unwrap();
    assert!(body.ends_with("from-lan!"), "{body}");
    child.kill().await.unwrap();
}

/// `telepy lan scan` / `lan show`：掃描等到完成、表上多一欄 WHAT；show 列出每個 port 看到的。
/// `telepy lan scan` waits for the scan and the table has WHAT; `lan show` lists what each port showed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_scan_recognises_and_shows() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = web.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if s.read(&mut buf).await.unwrap_or(0) > 0 {
                    let body = "<title>OpenWrt - LuCI</title>";
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
                }
            });
        }
    });
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "scan", "scopes": ["tunnels:read", "network:scan", "tunnels:manage", "ssh:exec"], "expires_at": expires})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    let ports = web_port.to_string();
    let o = telepy(h, &["lan", "scan", "box", "--subnet", "127.0.0.1/32", "--ports", &ports]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stderr.contains("Done: 1 machine."), "{}", o.stderr);
    assert!(o.stdout.contains("WHAT") && o.stdout.contains("OpenWrt"), "{}", o.stdout);
    assert!(o.stderr.contains("Since the previous scan: 1 new (127.0.0.1)."), "{}", o.stderr);
    assert!(o.stdout.contains("NOTE") && o.stdout.contains("new"), "{}", o.stdout);
    // 再掃一次：沒變。`lan ls` 上面寫上次掃描的時間與網段。/ Again: nothing changed; `lan ls` says when and what was scanned.
    let o = telepy(h, &["lan", "scan", "box", "--subnet", "127.0.0.1/32", "--ports", &ports]).await;
    assert!(o.stderr.contains("Nothing changed since the previous scan."), "{}", o.stderr);
    let o = telepy(h, &["lan", "ls", "box"]).await;
    assert!(o.stderr.contains("Last scan ") && o.stderr.contains(" of 127.0.0.1/32."), "{}", o.stderr);
    // 定時重掃：設、看、停；檢查一台。/ Scheduled rescans: set, show, stop; check one host.
    let o = telepy(h, &["lan", "schedule", "box", "--every", "6h", "--subnet", "127.0.0.1/32", "--ports", &ports]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("Rescans every 6 hours, next ") && o.stdout.contains("(set by alice)."), "{}", o.stdout);
    let o = telepy(h, &["lan", "ls", "box"]).await;
    assert!(o.stderr.contains("Rescans every 6 hours"), "{}", o.stderr);
    let o = telepy(h, &["lan", "check", "box", "127.0.0.1", "--ports", &ports]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains(&format!("127.0.0.1 answered: ports {web_port}.")), "{}", o.stdout);
    let o = telepy(h, &["lan", "schedule", "box", "--every", "off"]).await;
    assert!(o.code == 0 && o.stderr.contains("Stopped the rescans of box."), "{}", o.stderr);
    let o = telepy(h, &["lan", "schedule", "box"]).await;
    assert!(o.stdout.contains("No scheduled rescan for box."), "{}", o.stdout);
    // 標籤與備註；沒有 MAC 就不能喚醒（說清楚為什麼）。/ Labels and a note; no MAC, no wake (and it says why).
    let o = telepy(h, &["lan", "edit", "box", "127.0.0.1", "--labels", "Rack-2,prod", "--note", "top shelf"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("  labels: prod, rack-2") && o.stdout.contains("  note: top shelf"), "{}", o.stdout);
    let o = telepy(h, &["lan", "ls", "box"]).await;
    assert!(o.stdout.contains("#prod, #rack-2"), "{}", o.stdout);
    let o = telepy(h, &["lan", "map", "box"]).await;
    assert!(o.stdout.contains("127.0.0.1/32  1 used, 0 free") && o.stdout.contains("   .0   #"), "{}", o.stdout);
    let o = telepy(h, &["lan", "wake", "box", "127.0.0.1"]).await;
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("MAC address"), "{}", o.stderr);
    let o = telepy(h, &["lan", "show", "box", "127.0.0.1"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("is: OpenWrt") && o.stdout.contains(&format!("{web_port}/http  200  title: OpenWrt - LuCI")), "{}", o.stdout);
    assert!(o.stdout.contains(&format!("web: http://127.0.0.1:{web_port}/")), "{}", o.stdout);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cp_reaches_a_lan_host_through_the_device() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, ..Default::default() }).await;
    let nas = lab.machine_with("nas", &[("admin", &[]), ("backup", &[])], MachineOpts { password: Some("pw-123"), ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let tunnel_key = lab.tunnel_service_key(&dev).await;
    let admin_home = nas.account_home("admin");
    std::fs::create_dir_all(admin_home.join(".ssh")).unwrap();
    std::fs::write(admin_home.join(".ssh/authorized_keys"), format!("{tunnel_key}\n")).unwrap();
    std::fs::create_dir_all(nas.account_home("backup")).unwrap();
    let r = lab.app.post(&format!("/api/reverse/server/{}/lan/hosts", dev.tunnel_id), Some(&alice.token), json!({"address": "127.0.0.1", "label": "nas", "username": "admin", "ssh_port": nas.port})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "lan cp", "scopes": ["tunnels:read", "ssh:files"], "expires_at": expires})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    // Telepy 的金鑰（預設）：上傳到 nas 的 admin，再下載回來；裝置上什麼都沒有。
    // Telepy's key (default): up to the nas as admin and back down; nothing lands on the device.
    std::fs::write(h.join("up.txt"), "to the nas\n").unwrap();
    let o = telepy(h, &["cp", h.join("up.txt").to_str().unwrap(), "box/nas:up.txt"]).await;
    assert_eq!(o.code, 0, "cp up: {}", o.stderr);
    assert!(o.stderr.contains("admin@127.0.0.1 through pi@box (Telepy's key)"), "{}", o.stderr);
    assert_eq!(std::fs::read_to_string(admin_home.join("up.txt")).unwrap(), "to the nas\n");
    assert!(!m.home.join("up.txt").exists());
    let back = h.join("back.txt");
    let o = telepy(h, &["cp", "box/nas:up.txt", back.to_str().unwrap()]).await;
    assert_eq!(o.code, 0, "cp down: {}", o.stderr);
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "to the nas\n");
    assert!(lab.app.state.lan_files.all().is_empty(), "each cp closed its session");

    // backup 只收密碼：沒給就說怎麼給，給了就進得去。/ backup takes only a password: told how, then it works.
    let o = telepy(h, &["cp", "box/backup@nas:x.txt", back.to_str().unwrap()]).await;
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("TELEPY_LAN_PASSWORD"), "{}", o.stderr);
    std::fs::write(nas.account_home("backup").join("x.txt"), "backup file").unwrap();
    let o = telepy_env(h, &["cp", "box/backup@nas:x.txt", back.to_str().unwrap()], &[("TELEPY_LAN_PASSWORD", "pw-123")]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "backup file");
    let o = telepy(h, &["cp", "box/nope:x.txt", back.to_str().unwrap()]).await;
    assert!(o.stderr.contains("No LAN host 'nope' behind box"), "{}", o.stderr);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_os_names_the_system_from_its_clues() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::AsyncWriteExt;
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { allow_jump: true, shell: true, ..Default::default() }).await;
    // 假的 ping / nmap / sudo：測試不對這台電腦的網路 ping、也不跑真的 nmap。/ Stubs: never ping this computer's network or run nmap.
    let bin = m.account_home("pi").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, body) in [("ping", "echo '64 bytes from 127.0.0.1: icmp_seq=0 ttl=64 time=0.1 ms'"), ("nmap", "exit 1"), ("sudo", "exit 1")] {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let greeting = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = greeting.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = greeting.accept().await {
            let _ = s.write_all(b"SSH-2.0-OpenSSH_8.9p1 Ubuntu-3ubuntu0.10\r\n").await;
        }
    });
    let r = lab.app.post(&format!("/api/reverse/server/{}/lan/hosts", dev.tunnel_id), Some(&alice.token), json!({"address": "127.0.0.1", "label": "web1", "ssh_port": ssh_port})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "os", "scopes": ["tunnels:read", "network:scan"], "expires_at": expires})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);

    let o = telepy(h, &["lan", "os", "box", "web1"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.starts_with("Ubuntu 22.04 LTS (high confidence)"), "{}", o.stdout);
    assert!(o.stdout.contains("SSH greeting: OpenSSH_8.9p1 Ubuntu-3ubuntu0.10") && o.stdout.contains("ping TTL 64"), "{}", o.stdout);
    assert!(o.stdout.contains("nmap is on the device but needs root"), "{}", o.stdout);
    let o = telepy(h, &["lan", "show", "box", "web1"]).await;
    assert!(o.stdout.contains("os: Ubuntu 22.04 LTS (high confidence"), "{}", o.stdout);
    let o = telepy(h, &["lan", "os", "box", "web1", "--json"]).await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("{}", o.stdout));
    assert_eq!(v["family"], "linux");
}

/// `text` 裡 `start` 與 `end` 之間的那段換成 `with`（只換第一處）。/ Replace what sits between `start` and `end` (first match only).
fn regex_like_swap(text: &str, start: &str, end: &str, with: &str) -> String {
    let i = text.find(start).expect("start") + start.len();
    let j = i + text[i..].find(end).expect("end");
    format!("{}{with}{}", &text[..i], &text[j..])
}

/// `config update` 跟著 Telepy 走：改名、新增、刪除、帳號收回、`remove`、手改過的檔、限定通道的 token。
/// 每一步都是真的伺服器與真的 API，檔案在暫存的 HOME。
/// `config update` follows Telepy: a rename, a new tunnel, a deleted one, an account taken away, `remove`, a
/// hand-edited file and a token limited to some tunnels. Every step uses the real server and API; files live in a
/// temp HOME.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn config_update_follows_telepy() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine("box", &[("pi", &[&lab.service, &alice.key]), ("root", &[&lab.service, &alice.key])], false).await;
    let boxd = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &boxd, "pi").await;
    let root = lab.username(&alice, &boxd, "root").await;
    let nas = lab.device(&alice, "nas", &m).await;
    lab.username(&alice, &nas, "pi").await;
    let expires = chrono_like((std::time::SystemTime::now() + std::time::Duration::from_secs(86_400)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": ["tunnels:read"], "expires_at": expires})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(telepy(h, &["login", &base, "--token", &secret]).await.code, 0);
    let dir = h.join(".ssh").join("telepy.d");
    let file = || std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "conf")).unwrap();
    let text = || std::fs::read_to_string(file()).unwrap();
    let hosts = || telepy_cli::sshcfg::parse_stanzas(&text()).into_iter().filter(|s| s.options.iter().any(|(k, v)| k == "HostKeyAlias" && v.contains("-device-"))).map(|s| s.alias).collect::<Vec<_>>();

    // 固定一個帳號：一個帳號 = 裝置名稱就是別名。/ One account chosen: one account = the device name is the alias.
    let o = telepy(h, &["config", "install", "box@root"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(text().contains("Host box\n") && text().contains("User root"), "{}", text());
    let o = telepy(h, &["config", "install", "nas"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(hosts(), ["box", "nas"]);
    // --file 同一條通道的兩個帳號：一次問，兩個都在（box-pi、box-root）。/ --file with two accounts of one tunnel: asked
    // once, both there (box-pi, box-root).
    let two = h.join("two.conf");
    let o = telepy(h, &["config", "install", "box@pi", "box@root", "--file", two.to_str().unwrap()]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let t = std::fs::read_to_string(&two).unwrap();
    assert!(t.contains("Host box-pi") && t.contains("Host box-root"), "{t}");
    // 沒登入的 --check：判斷不了 = 2。/ --check without a sign-in: can't tell = 2.
    let nobody = tempfile::tempdir().unwrap();
    assert_eq!(telepy(nobody.path(), &["config", "update", "--check"]).await.code, 2);
    assert!(std::fs::read_to_string(h.join(".ssh").join("config")).unwrap().starts_with(telepy_cli::managed::INCLUDE_DIR_BLOCK));

    // 你自己寫的、經過裝置名稱的主機（網頁「網路」頁貼的區網主機就是這個樣子）。/ Hosts of your own that go through a
    // device's name (what the web's Network page hands out for a LAN host).
    let own_hosts = "Host nas-printer\n    HostName 192.168.1.9\n    ProxyJump nas\nHost box-tv\n    HostName 192.168.1.10\n    ProxyJump pi@box\n";
    let ssh_config = h.join(".ssh").join("config");
    std::fs::write(&ssh_config, format!("{}{own_hosts}", std::fs::read_to_string(&ssh_config).unwrap())).unwrap();
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && !o.stderr.contains("through"), "nothing is taken away, so nothing is said: {}", o.stderr);

    // 改名。舊名稱一走，還經過它的那一台會被說出來（寫之前的 --check 也說），而且一個字都不動。
    // A rename. Once the old name goes, the host still going through it is named (by --check too, before the write),
    // and not a character of it changes.
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", nas.tunnel_id), Some(&alice.token), json!({"host_friendly_name": "nas-box"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["config", "update", "--check"]).await;
    assert!(o.code == 1 && o.stderr.contains("is out of date") && o.stderr.contains("renamed from nas"), "{}", o.stderr);
    assert!(o.stderr.contains("nas-printer (through nas)") && !o.stderr.contains("box-tv"), "{}", o.stderr);
    let before = text();
    assert_eq!(text(), before, "--check writes nothing");
    let o = telepy(h, &["config", "update", "--check", "--json"]).await;
    let j: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("{} {}", o.stdout, o.stderr));
    assert_eq!(j["left_jumping"], json!([{ "host": "nas-printer", "through": "nas" }]), "{j}");
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("Updated ~/.ssh/telepy.d/") && o.stderr.contains("renamed from nas"), "{}", o.stderr);
    assert!(o.stderr.contains("nas-printer (through nas)") && !o.stderr.contains("box-tv"), "{}", o.stderr);
    assert!(std::fs::read_to_string(&ssh_config).unwrap().ends_with(own_hosts), "your own hosts are left as they are");
    assert_eq!(hosts(), ["box", "nas-box"]);

    // 新的通道：範圍是「這幾條」時不會自己加進來；--all 之後會。/ A new tunnel: not added while the scope is "these
    // tunnels"; it is after --all.
    let cam = lab.device(&alice, "cam", &m).await;
    lab.username(&alice, &cam, "pi").await;
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("is up to date (2 hosts)"), "{}", o.stderr);
    assert!(!o.stderr.contains("through"), "said when the name goes, not on every run after: {}", o.stderr);
    let o = telepy(h, &["config", "install", "--all"]).await;
    assert!(o.code == 0 && o.stderr.contains("Wrote 3 hosts"), "{}", o.stderr);
    assert!(text().contains("# scope all"), "{}", text());
    assert!(text().contains("User root") && !text().contains("Host box-pi"), "box keeps the one account chosen for it: {}", text());

    // 刪掉的通道走掉。/ A deleted tunnel goes.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=false", cam.tunnel_id), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("cam") && o.stderr.contains("removed: the tunnel is gone"), "{}", o.stderr);
    assert_eq!(hosts(), ["box", "nas-box"]);

    // 固定的帳號被收回：那個主機走掉，說清楚為什麼。/ The chosen account taken away: that host goes, and why is said.
    let r = lab.app.delete(&format!("/api/reverse/server/usernames/{root}"), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("removed: that account is no longer yours") && o.stderr.contains("box: 1 of the accounts chosen for it are no longer yours"), "{}", o.stderr);
    assert_eq!(hosts(), ["nas-box"]);
    // 再裝一次 box（全部帳號）：回來了。/ box again with all accounts: back.
    let o = telepy(h, &["config", "install", "box"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(hosts(), ["box", "nas-box"]);

    // remove：從範圍拿掉，之後的 update 也不放回來。/ remove: out of the scope, and later updates leave it out.
    let o = telepy(h, &["config", "remove", "nas-box"]).await;
    assert!(o.code == 0 && o.stderr.contains("Removed nas-box from ~/.ssh/telepy.d/"), "{}", o.stderr);
    assert!(text().contains(&format!("# exclude {} nas-box", nas.tunnel_id)), "{}", text());
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code == 0 && o.stderr.contains("is up to date (1 host)"), "{}", o.stderr);
    assert_eq!(hosts(), ["box"]);
    let o = telepy(h, &["config", "update", "--json"]).await;
    let j: Value = serde_json::from_str(&o.stdout).unwrap_or_else(|_| panic!("{} {}", o.stdout, o.stderr));
    assert_eq!((j["up_to_date"].as_bool(), j["hosts"].clone()), (Some(true), json!(["box"])), "{j}");

    // 手改過的檔：不再自動覆寫（沒有終端機就停；--check 結束碼 2）。/ A hand-edited file is no longer overwritten
    // (no terminal = stop; --check exits 2).
    let kept = text();
    std::fs::write(file(), format!("{kept}Host mine\n    User me\n")).unwrap();
    let o = telepy(h, &["config", "update"]).await;
    assert!(o.code != 0 && o.stderr.contains("was edited by hand, so it was left as it is"), "{}", o.stderr);
    assert_eq!(telepy(h, &["config", "update", "--check"]).await.code, 2);
    assert!(text().contains("Host mine"), "left as it is");
    let o = telepy(h, &["config", "tidy", "--file", file().to_str().unwrap()]).await;
    assert!(o.code != 0, "tidy doesn't touch a managed file even after an edit? it reads as managed: {}", o.stderr);
    std::fs::write(file(), &kept).unwrap();
    assert_eq!(telepy(h, &["config", "update", "--check"]).await.code, 0);

    // 限定通道的 token：看不到 ≠ 刪了，所以不管檔案。/ A token limited to some tunnels: not visible ≠ deleted, so no file.
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "one", "scopes": ["tunnels:read"], "expires_at": expires, "tunnel_ids": [boxd.tunnel_id]})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let limited = r.json["secret"].as_str().unwrap().to_string();
    let home2 = tempfile::tempdir().unwrap();
    assert_eq!(telepy(home2.path(), &["login", &base, "--token", &limited]).await.code, 0);
    let o = telepy(home2.path(), &["config", "install", "--all"]).await;
    assert!(o.code != 0 && o.stderr.contains("limited to some tunnels"), "{}", o.stderr);
    assert!(!home2.path().join(".ssh").join("telepy.d").exists());

    // 以前裝在 telepy.conf 的區塊（網頁或舊版）：在終端機裡問。k = 留著（同名的不寫進新檔），d = 全部刪掉。
    // Older blocks in telepy.conf (the web's or an older version's): asked in a terminal. k = keep (the same names
    // stay out of the new file), d = delete them all.
    if cfg!(target_os = "macos") {
        let conf = h.join(".ssh").join("telepy.conf");
        let o = telepy(h, &["config", "install", "--all", "--file", conf.to_str().unwrap()]).await;
        assert_eq!(o.code, 0, "{}", o.stderr);
        assert!(std::fs::read_to_string(&conf).unwrap().contains("# >>> telepy box >>>"));
        // 沒被 ~/.ssh/config 引進來的 telepy.conf，ssh 不讀：不問、不佔名字。/ A telepy.conf that ~/.ssh/config doesn't
        // include is never read by ssh: nothing asked, no name taken.
        let o = telepy_tty(h, &["config", "update"], "d\n").await;
        assert!(!o.stdout.contains("Older Telepy hosts") && o.stdout.contains("is up to date"), "{}", o.stdout);
        // 網頁的安裝指令會引它進來。/ The web's install command includes it.
        let cfg_path = h.join(".ssh").join("config");
        let cfg = std::fs::read_to_string(&cfg_path).unwrap();
        std::fs::write(&cfg_path, telepy_cli::sshcfg::add_include(&cfg)).unwrap();
        // 看不懂的回答：什麼都不動。/ An answer not understood: nothing moves.
        let o = telepy_tty(h, &["config", "update"], "x\n").await;
        assert!(o.stdout.contains("\"x\" isn't one of r, d or k, so the older hosts are kept."), "{}", o.stdout);
        assert!(std::fs::read_to_string(&conf).unwrap().contains("# >>> telepy box >>>"));
        let o = telepy_tty(h, &["config", "update"], "k\n").await;
        assert!(o.stdout.contains("Older Telepy hosts for this server are in ~/.ssh/telepy.conf: box, nas-box.") && o.stdout.contains("[d] delete them all"), "{}", o.stdout);
        assert!(o.stdout.contains("Left out, older Telepy hosts of the same name are still in"), "{}", o.stdout);
        assert!(hosts().is_empty(), "box is left to the older block: {:?}", hosts());
        assert!(std::fs::read_to_string(&conf).unwrap().contains("# >>> telepy box >>>"));
        let o = telepy_tty(h, &["config", "update"], "d\n").await;
        // 備份放在 telepy 的設定目錄：ssh 的 Include 怎麼寫都讀不到它。/ The backup lives in telepy's config dir, out of
        // reach of any Include.
        assert!(o.stdout.contains("Deleted 2 older Telepy hosts in ~/.ssh/telepy.conf (kept as ~/config/backups/telepy.conf.bak): box, nas-box."), "{}", o.stdout);
        let left = std::fs::read_to_string(&conf).unwrap();
        assert!(!left.contains("# >>> telepy "), "nothing of this server's is left, the server block included: {left}");
        assert!(std::fs::read_to_string(h.join("config").join("backups").join("telepy.conf.bak")).unwrap().contains("# >>> telepy nas-box >>>"));
        assert!(!h.join(".ssh").join("telepy.conf.bak").exists());
        assert_eq!(hosts(), ["box"], "the new file has box again");
        // 再跑：沒有舊的了，不再問。/ Again: nothing older is left, nothing is asked.
        let o = telepy_tty(h, &["config", "update"], "").await;
        assert!(!o.stdout.contains("Older Telepy hosts") && o.stdout.contains("is up to date"), "{}", o.stdout);
    }

    // --file 加上 @帳號：只裝那個帳號（box 現在只剩 pi）。/ --file with @account: that account only (box has only pi now).
    let own = h.join("own.conf");
    let o = telepy(h, &["config", "install", "box@pi", "--file", own.to_str().unwrap()]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(std::fs::read_to_string(&own).unwrap().contains("User pi"), "{}", std::fs::read_to_string(&own).unwrap());
    let o = telepy(h, &["config", "install", "box@nobody", "--file", own.to_str().unwrap()]).await;
    assert!(o.code != 0 && o.stderr.contains("box has no account nobody you can use"), "{}", o.stderr);

    // remove --all：整個檔拿掉，留一份 .bak。/ remove --all: the whole file goes, a .bak stays.
    let was = text();
    let name = file().file_name().unwrap().to_string_lossy().into_owned();
    let o = telepy(h, &["config", "remove", "--all"]).await;
    assert!(o.code == 0 && o.stderr.contains("Removed ~/.ssh/telepy.d/"), "{}", o.stderr);
    assert!(o.stderr.contains("box-tv (through box)") && !o.stderr.contains("nas-printer"), "remove says it too: {}", o.stderr);
    assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|e| e.path().extension().is_none_or(|x| x != "conf")));
    let bak = h.join("config").join("backups").join(format!("{name}.bak"));
    assert_eq!(std::fs::read_to_string(bak).unwrap(), was);
}

/// 在假終端機（macOS 的 `script`）裡跑，`input` 當成打進去的字；輸出全在 stdout（終端機只有一個）。
/// Run inside a pseudo-terminal (macOS `script`) with `input` typed in; everything lands on stdout (one terminal).
async fn telepy_tty(home: &Path, args: &[&str], input: &str) -> Out {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new("script")
        .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_telepy")])
        .args(args)
        .env_remove("TELEPY_SSH_VIA")
        .env("FORCE_HYPERLINK", "0")
        .env("NO_COLOR", "1")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TMPDIR", home)
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run script");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).await.unwrap();
    // 先讓程式走到問題再關掉輸入（`script` 收到 EOF 會送 ^D）。/ Let it reach the question before closing input (`script` sends ^D on EOF).
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    drop(stdin);
    let out = child.wait_with_output().await.unwrap();
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    // 折行的終端機輸出接回一行再比。/ Lines the terminal wrapped are joined before comparing.
    let joined = text.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    Out { code: out.status.code().unwrap_or(-1), stdout: format!("{text}\n{joined}"), stderr: String::from_utf8_lossy(&out.stderr).into() }
}
