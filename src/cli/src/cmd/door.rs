//! 要登入的指令開 API 的地方。沒登入、存著的登入不見了、或過期了：在終端機上當場問要不要登入，登入完原本的指令照跑。
//! 都在指令開始做事之前；開始之後不再問、不重跑。不在終端機上（管線、CI、`--plain` / `--json`、給了 token）就是
//! [`Api::open`] 本身，一個字都不變。
//! Where a command that needs a sign-in opens the API. Not signed in, the stored sign-in gone, or expired: on a
//! terminal it offers to sign in right there, and the command then goes on. All of it before the command starts
//! doing anything; once it has started nothing is asked and nothing is run again. Off a terminal (a pipe, CI,
//! `--plain` / `--json`, a token given) it is [`Api::open`] itself, to the letter.

use super::*;

/// 現在可不可以問：有人在終端機前，這一行沒有要給程式讀的格式，而且設定資料夾是執行的這個人的。最後一項擋的是
/// `sudo telepy …`：在 macOS 上它讀的是使用者的設定，以 root 登入會把登入資料寫成 root 的檔，使用者自己之後反而讀不到。
/// 資料夾還不在（第一次用）就看它上面最近的那一層是誰的。給了 token 的在進來之前就擋掉了（`run_command_inner`）。
/// Whether it may ask now: someone is at the terminal, the line asks for no format a program reads, and the settings
/// folder belongs to whoever runs this. The last one is for `sudo telepy …`: on macOS that reads the person's
/// settings, and a sign-in made as root would store it in files of root's, which the person could not read
/// afterwards. A folder that is not there yet (the first use) goes by the nearest one above it. A run with a token
/// never gets here (`run_command_inner`).
pub(super) fn may_ask() -> bool {
    // 相對路徑走到最上面是空的那一層：就是現在這個資料夾。/ A relative path ends in an empty one at the top: that is the current folder.
    let here = |dir: &'_ std::path::Path| if dir.as_os_str().is_empty() { std::path::PathBuf::from(".") } else { dir.to_path_buf() };
    pick::may_ask(false) && !cli_def::for_a_program(&std::env::args_os().collect::<Vec<_>>()) && creds::config_dir().ancestors().map(here).find(|dir| dir.exists()).is_some_and(|dir| creds::ours(&dir))
}

/// 第一次登入先問語言（[`lang::at_login`]；問過、選過就什麼都不做）。那張選單也是人沒料到的：出現之前按的鍵不算。
/// A first sign-in asks for the language first ([`lang::at_login`]; asked or chosen already, it does nothing). That
/// menu is not expected either: keys pressed before it appeared don't count.
fn language_first() -> Result<()> {
    uninstall_cmd::forget_typed();
    lang::at_login()
}

/// 問的那一句（純函式）。`expired` = 登入著但續期被拒；不然看 `gone`（登入過、存的不見了）與有沒有說是哪一台。不知道
/// 是哪一台就沒有這一句：改問網址（[`address::ask`]）。
/// The question (pure). `expired` = signed in, but the renewal was refused; else by `gone` (signed in once, what was
/// stored is gone) and whether the server is known. With no server known there is no such question: the address is
/// asked for instead ([`address::ask`]).
pub fn question(server: &str, gone: bool, expired: bool) -> String {
    let shown = address::shown(server);
    match (expired, gone) {
        (true, _) => tr!("Your sign-in to {shown} has expired. Sign in again now? [Y/n] "),
        (false, true) => tr!("The stored sign-in for {shown} is gone. Sign in again now? [Y/n] "),
        (false, false) => tr!("Not signed in to {shown}. Sign in now? [Y/n] "),
    }
}

