//! 把範例印出來：`<指令> --help` 結尾的 Examples，與 `telepy examples [主題|指令|隨便幾個字]`（終端機上什麼都不給就是選單）。
//! Showing the examples: the Examples at the end of `<command> --help`, and `telepy examples [topic|command|any words]`
//! (on a terminal, nothing at all brings up a menu).

use super::mine::{self, Mine};
use super::*;
use crate::pick::{self, Cell, Row, Words};
use crate::lang::{self, noun};
use crate::{color, complete, ui};
use anyhow::{bail, Result};
use std::fmt::Write as _;

// ---------------------------------------------------------------- --help

/// 每個有範例的子指令說明結尾加上 Examples；要參數卻什麼都沒給的子指令（`telepy forward`）印說明（含範例）而不是只報錯。
/// Adds Examples to the end of every subcommand's help, and makes a subcommand called without its required arguments
/// (`telepy forward`) print that help (examples included) instead of only an error.
pub fn attach(cmd: clap::Command, width: usize) -> clap::Command {
    let root = cmd.clone();
    attach_at(cmd, &root, &[], width)
}

fn attach_at(mut cmd: clap::Command, root: &clap::Command, path: &[String], width: usize) -> clap::Command {
    let names: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in names {
        let mut sub_path = path.to_vec();
        sub_path.push(name.clone());
        cmd = cmd.mut_subcommand(&name, |sub| {
            let sub = attach_at(sub, root, &sub_path, width);
            let needs_input = sub.is_subcommand_required_set() || sub.get_arguments().any(|a| a.is_required_set() && a.is_positional());
            let found = examples_under(root, &sub_path);
            let sub = if needs_input { sub.arg_required_else_help(true) } else { sub };
            if found.is_empty() {
                sub
            } else {
                // 範例寫進說明的模板、不用 `after_help`：clap 會把 after_help 照寬度折行，折過的指令複製下來就斷成兩條了；
                // 模板裡的字它原樣印（太長的那一行交給終端機自己折，複製得到整行）。
                // The examples go into the help template, not `after_help`: clap wraps after_help to the width, and a
                // wrapped command copies as two broken ones; template text is printed as it is (a line that is too long
                // is folded by the terminal itself, and still copies whole).
                sub.help_template(format!("{HELP_TEMPLATE}\n\n{}", help_text(&found, &sub_path, width)))
            }
        });
    }
    cmd
}

/// clap 預設的說明模板，少了結尾的 `{after-help}`（範例接在後面）。/ clap's default help template without its closing `{after-help}` (the examples follow).
const HELP_TEMPLATE: &str = "{before-help}{about-with-newline}\n{usage-heading} {usage}\n\n{all-args}";

fn help_text(found: &[&Example], path: &[String], width: usize) -> String {
    let header = color::styles().get_header().to_owned();
    let dim = color::DIM;
    let mut s = String::new();
    let _ = writeln!(s, "{}{}{}", header.render(), ts!("Examples:"), header.render_reset());
    for (i, ex) in found.iter().enumerate() {
        if i > 0 {
            s.push('\n');
        }
        let _ = writeln!(s, "  {}# {}{}", dim.render(), lang::get(ex.title), dim.render_reset());
        for line in ex.lines {
            let _ = writeln!(s, "  {}${} {line}", dim.render(), dim.render_reset());
        }
    }
    // 這個指令的全部範例，與第一個範例所屬的主題（同名就只寫一次）。/ All of this command's, and the first one's topic.
    let here = path.join(" ");
    let topic = found.first().map(|ex| ex.topic).unwrap_or("everyday");
    // 兩個放不下一行（窄的終端機）就各佔一行。/ When the two don't fit one line (a narrow terminal), one line each.
    let label = ts!("More:");
    let more = if topic == here {
        format!("telepy examples {here}")
    } else if crate::table::width(label).saturating_add(" telepy examples  · telepy examples ".len()).saturating_add(here.len()).saturating_add(topic.len()) > width {
        format!("telepy examples {here}\n{} telepy examples {topic}", " ".repeat(crate::table::width(label)))
    } else {
        format!("telepy examples {here} · telepy examples {topic}")
    };
    let _ = write!(s, "\n{}{label} {more}{}", dim.render(), dim.render_reset());
    s
}

