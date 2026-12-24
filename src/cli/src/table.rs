//! 純文字表格（`telepy ls` / `sessions` / `recordings ls`）：欄寬照內容（以字元寬算，CJK 兩格），最後一欄不補空白。
//! 上色時欄寬照樣用原字算，顏色碼只包在字外面，所以有沒有顏色欄位都對得齊。
//! Plain-text tables: column widths follow the content (CJK counts as two cells); the last column is not padded.
//! With colour the widths still come from the plain text and the codes only wrap it, so columns line up either way.

use anstyle::Style;

use crate::color;

/// 疊在前一個字上、自己不佔位置的（重音、濁點、變體選擇符…）：macOS 的檔名常把「が」存成「か」加濁點。
/// What sits on the character before it and takes no room of its own (accents, voicing marks, variation selectors…): macOS often stores "が" in a file name as "か" and its mark.
fn takes_no_cell(u: u32) -> bool {
    matches!(u, 0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A | 0x064B..=0x065F | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E
        | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C | 0x200D | 0x20D0..=0x20FF | 0x302A..=0x302D | 0x3099 | 0x309A | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xE0100..=0xE01EF)
}

/// 一個字元在終端機佔幾格（夠用的近似：東亞寬字元 = 2）。/ Terminal cells of one char (East Asian wide = 2).
fn cell_width(c: char) -> usize {
    let u = c as u32;
    if takes_no_cell(u) {
        return 0;
    }
    let wide = (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x1F300..=0x1FAFF).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u);
    if wide {
        2
    } else {
        1
    }
}

pub fn width(s: &str) -> usize {
    s.chars().map(cell_width).sum()
}

/// 補空白到 `cells` 格（`{:<12}` 數的是字數，中文一個字兩格，欄就歪了）。/ Padded with blanks to `cells` (`{:<12}` counts characters; a Chinese one takes two cells, and the column goes crooked).
pub fn pad(s: &str, cells: usize) -> String {
    format!("{s}{}", " ".repeat(cells.saturating_sub(width(s))))
}

pub fn render(headers: &[&str], rows: &[Vec<String>]) -> String {
    render_styled(headers, rows, false, |_, _| color::PLAIN)
}

/// 同 [`render`]，`color` 為真時標題粗體、每格照 `style(欄, 字)` 上色。/ Like [`render`]; with `color`, bold headers and each cell styled by `style(column, text)`.
pub fn render_styled(headers: &[&str], rows: &[Vec<String>], color: bool, style: impl Fn(usize, &str) -> Style) -> String {
    let cols = headers.len();
    // 一格一行，控制字元不進表格（別人取的名字不能在這裡畫東西或做出假的一列）。
    // A cell is one line and no control character gets into a table (a name someone else chose cannot draw here or fake a row).
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| crate::clean::line(c).into_owned()).collect()).collect();
    let rows = &rows;
    let mut w: Vec<usize> = headers.iter().map(|h| width(h)).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate().take(cols) {
            if let Some(slot) = w.get_mut(i) {
                *slot = (*slot).max(width(c));
            }
        }
    }
    let line = |cells: Vec<&str>, pick: &dyn Fn(usize, &str) -> Style| {
        let mut out = String::new();
        for (i, c) in cells.iter().enumerate() {
            out.push_str(&color::paint(color, pick(i, c), c));
            if i.saturating_add(1) < cells.len() {
                out.push_str(&" ".repeat(w.get(i).copied().unwrap_or(0).saturating_sub(width(c)).saturating_add(2)));
            }
        }
        out.trim_end().to_string()
    };
    let mut out = line(headers.to_vec(), &|_, _| color::BOLD);
    out.push('\n');
    for r in rows {
        let cells: Vec<&str> = (0..cols).map(|i| r.get(i).map(String::as_str).unwrap_or("")).collect();
        out.push_str(&line(cells, &style));
        out.push('\n');
    }
    out
}

