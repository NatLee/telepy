//! 數得出來的東西：`1 tunnel`、`3 tunnels`、「3 條通道」。中文每種東西有自己的量詞、日文的數字也不在英文的位置，所以一種
//! 東西一個 [`Noun`]，查翻譯的鍵是 `{0} tunnels`。新的東西加在這裡（也進 [`ALL`]：測試照它找漏翻的）。
//! Things that are counted: `1 tunnel`, `3 tunnels`, 「3 條通道」. Chinese has a measure word for each and Japanese puts the
//! number elsewhere, so each thing is a [`Noun`], and its translation is found by `{0} tunnels`. A new one goes here (and
//! into [`ALL`], by which a test finds the untranslated ones).

/// 英文的單數與複數。/ The English singular and plural.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Noun {
    one: &'static str,
    many: &'static str,
}

macro_rules! nouns {
    ($($name:ident = $one:literal, $many:literal;)*) => {
        $(pub const $name: Noun = Noun { one: $one, many: $many };)*
        /// 全部。/ All of them.
        pub const ALL: &[Noun] = &[$($name),*];
    };
}

nouns! {
    ACCOUNT = "account", "accounts";
    ADMINISTRATOR = "administrator", "administrators";
    BROWSER = "browser", "browsers";
    COMMAND = "command", "commands";
    DAY = "day", "days";
    DEVICE = "device", "devices";
    EXAMPLE = "example", "examples";
    FILE = "file", "files";
    GROUP = "group", "groups";
    HOST = "host", "hosts";
    HOUR = "hour", "hours";
    ITEM = "item", "items";
    KEY = "key", "keys";
    LINK = "link", "links";
    MACHINE = "machine", "machines";
    MINUTE = "minute", "minutes";
    OLDER_HOST = "older Telepy host", "older Telepy hosts";
    PERSON = "person", "people";
    PORT = "port", "ports";
    RECORDING = "recording", "recordings";
    REQUEST = "access request", "access requests";
    SESSION = "session", "sessions";
    SIGN_UP = "sign-up", "sign-ups";
    SNIPPET = "snippet", "snippets";
    THING = "thing", "things";
    TOKEN = "token", "tokens";
    TUNNEL = "tunnel", "tunnels";
    WAY = "way", "ways";
    WHO = "person or group", "people and groups";
}

impl Noun {
    /// `1 host`、`3 hosts`、「3 台主機」。
    pub fn count(self, n: usize) -> String {
        self.after(&n.to_string(), n == 1)
    }

    /// 數量是一段字時（`3 of 8`）；`one` = 用單數。/ When the number is a phrase (`3 of 8`); `one` = the singular.
    pub fn after(self, number: &str, one: bool) -> String {
        match super::look_up(&self.key()) {
            Some(said) => super::put(said, &["0"], number),
            None => format!("{number} {}", if one { self.one } else { self.many }),
        }
    }

    /// 查翻譯的鍵。/ The key its translation is found by.
    pub fn key(self) -> String {
        format!("{{0}} {}", self.many)
    }
}