// ---------------------------------------------------------------- telepy examples

/// 全文搜尋最多印幾個。/ The most a search prints.
const FOUND_MAX: usize = 8;

/// `telepy examples [主題|指令|隨便幾個字]`。/ `telepy examples [topic|command|any words]`.
pub fn run(query: &[String], output: bool, root: &clap::Command) -> Result<i32> {
    let q: Vec<String> = query.iter().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
    // 給人看：佔位字換成自己的、指令上色、說要什麼。給腳本的格式一直是 catalogue 的原文。
    // For people: placeholders filled in, commands coloured, what each needs. The script format stays the catalogue's own text.
    let own = ui::human().then(|| Mine::of(&complete::known()));
    let show = |heading: &str, intro: &str, found: &[&Example], output: bool| out!("{}", render(heading, intro, found, width(), output, own.as_ref()));
    if q.is_empty() {
        match own.as_ref().filter(|_| pick::may_ask(false)) {
            Some(own) => {
                let ex = choose(own)?;
                show(topic_of(ex), "", &[ex], true);
            }
            None => out!("{}", list_topics()),
        }
        return Ok(0);
    }
    if q.len() == 1 {
        if let Some(topic) = TOPICS.iter().find(|t| q.first().is_some_and(|w| t.id == *w || t.title.to_lowercase() == *w || lang::get(t.title).to_lowercase() == *w)) {
            let found: Vec<&Example> = EXAMPLES.iter().filter(|e| e.topic == topic.id).collect();
            show(lang::get(topic.title), lang::get(topic.intro), &found, output);
            return Ok(0);
        }
    }
    // 指令（`lan`、`lan wake`、別名也行）。/ A command (`lan`, `lan wake`, aliases too).
    let mut cur = root;
    let mut path = Vec::new();
    for w in &q {
        match cur.find_subcommand(w) {
            Some(sub) => {
                path.push(sub.get_name().to_string());
                cur = sub;
            }
            None => break,
        }
    }
    if path.len() == q.len() {
        let found = examples_under(root, &path);
        if found.is_empty() {
            let command = path.join(" ");
            bail!(tr!("No examples for `telepy {command}` yet; try `telepy {command} --help`."));
        }
        show(&format!("telepy {}", path.join(" ")), "", &found, output);
        return Ok(0);
    }
    let said = crate::clean::line(&q.join(" ")).into_owned();
    let found = search(&q);
    if !found.is_empty() {
        let first: Vec<&Example> = found.iter().take(FOUND_MAX).copied().collect();
        show(&tr!("Examples for \"{said}\""), "", &first, output);
        if let Some(more) = found.len().checked_sub(FOUND_MAX).filter(|n| *n > 0) {
            out!("\n{}\n", color::out(color::DIM, &tr!("{more} more match; another word narrows it down.")));
        }
        return Ok(0);
    }
    let topics: Vec<&str> = TOPICS.iter().map(|t| t.id).collect();
    bail!(tr!("No example has '{said}' in it, and it is neither a topic ({}) nor a command.", topics.join(", ")))
}

fn topic_of(ex: &Example) -> &'static str {
    TOPICS.iter().find(|t| t.id == ex.topic).map_or("", |t| lang::get(t.title))
}

