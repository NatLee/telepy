use super::*;
use clap::FromArgMatches;

/// 佔位字換成能解析的值。/ Placeholders become parseable values.
fn sample(line: &str) -> String {
    line.replace("<tunnel>", "box")
        .replace("<account>", "pi")
        .replace("<tunnel2>", "nas")
        .replace("<label>", "env=prod")
        .replace("<group>", "lab")
        .replace("<snippet>", "df")
        .replace("<url>", "https://telepy.example.com")
}

#[test]
fn every_example_parses_with_the_real_command() {
    for ex in EXAMPLES {
        let mut seen = 0;
        for line in ex.lines {
            for argv in invocations(&sample(line)) {
                seen += 1;
                let mut args = vec!["telepy".to_string()];
                args.extend(argv);
                // 給人打的：清單補得上的（通道、對象）可以空著，跟終端機上一樣。CI 的要照原本的定義。
                // Typed by a person: what a list fills in (the tunnel, the person) may be left out, as on a terminal. Those for CI go by the strict definition.
                if ex.topic != "ci" {
                    crate::cli_def::again(&args[1..]).unwrap_or_else(|e| panic!("example {} does not parse: {}\n{e}", ex.id, args.join(" ")));
                    continue;
                }
                let m = crate::command().try_get_matches_from(&args).unwrap_or_else(|e| panic!("example {} does not parse: {}\n{e}", ex.id, args.join(" ")));
                crate::Cli::from_arg_matches(&m).unwrap_or_else(|e| panic!("example {}: {e}", ex.id));
            }
        }
        assert!(seen > 0, "example {} runs no telepy command", ex.id);
    }
}

#[test]
fn ids_topics_and_texts_are_well_formed() {
    let mut ids: Vec<&str> = EXAMPLES.iter().map(|e| e.id).collect();
    ids.sort();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "example ids are unique");
    for ex in EXAMPLES {
        assert!(TOPICS.iter().any(|t| t.id == ex.topic), "{} has a known topic", ex.id);
        assert!(ex.id.chars().all(|c| c.is_ascii_alphanumeric()) && ex.id.starts_with(|c: char| c.is_ascii_lowercase()), "{}: camelCase id (it is a translation key)", ex.id);
        assert!(!ex.title.ends_with('.'), "{}: a title, not a sentence", ex.id);
        // 標題與指令會寫進 clap 的說明模板：大括號在那裡是標籤。/ Titles and commands go into clap's help template, where a brace starts a tag.
        assert!(!ex.title.contains(['{', '}']) && ex.lines.iter().all(|l| !l.contains(['{', '}'])), "{}: no braces in a title or a command", ex.id);
        assert!(ex.note.ends_with('.') || ex.note.ends_with('?'), "{}: the note is a sentence", ex.id);
        for need in ex.needs {
            assert!(["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage", "tunnels:join", "tunnels:delete", "tunnels:share", "ssh-key"].contains(need), "{}: unknown need {need}", ex.id);
        }
    }
    for t in TOPICS {
        assert!(EXAMPLES.iter().any(|e| e.topic == t.id), "topic {} has examples", t.id);
    }
}

#[test]
fn every_visible_command_has_an_example() {
    let cmd = crate::command();
    for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set()) {
        let found = examples_under(&cmd, &[sub.get_name().to_string()]);
        assert!(!found.is_empty(), "`telepy {}` has no example", sub.get_name());
    }
}

