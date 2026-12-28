use super::*;
use crate::lang::noun;
use crate::tapi::strip_ansi;

fn choice(text: &str, note: &str, words: &[&str]) -> Choice {
    Choice { text: text.into(), note: note.into(), words: words.iter().map(|w| w.to_string()).collect(), ..Default::default() }
}

fn page() -> Page<'static> {
    let settings = vec![
        Setting::new("What goes through", vec![choice("everything --all", "Websites see the device's address.", &[]), choice("the networks behind it", "10.0.5.0/24, 192.168.1.0/24. Everything else, websites too, stays on your own network.", &["--lan-only"]), choice("only 10.0.5.0/24", "", &["10.0.5.0/24"])]).typed("<network>"),
        Setting::new("這台電腦上的 port", vec![choice("8118", "Set your browser's or app's proxy to 127.0.0.1 and this port.", &[])]).typed("--port <port>"),
        Setting::new("Only try it", vec![choice("no", "It starts, and runs until you press Ctrl+C.", &[]), choice("yes", "Nothing is changed.", &["--check"])]),
    ];
    Page::new("telepy vpn › nas".into(), "telepy vpn".into(), settings, |more| Some(["telepy", "vpn", "nas"].into_iter().map(str::to_string).chain(more.iter().cloned()).collect::<Vec<_>>().join(" ")))
}

/// 像 `telepy share add` 的那一頁：權限、可以登入的帳號（勾）、期限，加上這樣選的結果。
/// Like the page of `telepy share add`: a permission, accounts to tick, an end, and what the choices come to.
fn share(ticked: &[&str]) -> Page<'static> {
    let every = choice("every account", "Whoever manages a tunnel can use all of them.", &[]);
    let admin = Choice { settles: vec![("Accounts", every)], ..choice("admin", "They can share and delete the tunnel too.", &["--permission", "admin"]) };
    let accounts = ["pi", "root", "deploy"].map(|a| Tick { name: a.into(), note: if a == "root" { "until 18:40".into() } else { String::new() }, on: ticked.contains(&a) });
    let settings = vec![
        Setting::new("Permission", vec![choice("view", "They see the tunnel and its state.", &["--permission", "view"]), choice("edit", "They change its settings too.", &["--permission", "edit"]), admin]),
        Setting::ticks("Accounts", noun::ACCOUNT, accounts.into(), "--account", choice("none", "Only the ticked ones can be signed in to.", &["--no-accounts"])),
        Setting::new("Until", vec![choice("you remove it", "", &["--until", "never"]), choice("in 7 days", "", &["--for", "7d"])]),
    ];
    let written = |more: &[String]| Some(["telepy", "share", "add", "nas", "alice"].into_iter().map(str::to_string).chain(more.iter().cloned()).collect::<Vec<_>>().join(" "));
    // 越多字，結果越長：看版面會不會跟著跳。/ The more words, the longer the result: whether the page jumps with it.
    let says = |words: &[String]| std::iter::once(format!("alice gets [{}]", words.join(" "))).chain((words.len() > 2).then(|| "Two more people get the tunnel too: they are in a group alice made.".to_string())).collect();
    Page::new("telepy share add › nas › alice".into(), "telepy share add".into(), settings, written).enter("share").result(says)
}

fn start(words: &[&str]) -> Option<Left> {
    Some(Left::Start(words.iter().map(|w| w.to_string()).collect()))
}

/// 按完這些鍵，這一頁怎麼離開的（還在頁面上 = None）。/ How the page was left after these keys (None = still on it).
fn after(mut p: Page<'_>, keys: &[Key]) -> Option<Left> {
    keys.iter().find_map(|k| p.key(*k))
}

fn lines(p: &mut Page<'_>, cols: usize, rows: usize) -> Vec<String> {
    p.draw(cols, rows, Look { paint: crate::mascot::Paint::TrueColor, basic: false }).lines.iter().map(|l| strip_ansi(l).to_string()).collect()
}

/// 標題放不下時從前面省：給誰的一直看得到。/ A title without room loses its front: whom it is for stays in sight.
#[test]
fn a_narrow_title_keeps_its_end() {
    for (cols, want) in [(80, "  telepy share add › nas › alice"), (28, "… › nas › alice"), (14, "… › alice")] {
        assert_eq!(lines(&mut share(&[]), cols, 40)[0], want);
    }
}

