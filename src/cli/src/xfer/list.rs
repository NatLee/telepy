//! 有哪些東西要傳：這台電腦的（連線之前就數好）與裝置的。跟著連結走，跟 `scp` 一樣；會繞回自己的連結不跟。
//! What there is to copy: on this computer (counted before connecting) and on the device. Links are followed, as `scp`
//! does; one that leads back into itself is not.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use russh_sftp::protocol::FileAttributes;

use super::far::{kind, Far, Kind, No};
use super::paths::{self, Unusable};

/// 最深幾層，跟 `scp` 一樣。/ How deep at most, as `scp`.
const DEEPEST: usize = 64;
/// 同時讀幾個資料夾。/ How many folders are read at once.
const AT_ONCE: usize = 16;

/// 一個來源。/ One source.
#[derive(Debug, Clone)]
pub struct Root {
    /// 放進資料夾時叫什麼；`None` = 裡面的東西直接放進去（`tree/.`）。/ Its name inside a folder; `None` = what is in it goes straight in (`tree/.`).
    pub name: Option<String>,
    pub folder: bool,
    /// 打的字（萬用字元的是展開後的）。/ As typed (what a wildcard stood for, for those).
    pub typed: String,
}

/// 一個檔案或資料夾。`rel` = 在來源裡的位置，用 `/` 分開；空的 = 來源本身。/ A file or folder. `rel` = where it is inside its source, with `/`; empty = the source itself.
#[derive(Debug, Clone)]
pub struct Entry<P> {
    pub from: P,
    pub root: usize,
    pub rel: String,
    pub size: u64,
    pub mode: Option<u32>,
}

/// 沒傳成的一個，與為什麼。/ One that was not copied, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub shown: String,
    pub why: String,
    /// 名稱解不出來：改用系統的 `scp` 傳得了。/ A name that can't be read as text: the system's `scp` can copy it.
    pub not_text: bool,
}

impl Failed {
    pub fn new(shown: &str, why: impl Into<String>) -> Failed {
        Failed { shown: shown.to_string(), why: why.into(), not_text: false }
    }