/// 子指令也一樣：每個看得到的都要有範例，網頁的指令頁才不會漏掉新功能。裸指令自己就會跑的那個（`telepy mfa` =
/// `mfa status`、`telepy browse <tunnel>` = `browse open`）算有。
/// The same one level down: every visible subcommand has an example, so the web's command page cannot miss a new
/// one. What the bare command already runs (`telepy mfa` = `mfa status`, `telepy browse <tunnel>` = `browse open`) counts.
#[test]
fn every_visible_subcommand_has_an_example() {
    const BARE: &[&[&str]] = &[&["mfa", "status"], &["browse", "open"], &["sessions", "ls"]];
    fn walk(root: &clap::Command, cmd: &clap::Command, path: &mut Vec<String>, missing: &mut Vec<String>) {
        for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help") {
            path.push(sub.get_name().to_string());
            let bare = BARE.iter().any(|b| b.iter().map(|w| w.to_string()).collect::<Vec<_>>() == *path);
            if !bare && examples_under(root, path).is_empty() {
                missing.push(path.join(" "));
            }
            walk(root, sub, path, missing);
            path.pop();
        }
    }
    let cmd = crate::command();
    let mut missing = Vec::new();
    walk(&cmd, &cmd, &mut Vec::new(), &mut missing);
    assert!(missing.is_empty(), "no example for: telepy {}", missing.join(", telepy "));
}

#[test]
fn invocations_are_found_inside_substitutions_and_quotes() {
    assert_eq!(invocations("telepy ls"), vec![vec!["ls".to_string()]]);
    assert_eq!(invocations("ID=$(telepy browse box http://x/)"), vec![vec!["browse", "box", "http://x/"].into_iter().map(String::from).collect::<Vec<_>>()]);
    assert_eq!(invocations("telepy lan edit box nas --note \"top shelf, UPS\""), vec![vec!["lan", "edit", "box", "nas", "--note", "top shelf, UPS"].into_iter().map(String::from).collect::<Vec<_>>()]);
    assert_eq!(invocations("export TELEPY_URL=x"), Vec::<Vec<String>>::new());
    assert_eq!(invocations("TELEPY_LAN_PASSWORD=… telepy cp a b | tee log").len(), 1);
    assert_eq!(invocations("telepy ls --json && telepy whoami").len(), 2);
    assert!(invocations("mytelepy ls").is_empty(), "only the word telepy");
}

#[test]
fn help_shows_the_commands_examples_and_a_missing_argument_shows_help() {
    let mut cmd = crate::command().color(clap::ColorChoice::Never);
    let fwd = cmd.find_subcommand_mut("forward").unwrap();
    let help = fwd.render_long_help().to_string();
    assert!(help.contains("Examples:"));
    assert!(help.contains("$ telepy forward <tunnel>@<account> 192.168.1.20:8080 --open"));
    assert!(help.contains("More: telepy examples forward"));
    // 子指令的子指令：只有它自己的。/ A nested subcommand gets only its own.
    let wake = cmd.find_subcommand_mut("lan").unwrap().find_subcommand_mut("wake").unwrap().render_long_help().to_string();
    assert!(wake.contains("telepy lan wake <tunnel> 192.168.1.20"));
    assert!(!wake.contains("lan scan"));
    let err = crate::command().try_get_matches_from(["telepy", "forward"]).unwrap_err();
    assert_eq!(err.kind(), clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand);
}

#[test]
fn the_examples_command_finds_topics_and_commands() {
    let root = crate::command();
    assert!(run(&["forward".into()], false, &root).is_ok());
    assert!(run(&["lan".into(), "wake".into()], false, &root).is_ok());
    assert!(run(&["Port forwarding".into()], false, &root).is_ok());
    assert!(run(&["nonsense".into()], false, &root).is_err());
    assert!(run(&["copy".into(), "a".into(), "folder".into()], false, &root).is_ok(), "neither a topic nor a command: a search");
    let text = render("Port forwarding", "", &EXAMPLES.iter().filter(|e| e.topic == "forward").collect::<Vec<_>>(), Some(40), false, None);
    assert!(text.contains("$ telepy ssh <tunnel>@<account> -N -R 9000:localhost:3000"), "commands are never wrapped");
    assert!(text.lines().all(|l| l.contains("$ telepy") || crate::tapi::visible_width(l) <= 40), "notes are wrapped to the width");
}

