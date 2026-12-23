//! 一個範例的一頁（`telepy examples` 選了之後看到的），純函式：這類指令走哪條路、指令的每一段是什麼、執行起來的
//! 樣子。跟網頁的範例卡片同一份內容（[`super::explain`]）。上下捲、左右換範例由 [`super::browse`] 管。
//!
//! One example as a page (what `telepy examples` shows after a pick), pure: the path such commands take, what each part
//! of the command is, what a run looks like. The same content as the web's example card ([`super::explain`]).
//! Scrolling and going to the next example is [`super::browse`]'s.

use anstyle::Style;

use super::explain::{self, Link, Node, Path, Piece};
use super::mine::Mine;
use super::{quiet_text, Example, EXAMPLES, TOPICS};
use crate::pick::{self, Frame, Look};
use crate::{color, lang, table, ui};

/// 畫線用的字；舊的 Windows 主控台只有 ASCII 保險。/ The characters lines are drawn with; an old Windows console is only safe with ASCII.
struct Glyphs {
    line: &'static str,
    tunnel: &'static str,
    to: &'static str,
    from: &'static str,
    down: &'static str,
    up: &'static str,
    bar: &'static str,
    then: &'static str,
}

const GLYPHS: Glyphs = if cfg!(windows) {
    Glyphs { line: "-", tunnel: "=", to: ">", from: "<", down: "v", up: "^", bar: "|", then: ">" }
} else {
    Glyphs { line: "─", tunnel: "═", to: "▶", from: "◀", down: "▼", up: "▲", bar: "│", then: "›" }
};

/// 逐段說明裡，指令那一段最多留這麼寬。/ How wide a part of the command may be in its legend.
const PART_MAX: usize = 28;

/// 這個範例在它的主題裡是第幾個、共幾個（從 1 算）。/ Which one of its topic this example is, and of how many (from 1).
pub(super) fn place(ex: &Example) -> (usize, usize) {
    let mut same = EXAMPLES.iter().filter(|e| e.topic == ex.topic);
    let nth = same.clone().position(|e| e.id == ex.id).map_or(1, |at| at.saturating_add(1));
    (nth, same.by_ref().count())
}

fn on(look: Look, style: Style, text: &str) -> String {
    color::paint(look.paint != crate::mascot::Paint::Mono, style, text)
}

/// 一站寫在上面那一行的字（名字，後面是埠）與下面那一行的字（它做什麼；沒有的話，先開始連的那一方說一聲）。
/// A stop's upper line (its name, then its port) and lower line (what it does; failing that, the one that connects first says so).
fn stop(node: &Node) -> (String, String, String) {
    let port = node.port.clone().unwrap_or_default();
    let under = match (&node.sub, node.starts) {
        (Some(sub), _) => sub.get().to_string(),
        (None, true) => explain::data().words.starts.get().to_string(),
        (None, false) => String::new(),
    };
    (node.title.get().to_string(), port, under)
}

/// 兩站之間橫著畫的那一段：`── HTTPS ──▶`，往回的是 `◀── … ──`，通道用雙線。
/// The stretch between two stops, drawn across: `── HTTPS ──▶`, `◀── … ──` when it goes back, a double line for the tunnel.
fn across(link: &Link) -> String {
    let l = if link.tunnel { GLYPHS.tunnel } else { GLYPHS.line };
    let body = match &link.label {
        Some(label) => format!("{l}{l} {} {l}{l}", label.get()),
        None => l.repeat(4),
    };
    if link.back { format!("{}{body}", GLYPHS.from) } else { format!("{body}{}", GLYPHS.to) }
}