/// 任何大小的視窗：不折行、不超高；反白的那個設定與按鍵看得到。/ In a window of any size: no line wraps, no line too many, and the highlighted setting and the keys are in sight.
#[test]
fn it_fits_every_window_with_the_highlighted_setting_in_sight() {
    for cols in [8, 9, 11, 14, 19, 24, 32, 39, 40, 41, 48, 60, 72, 80, 120] {
        for rows in (1..=14).chain([16, 18, 20, 22, 24, 30, 40]) {
            for mut p in [page(), share(&["pi", "root"])] {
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
}

/// 預設與別的選擇（連寫法）不必按鍵就看得到。/ The defaults and what else there is, with how the command says it, are in sight before any key.
#[test]
fn the_defaults_and_the_other_choices_are_in_sight() {
    let mut p = page();
    let out = lines(&mut p, 80, 24).join("\n");
    for want in ["‹ everything --all ›", "or the networks behind it --lan-only", "another <network>", "or another --port <port>", "or yes --check", "Will run: telepy vpn nas\n", "More options: telepy vpn --help"] {
        let want = if cfg!(windows) { want.replace("‹ ", "< ").replace(" ›", " >") } else { want.to_string() };
        assert!(out.contains(&want), "{want:?} in\n{out}");
    }
    assert_eq!(out.matches("default").count(), 3, "{out}");
    p.key(Key::PageDown);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("everything --all (default)") && out.contains("Will run: telepy vpn nas --lan-only\n"), "{out}");
    // 選的是一個網段：文字裡已經有了，不再寫一次。/ One network picked: its text says it already, so it is not written twice.
    p.key(Key::PageDown);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("Will run: telepy vpn nas 10.0.5.0/24\n") && out.matches("10.0.5.0/24").count() == 2, "{out}");
}

/// 換值的時候別的設定不動（有空間的時候）。/ Changing a value moves no other setting (given the room).
#[test]
fn nothing_jumps_when_a_value_changes() {
    for (mut p, rows, others) in [(page(), 30, ["port", "Only try it", "Will run"]), (share(&["pi"]), 24, ["Accounts", "Until", "Result:"])] {
        let at = |out: &[String]| others.map(|w| out.iter().position(|l| l.contains(w)));
        let before = at(&lines(&mut p, 80, rows));
        for _ in 0..3 {
            p.key(Key::PageDown);
            assert_eq!(at(&lines(&mut p, 80, rows)), before, "{others:?}");
        }
    }
}

#[test]
fn the_keys_change_start_go_back_and_cancel() {
    use Key::*;
    let cases: &[(&[Key], Option<Left>)] = &[
        (&[Enter], start(&[])),
        (&[PageDown, Enter], start(&["--lan-only"])),
        // 繞回來；空白鍵也是換。/ Round and round; Space changes it too.
        (&[PageUp, Enter], start(&["10.0.5.0/24"])),
        (&[Char(' '), Char(' '), Char(' '), Enter], start(&[])),
        (&[PageDown, Down, Down, PageDown, Enter], start(&["--lan-only", "--check"])),
        // 只有一個值的換不了；到底了停住，Tab 才繞回第一個。/ One with a single value can't change; ↓ stops at the last, Tab goes round to the first.
        (&[Down, PageDown, Enter], start(&[])),
        (&[Down, Down, Down, Down, PageDown, Enter], start(&["--check"])),
        (&[Complete, Complete, Complete, PageDown, Enter], start(&["--lan-only"])),
        (&[End, PageDown, Home, PageDown, Enter], start(&["--lan-only", "--check"])),
        // 打字沒有作用：不會不小心開始。/ Letters do nothing: it is not started by mistake.
        (&[Char('y'), Char('q'), Clear, All], None),
        (&[PageDown, Back], Some(Left::Back)),
        (&[Backspace], Some(Left::Back)),
        (&[Cancel], Some(Left::Cancelled)),
    ];
    for (keys, want) in cases {
        assert_eq!(&after(page(), keys), want, "{keys:?}");
    }
    // 那一行寫著 Enter、Esc 會做什麼。/ The line of keys says what Enter and Esc do.
    for (mut p, says) in [(page(), "Enter start    Esc back"), (share(&[]).esc("cancel"), "Enter share    Esc cancel")] {
        assert!(lines(&mut p, 80, 24).last().is_some_and(|l| l.ends_with(says)), "{says}");
    }
}

/// 要勾的那一種設定：空白鍵打開清單，Enter 帶著勾的回來，Esc 不改；要寫在指令上的是整份清單，一個都沒勾也要說。
/// A setting that is ticked: Space opens the list, Enter comes back with the ticks, Esc without; the command says the
/// whole list, and says so when nothing is ticked.
#[test]
fn a_tick_list_opens_and_comes_back() {
    use Key::*;
    let sp = Char(' ');
    let cases: &[(&str, &[&str], &[Key], Option<Left>)] = &[
        ("nothing was ticked: that is said", &[], &[Enter], start(&["--no-accounts"])),
        ("one", &[], &[Down, sp, sp, Enter, Enter], start(&["--account", "pi"])),
        ("two, in the list's order", &[], &[Down, sp, Down, Down, sp, Home, sp, Enter, Enter], start(&["--account", "pi", "--account", "deploy"])),
        ("what was ticked is ticked in the list", &["root"], &[Down, sp, sp, Enter, Enter], start(&["--account", "pi", "--account", "root"])),
        ("none left is an answer too", &["pi"], &[Down, sp, sp, Enter, Enter], start(&["--no-accounts"])),
        ("Esc leaves them as they were", &["root"], &[Down, sp, sp, Back, Enter], start(&["--account", "root"])),
        ("and the list starts from them again", &["root"], &[Down, sp, sp, Back, sp, Enter, Enter], start(&["--account", "root"])),
        ("typing in the list filters it", &[], &[Down, sp, Char('r'), sp, Enter, Enter], start(&["--account", "root"])),
        ("the arrows are for values", &["pi"], &[Down, PageDown, PageUp, Enter], start(&["--account", "pi"])),
        ("Esc on the page is still back", &[], &[Down, sp, Back, Back], Some(Left::Back)),
        ("Ctrl+C leaves from the list as well", &["pi"], &[Down, sp, Cancel], Some(Left::Cancelled)),
    ];
    for (what, ticked, keys, want) in cases {
        assert_eq!(&after(share(ticked), keys), want, "{what}");
    }

    let mut p = share(&["pi", "root"]);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("pi, root (until 18:40)") && out.contains("--account pi --account root") && out.contains("Only the ticked ones can be signed in to."), "{out}");
    p.key(Down);
    let keys = lines(&mut p, 80, 24).pop().unwrap();
    assert!(keys.contains("Space choose") && !keys.contains("←→"), "{keys}");
    p.key(sp);
    let out = lines(&mut p, 80, 24).join("\n");
    for want in ["telepy share add › nas › alice › Accounts", "[✓] pi", "[✓] root    until 18:40", "[ ] deploy", "Enter done 2", "Esc back"] {
        assert!(out.contains(want), "{want:?} in\n{out}");
    }
    assert!(!out.contains("Will run:"), "{out}");
}