/// 只有 SGR、而且結尾回到預設。/ SGR only, ending back at the default.
fn sgr_only(l: &str) -> bool {
    let mut open = false;
    let mut rest = l;
    while let Some(at) = rest.find('\x1b') {
        let after = &rest[at + 1..];
        let Some(body) = after.strip_prefix('[') else { return false };
        let Some(end) = body.find('m') else { return false };
        let code = &body[..end];
        if !code.chars().all(|c| c.is_ascii_digit() || c == ';') {
            return false;
        }
        open = !(code.is_empty() || code == "0");
        rest = &body[end + 1..];
    }
    !open
}

#[test]
/// 範例輸出：沒有本機路徑、沒有尾端空白、不會太長；有好幾行指令的範例，輸出裡的 `$ ` 行就是它自己的指令（照順序）。
/// Sample output: no local paths, no trailing spaces, not too long; in an example with several commands the
/// `$ ` lines are its own commands, in order.
fn sample_outputs_are_clean_and_follow_their_commands() {
    let mut with = 0;
    for ex in EXAMPLES {
        if ex.output.is_empty() {
            continue;
        }
        with += 1;
        assert!(ex.output.len() <= 24, "{}: cut it with … ({} lines)", ex.id, ex.output.len());
        for l in ex.output {
            // 顏色只能是 SGR（`ESC[…m`），而且每一段都收回來（`ESC[0m`）；拿掉之後的字照舊規矩。
            // Colour is SGR only (`ESC[…m`), every run closed (`ESC[0m`); the text without it keeps the old rules.
            assert!(sgr_only(l), "{}: only `\\u{{1b}}[…m` escapes, each closed: {l:?}", ex.id);
            let l = &crate::tapi::strip_ansi(l);
            assert_eq!(l.trim_end(), *l, "{}: trailing space in {l:?}", ex.id);
            assert!(!l.contains('\t'), "{}: {l:?}", ex.id);
            for bad in ["/var/folders", "/Users/", "/private/", "127.0.0.1:5", "mac-mini"] {
                assert!(!l.contains(bad), "{}: {bad} in {l:?}", ex.id);
            }
            // 取樣的終端機是 78 格寬：telepy 自己排的每一行都放得下（縮兩格印在範例底下 = 80 格）。裝置印的東西
            // （exec、run、rsync）與要照抄的指令不歸 telepy 折。
            // The sampling terminal is 78 columns wide: every line telepy lays out itself fits (printed under its
            // example, indented two cells, that is 80). What a device printed (exec, run, rsync) and commands to
            // copy are not telepy's to wrap.
            // `keysAdd`：指紋那一行 telepy 不折（指紋要能整段對照）。/ `keysAdd`: telepy never wraps the fingerprint line (it is there to be compared whole).
            let devices_own = ["exec", "execTwo", "run", "rsync", "sshAccount", "execGroup", "ciEnv", "ciTunnelToken", "scp", "keysAdd"].contains(&ex.id);
            if !devices_own && !l.starts_with("$ ") {
                assert!(crate::table::width(l) <= SAMPLE_COLUMNS, "{}: wider than the {SAMPLE_COLUMNS}-column terminal it was sampled in: {l:?}", ex.id);
            }
        }
        let shown: Vec<String> = ex.output.iter().filter_map(|l| l.strip_prefix("$ ")).map(str::to_string).collect();
        if !shown.is_empty() {
            assert!(ex.lines.len() > 1, "{}: one command needs no `$ ` line", ex.id);
            let own: Vec<String> = ex.lines.iter().map(|l| sample(l).replace("box", "office-pi")).collect();
            let mut at = 0;
            for cmd in &shown {
                let found = own[at..].iter().position(|o| o == cmd);
                assert!(found.is_some(), "{}: `{cmd}` is not one of its commands (in order): {own:?}", ex.id);
                at += found.unwrap() + 1;
            }
        } else {
            assert!(ex.output.iter().all(|l| !l.starts_with('$')), "{}", ex.id);
        }
    }
    assert!(with >= 20, "{with} examples have output");
}

