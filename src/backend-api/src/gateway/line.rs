//! 一個 port 的名單（#773）：登記在上面的轉發排成一列，**第一個有資格的帶著這個 port**，別的等在後面。
//! 平常名單空著才收人；更換裝置上的服務時（[`Line::begin`]），新裝的那個服務可以排在後面等。確認它能用就排到最前面
//! （[`Line::promote`]），原本的留在它後面：新的斷了，下一個自然接著帶，換過幾次都一樣。拆舊服務的那段期間
//! （[`Line::start_removal`]）只有新服務有資格，新來的也只收它：舊的正要被停掉，工作不能再交給它，裝置上別的東西也插不進來。
//! 更換結束（[`Line::end`]）就回到平常：還在名單上的都有資格。純邏輯，測試在下面。
//!
//! One port's line (#773): the forwards registered on it, in order; **the first eligible one carries the port**, the others
//! wait behind it. Normally only an empty line takes one in. While the device's service is being replaced
//! ([`Line::begin`]) the service just installed may wait behind the one that carries. Once it is known to work it goes to
//! the front ([`Line::promote`]) and the earlier one stays behind it: should the new one drop, the next carries on, however
//! many replacements came before. While the older service is being removed ([`Line::start_removal`]) only the new one is
//! eligible, and only it is taken in: the older one is about to stop and must get no more work, and nothing else on the
//! device can slip in. When the replacement ends ([`Line::end`]) all is as usual: whoever is still in line is eligible.
//! Pure; tests below.

/// 名單上的一個轉發：哪條連線、那條連線是哪個安裝的服務（登入名稱帶的代號）。/ A forward in line: its connection, and the
/// install whose service that connection is (the id its login carried).
pub trait Member {
    fn conn(&self) -> u64;
    fn install(&self) -> Option<&str>;
}

/// 為什麼不收。/ Why a forward is not taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// 有人帶著了（或新服務已經有一條在排）。/ Someone carries it (or the new service has a connection in line already).
    Taken,
    /// 正在拆舊服務：只收新的那個。/ The older service is being removed: only the new one is taken in.
    Reserved,
}

/// 更換期間，帶著這個 port 的是誰。/ Who carries the port during a replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    /// 新裝的服務。/ The service just installed.
    New,
    Other,
    Nobody,
}

struct Replacing {
    id: u64,
    install: String,
    removing: bool,
}

pub struct Line<F> {
    forwards: Vec<F>,
    replacing: Option<Replacing>,
}

impl<F> Default for Line<F> {
    fn default() -> Self {
        Self { forwards: Vec::new(), replacing: None }
    }
}

impl<F: Member> Line<F> {
    fn is_new(&self, f: &F) -> bool {
        self.replacing.as_ref().is_some_and(|r| f.install() == Some(r.install.as_str()))
    }

    fn eligible(&self, f: &F) -> bool {
        self.is_new(f) || !self.replacing.as_ref().is_some_and(|r| r.removing)
    }

    fn replacing(&mut self, id: u64) -> Option<&mut Replacing> {
        self.replacing.as_mut().filter(|r| r.id == id)
    }

    /// 帶著這個 port 的。/ The one that carries the port.
    pub fn carrier(&self) -> Option<&F> {
        self.forwards.iter().find(|f| self.eligible(f))
    }

    pub fn of(&self, conn: u64) -> Option<&F> {
        self.forwards.iter().find(|f| f.conn() == conn)
    }

    /// 沒有人在排、也沒有更換在進行。/ Nobody in line and no replacement under way.
    pub fn is_idle(&self) -> bool {
        self.forwards.is_empty() && self.replacing.is_none()
    }

    /// 收進名單（同一條連線再要一次 = 已經在了）。/ Take a forward in (the same connection asking again is in already).
    pub fn admit(&mut self, f: F) -> Result<(), Refused> {
        if self.of(f.conn()).is_some() {
            return Ok(());
        }
        if !self.eligible(&f) {
            return Err(Refused::Reserved);
        }
        let new = self.is_new(&f);
        let blocked = if new { self.forwards.iter().any(|o| self.is_new(o)) } else { !self.forwards.is_empty() };
        if blocked {
            return Err(Refused::Taken);
        }
        // 拆舊服務時重連回來的新服務回到最前面：更換一結束，帶著的還是它。/ The new service coming back while the older one
        // is removed takes the front again, so it still carries once the replacement ends.
        let front = new && self.replacing.as_ref().is_some_and(|r| r.removing);
        self.forwards.insert(if front { 0 } else { self.forwards.len() }, f);
        Ok(())
    }

