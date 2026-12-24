//! 這台電腦上的路徑：`~` 與萬用字元由這裡展開（沒有 shell 幫忙）。規則跟裝置那一側的同一套（[`paths::fits`]）。
//! Paths on this computer: `~` and wildcards are worked out here (no shell does it for us), by the same rules as the device's ([`paths::fits`]).

use super::words::Word;
use crate::creds;
use crate::xfer::paths;

fn slash(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// 開頭的 `~` 換成家目錄。/ A `~` at the beginning becomes the home folder.
fn at_home(word: &Word) -> Vec<(char, bool)> {
    match word.chars() {
        [('~', false), rest @ ..] if rest.first().is_none_or(|(c, _)| slash(*c)) => {
            creds::home_dir().to_string_lossy().chars().map(|c| (c, true)).chain(rest.iter().copied()).collect()
        }
        chars => chars.to_vec(),
    }
}

/// 真的叫 `~` 的寫成 `./~`：說出來、照著再打一次，都不會變成家目錄。/ What is really called `~` is written `./~`: shown, or typed again, it never turns into the home folder.
fn named(path: String) -> String {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(slash) => format!("./{path}"),
        _ => path,
    }
}

/// 一個路徑，萬用字元不算。/ One path; wildcards mean nothing.
pub fn path(word: &Word) -> String {
    named(at_home(word).into_iter().map(|(c, _)| c).collect())
}

/// 萬用字元合得上的，照名稱排；沒有合得上的（或沒有萬用字元）就是打的那一個。/ What the wildcards match, by name; with no match (or no wildcard) the one that was typed.
pub fn unfold(word: &Word) -> Vec<String> {
    let mut found = vec![String::new()];
    let mut chosen = false;
    // 一段一段走：`/` 照原樣留著，兩個 `/` 之間的自己是一個樣式。/ Part by part: a `/` stays as it is, what is between two of them is a pattern of its own.
    let chars = at_home(word);
    for part in chars.chunk_by(|a, b| slash(a.0) == slash(b.0)) {
        let text: String = part.iter().map(|(c, _)| *c).collect();
        let pattern: String = part.iter().flat_map(|(c, literally)| (*c == '\\' || (*literally && matches!(c, '*' | '?' | '[' | ']'))).then_some('\\').into_iter().chain([*c])).collect();
        if slash(part.first().map_or('/', |(c, _)| *c)) || !paths::wild(&pattern) {
            found.iter_mut().for_each(|f| f.push_str(&text));
            continue;
        }
        chosen = true;
        found = found.iter().flat_map(|folder| {
            let inside = std::fs::read_dir(if folder.is_empty() { "." } else { folder }).into_iter().flatten().flatten();
            let mut names: Vec<String> = inside.filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| paths::fits(&pattern, name)).collect();
            names.sort();
            names.into_iter().map(move |name| format!("{folder}{name}"))
        }).collect();
    }
    if chosen {
        // 萬用字元後面接著寫的那一段，不是每個符合的底下都有。/ What is written after a wildcard is not in every match.
        found.retain(|f| std::fs::symlink_metadata(f).is_ok());
    }
    if found.is_empty() { vec![path(word)] } else { found.into_iter().map(named).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::words::parse;

    #[test]
    fn wildcards_find_what_is_on_this_computer() {
        let dir = std::env::temp_dir().join(format!("telepy-local-{:016x}", rand::random::<u64>()));
        for folder in ["a1/sub", "a2", "b[1]"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in ["a1/x.css", "a1/y.css", "a1/.hidden.css", "a1/z.js", "a2/x.css", "b[1]/x.css"] {
            std::fs::write(dir.join(file), "1").unwrap();
        }
        let word = |typed: &str| parse(&format!("put '{}'/{typed}", dir.display()), cfg!(windows)).unwrap().unwrap().paths[0].clone();
        let seen = |typed: &str| unfold(&word(typed)).into_iter().map(|p| p.strip_prefix(&format!("{}/", dir.display())).unwrap().to_string()).collect::<Vec<_>>();
        for (typed, want) in [
            ("a1/*.css", vec!["a1/x.css", "a1/y.css"]),
            ("a*/x.css", vec!["a1/x.css", "a2/x.css"]),
            ("a?/sub", vec!["a1/sub"]),
            ("a1/.*", vec!["a1/.hidden.css"]),
            ("nothing*", vec!["nothing*"]),
            ("'a1/*.css'", vec!["a1/*.css"]),
            ("b[1]/x.css", vec!["b[1]/x.css"]),
            ("a1//x.css", vec!["a1//x.css"]),
        ] {
            assert_eq!(seen(typed), want, "{typed}");
        }
        let home = parse("lcd ~/x", false).unwrap().unwrap().paths[0].clone();
        assert_eq!(path(&home), format!("{}/x", creds::home_dir().display()));
        for (typed, want) in [("'~'", "./~"), ("'~/x'", "./~/x"), ("~x", "~x"), ("'~x'", "~x"), ("./~", "./~")] {
            let word = parse(&format!("lcd {typed}"), false).unwrap().unwrap().paths[0].clone();
            assert_eq!((path(&word), unfold(&word)), (want.to_string(), vec![want.to_string()]), "{typed}");
        }
        assert_eq!([named("~".into()), named("~/a.css".into())], ["./~", "./~/a.css"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