/// 從全部的範例裡選一個：打字就搜尋標題、指令、說明與主題。/ Pick one of all the examples; typing searches titles, commands, notes and topics.
fn choose(own: &Mine) -> Result<&'static Example> {
    let row = |ex: &Example| Row {
        name: lang::get(ex.title).to_string(),
        cells: vec![Cell { text: ex.lines.first().map(|l| own.fill(l)).unwrap_or_default(), style: color::DIM, right: false }],
        words: ex.lines.iter().chain([&ex.title, &ex.note, &lang::get(ex.note), &topic_of(ex)]).map(|t| t.to_string()).collect(),
        enabled: true,
    };
    let words = Words { title: ts!("What do you want to do?").into(), hint: ts!("type a word: port, copy, vpn…"), enter: ts!("show it"), noun: noun::EXAMPLE, none_enabled: "" };
    let at = pick::pick(words, EXAMPLES.iter().map(row).collect())?;
    EXAMPLES.get(at).ok_or_else(|| pick::Cancelled.into())
}

/// 一般的登入沒有的（標題旁的小標籤）：要先弄好什麼。/ What an ordinary sign-in doesn't bring, the tag beside a title: what has to be set up first.
fn tag(need: &str) -> Option<&str> {
    match need {
        "ssh-key" => Some(ts!("SSH key")),
        "tunnels:manage" | "tunnels:join" | "network:scan" | "browser:use" | "proxy:use" => Some(need),
        _ => None,
    }
}

/// 標籤各是什麼、怎麼有：整份只在結尾說一次。/ What the tags are and how to get them, said once at the end.
fn legend(found: &[&Example]) -> Vec<String> {
    let mut needs: Vec<&str> = found.iter().flat_map(|ex| ex.needs).copied().filter(|n| tag(n).is_some()).collect();
    needs.sort_unstable();
    needs.dedup();
    let (tick, own): (Vec<&str>, Vec<&str>) = needs.into_iter().partition(|n| !matches!(*n, "ssh-key" | "tunnels:manage"));
    let mut said = Vec::new();
    if own.contains(&"ssh-key") {
        said.push(ts!("SSH key: yours has to be in Telepy (telepy keys add).").to_string());
    }
    if own.contains(&"tunnels:manage") {
        said.push(ts!("tunnels:manage: needs an API token with that scope.").to_string());
    }
    if !tick.is_empty() {
        let scopes = tick.join(", ");
        said.push(if tick.len() == 1 { tr!("{scopes}: tick it when you sign in (telepy login).") } else { tr!("{scopes}: tick them when you sign in (telepy login).") });
    }
    said
}

/// 結尾的一句：名字是自己的，還是要自己換。/ The closing line: the names are the person's own, or theirs to fill in.
fn closing(own: &Mine, found: &[&Example]) -> Option<&'static str> {
    let lines = || found.iter().flat_map(|ex| ex.lines);
    let left = lines().any(|l| mine::unfilled(&own.fill(l)));
    let filled = lines().any(|l| own.fill(l) != *l);
    match (filled, left) {
        (true, true) => Some(ts!("The names are your own; replace what is still in <…>.")),
        (true, false) => Some(ts!("The names are your own: change them to the ones you mean.")),
        (false, true) => Some(ts!("Replace what is in <…>. Once `telepy ls` has run, your own devices are filled in here.")),
        (false, false) => None,
    }
}

fn list_topics() -> String {
    let width = TOPICS.iter().map(|t| t.id.len()).max().unwrap_or(0);
    let mut s = String::new();
    let _ = writeln!(s, "{}", color::out(color::BOLD, ts!("Examples by topic")));
    for t in TOPICS {
        let n = EXAMPLES.iter().filter(|e| e.topic == t.id).count();
        let _ = writeln!(s, "  {:width$}  {} {}", t.id, lang::get(t.title), color::out(color::DIM, &format!("({n})")));
    }
    let _ = writeln!(s, "\n{}", color::out(color::DIM, ts!("telepy examples <topic>, or by command: telepy examples lan wake")));
    s
}

/// 說明折到幾格（跟其他給人看的句子一樣：留最後一格、最多 100 格）；不是終端機就不折。
/// How wide the notes wrap (like every other sentence for people: the last column free, 100 at most); no terminal = no wrapping.
fn width() -> Option<usize> {
    crate::tapi::columns(crate::tapi::Out::Stdout).map(crate::ui::fit_prose)
}