#[test]
fn examples_print_their_output_only_when_asked() {
    let found: Vec<&Example> = EXAMPLES.iter().filter(|e| e.id == "ls" || e.id == "lanLs").collect();
    let plain = render("x", "", &found, None, false, None);
    assert!(plain.contains("$ telepy ls") && !plain.contains("NAME       HEALTH"), "{plain}");
    let with = render("x", "", &found, None, true, None);
    // 測試裡沒有終端機：顏色碼拿掉，排版不變。/ No terminal in a test: the escapes go, the layout stays.
    assert!(with.contains("$ telepy ls\n  NAME       HEALTH  LATENCY") && !with.contains('\x1b'), "{with}");
    assert!(with.contains("  2 tunnels, 2 online"), "{with}");
    // 多行指令的範例：輸出裡自己帶指令，不重複印 `<tunnel>` 那幾行。/ A several-command example: its output carries the commands.
    assert!(with.contains("$ telepy lan map office-pi") && !with.contains("telepy lan map <tunnel>"), "{with}");
    // 沒有輸出的範例：在輸出的位置說一次執行會看到什麼；不加 --output 就不說。/ An example without output says what a run shows, only with --output.
    let none: Vec<&Example> = EXAMPLES.iter().filter(|e| e.id == "ssh").collect();
    let shell = quiet_text("shell").unwrap();
    assert!(render("x", "", &none, None, true, None).contains(&format!("$ telepy ssh <tunnel>\n  {shell}")), "{}", render("x", "", &none, None, true, None));
    assert!(!render("x", "", &none, None, false, None).contains(shell));
    let wrapped = render("x", "", &none, Some(40), true, None);
    assert!(wrapped.lines().all(|l| l.contains("$ telepy") || crate::tapi::visible_width(l) <= 40), "the sentence wraps to the width: {wrapped}");
}

/// 每個範例都說得出一次執行會看到什麼：有範例輸出，或 `QUIET` 裡的一種——不會兩個都有，也不會都沒有。
/// Every example says what a run shows: sample output, or one kind from `QUIET`; never both and never neither.
#[test]
fn every_example_has_output_or_says_why_not() {
    for ex in EXAMPLES {
        if ex.output.is_empty() {
            assert!(quiet_text(ex.quiet).is_some(), "{}: no output and no known quiet kind ({:?})", ex.id, ex.quiet);
        } else {
            assert_eq!(ex.quiet, "", "{}: it has output, so no quiet kind", ex.id);
        }
    }
    let mut ids: Vec<&str> = QUIET.iter().map(|(id, _)| *id).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "quiet kinds are unique");
    for (id, text) in QUIET {
        assert!(id.chars().all(|c| c.is_ascii_lowercase()), "{id}: a translation key");
        assert!(text.ends_with('.') && !text.contains('\n'), "{id}: one sentence");
        assert!(EXAMPLES.iter().any(|e| e.quiet == *id), "{id}: no example uses it");
    }
}

/// 隨便幾個字找得到要的那一個，而且排在最前面幾個。/ Everyday words find the one that is meant, among the first few.
#[test]
fn a_search_puts_the_example_that_is_meant_first() {
    for (typed, want) in [("port", "forward"), ("copy folder", "scp"), ("socks", "forwardSocks"), ("wake", "lanWake"), ("Token CI", "ciEnv"), ("tunnels", "ls")] {
        let words: Vec<String> = typed.split(' ').map(str::to_string).collect();
        let ids: Vec<&str> = search(&words).iter().map(|e| e.id).take(5).collect();
        assert!(ids.contains(&want), "{typed}: {ids:?}");
    }
    assert!(search(&["no".into(), "such-words".into()]).is_empty());
}

