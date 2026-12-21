//! `telepy cp`：上傳、下載（區網主機也行），大檔分段上傳。
//! `telepy cp`: upload and download (LAN hosts too), large files uploaded in parts.

use super::*;

// ---------------------------------------------------------------- cp

/// 區網主機那一邊的檔案 session（`<tunnel>/<host>:path`）：用完關掉（沒傳完的暫存檔一起刪）。
/// A LAN host's file session for `cp` (`<tunnel>/<host>:path`), closed when done.
struct LanFiles<'a> {
    api: &'a Api,
    tunnel_id: i64,
    session: String,
}

impl Drop for LanFiles<'_> {
    fn drop(&mut self) {
        let _ = self.api.send(Method::DELETE, &format!("/api/reverse/server/{}/lan/files/{}", self.tunnel_id, urlencoding::encode(&self.session)), None, Some(Duration::from_secs(10)));
    }
}

/// 經裝置登入那台主機：Telepy 的金鑰，或 `TELEPY_LAN_PASSWORD` 的密碼（只拿來登入）。
/// Log in to the LAN host through the device: Telepy's key, or the password in `TELEPY_LAN_PASSWORD`.
fn open_lan_files<'a>(api: &'a Api, t: &Value, device_account: &str, side: &target::LanSide) -> Result<LanFiles<'a>> {
    let id = t["id"].as_i64().unwrap_or_default();
    let hosts = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?.at("hosts").as_array().cloned().unwrap_or_default();
    let h = find_host(&hosts, &side.host).ok_or_else(|| anyhow!("No LAN host '{}' behind {}. `telepy lan ls {}` lists them (by label, address or id).", side.host, name_of(t), name_of(t)))?;
    let mut body = json!({ "account": device_account, "auth": "telepy" });
    if let Some(login) = &side.login {
        body.put("login", json!(login));
    }
    if let Ok(pw) = std::env::var("TELEPY_LAN_PASSWORD") {
        if !pw.is_empty() {
            body.put("auth", json!("password"));
            body.put("password", json!(pw));
        }
    }
    let res = api.send(Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{}/files", h["id"]), Some(&body), Some(Duration::from_secs(60)))?;
    match api::read(res) {
        Ok(v) => {
            eoutln!("{}", color::err(color::DIM, &format!("{}@{} through {}@{} ({})", s(&v, "login"), s(&v, "address"), device_account, name_of(t), s(&v, "auth"))));
            Ok(LanFiles { api, tunnel_id: id, session: s(&v, "session").to_string() })
        }
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            let hint = match code.as_str() {
                "lan_files_login" if body.at("auth") == "telepy" => "\nSet TELEPY_LAN_PASSWORD to log in with a password instead (it's used once and not stored).",
                "lan_login_required" => "\nWrite the login as <tunnel>/<login>@<host>:<path>.",
                _ => "",
            };
            Err(anyhow!("{e}{hint}"))
        }
    }
}