/// 一條路畫成幾行：放得下就橫著（上面是每一站與中間那幾段，下面是每一站做什麼），放不下就一站一行往下。
/// A path as lines: across when it fits (the stops and the stretches between them, and under each stop what it does),
/// otherwise a stop a line, downwards.
pub(super) fn route(path: &Path, room: usize, look: Look) -> Vec<String> {
    let accent = pick::accent(look.paint, look.basic);
    let stops: Vec<(String, String, String)> = path.nodes.iter().map(stop).collect();
    let upper = |(title, port, _): &(String, String, String)| if port.is_empty() { table::width(title) } else { table::width(title).saturating_add(1).saturating_add(table::width(port)) };
    let cells: Vec<usize> = stops.iter().map(|s| upper(s).max(table::width(&s.2))).collect();
    let links: Vec<String> = path.links.iter().map(across).collect();
    let wide = cells.iter().sum::<usize>().saturating_add(links.iter().map(|l| table::width(l).saturating_add(2)).sum::<usize>());
    let name = |(title, port, _): &(String, String, String)| if port.is_empty() { on(look, color::BOLD, title) } else { format!("{} {}", on(look, color::BOLD, title), on(look, color::DIM, port)) };
    let line_style = |link: Option<&Link>| if link.is_some_and(|l| l.tunnel) { accent } else { color::DIM };
    if wide <= room {
        let (mut top, mut under) = (String::new(), String::new());
        for (i, (s, cell)) in stops.iter().zip(&cells).enumerate() {
            top.push_str(&name(s));
            under.push_str(&on(look, color::DIM, &s.2));
            if let Some(link) = links.get(i) {
                top.push_str(&" ".repeat(cell.saturating_sub(upper(s)).saturating_add(1)));
                top.push_str(&on(look, line_style(path.links.get(i)), link));
                top.push(' ');
                under.push_str(&" ".repeat(cell.saturating_sub(table::width(&s.2)).saturating_add(table::width(link)).saturating_add(2)));
            }
        }
        return if stops.iter().all(|s| s.2.is_empty()) { vec![top] } else { vec![top, under] };
    }
    let mut out = Vec::new();
    for (i, s) in stops.iter().enumerate() {
        let said = if s.2.is_empty() { name(s) } else { format!("{}  {}", name(s), on(look, color::DIM, &s.2)) };
        // 沒上色的寬度量得出來才切；上了色的那一行交給呼叫的人切（[`fit`]）。/ Cut by [`fit`], which knows about colour.
        out.push(said);
        if let Some(link) = path.links.get(i) {
            let style = line_style(Some(link));
            let label = link.label.as_ref().map(|l| format!(" {}", l.get())).unwrap_or_default();
            let (bar, tip) = (format!("  {}{label}", GLYPHS.bar), format!("  {}", if link.back { GLYPHS.up } else { GLYPHS.down }));
            let (first, second) = if link.back { (tip, bar) } else { (bar, tip) };
            out.push(on(look, style, &first));
            out.push(on(look, style, &second));
        }
    }
    out
}

/// 指令的一行，每一段一個顏色；底下每一段一行：那一段、它是什麼。資料裡沒有這一行（跟不上）就照原樣印。
/// A command line with each part in a colour of its own, and under it a line per part: the part, and what it is. A line
/// the data does not know (it is behind) is printed as it is.
fn explained(pieces: Option<&[Piece]>, line: &str, own: &Mine, room: usize, look: Look) -> Vec<String> {
    let dollar = on(look, color::DIM, "$");
    let Some(pieces) = pieces else {
        return vec![format!("{dollar} {}", on(look, color::CODE, &own.fill(line)))];
    };
    let mut command = String::new();
    let mut parts: Vec<(String, Style, &str)> = Vec::new();
    for piece in pieces {
        if piece.space {
            command.push(' ');
        }
        let text = own.fill(&piece.text);
        match &piece.label {
            Some(label) => {
                let style = color::prefix(parts.len());
                command.push_str(&on(look, style, &text));
                parts.push((text, style, label.get()));
            }
            None => command.push_str(&text),
        }
    }
    let mut out = vec![format!("{dollar} {command}")];
    let part = parts.iter().map(|(text, ..)| table::width(text)).max().unwrap_or(0).min(PART_MAX).min(room / 2);
    let lead = part.saturating_add(4);
    for (text, style, label) in &parts {
        let said = ui::wrap(label, room.saturating_sub(lead).max(12));
        let mut said = said.iter();
        let first = said.next().map(String::as_str).unwrap_or_default();
        out.push(format!("  {}  {first}", on(look, *style, &table::pad(&ui::clip(text, part), part))));
        out.extend(said.map(|more| format!("{}{more}", " ".repeat(lead))));
    }
    out
}

