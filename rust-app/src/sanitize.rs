//! Input sanitising, chat commands, profanity filtering and IRC tag parsing.
//!
//! Everything in this module is pure and total: no panic, no unwrap, no I/O.

use regex::Regex;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const KNOWN_BOTS: &[&str] = &[
    "nightbot", "streamelements", "streamlabs", "moobot", "fossabot", "wizebot",
    "sery_bot", "soundalerts", "stay_hydrated_bot", "commanderroot", "logviewer",
    "kofistreambot", "pretzelrocks", "creatisbot", "botrixoficial", "own3d",
    "tangiabot", "slanderbot",
];

const MAX_MSG_LEN: usize = 500;
const MAX_WORD_LEN: usize = 60;
const MAX_USERNAME_LEN: usize = 25;
const MAX_EMOTES_COUNT: usize = 50;
const MAX_REPEAT_RUN: usize = 8;

static URL_RE: OnceLock<Option<Regex>> = OnceLock::new();
static IP_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PROFANITY_RE: OnceLock<Option<Regex>> = OnceLock::new();
static MENTION_RE: OnceLock<Option<Regex>> = OnceLock::new();
static WORD_RE: OnceLock<Option<Regex>> = OnceLock::new();

fn cached(cell: &'static OnceLock<Option<Regex>>, pattern: &str) -> Option<&'static Regex> {
    cell.get_or_init(|| Regex::new(pattern).ok()).as_ref()
}

const URL_PATTERN: &str = r"(=i)\b(=:https=://|ftp://|//)=(=:[a-z0-9](=:[a-z0-9-]{0,61}[a-z0-9])=\.)+(=:com|ru|net|org|io|gg|tv|me|co|uk|de|fr|jp|cn|xyz|site|online|club|info|biz|live|stream|watch|bit\.ly|t\.co|goo\.gl|tinyurl)(=:/[^\s]*)=";
const IP_PATTERN: &str = r"\b(=:(=:25[0-5]|2[0-4][0-9]|[01]=[0-9][0-9]=)\.){3}(=:25[0-5]|2[0-4][0-9]|[01]=[0-9][0-9]=)\b";
const PROFANITY_PATTERN: &str = concat!(
    r"(=i)\b(=:",
    r"(=:[\u{445}x][\u{443}y][\u{451}\u{435}e\u{438}\u{439}\u{44F}\u{44E}])|(=:[\u{445}x][\u{443}y][\u{439}\u{44F}\u{438}\u{44E}])|(=:[\u{43F}p][\u{438}ie\u{451}][\u{437}z3][\u{434}d])",
    r"|(=:[\u{431}b6][\u{43B}l][\u{44F}\u{44B}\u{430}\u{435}\u{451}\u{438}\u{44E}][\u{434}d\u{442}t])|(=:[\u{431}b6][\u{43B}l][\u{44F}\u{44C}])|(=:[\u{435}e][\u{431}b6][\u{430}a\u{443}\u{44B}\u{43E}\u{451}\u{43B}\u{43D}\u{442}])",
    r"|(=:[\u{451}\u{435}][\u{431}b6][\u{430}a\u{443}\u{44B}\u{43E}\u{451}\u{43B}\u{43D}\u{442}\u{438}\u{44C}])|(=:[\u{441}sc][\u{443}y][\u{447}\u{43A}][\u{430}\u{43E}\u{438}\u{44C}\u{435}\u{44F}])|(=:[\u{441}sc][\u{440}r][\u{430}a][\u{43D}\u{442}])",
    r"|(=:[\u{43C}m][\u{443}y][\u{434}d][\u{430}\u{43E}\u{438}\u{44C}\u{435}\u{44F}])|(=:[\u{434}d][\u{435}e][\u{440}r][\u{44C}\u{44A}][\u{43C}m])|(=:[\u{436}\u{436}][\u{43E}o][\u{43F}p][\u{430}\u{43E}\u{443}\u{44B}\u{435}])",
    r"|(=:[\u{433}g][\u{430}a][\u{43D}n][\u{434}d][\u{43E}o][\u{43D}n])|(=:[\u{437}z3][\u{430}a][\u{43B}l][\u{443}y][\u{43F}p])|(=:[\u{43F}p][\u{438}ie\u{451}][\u{434}d][\u{430}a][\u{440}r])",
    r"|(=:[\u{43F}p][\u{435}e][\u{434}d][\u{438}ie\u{451}][\u{43A}k])|(=:[\u{448}\u{448}][\u{43B}l][\u{44E}y][\u{445}x])|(=:[\u{448}\u{448}][\u{430}a][\u{43B}l][\u{430}a][\u{432}\u{432}])",
    r"|(=:[\u{434}d][\u{440}r][\u{43E}o][\u{447}\u{447}])|(=:[\u{442}t][\u{440}r][\u{430}a][\u{445}x])|(=:[\u{43D}n][\u{430}a][\u{445}x][\u{443}y])",
    r"|(=:f+[u\u{FC}]+c+k+)|(=:f+[u\u{FC}]+k+)|(=:s+h+[i1]+t+)|(=:b+[i1]+t+c+h+)",
    r"|(=:a+s+s+h+[o0]+l+e+)|(=:c+[u\u{FC}]+n+t+)|(=:d+[i1]+c+k+)|(=:c+[o0]+c+k+)",
    r"|(=:p+[u\u{FC}]+s+s+[yie]+)|(=:w+h+[o0]+r+e+)|(=:n+[i1]+g+g+)|(=:f+a+g+)",
    r"|(=:d+a+m+n+)|(=:b+[o0]+l+l+[o0]+c+k+)|(=:w+a+n+k+)|(=:t+w+a+t+)",
    r"|(=:p+r+[i1]+c+k+)",
    r")[a-zA-Z\u{430}-\u{44F}\u{410}-\u{42F}\u{451}\u{401}]*\b",
);

fn is_forbidden_char(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x20 && c != '\t' && c != '\n' && c != '\r' {
        return true;
    }
    matches!(cp,
        0x200B..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 |
        0xFFF0..=0xFFFF | 0xE0000..=0xE007F | 0xFE00..=0xFE0F |
        0x034F | 0x00AD | 0xFEFF | 0x7F
    )
}

pub fn remove_forbidden_chars(text: &str) -> String {
    text.chars().filter(|c| !is_forbidden_char(*c)).collect()
}

/// Twitch's invisible anti-duplicate tag characters injected into chat messages
/// (Unicode tag block, combining grapheme joiner, zero-width joiners, BOM).
pub fn is_invisible_tag_char(c: char) -> bool {
    let cp = c as u32;
    matches!(cp, 0xE0000..=0xE007F | 0x034F | 0x200B..=0x200D | 0xFEFF)
}

/// Strip only Twitch's invisible anti-duplicate tag characters.
pub fn strip_invisible_tag_chars(text: &str) -> String {
    text.chars().filter(|c| !is_invisible_tag_char(*c)).collect()
}

/// Sanitise a plain-text segment between emote tokens without trimming visible
/// characters, so adjacent emote ranges stay aligned with the resulting text.
pub fn sanitize_plain_segment(text: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !is_forbidden_char(*c)).collect();
    let masked = mask_links(&cleaned);
    let collapsed = collapse_repeats(&masked);
    truncate_words(&collapsed)
}