/// 一個選擇可以決定另一個設定：那一個就讀它說的，不能改，也不加字；換回來時原本勾的還在。
/// A choice can settle another setting: that one reads what it says, can't be changed and adds no words; what was ticked is
/// there again afterwards.
#[test]
fn a_choice_can_settle_another_setting() {
    use Key::*;
    let sp = Char(' ');
    let cases: &[(&[Key], Option<Left>)] = &[
        (&[PageUp, Enter], start(&["--permission", "admin"])),
        (&[PageUp, Down, sp, sp, Enter], start(&["--permission", "admin"])),
        (&[PageUp, PageDown, Enter], start(&["--account", "pi"])),
    ];
    for (keys, want) in cases {
        assert_eq!(&after(share(&["pi"]), keys), want, "{keys:?}");
    }
    let mut p = share(&["pi"]);
    p.key(PageUp);
    p.key(Down);
    let out = lines(&mut p, 80, 24);
    let row = out.iter().find(|l| l.contains("Accounts")).unwrap();
    assert!(row.contains("every account") && !row.contains("default") && !row.contains("--"), "{row}");
    assert!(out.iter().any(|l| l.contains("Whoever manages a tunnel can use all of them.")), "{out:#?}");
    assert!(!out.last().unwrap().contains("Space"), "{out:#?}");
}

