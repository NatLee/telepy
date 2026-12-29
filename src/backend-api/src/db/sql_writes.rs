//! 測試用：`src/` 裡每一句寫資料表的 SQL，在哪個檔、哪個函式。有些表只能照一條路改，守著那些路的測試從這裡問起。
//! For tests: every SQL in `src/` that writes a table, with the file and the function it is in. Some tables may only be changed in one
//! way, and the tests that guard those ways start from here.

use std::collections::BTreeMap;

/// 一句寫資料表的 SQL。/ One SQL that writes a table.
#[derive(Debug, PartialEq)]
pub struct Write {
    /// 從 `src/` 算起。/ From `src/`.
    pub file: String,
    pub function: String,
    /// 函式的名稱、參數和回傳。/ The function's name, parameters and what it answers.
    pub head: String,
    /// 表名。寫成 `{名稱}` 的照檔案裡的常數翻譯，翻不出來的照樣留著。/ The table. One written as `{NAME}` is looked up among the file's constants, and stays as it is when it isn't there.
    pub table: String,
    /// 只會多出新的列：不會蓋掉、也不會改到原有的（`OR REPLACE`、`DO UPDATE` 就會）。/ It only adds rows, and never replaces or changes one that is there (`OR REPLACE` and `DO UPDATE` do).
    pub inserts: bool,
    pub deletes: bool,
    /// `UPDATE` 改了什麼（`SET` 到 `WHERE`）。/ What an `UPDATE` sets (from `SET` to `WHERE`).
    pub sets: String,
}

/// 測試的程式、建資料表的（`db/schema/`）和下面那個測試的例子不算。/ Tests, what builds the tables (`db/schema/`) and the examples of the test below don't count.
pub fn every_write() -> Vec<Write> {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut found, mut folders) = (Vec::new(), vec![src.clone()]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let file = path.strip_prefix(&src).unwrap().to_str().unwrap().replace('\\', "/");
            if file.ends_with(".rs") && !file.starts_with("db/schema/") && file != "db/sql_writes.rs" {
                found.extend(writes_in(&file, &std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    found
}

/// 一個檔案裡的。一句 SQL 最多到它那個字串結束；一個字串裡可以有好幾句。/ Those in one file. An SQL ends with its string at the latest, and one string may hold several.
fn writes_in(file: &str, text: &str) -> Vec<Write> {
    let find = |re: &str| regex::Regex::new(re).unwrap();
    let (tests, function) = (find(r"(?ms)^#\[cfg\(test\)\]\n(?:pub(?:\(crate\))? )?mod \w+ \{.*?^\}"), find(r"\bfn (\w+)[^{;]*"));
    let named = find(r#"const (\w+): &str = "(\w+)""#);
    let write = find(r#"(?i)\b(INSERT(?:\s+OR\s+\w+)?\s+INTO|REPLACE\s+INTO|UPDATE(?:\s+OR\s+\w+)?|DELETE\s+FROM)\s+(?:\\?["`\[])?(\{?\w+\}?)(?:\\?["`\]])?"#);
    let (rest, sets) = (find(r#"^(?:[^"\\]|\\(?s:.))*"#), find(r"(?is)^\s+SET\s+(.*?)\s*(?:\bWHERE\b|$)"));
    let code = tests.replace_all(text, "");
    let names: BTreeMap<&str, &str> = named.captures_iter(&code).map(|c| c.extract()).map(|(_, [name, table])| (name, table)).collect();
    let mut found = Vec::new();
    for m in write.captures_iter(&code) {
        let whole = m.get(0).unwrap();
        let (verb, rest) = (m[1].to_uppercase(), rest.find(&code[whole.end()..]).unwrap().as_str());
        let set = sets.captures(rest);
        // `DO UPDATE SET`，或是一句說到 update 的話。/ `DO UPDATE SET`, or a sentence that says update.
        if verb.starts_with("UPDATE") && set.is_none() {
            continue;
        }
        let within = function.captures_iter(&code[..whole.start()]).last().unwrap();
        found.push(Write {
            file: file.to_string(),
            function: within[1].to_string(),
            head: within[0].to_string(),
            table: names.get(m[2].trim_matches(['{', '}'])).copied().unwrap_or(&m[2]).to_string(),
            inserts: verb.starts_with("INSERT") && !verb.contains("REPLACE") && !rest.to_uppercase().contains("DO UPDATE"),
            deletes: verb.starts_with("DELETE"),
            sets: set.filter(|_| verb.starts_with("UPDATE")).map_or(String::new(), |set| set[1].to_string()),
        });
    }
    found
}

/// 守門的測試只看得到這裡找得到的：各種寫法都要認得，每一句都不能吞掉後面的。/ The guards see no more than what is found here: every way of writing one is known, and none swallows the next.
#[test]
fn every_way_to_write_one_is_known() {
    let code = r##"
const T: &str = "tunnel";
fn sets(tx: &mut KeyTx) { q("UPDATE {T} SET name = ?, port = ?"); q("DELETE FROM {T} WHERE id = ?") }
async fn quoted() { q("insert into \"site\" (id) values (1)"); q("update `site` set id = 2 where id = 1; UPDATE OR IGNORE site SET name = 'x'") }
fn upserts() { q("INSERT INTO key (id) VALUES (?) \
        ON CONFLICT (id) DO UPDATE SET name = excluded.name WHERE name <> ''"); q("INSERT OR REPLACE INTO key (id) VALUES (?)"); q("REPLACE INTO key VALUES (1)") }
fn adds() { q("INSERT OR IGNORE INTO {other} (id) SELECT id FROM key"); say("could not update {name}") }
#[cfg(test)]
mod tests {
    fn no() { q("DELETE FROM key") }
}
"##;
    let write = |function: &str, head: &str, table: &str, does: &str, sets: &str| Write {
        file: "a.rs".into(),
        function: function.into(),
        head: head.into(),
        table: table.into(),
        inserts: does == "inserts",
        deletes: does == "deletes",
        sets: sets.into(),
    };
    let (sets, quoted, upserts, adds) = ("fn sets(tx: &mut KeyTx) ", "fn quoted() ", "fn upserts() ", "fn adds() ");
    assert_eq!(
        writes_in("a.rs", code),
        [
            write("sets", sets, "tunnel", "", "name = ?, port = ?"),
            write("sets", sets, "tunnel", "deletes", ""),
            write("quoted", quoted, "site", "inserts", ""),
            write("quoted", quoted, "site", "", "id = 2"),
            write("quoted", quoted, "site", "", "name = 'x'"),
            write("upserts", upserts, "key", "", ""),
            write("upserts", upserts, "key", "", ""),
            write("upserts", upserts, "key", "", ""),
            write("adds", adds, "{other}", "inserts", ""),
        ]
    );
}
