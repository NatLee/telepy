//! Tab：游標前的那個字可能是什麼。裝置上的在背後問，這台電腦的也在背後讀；答案回來之前打的字等補好了才用，Ctrl+C 就不等了。
//! 名稱裡有控制字元、或解不成文字的不補：打不出來，印出來也不是它。
//!
//! Tab: what the word before the cursor may become. Names on the device are asked for behind the scenes, and this computer's
//! are read there as well; what is typed before the answer waits until the name is in place, and Ctrl+C calls it off. A name
//! with control characters, or one that is not text, is left out: it can't be typed, and what is printed would not be it.

use super::prompt::{Completed, Looking};
use super::words::{self, Takes, Under, COMMANDS};
use super::{local, Name};
use crate::clean;
use crate::xfer::far::{kind, Far, Kind};
use crate::xfer::list;
use crate::xfer::paths::{self, Place};
use crate::xfer::{Beside, Session};

/// 一個名稱，與它是不是資料夾。/ A name, and whether it is a folder.
type Named = (String, bool);

/// 補的時候要知道的。/ What completing goes by.
struct Wanted {
    under: Under,
    /// 從 `under.at` 到游標現在打的字。/ What is typed from `under.at` to the cursor.
    typed: String,
    /// 游標後面已經有空白：不必再加。/ A blank follows the cursor already: none is added.
    blank: bool,
    /// 資料夾後面接什麼。/ What goes behind a folder.
    slash: char,
    windows: bool,
}

/// 開頭合得上嗎；藏起來的要自己打出那個點，這台電腦是 Windows 時不管大小寫。/ Whether it begins as typed; a hidden one needs its dot typed, and names on a Windows computer match in any case.
fn begins(name: &str, part: &str, any_case: bool) -> bool {
    if name.starts_with('.') && !part.starts_with('.') {
        return false;
    }
    let mut chars = name.chars();
    part.chars().all(|p| chars.next().is_some_and(|c| c == p || (any_case && c.to_lowercase().eq(p.to_lowercase()))))
}

impl Wanted {
    fn here(&self) -> bool {
        matches!(self.under.takes, Takes::Here | Takes::HereFolder)
    }

    fn fits(&self, name: &str) -> bool {
        begins(name, &self.under.part, self.here() && self.windows) && !matches!(name, "." | "..") && !name.contains(['\u{fffd}', '\n', '\t']) && !name.chars().any(clean::dangerous)
    }

    fn folders_only(&self) -> bool {
        matches!(self.under.takes, Takes::ThereFolder | Takes::HereFolder)
    }

    /// 合得上的這些怎麼補。/ What becomes of the names that fit.
    fn completed(&self, mut names: Vec<Named>) -> Completed {
        names.retain(|(name, folder)| self.fits(name) && (*folder || !self.folders_only()));
        names.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let stays = |list: Vec<String>| Completed { at: self.under.at, with: self.typed.clone(), list };
        match names.as_slice() {
            [] => stays(Vec::new()),
            [(name, folder)] => {
                let whole = if *folder { format!("{name}{}", self.slash) } else { name.clone() };
                let end = if *folder || self.blank { "" } else { " " };
                Completed { at: self.under.at, with: format!("{}{end}", self.under.written(&whole, true, self.windows)), list: Vec::new() }
            }
            many => {
                let common = words::common(many.iter().map(|(name, _)| name.as_str()));
                if common.chars().count() > self.under.part.chars().count() {
                    return Completed { at: self.under.at, with: self.under.written(&common, false, self.windows), list: Vec::new() };
                }
                stays(many.iter().map(|(name, folder)| if *folder { format!("{name}{}", self.slash) } else { name.clone() }).collect())
            }
        }
    }
}

/// 馬上就有答案的（指令）。/ One with its answer at hand (a command).
struct Known(Option<Completed>);

impl Looking for Known {
    fn found(&mut self) -> Option<Completed> {
        self.0.take()
    }
}

struct Asking {
    names: Beside<Vec<Named>>,
    wanted: Wanted,
}

impl Looking for Asking {
    fn found(&mut self) -> Option<Completed> {
        Some(self.wanted.completed(self.names.taken()?))
    }
}