pub fn sanitize_username(username: &str) -> String {
    let clean: String = username
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(MAX_USERNAME_LEN)
        .collect();
    if clean.is_empty() {
        "unknown".to_owned()
    } else {
        clean
    }
}

pub fn sanitize_color(color: &str) -> String {
    let trimmed = color.trim();
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return trimmed.to_owned();
    }
    if trimmed.len() == 4 && trimmed.starts_with('#') && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        let chars: Vec<char> = trimmed.chars().collect();
        return format!("#{0}{0}{1}{1}{2}{2}", chars[1], chars[2], chars[3]);
    }
    "#9146FF".to_owned()
}

/// Mask URLs and IP addresses so the overlay never displays live links.
pub fn mask_links(text: &str) -> String {
    let mut result = text.to_owned();
    if let Some(re) = cached(&URL_RE, URL_PATTERN) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                let whole = caps.get(0).map(|m| m.as_str()).unwrap_or("");
                let domain = whole
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("ftp://")
                    .trim_start_matches("//")
                    .split(&['/', '=', '#', ' '][..])
                    .next()
                    .unwrap_or("")
                    .trim_start_matches("www.");
                let mut domain = domain.to_owned();
                if domain.chars().count() > 30 {
                    domain = domain.chars().take(27).collect::<String>() + "...";
                }
                if domain.is_empty() {
                    "[link \u{441}\u{441}\u{44B}\u{43B}\u{43A}\u{430}]".to_owned()
                } else {
                    format!("[link {}]", domain)
                }
            })
            .into_owned();
    }
    if let Some(re) = cached(&IP_RE, IP_PATTERN) {
        result = re.replace_all(&result, "[IP \u{441}\u{43A}\u{440}\u{44B}\u{442}]").into_owned();
    }
    result
}

