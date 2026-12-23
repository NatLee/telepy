//! 問這個人要哪個語言：第一次 `telepy login` 時問一次，`telepy language` 隨時改。
//! Asking which language someone wants: once at the first `telepy login`, any time with `telepy language`.

use std::io::BufRead;

use anyhow::{bail, Result};
use clap::Args;

use super::{choose, os, Lang, Terminal};
use crate::ui::{self, Mark};
use crate::{creds, pick, prefs};

#[derive(Args, Debug)]
pub struct LanguageArgs {
    /// en, zh-TW, ja, or auto to follow this computer (left out: a menu)
    #[arg(value_parser = Choice::parse, value_name = "LANGUAGE")]
    pub language: Option<Choice>,
}

/// 選了什麼。/ What was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// 跟著這台電腦。/ Follow this computer.
    Auto,
    Is(Lang),
}

impl Choice {
    pub fn parse(value: &str) -> Result<Choice, String> {
        match choose::forced(value) {
            Some(Some(lang)) => Ok(Choice::Is(lang)),
            Some(None) => Ok(Choice::Auto),
            None => Err(ts!("telepy speaks en, zh-TW and ja; auto follows this computer").into()),
        }
    }

    fn code(self) -> &'static str {
        match self {
            Choice::Auto => "auto",
            Choice::Is(lang) => lang.code(),
        }
    }
}

fn of_this_computer() -> Lang {
    os::language(|k| std::env::var(k).ok())
}

/// 選單（純函式）。名字都用自己的字寫，讓人用眼睛看這個終端機顯示不顯示得出來；說怎麼改回來的那兩行只用英文字母，選錯了也讀得懂。
/// The menu (pure). Every name is in its own characters, so the eye can tell whether this terminal shows them; the two
/// lines that say how to get back use plain letters only, so they can be read after a wrong pick as well.
pub fn menu(marked: Lang, mark: &str) -> String {
    let mut out = String::from("Language / 語言 / 言語\n");
    for (n, lang) in (1..).zip(Lang::ALL) {
        let name = if lang == Lang::En { lang.own_name().to_string() } else { format!("{} ({})", lang.own_name(), lang.english_name()) };
        let mark = if lang == marked { format!("   <- {mark}") } else { String::new() };
        out.push_str(&format!("  {n}  {name}{mark}\n"));
    }
    out.push_str("If a line shows boxes or ?, pick 1.\nChange it any time: telepy language\n");
    out
}

/// 打的答案（純函式）：空的 = 標出來的那個；號碼或代號；其他 = 再問一次。/ What was typed (pure): nothing = the marked one; a number or a code; anything else = ask again.
pub fn answer(line: &str, marked: Lang) -> Option<Lang> {
    match line.trim() {
        "" => Some(marked),
        "1" => Some(Lang::En),
        "2" => Some(Lang::ZhTw),
        "3" => Some(Lang::Ja),
        other => Lang::of_tag(other),
    }
}

/// 印出選單、讀答案。輸入結束了（沒有人在打字）= `None`。/ Show the menu and read the answer. The input ended (nobody is typing) = `None`.
fn ask(marked: Lang, mark: &str) -> Result<Option<Lang>> {
    eoutln!("{}", menu(marked, mark));
    let number = Lang::ALL.iter().position(|l| *l == marked).unwrap_or(0).saturating_add(1);
    loop {
        eout!("[1-3, Enter = {number}] ");
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line)? == 0 {
            eoutln!("");
            return Ok(None);
        }
        if let Some(lang) = answer(&line, marked) {
            return Ok(Some(lang));
        }
    }
}

/// 這個環境裡 `TELEPY_LANG` 指定的語言：它排在存下的選擇前面。/ The language `TELEPY_LANG` names in this environment: it goes before the saved choice.
fn forced_here() -> Option<Lang> {
    std::env::var("TELEPY_LANG").ok().as_deref().and_then(choose::forced).flatten()
}

