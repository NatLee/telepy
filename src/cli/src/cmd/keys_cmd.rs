//! `telepy keys`：列出、檢查個人 SSH 金鑰（純邏輯在 `keys.rs` 與 `keycheck.rs`）。
//! `telepy keys`: list and check personal SSH keys (the pure parts are `keys.rs` and `keycheck.rs`).

use super::*;

// ---------------------------------------------------------------- keys

pub(crate) fn keys_cmd(api: &Api, a: KeysArgs) -> Result<i32> {
    match a.action.unwrap_or(KeysAction::Ls { json: false }) {
        KeysAction::Ls { json } => keys_ls(api, json || a.json).map(|_| 0),
        KeysAction::Add { file, name, device } => {
            let offered = keys::offered_by_default(&ssh_dir(), &creds::home_dir());
            keycheck::register(api, &offered, file.as_deref(), name.as_deref())?;
            match device {
                // 指定了金鑰檔：放上裝置的就是那一把（它的私鑰當 identity），不是 ssh 預設會給的那把。
                // A key file was named: that key goes onto the device (its private half as the identity), not the one ssh offers by default.
                Some(target) => keys_check(api, &Device::typed(&dashboard(api)?.tunnels, &target)?, (true, false), file.as_deref().and_then(private_half)),
                None => Ok(0),
            }
        }
        KeysAction::Check { target, yes, json } => {
            let d = dashboard(api)?;
            // 沒說哪一台：`parse` 只在能問的時候才讓它空著。/ No device named: `parse` lets that be only where asking is possible.
            let device = match target {
                Some(named) => Device::typed(&d.tunnels, &named)?,
                None => choose::device(api, &d, &["keys", "check"], choose::For::Connect, true)?,
            };
            keys_check(api, &device, (yes, json), None)
        }
    }
}

/// 公鑰檔（`id_work.pub`）旁邊的私鑰，或它自己就是私鑰；這台電腦上沒有私鑰就是 None。
/// The private key beside a public key file (`id_work.pub`), or the file itself when it is the private key; None when this computer has no private half.
fn private_half(file: &Path) -> Option<PathBuf> {
    let private = if file.extension().is_some_and(|e| e == "pub") { file.with_extension("") } else { file.to_path_buf() };
    private.is_file().then_some(private)
}

/// `telepy keys check <target>`：寫好這條的 ssh config（跟 `telepy ssh` 一樣），再一關一關看。
/// `telepy keys check <target>`: the same ssh config as `telepy ssh`, then hop by hop.
fn keys_check(api: &Api, device: &Device, (yes, as_json): (bool, bool), identity: Option<PathBuf>) -> Result<i32> {
    let opts = SshOpts { via: "auto".into(), no_check: true, identity, ..Default::default() };
    let p = write_ssh_config(api, device, &opts)?;
    keycheck::report(api, &keycheck::Target { tunnel_id: p.tunnel_id, tunnel: &p.tunnel, account: &p.account }, &p.file, &p.alias, yes, as_json)
}

/// `telepy keys`：你在 Telepy 的金鑰，與這台電腦有哪幾把。/ Your keys in Telepy and which of them this computer has.
fn keys_ls(api: &Api, as_json: bool) -> Result<()> {
    let mine = keycheck::my_keys(api)?;
    let home = creds::home_dir();
    let offered = keys::offered_by_default(&ssh_dir(), &home);
    let here = |k: &Value| k["fingerprint"].as_str().and_then(|fp| offered.find(fp));
    if as_json {
        let rows: Vec<Value> = mine
            .iter()
            .map(|k| {
                let local = here(k);
                json!({
                    "id": k["id"], "name": k["host_friendly_name"], "type": k["key_type"], "fingerprint": k["fingerprint"],
                    "expires_at": k["expires_at"], "expired": k["expired"], "last_used_at": k["last_used_at"],
                    "on_this_computer": local.is_some(), "path": local.and_then(|l| l.path.clone()),
                })
            })
            .collect();
        return print_json(&Value::Array(rows));
    }
    if mine.is_empty() {
        ui::say_out(ui::Mark::Warn, ts!("You have no SSH keys in Telepy yet; `telepy ssh` needs one. Add this computer's: telepy keys add"));
        return Ok(());
    }
    let t = now();
    // 「過期」那一格上色，比的是同一個 `ts!` 寫出來的字（這一欄其他格是日期或「從不」）。/ The "expired" cell is
    // coloured by the very word `ts!` wrote into it (the column's other cells are dates or "never").
    let expired = ts!("expired");
    let rows: Vec<Vec<String>> = mine
        .iter()
        .map(|k| {
            let expires = match (k["expired"].as_bool(), k["expires_at"].as_str()) {
                (Some(true), _) => expired.to_string(),
                (_, Some(e)) => e.get(..10).unwrap_or(e).to_string(),
                _ => ts!("never").to_string(),
            };
            let local = match here(k) {
                Some(l) => l.path.as_ref().map(|p| keys::display_path(p, &home)).unwrap_or_else(|| ts!("ssh agent").into()),
                None => String::new(),
            };
            vec![s(k, "host_friendly_name").to_string(), s(k, "key_type").to_string(), s(k, "fingerprint").to_string(), expires, table::ago(k["last_used_at"].as_str(), t), local]
        })
        .collect();
    print_table(&[ts!("NAME"), ts!("TYPE"), ts!("FINGERPRINT"), ts!("EXPIRES"), ts!("LAST USED"), ts!("ON THIS COMPUTER")], &rows, |col, text| match (col, text) {
        (3, t) if t == expired => color::BAD,
        (5, t) if !t.is_empty() => color::GOOD,
        _ => color::PLAIN,
    });
    if !mine.iter().any(|k| here(k).is_some() && k["expired"] != true) {
        outln!();
        ui::say_out(ui::Mark::Warn, ts!("None of these is on this computer, so `telepy ssh` from here would be refused. Add its key: telepy keys add"));
    }
    Ok(())
}