/// Collapse runs of 8+ identical characters: "aaaaaaaaaa" -> "a\u{D7}10".
pub fn collapse_repeats(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last: Option<char> = None;
    let mut run: usize = 0;
    for c in text.chars() {
        if Some(c) == last {
            run += 1;
        } else {
            if run >= MAX_REPEAT_RUN {
                if let Some(prev) = last {
                    out.push(prev);
                    out.push_str(&format!("\u{D7}{}", run + 1));
                }
            } else {
                for _ in 0..run {
                    if let Some(prev) = last {
                        out.push(prev);
                    }
                }
            }
            last = Some(c);
            run = 1;
        }
    }
    if run >= MAX_REPEAT_RUN {
        if let Some(prev) = last {
            out.push(prev);
            out.push_str(&format!("\u{D7}{}", run));
        }
    } else {
        for _ in 0..run {
            if let Some(prev) = last {
                out.push(prev);
            }
        }
    }
    out
}

fn truncate_words(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            if word.chars().count() > MAX_WORD_LEN {
                let short: String = word.chars().take(MAX_WORD_LEN).collect();
                format!("{}\u{2026}", short)
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sanitise a chat message. `preserve_positions` keeps every input character
/// in place (replaced with a space when unsafe) so emote offsets stay valid.
pub fn sanitize_message(text: &str, preserve_positions: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let truncated: String = text.chars().take(MAX_MSG_LEN * 2).collect();
    let mut result = if preserve_positions {
        truncated
            .chars()
            .map(|c| if is_forbidden_char(c) { ' ' } else { c })
            .collect()
    } else {
        let cleaned = remove_forbidden_chars(&truncated);
        let masked = mask_links(&cleaned);
        let collapsed = collapse_repeats(&masked);
        let short = truncate_words(&collapsed);
        short.trim().to_owned()
    };
    if result.chars().count() > MAX_MSG_LEN {
        result = result.chars().take(MAX_MSG_LEN - 1).collect::<String>() + "\u{2026}";
    }
    result
}

/// Returns the sanitised text plus byte ranges of censored fragments.
pub fn censor_profanity(text: &str) -> (String, Vec<(usize, usize)>) {
    let re = match cached(&PROFANITY_RE, PROFANITY_PATTERN) {
        Some(re) => re,
        None => return (text.to_owned(), Vec::new()),
    };
    let mut out = String::with_capacity(text.len());
    let mut ranges = Vec::new();
    let mut last = 0usize;
    for caps in re.find_iter(text) {
        let (start, end) = (caps.start(), caps.end());
        if start < last {
            continue;
        }
        out.push_str(&text[last..start]);
        let word = &text[start..end];
        let censored = censor_word(word);
        let new_start = out.len();
        out.push_str(&censored);
        ranges.push((new_start, out.len()));
        last = end;
    }
    if ranges.is_empty() {
        return (text.to_owned(), Vec::new());
    }
    out.push_str(&text[last..]);
    (out, ranges)
}

fn censor_word(word: &str) -> String {
    let mut chars = word.chars();
    let first = chars.next().unwrap_or(' ');
    let mut out = String::new();
    out.push(first);
    let blocks = ['\u{2591}', '\u{2592}', '\u{2593}', '\u{2588}', '\u{25FC}', '\u{25CF}', '\u{25C6}'];
    let mut state = pseudo_random_seed();
    for _ in chars {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let index = ((state >> 33) as usize) % blocks.len();
        out.push(blocks[index]);
    }
    out
}

fn pseudo_random_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15)
}

