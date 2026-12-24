//! 有哪些東西要傳：這台電腦的（連線之前就數好）與裝置的。指名的連結都跟過去；資料夾裡的照 [`Folders`]：`scp` 跟著走（會
//! 繞回自己的不跟），`sftp` 不傳。
//! What there is to copy: on this computer (counted before connecting) and on the device. A link that is named is always
//! followed; those inside a folder go by [`Folders`]: `scp` follows them (but not one that leads back into itself), `sftp`
//! leaves them out.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use russh_sftp::protocol::FileAttributes;

use super::far::{kind, Far, Kind, No};
use super::paths::{self, Place, Unusable};

/// 最深幾層，跟 `scp` 一樣。/ How deep at most, as `scp`.
const DEEPEST: usize = 64;
/// 同時讀幾個資料夾。/ How many folders are read at once.
const AT_ONCE: usize = 16;

/// 資料夾傳不傳，裡面的連結怎麼辦。/ Whether folders are copied, and what becomes of the links inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folders {
    /// 沒有 `-r`：不傳。/ No `-r`: they are not.
    No,
    /// `scp -r`：連結指到的東西也傳。/ `scp -r`: what a link leads to is copied as well.
    Followed,
    /// `sftp` 的 `-r`：裡面的連結不傳，只數有幾個。/ `sftp`'s `-r`: the links inside are not copied, only counted.
    WithoutLinks,
}

/// 一個來源。/ One source.
#[derive(Debug, Clone)]
pub struct Root {
    /// 放進資料夾時叫什麼；`None` = 裡面的東西直接放進去（`tree/.`）。/ Its name inside a folder; `None` = what is in it goes straight in (`tree/.`).
    pub name: Option<String>,
    pub folder: bool,
    /// 打的字（萬用字元的是展開後的）。/ As typed (what a wildcard stood for, for those).
    pub typed: String,
}

/// 最後讀、最後改的時間：1970 年起的秒數，SFTP 就是這樣記的。/ When it was last read and last changed: seconds since 1970, which is how SFTP keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub read: u32,
    pub changed: u32,
}

impl Times {
    fn there(attrs: &FileAttributes) -> Option<Times> {
        Some(Times { read: attrs.atime?, changed: attrs.mtime? })
    }

    fn here(meta: &std::fs::Metadata) -> Option<Times> {
        let secs = |at: std::io::Result<std::time::SystemTime>| u32::try_from(at.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()).ok();
        Some(Times { read: secs(meta.accessed())?, changed: secs(meta.modified())? })
    }
}

/// 一個檔案或資料夾。`rel` = 在來源裡的位置，用 `/` 分開；空的 = 來源本身。/ A file or folder. `rel` = where it is inside its source, with `/`; empty = the source itself.
#[derive(Debug, Clone)]
pub struct Entry<P> {
    pub from: P,
    pub root: usize,
    pub rel: String,
    pub size: u64,
    pub mode: Option<u32>,
    pub times: Option<Times>,
}

/// 沒傳成的一個，與為什麼。/ One that was not copied, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub shown: String,
    pub why: String,
    /// 名稱解不出來：改用系統的 `scp` 傳得了。/ A name that can't be read as text: the system's `scp` can copy it.
    pub not_text: bool,
    /// 只是少了 `-r`。/ All it lacks is `-r`.
    pub folder: bool,
}

impl Failed {
    pub fn new(shown: &str, why: impl Into<String>) -> Failed {
        Failed { shown: shown.to_string(), why: why.into(), not_text: false, folder: false }
    }

    fn folder(shown: &str) -> Failed {
        Failed { folder: true, ..Failed::new(shown, ts!("a folder (add -r to copy folders)")) }
    }

    pub fn name(shown: &str, unusable: Unusable) -> Failed {
        let why = match unusable {
            Unusable::Elsewhere => ts!("a name that can't be used safely"),
            Unusable::NotText => ts!("its name is not UTF-8"),
            Unusable::NotHere => ts!("this computer can't store that name"),
        };
        Failed { not_text: unusable == Unusable::NotText, ..Failed::new(shown, why) }
    }
}