/// 一行不比 `room` 寬：太長就切掉、補上 `…`，顏色留著（顏色碼不佔格子）。指令也切：整行在按 Enter 印出來的那一份裡。
/// A line no wider than `room`: cut when it is longer, with `…` at the end and its colours kept (colour codes take no
/// cells). Commands are cut too: the whole line is in what Enter prints.
fn fit(line: String, room: usize) -> String {
    if table::width(&crate::tapi::strip_ansi(&line)) <= room {
        return line;
    }
    let keep = room.saturating_sub(1);
    let (mut out, mut used, mut coloured) = (String::new(), 0usize, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // 一個顏色碼：到第一個字母為止。/ One colour code: up to its first letter.
            coloured = true;
            out.push(c);
            for e in chars.by_ref() {
                out.push(e);
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let wide = table::width(c.encode_utf8(&mut [0; 4]));
        if used.saturating_add(wide) > keep {
            break;
        }
        used = used.saturating_add(wide);
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    if coloured {
        out.push_str("\u{1b}[0m");
    }
    out
}

/// 這一頁會捲動的部分，一行不比 `room` 寬。/ The part of the page that scrolls, no line wider than `room`.
pub(super) fn body(ex: &Example, own: &Mine, room: usize, look: Look) -> Vec<String> {
    let colour = look.paint != crate::mascot::Paint::Mono;
    let prose = |text: &str| ui::wrap(text, room.max(12));
    let mut out: Vec<String> = Vec::new();
    let known = explain::data();
    if let Some((path, what)) = known.path_of(ex) {
        out.extend(route(path, room, look));
        out.extend(prose(what.get()).iter().map(|l| on(look, color::DIM, l)));
        out.push(String::new());
    }
    for (i, line) in ex.lines.iter().enumerate() {
        out.extend(explained(known.pieces_of(ex, i), line, own, room, look));
    }
    let note = lang::get(ex.note);
    if !note.is_empty() {
        out.push(String::new());
        out.extend(prose(note));
    }
    let needs: Vec<&str> = ex.needs.iter().filter_map(|n| super::render::tag(n)).collect();
    if !needs.is_empty() {
        out.extend(prose(&tr!("Needs: {}", needs.join(ts!(", ")))).iter().map(|l| on(look, color::DIM, l)));
    }
    out.push(String::new());
    out.push(on(look, color::BOLD, ts!("What a run shows")));
    if ex.output.is_empty() {
        let quiet = quiet_text(ex.quiet).map(lang::get).unwrap_or_default();
        out.extend(prose(quiet).iter().map(|l| on(look, color::DIM, l)));
    }
    for l in ex.output {
        out.push(match l.strip_prefix("$ ") {
            Some(cmd) => format!("{} {cmd}", on(look, color::DIM, "$")),
            None if colour => l.trim_end().to_string(),
            None => crate::tapi::strip_ansi(l).trim_end().to_string(),
        });
    }
    // 輸出是一次真的執行抄下來的（英文、別人的名稱）：其他語言的人會以為沒翻到，說一聲。
    // The output is copied from one real run (in English, with other names): said, or someone reading another language takes it for a missing translation.
    if !ex.output.is_empty() {
        out.push(String::new());
        out.extend(prose(ts!("The output is from a sample run; yours has your own names in it.")).iter().map(|l| on(look, color::DIM, l)));
    }
    out.into_iter().map(|l| fit(l, room)).collect()
}

/// 最上面那一行：主題 › 標題，右邊是第幾個。/ The top line: topic › title, and which one it is at the right.
fn header(ex: &Example, room: usize, look: Look) -> String {
    let topic = TOPICS.iter().find(|t| t.id == ex.topic).map_or("", |t| lang::get(t.title));
    let (nth, of) = place(ex);
    let count = format!("{nth} / {of}");
    let left = room.saturating_sub(table::width(&count)).saturating_sub(2);
    let title = ui::clip(&format!("{topic} {} {}", GLYPHS.then, lang::get(ex.title)), if left < 12 { room } else { left });
    let gap = room.saturating_sub(table::width(&title)).saturating_sub(table::width(&count));
    if left < 12 { on(look, color::BOLD, &title) } else { format!("{}{}{}", on(look, color::BOLD, &title), " ".repeat(gap), on(look, color::DIM, &count)) }
}

/// 最下面那一行：這時有用的鍵。放不下就把間隔縮小，再不行就從最不要緊的拿掉（怎麼離開的留到最後）。
/// The bottom line: the keys that do something now. With less room the gaps shrink, then the least needed go first (the
/// ways out stay to the last).
fn keys(more: usize, scrolls: bool, several: bool, room: usize, look: Look) -> String {
    // (排第幾、鍵、做什麼)，照留下來的優先順序。/ (place in the line, key, what it does), in the order they are kept.
    let wanted = [Some((2usize, "Esc", ts!("list"))), Some((3, "Enter", ts!("print it"))), scrolls.then_some((1, "↑↓", ts!("scroll"))), several.then_some((0, "←→", ts!("previous / next")))];
    let wanted: Vec<(usize, &str, &str)> = wanted.into_iter().flatten().collect();
    let width = |keys: &[(usize, &str, &str)], gap: usize| keys.iter().map(|(_, k, w)| table::width(k).saturating_add(1).saturating_add(table::width(w))).sum::<usize>().saturating_add(gap.saturating_mul(keys.len().saturating_sub(1)));
    let fits = (1..=wanted.len()).rev().flat_map(|n| [4usize, 2].map(|gap| (n, gap))).find(|(n, gap)| width(wanted.get(..*n).unwrap_or_default(), *gap) <= room);
    let (n, gap) = fits.unwrap_or((1, 2));
    let mut keys: Vec<(usize, &str, &str)> = wanted.into_iter().take(n).collect();
    keys.sort_by_key(|(at, ..)| *at);
    let said: Vec<String> = keys.iter().map(|(_, k, w)| format!("{} {}", on(look, color::BOLD, k), on(look, color::DIM, w))).collect();
    let line = said.join(&" ".repeat(gap));
    let below = if more > 0 { tr!("{more} more below") } else { String::new() };
    let tail = room.saturating_sub(width(&keys, gap));
    if below.is_empty() || tail < table::width(&below).saturating_add(2) {
        return fit(line, room);
    }
    format!("{line}{}{}", " ".repeat(tail.saturating_sub(table::width(&below))), on(look, color::DIM, &below))
}

/// 這一頁在這個大小的視窗裡；`scroll` = 往下捲了幾行（太多就收回來）。/ The page in a window of this size; `scroll` = how many lines down (pulled back when too many).
pub(super) fn frame(ex: &Example, own: &Mine, scroll: &mut usize, cols: usize, lines: usize, look: Look) -> Frame {
    let margin = if cols >= 40 { 2 } else { 0 };
    let room = cols.saturating_sub(1).saturating_sub(margin).saturating_sub(margin).max(1);
    let body = body(ex, own, room, look);
    // 頂與底各一行，夠高的話中間各隔一行。/ A line at the top and one at the bottom, each with a blank line next to it when there is the height.
    let airy = lines >= 9;
    let around: usize = if airy { 4 } else if lines >= 3 { 2 } else { 1 };
    let height = lines.saturating_sub(around).max(1);
    *scroll = (*scroll).min(body.len().saturating_sub(height));
    let more = body.len().saturating_sub(scroll.saturating_add(height));
    let pad = " ".repeat(margin);
    let mut out: Vec<String> = Vec::new();
    if lines >= 3 {
        out.push(format!("{pad}{}", header(ex, room, look)));
        if airy {
            out.push(String::new());
        }
    }
    out.extend(body.iter().skip(*scroll).take(height).map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") }));
    if lines >= 2 {
        // 鍵那一行在最底下：內容不夠高時中間留白。/ The keys sit on the last line: blank lines in between when the content is short.
        let last = lines.saturating_sub(1);
        while out.len() < last {
            out.push(String::new());
        }
        out.truncate(last);
        out.push(format!("{pad}{}", keys(more, body.len() > height, place(ex).1 > 1, room, look)));
    }
    let cursor = (out.len().saturating_sub(1), 0);
    Frame { lines: out, cursor, hidden: true }
}