pub fn count_words(text: &str) -> usize {
    match cached(&WORD_RE, r"[A-Za-z\u{410}-\u{42F}\u{430}-\u{44F}\u{401}\u{451}0-9]+") {
        Some(re) => re.find_iter(text).count(),
        None => text.split_whitespace().count(),
    }
}

pub fn has_mention(text: &str) -> bool {
    cached(&MENTION_RE, r"@[A-Za-z0-9_]{1,25}\b")
        .map(|re| re.is_match(text))
        .unwrap_or(false)
}

/// Every `@username` mention (3-25 characters) in a message, case-preserved.
pub fn mention_names(text: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static MENTION_LOOKUP_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = MENTION_LOOKUP_RE.get_or_init(|| Regex::new(r"@([a-zA-Z0-9_]{3,25})").ok()).as_ref() else {
        return Vec::new();
    };
    re.captures_iter(text)
        .filter_map(|caps| caps.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

/// True for known chat bots or promo-link messages that should get an amber bot card.
pub fn is_bot_message(login: &str, text: &str) -> bool {
    let lower = login.trim().to_ascii_lowercase();
    if KNOWN_BOTS.iter().any(|bot| lower == *bot || lower.ends_with(&format!("_{}", bot))) {
        return true;
    }
    let low_text = text.to_ascii_lowercase();
    low_text.contains("https://") || low_text.contains("http://")
}

pub fn is_user_ignored(login: &str, ignored: &[String], auto_bots: bool) -> bool {
    if login.is_empty() {
        return false;
    }
    let lower = login.trim().to_ascii_lowercase();
    for user in ignored {
        if user.trim().eq_ignore_ascii_case(&lower) {
            return true;
        }
    }
    if auto_bots {
        for bot in KNOWN_BOTS {
            if lower == *bot || (lower.ends_with("bot") && lower.contains(bot)) {
                return true;
            }
        }
    }
    false
}

pub fn has_highlight(message: &str, enabled: bool, keywords: &[String]) -> bool {
    if !enabled || message.is_empty() {
        return false;
    }
    let lower = message.to_lowercase();
    keywords.iter().any(|kw| {
        let k = kw.trim().to_lowercase();
        !k.is_empty() && lower.contains(&k)
    })
}

/// Map every UTF-8 byte offset of `message` to the corresponding Unicode
/// scalar value (char) index, so Twitch `emotes` byte offsets can be handed to
/// `chars()` slicing without corrupting Cyrillic text. `map[len]` is the total
/// char count; continuation bytes map to the index of the char they belong to.
fn byte_to_char_index(message: &str) -> Vec<usize> {
    let mut map = vec![usize::MAX; message.len() + 1];
    let mut idx = 0usize;
    for (byte, _ch) in message.char_indices() {
        map[byte] = idx;
        idx += 1;
    }
    map[message.len()] = idx;
    let mut running = 0usize;
    for entry in map.iter_mut() {
        if *entry == usize::MAX {
            *entry = running;
        } else {
            running = *entry;
        }
    }
    map
}

/// Parse the IRC `emotes` tag into (start, end_exclusive, id) triples aligned
/// to the **raw** IRC message text `message`.
///
/// Twitch reports `<start>-<end>` as UTF-8 byte offsets (with `<end>` strictly
/// inclusive) computed on the message *before* injecting invisible
/// anti-duplicate tag characters (`U+E0000..=U+E007F`, `U+034F`,
/// `U+200B..=U+200D`, `U+FEFF`). We therefore map the inclusive range onto the
/// visible-character stream of `message`, then expand it back to raw char
/// indices so any invisible characters embedded inside an emote token are
/// consumed together with the emote (`dearheSemaK\u{034F}rik` becomes one
/// emote, never leaving trailing `ik` text). Invisible characters are stripped
/// only from the remaining plain-text segments afterwards.
pub fn parse_emotes_tag(raw: &str, message: &str) -> Vec<(usize, usize, String)> {
    if raw.is_empty() {
        return Vec::new();
    }
    let clean = strip_invisible_tag_chars(message);
    let byte_to_char = byte_to_char_index(&clean);
    let clean_len = clean.chars().count();
    if clean.is_empty() {
        return Vec::new();
    }
    // Map each visible (non-tag) char index in `clean` to its char index in `message`.
    let mut clean_to_raw = vec![0usize; clean_len + 1];
    let mut clean_idx = 0usize;
    let raw_len = message.chars().count();
    for (raw_idx, ch) in message.chars().enumerate() {
        if is_invisible_tag_char(ch) {
            continue;
        }
        if clean_idx <= clean_len {
            clean_to_raw[clean_idx] = raw_idx;
        }
        clean_idx = (clean_idx + 1).min(clean_len);
    }
    clean_to_raw[clean_len] = raw_len;

    let mut result = Vec::new();
    for block in raw.split('/') {
        let Some((id, positions)) = block.split_once(':') else { continue };
        if !valid_emote_id(id) {
            continue;
        }
        for pos in positions.split(',') {
            let Some((start_s, end_s)) = pos.split_once('-') else { continue };
            let Ok(start_byte) = start_s.trim().parse::<usize>() else { continue };
            let Ok(end_inclusive_byte) = end_s.trim().parse::<usize>() else { continue };
            if start_byte >= clean.len() || end_inclusive_byte < start_byte {
                continue;
            }
            // Strictly inclusive `<start>-<end>`, clamped to chars.len() - 1.
            let end_byte_exclusive = end_inclusive_byte.saturating_add(1).min(clean.len());
            let start_clean = byte_to_char[start_byte];
            let end_clean_inclusive = byte_to_char[end_byte_exclusive]
                .saturating_sub(1)
                .min(clean_len - 1);
            if start_clean > end_clean_inclusive || result.len() >= MAX_EMOTES_COUNT {
                continue;
            }
            let start = clean_to_raw[start_clean];
            let end = (clean_to_raw[end_clean_inclusive] + 1).min(raw_len);
            if start >= raw_len || end <= start {
                continue;
            }
            result.push((start, end, id.to_owned()));
        }
    }
    result.sort_by_key(|item| item.0);
    result
}

pub fn valid_emote_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b':')
}

