use super::*;
use crate::tapi::strip_ansi;

fn choice(text: &str, note: &str, words: &[&str]) -> Choice {
    Choice { text: text.into(), note: note.into(), words: words.iter().map(|w| w.to_string()).collect() }
}

fn page() -> Page<'static> {
    let settings = vec![
        Setting::new("What goes through", vec![choice("the networks behind it", "10.0.5.0/24, 192.168.1.0/24. Everything else, websites too, stays on your own network.", &[]), choice("everything", "Websites see the device's address.", &["--all"]), choice("only 10.0.5.0/24", "", &["10.0.5.0/24"])]).typed("<network>"),
        Setting::new("這台電腦上的 port", vec![choice("8118", "Set your browser's or app's proxy to 127.0.0.1 and this port.", &[])]).typed("--port <port>"),
        Setting::new("Only try it", vec![choice("no", "It starts, and runs until you press Ctrl+C.", &[]), choice("yes", "Nothing is changed.", &["--check"])]),
    ];
    Page::new("telepy vpn › nas".into(), "telepy vpn".into(), settings, |more| Some(["telepy", "vpn", "nas"].into_iter().map(str::to_string).chain(more.iter().cloned()).collect::<Vec<_>>().join(" ")))
}

fn lines(p: &mut Page<'_>, cols: usize, rows: usize) -> Vec<String> {
    p.draw(cols, rows, Look { paint: crate::mascot::Paint::TrueColor, basic: false }).lines.iter().map(|l| strip_ansi(l).to_string()).collect()
}

/// 任何大小的視窗：不折行、不超高；反白的那個設定與按鍵看得到。/ In a window of any size: no line wraps, no line too many, and the highlighted setting and the keys are in sight.
#[test]
fn it_fits_every_window_with_the_highlighted_setting_in_sight() {
    for cols in [8, 9, 11, 14, 19, 24, 32, 39, 40, 41, 48, 60, 72, 80, 120] {
        for rows in (1..=14).chain([16, 18, 20, 22, 24, 30, 40]) {
            let mut p = page();
            for step in 0..6 {
                let out = lines(&mut p, cols, rows);
                assert!(out.len() <= rows && out.iter().all(|l| table::width(l) < cols), "{cols}x{rows}: {out:#?}");
                assert!(out.iter().any(|l| l.trim_start().starts_with(POINTER.trim())), "{cols}x{rows}, step {step}: {out:#?}");
                assert!(rows < 2 || out.last().is_some_and(|l| l.contains("Enter")) || cols < 14, "{cols}x{rows}: {out:#?}");
                p.key(if step % 3 == 0 { Key::PageDown } else { Key::Down });
            }
        }
    }
}

/// 預設與別的選擇（連寫法）不必按鍵就看得到。/ The defaults and what else there is, with how the command says it, are in sight before any key.
#[test]
fn the_defaults_and_the_other_choices_are_in_sight() {
    let mut p = page();
    let out = lines(&mut p, 80, 24).join("\n");
    for want in ["‹ the networks behind it ›", "or everything --all · only 10.0.5.0/24", "another <network>", "or another --port <port>", "or yes --check", "Will run: telepy vpn nas\n", "More options: telepy vpn --help"] {
        let want = if cfg!(windows) { want.replace("‹ ", "< ").replace(" ›", " >") } else { want.to_string() };
        assert!(out.contains(&want), "{want:?} in\n{out}");
    }
    assert_eq!(out.matches("default").count(), 3, "{out}");
    p.key(Key::PageDown);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("the networks behind it (default)") && out.contains("Will run: telepy vpn nas --all\n"), "{out}");
    // 選的是一個網段：文字裡已經有了，不再寫一次。/ One network picked: its text says it already, so it is not written twice.
    p.key(Key::PageDown);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("Will run: telepy vpn nas 10.0.5.0/24\n") && out.matches("10.0.5.0/24").count() == 2, "{out}");
}

/// 換值的時候別的設定不動（有空間的時候）。/ Changing a value moves no other setting (given the room).
#[test]
fn nothing_jumps_when_a_value_changes() {
    let mut p = page();
    let at = |out: &[String]| ["port", "Only try it", "Will run"].map(|w| out.iter().position(|l| l.contains(w)));
    let before = at(&lines(&mut p, 80, 30));
    for _ in 0..3 {
        p.key(Key::PageDown);
        assert_eq!(at(&lines(&mut p, 80, 30)), before);
    }
}

#[test]
fn the_keys_change_start_go_back_and_cancel() {
    let words = |keys: &[Key]| {
        let mut p = page();
        keys.iter().find_map(|k| p.key(*k))
    };
    let start = |w: &[&str]| Some(Left::Start(w.iter().map(|w| w.to_string()).collect()));
    use Key::*;
    let cases: &[(&[Key], Option<Left>)] = &[
        (&[Enter], start(&[])),
        (&[PageDown, Enter], start(&["--all"])),
        // 繞回來；空白鍵也是換。/ Round and round; Space changes it too.
        (&[PageUp, Enter], start(&["10.0.5.0/24"])),
        (&[Char(' '), Char(' '), Char(' '), Enter], start(&[])),
        (&[PageDown, Down, Down, PageDown, Enter], start(&["--all", "--check"])),
        // 只有一個值的換不了；到底了停住，Tab 才繞回第一個。/ One with a single value can't change; ↓ stops at the last, Tab goes round to the first.
        (&[Down, PageDown, Enter], start(&[])),
        (&[Down, Down, Down, Down, PageDown, Enter], start(&["--check"])),
        (&[Complete, Complete, Complete, PageDown, Enter], start(&["--all"])),
        (&[End, PageDown, Home, PageDown, Enter], start(&["--all", "--check"])),
        // 打字沒有作用：不會不小心開始。/ Letters do nothing: it is not started by mistake.
        (&[Char('y'), Char('q'), Clear, All], None),
        (&[PageDown, Back], Some(Left::Back)),
        (&[Backspace], Some(Left::Back)),
        (&[Cancel], Some(Left::Cancelled)),
    ];
    for (keys, want) in cases {
        assert_eq!(&words(keys), want, "{keys:?}");
    }
}