/// 給人看的樣子：填自己的名字、說要什麼；給腳本的樣子一字不變。/ For people the names are filled in and needs are said; for scripts nothing changes.
#[test]
fn for_people_the_names_are_filled_in() {
    let known = crate::complete::Known { tunnels: vec![crate::complete::Tunnel { id: 1, name: "my-nas".into(), ..Default::default() }], ..Default::default() };
    let own = mine::Mine::of(&known);
    let found: Vec<&Example> = EXAMPLES.iter().filter(|e| e.id == "ssh" || e.id == "sshAccount").collect();
    let people = render("x", "", &found, Some(60), false, Some(&own));
    assert!(people.contains(" · SSH key\n") && people.matches("(telepy keys add)").count() == 1 && people.contains("$ telepy ssh my-nas\n") && people.contains("my-nas@<account> --"), "{people}");
    assert!(people.ends_with("\nThe names are your own; replace what is still in <…>.\n"), "{people}");
    let sample = |own| render("x", "", &EXAMPLES.iter().filter(|e| e.id == "status").collect::<Vec<_>>(), None, true, own);
    assert!(sample(Some(&own)).contains("sample run") && !sample(None).contains("sample run"));
    let script = render("x", "", &found, Some(60), false, None);
    assert!(script.contains("$ telepy ssh <tunnel>\n") && !script.contains("SSH key") && !script.contains("your own"), "{script}");
    let unknown = render("x", "", &found, Some(60), false, Some(&mine::Mine::default()));
    assert!(unknown.contains("telepy ls` has run"), "{unknown}");
}

/// 標籤只給一般的登入沒有的，怎麼拿到各有一句：登入時可以勾的、指令自己會去要的，和不是權限的。
/// Only what an ordinary sign-in doesn't bring gets a tag, and each kind has its own sentence on how to get it: ticked
/// when signing in, asked for by the command itself, or no permission at all.
#[test]
fn what_a_sign_in_lacks_is_tagged_and_how_to_get_it_is_said() {
    for ex in EXAMPLES {
        for need in ex.needs {
            let comes = crate::DEFAULT_SCOPE.split(' ').any(|s| s == *need) && !crate::OPTIONAL_DEFAULT_SCOPES.contains(need);
            assert_eq!(render::tag(need).is_none(), comes, "{}: {need}", ex.id);
        }
    }
    let told = |ids: &[&str]| render("x", "", &EXAMPLES.iter().filter(|e| ids.contains(&e.id)).collect::<Vec<_>>(), None, false, Some(&nobody()));
    for (ids, said) in [
        (&["ssh"][..], "SSH key: yours has to be in Telepy (telepy keys add)."),
        (&["join"], "tunnels:join: tick it when you sign in (telepy login)."),
        (&["join", "lanScan"], "network:scan, tunnels:join: tick them when you sign in (telepy login)."),
        (&["shareAdd"], "tunnels:share: the command signs you in again to ask for it; tick it on the approval page."),
        (&["rm", "shareAdd"], "tunnels:delete, tunnels:share: the command signs you in again to ask for them; tick them on the approval page."),
    ] {
        let text = told(ids);
        assert!(text.lines().any(|l| l == said), "{ids:?}: {text}");
    }
}

// ---------------------------------------------------------------- 範例的一頁 / an example's page

fn nobody() -> mine::Mine {
    mine::Mine::of(&crate::complete::Known::default())
}

fn bare(line: &str) -> String {
    crate::tapi::strip_ansi(line)
}

