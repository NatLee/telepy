//! 從選單選完、開始之前的那一頁（`settings.rs`）：哪些指令有、各有哪些設定、預設是什麼。只有剛從選單選出來的才會看到；
//! 直接打完整的指令、腳本都跟以前一樣馬上做。已經在指令上說了的那一項不再列出來；沒有東西可以說就不出現。
//!
//! The page between a pick from a menu and the start (`settings.rs`): which commands have one, with which settings and
//! defaults. Only a pick from a menu leads to it; a command typed in full, or a script, starts at once as before. What the
//! command line already said is not listed again, and with nothing left to say there is no page.

use super::*;
use crate::settings::{self, Choice, Page, Setting};

fn choice(text: impl Into<String>, note: impl Into<String>, words: &[&str]) -> Choice {
    Choice { text: text.into(), note: note.into(), words: words.iter().map(|w| w.to_string()).collect(), ..Choice::default() }
}

/// 選好的東西（`first`：裝置、目的地…）加上這一頁選的，印出完整的指令，回傳它的參數。None = Esc：回前面那張選單再選。
/// `typed` 的意思跟 [`choose::say_line`] 一樣。
/// What was picked (`first`: a device, a destination…) with what this page adds: prints the full command and returns its
/// arguments. None = Esc: back to the menu before it. `typed` means what it does in [`choose::say_line`].
pub(super) fn settle(tunnels: &[Value], path: &[&str], typed: Option<&str>, first: &[choose::Said], who: &str, settings: Vec<Setting>) -> Result<Option<Cmd>> {
    let line = |more: &[String]| {
        let words: Vec<choose::Said> = first.iter().cloned().chain(more.iter().cloned().map(choose::Said::Word)).collect();
        choose::line(tunnels, path, typed, &words)
    };
    let command = format!("telepy {}", path.join(" "));
    let page = (!settings.is_empty()).then(|| Page::new(format!("{command} › {who}"), command, settings, |more| line(more).shown.ok()));
    on_page(line, page)
}

/// 出這一頁（沒有的就不出）、印出整條指令、把那一行讀回來：印的與跑的就是同一份。`line` = 加上這些字的那一行。None = Esc。
/// Show the page (when there is one), print the full command and read that line back: what is printed is what runs.
/// `line` = the line with these words added. None = Esc.
pub(super) fn on_page(line: impl Fn(&[String]) -> choose::Line, page: Option<Page>) -> Result<Option<Cmd>> {
    let more = match page.map(settings::ask).transpose()? {
        None => Vec::new(),
        Some(Some(words)) => words,
        Some(None) => return Ok(None),
    };
    let line = line(&more);
    match &line.shown {
        Ok(text) => choose::print_line(text),
        Err(why) => ui::say(ui::Mark::Warn, why),
    }
    line.parse().map(Some)
}

fn list(nets: &[vpn::Net]) -> String {
    nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(ts!(", "))
}

/// 打的那一行已經有這個旗標了（值剛好等於預設也算：再加一次會重複）。
/// Whether the typed line already has this flag (its value being the default counts too: added again it would be there twice).
pub(super) fn said(flags: &[&str]) -> bool {
    said_in(&crate::launch::typed(), flags)
}

fn said_in(line: &[String], flags: &[&str]) -> bool {
    line.iter().any(|w| flags.iter().any(|f| w == f || w.strip_prefix(f).is_some_and(|rest| rest.starts_with('=') || !f.starts_with("--"))))
}

/// 一次最多列這麼多個網段讓人單獨選。/ At most this many networks are offered one by one.
const NETS_MAX: usize = 4;