#[derive(Debug)]
pub struct Found<P> {
    pub roots: Vec<Root>,
    /// 上面的在前面。/ Parents come first.
    pub folders: Vec<Entry<P>>,
    pub files: Vec<Entry<P>>,
    pub failed: Vec<Failed>,
    /// 沒傳的連結有幾個（[`Folders::WithoutLinks`]）。/ How many links were left out ([`Folders::WithoutLinks`]).
    pub links: usize,
}

impl<P> Default for Found<P> {
    fn default() -> Self {
        Found { roots: Vec::new(), folders: Vec::new(), files: Vec::new(), failed: Vec::new(), links: 0 }
    }
}

impl<P> Found<P> {
    /// 給人看的名稱：只有一個資料夾就從它裡面算起，不然前面帶著來源的名稱。/ The name people see: from inside the folder when it is the only source, else with the source's name in front.
    pub fn shown(&self, root: usize, rel: &str) -> String {
        shown(&self.roots, root, rel)
    }

    /// 沒有東西可以傳。/ There is nothing to copy.
    pub fn nothing(&self) -> bool {
        self.files.is_empty() && self.folders.is_empty()
    }

    fn ready(mut self) -> Self {
        self.folders.sort_by(|a, b| (a.root, &a.rel).cmp(&(b.root, &b.rel)));
        self.files.sort_by(|a, b| (a.root, &a.rel).cmp(&(b.root, &b.rel)));
        self
    }
}

fn shown(roots: &[Root], root: usize, rel: &str) -> String {
    let Some(r) = roots.get(root) else { return rel.to_string() };
    let name = r.name.as_deref().unwrap_or(&r.typed);
    match (rel, roots.len()) {
        ("", _) => name.to_string(),
        (rel, 1) => rel.to_string(),
        (rel, _) => paths::under(name, rel),
    }
}

/// 一路上經過的資料夾真正的位置：連結指回其中一個就是繞回自己。/ Where the folders on the way really are: a link to one of them leads back into itself.
#[derive(Debug)]
struct Way {
    real: String,
    up: Option<Arc<Way>>,
}

impl Way {
    fn passes(&self, real: &str) -> bool {
        self.real == real || self.up.as_ref().is_some_and(|up| up.passes(real))
    }
}

fn not_a_file() -> &'static str {
    ts!("not a regular file")
}

fn goes_round() -> &'static str {
    ts!("a link back to a folder it is in")
}

fn too_deep() -> &'static str {
    ts!("folders more than 64 deep")
}

// ---------------------------------------------------------------- 這台電腦 / this computer

/// 本機的錯誤說成人話。/ A local error in plain words.
pub fn here_why(e: &std::io::Error, reading: bool) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => ts!("it is not there").into(),
        std::io::ErrorKind::PermissionDenied if reading => ts!("no permission to read it").into(),
        std::io::ErrorKind::PermissionDenied => ts!("no permission to write it").into(),
        _ => e.to_string(),
    }
}