/// 在這裡登入：`server` 不知道就先問網址。回 `false` = 人說不要（或沒有回答）。
///
/// 這些問題是人沒料到的（打的是 `telepy ls`），有的還排在一段等待之後：問題出現之前按的鍵一律不算（`ask_afresh`），
/// 多按的 Enter、在 shell 裡先打好的字，都不能替人答「好」、打開瀏覽器。
/// Sign in here: without a known `server` the address is asked for first. `false` = the person said no (or gave no
/// answer).
///
/// Nobody expects these questions (what was typed is `telepy ls`), and some follow a wait: no key pressed before the
/// question appeared counts (`ask_afresh`), so a stray Enter, or text typed ahead in the shell, can't say "yes" for the
/// person and open a browser.
fn sign_in(server: Option<&str>, gone: bool, expired: bool) -> Result<bool> {
    let (server, meta) = match server {
        Some(server) => {
            if !matches!(uninstall_cmd::ask_afresh(&question(server, gone, expired)).map(|answer| answer.to_ascii_lowercase()).as_deref(), Some("" | "y" | "yes")) {
                return Ok(false);
            }
            // 第一次登入（不是補一個本來有的）：說了「好」之後先問語言，跟 `telepy login` 一樣。
            // A first sign-in (not one made good again): once the answer is yes, the language first, as `telepy login` does.
            if !gone && !expired {
                language_first()?;
            }
            (server.to_string(), None)
        }
        None => {
            // 從沒登入過的電腦：這就是第一次登入，先問語言。/ A computer that never signed in: this is the first sign-in, and the language comes first.
            language_first()?;
            ui::say(ui::Mark::Off, ts!("Not signed in."));
            match address::ask(true) {
                Ok((server, meta)) => (server, Some(meta)),
                // 沒有回答（Ctrl+D）：就是不要。/ No answer (Ctrl+D): that is a no.
                Err(e) if e.is::<pick::Cancelled>() => return Ok(false),
                Err(e) => return Err(e),
            }
        }
    };
    // 要的權限跟不帶 `--scope` 的 `telepy login` 一樣；之後的指令還缺什麼，照它自己的做法再要。
    // The permissions of a `telepy login` without `--scope`; what the command lacks beyond them it asks for as it always did.
    let args = LoginArgs { url: Some(server.clone()), with_token: None, scope: DEFAULT_SCOPE.to_string(), no_browser: false, device: false, no_device: false };
    sign_in_to(server, meta, args, None, None)?;
    eoutln!();
    Ok(true)
}

/// [`Api::open`]（沒給 token 的），在終端機上多一件事：用不了的登入當場補上。/ [`Api::open`] (without a token), with
/// one thing more on a terminal: a sign-in that can't be used is made good right there.
pub(crate) fn open(server: Option<&str>) -> Result<Api> {
    if !may_ask() {
        return Api::open(server, None);
    }
    // 空的 `TELEPY_URL` 就是沒設。/ An empty `TELEPY_URL` is one that isn't set.
    let server = server.map(str::trim).filter(|s| !s.is_empty());
    let api = match Api::open(server, None) {
        Ok(api) => api,
        Err(e) => {
            let Some(none) = e.downcast_ref::<api::NotSignedIn>() else { return Err(e) };
            if !sign_in(none.server.as_deref(), none.gone, false)? {
                return Err(e);
            }
            return Api::open(server, None);
        }
    };
    // 存取權杖到期了：下一個請求本來就會先去換，提前到這裡換，被拒（登入過期、被撤銷）就能在指令開始之前問。換不成的
    // 其他原因（連不上、輪不到）就是那個錯誤，跟第一個請求會遇到的一樣，不必等兩次。
    // The access token is due: the next request would renew it first anyway, and renewing it here means a refusal (the
    // sign-in expired or was revoked) can be asked about before the command starts. Any other failure (unreachable, no
    // turn) is that error, the one the first request would meet, without waiting for it twice.
    if api.renewal_due() {
        if let Err(e) = ui::wait(ts!("Checking the sign-in"), || api.bearer_now()) {
            if e.is::<api::SignInGone>() && sign_in(Some(&api.server), false, true)? {
                return Api::open(server, None);
            }
            return Err(e);
        }
    }
    Ok(api)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_the_server_and_what_happened() {
        assert_eq!(question("https://telepy.example.com", false, false), "Not signed in to telepy.example.com. Sign in now? [Y/n] ");
        assert_eq!(question("https://telepy.example.com", true, false), "The stored sign-in for telepy.example.com is gone. Sign in again now? [Y/n] ");
        assert_eq!(question("http://127.0.0.1:8000", false, true), "Your sign-in to http://127.0.0.1:8000 has expired. Sign in again now? [Y/n] ");
        assert_eq!(question("http://127.0.0.1:8000", true, true), "Your sign-in to http://127.0.0.1:8000 has expired. Sign in again now? [Y/n] ");
    }
}
