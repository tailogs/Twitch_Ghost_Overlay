//! Session statistics. User identities are salted+hashed and never stored raw.

use crate::config::{path_in_app_dir, STATS_DIR};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize)]
pub struct StatsSnapshot {
    pub channel: String,
    pub session_start: u64,
    pub session_end: u64,
    pub duration_seconds: u64,
    pub total_messages: u64,
    pub filtered_messages: u64,
    pub unique_users_count: usize,
    pub events_count: u64,
    pub errors: u64,
    pub reconnects: u64,
}

pub struct Stats {
    pub started: Instant,
    pub started_epoch: u64,
    pub total_messages: u64,
    pub filtered_messages: u64,
    pub errors: u64,
    pub reconnects: u64,
    pub pings: u64,
    pub events: u64,
    pub unique_users: HashSet<u64>,
    pub moderators: HashSet<u64>,
    pub subscribers: HashSet<u64>,
    pub vips: HashSet<u64>,
    pub per_minute: HashMap<String, u64>,
    salt: u64,
}

impl Stats {
    pub fn new() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok();
        Self {
            started: Instant::now(),
            started_epoch: now.map(|d| d.as_secs()).unwrap_or(0),
            total_messages: 0,
            filtered_messages: 0,
            errors: 0,
            reconnects: 0,
            pings: 0,
            events: 0,
            unique_users: HashSet::new(),
            moderators: HashSet::new(),
            subscribers: HashSet::new(),
            vips: HashSet::new(),
            per_minute: HashMap::new(),
            salt: now.map(|d| d.as_nanos() as u64).unwrap_or(0x9E37_79B9_7F4A_7C15),
        }
    }

    fn hash_user(&self, username: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.salt.hash(&mut hasher);
        username.to_ascii_lowercase().hash(&mut hasher);
        hasher.finish()
    }

    /// `badges`, `mod`, `sub` and `vip` tags are passed as raw strings.
    pub fn record_message(
        &mut self,
        username: &str,
        badges: &str,
        is_mod: bool,
        is_sub: bool,
        is_vip: bool,
    ) {
        self.total_messages = self.total_messages.saturating_add(1);
        let hash = self.hash_user(username);
        const MAX_USERS: usize = 50_000;
        if self.unique_users.len() < MAX_USERS {
            self.unique_users.insert(hash);
        }
        if is_mod && self.moderators.len() < MAX_USERS {
            self.moderators.insert(hash);
        }
        if is_sub && self.subscribers.len() < MAX_USERS {
            self.subscribers.insert(hash);
        }
        if is_vip && self.vips.len() < MAX_USERS {
            self.vips.insert(hash);
        }
        let key = minute_key();
        if self.per_minute.len() > 10_000 {
            self.per_minute.clear();
        }
        *self.per_minute.entry(key).or_insert(0) += 1;
        let _ = badges;
    }

    pub fn snapshot(&self, channel: &str) -> StatsSnapshot {
        StatsSnapshot {
            channel: channel.to_owned(),
            session_start: self.started_epoch,
            session_end: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            duration_seconds: self.started.elapsed().as_secs(),
            total_messages: self.total_messages,
            filtered_messages: self.filtered_messages,
            unique_users_count: self.unique_users.len(),
            events_count: self.events,
            errors: self.errors,
            reconnects: self.reconnects,
        }
    }
}

fn minute_key() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(60 * 60 * 3); // local-time approximation for grouping only
    format!("{}", secs / 60)
}

/// Write a JSON snapshot, ignoring all errors (statistics are best effort).
pub fn save_snapshot(snapshot: &StatsSnapshot) {
    let channel = snapshot.channel.as_str();
    let dir = path_in_app_dir(STATS_DIR);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let safe_channel: String = channel
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .take(25)
        .collect();
    let day = external_date_stamp();
    let path = dir.join(format!("{}_{}_stats.json", safe_channel, day));
    if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
        let _ = std::fs::write(path, json.as_bytes());
    }
}

fn external_date_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    // Civil date from days since epoch (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = yoe + if month <= 2 { 1 } else { 0 } + era * 400;
    format!("{:04}-{:02}-{:02}", year, month, day)
}

pub fn format_duration(seconds: u64) -> String {
    if seconds < 60 {
        format!("{} \u{441}\u{435}\u{43A}", seconds)
    } else if seconds < 3600 {
        format!("{} \u{43C}\u{438}\u{43D} {} \u{441}\u{435}\u{43A}", seconds / 60, seconds % 60)
    } else {
        format!("{} \u{447} {} \u{43C}\u{438}\u{43D}", seconds / 3600, (seconds % 3600) / 60)
    }
}