/// 這次執行換過去（終端機顯示得出來才換）、存下選擇，並用那個語言說一聲；存不下來的錯誤也用那個語言說。
/// Switch this run to it (only if the terminal can show it), save the choice, and say so in that language; an error
/// from saving is said in that language too.
fn take(choice: Choice) -> Result<()> {
    let wanted = match choice {
        Choice::Auto => of_this_computer(),
        Choice::Is(lang) => lang,
    };
    if let Some(forced) = forced_here().filter(|forced| *forced != wanted) {
        prefs::set_language(choice.code())?;
        ui::say(Mark::Warn, &tr!("Saved: {}. It shows once TELEPY_LANG is gone: that is set to {} here and goes first.", wanted.own_name(), forced.code()));
        return Ok(());
    }
    if ui::human() && ui::human_err() && Terminal::here().shows(wanted) {
        super::set(wanted);
    }
    prefs::set_language(choice.code())?;
    if super::current() == wanted {
        ui::say(Mark::Ok, ts!("telepy speaks English from now on. To change it: telepy language"));
    } else {
        // 存了，但在這裡看不到：說為什麼，用英文。/ Saved, but not to be seen here: why, in English.
        ui::say(Mark::Ok, &format!("Saved: {}.", wanted.english_name()));
        ui::hint(&format!("It stays in English here: this terminal may not show the characters, or the output is not a terminal. TELEPY_LANG={} shows them anyway.", wanted.code()));
    }
    Ok(())
}

/// `telepy language [en|zh-TW|ja|auto]`。
pub fn command(a: &LanguageArgs) -> Result<i32> {
    if let Some(choice) = a.language {
        take(choice)?;
        return Ok(0);
    }
    let now = forced_here().unwrap_or_else(|| choose::wanted(prefs::language().as_deref(), &of_this_computer));
    if !pick::may_ask(false) {
        outln!("{}", now.code());
        return Ok(0);
    }
    match ask(now, "now")? {
        Some(lang) => take(Choice::Is(lang)).map(|_| 0),
        None => bail!(pick::Cancelled),
    }
}

/// 第一次登入：在別的字之前先問要哪個語言。問過、選過、或這裡不能問，就什麼都不做；存不下來也不擋登入。
/// The first sign-in: which language, before any other text. Already asked or chosen, or nobody to ask: nothing. A
/// choice that cannot be saved does not stop the sign-in.
pub fn at_login() -> Result<()> {
    if prefs::language().is_some() || std::env::var("TELEPY_LANG").is_ok_and(|v| !v.is_empty()) || !pick::may_ask(false) {
        return Ok(());
    }
    let here = of_this_computer();
    let terminal = Terminal::here();
    if !terminal.shows(Lang::ZhTw) && !terminal.shows(Lang::Ja) {
        if here != Lang::En {
            ui::hint(&format!("telepy also speaks {}, but this terminal may not show it, so it stays in English here. In another terminal: telepy language", here.english_name()));
        }
        return Ok(());
    }
    if let Some(lang) = ask(here, "detected")? {
        if let Err(e) = take(Choice::Is(lang)) {
            ui::say(Mark::Warn, &format!("{e:#}"));
        }
        eoutln!("");
    }
    Ok(())
}

/// 設定資料夾是執行的這個人的。`sudo telepy …` 在 macOS 讀的是使用者的設定：那時寫下的檔會是 root 的，之後使用者自己就改不了。
/// The settings folder belongs to whoever runs this. On macOS `sudo telepy …` reads the person's settings: a file written
/// then would be root's, and the person could not change it any more.
fn own_settings() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
        std::fs::metadata(creds::config_dir()).is_ok_and(|dir| dir.uid() == unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    true
}

/// 更新之後第一次說這台電腦的語言：提一次怎麼改，之後不再說。給已經登入的人；新的人登入時會被問。
/// The first time it speaks this computer's language after an update: how to change it, said once. For people already
/// signed in; a new one is asked at the sign-in.
pub fn noted_after_update() {
    if own_settings() && super::current() != Lang::En && prefs::language().is_none() && std::env::var("TELEPY_LANG").map_or(true, |v| v.is_empty()) && creds::load_profile().is_some() && prefs::set_language("auto").is_ok() {
        ui::hint(ts!("telepy now speaks your computer's language. To change it: telepy language"));
    }
}