/// `telepy vpn`：什麼流量走裝置、用不用裝置上的載體、要不要只試連。`named` = 網段已經打在指令上；`nets` = Telepy 知道的
/// 裝置網段，`mine` = 其中這台電腦自己也在的。預設是全部流量。只要裝置的網段（`--lan-only`）、Telepy 卻一個也不知道時沒有
/// 這一頁：開始不了，接著就會說要怎麼指定。
/// `telepy vpn`: which traffic goes through, whether the device's carrier is used, whether to only try it. `named` = the
/// networks were typed; `nets` = the device's networks Telepy knows, `mine` = those this computer is on as well. The
/// default is everything. With only the device's networks wanted (`--lan-only`) and none known there is no page: it can't
/// start, and how to name one is said next.
pub(super) fn vpn(a: &VpnArgs, named: bool, over_proxy: bool, nets: &[vpn::Net], mine: &[vpn::Net]) -> Vec<Setting> {
    if a.lan_only && nets.is_empty() {
        return Vec::new();
    }
    // `--keep-ipv6` 只有全部流量才有意義：打了它就是說了要全部。/ `--keep-ipv6` only means something with everything: typing it says everything.
    let said = a.all || a.lan_only || named || a.keep_ipv6;
    let mut out = Vec::new();
    if !said {
        let rest = if mine.is_empty() {
            tr!("{}. Everything else, websites too, stays on your own network.", list(nets))
        } else {
            tr!("{}. Everything else stays on your own network. This computer is on {} too, so there only the machines Telepy knows go through.", list(nets), list(mine))
        };
        let all = if mine.is_empty() {
            ts!("Websites see the device's address. The network you are on and the connection to Telepy stay as they are.").to_string()
        } else {
            tr!("Websites see the device's address. This computer is on {} too, so there only the machines Telepy knows go through.", list(mine))
        };
        // 預設就是 `--all`：不必寫，但旗標照樣看得到（擁有者要的）。不知道裝置有哪些網段時只有它。
        // The default is `--all`: it needs no words, and the flag is in sight all the same (the owner's wish). With no
        // network of the device known, it is the only one.
        let mut choices = vec![choice(format!("{} --all", ts!("everything")), all, &[])];
        if !nets.is_empty() {
            choices.push(choice(ts!("the networks behind it"), rest, &["--lan-only"]));
        }
        // 這台電腦自己也在的那幾段不單獨列：指名的是整段導走，會切斷自己的區網；要的人自己打。
        // The ones this computer is on as well are not offered alone: a named network is routed whole, which would cut this
        // computer's own; whoever wants that types it.
        if nets.len() > 1 {
            choices.extend(nets.iter().filter(|n| !mine.contains(n)).take(NETS_MAX).map(|n| choice(tr!("only {n}"), ts!("Everything else stays on your own network."), &[&n.to_string()])));
        }
        out.push(Setting::new(ts!("What goes through"), choices).typed("<network>"));
    }
    if !a.carrier && !a.no_carrier && !over_proxy {
        out.push(Setting::new(
            ts!("Telepy's carrier"),
            vec![
                choice(ts!("used if the device has it"), ts!("A small Telepy program there, so ping and UDP work too. It runs only while the VPN does."), &[]),
                choice(ts!("not used"), ts!("Only TCP, through the device's own SSH server: no ping, no UDP."), &["--no-carrier"]),
            ],
        ));
    }
    if !a.check {
        out.push(Setting::new(
            ts!("Only try it"),
            vec![
                choice(ts!("no"), ts!("It starts, and runs until you press Ctrl+C. It needs admin rights on this computer and may ask for them."), &[]),
                choice(ts!("yes"), ts!("Shows what would go through and tries the device's network. No admin rights needed."), &["--check"]),
            ],
        ));
    }
    out
}

/// `telepy forward`：這台電腦上用哪個 port、要不要順便打開瀏覽器。`port` = 要連到的那個。
/// `telepy forward`: which port on this computer, and whether to open the browser as well. `port` = the one to reach.
pub(super) fn forward(a: &ForwardArgs, port: u16) -> Vec<Setting> {
    let mut out = Vec::new();
    if a.local.is_none() {
        let first = forward::suggest_local(port);
        let note = if first == port { ts!("The same number as there, or the next free one.") } else { ts!("10000 is added to a port below 1024, which some systems keep for admins; the next free one if it is taken.") };
        out.push(Setting::new(ts!("Port on this computer"), vec![choice(first.to_string(), note, &[])]).typed("--local <port>"));
    }
    // 不是網頁的 port（資料庫、VNC）沒有東西可以開。/ A port that serves no page (a database, VNC) has nothing to open.
    if !a.open && forward::local_url(port, port, a.https).is_some() {
        out.push(Setting::new(ts!("Open it in your browser"), vec![choice(ts!("no"), ts!("The address is printed once it works."), &[]), choice(ts!("yes"), ts!("As soon as it works."), &["--open"])]));
    }
    out
}