    fn name(shown: &str, unusable: Unusable) -> Failed {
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
}

impl<P> Default for Found<P> {
    fn default() -> Self {
        Found { roots: Vec::new(), folders: Vec::new(), files: Vec::new(), failed: Vec::new() }
    }
}

impl<P> Found<P> {
    /// 給人看的名稱：只有一個資料夾就從它裡面算起，不然前面帶著來源的名稱。/ The name people see: from inside the folder when it is the only source, else with the source's name in front.
    pub fn shown(&self, root: usize, rel: &str) -> String {
        shown(&self.roots, root, rel)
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

fn no_folders() -> &'static str {
    ts!("a folder (add -r to copy folders)")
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

/// 這台電腦上的來源。/ The sources on this computer.
pub fn here(froms: &[String], recursive: bool) -> Found<PathBuf> {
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
            found.files.push(Entry { from, root, rel: String::new(), size: meta.len(), mode: mode_of(&meta) });
        } else if !meta.is_dir() {
            found.failed.push(Failed::new(typed, not_a_file()));
        } else if !recursive {
            found.failed.push(Failed::new(typed, no_folders()));
        } else {
            let way = Arc::new(Way { real: real_here(&from), up: None });
            found.folders.push(Entry { from: from.clone(), root, rel: String::new(), size: 0, mode: mode_of(&meta) });
            walk_here(&mut found, root, from, way);
        }
    }
    found.ready()
}

fn walk_here(found: &mut Found<PathBuf>, root: usize, top: PathBuf, way: Arc<Way>) {
    let mut todo = vec![(top, String::new(), way, 1usize)];
    while let Some((folder, rel, way, depth)) = todo.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) => {
                let name = found.shown(root, &rel);
                found.failed.push(Failed::new(&name, here_why(&e, true)));
                continue;
            }
        };
        for entry in entries.flatten() {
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
                found.files.push(Entry { from, root, rel, size: meta.len(), mode: mode_of(&meta) });
            } else if !meta.is_dir() {
                fail(found, not_a_file().into());
            } else if depth >= DEEPEST {
                fail(found, too_deep().into());
            } else {
                let linked = entry.file_type().is_ok_and(|t| t.is_symlink());
                let real = if linked { real_here(&from) } else { Path::new(&way.real).join(name).to_string_lossy().into_owned() };
                if linked && way.passes(&real) {
                    fail(found, goes_round().into());
                    continue;
                }
                found.folders.push(Entry { from: from.clone(), root, rel: rel.clone(), size: 0, mode: mode_of(&meta) });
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
pub async fn there(far: &Far, froms: &[String], recursive: bool, windows: bool) -> Result<Found<String>, No> {
    let mut found: Found<String> = Found::default();
    let mut tops: Vec<(String, FileAttributes)> = Vec::new();
    for typed in froms {
        let path = match far_path(far, typed).await {
            Ok(path) => path,
            Err(why) => {
                found.failed.push(Failed::new(typed, why));
                continue;
            }
        };
        let matches = unfold(far, &path).await?;
        if matches.is_empty() {
            found.failed.push(Failed::new(typed, ts!("it is not there")));
        }
        for path in matches {
            let typed = if paths::wild(typed) { paths::shown_far(&path) } else { typed.clone() };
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
            Some(Kind::Folder) if recursive => {
                let real = far.real(&path).await.unwrap_or_else(|_| path.clone());
                found.folders.push(Entry { from: path.clone(), root, rel: String::new(), size: 0, mode: attrs.permissions.map(|p| p & 0o7777) });
                todo.push(Folder { path, root, rel: String::new(), way: Arc::new(Way { real, up: None }), depth: 1 });
            }
            Some(Kind::Folder) => found.failed.push(Failed::new(&typed, no_folders())),
            Some(Kind::File) | None => found.files.push(Entry { from: path, root, rel: String::new(), size: attrs.size.unwrap_or(0), mode: attrs.permissions.map(|p| p & 0o7777) }),
            Some(_) => found.failed.push(Failed::new(&typed, not_a_file())),
        }
    }
    let mut reading = FuturesUnordered::new();
    loop {
        while reading.len() < AT_ONCE {
            let Some(folder) = todo.pop() else { break };
            reading.push(read(far, folder, windows));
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
                What::File { size, mode } => found.files.push(Entry { from: paths::under(&folder.path, &name), root: folder.root, rel, size, mode }),
                What::Folder { mode, real } => {
                    if folder.depth >= DEEPEST {
                        found.failed.push(Failed::new(&shown, too_deep()));
                        continue;
                    }
                    let path = paths::under(&folder.path, &name);
                    found.folders.push(Entry { from: path.clone(), root: folder.root, rel: rel.clone(), size: 0, mode });
                    todo.push(Folder { path, root: folder.root, rel, way: Arc::new(Way { real, up: Some(folder.way.clone()) }), depth: folder.depth.saturating_add(1) });
                }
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
    File { size: u64, mode: Option<u32> },
    Folder { mode: Option<u32>, real: String },
    Unusable(Unusable),
    No(String),
}

/// 一個資料夾裡的東西；連結（與沒說種類的）再問一次它是什麼，同一個資料夾裡的一起問。/ What is in one folder; links (and what came without a kind) are asked about once more, all of one folder at once.
async fn read(far: &Far, folder: Folder, windows: bool) -> (Folder, Result<Vec<(String, What)>, No>) {
    let listed = match far.list(&folder.path).await {
        Ok(listed) => listed,
        Err(no) => return (folder, Err(no)),
    };
    let (path, way) = (&folder.path, &folder.way);
    let looked: Vec<Result<(String, What), No>> = futures_util::stream::iter(listed)
        .map(|(name, attrs)| async move {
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
            let mode = attrs.permissions.map(|p| p & 0o7777);
            let what = match kind(&attrs) {
                Some(Kind::File) | None => What::File { size: attrs.size.unwrap_or(0), mode },
                Some(Kind::Folder) if known.is_some() => What::Folder { mode, real: paths::under(&way.real, &name) },
                Some(Kind::Folder) => match far.real(&full).await {
                    Ok(real) if way.passes(&real) => What::No(goes_round().into()),
                    Ok(real) => What::Folder { mode, real },
                    Err(No::Lost) => return Err(No::Lost),
                    Err(_) => What::Folder { mode, real: full },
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

/// 萬用字元展開成裝置上有的；沒有符合的（或本來就沒有萬用字元）就是那個名稱本身，前面的 `\` 拿掉或照原樣，看哪個在。
/// A wildcard turned into what the device has; with no match (or no wildcard at all) the name itself, without its `\` or as typed, whichever is there.
async fn unfold(far: &Far, path: &str) -> Result<Vec<String>, No> {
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
    for one in [plain.as_str(), path] {
        match far.stat(one).await {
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
        let found = here(std::slice::from_ref(&top), true);
        assert_eq!(found.folders.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), ["", "linked", "sub", "sub/deep"]);
        assert_eq!(found.files.iter().map(|f| (f.rel.as_str(), f.size)).collect::<Vec<_>>(), [("a", 5), ("again", 5), ("linked/c", 3), ("sub/deep/b", 1)]);
        let mut failed: Vec<_> = found.failed.iter().map(|f| (f.shown.as_str(), f.why.as_str())).collect();
        failed.sort_unstable();
        assert_eq!(failed, [("dead", "it is not there"), ("sub/round", "a link back to a folder it is in")]);
        // 好幾個來源：名稱前面帶著來源的。/ Several sources: names carry their source's.
        let two = here(&[top, dir.join("beside/c").to_string_lossy().into_owned(), dir.join("none").to_string_lossy().into_owned()], false);
        assert_eq!((two.files.len(), two.failed.len()), (1, 2), "without -r the folder is refused, the file still counts");
        assert_eq!((two.shown(0, "sub/x"), two.shown(1, "")), ("top/sub/x".to_string(), "c".to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