/// 改已經有的東西：從現在的樣子開始，沒改就什麼字都不加；標的是「現在」，不是「預設」。
/// Changing what is there: it starts from how it is, adds no word where nothing changed, and calls that "now", not "default".
#[test]
fn an_unchanged_page_adds_no_words() {
    use Key::*;
    let sp = Char(' ');
    let edit = || {
        let mut p = share(&["pi"]);
        p.settings = p.settings.into_iter().zip([1usize, 0, 0]).map(|(s, at)| if s.name == "Accounts" { s.kept() } else { s.from(at) }).collect();
        p.in_force()
    };
    let cases: &[(&[Key], Option<Left>)] = &[
        (&[Enter], start(&[])),
        (&[PageDown, PageUp, Enter], start(&[])),
        (&[PageUp, Enter], start(&["--permission", "view"])),
        (&[Down, sp, Down, sp, Enter, Enter], start(&["--account", "pi", "--account", "root"])),
        (&[Down, sp, sp, Enter, Enter], start(&["--no-accounts"])),
        (&[Down, sp, sp, Enter, sp, sp, Enter, Enter], start(&[])),
        (&[End, PageDown, Enter], start(&["--for", "7d"])),
    ];
    for (keys, want) in cases {
        assert_eq!(&after(edit(), keys), want, "{keys:?}");
    }
    let mut p = edit();
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.matches(" now").count() == 3 && !out.contains("default"), "{out}");
    p.key(PageUp);
    let out = lines(&mut p, 80, 24).join("\n");
    assert!(out.contains("or edit (now)"), "{out}");
}

/// 這樣選的結果跟著選的變；視窗再小，結果、反白的設定、按鍵都留著：按 Enter 就是答應它說的。
/// What the choices come to follows them; however small the window, the result, the highlighted setting and the keys stay:
/// Enter agrees to what it says.
#[test]
fn the_result_follows_the_choices() {
    for (cols, rows) in [(80, 24), (60, 14), (40, 10), (24, 6)] {
        let mut p = share(&["pi"]);
        for (key, result, here) in [(None, "Result: alice gets [--account pi]", "Permission"), (Some(Key::PageUp), "Result: alice gets [--permission admin]", "Permission"), (Some(Key::Down), "Result: alice gets [--permission admin]", "Accounts")] {
            key.map(|k| p.key(k));
            let out = lines(&mut p, cols, rows);
            // 折行的地方是空白，接起來就是原句。/ Lines break at blanks: joined again they are the sentence.
            let text = out.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
            assert!(text.contains(result), "{cols}x{rows}: {out:#?}");
            assert!(out.iter().any(|l| l.contains(POINTER.trim()) && l.contains(here)), "{cols}x{rows}: {out:#?}");
            assert!(out.last().is_some_and(|l| l.contains("Enter share")), "{cols}x{rows}: {out:#?}");
        }
    }
}

/// 結果沒有整個畫出來的時候記得住：跟著視窗與選的變，最後一次畫的算數。
/// It is noted when not all of the result was drawn: it follows the window and the choices, and the last drawing counts.
#[test]
fn a_result_without_room_is_noted() {
    let cut = AtomicBool::new(false);
    let mut p = share(&["pi"]).cut(&cut);
    // 兩個字的指令只有一句，再多就有第二句。/ With two words there is one sentence, with more there is a second.
    for (what, key, (cols, rows), want) in [("one sentence", None, (100, 4), false), ("a second one", Some(Key::PageDown), (100, 4), false), ("one row less", None, (100, 3), true), ("room again", None, (100, 24), false), ("a narrow window", None, (24, 6), true)] {
        key.map(|k| p.key(k));
        lines(&mut p, cols, rows);
        assert_eq!(cut.load(Relaxed), want, "{what}");
    }
}