/// 給人看的表格（終端機上）：表頭淡色，太寬就把最寬的欄位縮到 `max_width` 放得下（切掉的地方是「…」），每欄最少留
/// 12 格（再短的時間、路徑就看不懂了）；這樣還放不下（欄位很多的表格遇上窄的終端機）就改成一筆一段
/// （[`render_records`]），絕不讓終端機把一列折成兩列。給腳本的格式是 [`render`]，永遠不切字。
/// The table for people (on a terminal): dim headers, and when it is too wide the widest columns shrink until it fits
/// `max_width` ("…" where text was cut), never below 12 cells a column (a time or a path cut shorter says nothing);
/// when that does not fit (a table with many columns in a narrow terminal) each row becomes a block of its own
/// ([`render_records`]) — the terminal never gets to fold a row in two. Scripts get [`render`], which never cuts anything.
pub fn render_human(headers: &[&str], rows: &[Vec<String>], color: bool, style: impl Fn(usize, &str) -> Style, max_width: usize) -> String {
    render_human_sparing(headers, rows, color, style, max_width, &[])
}

/// 還有可以先不印的欄位時，其他欄位至少要有這麼寬才算「放得下」。/ While a column can still be left out, the others must keep at least this much to count as fitting.
const COMFORTABLE: usize = 24;

