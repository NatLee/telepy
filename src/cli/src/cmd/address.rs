//! Telepy 伺服器的網址，沒寫在指令列上時在終端機上問：`telepy login` 用（網址列不出來，只有人知道）。
//! The Telepy server's address, asked for on the terminal when the line didn't give it: `telepy login`'s (it can't be
//! listed; only the person knows it).

use super::*;

/// 人打的或貼的網址整理成伺服器的網址（純函式）：去頭尾空白、沒寫 `https://` 就補、只留到主機與埠（貼上某一頁的
/// 網址也行）。**主機與埠照打的留著**（大小寫、寫出來的 `:443`）：同一段字打在指令列上（`creds::normalize_server`）存下來
/// 的就是這樣，而 ssh 設定檔的檔名、known_hosts、這台伺服器的設定都是照這段文字算的，兩邊不一樣就會變成兩台。不是網址
/// 就回一句話，說該打什麼。
/// What a person typed or pasted as the server's address (pure): trimmed, `https://` when no scheme was written, cut
/// down to the host and port (so a page's address pasted from the browser works). **Host and port stay as typed**
/// (letter case, a written `:443`): that is what the same text stores when given on the line
/// (`creds::normalize_server`), and the managed ssh file's name, known_hosts and this server's settings all go by that
/// text, so two spellings would be two servers. When it is no address, a sentence saying what to type.
pub fn tidy(raw: &str) -> std::result::Result<String, String> {
    let raw = raw.trim();
    let bad = || tr!("\"{raw}\" is not a server address. Type it as in your browser's address bar, for example telepy.example.com");
    // `://` 在第一個 `/`、`?`、`#` 之前才是 scheme：貼上少了 `https://` 的網址，後面的參數裡可能還有一個網址。
    // `://` is the scheme's only before the first `/`, `?` or `#`: an address pasted without its `https://` may hold another address in its parameters.
    let (scheme, rest) = match raw.split_once("://") {
        Some((scheme, rest)) if !scheme.contains(['/', '?', '#']) => (scheme.to_ascii_lowercase(), rest),
        _ => ("https".to_string(), raw),
    };
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err(tr!("A Telepy server's address starts with https:// (or http://), not {}://", scheme));
    }
    // 主機與埠：到第一個 `/`、`?`、`#` 為止，`user:password@` 不要。/ Host and port: up to the first `/`, `?` or `#`, without any `user:password@`.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host_port)| host_port);
    // 存下來的是打的這段字，真的去連的是解析出來的那一台：兩邊會不一樣的寫法都不收（空白與控制字元會被解析的那邊
    // 丟掉，`\` 被當成 `/`，`%2E` 被解開，沒寫數字的埠被當成沒寫）。
    // What is stored is this text, and what is connected to is what it parses to: spellings where the two would differ
    // are refused (whitespace and control characters are dropped by the parser, `\` reads as `/`, `%2E` is decoded, a
    // port without a number counts as none).
    if authority.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '%')) || host_port.ends_with(':') {
        return Err(bad());
    }
    let server = format!("{scheme}://{host_port}");
    // 讀得成網址、有主機、除了主機與埠沒有別的，才算。/ It counts only when it reads as an address with a host and nothing but host and port.
    let url = url::Url::parse(&server).map_err(|_| bad())?;
    if url.host_str().is_none_or(str::is_empty) || url.port() == Some(0) || url.path() != "/" || url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return Err(bad());
    }
    Ok(server)
}

/// 方括號裡的預設值怎麼寫：`https://` 不必唸出來，`http://` 要（那是例外）。/ How the default reads in the brackets:
/// `https://` goes without saying, `http://` does not (it is the exception).
pub fn shown(server: &str) -> &str {
    server.strip_prefix("https://").unwrap_or(server)
}

/// 問的那一行（純函式）：有預設值就放方括號、Enter 就用它；沒有就給個例子。/ The line that asks (pure): the default in
/// brackets, taken by Enter; without one, an example.
pub fn question(default: Option<&str>) -> String {
    match default {
        Some(server) => tr!("Telepy server address [{}]: ", shown(server)),
        None => ts!("Telepy server address (for example telepy.example.com): ").to_string(),
    }
}

/// 預設值：現在登入著的那一台，不然上次登入過的（登出不會忘）。/ The default: the server signed in to now, else the
/// one last signed in to (signing out doesn't forget it).
pub(crate) fn default_server() -> Option<String> {
    creds::load_profile().map(|p| p.server).or_else(prefs::last_server)
}

