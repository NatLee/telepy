//! `telepy sftp` 自己的提示：系統的 ssh 登入一次，之後的指令都走那一條連線；傳檔就是 `telepy scp` 的那一套（`crate::xfer`）。
//! 什麼時候輪到它、什麼時候照舊交給系統的 `sftp`，在 `cmd/ssh.rs`。
//!
//! 終端機、ssh 的連線、訊號，三件事各有一個主人：[`prompt`]（模式與那一行）、`xfer::Session`、[`Now`]（訊號來的時候在做什麼）。
//!
//! `telepy sftp`'s own prompt: the system's ssh signs in once, every command uses that one connection, and copying is
//! `telepy scp`'s own engine (`crate::xfer`). When it is used and when the system's `sftp` is: `cmd/ssh.rs`.
//!
//! The terminal, ssh's connection and the signals each have one owner: [`prompt`] (the mode and the line), `xfer::Session`,
//! and [`Now`] (what was going on when a signal came).
//!
//! - `words.rs`：打的那一行是什麼意思、名稱怎麼寫 / what a typed line means, how a name is written
//! - `line.rs`、`prompt.rs`：正在打的那一行、它在終端機上 / the line being typed, and that line on the terminal
//! - `tab.rs`：Tab 補什麼 / what Tab completes to
//! - `orders.rs`：每個指令做的事 / what each command does
//! - `says.rs`：`ls`、`df`、`help` 印的 / what `ls`, `df` and `help` print
//! - `local.rs`：這台電腦的路徑 / paths on this computer

pub mod line;
mod local;
mod orders;
mod prompt;
mod says;
mod tab;
pub mod words;

use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use telepy_carrier::Locked;

use self::line::{Line, Prompt};
use self::orders::{After, Orders};
use self::prompt::{Ahead, Heard, Mode, Terminal};
use self::words::Name;
use crate::signals::{self, leave, Stop, Why};
use crate::ui::{self, Mark};
use crate::xfer::link::Life;
use crate::xfer::paths::Place;
use crate::xfer::{self, End, Halter, PipesOnlyFail, Session};
use crate::{color, picture};

/// 連到哪裡、訊息裡怎麼寫它。/ Where it connects, and how messages write that.
pub struct To {
    pub device: String,
    pub account: String,
    /// 換成系統的 `sftp` 時要打的那個字。/ The word to type when going over to the system's `sftp`.
    pub typed: String,
}

/// 現在在做什麼：同一個訊號在不同的時候意思不一樣。/ What is going on now: the same signal means different things at different times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum State {
    /// ssh 在登入。/ ssh is signing in.
    Signing,
    Typing,
    Running,
    /// 這台電腦的 shell 在用終端機（`!command`）。/ This computer's shell has the terminal (`!command`).
    Outside,
}

struct Now {
    state: AtomicU8,
    /// 指令跑到一半被要求結束：收拾好就走。/ Asked to end in the middle of a command: leave once things are put right.
    leaving: Mutex<Option<Stop>>,
}

impl Now {
    fn is(&self, state: State) {
        self.state.store(state as u8, Ordering::SeqCst);
    }

    fn state(&self) -> State {
        match self.state.load(Ordering::SeqCst) {
            n if n == State::Typing as u8 => State::Typing,
            n if n == State::Running as u8 => State::Running,
            n if n == State::Outside as u8 => State::Outside,
            _ => State::Signing,
        }
    }
}

/// 被要求結束時，跑到一半的指令最多等它收拾多久。/ How long a command cut short is given to put things right when the program is asked to end.
const GOODBYE_MAX: Duration = Duration::from_secs(12);

/// ssh 結束（它在問密碼的話終端機先收回來），終端機照原樣，照那個訊號走。/ ssh ended (asking for a password it has the terminal, which is taken back first), the terminal as it was, and out by that very signal.
fn goodbye(life: &Life, stop: Stop) -> ! {
    life.end();
    prompt::set(Mode::Before);
    leave(Why::Signal(stop))
}