/// 同 [`render_human`]，但 `spare` 是視窗太窄時可以先不印的欄位（表頭的名字，最不重要的在前）：很多列的清單（呼叫
/// 紀錄）寧可少幾欄、一筆一行，也不要把剩下的欄位切到看不懂或改成一筆一段。照順序拿掉，直到其餘的欄位都有
/// [`COMFORTABLE`] 格（或本來就不到那麼寬）；拿掉了什麼，表格底下用一行淡色的字說。全部拿掉還是放不下，就照
/// [`render_human`] 的規矩（縮到 12 格，再不行一筆一段——那時所有欄位都在）。只有數字與日期的欄位（時間、狀態碼、位址）
/// 從不切。
/// Like [`render_human`], but `spare` names the columns a narrow window may go without (header names, the least
/// important first): a list with many rows (the call log) is better off with fewer columns and a line per row than
/// with the rest cut beyond reading or turned into blocks. They go in order until the other columns have
/// [`COMFORTABLE`] cells each (or their full width, when that is less); a dim line under the table says what was left
/// out. When that is still not enough, [`render_human`]'s rules apply (12 cells a column, then one block per row —
/// with every column back). A column of nothing but numbers and dates (a time, a status code, an address) is never cut.
pub fn render_human_sparing(headers: &[&str], rows: &[Vec<String>], color: bool, style: impl Fn(usize, &str) -> Style, max_width: usize, spare: &[&str]) -> String {
    // 一格一行，控制字元不進表格（別人取的名字不能在這裡畫東西或做出假的一列）。
    // A cell is one line and no control character gets into a table (a name someone else chose cannot draw here or fake a row).
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| crate::clean::line(c).into_owned()).collect()).collect();
    let rows = &rows;
    let max_width = max_width.max(40);
    let mut natural: Vec<usize> = headers.iter().map(|h| width(h)).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate().take(headers.len()) {
            if let Some(slot) = natural.get_mut(i) {
                *slot = (*slot).max(width(c));
            }
        }
    }
    // 只有數字與日期的欄位（時間、狀態碼、位址）從不切：`2026-12-06 22:1…` 什麼都沒說。
    // A column of nothing but numbers and dates (a time, a status code, an address) is never cut: `2026-12-06 22:1…` says nothing.
    let numeric = |i: usize| {
        let mut cells = rows.iter().filter_map(|r| r.get(i)).filter(|c| !c.is_empty() && c.as_str() != "-").peekable();
        cells.peek().is_some() && cells.all(|c| c.chars().any(|ch| ch.is_ascii_digit()) && c.chars().all(|ch| ch.is_ascii_digit() || " .:/-%".contains(ch)))
    };
    // 第一欄是名字或代號（接著要打的就是它）：不超過視窗的一半、其他欄也還放得下就不切。/ The first column is the name or the id, what gets typed next: not cut while it takes at most half the window and the rest still fits.
    let short_first = natural.first().is_some_and(|w| w.saturating_mul(2) <= max_width);
    let whole: Vec<bool> = (0..headers.len()).map(numeric).collect();
    let limits = |kept: &[usize], min: usize, first: bool| {
        let wide = |i: usize| natural.get(i).copied().unwrap_or(0);
        let widths: Vec<usize> = kept.iter().map(|&i| wide(i)).collect();
        let mins: Vec<usize> = kept.iter().map(|&i| if whole.get(i).copied().unwrap_or(false) || (first && i == 0) { wide(i) } else { min }).collect();
        crate::ui::fit_columns_min(&widths, 2, max_width, &mins)
    };
    let fits = |kept: &[usize], min: usize, first: bool| limits(kept, min, first).iter().sum::<usize>().saturating_add(kept.len().saturating_sub(1).saturating_mul(2)) <= max_width;
    // 每一列都空著的欄位（沒有人用標籤、群組）不佔位子。/ A column that is empty in every row (nobody uses labels or groups) takes no room.
    let used = |i: usize| i == 0 || rows.is_empty() || rows.iter().any(|r| r.get(i).is_some_and(|c| !c.is_empty()));
    let mut kept: Vec<usize> = (0..headers.len()).filter(|&i| used(i)).collect();
    let mut left_out: Vec<String> = Vec::new();
    for name in spare {
        if fits(&kept, COMFORTABLE, short_first) || rows.is_empty() {
            break;
        }
        if let Some(at) = kept.iter().position(|&i| headers.get(i) == Some(name)) {
            let gone = kept.remove(at);
            left_out.extend(headers.get(gone).map(|h| h.to_lowercase()));
        }
    }
    let whole_first = short_first && fits(&kept, 12, true);
    if !fits(&kept, 12, whole_first) && headers.len() > 2 && !rows.is_empty() {
        return render_records(headers, rows, color, style, max_width);
    }
    let cols = kept.len();
    let limit = limits(&kept, 12, whole_first);
    let mut out = String::new();
    let mut push = |cells: Vec<(String, Style)>| {
        let mut text = String::new();
        for (i, (c, st)) in cells.iter().enumerate() {
            text.push_str(&color::paint(color, *st, c));
            if i.saturating_add(1) < cols {
                text.push_str(&" ".repeat(limit.get(i).copied().unwrap_or(0).saturating_sub(width(c)).saturating_add(2)));
            }
        }
        out.push_str(text.trim_end());
        out.push('\n');
    };
    push(kept.iter().enumerate().map(|(n, &i)| (crate::ui::clip(headers.get(i).copied().unwrap_or_default(), limit.get(n).copied().unwrap_or(0)), color::DIM)).collect());
    for r in rows {
        // 上色照原本的字決定（被切短的 `onli…` 也還是 online 的顏色）。/ The style follows the full text (a cut `onli…` keeps online's colour).
        push(
            kept.iter()
                .enumerate()
                .map(|(n, &i)| {
                    let full = r.get(i).map(String::as_str).unwrap_or("");
                    (crate::ui::clip(full, limit.get(n).copied().unwrap_or(0)), style(i, full))
                })
                .collect(),
        );
    }
    if !left_out.is_empty() {
        for line in crate::ui::wrap(&tr!("Left out to fit: {} (a wider window or --plain shows them).", left_out.join(ts!(", "))), max_width) {
            out.push_str(&color::paint(color, color::DIM, &line));
            out.push('\n');
        }
    }
    out
}

/// 放不下的表格改成一筆一段：第一欄當小標題，其餘每欄一列（標籤是小寫的表頭，空的與「-」不印），所有段落的標籤對齊成同一欄，
/// 值太長就在自己那一欄折行，什麼都不切掉。
/// A table that does not fit, as one block per row: the first column is the little heading, every other column a row
/// (its label the header in lower case; empty ones and "-" are left out), labels sharing one column across all blocks, long
/// values wrapping inside their column — nothing is cut.
pub fn render_records(headers: &[&str], rows: &[Vec<String>], color: bool, style: impl Fn(usize, &str) -> Style, max_width: usize) -> String {
    // 一格一行，控制字元不進表格（別人取的名字不能在這裡畫東西或做出假的一列）。
    // A cell is one line and no control character gets into a table (a name someone else chose cannot draw here or fake a row).
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| crate::clean::line(c).into_owned()).collect()).collect();
    let rows = &rows;
    let groups: Vec<crate::ui::Group> = rows
        .iter()
        .map(|r| {
            let mut g = crate::ui::Group::new(r.first().map(String::as_str).unwrap_or(""));
            for (i, h) in headers.iter().enumerate().skip(1) {
                // 空的與「-」（沒有）不佔一列。/ Empty cells and "-" (nothing) take no row.
                let value = r.get(i).map(String::as_str).unwrap_or("");
                if value.is_empty() || value == "-" {
                    continue;
                }
                let st = style(i, value);
                let row = g.row(&h.to_lowercase(), value);
                if st != color::PLAIN {
                    row.styled(st);
                }
            }
            // 其餘都是空的：還是要看得到這一筆。/ Everything else is empty: the row must still show.
            if g.rows.is_empty() {
                g.row(&headers.get(1).map(|h| h.to_lowercase()).unwrap_or_default(), "-");
            }
            g
        })
        .collect();
    crate::ui::render_to(&groups, color, max_width)
}