/// 產生的資料讀得懂、每個範例都有：一條路，每一行指令的幾片，而且那幾片接起來就是那一行。
/// The generated data can be read and covers every example: a path, the pieces of every command line, and those pieces
/// joined give the line back.
#[test]
fn every_example_is_explained() {
    let known = explain::parse().expect("explain.gen.json can be read");
    for ex in EXAMPLES {
        let (path, what) = known.path_of(ex).unwrap_or_else(|| panic!("{}: no path", ex.id));
        assert!(path.nodes.len() >= 2 && path.links.len() + 1 == path.nodes.len() && !what.get().is_empty(), "{}", ex.id);
        // 圖就畫在指令正上方：圖上與那一句裡的每個數字，都要是這個範例的指令裡有的。
        // The picture sits right above the command: every number in it and in its sentence has to be one of this example's command.
        let shown = format!("{} {}", path.nodes.iter().filter_map(|n| n.port.as_deref()).collect::<Vec<_>>().join(" "), what.get());
        for number in shown.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()) {
            let own = |l: &&str| l.split(|c: char| !c.is_ascii_digit()).any(|n| n == number);
            assert!(ex.topic != "forward" || ex.lines.iter().any(own), "{}: {number} is in its picture but not in its command", ex.id);
        }
        for (i, line) in ex.lines.iter().enumerate() {
            let pieces = known.pieces_of(ex, i).unwrap_or_else(|| panic!("{}: line {i} has no pieces (run UPDATE_CLI_EXAMPLES=1 in src/frontend)", ex.id));
            let joined: String = pieces.iter().map(|p| format!("{}{}", if p.space { " " } else { "" }, p.text)).collect();
            assert_eq!(joined, line.split_whitespace().collect::<Vec<_>>().join(" "), "{}", ex.id);
            assert!(!line.starts_with("telepy ") || pieces.iter().any(|p| p.label.is_some()), "{}: a telepy line with nothing explained", ex.id);
        }
    }
}

/// 清單照主題分組：同一個主題的範例要排在一起（標題放在它第一個範例前面）。
/// The list is grouped by topic: a topic's examples have to sit together (its title goes before its first example).
#[test]
fn a_topics_examples_sit_together() {
    let mut seen: Vec<&str> = Vec::new();
    for ex in EXAMPLES {
        if seen.last() != Some(&ex.topic) {
            assert!(!seen.contains(&ex.topic), "{} is apart from the other {} examples", ex.id, ex.topic);
            seen.push(ex.topic);
        }
    }
    assert_eq!(seen, TOPICS.iter().map(|t| t.id).collect::<Vec<_>>(), "in the order of the topics");
}

/// 每個範例的那一頁，在各種大小的視窗、三種語言、有沒有顏色：不比視窗寬、不比視窗高，最後一行是按鍵。
/// Every example's page at every window size, in the three languages, with and without colour: never wider than the
/// window nor taller, and its last line is the keys.
#[test]
fn every_page_fits_its_window() {
    use crate::mascot::Paint;
    let own = nobody();
    for lang in crate::lang::Lang::ALL {
        let _speaking = crate::lang::Speaking::now(lang);
        for ex in EXAMPLES {
            for (cols, lines) in [(20, 24), (28, 10), (40, 2), (44, 20), (60, 5), (80, 24), (80, 9), (100, 30), (132, 50)] {
                for paint in [Paint::Mono, Paint::TrueColor] {
                    let look = crate::pick::Look { paint, basic: false };
                    let (mut top, mut end) = (0, usize::MAX);
                    for scroll in [&mut top, &mut end] {
                        let f = page::frame(ex, &own, scroll, cols, lines, look);
                        assert!(f.lines.len() <= lines && f.hidden, "{} at {cols} x {lines}: {} lines", ex.id, f.lines.len());
                        for l in &f.lines {
                            assert!(crate::table::width(&bare(l)) < cols, "{} at {cols} x {lines} in {lang:?}: {:?}", ex.id, bare(l));
                            assert!(paint != Paint::Mono || !l.contains('\u{1b}'), "{}: colour without colour: {l:?}", ex.id);
                        }
                        assert!(bare(f.lines.last().unwrap()).contains("Esc"), "{} at {cols} x {lines}: the way out is always there: {:?}", ex.id, f.lines.last());
                    }
                    assert!(end < 10_000, "{}: scrolling stops at the end", ex.id);
                }
            }
        }
    }
}