/// Chat commands: returns (possibly modified message, optional response).
pub fn process_chat_commands(message: &str, russian: bool) -> (String, Option<String>) {
    let lower = message.to_ascii_lowercase();
    let eight_ball_en = [
        "It is certain", "Without a doubt", "Yes definitely", "You may rely on it",
        "Most likely", "Outlook good", "Yes", "Signs point to yes", "Reply hazy, try again",
        "Ask again later", "Better not tell you now", "Cannot predict now",
        "Concentrate and ask again", "Don't count on it", "My reply is no",
        "My sources say no", "Outlook not so good", "Very doubtful",
    ];
    let eight_ball_ru = [
        "\u{411}\u{435}\u{441}\u{441}\u{43F}\u{43E}\u{440}\u{43D}\u{43E}", "\u{411}\u{435}\u{437} \u{441}\u{43E}\u{43C}\u{43D}\u{435}\u{43D}\u{438}\u{439}", "\u{41E}\u{43F}\u{440}\u{435}\u{434}\u{435}\u{43B}\u{451}\u{43D}\u{43D}\u{43E} \u{434}\u{430}", "\u{41C}\u{43E}\u{436}\u{435}\u{448}\u{44C} \u{43F}\u{43E}\u{43B}\u{43E}\u{436}\u{438}\u{442}\u{44C}\u{441}\u{44F} \u{43D}\u{430} \u{44D}\u{442}\u{43E}",
        "\u{421}\u{43A}\u{43E}\u{440}\u{435}\u{435} \u{432}\u{441}\u{435}\u{433}\u{43E}", "\u{425}\u{43E}\u{440}\u{43E}\u{448}\u{438}\u{435} \u{43F}\u{435}\u{440}\u{441}\u{43F}\u{435}\u{43A}\u{442}\u{438}\u{432}\u{44B}", "\u{414}\u{430}", "\u{417}\u{43D}\u{430}\u{43A}\u{438} \u{443}\u{43A}\u{430}\u{437}\u{44B}\u{432}\u{430}\u{44E}\u{442} \u{2014} \u{434}\u{430}",
        "\u{41F}\u{43E}\u{43A}\u{430} \u{43D}\u{435}\u{44F}\u{441}\u{43D}\u{43E}, \u{43F}\u{43E}\u{43F}\u{440}\u{43E}\u{431}\u{443}\u{439} \u{441}\u{43D}\u{43E}\u{432}\u{430}", "\u{421}\u{43F}\u{440}\u{43E}\u{441}\u{438} \u{43F}\u{43E}\u{437}\u{436}\u{435}", "\u{41B}\u{443}\u{447}\u{448}\u{435} \u{43D}\u{435} \u{433}\u{43E}\u{432}\u{43E}\u{440}\u{438}\u{442}\u{44C} \u{441}\u{435}\u{439}\u{447}\u{430}\u{441}",
        "\u{41D}\u{435}\u{432}\u{43E}\u{437}\u{43C}\u{43E}\u{436}\u{43D}\u{43E} \u{43F}\u{440}\u{435}\u{434}\u{441}\u{43A}\u{430}\u{437}\u{430}\u{442}\u{44C}", "\u{421}\u{43A}\u{43E}\u{43D}\u{446}\u{435}\u{43D}\u{442}\u{440}\u{438}\u{440}\u{443}\u{439}\u{441}\u{44F} \u{438} \u{441}\u{43F}\u{440}\u{43E}\u{441}\u{438} \u{441}\u{43D}\u{43E}\u{432}\u{430}",
        "\u{41D}\u{435} \u{440}\u{430}\u{441}\u{441}\u{447}\u{438}\u{442}\u{44B}\u{432}\u{430}\u{439} \u{43D}\u{430} \u{44D}\u{442}\u{43E}", "\u{41C}\u{43E}\u{439} \u{43E}\u{442}\u{432}\u{435}\u{442} \u{2014} \u{43D}\u{435}\u{442}", "\u{41C}\u{43E}\u{438} \u{438}\u{441}\u{442}\u{43E}\u{447}\u{43D}\u{438}\u{43A}\u{438} \u{433}\u{43E}\u{432}\u{43E}\u{440}\u{44F}\u{442} \u{2014} \u{43D}\u{435}\u{442}",
        "\u{41F}\u{435}\u{440}\u{441}\u{43F}\u{435}\u{43A}\u{442}\u{438}\u{432}\u{44B} \u{43D}\u{435} \u{43E}\u{447}\u{435}\u{43D}\u{44C}", "\u{412}\u{435}\u{441}\u{44C}\u{43C}\u{430} \u{441}\u{43E}\u{43C}\u{43D}\u{438}\u{442}\u{435}\u{43B}\u{44C}\u{43D}\u{43E}",
    ];
    if lower.contains("!8ball") {
        let pool = if russian { &eight_ball_ru[..] } else { &eight_ball_en[..] };
        let idx = (pseudo_random_seed() >> 17) as usize % pool.len();
        return (message.to_owned(), Some(format!("[8BALL] {}", pool[idx])));
    }
    if let Some(idx) = lower.find("!roll") {
        let rest = &lower[idx + 5..];
        let digits: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        let max_val = digits.parse::<u64>().unwrap_or(100).min(1_000_000).max(1);
        let value = (pseudo_random_seed() % max_val) + 1;
        return (message.to_owned(), Some(format!("[ROLL] {}/{}", value, max_val)));
    }
    if lower.contains("!coin") || lower.contains("!flip") {
        let heads = (pseudo_random_seed() & 1) == 0;
        let answer = match (russian, heads) {
            (true, true) => "\u{41E}\u{440}\u{451}\u{43B} Heads",
            (true, false) => "\u{420}\u{435}\u{448}\u{43A}\u{430} Tails",
            (false, true) => "Heads Heads",
            (false, false) => "Tails Tails",
        };
        return (message.to_owned(), Some(answer.to_owned()));
    }
    for prefix in ["!choose ", "!rate ", "!hug ", "!love "] {
        if let Some(idx) = lower.find(prefix) {
            let tail = message[idx + prefix.len()..].trim();
            match prefix {
                "!choose " => {
                    let options: Vec<&str> = if tail.to_ascii_lowercase().contains(" or ") {
                        regex_split(tail, r"\s+(=:or|\u{438}\u{43B}\u{438})\s+")
                    } else if tail.contains(',') {
                        tail.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()
                    } else {
                        tail.split_whitespace().collect()
                    };
                    if !options.is_empty() {
                        let idx = (pseudo_random_seed() >> 9) as usize % options.len();
                        return (message.to_owned(), Some(format!("-> {}", options[idx])));
                    }
                }
                "!rate " => {
                    let score = stable_hash(tail) % 101;
                    let filled = (score / 10) as usize;
                    let bar = "\u{2588}".repeat(filled) + &"\u{2591}".repeat(10 - filled);
                    return (message.to_owned(), Some(format!("{}: {}/100 [{}]", tail, score, bar)));
                }
                "!hug " => {
                    let target = tail.trim_start_matches('@').split_whitespace().next().unwrap_or("");
                    let text = if russian {
                        format!("[HUG] \u{43E}\u{431}\u{43D}\u{438}\u{43C}\u{430}\u{435}\u{442} {}!", target)
                    } else {
                        format!("hugs {}!", target)
                    };
                    return (message.to_owned(), Some(text));
                }
                "!love " => {
                    let target = tail.trim_start_matches('@').split_whitespace().next().unwrap_or("");
                    let score = stable_hash(target) % 101;
                    return (message.to_owned(), Some(format!("[LOVE] {}: {}% love", target, score)));
                }
                _ => {}
            }
        }
    }
    (message.to_owned(), None)
}

