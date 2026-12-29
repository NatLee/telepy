//! 裝置上的名稱（安裝代號）：盤點記下跑這條隧道的是什麼、改名「先接上再拆舊的」、刪隧道照代號清乾淨。
//! 裝置是真的 `/bin/sh`（HOME / TMPDIR 在暫存目錄），舊服務是一個真的重連迴圈 + 假的 crontab（`<home>/bin`），
//! 永遠不會碰到開發者的 crontab 或 launchd。
//!
//! A tunnel's install names on a real-shell device: the survey records what runs the tunnel, the rename is
//! make-before-break, and deleting the tunnel cleans up by the install id. The old service is a real reconnect loop
//! with a stub crontab in `<home>/bin`, so the developer's crontab and launchd are never touched.

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{Device, Lab, MachineOpts};
use serde_json::{json, Value};
use telepy_server::gateway::Carrier;
use tokio::process::{Child, Command};

/// 假的 crontab：內容存在 `<home>/crontab.txt`。/ A stub crontab keeping its table in `<home>/crontab.txt`.
fn stub_crontab(home: &Path, lines: &str) {
    stub_crontab_then(home, lines, ":");
}

/// 同上，換掉那份表之後再跑一道指令。/ The same, with a command that runs once the table was replaced.
fn stub_crontab_then(home: &Path, lines: &str, then: &str) {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let table = home.join("crontab.txt");
    std::fs::write(&table, lines).unwrap();
    // 像真的 crontab：先讀完 stdin 再換掉（`crontab -l | … | crontab -` 不會讀到半空的表）。/ Read all, then swap, like the real one.
    let script = format!("#!/bin/sh\nif [ \"$1\" = -l ]; then cat '{t}' 2>/dev/null; exit 0; fi\nif [ \"$1\" = - ]; then cat > '{t}.new' && mv '{t}.new' '{t}'; {then}; exit 0; fi\nexit 1\n", t = table.display());
    write_exec(&bin.join("crontab"), &script);
}

