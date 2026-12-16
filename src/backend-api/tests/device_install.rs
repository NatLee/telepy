//! 裝置上的名稱（安裝代號）：盤點記下跑這條隧道的是什麼、改名「先接上再拆舊的」、刪隧道照代號清乾淨。
//! 裝置是真的 `/bin/sh`（HOME / TMPDIR 在暫存目錄），舊服務是一個真的重連迴圈 + 假的 crontab（`<home>/bin`），
//! 永遠不會碰到開發者的 crontab 或 launchd。
//!
//! A tunnel's install names on a real-shell device: the survey records what runs the tunnel, the rename is
//! make-before-break, and deleting the tunnel cleans up by the install id. The old service is a real reconnect loop
//! with a stub crontab in `<home>/bin`, so the developer's crontab and launchd are never touched.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{Device, Lab, MachineOpts};
use serde_json::Value;
use tokio::process::{Child, Command};

/// 假的 crontab：內容存在 `<home>/crontab.txt`。/ A stub crontab keeping its table in `<home>/crontab.txt`.
fn stub_crontab(home: &Path, lines: &str) {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let table = home.join("crontab.txt");
    std::fs::write(&table, lines).unwrap();
    // 像真的 crontab：先讀完 stdin 再換掉（`crontab -l | … | crontab -` 不會讀到半空的表）。/ Read all, then swap, like the real one.
    let script = format!("#!/bin/sh\nif [ \"$1\" = -l ]; then cat '{t}' 2>/dev/null; exit 0; fi\nif [ \"$1\" = - ]; then cat > '{t}.new' && mv '{t}.new' '{t}'; exit 0; fi\nexit 1\n", t = table.display());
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
    while lab.app.state.status.listen_ports().map(|p| p.contains(&dev.reverse_port)).unwrap_or(false) != up {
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
                if !state.status.listen_ports().map(|p| p.contains(&port)).unwrap_or(false) {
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
    let runner = std::fs::read_to_string(&new_runner).unwrap();
    assert!(runner.contains("Telepy reverse tunnel ") && !runner.contains("natlee") && runner.contains("'StrictHostKeyChecking=yes'"), "{runner}");
    // 裝置上不留 log。/ No log is kept on the device.
    assert!(!runner.contains(".log") && !home.join(format!(".ssh/telepy-{install}.log")).exists(), "{runner}");
    // 舊的走了：迴圈腳本、它的 log、crontab 那一行、程序；無關的 crontab 行與別台伺服器的腳本還在。
    // The old one is gone (script, its log, crontab line, process); unrelated crontab lines and the other server's script stay.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while old_runner.exists() || alive(&old_runner.to_string_lossy()) || home.join(".ssh/telepy-natlee.log").exists() {
        assert!(tokio::time::Instant::now() < deadline, "the old loop was left behind");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let cron = std::fs::read_to_string(home.join("crontab.txt")).unwrap();
    assert!(cron.contains("keep-me") && cron.contains(&format!("@reboot sh {} >/dev/null 2>&1", new_runner.display())) && !cron.contains("natlee"), "{cron}");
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
    let Some(lab) = Lab::start().await else { return };
    telepy_server::device_install::set_standby_wait(Duration::from_secs(8));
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
    assert!(lab.app.state.status.listen_ports().map(|p| p.contains(&dev.reverse_port)).unwrap_or(false), "still online");
    assert_eq!(lab.app.state.gateway.standby_conn(u16::try_from(dev.reverse_port).unwrap()), None);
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
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n{b_cron}\n"));
    // 這台自己的舊腳本：釘的是這台 gateway 的金鑰。/ This server's own older script pins this gateway's keys.
    let here: String = lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-gw {k}\n")).collect();
    assert!(!here.is_empty(), "the lab gateway has host keys");
    std::fs::write(ssh.join("telepy-a.known_hosts"), here).unwrap();
    let mine = home.join("telepy-ssh.sh");
    std::fs::write(&mine, format!("ssh -i ~/.ssh/telepy_tunnel_ed25519 -o UserKnownHostsFile=~/.ssh/telepy-a.known_hosts -p {} -NR '*:0:localhost:22' telepy@gw\n", lab.gw_port)).unwrap();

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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while mine.exists() {
        assert!(tokio::time::Instant::now() < deadline, "this server's own script goes");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
    write_exec(&home.join("bin/ssh"), "#!/bin/sh\nsleep 600\n");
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
    write_exec(&leftover, &loop_body(&lab, &dev, &home, retired));
    // 它是這台伺服器的舊安裝，所以釘的是這台 gateway 的金鑰（釘別台金鑰的會被當成別台的，不碰）。
    // An older install of this server, so it pins this gateway's keys (one pinning other keys is another server's).
    let here: String = lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-gw {k}\n")).collect();
    std::fs::write(&leftover_kh, here).unwrap();
    stub_crontab(&home, &format!("0 3 * * * echo keep-me\n@reboot sh {} >/dev/null 2>&1\n@reboot sh {} >/dev/null 2>&1\n", current.display(), leftover.display()));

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
                if !state.status.listen_ports().map(|p| p.contains(&port)).unwrap_or(false) {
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
    assert!(events(&lab).iter().any(|e| e == "service_extra_removed"));
    let v = &r.json["view"];
    assert!(names(v, "extra").is_empty() && v["tidy"]["blocker"] == "nothing_extra", "{v:#}");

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
    telepy_server::db::users::set_flags(&lab.app.state.db, alice.id, Some(true), Some(true)).await.unwrap();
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
    let runner = std::fs::read_to_string(home.join(format!(".ssh/telepy-{after}.sh"))).unwrap();
    assert!(runner.contains(&format!("ProxyCommand={}/.ssh/telepy-{after}-ws.sh", home.display())), "{runner}");
    let wrapper = std::fs::read_to_string(home.join(format!(".ssh/telepy-{after}-ws.sh"))).unwrap();
    assert!(wrapper.contains(&format!("--tcp 127.0.0.1:{} ", lab.gw_port)) && wrapper.contains("/ws/gateway/"), "{wrapper}");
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
    let body = std::fs::read_to_string(home.join(format!(".ssh/telepy-{plain}.sh"))).unwrap();
    assert!(!body.contains("ProxyCommand") && body.contains(&format!("'-p' '{}'", lab.gw_port)), "straight to the SSH port: {body}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while home.join(format!(".ssh/telepy-{after}.sh")).exists() || home.join(format!(".ssh/telepy-{after}-ws.sh")).exists() || alive(&format!("telepy-{after}.sh")) {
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
    let wrapper = std::fs::read_to_string(home.join(format!(".ssh/telepy-{web}-ws.sh"))).unwrap();
    let exec = wrapper.lines().find(|l| l.starts_with("exec ")).unwrap_or_default();
    assert!(!exec.contains("--tcp") && exec.contains("/ws/gateway/"), "{wrapper}");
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
    let body = std::fs::read_to_string(&runner).unwrap();
    assert!(body.contains(&format!("'{}/.ssh/telepy-{install}-ws.bin' 'tunnel' '--identity'", home.display())) && body.contains(&format!("'--server' '127.0.0.1:{}'", lab.gw_port)), "{body}");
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
    telepy_server::db::users::set_flags(&lab.app.state.db, alice.id, Some(true), Some(true)).await.unwrap();
    let r = lab.app.post("/api/site/settings", Some(&alice.token), serde_json::json!({"server_public_url": public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-install/switch"), Some(&alice.token), serde_json::json!({"transport": "auto"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = &r.json["report"];
    assert_eq!((rep["ok"].as_bool(), rep["transport"].as_str()), (Some(true), Some("auto")), "{rep:#}");
    let after = r.json["view"]["install_id"].as_str().unwrap().to_string();
    assert_ne!(after, install);
    let new_runner = home.join(format!(".ssh/telepy-{after}.sh"));
    let body = std::fs::read_to_string(&new_runner).unwrap();
    assert!(body.contains(&format!("telepy-{after}-ws.bin' 'tunnel'")) && body.contains(&format!("'--server' '127.0.0.1:{}'", lab.gw_port)) && body.contains("'--ws' 'ws://") && body.contains("/ws/gateway/'"), "{body}");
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
    // stream_exec：像真的 sshd 一樣把 stdin 交給指令（新的載體從那裡進去）。/ Like a real sshd, stdin reaches the command.
    let opts = MachineOpts { shell: true, stream_exec: true, ..Default::default() };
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
    telepy_server::db::users::set_flags(&lab.app.state.db, alice.id, Some(true), Some(true)).await.unwrap();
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
    assert!(events(&lab).iter().any(|e| e == "carrier_update_failed"));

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