fn regex_split<'a>(text: &'a str, pattern: &str) -> Vec<&'a str> {
    match Regex::new(pattern) {
        Ok(re) => re.split(text).map(str::trim).filter(|s| !s.is_empty()).collect(),
        Err(_) => text.split_whitespace().collect(),
    }
}

pub fn stable_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.to_ascii_lowercase().hash(&mut hasher);
    hasher.finish()
}

/// Validate a channel name. Returns the normalised name or an error key.
pub fn validate_channel(name: &str) -> Result<String, &'static str> {
    let clean = name.trim().trim_start_matches('#').to_ascii_lowercase();
    if clean.is_empty() {
        return Err("err_empty");
    }
    if clean.len() < 3 {
        return Err("err_short");
    }
    if clean.len() > 25 {
        return Err("err_long");
    }
    if !clean.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("err_chars");
    }
    Ok(clean)
}

/// Human-readable duration for timeout events.
pub fn format_duration(seconds: &str) -> String {
    let value = match seconds.parse::<u64>() {
        Ok(v) => v,
        Err(_) => return seconds.to_owned(),
    };
    if value < 60 {
        format!("{} \u{441}\u{435}\u{43A}", value)
    } else if value < 3600 {
        let m = value / 60;
        let s = value % 60;
        if s == 0 { format!("{} \u{43C}\u{438}\u{43D}", m) } else { format!("{} \u{43C}\u{438}\u{43D} {} \u{441}\u{435}\u{43A}", m, s) }
    } else {
        let h = value / 3600;
        let m = (value % 3600) / 60;
        if m == 0 { format!("{} \u{447}", h) } else { format!("{} \u{447} {} \u{43C}\u{438}\u{43D}", h, m) }
    }
}
