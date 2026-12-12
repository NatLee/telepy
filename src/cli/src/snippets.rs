//! 工具箱片段的變數代換（跟網頁 `lib/snippets.ts` 一樣：`$name` / `${name}`，不認得的照留，`$$` 也照留——在 shell
//! 裡是 PID）。純函式。/ Snippet variable substitution, as on the web: unknown names and `$$` survive. Pure.
use std::collections::HashMap;

pub fn substitute(command: &str, vars: &HashMap<String, String>) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let ident_start = |c: char| c.is_ascii_alphabetic() || c == '_';
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    while let Some(&c) = chars.get(i) {
        let Some(&next) = chars.get(i.saturating_add(1)).filter(|_| c == '$') else {
            out.push(c);
            i = i.saturating_add(1);
            continue;
        };
        if next == '$' {
            out.push_str("$$");
            i = i.saturating_add(2);
        } else if next == '{' {
            let end = chars.get(i.saturating_add(2)..).unwrap_or_default().iter().position(|c| *c == '}').map(|p| p.saturating_add(i).saturating_add(2));
            match end.and_then(|e| chars.get(i.saturating_add(2)..e).map(|name| (e, name))) {
                Some((e, name)) if name.first().is_some_and(|c| ident_start(*c)) && name.iter().all(|c| ident(*c)) => {
                    let name: String = name.iter().collect();
                    match vars.get(&name) {
                        Some(v) => out.push_str(v),
                        None => out.extend(chars.get(i..=e).unwrap_or_default()),
                    }
                    i = e.saturating_add(1);
                }
                _ => {
                    out.push(c);
                    i = i.saturating_add(1);
                }
            }
        } else if ident_start(next) {
            let mut e = i.saturating_add(1);
            while chars.get(e).is_some_and(|c| ident(*c)) {
                e = e.saturating_add(1);
            }
            let name: String = chars.get(i.saturating_add(1)..e).unwrap_or_default().iter().collect();
            match vars.get(&name) {
                Some(v) => out.push_str(v),
                None => out.extend(chars.get(i..e).unwrap_or_default()),
            }
            i = e;
        } else {
            out.push(c);
            i = i.saturating_add(1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_substitute_semantics() {
        let vars: HashMap<String, String> = [("svc".to_string(), "nginx".to_string()), ("n".to_string(), "20".to_string())].into();
        assert_eq!(substitute("journalctl -u $svc -n ${n} --no-pager", &vars), "journalctl -u nginx -n 20 --no-pager");
        assert_eq!(substitute("echo $HOME $$ ${unknown} $", &vars), "echo $HOME $$ ${unknown} $");
        assert_eq!(substitute("a${svc}b$svc.x", &vars), "anginxbnginx.x");
    }
}
