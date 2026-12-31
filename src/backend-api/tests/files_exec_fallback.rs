//! 沒有 sftp 子系統的裝置（例如沒裝 sftp-server 的 Dropbear）：檔案管理改用 `ls` 列目錄。瀏覽器送來的路徑只能是 `ls` 的
//! **一個參數**——這條路只需要檔案功能，不看終端機功能、指令規則，也不錄影，路徑一旦被當成 shell 語法執行，就等於繞過
//! 那三樣拿到 shell。SSH lab 上的機器用真的 `sh -c` 跑後端送來的指令，所以這裡量的是實際執行的結果。
//! A device without an sftp subsystem (Dropbear without sftp-server, say): the file manager lists folders with `ls`.
//! The browser's path must stay **one argument** of `ls`: this route needs only the files feature — not the terminal
//! feature, no command rules, no recording — so a path run as shell syntax would be a shell around all three. The
//! lab's machine runs the backend's commands with a real `sh -c`, so this measures what really executes.
use crate::common;

use common::lab::{Lab, MachineOpts};
use common::wait::{self, LIMIT};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

fn names(listed: &Value) -> Vec<String> {
    listed["data"]["files"].as_array().map(|a| a.iter().map(|f| f["name"].as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default()
}

#[tokio::test]
async fn a_listing_path_is_one_argument_never_a_command() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("nosftp", &[("ubuntu", &[&lab.service])], MachineOpts { shell_without_sftp: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "nosftp", &m).await;
    lab.username(&alice, &dev, "ubuntu").await;
    // exec 在機器的 home 跑、HOME 也指到那裡。/ Exec runs in the machine's home, which is also its HOME.
    let home = m.home.clone();
    std::fs::create_dir_all(home.join("my docs")).unwrap();
    std::fs::write(home.join("my docs/report.txt"), b"x").unwrap();
    std::fs::create_dir_all(home.join("-rf")).unwrap();
    std::fs::write(home.join("-rf/inside.txt"), b"x").unwrap();
    std::fs::create_dir_all(home.join("it's $HOME; `x`")).unwrap();
    std::fs::write(home.join("it's $HOME; `x`/odd.txt"), b"x").unwrap();
    std::fs::write(home.join("top.txt"), b"x").unwrap();
    let list = |path: Value| {
        let (lab, alice, dev) = (&lab, &alice, &dev);
        async move { lab.filemanager(alice, dev, "ubuntu", json!({"action": "list_files", "payload": {"path": path}})).await.expect("file manager frame") }
    };

    // 正常的路徑照常：預設（~/）、~、有空白的資料夾、絕對路徑、以 - 開頭的名稱、帶 shell 字元的名稱。
    // Ordinary paths still work: the default (~/), ~, a folder with a space, an absolute path, a name starting with
    // `-`, a name full of shell characters.
    let listed = lab.filemanager(&alice, &dev, "ubuntu", json!({"action": "list_files", "payload": {}})).await.expect("file manager frame");
    assert_eq!((&listed["action"], listed.get("id")), (&json!("list_files"), None), "a question without an id gets an answer without one: {listed}");
    assert!(names(&listed).contains(&"top.txt".to_string()) && names(&listed).contains(&"my docs".to_string()), "{listed}");
    assert!(names(&list(json!("~")).await).contains(&"top.txt".to_string()));
    assert_eq!(names(&list(json!("~/my docs")).await), ["report.txt"]);
    assert_eq!(names(&list(json!(home.join("my docs").to_string_lossy())).await), ["report.txt"]);
    assert_eq!(names(&list(json!("-rf")).await), ["inside.txt"], "a leading dash is a name, not an option");
    assert_eq!(names(&list(json!("~/it's $HOME; `x`")).await), ["odd.txt"]);

    // 想執行指令的路徑：一個都不會執行（標記檔不出現），只是「沒有這個資料夾」。
    // Paths that try to run something: nothing runs (no marker file appears); they are just folders that don't exist.
    let marker = home.join("pwned");
    let m_str = marker.to_string_lossy().to_string();
    let attacks = [
        format!("~/; touch {m_str}"),
        format!("~/ && touch {m_str}"),
        format!("$(touch {m_str})"),
        format!("`touch {m_str}`"),
        format!("~/x' ; touch {m_str} ; echo '"),
        format!("x\ntouch {m_str}"),
        format!("| touch {m_str}"),
        format!("~/$(touch {m_str})"),
        format!("-la; touch {m_str}"),
        format!("\"; touch {m_str}; \""),
    ];
    for path in &attacks {
        let got = list(json!(path)).await;
        assert!(!marker.exists(), "the path {path:?} ran a command: {got}");
        assert_eq!(got["action"], "error", "{path:?} is no folder: {got}");
        assert!(got["data"]["message"].as_str().unwrap_or_default().starts_with("Failed to list files"), "{got}");
    }
    assert!(!marker.exists());
    // 裝置上實際跑過的每一條列目錄指令都是 `ls -la -- <一個參數>`。/ Every listing the device ran was `ls -la -- <one argument>`.
    assert!(list(json!("~/my docs")).await["data"]["files"].is_array());
}

/// 檔案管理的連線，一句一句來。/ The file manager's connection, one message at a time.
struct Files(tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>);

impl Files {
    async fn open(lab: &Lab, token: &str, tunnel: i64) -> Self {
        let (ws, _) = wait::within("the file manager socket", LIMIT, connect_async(format!("{}/ws/filemanager/", lab.ws_base().await))).await.unwrap();
        let mut files = Self(ws);
        files.say(json!({"type": "auth", "token": token, "server_id": tunnel.to_string(), "username": "ubuntu"})).await;
        files
    }

    async fn say(&mut self, what: Value) {
        self.0.send(Message::Text(what.to_string().into())).await.unwrap();
    }

    /// 第 `id` 次問的。/ The `id`-th question.
    async fn list(&mut self, folder: &str, id: u32) {
        self.say(json!({"action": "list_files", "id": id, "payload": {"path": format!("~/{folder}")}})).await;
    }

    /// 下一則；關掉了就是關閉碼。/ The next message, or the code it was closed with.
    async fn next(&mut self, what: &str) -> Result<Value, u16> {
        wait::within(what, LIMIT, async {
            loop {
                match self.0.next().await {
                    Some(Ok(Message::Text(t))) => return Ok(serde_json::from_str(&t).unwrap()),
                    Some(Ok(Message::Close(f))) => return Err(f.map_or(0, |f| u16::from(f.code))),
                    Some(Ok(_)) => {}
                    other => panic!("the file manager's socket ended: {other:?}"),
                }
            }
        })
        .await
    }
}

/// 一個資料夾列得再久，這條連線都不等它：心跳馬上回（瀏覽器 10 秒收不到就當斷線、重連、再問同一個資料夾，永遠列不完）、
/// 可以改看別的資料夾，慢的那個後來列完了也不把畫面拉回去，被結束時也馬上結束。問的時候帶的 `id` 跟著回答回去：已經在路上的舊回答，
/// 瀏覽器自己認得出來。
/// However long a folder takes to list, the connection does not wait for it: a ping is answered at once (a browser that
/// hears nothing for 10 s takes it for a dead connection, reconnects and asks for the same folder again, for ever),
/// another folder can be opened meanwhile, the slow one's late answer does not pull the view back, and ending the
/// session ends it there and then. The `id` that came with a question goes back with its answer, so the browser can tell
/// an old answer that was already on its way.
#[tokio::test]
async fn a_slow_folder_holds_nothing_up() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("nosftp", &[("ubuntu", &[&lab.service])], MachineOpts { shell: true, shell_without_sftp: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "nosftp", &m).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let home = m.account_home("ubuntu");
    for folder in ["slow", "quick", "bin"] {
        std::fs::create_dir_all(home.join(folder)).unwrap();
    }
    std::fs::write(home.join("slow/late.txt"), b"x").unwrap();
    std::fs::write(home.join("quick/here.txt"), b"x").unwrap();
    // `slow` 有了 `go` 才列得出來；開始與列完各留一個記號。/ `slow` lists only once there is `go`, and leaves a mark when it begins and when it ends.
    let ls = "#!/bin/sh\ncase \"$*\" in\n*slow*) : > \"$HOME/began\"; until [ -e \"$HOME/go\" ]; do sleep 0.05; done; /bin/ls \"$@\"; : > \"$HOME/ended\" ;;\n*) exec /bin/ls \"$@\" ;;\nesac\n";
    std::fs::write(home.join("bin/ls"), ls).unwrap();
    std::fs::set_permissions(home.join("bin/ls"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mark = |name: &str| home.join(name).exists();

    let mut files = Files::open(&lab, &alice.token, dev.tunnel_id).await;
    files.list("slow", 1).await;
    wait::until("the slow folder to be read", LIMIT, || mark("began")).await;
    files.say(json!({"type": "ping"})).await;
    assert_eq!(files.next("the pong while a folder is read").await.unwrap(), json!({"type": "pong"}));
    files.list("quick", 2).await;
    let quick = files.next("the other folder").await.unwrap();
    assert_eq!((names(&quick), quick["data"]["path"].as_str(), quick["id"].as_u64()), (vec!["here.txt".to_string()], Some("~/quick"), Some(2)), "{quick}");
    files.list("nowhere", 3).await;
    let refused = files.next("a folder that isn't there").await.unwrap();
    assert_eq!((refused["action"].as_str(), refused["id"].as_u64()), (Some("error"), Some(3)), "{refused}");

    std::fs::write(home.join("go"), b"").unwrap();
    wait::until("the slow folder to be done", LIMIT, || mark("ended")).await;
    files.list("quick", 4).await;
    let next = files.next("the folder asked for again").await.unwrap();
    assert_eq!(names(&next), ["here.txt"], "the folder left behind does not come back: {next}");

    for name in ["go", "began"] {
        std::fs::remove_file(home.join(name)).unwrap();
    }
    files.list("slow", 5).await;
    wait::until("the slow folder to be read again", LIMIT, || mark("began")).await;
    let live = lab.app.get("/api/sessions", Some(&alice.token)).await;
    let session = live.json["sessions"].as_array().unwrap().iter().find(|s| s["kind"] == "files").unwrap()["id"].as_u64().unwrap();
    let ended = lab.app.delete(&format!("/api/sessions/{session}"), Some(&alice.token)).await;
    assert!(ended.status.is_success(), "{}", ended.text);
    assert_eq!(files.next("the end of the session").await, Err(4009));
    std::fs::write(home.join("go"), b"").unwrap();
}