/// `telepy proxy`：這台電腦上的 port、要不要開一個用它的瀏覽器。/ `telepy proxy`: the port on this computer, and whether to open a browser that uses it.
pub(super) fn proxy(a: &ProxyArgs, port_said: bool) -> Vec<Setting> {
    let mut out = Vec::new();
    if !port_said {
        out.push(
            Setting::new(
            ts!("Port on this computer"),
            vec![choice(proxy::PORT.to_string(), ts!("Set your browser's or app's proxy to 127.0.0.1 and this port."), &[]), choice(ts!("any free one"), ts!("The number is printed once it runs."), &["--port", "0"])],
        ).typed("--port <port>"));
    }
    if a.browser.is_none() {
        out.push(Setting::new(
            ts!("Open a browser that uses it"),
            vec![choice(ts!("no"), ts!("Only what you point at the proxy goes through the device."), &[]), choice(ts!("yes"), ts!("Chrome, Edge, Brave or Chromium, with a profile of its own: your everyday browser is untouched."), &["--browser"])],
        ));
    }
    out
}

/// 沒說網段時會掃的那些，照伺服器的規則（`lan::Network::narrowed`、`is_scannable`）：只有私有網段，比 /22 大的只掃裝置
/// 所在的 /24。/ What a scan with no network named goes over, by the server's rules (`lan::Network::narrowed`,
/// `is_scannable`): private networks only, and of one larger than a /22 the /24 the device is in.
pub(super) fn scan_nets(endpoint_lan: &Value) -> Vec<vpn::Net> {
    let scannable = |ip: &std::net::Ipv4Addr| ip.is_private() || matches!(ip.octets(), [100, second, ..] if (64..128).contains(&second));
    let mut out: Vec<vpn::Net> = endpoint_lan
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let ip = n.at("ip").as_str()?.parse().ok().filter(scannable)?;
            let prefix = u8::try_from(n.at("prefix").as_u64()?).ok().filter(|p| *p <= 32)?;
            Some(vpn::Net::new(ip, if prefix < 22 { 24 } else { prefix }))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `telepy lan scan`：掃哪些網段、哪些 port、會不會讀網頁。`nets` = 沒說的時候會掃的（[`scan_nets`]）。
/// `telepy lan scan`: which networks and ports, and whether web pages are read. `nets` = what it goes over when not told ([`scan_nets`]).
pub(super) fn scan(subnets: &[String], ports: &[u16], no_identify: bool, nets: &[vpn::Net]) -> Vec<Setting> {
    let mut out = Vec::new();
    if subnets.is_empty() {
        let note = if nets.is_empty() { String::new() } else { list(nets) };
        let mut choices = vec![choice(ts!("the device's own networks"), note, &[])];
        if nets.len() > 1 {
            choices.extend(nets.iter().take(NETS_MAX).map(|n| choice(tr!("only {n}"), "", &["--subnet", &n.to_string()])));
        }
        out.push(Setting::new(ts!("Where to look"), choices).typed("--subnet <network>"));
    }
    if ports.is_empty() {
        out.push(Setting::new(ts!("Ports to try"), vec![choice(ts!("the usual ones"), ts!("Telepy's own list: SSH, web, file sharing, remote desktops, printers and more."), &[])]).typed("--ports <port,port>"));
    }
    if !no_identify {
        out.push(Setting::new(
            ts!("Read web pages found"),
            vec![choice(ts!("yes"), ts!("One request to each open web port: its title often tells which router, printer or NAS it is."), &[]), choice(ts!("no"), ts!("No page is read: fewer machines are recognised, and pages have no title."), &["--no-identify"])],
        ));
    }
    out
}

/// `telepy recordings play`：播多快、停頓最多幾秒。/ `telepy recordings play`: how fast, and how long a pause may be.
pub(super) fn play(speed_said: bool, idle_said: bool) -> Vec<Setting> {
    let mut out = Vec::new();
    if !speed_said {
        let faster = ["2", "4", "8"].map(|x| choice(tr!("{x} times as fast"), "", &["--speed", x]));
        out.push(Setting::new(ts!("Speed"), std::iter::once(choice(ts!("as it was typed"), "", &[])).chain(faster).collect()).typed("--speed <times>"));
    }
    if !idle_said {
        out.push(Setting::new(ts!("Pauses"), vec![choice(tr!("{} seconds at most", cast::IDLE_LIMIT), ts!("Longer ones are cut short."), &[]), choice(ts!("as long as they were"), "", &["--idle-limit", "0"])]).typed("--idle-limit <seconds>"));
    }
    out
}

#[cfg(test)]
mod tests;
