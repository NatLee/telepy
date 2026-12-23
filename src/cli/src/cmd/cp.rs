//! `telepy cp`：上傳、下載（區網主機也行），大檔分段上傳。
//! `telepy cp`: upload and download (LAN hosts too), large files uploaded in parts.

use std::sync::{Arc, Mutex};

use super::*;
use crate::ui::Progress;
use crate::undo::{guarded, Key, Undo};
use crate::unreached::unreached;

// ---------------------------------------------------------------- cp

/// 現在停下來的話，檔案是什麼狀況。/ How the file stands if the copy is stopped now.
#[derive(Clone)]
struct Standing(Arc<Mutex<Stand>>);

/// 檔案的狀況。/ How the file stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    Here,
    HereHalf,
    Device,
    /// 最後一段已經送出去：來不及知道換上去了沒有。/ The last of it is on its way: too late to know whether it took the file's place.
    DeviceMaybe,
    /// 一個請求送整個檔案（舊的伺服器）：不知道到哪裡了。/ The whole file in one request (an older server): no telling how far it got.
    DeviceUnsure,
    Done,
}

impl Standing {
    const HERE: Stand = Stand::Here;
    const HERE_HALF: Stand = Stand::HereHalf;
    const DEVICE: Stand = Stand::Device;
    const DEVICE_MAYBE: Stand = Stand::DeviceMaybe;
    const DEVICE_UNSURE: Stand = Stand::DeviceUnsure;
    const DONE: Stand = Stand::Done;

    fn is(&self, now: Stand) {
        *self.0.locked() = now;
    }

    /// 被停下來時說的話。/ What is said when the copy is stopped.
    fn stopped(&self) -> &'static str {
        match *self.0.locked() {
            Stand::Here => ts!("Stopped. Nothing here was changed."),
            Stand::HereHalf => ts!("Stopped. What was written so far is incomplete."),
            Stand::Device => ts!("Stopped. The file on the device was not changed."),
            Stand::DeviceMaybe => ts!("Stopped. All of it had been sent: the file on the device may already be replaced."),
            Stand::DeviceUnsure => ts!("Stopped. The file on the device may have been replaced."),
            Stand::Done => ts!("Stopped. The copy had already finished."),
        }
    }
}

/// 下載寫到哪裡。/ Where a download is written.
enum Landing {
    /// 先寫到旁邊的暫存檔，全部到了才換成正式的檔名：中途失敗或被停掉，原本的檔案還在。
    /// Into a temporary file next to it, which takes the final name once everything is there: a failure or a stop halfway leaves the old file as it was.
    Beside { part: PathBuf, dest: PathBuf, half: Key },
    /// 直接寫進去：不是一般檔案（`/dev/stdout`、管線），那個資料夾不能放新檔案，或那是別人的檔案。/ Straight in: not a regular file (`/dev/stdout`, a pipe), a folder that takes no new files, or someone else's file.
    Direct,
}

/// 決定寫到哪裡並打開它；暫存檔先登記怎麼收、再建立。/ Decide where to write, and open it; a temporary file is listed for removal before it is made.
fn land(undo: &Undo<'_>, dest: &Path) -> Result<(Landing, std::fs::File)> {
    let failed = |e: std::io::Error| anyhow!(e).context(tr!("write {}", dest.display()));
    let direct = || Ok((Landing::Direct, std::fs::File::create(dest).map_err(failed)?));
    let old = std::fs::metadata(dest).ok();
    // 連結指向的那個檔案才是要換的，連結本身留著；指到不存在的地方就照舊由系統決定。/ A link stays: the file it points at is replaced. One that points nowhere is left to the system, as before.
    let real = match (&old, std::fs::symlink_metadata(dest)) {
        (Some(old), _) if !old.is_file() => return direct(),
        (Some(_), _) => std::fs::canonicalize(dest).map_err(failed)?,
        (None, Ok(_)) => return direct(),
        (None, Err(_)) => dest.to_path_buf(),
    };
    // 唯讀的檔案照舊不蓋：改名不看檔案本身的權限。/ A read-only file is refused as before: a rename doesn't look at the file's own permissions.
    if old.is_some() {
        std::fs::OpenOptions::new().write(true).open(&real).map_err(failed)?;
    }
    let dir = real.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let part = dir.join(format!(".telepy-{:016x}.part", rand::random::<u64>()));
    let gone = part.clone();
    let mut new = std::fs::OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    if old.is_some() {
        // 權限等一下才照舊的：那之前只有自己打得開，舊的不給別人看的，新的也沒有一刻看得到。/ It gets the old one's permissions in a moment; until then only we can open it, so what was private never shows.
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    }
    let (half, made) = undo.add_with(move || drop(std::fs::remove_file(gone)), || new.open(&part));
    match (made, old) {
        (Ok(file), Some(old)) if !same_owner(&part, &file, &old) || file.set_permissions(like(&old)).is_err() => {
            // 別人的檔案（同一個群組共用的、`sudo` 時）：換成新檔案就變成自己的了，直接寫進去；權限改不成一樣的也是。/ Someone else's file (shared by a group, or under `sudo`): a new one would become ours, so write into it. The same when it can't be given the old permissions.
            drop(file);
            undo.settle(half, || std::fs::remove_file(&part)).map_err(failed)?;
            direct()
        }
        (Ok(file), _) => Ok((Landing::Beside { part, dest: real, half }, file)),
        (Err(e), old) => {
            undo.done(half);
            if e.kind() == std::io::ErrorKind::PermissionDenied && old.is_some() { direct() } else { Err(failed(e)) }
        }
    }
}