    /// 只留 `stays` 的，拿掉的交出來。/ Keep only those that `stays`; the others are handed back.
    pub fn keep(&mut self, stays: impl Fn(&F) -> bool) -> Vec<F> {
        let (kept, gone) = std::mem::take(&mut self.forwards).into_iter().partition(stays);
        self.forwards = kept;
        gone
    }

    /// 開始更換：等 `install` 這個新服務。已經有一個在進行 = false。/ Start a replacement that waits for the new service
    /// `install`; false when one is under way.
    pub fn begin(&mut self, id: u64, install: &str) -> bool {
        if self.replacing.is_some() {
            return false;
        }
        self.replacing = Some(Replacing { id, install: install.to_string(), removing: false });
        true
    }

    /// 新服務在名單上的那條連線。/ The new service's connection in line.
    pub fn candidate(&self, id: u64) -> Option<u64> {
        self.replacing.as_ref().filter(|r| r.id == id)?;
        self.forwards.iter().find(|f| self.is_new(f)).map(Member::conn)
    }

    /// 檢查過的那條（`conn`）排到最前面；它不在了 = false。已經在最前面也算成功。/ The connection that was checked (`conn`) goes to
    /// the front; false when it is gone. Being there already is a success too.
    pub fn promote(&mut self, id: u64, conn: u64) -> bool {
        let Some(at) = self.forwards.iter().position(|f| f.conn() == conn).filter(|_| self.candidate(id) == Some(conn)) else { return false };
        if let Some(front) = self.forwards.get_mut(..=at) {
            front.rotate_right(1);
        }
        true
    }

    /// 名單上有沒有不是新服務的。/ Whether anyone but the new service is in line.
    pub fn others(&self) -> bool {
        self.forwards.iter().any(|f| !self.is_new(f))
    }

    /// 更換期間帶著這個 port 的是誰。/ Who carries the port during the replacement.
    pub fn carried_by(&self, id: u64) -> Carrier {
        match self.carrier() {
            None => Carrier::Nobody,
            Some(f) if self.replacing.as_ref().is_some_and(|r| r.id == id) && self.is_new(f) => Carrier::New,
            Some(_) => Carrier::Other,
        }
    }

    /// 要開始拆舊服務了：帶著的確實是新服務才行，之後只有它有資格。/ The older service is about to be removed: only when the
    /// new one carries the port, and from now on only it is eligible.
    pub fn start_removal(&mut self, id: u64) -> bool {
        let new = self.carried_by(id) == Carrier::New;
        if let Some(r) = self.replacing(id).filter(|_| new) {
            r.removing = true;
        }
        new
    }

    /// 更換結束。沒接手的新服務退出名單、交出來掛斷：它的 client 以為自己帶著通道，留著就永遠不重連。/ The replacement ends.
    /// A new service that did not take over leaves the line and is handed back to be hung up: its client believes it
    /// carries the tunnel, and left connected it would never reconnect.
    pub fn end(&mut self, id: u64) -> Option<F> {
        let waiting = self.candidate(id);
        self.replacing(id)?;
        self.replacing = None;
        let waiting = waiting.filter(|c| self.carrier().map(Member::conn) != Some(*c))?;
        self.keep(|f| f.conn() != waiting).pop()
    }