/// `before` = 游標前面的整行；`blank` = 游標後面緊接著空白。/ `before` = the whole line up to the cursor; `blank` = a blank comes right after it.
pub fn look(session: &Session, place: &Place, before: &str, blank: bool) -> Option<Box<dyn Looking>> {
    let windows = cfg!(windows);
    let under = words::under(before, windows)?;
    let typed = before.chars().skip(under.at).collect();
    let backslash = windows && matches!(under.takes, Takes::Here | Takes::HereFolder) && !under.folder.text().contains('/');
    let wanted = Wanted { typed, blank, slash: if backslash { '\\' } else { '/' }, windows, under };
    let names = match wanted.under.takes {
        Takes::Mode | Takes::Id => return None,
        Takes::Command => return Some(Box::new(Known(Some(command(&wanted))))),
        Takes::There | Takes::ThereFolder => {
            let (far, folder, part) = (session.far().clone(), place.full(&wanted.under.folder.text()), wanted.under.part.clone());
            session.beside(async move { there(&far, &folder, &part).await })
        }
        Takes::Here | Takes::HereFolder => {
            let folder = local::path(&wanted.under.folder);
            session.beside(async move { tokio::task::spawn_blocking(move || here(&folder)).await.unwrap_or_default() })
        }
    };
    Some(Box::new(Asking { names, wanted }))
}

/// 指令的名稱；不收任何東西的（`pwd`）後面不加空白。/ The commands; one that takes nothing (`pwd`) gets no blank.
fn command(wanted: &Wanted) -> Completed {
    let typed = wanted.under.part.to_ascii_lowercase();
    let names: Vec<&str> = COMMANDS.iter().filter(|c| c.name != Name::Shell).flat_map(|c| std::iter::once(c.word).chain(c.also.iter().copied())).filter(|w| w.starts_with(&typed)).collect();
    // 正式的名稱先算：`m` 不必因為 `mget` 停下來問。/ Their own names come first: `m` need not stop and ask because of `mget`.
    let own: Vec<&str> = names.iter().copied().filter(|w| COMMANDS.iter().any(|c| c.word == *w)).collect();
    let names = if own.is_empty() { names } else { own };
    let done = |with: String, list: Vec<String>| Completed { at: wanted.under.at, with, list };
    match names.as_slice() {
        [] => done(wanted.typed.clone(), Vec::new()),
        [one] => done(format!("{one}{}", if wanted.blank || words::find(one).is_none_or(|c| c.takes.is_empty()) { "" } else { " " }), Vec::new()),
        many => {
            let common = words::common(many.iter().copied());
            if common.len() > typed.len() { done(common, Vec::new()) } else { done(wanted.typed.clone(), many.iter().map(|n| n.to_string()).collect()) }
        }
    }
}

/// 裝置上那個資料夾裡、開頭合得上的；連結要再問它指到的是不是資料夾。進不去就是沒有。
/// What is in that folder on the device and begins as typed; for a link it is asked whether it leads to a folder. One that can't be read has nothing.
async fn there(far: &Far, folder: &str, part: &str) -> Vec<Named> {
    use futures_util::StreamExt;
    let Ok(folder) = list::far_path(far, folder).await else { return Vec::new() };
    let inside = far.list(&folder).await.unwrap_or_default();
    futures_util::stream::iter(inside.into_iter().filter(|(name, _)| begins(name, part, false)))
        .map(|(name, attrs)| {
            let full = paths::under(&folder, &name);
            async move {
                let is = match kind(&attrs) {
                    Some(Kind::Folder) => true,
                    Some(Kind::Link) | None => far.stat(&full).await.is_ok_and(|a| a.is_some_and(|a| kind(&a) == Some(Kind::Folder))),
                    Some(_) => false,
                };
                (name, is)
            }
        })
        .buffered(16)
        .collect()
        .await
}