/// 一組範例：標題、開頭一句、每個範例的標題、說明（照 `cols` 折行、縮排）、指令（不折，複製得到整行）。
/// A set of examples: heading, intro, then each example's title, note (wrapped to `cols`, indented) and commands
/// (never wrapped, so they copy whole).
/// `output` = 每個範例底下再印它的範例輸出（縮排，照終端機上的顏色；沒顏色時去掉顏色碼。多行指令的範例輸出裡自己帶
/// `$ ` 行，就不重複印指令）。
/// `output` = each example's sample output under it (indented, in the terminal's colours, which are stripped when
/// colour is off; a several-command example's output carries its own `$ ` lines, so the commands aren't printed twice).
/// `own` = 給人看：佔位字換成自己的、指令上色、標題旁標出要先弄好什麼。/ `own` = for people: placeholders filled with their own names, commands coloured, what has to be set up first as a tag beside the title.
pub fn render(heading: &str, intro: &str, found: &[&Example], cols: Option<usize>, output: bool, own: Option<&Mine>) -> String {
    let wrapped = |text: &str, indent: usize| -> Vec<String> {
        match cols {
            Some(c) => crate::ui::wrap(text, c.saturating_sub(indent).max(20)),
            None => vec![text.to_string()],
        }
    };
    let command = |line: &str| own.map_or_else(|| line.to_string(), |own| mine::painted(&own.fill(line)));
    let mut s = String::new();
    let _ = writeln!(s, "{}", color::out(color::BOLD, heading));
    if !intro.is_empty() {
        for l in wrapped(intro, 0) {
            let _ = writeln!(s, "{l}");
        }
    }
    for ex in found {
        let _ = writeln!(s);
        let tags: String = ex.needs.iter().filter(|_| own.is_some()).filter_map(|n| tag(n)).map(|t| format!(" · {t}")).collect();
        let _ = writeln!(s, "  {}{}", color::out(color::BOLD, lang::get(ex.title)), color::out(color::DIM, &tags));
        for l in wrapped(lang::get(ex.note), 2) {
            let _ = writeln!(s, "  {}", color::out(color::DIM, &l));
        }
        let transcript = output && ex.output.iter().any(|l| l.starts_with("$ "));
        if !transcript {
            for line in ex.lines {
                let _ = writeln!(s, "  {} {}", color::out(color::DIM, "$"), command(line));
            }
        }
        if output {
            for l in ex.output {
                match l.strip_prefix("$ ") {
                    Some(cmd) => {
                        let _ = writeln!(s, "  {} {cmd}", color::out(color::DIM, "$"));
                    }
                    None => {
                        let line = if color::enabled(color::Stream::Out) { l.to_string() } else { crate::tapi::strip_ansi(l) };
                        let _ = if line.is_empty() { writeln!(s) } else { writeln!(s, "  {}", line.trim_end()) };
                    }
                }
            }
            // 沒有可以貼的輸出：在輸出的位置說一次執行會看到什麼。/ Nothing to paste: say what a run shows, where the output would be.
            if ex.output.is_empty() {
                if let Some(text) = quiet_text(ex.quiet) {
                    for l in wrapped(lang::get(text), 2) {
                        let _ = writeln!(s, "  {}", color::out(color::DIM, &l));
                    }
                }
            }
        }
    }
    if let Some(own) = own {
        let mut said = legend(found);
        said.extend(closing(own, found).map(String::from));
        if output && found.iter().any(|ex| !ex.output.is_empty()) {
            said.push(ts!("The output is from a sample run; yours has your own names in it.").into());
        }
        if !said.is_empty() {
            let _ = writeln!(s);
        }
        for l in said.iter().flat_map(|text| wrapped(text, 0)) {
            let _ = writeln!(s, "{}", color::out(color::DIM, &l));
        }
    }
    s
}