/// 問到一個真的是 Telepy 的網址為止：打錯、連不上、不是 Telepy，就說為什麼，再問一次。回網址與伺服器的登入設定（登入
/// 本來第一步就要問它，不必再問一次）。沒有回答（Ctrl+D、終端機沒了）= 取消。
/// Ask until the address is a Telepy server's: mistyped, unreachable or not Telepy, it says why and asks again.
/// Returns the address with the server's sign-in settings (signing in asks for those first anyway, so they are not
/// asked for twice). No answer (Ctrl+D, the terminal gone) = cancelled.
pub(crate) fn ask(afresh: bool) -> Result<(String, oauth::Meta)> {
    // 第一次問：先打好的答案照算（`script`、expect）。再問的時候不算：上一個回答不對，那之後按的鍵（等得不耐煩多按的
    // Enter）不能替人選預設的那一台。
    // The first time, an answer typed ahead counts (`script`, expect). Asked again it does not: the last answer was no
    // good, and a key pressed since (an impatient Enter) must not pick the default server for the person.
    // `afresh`：第一次問也不算（別的指令在門口替人問的，人沒料到會有這個問題）。/ `afresh`: not the first time either
    // (asked at another command's door, where nobody expects the question).
    let mut again = afresh;
    loop {
        let default = default_server();
        let question = question(default.as_deref());
        let answer = if again { uninstall_cmd::ask_afresh(&question) } else { uninstall_cmd::ask_as_typed(&question) };
        again = true;
        let Some(answer) = answer else {
            // 游標還停在問題那一行。/ The cursor is still on the question's line.
            eoutln!();
            return Err(pick::Cancelled.into());
        };
        let server = match (answer.is_empty(), default) {
            (true, Some(server)) => server,
            (true, None) => continue,
            (false, _) => match tidy(&answer) {
                Ok(server) => server,
                Err(why) => {
                    ui::say(ui::Mark::Bad, &why);
                    continue;
                }
            },
        };
        match ui::wait(&tr!("Looking for Telepy at {server}"), || oauth::discover(&server)) {
            Ok(meta) => return Ok((server, meta)),
            Err(e) => print_error(&e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_cut_down_to_the_server() {
        let cases: &[(&str, Option<&str>)] = &[
            ("telepy.example.com", Some("https://telepy.example.com")),
            ("  https://t.example/tunnels/3?tab=keys#top \n", Some("https://t.example")),
            ("https://t.example/", Some("https://t.example")),
            ("http://127.0.0.1:8000/", Some("http://127.0.0.1:8000")),
            ("localhost:8000", Some("https://localhost:8000")),
            ("[::1]:8443", Some("https://[::1]:8443")),
            ("user:secret@t.example/login", Some("https://t.example")),
            ("HTTPS://t.example", Some("https://t.example")),
            ("t.example?x=1", Some("https://t.example")),
            ("t.example/login?next=https://other.example/", Some("https://t.example")),
            ("ftp://t.example", None),
            ("two words", None),
            ("https://", None),
            ("t.example:notaport", None),
            ("", None),
            // 存的字與真的連的那一台會不一樣的寫法。/ Spellings where the stored text and the server connected to would differ.
            ("t.example:", None),
            ("https://https://t.example", None),
            ("t.exa\tmple", None),
            ("t%2Eexample", None),
            ("evil.example\\@t.example", None),
            ("t.example:0", None),
            ("t.example:65536", None),
        ];
        for (typed, want) in cases {
            assert_eq!(tidy(typed).ok().as_deref(), *want, "{typed:?}");
        }
        // 主機與埠照打的留著：同一段字打在指令列上存的就是這樣（多了路徑的那種除外，那本來就登入不了）。
        // Host and port stay as typed: it is what the same text stores when given on the line (but for one with a path,
        // which could never sign in).
        for typed in ["Telepy.Example.com", "t.example:443", "http://t.example:80", "通道.example", "https://T.example:8443"] {
            assert_eq!(tidy(typed).unwrap(), creds::normalize_server(typed), "{typed:?}");
        }
        // 說得出是哪裡不對，而且把打的字還給人看。/ It says what is wrong, and shows what was typed.
        assert!(tidy("two words").unwrap_err().contains("\"two words\""));
        assert!(tidy("ftp://t.example").unwrap_err().contains("ftp://"));
    }

    #[test]
    fn the_question_shows_the_default_or_an_example() {
        assert_eq!(question(Some("https://telepy.example.com")), "Telepy server address [telepy.example.com]: ");
        assert_eq!(question(Some("http://127.0.0.1:8000")), "Telepy server address [http://127.0.0.1:8000]: ");
        assert_eq!(question(None), "Telepy server address (for example telepy.example.com): ");
    }
}