/// 新檔案的擁有者、群組跟舊的一樣（不一樣就試著改成一樣）。/ The new file has the old one's owner and group (or can be given them).
fn same_owner(part: &Path, file: &std::fs::File, old: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{chown, MetadataExt};
        file.metadata().is_ok_and(|new| (new.uid(), new.gid()) == (old.uid(), old.gid())) || chown(part, Some(old.uid()), Some(old.gid())).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = (part, file, old);
        true
    }
}

/// 新檔案跟舊的一樣的權限（不帶 setuid 那幾位：寫進一個檔案本來就會把它們清掉）。/ The old file's permissions for the new one
/// (without setuid and its kin, which writing into a file clears as well).
fn like(old: &std::fs::Metadata) -> std::fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::Permissions::from_mode(old.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    old.permissions()
}

/// 寫的同時回報寫了多少。/ Writes, reporting how much was written.
struct Counted<'a> {
    file: std::fs::File,
    done: u64,
    total: Option<u64>,
    progress: &'a Progress,
}

impl std::io::Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(buf)?;
        self.done = self.done.saturating_add(n as u64);
        self.progress.report(self.done, self.total);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// 把回應存成 `dest`；回傳大小。/ Save the response as `dest`; returns its size.
fn save(undo: &Undo<'_>, standing: &Standing, res: &mut reqwest::blocking::Response, dest: &Path, progress: &Progress) -> Result<u64> {
    let total = res.content_length();
    let (landing, file) = land(undo, dest)?;
    let mut out = Counted { file, done: 0, total, progress };
    progress.report(0, total);
    match landing {
        Landing::Direct => {
            standing.is(Standing::HERE_HALF);
            let n = res.copy_to(&mut out).with_context(|| tr!("{} is incomplete", dest.display()))?;
            standing.is(Standing::DONE);
            Ok(n)
        }
        Landing::Beside { part, dest, half } => {
            let saved = res.copy_to(&mut out).map_err(anyhow::Error::from);
            // Windows 上開著的檔案不能改名。/ Windows can't rename an open file.
            drop(out);
            undo.settle(half, || {
                let saved = saved.and_then(|n| std::fs::rename(&part, &dest).map(|()| n).with_context(|| tr!("write {}", dest.display())));
                if saved.is_ok() {
                    standing.is(Standing::DONE);
                } else {
                    let _ = std::fs::remove_file(&part);
                }
                saved
            })
        }
    }
}

/// 上傳到哪裡了，往這兩個地方說。/ Where an upload tells how far it is.
#[derive(Clone)]
struct Told {
    progress: Progress,
    standing: Standing,
}

/// 上傳的一段：送走多少就回報多少。/ One part of an upload: reports as it is sent.
struct Sent {
    part: bytes::Bytes,
    offset: u64,
    total: u64,
    told: Told,
}

