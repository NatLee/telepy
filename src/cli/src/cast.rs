//! asciicast v2（Telepy 的終端機錄影）：解析成事件、照時間播放（`telepy recordings play`，像 `asciinema play`）。
//! 跟網頁播放器一樣，超過 `idle_limit` 秒的停頓縮短成 `idle_limit`。純函式在這裡，真的 sleep 在呼叫端。
//! asciicast v2 (Telepy's terminal recordings): parse into events and schedule them for playback, squeezing pauses
//! longer than `idle_limit` like the web player. The pure part lives here; the caller sleeps.

use crate::json::JsonAt;
#[derive(Debug, Clone, PartialEq)]
pub struct Cast {
    pub width: u64,
    pub height: u64,
    /// (秒, 輸出)。只留 `o`（輸出）事件。/ (seconds, output); only `o` events.
    pub events: Vec<(f64, String)>,
}

pub fn parse(text: &str) -> Result<Cast, String> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header: serde_json::Value = serde_json::from_str(lines.next().ok_or(ts!("empty recording"))?).map_err(|e| tr!("bad header: {e}"))?;
    if header.get("version").and_then(|v| v.as_u64()) != Some(2) {
        return Err(ts!("not an asciicast v2 recording").into());
    }
    let mut events = Vec::new();
    for l in lines {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else { continue };
        let (Some(t), Some(kind), Some(data)) = (v.get(0).and_then(|x| x.as_f64()), v.get(1).and_then(|x| x.as_str()), v.get(2).and_then(|x| x.as_str())) else { continue };
        if kind == "o" {
            events.push((t, data.to_string()));
        }
    }
    Ok(Cast { width: header.at("width").as_u64().unwrap_or(80), height: header.at("height").as_u64().unwrap_or(24), events })
}

/// `recordings play` 沒說的時候：播放速度、停頓最多幾秒。/ What `recordings play` does when not told: the speed, and the longest pause in seconds.
pub const SPEED: f64 = 1.0;
pub const IDLE_LIMIT: f64 = 2.0;

/// `--speed`：0.01 到 1000 倍。太慢的速度會讓一秒的停頓變成好幾年（以前在這裡 panic）。
/// `--speed`: 0.01 to 1000 times. A tiny speed turns a one-second pause into years (this used to panic).
pub fn parse_speed(raw: &str) -> Result<f64, String> {
    raw.trim().parse::<f64>().ok().filter(|s| (0.01..=1000.0).contains(s)).ok_or_else(|| tr!("--speed must be a number from 0.01 to 1000 (not '{raw}')"))
}

/// `--idle-limit`：0（不限）或正的秒數。/ `--idle-limit`: 0 (no limit) or a positive number of seconds.
pub fn parse_idle_limit(raw: &str) -> Result<f64, String> {
    raw.trim().parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0).ok_or_else(|| tr!("--idle-limit must be 0 or a number of seconds (not '{raw}')"))
}

/// 每個事件前要等多久（秒）：除以速度、停頓上限 `idle_limit`（0 = 不限）。/ The delay before each event.
pub fn schedule(events: &[(f64, String)], speed: f64, idle_limit: f64) -> Vec<f64> {
    let speed = if speed > 0.0 { speed } else { 1.0 };
    let mut prev = 0.0;
    events
        .iter()
        .map(|(t, _)| {
            let mut gap = (t - prev).max(0.0);
            prev = *t;
            if idle_limit > 0.0 {
                gap = gap.min(idle_limit);
            }
            gap / speed
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_idle_limit_are_bounded() {
        assert_eq!(parse_speed("2"), Ok(2.0));
        assert_eq!(parse_speed("0.01"), Ok(0.01));
        for bad in ["0", "-1", "1e-20", "1e9", "NaN", "inf", "fast"] {
            assert!(parse_speed(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_idle_limit("0"), Ok(0.0));
        for bad in ["-1", "NaN", "inf", "x"] {
            assert!(parse_idle_limit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_and_squeezes_pauses() {
        let text = "{\"version\":2,\"width\":100,\"height\":30}\n[0.5,\"o\",\"$ \"]\n[0.6,\"r\",\"120x40\"]\n[10.5,\"o\",\"ls\\r\\n\"]\nnot json\n[11.0,\"o\",\"a b\\r\\n\"]\n";
        let c = parse(text).unwrap();
        assert_eq!((c.width, c.height), (100, 30));
        assert_eq!(c.events.len(), 3);
        assert_eq!(c.events[1].1, "ls\r\n");
        assert_eq!(schedule(&c.events, 1.0, 2.0), vec![0.5, 2.0, 0.5]);
        assert_eq!(schedule(&c.events, 2.0, 0.0), vec![0.25, 5.0, 0.25]);
        assert!(parse("{\"version\":1}").is_err());
    }
}