/// 從登入到離開；回傳結束碼。`ssh` = 登入並打開裝置 SFTP 的那個指令，參數都給好了。
/// From signing in to leaving; returns the exit code. `ssh` = the command that signs in and opens the device's SFTP, its arguments complete.
pub fn run(to: &To, ssh: Command) -> Result<i32> {
    let _quiet = PipesOnlyFail::now();
    let _terminal = Terminal::remembered();
    let (life, halter) = (Arc::new(Life::default()), Arc::new(Halter::default()));
    let now = Arc::new(Now { state: AtomicU8::new(State::Signing as u8), leaving: Mutex::new(None) });
    let (line, stops, at) = (life.clone(), halter.clone(), now.clone());
    signals::watch(move |stop| match (at.state(), stop) {
        // 先清鍵盤再叫它停：它一停提示就回來了，那之後打的是下一行，不能清掉。
        // The keyboard first, then the stop: once it stops the prompt is back, and what is typed from there on is the next line, not to be given up.
        (State::Running, Stop::CtrlC) => {
            prompt::forget_waiting();
            stops.press();
        }
        // 提示上的 Ctrl+C 是一個按鍵；`!command` 的是給那個指令的。/ At the prompt Ctrl+C is a key; during a `!command` it is meant for that command.
        (State::Typing | State::Outside, Stop::CtrlC) => {}
        (State::Running, stop) => {
            *at.leaving.locked() = Some(stop);
            stops.press();
            std::thread::sleep(GOODBYE_MAX);
            goodbye(&line, stop)
        }
        (state, stop) => {
            // 停住的時候被結束：畫面是 shell 的，不印。/ Ended while stopped: the screen is the shell's, and nothing is printed.
            if state == State::Typing && ui::in_front() {
                picture::prompt("\n", None);
            }
            goodbye(&line, stop)
        }
    });
    let session = match Session::open(ssh, &life, &halter) {
        Ok(session) => session,
        Err(ended) => {
            let end = xfer::not_connected(ended, |code| tr!("ssh ended before the device answered (exit code {code})."))?;
            return Ok(match end {
                End::Code(code) => code,
                End::NoSftp => {
                    ui::say(Mark::Bad, &tr!("This device has no SFTP. `telepy scp` copies to and from it with an older protocol, and `telepy ssh {}` opens a shell.", to.typed));
                    255
                }
            });
        }
    };
    // 登入之後才開，理由同 `xfer::copy`。/ Only once signed in, for the reason given in `xfer::copy`.
    ui::speak_apart();
    now.is(State::Running);
    prompt::set(Mode::Running);
    prompt::watch_stops();
    let code = talk(to, &session, &now, &halter, &life)?;
    prompt::set(Mode::Before);
    session.close();
    Ok(code)
}

fn lost() -> i32 {
    ui::say(Mark::Bad, ts!("The connection to the device was lost."));
    255
}

/// 提示與指令，一直到離開。/ The prompt and its commands, until it is left.
fn talk(to: &To, session: &Session, now: &Now, halter: &Halter, life: &Life) -> Result<i32> {
    // 走得了的地方：指令跑完、被要求結束過。/ Where it can leave: a command is over and it was asked to end meanwhile.
    let asked_to_end = || if let Some(stop) = now.leaving.locked().take() { goodbye(life, stop) };
    let home = match session.ask(session.far().real(".")) {
        Some(Ok(home)) => home,
        Some(Err(_)) if session.is_over() => return Ok(lost()),
        // 說不出自己在哪裡的裝置：從根目錄開始，路徑都寫完整的。/ A device that can't say where it is: begin at the top, with every path written in full.
        Some(Err(_)) => "/".into(),
        None => {
            asked_to_end();
            goodbye(life, Stop::CtrlC)
        }
    };
    ui::tell(color::PLAIN, &tr!("Connected to {} as {}. `help` lists the commands, `exit` leaves.", crate::clean::line(&to.device), crate::clean::line(&to.account)));
    let mut orders = Orders { session, now, device: &to.device, typed: &to.typed, place: Place { folder: home.clone(), home } };
    let (mut line, mut ahead) = (Line::default(), Ahead::default());
    loop {
        let prompt = Prompt { device: to.device.clone(), folder: orders.place.shown(&orders.place.folder) };
        now.is(State::Typing);
        let heard = prompt::read(&mut line, &mut ahead, &prompt, || session.is_over() && !life.was_ended(), |before, blank| tab::look(session, &orders.place, before, blank));
        halter.reset();
        now.is(State::Running);
        prompt::set(Mode::Running);
        let text = match heard? {
            Heard::Line(text) => text,
            Heard::Leave => return Ok(0),
            Heard::Lost => return Ok(lost()),
        };
        let after = match words::parse(&text, cfg!(windows)) {
            Ok(None) => After::GoOn,
            Ok(Some(asked)) => {
                // 給 `!command` 打的字是它的，留在終端機裡。/ What is typed for a `!command` is meant for that one, and stays in the terminal.
                if asked.name != Name::Shell {
                    ahead.take_in()?;
                }
                orders.run(&asked)
            }
            Err(wrong) => {
                ui::say(Mark::Bad, &wrong.said(&to.typed));
                After::GoOn
            }
        };
        asked_to_end();
        match after {
            After::GoOn => {}
            After::Leave => return Ok(0),
            After::Lost { said } => return Ok(if said { 255 } else { lost() }),
        }
        // Ctrl+C 之前先打好的，是給那個沒做完的指令之後用的：不要了。/ What was typed before the Ctrl+C was meant for after the command that was stopped: it is given up.
        if halter.pressed() {
            ahead.forget();
        }
    }
}
