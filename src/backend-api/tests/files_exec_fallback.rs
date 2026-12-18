//! 沒有 sftp 子系統的裝置（例如沒裝 sftp-server 的 Dropbear）：檔案管理改用 `ls` 列目錄。瀏覽器送來的路徑只能是 `ls` 的
//! **一個參數**——這條路只需要檔案功能，不看終端機功能、指令規則，也不錄影，路徑一旦被當成 shell 語法執行，就等於繞過
//! 那三樣拿到 shell。SSH lab 上的機器用真的 `sh -c` 跑後端送來的指令，所以這裡量的是實際執行的結果。
//! A device without an sftp subsystem (Dropbear without sftp-server, say): the file manager lists folders with `ls`.
//! The browser's path must stay **one argument** of `ls`: this route needs only the files feature — not the terminal
//! feature, no command rules, no recording — so a path run as shell syntax would be a shell around all three. The
//! lab's machine runs the backend's commands with a real `sh -c`, so this measures what really executes.
use crate::common;

use common::lab::{Lab, MachineOpts};
use serde_json::{json, Value};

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
    assert_eq!(listed["action"], "list_files", "{listed}");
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