pub(crate) fn cp(api: &Api, a: &CpArgs) -> Result<()> {
    let from = target::parse_remote(&a.from);
    let to = target::parse_remote(&a.to);
    let d = dashboard(api)?;
    match (from, to) {
        (Some((tgt, path)), None) => {
            let (device, lan) = target::split_lan(&tgt);
            let (t, acc) = resolve(&d.tunnels, &device)?;
            let (_, mut user) = account(api, &t, acc.as_deref())?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let _lan = match &lan {
                Some(side) => {
                    let f = open_lan_files(api, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let url = format!("/api/sftp/download/{id}/{}?path={}", urlencoding::encode(&user), urlencoding::encode(&path));
            // 沒有整體時限：大檔 / 大資料夾要多久就多久（資料一直在流）。/ No overall limit: big downloads take as long as they take.
            let mut res = api.request(Method::GET, &url)?.timeout(Duration::from_secs(24 * 3600)).send().with_context(|| format!("download {}", a.from))?;
            if res.status().as_u16() >= 400 {
                return Err(api::failure(res));
            }
            let zip = res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("zip"));
            let base = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
            let mut dest = PathBuf::from(&a.to);
            if dest.is_dir() {
                dest = dest.join(if zip { format!("{base}.zip") } else { base });
            }
            // 直接寫到磁碟，不先放進記憶體；失敗就不留半個檔案。/ Straight to disk; a failure leaves no half file.
            let mut file = std::fs::File::create(&dest).with_context(|| format!("write {}", dest.display()))?;
            let written = match res.copy_to(&mut file) {
                Ok(n) => n,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&dest);
                    return Err(anyhow!(e).context(format!("download {}", a.from)));
                }
            };
            if ui::human_err() {
                // 大小的數字與單位之間用不換行空白：折行不會把「6 B」拆成兩行。/ A no-break space between the number and its unit, so wrapping never splits "6 B".
                ui::say(ui::Mark::Ok, &format!("{} → {} ({}{})", a.from, dest.display(), ui::size(written).replace(' ', &ui::GLUE.to_string()), if zip { ", zipped directory" } else { "" }));
            } else {
                eoutln!("{} → {} ({} bytes{})", a.from, dest.display(), written, if zip { ", zipped directory" } else { "" });
            }
        }
        (None, Some((tgt, path))) => {
            let (device, lan) = target::split_lan(&tgt);
            let (t, acc) = resolve(&d.tunnels, &device)?;
            let (_, mut user) = account(api, &t, acc.as_deref())?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let _lan = match &lan {
                Some(side) => {
                    let f = open_lan_files(api, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let src = Path::new(&a.from);
            if src.is_dir() {
                bail!("{} is a directory; telepy cp copies files (use `telepy scp -r` for directories).", src.display());
            }
            let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "upload".into());
            // 給人看：裝置那一邊寫成指令裡的樣子（`通道:路徑`）。/ For people the device side reads as it is written in the command (`tunnel:path`).
            let uploaded = |landed: &str| {
                if ui::human_err() {
                    ui::say(ui::Mark::Ok, &format!("{} → {}:{}", a.from, tgt, landed));
                } else {
                    eoutln!("{} → {} {}", a.from, tgt, landed);
                }
            };
            if let Some(landed) = upload_in_parts(api, id, &user, src, &path, &name)? {
                uploaded(&landed);
                return Ok(());
            }
            // 舊的伺服器沒有分段上傳：整個檔案一個請求。/ An older server without parts: one request.
            let part = reqwest::blocking::multipart::Part::file(src).with_context(|| format!("read {}", src.display()))?.file_name(name);
            let form = reqwest::blocking::multipart::Form::new().part("file", part);
            let url = format!("/api/sftp/upload/{id}/{}?destination_path={}", urlencoding::encode(&user), urlencoding::encode(if path.is_empty() { "." } else { &path }));
            let res = api.request(Method::POST, &url)?.timeout(Duration::from_secs(3600)).multipart(form).send()?;
            let v = api::read(res)?;
            uploaded(v.get("path").and_then(Value::as_str).unwrap_or(&path));
        }
        (Some(_), Some(_)) => bail!("Copy between a device and this computer; device-to-device isn't supported."),
        (None, None) => bail!("Write the device side as <tunnel>[@account]:<path>, or a LAN host behind it as <tunnel>[@account]/[login@]<host>:<path>."),
    }
    Ok(())
}

/// 分段上傳的一段多大（後端最多收 32 MiB；前面的代理常常一個請求只放 100 MB）。/ Bytes per upload part.
const UPLOAD_PART: u64 = 8 * 1024 * 1024;

/// 這個回答值得等一下重送嗎（前面的代理放棄了、太忙）。裝置在期限內沒回答（`device_not_answering`，504）不重送：
/// 那會把一次 10 秒的等待變成好幾次，直接把訊息給人看。/ Worth resending after a wait? Not when the device did not
/// answer in time (`device_not_answering`): resending multiplies the wait; the message is shown instead.
fn resend(status: u16, code: Option<&str>) -> bool {
    code != Some("device_not_answering") && matches!(status, 408 | 429 | 502 | 503 | 504 | 520..=524)
}

/// 分段上傳（`PUT /api/sftp/upload-part/…`，每段一個請求，斷了重送那一段，完成才改名成目標）。
/// 目標：裝置上的資料夾 → 放進去（保留檔名），否則就是完整路徑；同名就取代（跟以前的 `cp` 一樣）。
/// `Ok(None)` = 伺服器還沒有這個端點（舊版），呼叫端改用一個請求的上傳。
/// Upload in parts (one request per part, failed parts resent, renamed onto the target when complete). A folder on
/// the device keeps the file's name; otherwise the path is the target; an existing file is replaced, as `cp` always
/// did. `Ok(None)` = an older server without the endpoint.
fn upload_in_parts(api: &Api, id: i64, user: &str, src: &Path, path: &str, name: &str) -> Result<Option<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let remote = if path.is_empty() { "~" } else { path };
    let stat = api.send(Method::GET, &format!("/api/sftp/stat/{id}/{}?path={}", urlencoding::encode(user), urlencoding::encode(remote)), None, None)?;
    let target = match stat.status().as_u16() {
        200 => {
            let v = api::read_as(stat, true)?;
            // 指向資料夾的連結也是資料夾（macOS 的 /tmp、/var、/etc 都是連結）：以前把它當成檔名去蓋，伺服器回「is a folder」。
            // A link to a folder is a folder too (macOS's /tmp, /var and /etc are links); it used to be taken for the
            // file's name, and the server answered "is a folder".
            if v.at("type") == "directory" || (v.at("type") == "symlink" && v.at("target_type") == "directory") {
                format!("{}/{name}", v.at("path").as_str().unwrap_or(remote).trim_end_matches('/'))
            } else {
                remote.to_string()
            }
        }
        404 => remote.to_string(),
        _ => return Err(api::failure(stat)),
    };
    let mut file = std::fs::File::open(src).with_context(|| format!("read {}", src.display()))?;
    let size = file.metadata()?.len();
    let upload: String = {
        use rand::seq::SliceRandom;
        let abc = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::thread_rng();
        (0..16).filter_map(|_| abc.choose(&mut rng)).map(|b| *b as char).collect()
    };
    let base = format!("/api/sftp/upload-part/{id}/{}", urlencoding::encode(user));
    let mut offset = 0u64;
    let mut attempt = 0u32;
    loop {
        let len = UPLOAD_PART.min(size.saturating_sub(offset));
        let mut buf = vec![0u8; len as usize];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf).with_context(|| format!("read {}", src.display()))?;
        let q = format!("path={}&upload={upload}&offset={offset}&total={size}&overwrite=1{}", urlencoding::encode(&target), if attempt > 0 { "&retry=1" } else { "" });
        let sent = api
            .request(Method::PUT, &format!("{base}?{q}"))?
            .timeout(Duration::from_secs(600))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(buf)
            .send();
        // 連線斷了（沒有回答）：等一下重送。/ The connection dropped (no answer): resend after a wait.
        let (status, mut body) = match sent {
            Ok(res) => (res.status().as_u16(), res.json::<Value>().unwrap_or(Value::Null)),
            Err(_) if attempt < 5 => {
                attempt = attempt.saturating_add(1);
                std::thread::sleep(Duration::from_secs(1 << attempt.min(4)));
                continue;
            }
            Err(e) => return Err(e).with_context(|| format!("upload {}", src.display())),
        };
        if resend(status, body.at("code").as_str()) && attempt < 5 {
            attempt = attempt.saturating_add(1);
            std::thread::sleep(Duration::from_secs(1 << attempt.min(4)));
            continue;
        }
        if offset == 0 && attempt == 0 && matches!(status, 404 | 405) {
            return Ok(None);
        }
        // 這裡沒經過 `api::read`：錯誤的那種照樣把字洗過（成功的 `path` 是裝置上的路徑，原樣）。
        // This one bypasses `api::read`: an error body is cleaned all the same (a successful `path` is a device path, kept as it is).
        if status >= 400 {
            clean::value(&mut body);
        }
        match (status, body.at("code").as_str()) {
            (200, _) if body.at("done") == true => return Ok(Some(body.at("path").as_str().unwrap_or(&target).to_string())),
            (200, _) | (409, Some("upload_offset")) if body.at("received").is_u64() => {
                offset = body.at("received").as_u64().unwrap_or(offset);
                attempt = 0;
            }
            _ => return Err(api::HttpError { status, body }.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_proxy_giving_up_is_resent_never_a_device_that_did_not_answer() {
        let cases: [(u16, Option<&str>, bool); 8] = [
            (502, None, true),
            (504, None, true),
            (504, Some("timeout"), true),
            (504, Some("device_not_answering"), false),
            (429, None, true),
            (522, None, true),
            (400, None, false),
            (409, Some("upload_offset"), false),
        ];
        for (status, code, want) in cases {
            assert_eq!(resend(status, code), want, "{status} {code:?}");
        }
    }
}