/// 一頁上有什麼：這類指令走哪條路（放得下橫著畫，放不下一站一行）、指令每一段是什麼、執行起來的樣子。
/// What a page holds: the path such commands take (across when it fits, a stop a line when not), what each part of the
/// command is, and what a run shows.
#[test]
fn a_page_shows_the_path_the_parts_and_a_run() {
    let own = nobody();
    let look = crate::pick::Look { paint: crate::mascot::Paint::Mono, basic: false };
    let of = |id: &str| EXAMPLES.iter().find(|e| e.id == id).unwrap();
    let page = |id: &str, cols: usize| page::frame(of(id), &own, &mut 0, cols, 40, look).lines.iter().map(|l| l.trim_end().to_string()).collect::<Vec<_>>();
    let wide = page("forward", 100);
    assert!(wide[0].starts_with("  Port forwarding › Forward a port  ") && wide[0].ends_with("  2 / 7") && page::place(of("forward")) == (2, 7), "{wide:?}");
    assert_eq!(wide[2], "  Your computer :8080 ══ Telepy ══▶ Device ────▶ localhost :80", "{wide:?}");
    assert_eq!(wide[3], "  starts here", "{wide:?}");
    let at = wide.iter().position(|l| l.starts_with("  $ telepy forward")).unwrap();
    assert_eq!(wide[at..at + 4], ["  $ telepy forward <tunnel>@<account> localhost:80 --local 8080", "    telepy forward      forward one port", "    <tunnel>@<account>  device @ account", "    localhost:80        target, seen from the device"], "{wide:?}");
    assert!(wide.iter().any(|l| l == "  What a run shows") && wide.last().unwrap().contains("←→ previous / next") && wide.last().unwrap().contains("Enter print it"), "{wide:?}");
    // 每個範例畫的是它自己的數字；一次轉好幾個埠的沒有「那一組」，只畫方向。
    // Each example draws its own numbers; one that forwards several ports has no single set, and draws the direction only.
    assert_eq!(page("forwardLan", 100)[2], "  Your computer :8443 ══ Telepy ══▶ Device ────▶ 192.168.1.1 :443");
    assert_eq!(page("forwardMany", 100)[2..4], ["  Your computer ══ Telepy ══▶ Device", "  starts here"]);
    assert!(wide.iter().any(|l| l == "  The output is from a sample run; yours has your own names in it."), "{wide:?}");
    // 往回的那一種：箭頭朝著你的電腦，先開始的是裝置。/ The kind that comes back: the arrow points at your computer, and the device starts.
    let back = page("forwardRemote", 100);
    assert_eq!(back[2..4], ["  Your computer :3000 ◀══ Telepy ══ Device :9000", "                                    starts here"], "{back:?}");
    // 放不下：一站一行往下。/ Without the room: a stop a line, downwards.
    let narrow = page("forwardRemote", 30);
    assert_eq!(narrow[2..6], ["Your computer :3000", "  ▲", "  │ Telepy", "Device :9000  starts here"], "{narrow:?}");
    // 自己的名稱填進去，逐段說明裡也是。/ The person's own names are filled in, in the legend too.
    let known = crate::complete::Known { tunnels: vec![crate::complete::Tunnel { id: 1, name: "my-nas".into(), ..Default::default() }], ..Default::default() };
    let mine = mine::Mine::of(&known);
    let filled: Vec<String> = page::frame(of("forward"), &mine, &mut 0, 100, 40, look).lines;
    assert!(filled.iter().any(|l| l.contains("$ telepy forward my-nas")) && filled.iter().any(|l| l.trim_start().starts_with("my-nas") && l.contains("device")), "{filled:?}");
}