fn write_exec(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// 像 hdre 遷移腳本那樣的舊服務：`~/.ssh/telepy-natlee-loop.sh` 一直重連。/ An older service like the hdre migration's loop.
async fn start_old_loop(lab: &Lab, dev: &Device, home: &Path) -> (PathBuf, Child) {
    let runner = home.join(".ssh/telepy-natlee-loop.sh");
    let log = home.join(".ssh/telepy-natlee.log");
    let body = format!(
        "#!/bin/sh\n# Telepy tunnel (alongside the hdre-proxy.natlee.info one); installed by add-telepy-natlee.sh\nwhile :; do\n    ssh -F /dev/null -N -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o BatchMode=yes -o IdentitiesOnly=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o LogLevel=ERROR -i {} -p {} -R '*:0:127.0.0.1:{}' telepy@127.0.0.1 >> {} 2>&1\n    sleep 1\ndone\n",
        dev.key.path.display(),
        lab.gw_port,
        dev.target.port,
        log.display()
    );
    write_exec(&runner, &body);
    let child = Command::new("/bin/sh").arg(&runner).env("HOME", home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
    wait_online(lab, dev, true).await;
    (runner, child)
}

async fn wait_online(lab: &Lab, dev: &Device, up: bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while lab.app.state.status.listen_ports().contains(&dev.reverse_port) != up {
        assert!(tokio::time::Instant::now() < deadline, "device never went {}", if up { "online" } else { "offline" });
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 測試留下的背景程序（新舊迴圈與它們的 ssh）都在暫存 home 底下：照路徑收掉，失敗時也一樣。
/// Stop what the test left running, by its scratch path, also when an assertion fails.
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::process::Command::new("pkill").arg("-f").arg(self.0.to_string_lossy().as_ref()).status();
    }
}

fn events(lab: &Lab) -> Vec<String> {
    let rt = tokio::runtime::Handle::current();
    let db = lab.app.state.db.clone();
    tokio::task::block_in_place(|| rt.block_on(async { sqlx::query_scalar::<_, String>("SELECT event FROM telepy_gateway_event ORDER BY id").fetch_all(&db.read).await.unwrap() }))
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v[key].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

fn alive(pattern: &str) -> bool {
    std::process::Command::new("pgrep").arg("-f").arg(pattern).output().map(|o| !o.stdout.is_empty()).unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread")]
async fn survey_rename_and_delete_follow_the_install_id() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    // 換成一個由迴圈帶著的舊服務（實際上 ssh 的父程序就是它）。/ Replace the lab's ssh with an older-named loop.
    lab.disconnect_device(&dev).await;
    let (old_runner, _old) = start_old_loop(&lab, &dev, &home).await;
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));
    // 同一把金鑰、連到別台伺服器的腳本：絕對不碰。/ The same key dialing another server: never touched.
    let other = home.join("other-server.sh");
    std::fs::write(&other, format!("ssh -i {} -p 57575 -NR '*:0:localhost:22' telepy@hdre.example\n", dev.key.path.display())).unwrap();

    // 只有擁有者 / ADMIN 看得到。/ Owner and ADMIN only.
    let bob = lab.user("bob").await;
    let r = lab.app.get(&format!("/api/reverse/server/{id}/device-install"), Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);

    // 記得的平台是錯的（上次探到是 Windows，後來換了一台）：先試的 PowerShell 沒有回答，照舊問它是什麼。
    // A platform remembered wrongly (it was Windows last time, and another machine is there now): the PowerShell tried first
    // does not answer, and the device is asked what it is, as before.
    telepy_server::db::device_keys::platform_remember(&lab.app.state.db, id, true).await.unwrap();
    // 盤點：看到舊迴圈、正在跑的 ssh；別台伺服器的腳本不在裡面。/ Survey: the old loop and the ssh, not the other server's script.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = r.json.clone();
    let install = v["install_id"].as_str().unwrap().to_string();
    assert!(telepy_server::device_install::names::is_id(&install), "{v}");
    assert_eq!(v["names"]["loop"], format!("~/.ssh/telepy-{install}.sh"));
    assert_eq!(names(&v, "older"), vec!["telepy-natlee-loop.sh".to_string()], "{v}");
    let parts = v["parts"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["kind"] == "process"), "{v}");
    assert!(!parts.iter().any(|p| p["name"].as_str().unwrap_or("").contains("other-server")), "another server's script is not this tunnel's: {v}");
    assert_eq!(v["rename"]["possible"], true, "{v}");
    assert_eq!((v["rename"]["method"].as_str(), v["rename"]["account"].as_str()), (Some("loop"), Some("pi")), "{v}");
    // 列表也帶著代號與舊名稱（給擁有者）。/ The list item carries it too, for the owner.
    let list = lab.app.get("/api/reverse/server/keys", Some(&alice.token)).await;
    let item = list.json.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!(item["device_install"]["id"], install.as_str(), "{item}");
    assert_eq!(item["device_install"]["older"][0], "telepy-natlee-loop.sh", "{item}");

    // 改名：先接上新的、再拆舊的；隧道一路都在線。/ Rename, make-before-break; the tunnel stays online throughout.
    let watch = {
        let state = lab.app.state.clone();
        let port = dev.reverse_port;
        tokio::spawn(async move {
            let mut dropped = false;
            for _ in 0..600 {
                if !state.status.listen_ports().contains(&port) {
                    dropped = true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            dropped
        })
    };
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/rename"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!(rep["ok"], true, "{rep:#}");
    let steps: Vec<(String, String)> = rep["steps"].as_array().unwrap().iter().map(|s| (s["id"].as_str().unwrap().into(), s["state"].as_str().unwrap().into())).collect();
    let want: Vec<(String, String)> = ["survey", "install", "standby", "check", "switch", "remove", "confirm"].iter().map(|s| (s.to_string(), "done".to_string())).collect();
    assert_eq!(steps, want, "{rep:#}");
    assert_eq!(rep["new_name"], format!("telepy-{install}.sh"));
    watch.abort();

    let new_runner = home.join(format!(".ssh/telepy-{install}.sh"));
    let new_kh = home.join(format!(".ssh/telepy-{install}.known_hosts"));
    assert!(new_runner.exists() && new_kh.exists(), "the new loop and its known_hosts were written");
    let kh = std::fs::read_to_string(&new_kh).unwrap();
    assert!(kh.starts_with(&format!("telepy-127.0.0.1-{} ", lab.gw_port)), "the gateway's host keys are pinned: {kh}");
    // 值都在設定檔，啟動腳本是每台都一樣的那一份；舊名稱哪裡都沒留下。/ The values are in the settings file, the
    // launcher is the one file every machine has, and the older name is nowhere in them.
    let conf = settings_of(&home, &install);
    let runner = shown(&home, &install);
    assert!(conf.contains("HOST_KEY_CHECK=yes\n") && conf.contains("SERVICE=loop\n") && conf.contains("WAY=ssh\n") && !conf.contains("natlee-loop"), "{conf}");
    assert!(runner.contains("-o StrictHostKeyChecking=yes") && runner.contains(&format!(" telepy-{install}@127.0.0.1")) && !runner.contains("natlee-loop"), "{runner}");
    // 裝置上不留 log。/ No log is kept on the device.
    assert!(!runner.contains(".log") && !conf.contains(".log") && !home.join(format!(".ssh/telepy-{install}.log")).exists(), "{runner}");
    // 舊的走了：迴圈腳本、它的 log、crontab 那一行、程序；無關的 crontab 行與別台伺服器的腳本還在。
    // The old one is gone (script, its log, crontab line, process); unrelated crontab lines and the other server's script stay.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while old_runner.exists() || alive(&old_runner.to_string_lossy()) || home.join(".ssh/telepy-natlee.log").exists() {
        assert!(tokio::time::Instant::now() < deadline, "the old loop was left behind");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && cron.contains(&format!("@reboot /bin/sh '{}' >/dev/null 2>&1", new_runner.display())) && !cron.contains("natlee"), "{cron}");
    assert!(other.exists(), "another server's script stays");
    assert!(alive(&new_runner.to_string_lossy()), "the new loop runs");
    wait_online(&lab, &dev, true).await;
    let ev = events(&lab);
    for kind in ["standby_forward", "handover", "service_renamed"] {
        assert!(ev.iter().any(|e| e == kind), "{kind} event: {ev:?}");
    }
    assert!(!ev.iter().skip_while(|e| *e != "standby_forward").any(|e| e == "forward_released"), "the forward was never released during the switch: {ev:?}");

    // 再看一次：都是新名稱了，沒什麼要改。/ Surveyed again: everything is private now.
    let v = &r.json["view"];
    assert!(names(v, "older").is_empty(), "{v}");
    assert_eq!(v["rename"]["blocker"], "nothing_to_rename", "{v}");
    assert!(v["parts"].as_array().unwrap().iter().any(|p| p["kind"] == "service" && p["private"] == true), "{v}");
    assert_eq!(v["renamed_from"][0], "telepy-natlee-loop.sh");

    // 刪隧道（連裝置上的服務）：照代號清掉新迴圈、known_hosts、crontab 行。/ Delete with the service: cleaned up by the install id.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["service"]["stopped"], true, "{}", r.json["service"]);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while new_runner.exists() || new_kh.exists() || alive(&new_runner.to_string_lossy()) {
        assert!(tokio::time::Instant::now() < deadline, "the renamed service was left behind: {}", r.json["service"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && !cron.contains("telepy-"), "{cron}");
    assert!(other.exists(), "another server's script stays after the delete too");
    let gone = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM telepy_device_install WHERE tunnel_id = ?").bind(id).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert_eq!(gone, 0, "the record goes with the tunnel");
}

/// 新服務連不上：剛裝的拆掉、舊的沒動、隧道一直在線。/ The new service cannot connect: it is undone, the old one untouched.
#[tokio::test(flavor = "multi_thread")]
async fn a_rename_that_cannot_connect_is_undone() {
    // 只縮短這個 lab 的等待。/ Shortened for this lab only.
    let Some(lab) = Lab::start_with(|c| c.standby_wait = Duration::from_secs(8)).await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    lab.disconnect_device(&dev).await;
    let (old_runner, _old) = start_old_loop(&lab, &dev, &home).await;
    stub_crontab(&home, &format!("@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));
    // 新服務會在 PATH 找到這個壞掉的 ssh（舊迴圈是測試自己起的，看不到它）。/ The new service finds a broken ssh first.
    write_exec(&home.join("bin/ssh"), "#!/bin/sh\necho 'ssh: connect to host 127.0.0.1: Connection refused' >&2\nexit 255\n");

    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/rename", dev.tunnel_id), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["code"].as_str()), (Some(false), Some("standby_timeout")), "{rep:#}");
    // 裝置上沒有 log 可讀：Telepy 把同一道指令試跑一次，回報裡就有原因，試跑的暫存檔也沒留下。
    // There is no log on the device to read: Telepy runs the same command once, the report carries the reason, and
    // nothing of that run is left behind.
    assert!(rep["log"].as_str().unwrap_or("").contains("Connection refused"), "running the new service's command once explains it: {rep:#}");
    for ext in ["log", "try"] {
        assert!(!home.join(format!(".ssh/telepy-{}.{ext}", r.json["view"]["install_id"].as_str().unwrap())).exists(), "nothing of it stays on the device (.{ext})");
    }
    assert!(rep["undo"].as_array().unwrap().iter().any(|i| i["kind"] == "done"), "{rep:#}");
    let install = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert!(!home.join(format!(".ssh/telepy-{install}.sh")).exists() && !home.join(format!(".ssh/telepy-{install}.known_hosts")).exists(), "the new files are gone");
    assert!(old_runner.exists() && alive(&old_runner.to_string_lossy()), "the old service was never touched");
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("telepy-natlee-loop.sh") && !cron.contains(&install), "{cron}");
    assert!(lab.app.state.status.listen_ports().contains(&dev.reverse_port), "still online");
    assert!(lab.app.state.gateway.replace(dev.at(), "k7m2q9xd").is_some(), "the replacement ended: another can begin");
}

/// 另一台 Telepy 用**同一個 port**（兩台都是預設的）與同一把裝置金鑰：它的腳本釘的是它自己的主機金鑰，所以刪除這邊
/// 的通道時不碰它，金鑰也留著。
/// Another Telepy server on the **same port** (both on the default) with the same device key: its script pins its own
/// host keys, so deleting the tunnel here leaves it and the key alone.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_keeps_another_servers_service_on_the_same_port() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    std::fs::write(ssh.join("telepy_tunnel_ed25519"), "private\n").unwrap();
    std::fs::write(ssh.join("telepy_tunnel_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    // 別台：同一個 port，釘的是別台的主機金鑰。腳本是連線頁下載的那種寫法（路徑在變數裡、known_hosts 的內容寫在腳本裡）。
    // The other server: the same port, its own host key pinned, written the way a downloaded connection script is
    // (the path in a variable, the known_hosts lines in the script).
    let b_host = lab.keygen("server-b-host");
    let b_line = format!("telepy-b.example-{} {}", lab.gw_port, b_host.public.split_whitespace().take(2).collect::<Vec<_>>().join(" "));
    std::fs::write(ssh.join("telepy-b.known_hosts"), format!("{b_line}\n")).unwrap();
    let other = home.join("telepy-b.sh");
    std::fs::write(
        &other,
        format!(
            "#!/bin/bash\nKNOWN_HOSTS=\"$HOME/.ssh/telepy-b.known_hosts\"\ncat > \"$KNOWN_HOSTS\" <<'TELEPY_HOST_KEYS'\n{b_line}\nTELEPY_HOST_KEYS\nssh -i ~/.ssh/telepy_tunnel_ed25519 \\\n-o \"StrictHostKeyChecking=yes\" \\\n-o \"UserKnownHostsFile=$KNOWN_HOSTS\" \\\n-o \"HostKeyAlias=telepy-b.example-{port}\" \\\n-p {port} -NR '*:0:localhost:22' telepy@b.example\n",
            port = lab.gw_port
        ),
    )
    .unwrap();
    // 別台還有一行開機時直接跑 ssh 的 crontab（沒有腳本、現在沒在跑）：金鑰也要為它留著。
    // The other server also has a crontab line that runs ssh at boot (no script, not running now): the key stays for it too.
    let b_cron = format!("@reboot ssh -i ~/.ssh/telepy_tunnel_ed25519 -o UserKnownHostsFile=~/.ssh/telepy-b.known_hosts -o HostKeyAlias=telepy-b.example-{port} -p {port} -NR '*:0:localhost:22' telepy@b.example", port = lab.gw_port);
    // 啟動下面那個有空白的自己的腳本的行，路徑怎麼寫都拿掉（跳脫的空白、~、$HOME、引號、sh -c）；名字只是開頭一樣的、
    // 更長的路徑、它的 log、其他每一行都留著，一個位元組都不變（反斜線、空白、註解、空行）。
    // Lines that start this server's own spaced script below go, however they write its path (an escaped space, ~,
    // $HOME, quotes, sh -c); a name that only starts the same, a longer path, its log and every other line stay, byte
    // for byte (backslashes, blanks, comments, a blank line).
    let h = home.display();
    let cron_lines: Vec<(String, bool)> = vec![
        ("0 3 * * * echo keep-me".into(), true),
        (format!("@reboot {h}/.ssh/telepy-work\\ ours.sh"), false),
        (b_cron.clone(), true),
        ("@reboot sh ~/.ssh/telepy-work\\ ours.sh >/dev/null 2>&1".into(), false),
        (format!("@reboot {h}/.ssh/telepy-work ours.sh"), true),
        ("@reboot nohup \"$HOME/.ssh/telepy-work ours.sh\" &".into(), false),
        ("@reboot ~/.ssh/telepy-work\\ ours.sh.bak".into(), true),
        ("*/5 * * * * \"${HOME}\"/.ssh/'telepy-work ours.sh'".into(), false),
        (format!("@reboot /backup{h}/.ssh/\"telepy-work ours.sh\""), true),
        ("@reboot /bin/sh -c '~/.ssh/telepy-work\\ ours.sh'".into(), false),
        (format!("@reboot /usr/bin/true >> \"{h}/.ssh/telepy-work ours.sh.log\" 2>&1"), true),
        (format!("@reboot \"{h}/.ssh/telepy-work ours.sh\""), false),
        ("# a comment \\".into(), true),
        (String::new(), true),
        ("  0 4 * * * printf 'a\\\\b\\n' | tr -d '\\\\'\t".into(), true),
    ];
    let cron_text: String = cron_lines.iter().map(|(l, _)| format!("{l}\n")).collect();
    let cron_kept: String = cron_lines.iter().filter(|(_, stays)| *stays).map(|(l, _)| format!("{l}\n")).collect();
    stub_crontab(&home, &cron_text);
    // 這台自己的舊腳本：釘的是這台 gateway 的金鑰。/ This server's own older script pins this gateway's keys.
    let here: String = lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-gw {k}\n")).collect();
    assert!(!here.is_empty(), "the lab gateway has host keys");
    std::fs::write(ssh.join("telepy-a.known_hosts"), here).unwrap();
    let mine = home.join("telepy-ssh.sh");
    std::fs::write(&mine, format!("ssh -i ~/.ssh/telepy_tunnel_ed25519 -o UserKnownHostsFile=~/.ssh/telepy-a.known_hosts -p {} -NR '*:0:localhost:22' telepy@gw\n", lab.gw_port)).unwrap();
    // 檔名有空白的自己的腳本：它的前半段是別人的檔名，刪它不能刪到那個檔。
    // This server's own script with a space in its name: its first half names somebody's file, which must stay.
    let spaced = ssh.join("telepy-work ours.sh");
    std::fs::write(&spaced, format!("#!/bin/sh\nssh\t-i\t~/.ssh/telepy_tunnel_ed25519\t-p\t{}\t-NR\t0:localhost:22 telepy@gw\n", lab.gw_port)).unwrap();
    std::fs::write(ssh.join("telepy-work ours.log"), "log\n").unwrap();
    std::fs::write(ssh.join("telepy-work"), "somebody's\n").unwrap();
    // 別台的腳本，port 前面是 tab。/ Another server's script, a tab before its port.
    let tabbed = ssh.join("telepy-tabbed.sh");
    std::fs::write(&tabbed, "#!/bin/sh\nssh -i ~/.ssh/telepy_tunnel_ed25519 -p\t1 -NR 0:localhost:22 telepy@other\n").unwrap();

    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let others = r.json["others"].as_array().unwrap();
    assert!(others.iter().any(|o| o["name"] == "telepy-b.sh" && o["port"] == lab.gw_port), "the other server shows up although it shares the port: {}", r.json);
    assert!(!others.iter().any(|o| o["name"] == "telepy-ssh.sh"), "{}", r.json);

    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=true&remove_service=true", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let items = r.json["service"]["accounts"][0]["items"].as_array().unwrap().clone();
    let has = |kind: &str, what: &str, detail: &str| items.iter().any(|i| i["kind"] == kind && i["what"] == what && i["detail"].as_str().unwrap_or("").contains(detail));
    assert!(has("kept", "other-server", "telepy-b.sh"), "{items:?}");
    assert!(has("kept", "key", "another server"), "{items:?}");
    assert!(ssh.join("telepy_tunnel_ed25519").exists(), "the shared key stays");
    assert!(other.exists() && ssh.join("telepy-b.known_hosts").exists(), "the other server's script and known_hosts stay");
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap_or_default();
    assert!(cron.contains(&b_cron) && cron.contains("keep-me"), "the other server's crontab line stays: {cron}");
    assert_eq!(cron, cron_kept, "the lines that start this server's script go, the others stay as they were");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while mine.exists() || spaced.exists() || ssh.join("telepy-work ours.log").exists() {
        assert!(tokio::time::Instant::now() < deadline, "this server's own script goes");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ssh.join("telepy-work").exists(), "a file named like the first half of a path stays");
    assert!(tabbed.exists(), "the other server's script stays, a tab before its port or not");
}

/// 同一把裝置金鑰也給別台 Telepy 用（hdre 與新站就是）：刪這邊的隧道時，那把金鑰與連到別台的腳本都留著。
/// The same device key also serves another Telepy server: deleting the tunnel here keeps the key and that server's script.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_keeps_a_key_another_server_uses() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    // 一鍵加入的金鑰檔就是這條隧道的金鑰；另一台伺服器（port 57575）的腳本也用它。/ The join key, also used for port 57575.
    std::fs::write(ssh.join("telepy_tunnel_ed25519"), "private\n").unwrap();
    std::fs::write(ssh.join("telepy_tunnel_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    let other = home.join("hdre-tunnel.sh");
    std::fs::write(&other, "ssh -i ~/.ssh/telepy_tunnel_ed25519 -p 57575 -NR '*:0:localhost:22' telepy@hdre.example\n").unwrap();
    // 這台伺服器自己的舊腳本（同一把金鑰，連這台）照樣刪。/ This server's own script with the same key still goes.
    let mine = home.join("telepy-ssh.sh");
    std::fs::write(&mine, format!("ssh -i ~/.ssh/telepy_tunnel_ed25519 -p {} -NR '*:0:localhost:22' telepy@gw\n", lab.gw_port)).unwrap();

    // 盤點畫得出那張圖：連到別台的腳本（port 57575）、兩邊共用的金鑰。/ The survey feeds the map: the other server, the shared key.
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let others = r.json["others"].as_array().unwrap();
    assert!(others.iter().any(|o| o["name"] == "hdre-tunnel.sh" && o["port"] == 57575 && o["process"] == false), "{}", r.json);
    assert!(r.json["shared_key"].as_str().unwrap_or("").ends_with(".ssh/telepy_tunnel_ed25519"), "{}", r.json);
    assert_eq!(r.json["server_port"], lab.gw_port.to_string());

    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=true&remove_service=true", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let items = r.json["service"]["accounts"][0]["items"].as_array().unwrap().clone();
    let has = |kind: &str, what: &str, detail: &str| items.iter().any(|i| i["kind"] == kind && i["what"] == what && i["detail"].as_str().unwrap_or("").contains(detail));
    assert!(has("kept", "other-server", "hdre-tunnel.sh"), "{items:?}");
    assert!(has("kept", "key", "another server"), "{items:?}");
    assert!(ssh.join("telepy_tunnel_ed25519").exists() && ssh.join("telepy_tunnel_ed25519.pub").exists(), "the shared key stays");
    assert!(other.exists(), "the other server's script stays");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while mine.exists() {
        assert!(tokio::time::Instant::now() < deadline, "this server's own script was left behind: {items:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 沒寫 `-i` 的服務用帳號的預設金鑰（hdre 遷移腳本遇到舊通道沒指定金鑰時就這樣裝）：盤點認得、刪除清得掉；
/// 預設金鑰本身是那個人自己的檔案，留著。/ A service without `-i` uses the account's default key: the survey finds it,
/// the delete removes it, and the default key itself (the person's own file) stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_service_without_a_key_file_is_found_by_the_default_key() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    // 這個帳號的預設金鑰就是這條通道的金鑰。/ The account's default key is the tunnel key.
    std::fs::write(ssh.join("id_ed25519"), "private\n").unwrap();
    std::fs::write(ssh.join("id_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    // 一個沒寫金鑰、連這台 gateway 的服務腳本，與一個看起來像那樣在跑的程序（假的 ssh，只是睡著）。路徑裡的 `-i`
    // （安裝代號以 i 開頭：`telepy-id4tzeb5.known_hosts`）不是 `-i <金鑰>`：natlee-macbook 改名後就因此認不出來。
    // A script without a key that dials this gateway, and a process that looks like one (a fake ssh that sleeps).
    // The `-i` inside a path (an install id starting with i) is no `-i <key>`: a renamed MacBook went unrecognised.
    let known = format!("UserKnownHostsFile={}/.ssh/telepy-id4tzeb5.known_hosts", home.display());
    let unit = home.join("telepy-natlee.sh");
    std::fs::write(&unit, format!("ssh -N -o BatchMode=yes -o {known} -p {} -R '*:0:localhost:22' telepy@127.0.0.1\n", lab.gw_port)).unwrap();
    std::fs::create_dir_all(home.join("bin")).unwrap();
    // 一秒一秒地睡：被停掉之後，它開的 sleep 最多再留一秒。/ One second at a time: once it is stopped, the sleep it started is gone within a second.
    write_exec(&home.join("bin/ssh"), "#!/bin/sh\nwhile :; do sleep 1; done\n");
    let _fake = Command::new(home.join("bin/ssh"))
        .args(["-N", "-o", "BatchMode=yes", "-o", &known, "-p", &lab.gw_port.to_string(), "-R", "*:0:localhost:22", "telepy@127.0.0.1"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // 不連這台的、沒寫金鑰的腳本：不是它的。/ One without a key that dials elsewhere: not this tunnel's.
    let other = home.join("elsewhere.sh");
    std::fs::write(&other, "ssh -N -p 2222 -R '*:0:localhost:22' telepy@other.example\n").unwrap();

    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let parts = r.json["parts"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["kind"] == "script" && p["name"].as_str().unwrap_or("").ends_with("telepy-natlee.sh")), "{}", r.json);
    assert!(parts.iter().any(|p| p["kind"] == "process" && p["name"].as_str().unwrap_or("").contains("bin/ssh -N")), "{}", r.json);
    assert!(!parts.iter().any(|p| p["name"].as_str().unwrap_or("").contains("elsewhere")), "{}", r.json);

    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=true&remove_service=true", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while unit.exists() || alive(&home.join("bin/ssh").to_string_lossy()) {
        assert!(tokio::time::Instant::now() < deadline, "left behind: {}", r.json["service"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ssh.join("id_ed25519").exists() && other.exists(), "the person's own key and the unrelated script stay");
}

/// launchd 的 plist 把每個參數放在自己的 `<string>` 裡：盤點要把它讀成一行指令（hdre 遷移腳本在 Mac 上裝的 LaunchAgent
/// 沒寫 `-i`，靠預設金鑰認）。只盤點，不碰真的 launchctl。/ A plist's arguments are read as one command line (survey only).
#[tokio::test(flavor = "multi_thread")]
async fn a_launch_agent_plist_is_read_as_a_command_line() {
    if !cfg!(target_os = "macos") {
        return; // 只有 macOS 有 launchctl，那一段才會跑。/ The launchd part only runs where launchctl exists.
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("Library/LaunchAgents")).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    std::fs::write(home.join(".ssh/id_ed25519"), "private\n").unwrap();
    std::fs::write(home.join(".ssh/id_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    let args = ["/usr/bin/ssh", "-N", "-o", "BatchMode=yes", "-o", &format!("UserKnownHostsFile={}/.ssh/telepy_natlee_known_hosts", home.display()), "-p", &lab.gw_port.to_string(), "-R", "*:0:localhost:22", "telepy@127.0.0.1"];
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>info.natlee.telepy</string>\n<key>ProgramArguments</key><array>\n{}</array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n",
        args.iter().map(|a| format!("<string>{a}</string>\n")).collect::<String>()
    );
    std::fs::write(home.join("Library/LaunchAgents/info.natlee.telepy.plist"), plist).unwrap();
    std::fs::write(home.join(".ssh/telepy_natlee_known_hosts"), "x\n").unwrap();

    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(names(&r.json, "older"), vec!["info.natlee.telepy".to_string()], "{}", r.json);
    let parts = r.json["parts"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["what"] == "known_hosts" && p["name"].as_str().unwrap_or("").ends_with("telepy_natlee_known_hosts")), "the plist's known_hosts is read too: {}", r.json);
}

/// 新格式的安裝會跑的指令：問它的啟動腳本（`show`）。/ The command a new-layout install runs, by asking its launcher.
fn shown(home: &Path, install: &str) -> String {
    let launcher = home.join(format!(".ssh/telepy-{install}.sh"));
    assert!(std::fs::read_to_string(&launcher).unwrap() == telepy_server::device_install::conf::LAUNCHER, "the launcher of {install} is the one file every install has");
    let o = std::process::Command::new("/bin/sh").arg(&launcher).arg("show").env("HOME", home).output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// 新格式的安裝的設定檔。/ A new-layout install's settings file.
fn settings_of(home: &Path, install: &str) -> String {
    let text = std::fs::read_to_string(home.join(format!(".ssh/telepy-{install}.install"))).unwrap();
    let conf = telepy_server::device_install::conf::Conf::parse(&text);
    assert_eq!(conf.check(), Ok(()), "{text}");
    // 跟一鍵加入寫的同一個版面（Conf::render 的分組與順序），也帶著哪條通道。/ The join's layout (Conf::render's groups
    // and order), and which tunnel it is.
    assert_eq!(conf.render(), text, "a reinstall from Telepy lays the settings out as Conf::render does");
    assert!(conf.get("TUNNEL_ID").is_some_and(|t| t.parse::<i64>().is_ok()), "{text}");
    text
}

/// 一條跑一次的通道 ssh，登入名稱由呼叫的人給（`telepy` 或 `telepy-<代號>`）。/ One tunnel ssh under a given login name.
fn tunnel_ssh(lab: &Lab, dev: &Device, user: &str) -> Child {
    Command::new("ssh")
        .args(["-F", "/dev/null", "-N", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "ExitOnForwardFailure=yes", "-o", "LogLevel=ERROR"])
        .arg("-i")
        .arg(&dev.key.path)
        .args(["-p", &lab.gw_port.to_string(), "-R", &format!("0:127.0.0.1:{}", dev.target.port), &format!("{user}@127.0.0.1")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

/// 交接只收這次新裝的服務：登入名稱帶著新代號的那條連線才當備援。裝置上別的東西（同一把金鑰的舊重複安裝、帶別的代號
/// 的）剛好在這時重連，照平常被拒；以前它會被當成接手的那個，接著新舊服務一起被拆掉。
/// A handover only accepts the service just installed: the connection whose login name carries the new id becomes the
/// standby. Anything else on the device reconnecting meanwhile (an older duplicate with the same key, one carrying
/// another id) is refused as usual; it used to be taken for the one taking over, and then both services were removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_handover_only_accepts_the_new_installs_connection() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    let gw = lab.app.state.gateway.clone();
    let port = dev.reverse_port;
    let old = gw.forward_conn(port).expect("the device is connected");
    assert_eq!(gw.install_of(old), None, "a service installed before carries no id");
    let new_id = "k7m2q9xd";
    // 別條通道的 port、已經有一個更換在進行：開不了。/ Another tunnel's port, or a replacement under way already: none begins.
    let someone_else = telepy_server::ports::Device::new(dev.tunnel_id + 1000, dev.at().port, &dev.key.public);
    assert!(gw.replace(someone_else, new_id).is_none());
    let replacement = gw.replace(dev.at(), new_id).expect("the tunnel is up");
    assert!(gw.replace(dev.at(), "zzzzzzzz").is_none());
    // 被拒的那幾種：ssh 因為 ExitOnForwardFailure（或登入失敗）自己結束，從來沒排進去。
    // The refused ones: ssh exits (ExitOnForwardFailure, or a failed login) and none ever gets in line.
    for user in ["telepy", "telepy-zzzzzzzz", "telepy-BAD_ID", "telepy-", "telepyk7m2q9xd", "telepy+k7m2q9xd"] {
        let mut ssh = tunnel_ssh(&lab, &dev, user);
        let status = tokio::time::timeout(Duration::from_secs(20), ssh.wait()).await.unwrap_or_else(|_| panic!("{user}: ssh kept running, so it was taken for the new service")).unwrap();
        assert!(!status.success(), "{user}");
        assert_eq!(replacement.candidate(), None, "{user} is not the new install");
        assert_eq!(gw.forward_conn(port), Some(old), "{user}");
    }
    let _new = tunnel_ssh(&lab, &dev, &format!("telepy-{new_id}"));
    let new = in_line(&replacement).await;
    assert_eq!(gw.install_of(new).as_deref(), Some(new_id));
    assert!(replacement.promote(new).await);
    assert_eq!(gw.forward_conn(port), Some(new));
    // 舊的 = 不是新服務的任何連線，不是「開始時的那一條」：它走了，剩下的新服務自己不算。/ The older one is any connection that is not
    // the new service's, not the one it began with: once that is gone, the new service itself does not count.
    assert!(replacement.others(), "the older service is still connected");
    lab.kill_device(&dev).await;
    common::wait::until("only the new service to be left", common::wait::LIMIT, || !replacement.others()).await;
    assert_eq!(replacement.carrier(), Carrier::New);
    drop(replacement);
    // 更換結束之後，帶著代號的連線也跟平常一樣：port 有人在用就被拒。/ With no replacement open a tagged login is refused like any other.
    let mut late = tunnel_ssh(&lab, &dev, &format!("telepy-{new_id}"));
    let status = tokio::time::timeout(Duration::from_secs(20), late.wait()).await.expect("no replacement is open").unwrap();
    assert!(!status.success());
}

/// 等新服務的連線排進名單。/ Wait for the new service's connection to be in line.
async fn in_line(replacement: &telepy_server::gateway::Replacement) -> u64 {
    common::wait::some("the new service to be in line", common::wait::LIMIT, async || replacement.candidate()).await
}

/// 連線歷史跟著主轉發走：每一段一列（照寫入的順序讀），一段結束了下一段才開始，只有最後一段開著，端點列就是它；剛好 `periods`
/// 段。紀錄是背景照順序寫的，所以等它寫完。/ The connection history follows the primary forward: one
/// row per period (read in insertion order), each ending before the next begins, only the last open, and the endpoint
/// row is that one; exactly `periods` rows. The records are written in the background, in order, so this
/// waits for them.
async fn history_follows_the_forward(lab: &Lab, tunnel_id: i64, periods: usize) {
    let db = &lab.app.state.db;
    let consistent = async || {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as("SELECT connected_at, disconnected_at FROM telepy_tunnel_session WHERE tunnel_id = ? ORDER BY id").bind(tunnel_id).fetch_all(&db.read).await.unwrap();
        let endpoint: Option<String> = sqlx::query_scalar("SELECT connected_at FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(tunnel_id).fetch_optional(&db.read).await.unwrap();
        let Some((last, earlier)) = rows.split_last() else { return false };
        let closed_in_turn = rows.windows(2).all(|w| w[0].1.as_deref().is_some_and(|end| end >= w[0].0.as_str() && end <= w[1].0.as_str()));
        rows.len() == periods && last.1.is_none() && earlier.iter().all(|r| r.1.is_some()) && closed_in_turn && endpoint.as_deref() == Some(last.0.as_str())
    };
    common::wait::until_async("the connection history to follow the forward", common::wait::LIMIT, consistent).await;
}

/// 等到這個 port 的 forward 變成（或不再是）某條連線。/ Wait until the port's forward is what the caller expects.
async fn wait_forward(gw: &telepy_server::gateway::Gateway, port: u16, what: &str, want: impl Fn(Option<u64>) -> bool) -> Option<u64> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let now = gw.forward_conn(port);
        if want(now) {
            return now;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: the forward is {now:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 更換服務時的名單，用真的 ssh 走一遍（每種順序在 `gateway/line.rs` 的表裡）：新的接手後斷了，通道回到舊的身上、真的帶得動；
/// 開始拆舊的之後只收新的，它斷了也不回頭；更換結束時舊的沒停，它就還在後面；沒接手的新服務在更換結束時被掛斷。
/// A port's line during a replacement, with real ssh (every order is in the table of `gateway/line.rs`): when the new
/// service drops after taking over, the older one carries the tunnel again, and really does; once the older one is being
/// removed only the new one is taken in, and its drop does not go back; an older one that was not stopped is still next in
/// line when the replacement ends; a new service that never took over is hung up at the end.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_in_line_carries_the_tunnel_except_while_the_older_service_is_removed() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let gw = lab.app.state.gateway.clone();
    let port = dev.reverse_port;
    let old = gw.forward_conn(port).expect("the device is connected");
    let new_id = "k7m2q9xd";
    let tagged = format!("telepy-{new_id}");
    let refused = async |user: &str| {
        let mut ssh = tunnel_ssh(&lab, &dev, user);
        let status = tokio::time::timeout(Duration::from_secs(20), ssh.wait()).await.unwrap_or_else(|_| panic!("{user} was let in")).unwrap();
        assert!(!status.success(), "{user}");
    };

    // 1. 拆舊的之前就斷了。/ Dropped before the older one is removed.
    let replacement = gw.replace(dev.at(), new_id).expect("the tunnel is up");
    let mut first = tunnel_ssh(&lab, &dev, &tagged);
    let conn = in_line(&replacement).await;
    assert!(replacement.promote(conn).await);
    refused("telepy").await;
    first.kill().await.unwrap();
    wait_forward(&gw, port, "the older service, next in line", |c| c == Some(old)).await;
    assert_eq!(replacement.carrier(), Carrier::Other);
    assert!(!replacement.start_removal(), "the older service carries the tunnel: it must not be stopped");
    assert_eq!(lab.backend_exec(&dev, "pi", "echo back").await.unwrap().trim(), "back");
    drop(replacement);

    // 2. 正在拆舊的：不回頭，只收新的。/ While the older one is removed: no return, and only the new one is taken in.
    let replacement = gw.replace(dev.at(), new_id).expect("the tunnel is up");
    let mut second = tunnel_ssh(&lab, &dev, &tagged);
    let conn = in_line(&replacement).await;
    assert!(replacement.promote(conn).await);
    assert!(replacement.start_removal());
    second.kill().await.unwrap();
    wait_forward(&gw, port, "released", |c| c.is_none()).await;
    assert!(gw.conn_alive(old), "the older connection is still there, and gets no more work");
    refused("telepy").await;
    refused("telepy-zzzzzzzz").await;
    let mut third = tunnel_ssh(&lab, &dev, &tagged);
    wait_forward(&gw, port, "the new service reconnects", |c| c.is_some()).await;
    assert_eq!(replacement.carrier(), Carrier::New);

    // 3. 更換結束，舊的其實沒停：它還在後面。/ The replacement ends and the older one was not stopped after all: still next.
    drop(replacement);
    assert_eq!(gw.forward_conn(port).and_then(|c| gw.install_of(c)).as_deref(), Some(new_id), "the new service carries on");
    third.kill().await.unwrap();
    wait_forward(&gw, port, "the older service again", |c| c == Some(old)).await;
    assert_eq!(lab.backend_exec(&dev, "pi", "echo still").await.unwrap().trim(), "still");

    // 4. 沒接手就結束：掛斷它。/ The end comes before it took over: it is hung up.
    let replacement = gw.replace(dev.at(), new_id).expect("the tunnel is up");
    let mut waiting = tunnel_ssh(&lab, &dev, &tagged);
    in_line(&replacement).await;
    drop(replacement);
    let status = tokio::time::timeout(Duration::from_secs(20), waiting.wait()).await.expect("the waiting service is disconnected").unwrap();
    assert!(!status.success());
    assert_eq!(gw.forward_conn(port), Some(old), "the service that carries the tunnel is untouched");
    // 舊的、第一次、舊的、第二次、第三次、舊的。/ The older one, the first, the older one, the second, the third, the older one.
    history_follows_the_forward(&lab, dev.tunnel_id, 6).await;
}

/// 真的改名一次，同時裝置上有一份沒帶代號的重複服務每秒重連：它在交接期間一直被拒，接手的是新裝的服務，改完之後
/// 帶著通道的連線登入名稱裡是這條通道的安裝代號，通道一直在線上。
/// A real rename while an untagged duplicate of the service on the device reconnects every second: it is refused all
/// through the handover, the service just installed takes over, and afterwards the connection carrying the tunnel
/// logged in with this tunnel's install id; the tunnel stays up.
#[tokio::test(flavor = "multi_thread")]
async fn a_duplicate_service_cannot_take_over_during_a_rename() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("dup-box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "dup-box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    lab.disconnect_device(&dev).await;
    let (old_runner, _old) = start_old_loop(&lab, &dev, &home).await;
    // 重複的那一份：同一把金鑰、另一個手寫的名稱，被拒了就每秒再試。/ The duplicate: the same key under another
    // hand-written name, retrying every second while refused.
    let dup = home.join(".ssh/telepy-copy-loop.sh");
    write_exec(&dup, &loop_body(&lab, &dev, &home, "copy").replace("telepy-copy.known_hosts", "copy_known_hosts"));
    let _dup = Command::new("/bin/sh").arg(&dup).env("HOME", &home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
    stub_crontab(&home, &format!("@reboot sh {} >/dev/null 2>&1\n@reboot sh {} >/dev/null 2>&1\n", old_runner.display(), dup.display()));
    tokio::time::sleep(Duration::from_secs(2)).await;

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/rename"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["report"]["ok"], true, "{:#}", r.json["report"]);
    let install = lab.app.get(&format!("/api/reverse/server/{id}/device-install"), Some(&alice.token)).await.json["install_id"].as_str().unwrap().to_string();
    let gw = lab.app.state.gateway.clone();
    let holder = gw.forward_conn(dev.reverse_port).expect("the tunnel is up after the rename");
    assert_eq!(gw.install_of(holder).as_deref(), Some(install.as_str()), "the connection carrying the tunnel is the new service's");
    assert_eq!(lab.backend_exec(&dev, "pi", "echo up").await.unwrap().trim(), "up");
    assert!(!old_runner.exists() && !dup.exists(), "both older copies are gone");
}

/// 更新檔案：較早格式的安裝（值寫在迴圈腳本裡）換成設定檔格式，怎麼連完全照舊——這台機器自己的選項留著、路線不重選、
/// 「怎麼連」的紀錄不動，只是換了新的安裝代號；換完之後盤點認得它是新格式，就沒有東西可以再更新。
/// Updating the files: an earlier-layout install (its values in the loop script) moves to the settings layout with the
/// way it connects left exactly as it is: the machine's own options stay, no route is chosen anew and the recorded way
/// in is untouched; only the install id is new. Afterwards the survey knows the layout and there is nothing to update.
#[tokio::test(flavor = "multi_thread")]
async fn updating_the_files_moves_an_earlier_install_to_the_settings_layout_with_its_route_kept() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("old-box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "old-box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    let before = lab.app.get(&format!("/api/reverse/server/{id}/device-install"), Some(&alice.token)).await.json["install_id"].as_str().unwrap().to_string();
    lab.disconnect_device(&dev).await;
    // 較早格式、用代號取名的迴圈（一鍵加入以前裝的那種）。/ An earlier-layout loop named after the id (what the join used to install).
    let (old_runner, _old) = start_id_loop(&lab, &dev, &home, &before).await;
    std::fs::write(home.join(format!(".ssh/telepy-{before}.install")), format!("INSTALL_ID={before}\nTUNNEL_ID=999\nSERVER=https://old.example\nINSTALLER=pi\nSYSTEM=Lab (Linux test)\nCLIENT=OpenSSH_9.9\nKEEPALIVE=ssh\nCARRIER=none\n")).unwrap();
    std::fs::write(home.join(format!(".ssh/telepy-{before}-uninstall.sh")), "#!/bin/sh\n").unwrap();
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n@reboot {} >/dev/null 2>&1\n", old_runner.display()));

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["layout"].as_str(), r.json["update"]["possible"].as_bool()), (Some("earlier"), Some(true)), "{}", r.json);
    assert_eq!(r.json["rename"]["possible"], false, "its names are right already: only the layout is older: {}", r.json);
    let way_before = lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await.json["way_in"].clone();

    let (r, lines) = common::log::said(&lab.app, &alice.token, axum::http::Method::POST, &format!("/api/reverse/server/{id}/device-install/update"), serde_json::json!({})).await;
    let rep = &r.json["report"];
    assert_eq!(rep["ok"], true, "{rep:#}");
    assert!(rep["transport"].is_null(), "an update is no switch: {rep:#}");
    assert!(lines.iter().any(|(kind, text)| kind == "service_renamed" && text.contains(" moved to the settings layout ") && text.contains(" by alice;")), "{lines:?}");
    let after = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert_ne!(after, before);
    assert_eq!((r.json["view"]["layout"].as_str(), r.json["view"]["update"]["possible"].as_bool()), (Some("settings"), Some(false)), "{}", r.json["view"]);
    assert_eq!(lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await.json["way_in"], way_before, "the recorded way in is untouched");
    // 新安裝：同一把金鑰、同一台伺服器與 port、這台機器自己的選項留著；舊紀錄裡的安裝資訊帶過來，意思不同的同名欄位不帶。
    // 哪條通道由伺服器寫（舊檔寫錯的也蓋掉）；沒設公開網址，SERVER 照舊檔。
    // The new install: the same key, server and port, the machine's own options kept; the old record's install facts
    // come along, its same-named fields of another meaning do not. The server writes which tunnel it is (over a wrong
    // one in the old file); with no public URL set, SERVER is the old file's.
    let conf = settings_of(&home, &after);
    for needle in ["WAY=ssh\n", "CLIENT=openssh\n", "GATEWAY_HOST=127.0.0.1\n", &format!("GATEWAY_PORT={}\n", lab.gw_port), &format!("KEY={}\n", dev.key.path.display()), "KEEPALIVE=5\n", "ARG=-F\nARG=/dev/null\n", "ARG=LogLevel=ERROR\n", "INSTALLER=pi\n", "SYSTEM=Lab (Linux test)\n", "SERVICE=loop\n", &format!("TUNNEL_ID={id}\n"), "SERVER=https://old.example\n"] {
        assert!(conf.contains(needle), "missing {needle:?} in:\n{conf}");
    }
    assert!(!conf.contains("OpenSSH_9.9") && !conf.contains("KEEPALIVE=ssh") && !conf.contains("CARRIER="), "{conf}");
    let line = shown(&home, &after);
    assert!(line.contains(" -F /dev/null ") && line.contains(" -o ServerAliveInterval=5 ") && line.contains(&format!(" telepy-{after}@127.0.0.1")) && !line.contains("ProxyCommand"), "{line}");
    assert_eq!(lab.backend_exec(&dev, "pi", "echo up").await.unwrap().trim(), "up");
    // 舊的那個代號的東西都走了，舊代號記在這條通道名下。/ Everything of the old id is gone, and the id is in the
    // ledger under this tunnel.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let left: Vec<String> = std::fs::read_dir(home.join(".ssh")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(&before)).collect();
        if left.is_empty() && !alive(&format!("telepy-{before}")) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "left of the old install: {left:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let ledger: Option<i64> = sqlx::query_scalar("SELECT tunnel_id FROM telepy_device_install_retired WHERE install_id = ?").bind(&before).fetch_optional(&lab.app.state.db.read).await.unwrap();
    assert_eq!(ledger, Some(id));
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && cron.contains(&format!("telepy-{after}.sh")) && !cron.contains(&before), "{cron}");
    // 已經是新格式：再更新一次不會換代號（沒有東西要做）。/ Already in the layout: another update changes nothing.
    let again = lab.app.post(&format!("/api/reverse/server/{id}/device-install/update"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text);
    assert_eq!((again.json["report"]["ok"].as_bool(), again.json["report"]["code"].as_str(), again.json["view"]["install_id"].as_str()), (Some(false), Some("already_settings"), Some(after.as_str())), "{}", again.json["report"]);
}

/// 一鍵加入時用 `--ssh-dir` 指到別處的安裝（家目錄在 tmpfs 上的機器靠它）：伺服器重裝時新檔案留在同一個目錄（照金鑰
/// 所在的地方，不是寫回 `~/.ssh`），刪除通道時也從啟動它的那一行找到那個目錄，裡面什麼都不留。
/// An install the join put elsewhere with `--ssh-dir` (a machine whose home is on tmpfs depends on it): a reinstall
/// from the server keeps the new files in that same folder (where the key is, not back in `~/.ssh`), and deleting the
/// tunnel finds the folder from the line that starts the launcher and leaves nothing in it.
#[tokio::test(flavor = "multi_thread")]
async fn an_install_outside_the_ssh_folder_stays_there_and_is_removed_from_there() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("tmpfs-box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    let persist = home.join("persist/telepy");
    std::fs::create_dir_all(&persist).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "tmpfs-box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    lab.disconnect_device(&dev).await;
    // 一鍵加入留下的樣子：金鑰叫 telepy_tunnel_ed25519，在 --ssh-dir 的目錄裡；一個手寫名稱的舊迴圈用它。
    // What a join leaves: the key is named telepy_tunnel_ed25519 and sits in the --ssh-dir folder; an older,
    // hand-named loop runs with it.
    let key = persist.join("telepy_tunnel_ed25519");
    std::fs::copy(&dev.key.path, &key).unwrap();
    std::fs::write(persist.join("telepy_tunnel_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let old_runner = persist.join("telepy-natlee-loop.sh");
    write_exec(
        &old_runner,
        &format!(
            "#!/bin/sh\nwhile :; do\n    ssh -F /dev/null -N -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o BatchMode=yes -o IdentitiesOnly=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o LogLevel=ERROR -i {} -p {} -R '*:0:127.0.0.1:{}' telepy@127.0.0.1 >/dev/null 2>&1\n    sleep 1\ndone\n",
            key.display(),
            lab.gw_port,
            dev.target.port
        ),
    );
    let _old = Command::new("/bin/sh").arg(&old_runner).env("HOME", &home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
    wait_online(&lab, &dev, true).await;
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/rename"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["report"]["ok"], true, "{:#}", r.json["report"]);
    let install = r.json["view"]["install_id"].as_str().unwrap().to_string();
    // 新檔案在原來那個目錄；~/.ssh 裡一個都沒有。/ The new files are in that same folder; none of them in ~/.ssh.
    for name in [format!("telepy-{install}.sh"), format!("telepy-{install}.install"), format!("telepy-{install}.known_hosts")] {
        assert!(persist.join(&name).is_file(), "{name} is next to the key");
        assert!(!home.join(".ssh").join(&name).exists(), "{name} was not written back to ~/.ssh");
    }
    let conf = std::fs::read_to_string(persist.join(format!("telepy-{install}.install"))).unwrap();
    assert!(conf.contains(&format!("KEY={}\n", key.display())) && conf.contains(&format!("KNOWN_HOSTS={}/telepy-{install}.known_hosts\n", persist.display())) && conf.contains("SERVICE=loop\n"), "{conf}");
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains(&format!("@reboot /bin/sh '{}/telepy-{install}.sh'", persist.display())) && cron.contains("keep-me") && !cron.contains("natlee-loop"), "{cron}");
    assert_eq!(lab.backend_exec(&dev, "pi", "echo up").await.unwrap().trim(), "up");
    // 盤點認得它是新格式（設定檔在非預設的目錄也找得到）。/ The survey knows it is the settings layout, also in a
    // folder that is not the default one.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(names(&r.json, "older").is_empty() && names(&r.json, "extra").is_empty(), "{}", r.json);
    // 手動移除的提示指到真正的那支啟動腳本（不是 ~/.ssh 裡不存在的移除腳本）。/ The hint for removing it by hand
    // names the real launcher (not an uninstall script in ~/.ssh that does not exist).
    let check = lab.app.get(&format!("/api/reverse/server/{id}/delete-check"), Some(&alice.token)).await;
    assert_eq!(check.status, StatusCode::OK, "{}", check.text);
    assert_eq!(check.json["uninstall_script"].as_str(), Some(format!("sh {}/telepy-{install}.sh uninstall", persist.display()).as_str()), "{}", check.text);

    // 刪除通道：那個目錄裡什麼都不剩，金鑰也是。/ Deleting the tunnel leaves nothing in that folder, the key neither.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let left: Vec<String> = std::fs::read_dir(&persist).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        if left.is_empty() && !alive(&format!("telepy-{install}")) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "left in the folder: {left:?}; report: {:#}", r.json["service"]);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && !cron.contains("@reboot"), "{cron}");
}

/// 用安裝代號取名、正在跑的重連迴圈（一鍵加入裝的那種）。/ A running reconnect loop named after the install id.
async fn start_id_loop(lab: &Lab, dev: &Device, home: &Path, install: &str) -> (PathBuf, Child) {
    let runner = home.join(format!(".ssh/telepy-{install}.sh"));
    let body = loop_body(lab, dev, home, install);
    write_exec(&runner, &body);
    let child = Command::new("/bin/sh").arg(&runner).env("HOME", home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
    wait_online(lab, dev, true).await;
    (runner, child)
}

fn loop_body(lab: &Lab, dev: &Device, home: &Path, id: &str) -> String {
    format!(
        "#!/bin/sh\n# Telepy reverse tunnel {id}: reconnects forever.\nwhile :; do\n    ssh -F /dev/null -N -o StrictHostKeyChecking=no -o UserKnownHostsFile={kh} -o BatchMode=yes -o IdentitiesOnly=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o LogLevel=ERROR -i {key} -p {port} -R '0:127.0.0.1:{target}' telepy@127.0.0.1 >> {log} 2>&1\n    sleep 1\ndone\n",
        kh = home.join(format!(".ssh/telepy-{id}.known_hosts")).display(),
        key = dev.key.path.display(),
        port = lab.gw_port,
        target = dev.target.port,
        log = home.join(format!(".ssh/telepy-{id}.log")).display(),
    )
}

/// 重新加入後，刪掉的隧道留下的迴圈（同一把金鑰檔、沒在跑）：不是「要改名」，是多出來的一份；帳本認得它的代號，
/// 拿掉它的時候隧道一直在線。
/// After a rejoin a deleted tunnel's loop is left (same key file, not running): an extra copy, not a name to change;
/// the ledger knows its id, and removing it never drops the tunnel.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_tunnels_leftover_is_an_extra_copy_removed_without_a_drop() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("router", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "router", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    let r = lab.app.get(&format!("/api/reverse/server/{id}/device-install"), Some(&alice.token)).await;
    let install = r.json["install_id"].as_str().unwrap().to_string();
    lab.disconnect_device(&dev).await;
    let (current, _running) = start_id_loop(&lab, &dev, &home, &install).await;
    // 刪掉的隧道（帳本裡有）留下的迴圈與 known_hosts，開機時會跟現在的搶。/ A deleted tunnel's loop that would fight it on boot.
    let retired = "6m35fshq";
    sqlx::query("INSERT INTO telepy_device_install_retired (install_id, tunnel_id, tunnel_name, user_id, retired_at) VALUES (?, 999, 'router-before', ?, '2026-10-29 18:50:00.000000')")
        .bind(retired)
        .bind(alice.id)
        .execute(&lab.app.state.db.write)
        .await
        .unwrap();
    let leftover = home.join(format!(".ssh/telepy-{retired}.sh"));
    let leftover_kh = home.join(format!(".ssh/telepy-{retired}.known_hosts"));
    let leave_it = |then: &str| {
        write_exec(&leftover, &loop_body(&lab, &dev, &home, retired));
        // 它是這台伺服器的舊安裝，所以釘的是這台 gateway 的金鑰（釘別台金鑰的會被當成別台的，不碰）。
        // An older install of this server, so it pins this gateway's keys (one pinning other keys is another server's).
        let here: String = lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-gw {k}\n")).collect();
        std::fs::write(&leftover_kh, here).unwrap();
        stub_crontab_then(&home, &format!("0 3 * * * echo keep-me\n@reboot sh {} >/dev/null 2>&1\n@reboot sh {} >/dev/null 2>&1\n", current.display(), leftover.display()), then);
    };
    leave_it(":");

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = r.json.clone();
    assert_eq!(names(&v, "extra"), vec![format!("telepy-{retired}.sh")], "{v:#}");
    assert!(names(&v, "older").is_empty(), "not a name to change: {v:#}");
    assert_eq!((v["tidy"]["possible"].clone(), v["rename"]["blocker"].clone()), (Value::Bool(true), Value::from("extra")), "{v:#}");
    let part = v["parts"].as_array().unwrap().iter().find(|p| p["name"] == format!("telepy-{retired}.sh")).unwrap().clone();
    assert_eq!((part["retired"]["tunnel_name"].as_str(), part["retired"]["tunnel_id"].as_i64()), (Some("router-before"), Some(999)), "{part}");
    let list = lab.app.get("/api/reverse/server/keys", Some(&alice.token)).await;
    let item = list.json.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!(item["device_install"]["extra"][0], format!("telepy-{retired}.sh"), "{item}");

    let watch = {
        let state = lab.app.state.clone();
        let port = dev.reverse_port;
        tokio::spawn(async move {
            for _ in 0..800 {
                if !state.status.listen_ports().contains(&port) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        })
    };
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/tidy"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!(rep["ok"], true, "{rep:#}");
    let steps: Vec<String> = rep["steps"].as_array().unwrap().iter().map(|s| format!("{}:{}", s["id"].as_str().unwrap(), s["state"].as_str().unwrap())).collect();
    assert_eq!(steps, ["survey:done", "remove:done", "confirm:done"], "{rep:#}");
    assert!(!watch.await.unwrap(), "the tunnel never went offline");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while leftover.exists() || leftover_kh.exists() {
        assert!(tokio::time::Instant::now() < deadline, "the leftover was not removed: {rep:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(current.exists() && alive(&current.to_string_lossy()), "the tunnel's own loop stays and runs");
    assert!(dev.key.path.exists(), "the key stays");
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && cron.contains(&current.display().to_string()) && !cron.contains(retired), "{cron}");
    let told = async || -> Vec<(String, String)> { sqlx::query_as("SELECT event, message FROM telepy_gateway_event WHERE event LIKE 'service_extra%' ORDER BY id").fetch_all(&lab.app.state.db.read).await.unwrap() };
    let removed = common::line("service_extra_removed", format!("alice removed the extra device service of router: telepy-{retired}.sh"));
    assert_eq!(told().await, removed);
    let v = &r.json["view"];
    assert!(names(v, "extra").is_empty() && v["tidy"]["blocker"] == "nothing_extra", "{v:#}");

    // 拆掉之後要再看一次，這時斷線了：拆掉了沒有，不知道。畫面和日誌都照實說，不說已經拆掉。
    // It looks once more after a removal, and this time the connection goes: whether it is gone isn't known. The page and the log say just that, not that it is gone.
    leave_it(&boxm.drops_command("pi"));
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/tidy"), Some(&alice.token), serde_json::json!({})).await;
    boxm.set_drops(&[]);
    let rep = &r.json["report"];
    assert_eq!((r.status, rep["ok"].as_bool(), rep["code"].as_str()), (StatusCode::OK, Some(false), Some("survey_failed")), "{}", r.text);
    assert!(rep["error"].as_str().unwrap().contains("the connection to the device dropped"), "{rep:#}");
    let lines = told().await;
    let [first, (kind, line)] = &lines[..] else { panic!("{lines:#?}") };
    assert_eq!((first, kind.as_str()), (&removed[0], "service_extra_unfinished"));
    assert!(line.starts_with(&format!("alice asked Telepy to remove the extra device service of router: telepy-{retired}.sh; Telepy could not look at the device afterwards (\"pi: the connection to the device dropped")), "{line}");

    // 刪隧道：它的代號進帳本。/ Deleting the tunnel puts its id in the ledger.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=false"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let row: (i64, String) = sqlx::query_as("SELECT tunnel_id, tunnel_name FROM telepy_device_install_retired WHERE install_id = ?").bind(&install).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert_eq!(row, (id, "router".to_string()));
}

/// 換成自動：新服務用新的安裝代號（才能跟現在的並存）、經小程式（`--tcp` 先 SSH 的 port）連上，先接上再拆舊的；之後
/// 隧道用新代號，舊代號進紀錄（同一條隧道），`way_in` = auto。接著再換回只走 SSH 的 port、再換成只走網頁的 port：
/// 每次都是同一套，前一份（含它的小程式）跟著舊代號一起走。
/// Switching to automatic: the new service gets a fresh install id (so it runs next to the current one) and comes in
/// through the carrier (`--tcp`, the SSH port first), make-before-break; afterwards the tunnel uses the new id, the old
/// one is in the ledger under the same tunnel, and `way_in` = auto. Then back to the SSH port only, then the web port
/// only: the same each time, and the previous install (its carrier included) goes with its id.
#[tokio::test(flavor = "multi_thread")]
async fn switching_moves_the_service_to_a_fresh_install_id_and_back() {
    let Some(lab) = Lab::start().await else { return };
    if !common::lab::have("python3") {
        eprintln!("skipping: no python3");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("auto-box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "auto-box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    lab.disconnect_device(&dev).await;
    let (old_runner, _old) = start_old_loop(&lab, &dev, &home).await;
    stub_crontab(&home, &format!("@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let before = r.json["install_id"].as_str().unwrap().to_string();
    assert_eq!(r.json["switch"]["possible"], true, "{}", r.json);

    let bad = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "pigeon"})).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    // 這台機器的預編載體在伺服器的快取裡（像 fetch-carriers 之後）就裝 binary；沒編過就 python3。
    // With the host's prebuilt carrier in the server's cache (as after fetch-carriers) the binary is installed, else python3.
    let cached = {
        let target_dir = std::env::var("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
        let built = target_dir.join("debug").join("telepy-carrier");
        let uname = |a: &str| String::from_utf8_lossy(&std::process::Command::new("uname").arg(a).output().unwrap().stdout).trim().to_string();
        match (built.is_file(), telepy_server::carriers::target_for(&uname("-s"), &uname("-m"))) {
            (true, Some(target)) => {
                let d = lab.app.state.config.carrier_dir.join(target);
                std::fs::create_dir_all(&d).unwrap();
                std::fs::copy(&built, d.join("telepy-carrier")).unwrap();
                true
            }
            _ => false,
        }
    };
    // 裝置從 Telepy 的對外位址下載載體：把網站設定的公開位址指到 lab 真的在聽的 HTTP 位址。
    // The device downloads the carrier from Telepy's public address: point the site setting at the lab's real listener.
    let public = lab.ws_base().await.replacen("ws://", "http://", 1);
    telepy_server::db::users::set_superuser(&lab.app.state.db, alice.id, true).await.unwrap();
    let r = lab.app.post("/api/site/settings", Some(&alice.token), serde_json::json!({"server_public_url": public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "auto"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["transport"].as_str()), (Some(true), Some("auto")), "{rep:#}");
    assert!(rep.get("no_carrier").is_none(), "a carrier was installed: {rep:#}");
    let steps: Vec<&str> = rep["steps"].as_array().unwrap().iter().map(|s| s["state"].as_str().unwrap()).collect();
    assert!(steps.iter().all(|s| *s == "done") && steps.len() == 7, "{rep:#}");

    // 新代號、舊的進紀錄。/ A fresh id; the old one is in the ledger under this tunnel.
    let after = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert_ne!(after, before);
    let ledger: Option<i64> = sqlx::query_scalar("SELECT tunnel_id FROM telepy_device_install_retired WHERE install_id = ?").bind(&before).fetch_optional(&lab.app.state.db.read).await.unwrap();
    assert_eq!(ledger, Some(id));
    // 新服務經小程式連：包裝腳本帶 --tcp <gateway> 與網頁的 /ws/gateway/。/ The new service rides the carrier.
    let runner = shown(&home, &after);
    assert!(runner.contains(&format!("ProxyCommand=/bin/sh '{}/.ssh/telepy-{after}.sh' carrier", home.display())), "the launcher itself is the ProxyCommand: {runner}");
    let wrapper = runner.lines().find(|l| l.starts_with("through: ")).unwrap_or_default().to_string();
    assert!(wrapper.contains(&format!("--tcp 127.0.0.1:{} ", lab.gw_port)) && wrapper.contains("/ws/gateway/"), "{runner}");
    let conf = settings_of(&home, &after);
    assert!(conf.contains("WAY=auto\n") && !home.join(format!(".ssh/telepy-{after}-ws.sh")).exists(), "no wrapper file any more");
    assert!(conf.contains(&format!("TUNNEL_ID={id}\n")) && conf.contains(&format!("SERVER={}\n", public.trim_end_matches('/'))), "which tunnel, and this server's public address: {conf}");
    if cached {
        assert!(home.join(format!(".ssh/telepy-{after}-ws.bin")).is_file() && wrapper.contains(&format!("telepy-{after}-ws.bin")), "the prebuilt carrier was downloaded and checked: {wrapper}");
        assert!(!home.join(format!(".ssh/telepy-{after}-ws.py")).exists(), "python3 was not needed");
    } else {
        assert!(std::fs::read_to_string(home.join(format!(".ssh/telepy-{after}-ws.py"))).unwrap().starts_with("#!/usr/bin/env python3"));
    }
    // 舊迴圈走了，新的在跑，隧道在線；way_in = auto。/ The old loop is gone, the new one runs, online, way_in auto.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while old_runner.exists() || alive(&old_runner.to_string_lossy()) {
        assert!(tokio::time::Instant::now() < deadline, "the old loop was left behind");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    wait_online(&lab, &dev, true).await;
    let t = lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!(t.json["way_in"]["setup"], "auto", "{}", t.text);
    let ev = events(&lab);
    assert!(ev.iter().any(|e| e == "service_switched") && ev.iter().any(|e| e == "handover"), "{ev:?}");
    assert!(names(&r.json["view"], "older").is_empty(), "{}", r.json["view"]);
    assert_eq!(r.json["view"]["switch"]["possible"], true, "an automatic device can be switched again: {}", r.json["view"]);

    // 改回只走 SSH 的 port：同一套先接上再拆舊的，新服務沒有小程式，自動那份的小程式檔案跟著舊代號一起走。
    // Back to the SSH port only: the same make-before-break, no carrier on the new service, and the automatic one's
    // carrier files go with its install id.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "ssh"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["transport"].as_str()), (Some(true), Some("ssh")), "{rep:#}");
    let plain = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert_ne!(plain, after);
    let body = shown(&home, &plain);
    assert!(!body.contains("ProxyCommand") && body.contains(&format!(" -p {} ", lab.gw_port)) && settings_of(&home, &plain).contains("WAY=ssh\n"), "straight to the SSH port: {body}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while home.join(format!(".ssh/telepy-{after}.sh")).exists() || home.join(format!(".ssh/telepy-{after}.install")).exists() || alive(&format!("telepy-{after}.sh")) {
        assert!(tokio::time::Instant::now() < deadline, "the automatic service was left behind: {rep:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!home.join(format!(".ssh/telepy-{plain}-ws.sh")).exists(), "no carrier for the SSH port");
    wait_online(&lab, &dev, true).await;
    let t = lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!((t.json["way_in"]["setup"].as_str(), t.json["way_in"]["last"].as_str()), (Some("ssh"), Some("ssh")), "{}", t.text);

    // 只走網頁的 port：小程式只帶 /ws/gateway/，不先試 SSH 的 port。/ The web port only: the carrier without --tcp.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "websocket"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["transport"].as_str()), (Some(true), Some("websocket")), "{rep:#}");
    let web = r.json["view"]["install_id"].as_str().unwrap().to_string();
    let wrapper = shown(&home, &web);
    let exec = wrapper.lines().find(|l| l.starts_with("through: ")).unwrap_or_default();
    assert!(!exec.contains("--tcp") && exec.contains("/ws/gateway/") && settings_of(&home, &web).contains("WAY=websocket\n"), "{wrapper}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while home.join(format!(".ssh/telepy-{plain}.sh")).exists() || alive(&format!("telepy-{plain}.sh")) {
        assert!(tokio::time::Instant::now() < deadline, "the SSH-port service was left behind: {rep:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    wait_online(&lab, &dev, true).await;
    let t = lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!((t.json["way_in"]["setup"].as_str(), t.json["way_in"]["last"].as_str()), (Some("websocket"), Some("websocket")), "{}", t.text);
}

/// 編好的 telepy-carrier（共用 target 目錄的 debug 版）。/ The built telepy-carrier (the shared target dir's debug build).
fn built_carrier() -> Option<PathBuf> {
    let target = std::env::var("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    let p = target.join("debug").join("telepy-carrier");
    p.is_file().then_some(p)
}

/// 內建 client 跑的重連迴圈（像一鍵加入在沒有 ssh 的裝置上裝的那種，只是名稱由測試給）。
/// A reconnect loop running the built-in client (what the join installs on a device without ssh; the names are the test's).
async fn start_builtin_loop(lab: &Lab, dev: &Device, home: &Path, runner_name: &str, bin_name: &str) -> (PathBuf, Child) {
    let ssh = home.join(".ssh");
    let bin = ssh.join(bin_name);
    std::fs::copy(built_carrier().unwrap(), &bin).unwrap();
    let kh = ssh.join(format!("{runner_name}.known_hosts"));
    std::fs::write(&kh, lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-127.0.0.1-{} {k}\n", lab.gw_port)).collect::<String>()).unwrap();
    let runner = ssh.join(format!("{runner_name}.sh"));
    let body = format!(
        "#!/bin/sh\n# Telepy tunnel: the built-in client, reconnects forever.\nwhile :; do\n    {bin} tunnel --identity {key} --known-hosts {kh} --user telepy --server 127.0.0.1:{port} --no-proxy --forward 0:127.0.0.1:{target} --keepalive 30 >> {log} 2>&1\n    sleep 1\ndone\n",
        bin = bin.display(),
        key = dev.key.path.display(),
        kh = kh.display(),
        port = lab.gw_port,
        target = dev.target.port,
        log = ssh.join(format!("{runner_name}.log")).display(),
    );
    write_exec(&runner, &body);
    let child = Command::new("/bin/sh").arg(&runner).env("HOME", home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
    wait_online(lab, dev, true).await;
    (runner, child)
}

/// 內建 client（`telepy-carrier tunnel`）跑的服務：盤點認得它（程序、迴圈、金鑰），改名把 binary 複製到新名稱、先接上
/// 再拆舊的，換成自動時新服務同時帶 `--server` 與 `--ws`，刪隧道把它整個拿掉。
/// A service run by the built-in client: the survey recognises it (process, loop, key), a rename copies the binary to
/// the new name make-before-break, switching to automatic gives the new service both `--server` and `--ws`, and
/// deleting the tunnel removes all of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_built_in_client_service_is_surveyed_renamed_switched_and_deleted() {
    let Some(lab) = Lab::start().await else { return };
    if built_carrier().is_none() {
        eprintln!("skipping: build src/carrier first (cargo build), the test runs the real telepy-carrier");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("wrt-bi", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "wrt-bi", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    lab.disconnect_device(&dev).await;
    // 手寫名稱的迴圈跑內建 client。/ A hand-named loop running the built-in client.
    let (old_runner, _old) = start_builtin_loop(&lab, &dev, &home, "telepy-natlee-builtin", "telepy-carrier").await;
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));

    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/survey"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = r.json.clone();
    let install = v["install_id"].as_str().unwrap().to_string();
    let parts = v["parts"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["kind"] == "process" && p["name"].as_str().unwrap_or("").contains("tunnel --identity")), "the built-in client's process is this tunnel's: {v:#}");
    assert_eq!(names(&v, "older"), vec!["telepy-natlee-builtin.sh".to_string()], "{v:#}");
    assert_eq!((v["rename"]["possible"].as_bool(), v["rename"]["method"].as_str()), (Some(true), Some("loop")), "{v:#}");

    // 改名。/ Rename.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/rename"), Some(&alice.token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["report"]["ok"], true, "{:#}", r.json["report"]);
    let runner = home.join(format!(".ssh/telepy-{install}.sh"));
    let body = shown(&home, &install);
    assert!(body.contains(&format!("{}/.ssh/telepy-{install}-ws.bin tunnel --identity ", home.display())) && body.contains(&format!("--user telepy-{install} --server 127.0.0.1:{}", lab.gw_port)), "{body}");
    assert!(home.join(format!(".ssh/telepy-{install}-ws.bin")).is_file(), "the binary was copied to the new name");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while old_runner.exists() || alive(&old_runner.to_string_lossy()) {
        assert!(tokio::time::Instant::now() < deadline, "the old loop was left behind: {:#}", r.json["report"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(alive(&format!("telepy-{install}-ws.bin tunnel")), "the new built-in client runs");
    wait_online(&lab, &dev, true).await;

    // 換成自動：新代號，新服務同時帶 --server 與 --ws。/ Switch to automatic: a fresh id, both ways.
    let public = lab.ws_base().await.replacen("ws://", "http://", 1);
    telepy_server::db::users::set_superuser(&lab.app.state.db, alice.id, true).await.unwrap();
    let r = lab.app.post("/api/site/settings", Some(&alice.token), serde_json::json!({"server_public_url": public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "auto"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["transport"].as_str()), (Some(true), Some("auto")), "{rep:#}");
    let after = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert_ne!(after, install);
    let new_runner = home.join(format!(".ssh/telepy-{after}.sh"));
    let body = shown(&home, &after);
    assert!(body.contains(&format!("telepy-{after}-ws.bin tunnel ")) && body.contains(&format!("--server 127.0.0.1:{}", lab.gw_port)) && body.contains("--ws ws://") && body.contains("/ws/gateway/"), "{body}");
    assert!(new_runner.exists() && settings_of(&home, &after).contains("WAY=auto\n"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while runner.exists() || home.join(format!(".ssh/telepy-{install}-ws.bin")).exists() || alive(&runner.to_string_lossy()) {
        assert!(tokio::time::Instant::now() < deadline, "the previous install was left behind: {rep:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    wait_online(&lab, &dev, true).await;
    let t = lab.app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!(t.json["way_in"]["setup"], "auto", "{}", t.text);

    // 刪隧道（連服務）：迴圈、binary、known_hosts、crontab 行與程序都走，金鑰也是。/ Delete with the service: everything goes.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["service"]["stopped"], true, "{}", r.json["service"]);
    let bin = home.join(format!(".ssh/telepy-{after}-ws.bin"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while new_runner.exists() || bin.exists() || home.join(format!(".ssh/telepy-{after}.known_hosts")).exists() || alive(&format!("telepy-{after}-ws.bin tunnel")) {
        assert!(tokio::time::Instant::now() < deadline, "the built-in client's service was left behind: {}", r.json["service"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && !cron.contains("telepy-"), "{cron}");
}

/// 裝置上的載體保持最新：python3 版照內容換回伺服器的；binary 只往新版換（核對 sha256、跑一次 --version 才換上），
/// 新的跑不起來就不動舊的；伺服器的比較舊時不降版。都經目前這條連線的 stdin 送過去。
/// Device carriers stay current: the python3 one is put back to the server's content; a binary only moves up (sha256
/// checked and `--version` run before the swap), a new one that doesn't run leaves the old one alone, and an older
/// server copy is never a downgrade. Everything rides the current connection's stdin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn carriers_on_devices_are_kept_current() {
    let Some(lab) = Lab::start().await else { return };
    if !common::lab::have("python3") {
        eprintln!("skipping: no python3");
        return;
    }
    let uname = |a: &str| String::from_utf8_lossy(&std::process::Command::new("uname").arg(a).output().unwrap().stdout).trim().to_string();
    let Some(target) = telepy_server::carriers::target_for(&uname("-s"), &uname("-m")) else {
        eprintln!("skipping: no carrier target for this machine");
        return;
    };
    let alice = lab.user("alice").await;
    let opts = MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("carrier-box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let _cleanup = Cleanup(home.clone());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let dev = lab.device_requesting(&alice, "carrier-box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    lab.disconnect_device(&dev).await;
    let (old_runner, _old) = start_old_loop(&lab, &dev, &home).await;
    stub_crontab(&home, &format!("@reboot sh {} >/dev/null 2>&1\n", old_runner.display()));
    let public = lab.ws_base().await.replacen("ws://", "http://", 1);
    telepy_server::db::users::set_superuser(&lab.app.state.db, alice.id, true).await.unwrap();
    assert_eq!(lab.app.post("/api/site/settings", Some(&alice.token), serde_json::json!({"server_public_url": public})).await.status, StatusCode::OK);
    // 自動（python3 版的小程式：伺服器的快取裡沒有這台的 binary）。/ Automatic, with the python3 carrier.
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "auto"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["report"]["ok"], true, "{:#}", r.json["report"]);
    let install = r.json["view"]["install_id"].as_str().unwrap().to_string();
    wait_online(&lab, &dev, true).await;
    let py = home.join(format!(".ssh/telepy-{install}-ws.py"));

    // python3：內容不同就換回伺服器的那份；再來一次 = 已經是最新。/ python3: back to the server's content; again = current.
    let ours = telepy_server::api::join::WS_CLIENT;
    assert_eq!(std::fs::read_to_string(&py).unwrap(), ours);
    std::fs::write(&py, format!("{ours}\n# an older copy\n")).unwrap();
    let c = carrier_now(&lab, id, &alice.token).await;
    assert_eq!((c["state"].as_str(), c["kind"].as_str(), c["by"].as_str()), (Some("updated"), Some("python"), Some("alice")), "{c:#}");
    assert_eq!(std::fs::read_to_string(&py).unwrap(), ours);
    assert_eq!(carrier_now(&lab, id, &alice.token).await["state"], "current");
    assert!(events(&lab).iter().any(|e| e == "carrier_updated"));

    // binary：包裝腳本旁有 `.bin` 就是它。伺服器的快取放一份「9.9.9」。/ A binary next to the wrapper; the cache holds 9.9.9.
    let bin = home.join(format!(".ssh/telepy-{install}-ws.bin"));
    let fake = |v: &str| format!("#!/bin/sh\necho 'telepy-carrier {v}'\n");
    std::fs::write(&bin, fake("0.1.0")).unwrap();
    std::process::Command::new("chmod").arg("755").arg(&bin).status().unwrap();
    let cache = lab.app.state.config.carrier_dir.join(target);
    std::fs::create_dir_all(&cache).unwrap();
    let put = |body: &str, tag: &str| {
        std::fs::write(cache.join("telepy-carrier"), body).unwrap();
        std::fs::write(cache.join("sha256"), format!("{} {tag}\n", telepy_server::carriers::sha256_hex(body.as_bytes()))).unwrap();
    };
    put(&fake("9.9.9"), "v9.9.9");
    let c = carrier_now(&lab, id, &alice.token).await;
    assert_eq!((c["state"].as_str(), c["kind"].as_str(), c["previous"].as_str(), c["version"].as_str()), (Some("updated"), Some("binary"), Some("0.1.0"), Some("9.9.9")), "{c:#}");
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), fake("9.9.9"));
    assert_eq!(carrier_now(&lab, id, &alice.token).await["state"], "current", "the same bytes");

    // 新的跑不起來（印出的版本不對）：舊的不動，暫存檔不留。/ A new one that doesn't run: the old one stays, no temp file.
    put(&fake("9.9.8"), "v9.9.10");
    let c = carrier_now(&lab, id, &alice.token).await;
    assert_eq!(c["state"], "failed", "{c:#}");
    assert!(c["error"].as_str().unwrap().starts_with("run"), "{c:#}");
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), fake("9.9.9"));
    assert!(!home.join(format!(".ssh/telepy-{install}-ws.bin.telepy-new")).exists());
    let failed: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'carrier_update_failed'").fetch_all(&lab.app.state.db.read).await.unwrap();
    assert!(matches!(&failed[..], [one] if one.starts_with("Carrier of carrier-box not updated (asked for by alice): \"run") && one.ends_with("\"; the old one stays")), "{failed:?}");

    // 伺服器的比較舊：不降版。/ The server's copy is older: never a downgrade.
    put(&fake("1.0.0"), "v1.0.0");
    assert_eq!(carrier_now(&lab, id, &alice.token).await["state"], "current");
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), fake("9.9.9"));

    // view 帶著最近一次的結果。/ The view carries the latest result.
    let v = lab.app.get(&format!("/api/reverse/server/{id}/device-install"), Some(&alice.token)).await;
    assert_eq!(v.json["carrier"]["state"], "current", "{}", v.text);
    assert!(v.json["carrier_checked_at"].is_string());
    wait_online(&lab, &dev, true).await;
}

/// 「立刻更新載體」，回 view 裡的結果。/ "Update the carrier now"; returns the view's result.
async fn carrier_now(lab: &Lab, id: i64, token: &str) -> Value {
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/carrier"), Some(token), serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["carrier"].clone()
}

/// 一個帳號看完了、另一個看到一半斷了：沒找到服務不等於沒有。畫面與切換都說「看裝置時斷了，再試一次」，什麼都不動；
/// 全部都斷了，盤點本身失敗，也說得出斷在哪。看得完之後就照實說沒有。
/// One account seen through and another whose look broke off: no service found is not "there is none". The page and a switch
/// both say the look broke off and to try again, and nothing is touched; with every account broken off the survey itself
/// fails and says where. Once the look goes through, "there is none" is said again.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_broke_off_is_never_read_as_nothing_there() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine_with("cut-box", &[("pi", &[&lab.service]), ("amy", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device_requesting(&alice, "cut-box", &boxm, 0).await;
    for user in ["pi", "amy"] {
        lab.username(&alice, &dev, user).await;
        stub_crontab(&boxm.account_home(user), "");
    }
    let path = |what: &str| format!("/api/reverse/server/{}/device-install/{what}", dev.tunnel_id);
    let post = async |what: &str, body: Value| lab.app.post(&path(what), Some(&alice.token), body).await;
    let blockers = |v: &Value| [v["switch"]["blocker"].clone(), v["tidy"]["blocker"].clone()];

    // 還沒看過就失敗：不是「還沒看過」。/ The very first look fails: not "not looked at yet".
    boxm.set_drops(&["pi", "amy"]);
    let r = post("survey", json!({})).await;
    let said = r.text.clone();
    assert!(said.contains("pi: the connection to the device dropped") && said.contains("amy: ") && said.contains("try again"), "{said}");
    let view = lab.app.get(&format!("/api/reverse/server/{}/device-install", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(blockers(&view.json), [json!("look_failed"), json!("look_failed")], "{}", view.text);
    // 更新載體也是：它自己先看一次，斷了就說沒看成，不說「還沒看過」或「沒有載體」。/ The carrier update too: it looks
    // first, and says that the look broke off, not "not looked at yet" or "no carrier".
    let r = post("carrier", json!({})).await;
    assert_eq!(r.json["carrier"]["skip"], "look_failed", "{}", r.text);

    boxm.set_drops(&["amy"]);
    let r = post("survey", json!({})).await;
    assert_eq!((r.status, blockers(&r.json)), (StatusCode::OK, [json!("look_failed"), json!("look_failed")]), "{}", r.text);
    let r = post("switch", json!({"transport": "auto"})).await;
    let report = &r.json["report"];
    assert_eq!((report["ok"].as_bool(), report["code"].as_str(), report["steps"].as_array().map(Vec::len)), (Some(false), Some("look_failed"), Some(1)), "{}", r.text);
    let detail = report["error"].as_str().unwrap();
    assert!(detail.contains("amy: the connection to the device dropped") && detail.contains("nothing was changed, try again"), "{detail}");
    let r = post("carrier", json!({})).await;
    assert_eq!(r.json["carrier"]["skip"], "look_failed", "{}", r.text);

    boxm.set_drops(&[]);
    let r = post("survey", json!({})).await;
    assert!(r.status == StatusCode::OK && blockers(&r.json).iter().all(|b| b != "look_failed"), "{}", r.text);
}