impl http_body::Body for Sent {
    type Data = bytes::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(mut self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<http_body::Frame<bytes::Bytes>, Self::Error>>> {
        if self.part.is_empty() {
            return std::task::Poll::Ready(None);
        }
        let n = self.part.len().min(64 * 1024);
        let piece = self.part.split_to(n);
        self.offset = self.offset.saturating_add(n as u64);
        self.told.progress.report(self.offset, Some(self.total));
        if self.offset >= self.total {
            self.told.standing.is(Standing::DEVICE_MAYBE);
        }
        std::task::Poll::Ready(Some(Ok(http_body::Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.part.is_empty()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact(self.part.len() as u64)
    }
}

/// 區網主機那一邊的檔案 session（`<tunnel>/<host>:path`）：用完關掉（沒傳完的暫存檔一起刪）。
/// A LAN host's file session for `cp` (`<tunnel>/<host>:path`), closed when done.
struct LanFiles<'u, 'a> {
    api: &'a Api,
    undo: &'u Undo<'a>,
    open: Key,
    tunnel_id: i64,
    session: String,
}

fn close_lan_files(api: &Api, tunnel_id: i64, session: &str) {
    let _ = api.send(Method::DELETE, &format!("/api/reverse/server/{tunnel_id}/lan/files/{}", urlencoding::encode(session)), None, Some(Duration::from_secs(10)));
}

impl Drop for LanFiles<'_, '_> {
    fn drop(&mut self) {
        close_lan_files(self.api, self.tunnel_id, &self.session);
        self.undo.done(self.open);
    }
}

/// 經裝置登入那台主機：Telepy 的金鑰，或 `TELEPY_LAN_PASSWORD` 的密碼（只拿來登入）。
/// Log in to the LAN host through the device: Telepy's key, or the password in `TELEPY_LAN_PASSWORD`.
fn open_lan_files<'u, 'a>(api: &'a Api, undo: &'u Undo<'a>, t: &Value, device_account: &str, side: &target::LanSide) -> Result<LanFiles<'u, 'a>> {
    let id = t["id"].as_i64().unwrap_or_default();
    let hosts = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?.at("hosts").as_array().cloned().unwrap_or_default();
    let h = find_host(&hosts, &side.host).ok_or_else(|| anyhow!(tr!("No LAN host '{}' behind {tunnel}. `telepy lan ls {tunnel}` lists them (by label, address or id).", side.host, tunnel = name_of(t))))?;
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
    let opening = undo.opening();
    let res = api.send(Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{}/files", h["id"]), Some(&body), Some(Duration::from_secs(60)))?;
    match api::read(res) {
        Ok(v) => {
            let session = s(&v, "session").to_string();
            let closing = session.clone();
            let open = opening.opened(move || close_lan_files(api, id, &closing));
            eoutln!("{}", color::err(color::DIM, &tr!("{}@{} through {}@{} ({})", s(&v, "login"), s(&v, "address"), device_account, name_of(t), lang::value::lan_login(s(&v, "auth")))));
            Ok(LanFiles { api, undo, open, tunnel_id: id, session })
        }
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            let hint = match code.as_str() {
                "lan_files_login" if body.at("auth") == "telepy" => ts!("\nSet TELEPY_LAN_PASSWORD to log in with a password instead (it's used once and not stored)."),
                "lan_login_required" => ts!("\nWrite the login as <tunnel>/<login>@<host>:<path>."),
                _ => "",
            };
            Err(anyhow!("{e}{hint}"))
        }
    }
}

pub(crate) fn cp(api: &Api, a: &CpArgs) -> Result<()> {
    let undo = Undo::default();
    let standing = Standing(Arc::new(Mutex::new(if target::parse_remote(&a.to).is_some() { Standing::DEVICE } else { Standing::HERE })));
    guarded(&undo, |_| standing.stopped().to_string(), || copy(api, &undo, &standing, a))
}

/// `大小`，給人看時慢的那種再加花了多久。/ The size, and for people how long it took when it was not instant.
fn size_and_time(size: u64, took: Duration) -> String {
    // 大小的數字與單位之間用不換行空白：折行不會把「6 B」拆成兩行。/ A no-break space between the number and its unit, so wrapping never splits "6 B".
    let glued = |t: String| t.replace(' ', &ui::GLUE.to_string());
    if took < Duration::from_secs(1) { glued(ui::size(size)) } else { tr!("{} in {}", glued(ui::size(size)), glued(ui::secs(took))) }
}

fn copy<'a>(api: &'a Api, undo: &Undo<'a>, standing: &Standing, a: &CpArgs) -> Result<()> {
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
                    let f = open_lan_files(api, undo, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let url = format!("/api/sftp/download/{id}/{}?path={}", urlencoding::encode(&user), urlencoding::encode(&path));
            let base = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
            let (got, took) = ui::with_progress(&tr!("Downloading {}", clean::line(&base)), |progress| -> Result<_> {
                // 沒有整體時限：大檔 / 大資料夾要多久就多久（資料一直在流）。/ No overall limit: big downloads take as long as they take.
                let mut res = api.request(Method::GET, &url)?.timeout(Duration::from_secs(24 * 3600)).send().map_err(unreached(&api.server)).with_context(|| tr!("download {}", a.from))?;
                if res.status().as_u16() >= 400 {
                    return Err(api::failure(res));
                }
                let zip = res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("zip"));
                let mut dest = PathBuf::from(&a.to);
                if dest.is_dir() {
                    dest = dest.join(if zip { format!("{base}.zip") } else { base.clone() });
                }
                let written = save(undo, standing, &mut res, &dest, progress).with_context(|| tr!("download {}", a.from))?;
                Ok((written, zip, dest))
            });
            let (written, zip, dest) = got?;
            if ui::human_err() {
                let said = if zip {
                    tr!("{} → {} ({}, zipped directory)", a.from, dest.display(), size_and_time(written, took))
                } else {
                    format!("{} → {} ({})", a.from, dest.display(), size_and_time(written, took))
                };
                ui::say(ui::Mark::Ok, &said);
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
                    let f = open_lan_files(api, undo, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let src = Path::new(&a.from);
            if src.is_dir() {
                bail!(tr!("{} is a directory; telepy cp copies files (use `telepy scp -r` for directories).", src.display()));
            }
            let name = file_name(src);
            // 給人看：裝置那一邊寫成指令裡的樣子（`通道:路徑`）。/ For people the device side reads as it is written in the command (`tunnel:path`).
            let uploaded = |landed: &str, size: Option<String>| {
                if ui::human_err() {
                    ui::say(ui::Mark::Ok, &format!("{} → {}:{}{}", a.from, tgt, landed, size.map(|s| format!(" ({s})")).unwrap_or_default()));
                } else {
                    eoutln!("{} → {} {}", a.from, tgt, landed);
                }
            };
            let (sent, took) = ui::with_progress(&tr!("Uploading {}", clean::line(&name)), |progress| upload_in_parts(api, undo, id, &user, src, &path, &Told { progress: progress.clone(), standing: standing.clone() }));
            if let Some((landed, size)) = sent? {
                uploaded(&landed, Some(size_and_time(size, took)));
                return Ok(());
            }
            // 舊的伺服器沒有分段上傳：整個檔案一個請求。/ An older server without parts: one request.
            undo.go_on();
            standing.is(Standing::DEVICE_UNSURE);
            let part = reqwest::blocking::multipart::Part::file(src).with_context(|| tr!("read {}", src.display()))?.file_name(name);
            let form = reqwest::blocking::multipart::Form::new().part("file", part);
            let url = format!("/api/sftp/upload/{id}/{}?destination_path={}", urlencoding::encode(&user), urlencoding::encode(if path.is_empty() { "." } else { &path }));
            let v = ui::wait(&tr!("Uploading {}", clean::line(&src.display().to_string())), || api::read(api.request(Method::POST, &url)?.timeout(Duration::from_secs(3600)).multipart(form).send().map_err(unreached(&api.server))?))?;
            standing.is(Standing::DONE);
            uploaded(v.get("path").and_then(Value::as_str).unwrap_or(&path), None);
        }
        (Some(_), Some(_)) => bail!(ts!("Copy between a device and this computer; device-to-device isn't supported.")),
        (None, None) => bail!(ts!("Write the device side as <tunnel>[@account]:<path>, or a LAN host behind it as <tunnel>[@account]/[login@]<host>:<path>.")),
    }
    Ok(())
}

/// 上傳到資料夾時用的檔名。/ The name a file gets when it is uploaded into a folder.
fn file_name(src: &Path) -> String {
    src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "upload".into())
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
/// did. `Ok(None)` = an older server without the endpoint. Returns where it landed and its size.
fn upload_in_parts<'a>(api: &'a Api, undo: &Undo<'a>, id: i64, user: &str, src: &Path, path: &str, told: &Told) -> Result<Option<(String, u64)>> {
    let remote = if path.is_empty() { "~" } else { path };
    let stat = api.send(Method::GET, &format!("/api/sftp/stat/{id}/{}?path={}", urlencoding::encode(user), urlencoding::encode(remote)), None, None)?;
    let target = match stat.status().as_u16() {
        200 => {
            let v = api::read_as(stat, true)?;
            // 指向資料夾的連結也是資料夾（macOS 的 /tmp、/var、/etc 都是連結）：以前把它當成檔名去蓋，伺服器回「is a folder」。
            // A link to a folder is a folder too (macOS's /tmp, /var and /etc are links); it used to be taken for the
            // file's name, and the server answered "is a folder".
            if v.at("type") == "directory" || (v.at("type") == "symlink" && v.at("target_type") == "directory") {
                format!("{}/{}", v.at("path").as_str().unwrap_or(remote).trim_end_matches('/'), file_name(src))
            } else {
                remote.to_string()
            }
        }
        404 => remote.to_string(),
        _ => return Err(api::failure(stat)),
    };
    let file = std::fs::File::open(src).with_context(|| tr!("read {}", src.display()))?;
    let size = file.metadata()?.len();
    let upload: String = {
        use rand::seq::SliceRandom;
        let abc = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::thread_rng();
        (0..16).filter_map(|_| abc.choose(&mut rng)).map(|b| *b as char).collect()
    };
    let base = format!("/api/sftp/upload-part/{id}/{}", urlencoding::encode(user));
    // 中途被停掉：裝置上沒傳完的那個檔案一起刪。/ Stopped halfway: the unfinished file on the device goes as well.
    let cancel = format!("{base}?path={}&upload={upload}", urlencoding::encode(&target));
    let half = undo.add(move || {
        let _ = api.send(Method::DELETE, &cancel, None, Some(Duration::from_secs(10)));
    });
    let landed = Parts { api, undo, src, size, base: &base, upload: &upload, target: &target, told }.send(file);
    undo.settle(half, || {
        if matches!(landed, Ok(Some(_))) {
            told.standing.is(Standing::DONE);
        }
    });
    Ok(landed?.map(|landed| (landed, size)))
}

/// 一次分段上傳。/ One upload in parts.
struct Parts<'p, 'a> {
    api: &'p Api,
    undo: &'p Undo<'a>,
    src: &'p Path,
    size: u64,
    base: &'p str,
    upload: &'p str,
    target: &'p str,
    told: &'p Told,
}

impl Parts<'_, '_> {
    fn send(&self, mut file: std::fs::File) -> Result<Option<String>> {
        use std::io::{Read, Seek, SeekFrom};
        let Parts { api, undo, src, size, base, upload, target, told } = *self;
        // 不用 blocking 的 client：邊送邊回報時，伺服器沒讀完就先回的答案（409、403…）在那裡會變成「送不出去」而不見。
        // Not the blocking client: with a body that reports as it goes, an answer the server gives before reading it all (409, 403…) is lost there behind "couldn't send".
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let http = reqwest::Client::builder().user_agent(api::user_agent()).connect_timeout(Duration::from_secs(15)).build()?;
        let mut offset = 0u64;
        let mut attempt = 0u32;
        loop {
            let len = UPLOAD_PART.min(size.saturating_sub(offset));
            let mut buf = vec![0u8; len as usize];
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut buf).with_context(|| tr!("read {}", src.display()))?;
            let q = format!("path={}&upload={upload}&offset={offset}&total={size}&overwrite=1{}", urlencoding::encode(target), if attempt > 0 { "&retry=1" } else { "" });
            let bearer = api.bearer_now()?;
            undo.go_on();
            if offset >= size {
                // 空的檔案沒有內容可以回報。/ An empty file has no bytes to report by.
                told.standing.is(Standing::DEVICE_MAYBE);
            }
            let sent = rt.block_on(async {
                let body = Sent { part: buf.into(), offset, total: size, told: told.clone() };
                let put = http.put(api.url(&format!("{base}?{q}"))).bearer_auth(bearer).timeout(Duration::from_secs(600));
                let res = put.header(reqwest::header::CONTENT_TYPE, "application/octet-stream").body(reqwest::Body::wrap(body)).send().await?;
                Ok::<_, reqwest::Error>((res.status().as_u16(), res.json::<Value>().await.unwrap_or(Value::Null)))
            });
            // 連線斷了（沒有回答）：等一下重送。/ The connection dropped (no answer): resend after a wait.
            let (status, mut body) = match sent {
                Ok(answer) => answer,
                Err(_) if attempt < 5 => {
                    attempt = attempt.saturating_add(1);
                    std::thread::sleep(Duration::from_secs(1 << attempt.min(4)));
                    continue;
                }
                Err(e) => return Err(unreached(&api.server)(e)).with_context(|| tr!("upload {}", src.display())),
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
                (200, _) if body.at("done") == true => return Ok(Some(body.at("path").as_str().unwrap_or(target).to_string())),
                (200, _) | (409, Some("upload_offset")) if body.at("received").is_u64() => {
                    offset = body.at("received").as_u64().unwrap_or(offset);
                    attempt = 0;
                }
                _ => return Err(api::HttpError { status, body }.into()),
            }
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