/// 毫秒的往返時間 → `12 ms` / `1.2 s`；沒有 → `-`。/ A round trip for display.
pub fn ms(v: Option<f64>) -> String {
    match v {
        None => "-".into(),
        Some(x) if x >= 1000.0 => format!("{:.1} s", x / 1000.0),
        Some(x) => format!("{} ms", x.round() as i64),
    }
}

/// ISO 時間 → 「多久以前」（`5m ago`、`3h ago`、`2d ago`）。/ ISO time → a short "ago".
pub fn ago(iso: Option<&str>, now: i64) -> String {
    let Some(iso) = iso else { return "-".into() };
    let Some(t) = parse_iso(iso) else { return iso.to_string() };
    let s = now.saturating_sub(t).max(0);
    match s {
        0..=59 => tr!("{s}s ago"),
        60..=3599 => tr!("{}m ago", s / 60),
        3600..=86_399 => tr!("{}h ago", s / 3600),
        _ => tr!("{}d ago", s / 86_400),
    }
}

/// `2026-10-27T01:02:03(.xxx)(Z|+08:00)` → Unix 秒（不用 chrono 的小解析）。/ A tiny RFC 3339 parser.
pub fn parse_iso(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (time, offset) = match rest.find(['Z', '+', '-']) {
        Some(i) => rest.split_at_checked(i)?,
        None => (rest, "Z"),
    };
    let time = time.split('.').next()?;
    let mut t = time.split(':').map(|x| x.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next().flatten().unwrap_or(0));
    let off = if offset == "Z" || offset.is_empty() {
        0
    } else {
        let mut zone = offset.chars();
        let sign: i64 = if zone.next()? == '-' { -1 } else { 1 };
        let mut o = zone.as_str().split(':').map(|x| x.parse::<i64>().ok());
        sign.saturating_mul(o.next()??.saturating_mul(3600).saturating_add(o.next().flatten().unwrap_or(0).saturating_mul(60)))
    };
    // 公曆日 → 天數（Howard Hinnant 的 days_from_civil）。/ Civil date → days since the epoch.
    let y2 = if m <= 2 { y.saturating_sub(1) } else { y };
    let era = if y2 >= 0 { y2 } else { y2.saturating_sub(399) } / 400;
    let yoe = y2.saturating_sub(era.saturating_mul(400));
    let mp = m.saturating_add(9) % 12;
    let doy = (mp.saturating_mul(153).saturating_add(2) / 5).saturating_add(day).saturating_sub(1);
    let doe = yoe.saturating_mul(365).saturating_add(yoe / 4).saturating_sub(yoe / 100).saturating_add(doy);
    let days = era.saturating_mul(146_097).saturating_add(doe).saturating_sub(719_468);
    Some(days.saturating_mul(86_400).saturating_add(hh.saturating_mul(3600)).saturating_add(mm.saturating_mul(60)).saturating_add(ss).saturating_sub(off))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 疊在前一個字上的不佔位置，拆開存的名稱跟合起來的一樣寬。/ What sits on the character before it takes no room: a name stored in pieces is as wide as the same name in one.
    #[test]
    fn marks_take_no_room() {
        for (text, cells) in [("が", 2), ("か\u{3099}", 2), ("é", 1), ("e\u{301}", 1), ("กี่", 1), ("日本語", 6), ("a.txt", 5), ("", 0)] {
            assert_eq!(width(text), cells, "{text}");
        }
    }

    #[test]
    fn a_cell_cannot_draw_or_start_a_new_row() {
        let rows = vec![vec!["box\u{1b}[2J\nroot-box  online".to_string(), "online\r".to_string()]];
        for out in [render(&["NAME", "HEALTH"], &rows), render_human(&["NAME", "HEALTH"], &rows, false, |_, _| color::PLAIN, 120)] {
            assert_eq!(out.lines().count(), 2, "{out:?}");
            assert!(!out.contains('\u{1b}') && !out.contains('\r'), "{out:?}");
            assert!(out.lines().nth(1).unwrap().starts_with("box[2J root-box  online  online"), "{out:?}");
        }
    }

    #[test]
    fn the_table_for_people_fits_the_terminal_and_scripts_get_everything() {
        let rows = vec![vec!["laptop".to_string(), "tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:manage".to_string(), "active".to_string()]];
        let human = render_human(&["NAME", "SCOPES", "STATE"], &rows, false, |_, _| color::PLAIN, 50);
        assert!(human.lines().all(|l| width(l) <= 50), "{human}");
        assert!(human.contains('…') && human.contains("active"));
        // 欄位照樣對齊。/ The columns still line up.
        let at = |l: &str, word: &str| width(&l[..l.find(word).unwrap()]);
        let lines: Vec<&str> = human.lines().collect();
        assert_eq!(at(lines[0], "STATE"), at(lines[1], "active"));
        // 放得下時跟給腳本的一模一樣（只差表頭的樣式）。/ When it fits it is the script format to the letter (only the header's style differs).
        let small = vec![vec!["a".to_string(), "b".to_string()]];
        assert_eq!(render_human(&["X", "Y"], &small, false, |_, _| color::PLAIN, 80), render(&["X", "Y"], &small));
        assert!(!render(&["NAME", "SCOPES", "STATE"], &rows).contains('…'));
    }

    /// 沒有人用的欄位不佔位子，第一欄（名字、代號）照樣完整；給腳本的一欄都不少。
    /// A column nobody uses takes no room and the first one (the name, the id) stays whole; scripts still get every column.
    #[test]
    fn a_column_empty_in_every_row_is_left_out_for_people() {
        let headers = ["NAME", "LABELS", "ACCOUNTS", "GROUP"];
        let row = |cells: [&str; 4]| cells.map(String::from).to_vec();
        let long = "accounts-that-are-far-too-long-for-this-window, and-another-one";
        let rows = vec![row(["living-room-raspberry-pi", "", long, ""]), row(["nas", "", "-", ""])];
        let human = render_human(&headers, &rows, false, |_, _| color::PLAIN, 60);
        assert!(human.starts_with("NAME                      ACCOUNTS\nliving-room-raspberry-pi  accounts-that"), "{human}");
        assert!(!human.contains("Left out"), "nothing to miss: {human}");
        assert!(render(&headers, &rows).starts_with("NAME") && render(&headers, &rows).contains("LABELS"));
        // 有一列用到就在；一列都沒有時表頭照舊。/ One row using it is enough; with no rows at all the headers stay.
        assert!(render_human(&headers, &[row(["nas", "edge", "pi", ""])], false, |_, _| color::PLAIN, 60).starts_with("NAME  LABELS  ACCOUNTS\n"));
        assert!(render_human(&headers, &[], false, |_, _| color::PLAIN, 60).contains("GROUP"));
    }

    /// 每欄縮到 12 格還放不下的表格（欄位很多、終端機很窄）：一筆一段，沒有一行超過寬度，什麼都不切。
    /// A table that does not fit even at 12 cells a column (many columns, a narrow terminal): one block per row, no
    /// line wider than the terminal, nothing cut.
    #[test]
    fn a_table_too_wide_for_the_terminal_becomes_one_block_per_row() {
        let headers = ["NAME", "PREFIX", "SCOPES", "TUNNELS", "EXPIRES", "LAST USED", "24H", "7D", "ERRORS 7D", "STATE"];
        let rows = vec![
            vec!["laptop", "tpt_fXjjtN…", "tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:manage", "all", "2026-11-27", "0s ago", "0", "0", "0", "active"].into_iter().map(String::from).collect::<Vec<_>>(),
            vec!["ci", "tpt_Qm81xa…", "ssh:exec", "office-pi", "", "-", "12", "80", "1", "active"].into_iter().map(String::from).collect::<Vec<_>>(),
        ];
        let wide = render_human(&headers, &rows, false, |_, _| color::PLAIN, 140);
        assert!(wide.starts_with("NAME    PREFIX"), "wide enough: a table\n{wide}");
        let narrow = render_human(&headers, &rows, false, |_, _| color::PLAIN, 78);
        assert_eq!(
            narrow,
            "laptop\n  prefix     tpt_fXjjtN…\n  scopes     tunnels:read ssh:exec ssh:files network:scan browser:use\n             proxy:use tunnels:manage\n  tunnels    all\n  expires    2026-11-27\n  last used  0s ago\n  24h        0\n  7d         0\n  errors 7d  0\n  state      active\n\nci\n  prefix     tpt_Qm81xa…\n  scopes     ssh:exec\n  tunnels    office-pi\n  24h        12\n  7d         80\n  errors 7d  1\n  state      active\n"
        );
        for max in [40usize, 50, 60, 78] {
            assert!(render_human(&headers, &rows, false, |_, _| color::PLAIN, max).lines().all(|l| width(l) <= max), "{max}");
        }
        // 縮得進去的就還是表格：`telepy ls` 名稱、帳號、標籤都很長，80 格的終端機（留一格 = 79）剛好放得下。
        // What fits after shrinking stays a table: `telepy ls` with long names, accounts and labels just fits an
        // 80-column terminal (one column kept free = 79).
        let seven = ["NAME", "HEALTH", "LATENCY", "ACCOUNTS", "LABELS", "GROUP", "SEEN"];
        let long = vec![vec!["a-long-tunnel-name", "online", "120 ms", "administrator,deploy", "env=production,rack=12", "north-site", "2m ago"].into_iter().map(String::from).collect::<Vec<_>>()];
        let table = render_human(&seven, &long, false, |_, _| color::PLAIN, 79);
        assert!(table.starts_with("NAME") && table.contains('…') && table.lines().all(|l| width(l) <= 79), "{table}");
        // 上色照樣跟著值。/ The style still follows the value.
        let painted = render_human(&headers, &rows, true, |col, text| if col == 9 { color::health(text) } else { color::PLAIN }, 78);
        assert_eq!(crate::tapi::strip_ansi(&painted), narrow);
    }

    /// 呼叫紀錄那種很多列的清單：視窗窄時先不印指定的欄位（照順序），其餘的保持一筆一行，底下說少了什麼；夠寬就全印。
    /// A list with many rows, like the call log: a narrow window goes without the named columns (in order), the rest
    /// stays a line per row, and a line underneath says what is missing; wide enough, everything is printed.
    #[test]
    fn a_narrow_window_goes_without_the_spare_columns_first() {
        let headers = ["TIME", "TOKEN", "METHOD", "ROUTE", "TUNNEL", "STATUS", "DURATION", "IP"];
        let rows: Vec<Vec<String>> = vec![
            vec!["2026-11-25 13:17:01", "laptop", "GET", "/api/reverse/server/{id}/lan/scan", "office-pi", "200", "1 ms", "198.51.100.23"],
            vec!["2026-11-25 13:17:01", "laptop", "POST", "/api/reverse/server/{id}/ssh-check", "office-pi", "200", "6 ms", "198.51.100.23"],
        ]
        .into_iter()
        .map(|r| r.into_iter().map(String::from).collect())
        .collect();
        let spare = ["IP", "DURATION", "TOKEN"];
        let plain = |_: usize, _: &str| color::PLAIN;
        let wide = render_human_sparing(&headers, &rows, false, plain, 120, &spare);
        assert_eq!(wide, render_human(&headers, &rows, false, plain, 120), "wide enough: every column, no note");
        assert!(wide.starts_with("TIME                 TOKEN   METHOD  ROUTE") && !wide.contains("Left out"));
        let narrow = render_human_sparing(&headers, &rows, false, plain, 77, &spare);
        assert_eq!(
            narrow,
            "TIME                 METHOD  ROUTE                          TUNNEL     STATUS\n2026-11-25 13:17:01  GET     /api/reverse/server/{id}/lan…  office-pi  200\n2026-11-25 13:17:01  POST    /api/reverse/server/{id}/ssh…  office-pi  200\nLeft out to fit: ip, duration, token (a wider window or --plain shows them).\n"
        );
        // 只少一點點寬度：只拿掉最不重要的那一欄。/ Just a little too narrow: only the least important column goes.
        let some = render_human_sparing(&headers, &rows, false, plain, 104, &spare);
        assert!(some.contains("DURATION") && !some.contains("198.51.100.23") && some.contains("Left out to fit: ip "), "{some}");
        for max in 40..130 {
            let text = render_human_sparing(&headers, &rows, false, plain, max, &spare);
            assert!(text.lines().all(|l| width(l) <= max), "{max}:\n{text}");
            // 時間從不被切：放不下就改成一筆一段。/ A time is never cut: when it does not fit, the rows become blocks.
            assert!(text.contains("2026-11-25 13:17:01") && !text.contains("2026-11-25 13:17:…") && !text.contains("2026-11-25 1…"), "{max}:\n{text}");
        }
        assert!(render_human_sparing(&headers, &rows, false, plain, 58, &spare).starts_with("2026-11-25 13:17:01\n  token"), "too narrow for the table: blocks");
        // 樣式照原本的欄位編號（拿掉幾欄也一樣）。/ Styles keep the original column numbers, whatever was left out.
        let painted = render_human_sparing(&headers, &rows, true, |col, text| if col == 5 { color::status_code(text) } else { color::PLAIN }, 77, &spare);
        assert!(painted.contains("\x1b[32m200\x1b[0m"), "{painted:?}");
        assert_eq!(crate::tapi::strip_ansi(&painted), narrow);
    }

    #[test]
    fn columns_line_up_with_wide_characters() {
        let out = render(&["NAME", "HEALTH", "LABELS"], &[vec!["box".into(), "online".into(), "env=prod".into()], vec!["樹莓派".into(), "offline".into(), "".into()]]);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "NAME    HEALTH   LABELS");
        assert_eq!(lines[1], "box     online   env=prod");
        assert_eq!(lines[2], "樹莓派  offline", "trailing blanks trimmed; CJK is two cells wide");
    }

    #[test]
    fn colour_wraps_the_cells_and_keeps_the_columns() {
        let rows = [vec!["box".to_string(), "online".to_string(), "".to_string()], vec!["樹莓派".to_string(), "offline".to_string(), "x".to_string()]];
        let style = |col: usize, text: &str| if col == 1 { color::health(text) } else { color::PLAIN };
        assert_eq!(render_styled(&["NAME", "HEALTH", "L"], &rows, false, style), render(&["NAME", "HEALTH", "L"], &rows), "no colour = the plain table");
        let out = render_styled(&["NAME", "HEALTH", "L"], &rows, true, style);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "\x1b[1mNAME\x1b[0m    \x1b[1mHEALTH\x1b[0m   \x1b[1mL\x1b[0m");
        assert_eq!(lines[1], "box     \x1b[32monline\x1b[0m", "an empty last cell is still trimmed");
        assert_eq!(lines[2], "樹莓派  \x1b[2moffline\x1b[0m  x");
    }

    #[test]
    fn times_and_round_trips() {
        assert_eq!(ms(None), "-");
        assert_eq!(ms(Some(12.4)), "12 ms");
        assert_eq!(ms(Some(1530.0)), "1.5 s");
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-10-27T08:00:00+08:00"), parse_iso("2026-10-27T00:00:00.123456Z"));
        let now = parse_iso("2026-10-27T12:00:00Z").unwrap();
        assert_eq!(ago(Some("2026-10-27T11:55:00Z"), now), "5m ago");
        assert_eq!(ago(Some("2026-10-25T12:00:00Z"), now), "2d ago");
        assert_eq!(ago(None, now), "-");
    }
}