fn here(folder: &str) -> Vec<Named> {
    let inside = std::fs::read_dir(if folder.is_empty() { "." } else { folder });
    inside.into_iter().flatten().flatten().filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path().is_dir()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(line: &str, windows: bool, slash: char) -> Wanted {
        let under = words::under(line, windows).unwrap();
        Wanted { typed: line.chars().skip(under.at).collect(), blank: false, slash, windows, under }
    }

    /// `line` 按了 Tab 之後變成什麼（`|` = 游標），與列出來的。/ What `line` becomes after Tab, and what is listed.
    fn after(line: &str, windows: bool, slash: char, names: &[&str]) -> (String, String) {
        let wanted = wanted(line, windows, slash);
        let names = names.iter().map(|n| (n.trim_end_matches('/').to_string(), n.ends_with('/'))).collect();
        let done = if wanted.under.takes == Takes::Command { command(&wanted) } else { wanted.completed(names) };
        (format!("{}{}", line.chars().take(done.at).collect::<String>(), done.with), done.list.join(" "))
    }

    #[test]
    fn tab_completes_as_far_as_it_is_sure() {
        let device = ["site/", "sign.txt", "logs/", ".env", "my dir/", "my file.txt", "it's", "bad\x1b[2J", "odd\u{fffd}", "資料/", "資料2.csv"];
        for (line, want, list) in [
            ("get lo", "get logs/", ""),
            ("get si", "get si", "sign.txt site/"),
            ("get sig", "get sign.txt ", ""),
            ("cd si", "cd site/", ""),
            ("cd sig", "cd sig", ""),
            ("cd .e", "cd .e", ""),
            ("get .", "get .env ", ""),
            ("get my", "get my\\ ", ""),
            ("get my\\ f", "get my\\ file.txt ", ""),
            ("cd my", "cd my\\ dir/", ""),
            ("get \"my f", "get \"my file.txt\" ", ""),
            ("cd \"my", "cd \"my dir/\"", ""),
            ("get i", "get it\\'s ", ""),
            ("get b", "get b", ""),
            ("get o", "get o", ""),
            ("get 資", "get 資料", ""),
            ("get 資料", "get 資料", "資料/ 資料2.csv"),
            ("get sub/lo", "get sub/logs/", ""),
            ("get nothing", "get nothing", ""),
            ("g", "get ", ""),
            ("P", "P", "pwd put"),
            ("pw", "pwd", ""),
            ("mg", "mget ", ""),
            ("re", "rename ", ""),
            ("l", "l", "ls ln lls lcd lpwd lmkdir"),
            ("xyz", "xyz", ""),
        ] {
            assert_eq!(after(line, false, '/', &device), (want.into(), list.into()), "{line}");
        }
        assert_eq!(after("get ", false, '/', &device).1, "it's logs/ my dir/ my file.txt sign.txt site/ 資料/ 資料2.csv", "hidden ones only when asked for");
        let mut before_a_blank = wanted("get sig", false, '/');
        before_a_blank.blank = true;
        assert_eq!(before_a_blank.completed(vec![("sign.txt".into(), false)]).with, "sign.txt");
    }

    #[test]
    fn a_windows_computers_own_names_match_in_any_case() {
        let here = ["Music/", "MyDocs/", "my file.txt"];
        for (line, slash, want, list) in [
            ("put mu", '\\', "put Music\\", ""),
            ("put C:\\Users\\mu", '\\', "put C:\\Users\\Music\\", ""),
            ("put C:/Users/mu", '/', "put C:/Users/Music/", ""),
            ("put my", '\\', "put my", "MyDocs\\ my file.txt"),
            ("put my\\", '\\', "put my\\", "Music\\ MyDocs\\ my file.txt"),
            ("put \"my f", '\\', "put \"my file.txt\" ", ""),
            // 裝置上的照樣分大小寫。/ Names on the device keep to their case.
            ("get mu", '/', "get mu", ""),
        ] {
            assert_eq!(after(line, true, slash, &here), (want.into(), list.into()), "{line}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn this_computers_folder_is_read_with_its_links() {
        let dir = std::env::temp_dir().join(format!("telepy-tab-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("file"), "1").unwrap();
        std::os::unix::fs::symlink("sub", dir.join("link")).unwrap();
        let mut found = here(&dir.to_string_lossy());
        found.sort();
        assert_eq!(found, [("file".to_string(), false), ("link".into(), true), ("sub".into(), true)]);
        assert!(here("/nothing/here").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