fn mode_of(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        Some(std::os::unix::fs::MetadataExt::mode(meta) & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn real_here(path: &Path) -> String {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned()
}

/// 這台電腦上的來源。`over` = 不用數了（那一輪停掉了）。/ The sources on this computer. `over` = no need to go on counting (the round was stopped).
pub fn here(froms: &[String], folders: Folders, over: &AtomicBool) -> Found<PathBuf> {
    let mut found = Found { roots: froms.iter().map(|f| Root { name: paths::own_name(f, cfg!(windows)).map(str::to_string), folder: false, typed: f.clone() }).collect(), ..Found::default() };
    for (root, typed) in froms.iter().enumerate() {
        let from = PathBuf::from(typed);
        let meta = match std::fs::metadata(&from) {
            Ok(meta) => meta,
            Err(e) => {
                found.failed.push(Failed::new(typed, here_why(&e, true)));
                continue;
            }
        };
        if let Some(r) = found.roots.get_mut(root) {
            r.folder = meta.is_dir();
        }
        if meta.is_file() {
            found.files.push(Entry { from, root, rel: String::new(), size: meta.len(), mode: mode_of(&meta), times: Times::here(&meta) });
        } else if !meta.is_dir() {
            found.failed.push(Failed::new(typed, not_a_file()));
        } else if folders == Folders::No {
            found.failed.push(Failed::folder(typed));
        } else {
            let way = Arc::new(Way { real: real_here(&from), up: None });
            found.folders.push(Entry { from: from.clone(), root, rel: String::new(), size: 0, mode: mode_of(&meta), times: Times::here(&meta) });
            walk_here(&mut found, root, from, way, folders == Folders::Followed, over);
        }
    }
    found.ready()
}

fn walk_here(found: &mut Found<PathBuf>, root: usize, top: PathBuf, way: Arc<Way>, follow: bool, over: &AtomicBool) {
    let mut todo = vec![(top, String::new(), way, 1usize)];
    while let Some((folder, rel, way, depth)) = todo.pop() {
        if over.load(Ordering::Relaxed) {
            return;
        }
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) => {
                let name = found.shown(root, &rel);
                found.failed.push(Failed::new(&name, here_why(&e, true)));
                continue;
            }
        };
        for entry in entries.flatten() {
            let linked = entry.file_type().is_ok_and(|t| t.is_symlink());
            if linked && !follow {
                found.links = found.links.saturating_add(1);
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                let shown = found.shown(root, &paths::under(&rel, &name.to_string_lossy()));
                found.failed.push(Failed::name(&shown, Unusable::NotText));
                continue;
            };
            let (from, rel) = (entry.path(), paths::under(&rel, name));
            let shown = found.shown(root, &rel);
            let fail = |found: &mut Found<PathBuf>, why: String| found.failed.push(Failed::new(&shown, why));
            let meta = match std::fs::metadata(&from) {
                Ok(meta) => meta,
                Err(e) => {
                    fail(found, here_why(&e, true));
                    continue;
                }
            };
            if meta.is_file() {
                found.files.push(Entry { from, root, rel, size: meta.len(), mode: mode_of(&meta), times: Times::here(&meta) });
            } else if !meta.is_dir() {
                fail(found, not_a_file().into());
            } else if depth >= DEEPEST {
                fail(found, too_deep().into());
            } else {
                let real = if linked { real_here(&from) } else { Path::new(&way.real).join(name).to_string_lossy().into_owned() };
                if linked && way.passes(&real) {
                    fail(found, goes_round().into());
                    continue;
                }
                found.folders.push(Entry { from: from.clone(), root, rel: rel.clone(), size: 0, mode: mode_of(&meta), times: Times::here(&meta) });
                todo.push((from, rel, Arc::new(Way { real, up: Some(way.clone()) }), depth.saturating_add(1)));
            }
        }
    }
}

// ---------------------------------------------------------------- 裝置 / the device

/// 裝置的「不行」說成人話。/ The device's "no" in plain words.
pub fn far_why(no: &No, reading: bool) -> String {
    match no {
        No::Gone => ts!("it is not there").into(),
        No::Denied if reading => ts!("no permission to read it").into(),
        No::Denied => ts!("no permission to write it").into(),
        No::Lost => ts!("the connection was lost").into(),
        No::Said(said) if said.is_empty() => ts!("the device refused, without saying why").into(),
        No::Said(said) => tr!("the device refused: {said}"),
    }
}

/// `~user` 展開；其他照 SFTP 的寫法。`Err` = 展不開，為什麼。/ `~user` expanded; everything else as SFTP writes it. `Err` = it can't be, and why.
pub async fn far_path(far: &Far, typed: &str) -> Result<String, String> {
    match paths::far(typed) {
        paths::Far::Is(path) => Ok(path),
        paths::Far::Expand(path) => match far.expand(&path).await {
            Ok(Some(path)) => Ok(path),
            Ok(None) => Err(ts!("this device can't look up ~user; write the whole path").into()),
            Err(no) => Err(far_why(&no, true)),
        },
    }
}

