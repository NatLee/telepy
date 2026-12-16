---
paths:
  - "src/**/*.rs"
  - "src/clippy.toml"
  - "src/*/Cargo.toml"
---

# Rust — what to write instead of something that can panic

Covers: What replaces `unwrap`, indexing, plain arithmetic and `print!` in the three crates.

**The lints:** `[lints.clippy]` in each `Cargo.toml` turns on `unwrap_used` / `expect_used` / `panic` / `unreachable` / `indexing_slicing` / `arithmetic_side_effects` / `string_slice` / `disallowed_methods` / `print_stdout` / `print_stderr` (tests are exempt through `src/clippy.toml`, which also lists the disallowed calls; clippy caches results, so after changing `clippy.toml` touch a crate's `src/lib.rs` before trusting a clean run; the CLI and carrier also have Windows-only code: `cargo clippy --target x86_64-pc-windows-gnu`).

The three crates (`src/backend-api`, `src/cli`, `src/carrier`) turn on clippy lints that refuse anything able to panic outside tests, and `cargo clippy` prints no warning at all (the lints are listed above). This is how each case is written instead.

- **A failure:** return it (`?`, `.ok_or(sqlx::Error::RowNotFound)` when reading back a row just written, `ApiError`); a constructor that builds an HTTP client returns `anyhow::Result` (`AppState::new`, `Gateway::new`, …).
- **Locks:** `.locked()` / `.read_locked()` / `.write_locked()` (`util::Locked` / `RwLocked` in the backend, `telepy_carrier::Locked` in the CLI and carrier); a poisoned lock is recovered, not propagated.
- **Indexing:** `.get(i)` / `.get(a..b)` / `.first()` / slice patterns (`let [a, b, ..] = *bytes else { … }`), `buf.get(..n).unwrap_or_default()` for the bytes a read returned, `split_first()` for an argv; in a parser a missing byte is the parser's own "incomplete" / `None`. JSON: `value.at("key")` reads and `value.put("key", v)` writes (`util::JsonAt`, `crate::json::JsonAt` in the CLI), since `value["key"]` is flagged too.
- **Strings:** never `&s[a..b]` (`string_slice`): `split_once` / `strip_prefix` / `split_at_checked` / `char_indices`, or `s.get(a..b)` deciding what a missing range means; a byte count is not a character boundary (`decode_entities` once panicked on `&abc 東京`).
- **Disallowed calls** (`disallowed-methods` in `src/clippy.toml`): chrono's `Duration::days / hours / minutes / seconds / weeks / milliseconds` → `util::span::*` (saturating); `str` / slice `split_at` → `split_at_checked`; `Duration::from_secs_f64` / `f32` / `mul_f64` / `div_f64` → `try_from_secs_f64`. `Vec::remove / drain / insert` and `chunks(n)` are allowed (no non-panicking twin; keep their index provably in range, a constant non-zero chunk size).
- **Output:** `out!` / `outln!` / `eout!` / `eoutln!` instead of the `print!` family, which panics when the write fails (`/dev/full`, a closed pipe on Windows): `telepy_carrier::out` (CLI, carrier) and its test-checked twin `telepy_server::out`. A lost stdout is remembered; the entry points call `out::finish()` and turn success into exit 1 with the reason; a pipe its reader closed is not lost (quiet, and `out::failed()` stops output that goes on). Size an allocation from a bounded type (`health_stats` bucket counts are `u16`).
- **Arithmetic:** `saturating_add / sub / mul` for counters, sizes and offsets; `checked_div` / `checked_rem` when the divisor is not a constant; an untyped counter needs its type (`let mut n: usize = 0`). Times: `.plus(d)` / `.minus(d)` (`util::TimeMath`, `crate::time_math::TimeMath` in the CLI) for a time and a length, `signed_duration_since` / `saturating_duration_since` between two times. `util::db_time` keeps stored times within the years 1–9999 (beyond them chrono writes `+10000-…`, which sorts as text before now); a day-count site setting is at most `db::settings::MAX_DAYS` (3650) on write (not clamped on read: an older stored value keeps its meaning). A number a person types that would overflow is an error, not a quiet saturation (`telepy … --since 99999999w`).
- **Constants:** a regex goes through `util::static_regex` and into its module's `patterns_compile` test. A call that cannot fail by the library's own contract gets a small function of its own with `#[allow(clippy::…)]` and a comment saying why (`util::hmac`, `Jwt::sign`, `Vault::seal`, `SecretBox::seal`, the CLI's `ui::Group::row`).
- An "impossible" branch is a sign the types are too loose: match exhaustively (`main.rs` and the CLI's `run_command` are one `match` over every command), build a `serde_json::Map` directly instead of destructuring `json!`, and past seven arguments pass a small struct. A clippy suggestion can change behaviour (`cmp_owned` on a `serde_json::Value` id compares a number with text), so read it before applying
