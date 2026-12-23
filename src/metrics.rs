//! Dashboard sampling runs on a worker while the main window is open.
use crate::mihomo::Client;
use serde_json::Value;
use std::{
    collections::VecDeque,
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Sample {
    pub up: String,
    pub down: String,
    pub memory: String,
    pub total_up: String,
    pub total_down: String,
    pub connections: String,
    pub chart_up: String,
    pub chart_down: String,
}

fn bytes(count: u64) -> String {
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64;
    let mut unit = "B";
    for suffix in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        value /= 1024.0;
        unit = suffix;
        if value < 1024.0 {
            break;
        }
    }
    format!("{value:.1} {unit}")
}

#[derive(Default)]
struct History {
    previous: Option<(Instant, [u64; 2])>,
    rates: VecDeque<(Instant, [u64; 2])>,
}

impl History {
    fn sample(&mut self, now: Instant, snapshot: &Value, rss: Option<u64>) -> Sample {
        let up = snapshot["uploadTotal"].as_u64();
        let down = snapshot["downloadTotal"].as_u64();
        let totals = up.zip(down).map(|(u, d)| [u, d]);
        let mut rates = [0, 0];
        if let (Some((last, before)), Some(after)) = (self.previous, totals) {
            let seconds = now.saturating_duration_since(last).as_secs_f64();
            if after[0] < before[0] || after[1] < before[1] {
                // A restarted core or reset counter starts a new timeline.
                self.rates.clear();
            } else if seconds > 0.0 && seconds <= 60.0 {
                for i in 0..2 {
                    rates[i] = ((after[i] - before[i]) as f64 / seconds).round() as u64;
                }
            }
        }
        self.previous = totals.map(|t| (now, t));
        self.rates.push_back((now, rates));
        while self
            .rates
            .front()
            .is_some_and(|(time, _)| now.saturating_duration_since(*time) > Duration::from_secs(60))
        {
            self.rates.pop_front();
        }
        let [chart_up, chart_down] = self.charts(now);
        let speed = |r| match totals {
            Some(_) => format!("{}/s", bytes(r)),
            None => "—".into(),
        };
        let memory = rss
            .filter(|n| *n != 0)
            .or_else(|| snapshot["memory"].as_u64().filter(|n| *n != 0));
        let connections = match snapshot.get("connections") {
            Some(Value::Array(a)) => a.len().to_string(),
            // Go serializes a nil slice as null when no connections exist.
            Some(Value::Null) => "0".into(),
            _ => "—".into(),
        };
        Sample {
            up: speed(rates[0]),
            down: speed(rates[1]),
            memory: memory.map(bytes).unwrap_or_else(|| "—".into()),
            total_up: up.map(bytes).unwrap_or_else(|| "—".into()),
            total_down: down.map(bytes).unwrap_or_else(|| "—".into()),
            connections,
            chart_up,
            chart_down,
        }
    }

    fn charts(&self, now: Instant) -> [String; 2] {
        // Both lines share the same scale and a fixed 60-second viewport.
        // Bucket by actual time so a stalled request does not stretch history.
        let mut points = [[0u64; 2]; 61];
        for (at, rates) in &self.rates {
            let age = now.saturating_duration_since(*at).as_secs_f64().round() as usize;
            if age <= 60 {
                points[60 - age] = *rates;
            }
        }
        let peak = points.iter().flatten().copied().max().unwrap_or(0).max(1) as f64;
        [0, 1].map(|series| {
            let mut path = String::with_capacity(600);
            for (index, pair) in points.iter().enumerate() {
                let command = if index == 0 { "M" } else { " L" };
                let y = 98 - (94.0 * pair[series] as f64 / peak).round() as u32;
                let _ = write!(path, "{command} {} {y}", index * 10);
            }
            path
        })
    }
}

pub fn monitor(client: Client, stop: Arc<AtomicBool>, mut emit: impl FnMut(Sample)) {
    let mut history = History::default();
    while !stop.load(Ordering::Acquire) {
        let start = Instant::now();
        // Mihomo 1.19 sets the first /memory frame to zero after refreshing RSS.
        // Read /connections afterwards to obtain the actual cached memory field.
        let rss = client.get("/memory").ok().and_then(|m| m["inuse"].as_u64());
        if stop.load(Ordering::Acquire) {
            break;
        }
        let sample = {
            let snapshot = client.get("/connections").unwrap_or(Value::Null);
            history.sample(Instant::now(), &snapshot, rss)
        }; // Release connection details before invoking the UI callback.
        if stop.load(Ordering::Acquire) {
            break;
        }
        emit(sample);
        // Typical /memory requests already take a second. Even on fast failure
        // keep requests bounded and allow the window to cancel the next poll.
        while !stop.load(Ordering::Acquire) {
            let remaining = Duration::from_secs(1).saturating_sub(start.elapsed());
            if remaining.is_zero() {
                break;
            }
            thread::sleep(remaining.min(Duration::from_millis(100)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counters_use_elapsed_time_and_cached_memory() {
        let t = Instant::now();
        let mut h = History::default();
        let first = h.sample(
            t,
            &json!({
                "uploadTotal": 100, "downloadTotal": 0,
                "memory": 1572864, "connections": null
            }),
            Some(0),
        );
        assert_eq!(first.memory, "1.5 MiB");
        assert_eq!(first.connections, "0");
        assert_eq!(first.up, "0 B/s");
        let second = h.sample(
            t + Duration::from_secs(2),
            &json!({
                "uploadTotal": 1124, "downloadTotal": 2048, "connections": [{}, {}]
            }),
            Some(1024),
        );
        assert_eq!(second.up, "512 B/s");
        assert_eq!(second.down, "1.0 KiB/s");
        assert_eq!(second.total_down, "2.0 KiB");
        assert_eq!(second.memory, "1.0 KiB");
        assert_eq!(second.connections, "2");
        assert_eq!(second.chart_down.matches(" L").count(), 60);
        assert!(second.chart_down.starts_with("M 0 98 L 10 98"));
        assert!(second.chart_down.ends_with("L 600 4"));
        assert!(second.chart_up.ends_with("L 600 51"));
    }

    #[test]
    fn missing_data_and_resets_never_show_counter_spikes() {
        let t = Instant::now();
        let mut h = History::default();
        let snapshot = json!({"uploadTotal": 3000, "downloadTotal": 10000});
        h.sample(t, &snapshot, None);
        let reset = h.sample(
            t + Duration::from_secs(1),
            &json!({"uploadTotal": 4, "downloadTotal": 0}),
            None,
        );
        assert_eq!(reset.down, "0 B/s");
        let missing = h.sample(t + Duration::from_secs(2), &Value::Null, None);
        assert_eq!(missing.up, "—");
        assert_eq!(missing.connections, "—");
        let recovered = h.sample(t + Duration::from_secs(3), &snapshot, None);
        assert_eq!(recovered.up, "0 B/s");
        h.sample(t + Duration::from_secs(65), &snapshot, None);
        assert_eq!(h.rates.len(), 1);
    }
}