/// 裝置上的來源。`windows` = 要存在 Windows 上。`Err` = 連線斷了。/ The sources on the device. `windows` = they will be stored on Windows. `Err` = the connection is gone.
pub async fn there(far: &Far, place: &Place, froms: &[String], folders: Folders, windows: bool) -> Result<Found<String>, No> {
    let mut found: Found<String> = Found::default();
    let mut tops: Vec<(String, FileAttributes)> = Vec::new();
    for typed in froms {
        let path = match far_path(far, typed).await {
            Ok(path) => path,
            Err(why) => {
                found.failed.push(Failed::new(&place.typed(typed), why));
                continue;
            }
        };
        let matches = unfold(far, &path, if place.folder.is_empty() { Names::AsTyped } else { Names::Followed }).await?;
        if matches.is_empty() {
            found.failed.push(Failed::new(&place.typed(typed), ts!("it is not there")));
        }
        for path in matches {
            let typed = if paths::wild(typed) { place.short(&path) } else { place.typed(typed) };
            // 名稱是裝置給的（萬用字元）或人打的：兩種都要能存在這裡。/ The device gave the name (a wildcard) or the person typed it: either has to be storable here.
            let name = paths::own_name(&path, false).map(str::to_string);
            if let Some(Err(unusable)) = name.as_deref().map(|n| paths::usable(n, windows)) {
                found.failed.push(Failed::name(&typed, unusable));
                continue;
            }
            match far.stat(&path).await {
                Ok(Some(attrs)) => {
                    found.roots.push(Root { name, folder: kind(&attrs) == Some(Kind::Folder), typed });
                    tops.push((path, attrs));
                }
                Ok(None) => found.failed.push(Failed::new(&typed, ts!("it is not there"))),
                Err(No::Lost) => return Err(No::Lost),
                Err(no) => found.failed.push(Failed::new(&typed, far_why(&no, true))),
            }
        }
    }
    let mut todo = Vec::new();
    for (root, (path, attrs)) in tops.into_iter().enumerate() {
        let typed = found.roots.get(root).map(|r| r.typed.clone()).unwrap_or_default();
        match kind(&attrs) {
            Some(Kind::Folder) if folders != Folders::No => {
                let real = far.real(&path).await.unwrap_or_else(|_| path.clone());
                found.folders.push(Entry { from: path.clone(), root, rel: String::new(), size: 0, mode: attrs.permissions.map(|p| p & 0o7777), times: Times::there(&attrs) });
                todo.push(Folder { path, root, rel: String::new(), way: Arc::new(Way { real, up: None }), depth: 1 });
            }
            Some(Kind::Folder) => found.failed.push(Failed::folder(&typed)),
            Some(Kind::File) | None => found.files.push(Entry { from: path, root, rel: String::new(), size: attrs.size.unwrap_or(0), mode: attrs.permissions.map(|p| p & 0o7777), times: Times::there(&attrs) }),
            Some(_) => found.failed.push(Failed::new(&typed, not_a_file())),
        }
    }
    let mut reading = FuturesUnordered::new();
    loop {
        while reading.len() < AT_ONCE {
            let Some(folder) = todo.pop() else { break };
            reading.push(read(far, folder, folders == Folders::Followed, windows));
        }
        let Some((folder, inside)) = reading.next().await else { break };
        let inside = match inside {
            Ok(inside) => inside,
            Err(No::Lost) => return Err(No::Lost),
            Err(no) => {
                let name = found.shown(folder.root, &folder.rel);
                found.failed.push(Failed::new(&name, far_why(&no, true)));
                continue;
            }
        };
        for (name, what) in inside {
            let rel = paths::under(&folder.rel, &name);
            let shown = found.shown(folder.root, &rel);
            match what {
                What::File { size, mode, times } => found.files.push(Entry { from: paths::under(&folder.path, &name), root: folder.root, rel, size, mode, times }),
                What::Folder { mode, times, real } => {
                    if folder.depth >= DEEPEST {
                        found.failed.push(Failed::new(&shown, too_deep()));
                        continue;
                    }
                    let path = paths::under(&folder.path, &name);
                    found.folders.push(Entry { from: path.clone(), root: folder.root, rel: rel.clone(), size: 0, mode, times });
                    todo.push(Folder { path, root: folder.root, rel, way: Arc::new(Way { real, up: Some(folder.way.clone()) }), depth: folder.depth.saturating_add(1) });
                }
                What::Link => found.links = found.links.saturating_add(1),
                What::Unusable(unusable) => found.failed.push(Failed::name(&shown, unusable)),
                What::No(why) => found.failed.push(Failed::new(&shown, why)),
            }
        }
    }
    Ok(found.ready())
}

