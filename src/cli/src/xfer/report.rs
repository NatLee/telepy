//! 傳完（或沒傳成）之後說什麼。/ What is said once the copy is over, or did not work out.

use std::time::Duration;

use super::list::{Failed, Found};
use super::one::{Halt, Made};
use super::route::Way;
use super::screen::{clip_left, Screen};
use super::{Job, Went};
use crate::cmd::size_and_time;
use crate::lang::noun;
use crate::ui::{self, Mark};
use crate::{clean, color};

/// 沒傳成的最多列幾個。/ How many of those not copied are listed at most.
const LISTED: usize = 20;

pub struct Report {
    /// 傳到哪裡了。/ Where it went.
    to: String,
    copied: usize,
    all: usize,
    bytes: u64,
    took: Duration,
    failed: Vec<Failed>,
    halted: Option<Halt>,
}

impl Report {
    pub fn of<P>(to: String, screen: &Screen, found: Found<P>, went: Result<(Made, Went), Halt>) -> Report {
        // 數的時候就知道不行的也算在「幾個裡面」。/ Those known to fail while counting are among the number as well.
        let all = found.files.len().saturating_add(found.failed.len());
        let mut failed = found.failed;
        let (copied, halted) = match went {
            Ok((made, went)) => {
                failed.extend(made.failed);
                failed.extend(went.failed);
                (went.copied, went.halted)
            }
            Err(halt) => (0, Some(halt)),
        };
        Report { to, copied, all, bytes: screen.bytes(), took: screen.took(), failed, halted }
    }

    /// 說結果，回結束碼。`left` = 收不掉的暫存檔，`half` = 直接寫到一半的；`ssh` = ssh 的結束碼。
    /// Says how it went and returns the exit code. `left` = temporary files that stay, `half` = those written in place and cut short; `ssh` = ssh's exit code.
    pub fn said(self, job: &Job, left: &[String], half: &[String], ssh: Option<i32>) -> i32 {
        let from = match job.froms.as_slice() {
            [one] if job.way == Way::Up => one.clone(),
            [one] => format!("{}:{one}", job.device),
            many => ui::count(many.len(), noun::ITEM),
        };
        let (from, to) = (clean::line(&from).into_owned(), clean::line(&self.to).into_owned());
        let size = size_and_time(self.bytes, self.took);
        let mut listed = true;
        match (self.halted, self.failed.as_slice()) {
            (Some(halt), _) => {
                let why = match halt {
                    Halt::Lost => ts!("The connection to the device was lost."),
                    Halt::FullThere => ts!("The device's disk is full."),
                    Halt::FullHere => ts!("This computer's disk is full."),
                };
                let stands = if self.all == 1 { ts!("The file was not copied.").to_string() } else { tr!("{} of {} files were copied.", self.copied, self.all) };
                ui::say(Mark::Bad, &format!("{why} {stands}"));
            }
            (None, []) if self.all == 1 => ui::say_by(Mark::Ok, "scp", &tr!("{from} → {to} ({size})")),
            (None, []) => ui::say_by(Mark::Ok, "scp", &tr!("{from} → {to} ({files}, {size})", files = ui::count(self.copied, noun::FILE))),
            // 只有一個，而且沒成：一句話說完。/ Only one, and it failed: one sentence says it all.
            (None, [one]) if self.all == 1 => {
                ui::say(Mark::Bad, &tr!("{from} was not copied: {}", one.why));
                listed = false;
            }
            (None, _) if self.copied == 0 => ui::say_by(Mark::Bad, "scp", &tr!("{from} → {to}: nothing was copied.")),
            (None, _) => {
                let files = noun::FILE.after(&tr!("{} of {}", self.copied, self.all), false);
                ui::say_by(Mark::Warn, "scp", &tr!("{from} → {to} ({files}, {size})"));
            }
        }
        list(&self.failed, listed);
        for (names, text) in [(half, ts!("Incomplete, because it had to be written in place:")), (left, ts!("A temporary file may still be there:"))] {
            for name in names {
                ui::say(Mark::Warn, &format!("{text} {name}"));
            }
        }
        match self.halted {
            Some(Halt::Lost) => ssh.filter(|code| *code != 0).unwrap_or(255),
            Some(_) => 1,
            None => i32::from(!self.failed.is_empty()),
        }
    }
}

/// 沒有東西可以傳。/ There is nothing to copy.
pub fn nothing(failed: &[Failed]) {
    match failed {
        [one] => ui::say(Mark::Bad, &format!("{}: {}", clean::line(&one.shown), one.why)),
        many => ui::say(Mark::Bad, if many.is_empty() { ts!("There is nothing to copy.") } else { ts!("Nothing was copied.") }),
    }
    list(failed, failed.len() > 1);
}

/// 沒傳成的與原因；`listed` = 要不要列（只有一個時已經說過了）。/ Those not copied, and why; `listed` = whether to list them (a single one has been said).
fn list(failed: &[Failed], listed: bool) {
    if listed && !failed.is_empty() {
        let room = ui::prose_width(color::Stream::Err);
        let mut group = ui::Group::default();
        for one in failed.iter().take(LISTED) {
            // 名稱太長從左邊截，原因那一欄才留得住。/ A long name is cut from the left, so there is room for the reason.
            group.row(&clip_left(&clean::line(&one.shown), (room / 2).max(16)), one.why.as_str());
        }
        ui::eprint(&[group]);
        let more = failed.len().saturating_sub(LISTED);
        if more > 0 {
            ui::hint(&tr!("… and {more} more"));
        }
    }
    if failed.iter().any(|one| one.not_text) {
        ui::hint(ts!("Names that are not UTF-8 can be copied with --plain: the system's scp does it then."));
    }
}
