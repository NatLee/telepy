//! `tr!` 與 `ts!`：印給人看的句子。英文留在程式裡，它自己就是查翻譯的鍵（`src/cli/locales/*.json`）；沒有翻譯、或
//! 這次用英文，印出來的就是它。
//!
//! - `tr!("Signed in to {server} as {}.", name)`：跟 `format!` 一樣寫，得到 `String`。
//! - `ts!("Not signed in.")`：沒有值的句子，得到 `&'static str`。
//!
//! 翻譯裡用同樣的名字（`{server}`、`{0}`），順序可以不同。規則見 `.claude/rules/cli-lang.md`。
//!
//! `tr!` and `ts!`: sentences for people. The English stays in the code and is itself the key its translations are found
//! by (`src/cli/locales/*.json`); without one, or when this run is in English, it is what gets printed.
//!
//! - `tr!("Signed in to {server} as {}.", name)`: written like `format!`, gives a `String`.
//! - `ts!("Not signed in.")`: a sentence without values, gives a `&'static str`.
//!
//! A translation uses the same names (`{server}`, `{0}`), in any order. The rules: `.claude/rules/cli-lang.md`.

mod text;

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

/// 一句有值的話（寫法同 `format!`）→ `String`。/ A sentence with values (written like `format!`) → `String`.
#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    let (literal, said) = match first(&mut tokens) {
        Ok(found) => found,
        Err(why) => return refuse(&why),
    };
    let text = match text::take_apart(&said) {
        Ok(text) => text,
        Err(why) => return refuse(&why),
    };
    // 只剩佔位字的 `format!`，後面的參數原封不動接上；位置用原本那個常值的，`{name}` 才找得到呼叫那裡的變數。
    // `format!` of the placeholders alone, the arguments passed on untouched; it takes the original literal's span, so
    // `{name}` still finds the variable where the macro was called.
    let mut values = Literal::string(&text.values);
    values.set_span(literal.span());
    let mut format = TokenStream::from(TokenTree::from(values));
    format.extend(tokens);
    let mut names = TokenStream::new();
    for name in &text.names {
        names.extend([TokenTree::from(Literal::string(name)), punct(',')]);
    }
    let mut args = TokenStream::from_iter([TokenTree::from(Literal::string(&text.key)), punct(','), punct('&'), Group::new(Delimiter::Bracket, names).into(), punct(',')]);
    args.extend(path(&["std", "format"]));
    args.extend([punct('!'), Group::new(Delimiter::Parenthesis, format).into()]);
    call("fill", args)
}

/// 一句沒有值的話 → `&'static str`。/ A sentence without values → `&'static str`.
#[proc_macro]
pub fn ts(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    match first(&mut tokens) {
        Ok((_, said)) if said.contains(['{', '}']) => refuse("ts! takes a sentence without { }: use tr!"),
        Ok(_) if tokens.any(|t| !matches!(&t, TokenTree::Punct(p) if p.as_char() == ',')) => refuse("ts! takes one string: use tr! for values"),
        Ok((_, said)) => call("get", TokenTree::from(Literal::string(&said)).into()),
        Err(why) => refuse(&why),
    }
}

/// 第一個 token 要是字串常值。/ The first token has to be a string literal.
fn first(tokens: &mut impl Iterator<Item = TokenTree>) -> Result<(Literal, String), String> {
    match tokens.next() {
        Some(TokenTree::Literal(l)) => text::unquote(&l.to_string()).map(|said| (l, said)),
        _ => Err("the sentence has to be a string literal, so that its translations can be looked up".into()),
    }
}

fn punct(c: char) -> TokenTree {
    Punct::new(c, Spacing::Alone).into()
}

/// `::a::b`。
fn path(parts: &[&str]) -> TokenStream {
    parts.iter().flat_map(|p| [Punct::new(':', Spacing::Joint).into(), punct(':'), TokenTree::from(Ident::new(p, Span::call_site()))]).collect()
}

/// `::telepy_cli::lang::<what>(args)`。
fn call(what: &str, args: TokenStream) -> TokenStream {
    let mut out = path(&["telepy_cli", "lang", what]);
    out.extend([TokenTree::from(Group::new(Delimiter::Parenthesis, args))]);
    out
}

fn refuse(why: &str) -> TokenStream {
    let mut out = path(&["std", "compile_error"]);
    out.extend([punct('!'), Group::new(Delimiter::Parenthesis, TokenTree::from(Literal::string(why)).into()).into()]);
    out
}