    /// 拿掉更換（port 換了主人）。/ Forget the replacement (the port changed hands).
    pub fn abandon(&mut self) {
        self.replacing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// （連線、安裝代號）/ (connection, install id)
    type M = (u64, Option<&'static str>);

    impl Member for M {
        fn conn(&self) -> u64 {
            self.0
        }
        fn install(&self) -> Option<&str> {
            self.1
        }
    }

    enum Do {
        /// 登記，收不收。/ Register, and whether it is taken in.
        Join(M, Result<(), Refused>),
        Drop(u64),
        /// 更換（編號 = 連線號碼，隨便一個）等這個安裝。/ A replacement waiting for this install.
        Begin(u64, &'static str),
        Promote(u64, u64, bool),
        Remove(u64, bool),
        /// 結束，被掛斷的連線。/ End it; the connection hung up.
        End(u64, Option<u64>),
    }
    use Do::*;

    const A: M = (1, None);
    const B: M = (2, Some("bbbbbbbb"));
    const C: M = (3, Some("cccccccc"));

    #[test]
    fn the_first_eligible_forward_carries_the_port() {
        let taken = Err(Refused::Taken);
        let reserved = Err(Refused::Reserved);
        let again = |m: M, conn| (conn, m.1);
        // (what happened) → who carries the port after each step
        let cases: Vec<(&str, Vec<(Do, Option<u64>)>)> = vec![
            ("one at a time", vec![(Join(A, Ok(())), Some(1)), (Join(A, Ok(())), Some(1)), (Join(B, taken), Some(1)), (Drop(1), None), (Join(B, Ok(())), Some(2))]),
            (
                "a replacement, and a drop of the new service before the older one is removed",
                vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(C, taken), Some(1)), (Join(B, Ok(())), Some(1)), (Join(again(B, 7), taken), Some(1)), (Promote(9, 2, true), Some(2)), (Promote(9, 2, true), Some(2)), (Drop(2), Some(1)), (Remove(9, false), Some(1)), (End(9, None), Some(1))],
            ),
            (
                "only the new service while the older one is removed",
                vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (Remove(9, false), Some(1)), (Promote(9, 2, true), Some(2)), (Remove(9, true), Some(2)), (Drop(2), None), (Join(C, reserved), None), (Join(again(B, 7), Ok(())), Some(7)), (Drop(1), Some(7)), (End(9, None), Some(7)), (Drop(7), None), (Join(A, Ok(())), Some(1))],
            ),
            (
                "an older service that did not stop stays the way back, through the next replacement too",
                vec![
                    (Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (Promote(9, 2, true), Some(2)), (Remove(9, true), Some(2)), (End(9, None), Some(2)),
                    (Begin(10, "cccccccc"), Some(2)), (Join(C, Ok(())), Some(2)), (Promote(10, 3, true), Some(3)), (Drop(3), Some(2)), (End(10, None), Some(2)), (Drop(2), Some(1)),
                ],
            ),
            (
                "back at the front when it reconnects during the removal",
                vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (Promote(9, 2, true), Some(2)), (Remove(9, true), Some(2)), (Drop(2), None), (Join(again(B, 7), Ok(())), Some(7)), (End(9, None), Some(7))],
            ),
            ("the older one drops first: the new one carries, and that is a promotion", vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (Drop(1), Some(2)), (Promote(9, 2, true), Some(2)), (Remove(9, true), Some(2)), (End(9, None), Some(2))]),
            ("the new one finds the port free", vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Drop(1), None), (Join(B, Ok(())), Some(2)), (Remove(9, true), Some(2))]),
            ("given up before it took over: hung up", vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (End(9, Some(2)), Some(1)), (Promote(9, 2, false), Some(1))]),
            ("another replacement's steps do nothing", vec![(Join(A, Ok(())), Some(1)), (Begin(9, "bbbbbbbb"), Some(1)), (Join(B, Ok(())), Some(1)), (Promote(8, 2, false), Some(1)), (Remove(8, false), Some(1)), (End(8, None), Some(1)), (Promote(9, 2, true), Some(2)), (Remove(8, false), Some(2)), (End(9, None), Some(2))]),
        ];
        for (what, steps) in cases {
            let mut line = Line::<M>::default();
            for (n, (step, carries)) in steps.into_iter().enumerate() {
                match step {
                    Join(m, want) => assert_eq!(line.admit(m), want, "{what}, step {n}"),
                    Drop(conn) => drop(line.keep(|f| f.conn() != conn)),
                    Begin(id, install) => assert!(line.begin(id, install), "{what}, step {n}"),
                    Promote(id, conn, want) => assert_eq!(line.promote(id, conn), want, "{what}, step {n}"),
                    Remove(id, want) => assert_eq!(line.start_removal(id), want, "{what}, step {n}"),
                    End(id, want) => assert_eq!(line.end(id).map(|f| f.conn()), want, "{what}, step {n}"),
                }
                assert_eq!(line.carrier().map(Member::conn), carries, "{what}, after step {n}");
            }
        }
    }
}
