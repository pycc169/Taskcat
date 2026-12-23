use chrono::{DateTime, FixedOffset, Duration};
use serde::{Deserialize, Serialize};

pub const MAX_DURATION_SECONDS: i64 = 99 * 3600 + 59 * 60 + 59;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Countdown {
    pub id: String,
    pub title: String,
    pub duration_seconds: i64,
    pub remaining_seconds: i64,
    pub running: bool,
    pub finished: bool,
    pub end_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CountdownStore {
    #[serde(default)]
    countdowns: Vec<Countdown>,
}

fn parse_end_at(raw: Option<&str>) -> Option<DateTime<FixedOffset>> {
    raw.and_then(|value| DateTime::parse_from_rfc3339(value).ok())
}

impl Countdown {
    pub fn new(
        id: String,
        title: String,
        duration_seconds: i64,
        now: DateTime<FixedOffset>,
    ) -> Self {
        Self {
            id,
            title,
            duration_seconds,
            remaining_seconds: duration_seconds,
            running: false,
            finished: false,
            end_at: None,
            created_at: now.to_rfc3339(),
        }
    }

    pub fn start(&mut self, now: DateTime<FixedOffset>) {
        if self.remaining_seconds <= 0 {
            self.remaining_seconds = self.duration_seconds;
        }
        self.running = true;
        self.finished = false;
        self.end_at = Some(
            (now + Duration::seconds(self.remaining_seconds.max(1))).to_rfc3339(),
        );
    }

    pub fn pause(&mut self, now: DateTime<FixedOffset>) {
        if self.running {
            self.remaining_seconds = self.remaining_at(now);
        }
        self.running = false;
        self.end_at = None;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.finished = false;
        self.end_at = None;
        self.remaining_seconds = self.duration_seconds;
    }

    pub fn remaining_at(&self, now: DateTime<FixedOffset>) -> i64 {
        if self.running {
            if let Some(end) = parse_end_at(self.end_at.as_deref()) {
                let diff_ms = (end - now).num_milliseconds();
                if diff_ms <= 0 {
                    return 0;
                }
                return (diff_ms + 999) / 1000;
            }
        }
        self.remaining_seconds.max(0)
    }

    /// 到点后把倒计时切换为已结束状态；只有状态真正变化时返回 true。
    pub fn tick(&mut self, now: DateTime<FixedOffset>) -> bool {
        if !self.running {
            return false;
        }
        if self.remaining_at(now) <= 0 {
            self.running = false;
            self.remaining_seconds = 0;
            self.finished = true;
            self.end_at = None;
            return true;
        }
        false
    }

    pub fn update(&mut self, title: String, duration_seconds: i64) {
        let duration_changed = self.duration_seconds != duration_seconds;
        self.title = title;
        self.duration_seconds = duration_seconds;
        if duration_changed {
            self.reset();
        }
    }
}

pub fn load_countdowns(path: &std::path::Path) -> Result<Vec<Countdown>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw =
        std::fs::read_to_string(path).map_err(|error| format!("无法读取倒计时数据：{error}"))?;
    let store: CountdownStore =
        serde_json::from_str(&raw).map_err(|error| format!("倒计时数据格式损坏：{error}"))?;
    Ok(store.countdowns)
}

pub fn persist_countdowns(
    path: &std::path::Path,
    countdowns: &[Countdown],
) -> Result<(), String> {
    let data = CountdownStore {
        countdowns: countdowns.to_vec(),
    };
    let json = serde_json::to_string_pretty(&data)
        .map_err(|error| format!("无法序列化倒计时数据：{error}"))?;
    std::fs::write(path, json).map_err(|error| format!("无法保存倒计时数据：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32, minute: u32, second: u32) -> DateTime<FixedOffset> {
        FixedOffset::east_opt(8 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 23, hour, minute, second)
            .unwrap()
    }

    #[test]
    fn countdown_runs_and_finishes() {
        let mut item = Countdown::new("cd-1".to_string(), "泡面".to_string(), 90, at(10, 0, 0));
        item.start(at(10, 0, 0));
        assert_eq!(item.remaining_at(at(10, 0, 30)), 60);
        assert!(!item.tick(at(10, 1, 29)));
        assert!(item.tick(at(10, 1, 30)));
        assert!(item.finished);
        assert!(!item.running);
        assert_eq!(item.remaining_seconds, 0);
    }

    #[test]
    fn countdown_pause_reset_and_restart() {
        let mut item = Countdown::new("cd-2".to_string(), "专注".to_string(), 300, at(10, 0, 0));
        item.start(at(10, 0, 0));
        item.pause(at(10, 1, 40));
        assert_eq!(item.remaining_seconds, 200);
        assert!(!item.running);
        item.reset();
        assert_eq!(item.remaining_seconds, 300);
        assert!(!item.finished);
        item.start(at(10, 5, 0));
        assert_eq!(item.remaining_at(at(10, 6, 0)), 240);
    }

    #[test]
    fn update_duration_resets_timer() {
        let mut item = Countdown::new("cd-3".to_string(), "计时".to_string(), 60, at(10, 0, 0));
        item.start(at(10, 0, 0));
        item.update("新标题".to_string(), 120);
        assert_eq!(item.title, "新标题");
        assert_eq!(item.remaining_seconds, 120);
        assert!(!item.running);
    }
}