struct Folder {
    path: String,
    root: usize,
    rel: String,
    way: Arc<Way>,
    depth: usize,
}

enum What {
    File { size: u64, mode: Option<u32>, times: Option<Times> },
    Folder { mode: Option<u32>, times: Option<Times>, real: String },
    /// 不跟過去的連結。/ A link that is not followed.
    Link,
    Unusable(Unusable),
    No(String),
}

/// 一個資料夾裡的東西；連結（與沒說種類的）再問一次它是什麼，同一個資料夾裡的一起問。/ What is in one folder; links (and what came without a kind) are asked about once more, all of one folder at once.
async fn read(far: &Far, folder: Folder, follow: bool, windows: bool) -> (Folder, Result<Vec<(String, What)>, No>) {
    let listed = match far.list(&folder.path).await {
        Ok(listed) => listed,
        Err(no) => return (folder, Err(no)),
    };
    let (path, way) = (&folder.path, &folder.way);
    let looked: Vec<Result<(String, What), No>> = futures_util::stream::iter(listed)
        .map(|(name, attrs)| async move {
            if !follow && kind(&attrs) == Some(Kind::Link) {
                return Ok((name, What::Link));
            }
            if let Err(unusable) = paths::usable(&name, windows) {
                return Ok((name, What::Unusable(unusable)));
            }
            let full = paths::under(path, &name);
            let known = kind(&attrs).filter(|k| *k != Kind::Link);
            let attrs = if known.is_some() {
                attrs
            } else {
                match far.stat(&full).await {
                    Ok(Some(attrs)) => attrs,
                    Ok(None) => return Ok((name, What::No(ts!("it is not there").into()))),
                    Err(No::Lost) => return Err(No::Lost),
                    Err(no) => return Ok((name, What::No(far_why(&no, true)))),
                }
            };
            let (mode, times) = (attrs.permissions.map(|p| p & 0o7777), Times::there(&attrs));
            let what = match kind(&attrs) {
                Some(Kind::File) | None => What::File { size: attrs.size.unwrap_or(0), mode, times },
                Some(Kind::Folder) if known.is_some() => What::Folder { mode, times, real: paths::under(&way.real, &name) },
                Some(Kind::Folder) => match far.real(&full).await {
                    Ok(real) if way.passes(&real) => What::No(goes_round().into()),
                    Ok(real) => What::Folder { mode, times, real },
                    Err(No::Lost) => return Err(No::Lost),
                    Err(_) => What::Folder { mode, times, real: full },
                },
                Some(_) => What::No(not_a_file().into()),
            };
            Ok((name, what))
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    (folder, looked.into_iter().collect())
}

/// 沒有符合的（或本來就沒有萬用字元）時，看哪個名稱在。/ With no match (or no wildcard at all): which name is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// `telepy scp` 拿到的字：`\` 拿掉的、照原樣的，看哪個在；連結跟過去。/ The words `telepy scp` is given: without the `\` or as they are, whichever is there; links are followed.
    AsTyped,
    /// `\` 拿掉的那個；連結跟過去。/ The one without the `\`; links are followed.
    Followed,
    /// `\` 拿掉的那個；連結本身在就算（刪除、改名：指到不存在的地方的也刪得掉）。/ The one without the `\`; a link itself counts (removing, renaming: one that points nowhere can be removed too).
    Itself,
}

/// 萬用字元展開成裝置上有的；沒有符合的就是那個名稱本身（[`Names`]），那也不在就是空的。
/// A wildcard turned into what the device has; without a match the name itself ([`Names`]), and nothing when that is not there either.
pub async fn unfold(far: &Far, path: &str, names: Names) -> Result<Vec<String>, No> {
    if path.split('/').any(paths::wild) {
        let mut found = vec![if path.starts_with('/') { "/".to_string() } else { String::new() }];
        let mut chosen = false;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let mut next = Vec::new();
            for folder in found {
                if !paths::wild(part) {
                    let one = paths::under(&folder, &paths::literal(part));
                    // 後面接著寫的那一段，不是每個符合的底下都有。/ What is written after a wildcard is not in every match.
                    if !chosen || far.lstat(&one).await.unwrap_or_default().is_some() {
                        next.push(one);
                    }
                    continue;
                }
                let listed = match far.list(if folder.is_empty() { "." } else { &folder }).await {
                    Ok(listed) => listed,
                    Err(No::Lost) => return Err(No::Lost),
                    Err(_) => continue,
                };
                let mut names: Vec<String> = listed.into_iter().map(|(name, _)| name).filter(|name| !name.contains('/') && paths::fits(part, name)).collect();
                names.sort();
                next.extend(names.iter().map(|name| paths::under(&folder, name)));
            }
            chosen |= paths::wild(part);
            found = next;
        }
        if !found.is_empty() {
            return Ok(found);
        }
    }
    let plain = path.split('/').map(paths::literal).collect::<Vec<_>>().join("/");
    for one in [plain.as_str(), path].into_iter().take(if names == Names::AsTyped { 2 } else { 1 }) {
        match if names == Names::Itself { far.lstat(one).await } else { far.stat(one).await } {
            Ok(Some(_)) => return Ok(vec![one.to_string()]),
            Err(No::Lost) => return Err(No::Lost),
            // 進不去的也留著：等一下才說得出「沒有權限」。/ One we may not enter stays: "no permission" can then be said.
            Err(_) => return Ok(vec![one.to_string()]),
            Ok(None) => {}
        }
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn this_computers_folder_is_counted_with_its_links_but_not_round_and_round() {
        let dir = std::env::temp_dir().join(format!("telepy-list-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("top/sub/deep")).unwrap();
        std::fs::write(dir.join("top/a"), "12345").unwrap();
        std::fs::write(dir.join("top/sub/deep/b"), "1").unwrap();
        std::fs::create_dir(dir.join("beside")).unwrap();
        std::fs::write(dir.join("beside/c"), "123").unwrap();
        for (to, link) in [("..", "top/sub/round"), ("../beside", "top/linked"), ("nowhere", "top/dead"), ("a", "top/again")] {
            std::os::unix::fs::symlink(to, dir.join(link)).unwrap();
        }
        let top = dir.join("top").to_string_lossy().into_owned();
        let go_on = AtomicBool::new(false);
        let found = here(std::slice::from_ref(&top), Folders::Followed, &go_on);
        assert_eq!(found.folders.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), ["", "linked", "sub", "sub/deep"]);
        assert_eq!(found.files.iter().map(|f| (f.rel.as_str(), f.size)).collect::<Vec<_>>(), [("a", 5), ("again", 5), ("linked/c", 3), ("sub/deep/b", 1)]);
        let mut failed: Vec<_> = found.failed.iter().map(|f| (f.shown.as_str(), f.why.as_str())).collect();
        failed.sort_unstable();
        assert_eq!((failed, found.links), (vec![("dead", "it is not there"), ("sub/round", "a link back to a folder it is in")], 0));
        // 不跟連結的：只數有幾個，指名的那一個還是跟過去。/ Without the links: only counted, and the one that is named is followed all the same.
        let plain = here(&[dir.join("top/linked").to_string_lossy().into_owned(), top.clone()], Folders::WithoutLinks, &go_on);
        assert_eq!(plain.files.iter().map(|f| (f.root, f.rel.as_str())).collect::<Vec<_>>(), [(0, "c"), (1, "a"), (1, "sub/deep/b")]);
        assert_eq!((plain.failed.len(), plain.links), (0, 4));
        // 好幾個來源：名稱前面帶著來源的。/ Several sources: names carry their source's.
        let two = here(&[top, dir.join("beside/c").to_string_lossy().into_owned(), dir.join("none").to_string_lossy().into_owned()], Folders::No, &go_on);
        assert_eq!((two.files.len(), two.failed.len()), (1, 2), "without -r the folder is refused, the file still counts");
        assert_eq!((two.shown(0, "sub/x"), two.shown(1, "")), ("top/sub/x".to_string(), "c".to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
