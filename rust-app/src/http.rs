//! Outbound HTTP work: emote images, alert images and offline translation.
//!
//! Downloads run on the Tokio runtime. Results are sent back as UI events, so
//! decoding textures never blocks the network or the tray thread.

use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const USER_AGENT: &str = "TwitchGhostOverlay/2.1.0";

pub async fn run(handle: AppHandle, mut commands: mpsc::Receiver<ControlCommand>) {
    let client = match reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(8))
        .http1_only()
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            write_log(&handle.logs, Level::Warn, format!("cannot create HTTP client: {}", error));
            while commands.recv().await.is_some() {}
            return;
        }
    };

    let mut emote_cache: HashMap<String, Vec<u8>> = HashMap::new();
    let cache_dir = crate::config::path_in_app_dir(crate::config::EMOTE_DIR);
    let _ = fs::create_dir_all(&cache_dir);

    while let Some(command) = commands.recv().await {
        if handle.is_shutting_down() {
            break;
        }
        match command {
            ControlCommand::Stop => break,
            ControlCommand::FetchEmote { id } => {
                if emote_cache.contains_key(&id) {
                    continue;
                }
                let cached_path = safe_cache_path(&cache_dir, &id);
                let bytes = match cached_path.as_ref().and_then(|path| fs::read(path).ok()) {
                    Some(bytes) if valid_image(&bytes) => Some(bytes),
                    _ => {
                        let url = format!(
                            "https://static-cdn.jtvnw.net/emoticons/v2/{}/default/dark/1.0",
                            id
                        );
                        download(&client, &url).await
                    }
                };
                if let Some(bytes) = bytes {
                    if let Some(path) = &cached_path {
                        let _ = fs::write(path, &bytes);
                    }
                    if emote_cache.len() >= 256 {
                        emote_cache.clear();
                    }
                    emote_cache.insert(id.clone(), bytes.clone());
                    handle.send_event(UiEvent::Emote { id, bytes });
                }
            }
            ControlCommand::FetchAlert { index, url } => {
                let bytes = if url.is_empty() {
                    None
                } else if url.starts_with("http://") || url.starts_with("https://") {
                    download(&client, &url).await
                } else {
                    match fs::metadata(&url) {
                        Ok(meta) if meta.is_file() && meta.len() <= MAX_IMAGE_BYTES as u64 => {
                            fs::read(&url).ok().filter(|bytes| valid_image(bytes))
                        }
                        _ => None,
                    }
                };
                handle.send_event(UiEvent::Alert { index, bytes });
            }
            ControlCommand::Translate { text, name_color } => {
                let translated = translate(&text);
                if translated != text {
                    handle.send_event(UiEvent::Translation {
                        original: text,
                        translated,
                        name_color,
                    });
                }
            }
            ControlCommand::Connect(_) | ControlCommand::Disconnect => {}
        }
    }

    write_log(&handle.logs, Level::Info, "HTTP task stopped");
}

fn safe_cache_path(dir: &std::path::Path, id: &str) -> Option<PathBuf> {
    if id.is_empty()
        || id.len() > 64
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    Some(dir.join(format!("{}.img", id)))
}

fn valid_image(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return false;
    }
    image::guess_format(bytes).is_ok()
}

async fn download(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    if response
        .content_length()
        .map(|len| len as usize > MAX_IMAGE_BYTES)
        .unwrap_or(false)
    {
        return None;
    }
    // Stream into a bounded buffer: a malicious server cannot force us to
    // allocate gigabytes even when Content-Length is missing or forged.
    let mut owned = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if owned.len().saturating_add(chunk.len()) > MAX_IMAGE_BYTES {
            return None;
        }
        owned.extend_from_slice(&chunk);
    }
    if valid_image(&owned) {
        Some(owned)
    } else {
        None
    }
}

/// Small offline EN↔RU dictionary for typical chat phrases. It is
/// deliberately dependency-free and never sends chat text to a third party.
pub fn translate(text: &str) -> String {
    let cyrillic = text.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё'));
    let (prefix, table): (&str, &[(&str, &str)]) = if cyrillic {
        ("[RU→EN] ", RU_EN)
    } else {
        ("[EN→RU] ", EN_RU)
    };

    let lower = text.to_lowercase();
    for (phrase, replacement) in PHRASES {
        if lower.contains(phrase) {
            return format!("{}{}", prefix, replacement);
        }
    }

    let mut result = String::with_capacity(text.len() + 16);
    let mut translated_any = false;
    for word in text.split_whitespace() {
        let chars: Vec<char> = word.chars().collect();
        let first = chars.iter().position(|c| c.is_alphanumeric()).unwrap_or(chars.len());
        let last = chars
            .iter()
            .rposition(|c| c.is_alphanumeric())
            .map(|index| index + 1)
            .unwrap_or(first);
        let leading: String = chars[..first].iter().collect();
        let trailing: String = if last <= chars.len() { chars[last..].iter().collect() } else { String::new() };
        let core: String = if first < last { chars[first..last].iter().collect() } else { String::new() };
        let replacement = table
            .iter()
            .find(|(en, _)| en.eq_ignore_ascii_case(&core))
            .map(|(_, ru)| *ru);
        match replacement {
            Some(value) => {
                result.push_str(&leading);
                result.push_str(value);
                result.push_str(&trailing);
                translated_any = true;
            }
            None => result.push_str(word),
        }
        result.push(' ');
    }
    let trimmed = result.trim_end();
    if translated_any {
        format!("{}{}", prefix, trimmed)
    } else {
        text.to_owned()
    }
}

const PHRASES: &[(&str, &str)] = &[
    ("hello", "Привет!"),
    ("hi chat", "Привет, чат!"),
    ("good morning", "Доброе утро!"),
    ("good night", "Спокойной ночи!"),
    ("thank you", "Спасибо!"),
    ("thanks", "Спасибо!"),
    ("how are you", "Как дела="),
    ("what a", "Какой же"),
    ("let's go", "Погнали!"),
    ("nice stream", "Классный стрим!"),
    ("first time here", "Впервые здесь!"),
    ("just came", "Только зашёл!"),
    ("привет", "Hello!"),
    ("спасибо", "Thank you!"),
    ("как дела", "How are you="),
    ("добрый вечер", "Good evening!"),
    ("доброе утро", "Good morning!"),
    ("отличный стрим", "Great stream!"),
    ("впервые здесь", "First time here!"),
    ("погнали", "Let's go!"),
];

const EN_RU: &[(&str, &str)] = &[
    ("a", "а"), ("about", "о"), ("all", "все"), ("am", "я"), ("and", "и"),
    ("any", "любой"), ("are", "есть"), ("back", "назад"), ("bad", "плохо"),
    ("be", "быть"), ("because", "потому что"), ("best", "лучший"), ("better", "лучше"),
    ("big", "большой"), ("but", "но"), ("bye", "пока"), ("can", "может"),
    ("chat", "чат"), ("come", "приходи"), ("cool", "круто"), ("could", "мог"),
    ("day", "день"), ("do", "делать"), ("does", "делает"), ("don't", "не"),
    ("down", "вниз"), ("dream", "мечта"), ("each", "каждый"), ("eat", "есть"),
    ("every", "каждый"), ("even", "даже"), ("ever", "когда-либо"), ("face", "лицо"),
    ("family", "семья"), ("fan", "фан"), ("far", "далеко"), ("fast", "быстро"),
    ("feel", "чувствовать"), ("few", "немного"), ("find", "найти"), ("fine", "норма"),
    ("fire", "огонь"), ("first", "первый"), ("for", "для"), ("friend", "друг"),
    ("from", "от"), ("fun", "весело"), ("game", "игра"), ("get", "получить"),
    ("give", "дать"), ("go", "идти"), ("good", "хорошо"), ("great", "отлично"),
    ("happy", "счастлив"), ("has", "имеет"), ("have", "имею"), ("he", "он"),
    ("hello", "привет"), ("help", "помощь"), ("here", "здесь"), ("hey", "эй"),
    ("hi", "привет"), ("high", "высоко"), ("how", "как"), ("huge", "огромный"),
    ("i", "я"), ("if", "если"), ("in", "в"), ("is", "есть"), ("it", "это"),
    ("just", "просто"), ("keep", "держать"), ("kind", "добрый"), ("know", "знаю"),
    ("last", "последний"), ("late", "поздно"), ("like", "нравится"), ("little", "немного"),
    ("lol", "лол"), ("look", "смотри"), ("love", "любовь"), ("lucky", "повезло"),
    ("made", "сделал"), ("make", "делать"), ("many", "много"), ("maybe", "может быть"),
    ("me", "меня"), ("more", "больше"), ("most", "большинство"), ("much", "много"),
    ("my", "мой"), ("name", "имя"), ("never", "никогда"), ("new", "новый"),
    ("next", "следующий"), ("nice", "классно"), ("no", "нет"), ("not", "не"),
    ("now", "сейчас"), ("of", "из"), ("off", "выкл"), ("oh", "ох"), ("ok", "ок"),
    ("old", "старый"), ("on", "на"), ("one", "один"), ("only", "только"),
    ("or", "или"), ("other", "другой"), ("our", "наш"), ("out", "вне"),
    ("over", " над"), ("own", "свой"), ("people", "люди"), ("please", "пожалуйста"),
    ("pretty", "довольно"), ("really", "правда"), ("right", "право"), ("said", "сказал"),
    ("same", "то же"), ("say", "сказать"), ("see", "вижу"), ("she", "она"),
    ("should", "должен"), ("so", "так"), ("some", "некоторые"), ("sorry", "извини"),
    ("stream", "стрим"), ("such", "такой"), ("sure", "конечно"), ("take", "взять"),
    ("tell", "скажи"), ("than", "чем"), ("that", "тот"), ("the", ""), ("their", "их"),
    ("them", "им"), ("then", "тогда"), ("there", "там"), ("they", "они"),
    ("thing", "вещь"), ("think", "думаю"), ("this", "этот"), ("time", "время"),
    ("to", "к"), ("too", "слишком"), ("up", "вверх"), ("us", "нас"), ("very", "очень"),
    ("want", "хочу"), ("was", "был"), ("watch", "смотри"), ("we", "мы"), ("well", "ну"),
    ("were", "были"), ("what", "что"), ("when", "когда"), ("where", "где"),
    ("which", "какой"), ("who", "кто"), ("why", "почему"), ("will", "будет"),
    ("with", "с"), ("wow", "вау"), ("yes", "да"), ("you", "ты"), ("your", "твой"),
];

const RU_EN: &[(&str, &str)] = &[
    ("а", "a"), ("и", "and"), ("но", "but"), ("да", "yes"), ("нет", "no"),
    ("я", "I"), ("ты", "you"), ("он", "he"), ("она", "she"), ("мы", "we"),
    ("они", "they"), ("это", "this"), ("тот", "that"), ("здесь", "here"),
    ("там", "there"), ("сейчас", "now"), ("очень", "very"), ("хорошо", "good"),
    ("плохо", "bad"), ("классно", "cool"), ("круто", "cool"), ("отлично", "great"),
    ("спасибо", "thanks"), ("пожалуйста", "please"), ("привет", "hello"),
    ("пока", "bye"), ("как", "how"), ("что", "what"), ("где", "where"),
    ("когда", "when"), ("почему", "why"), ("кто", "who"), ("если", "if"),
    ("только", "only"), ("ещё", "still"), ("уже", "already"), ("все", "all"),
    ("всё", "everything"), ("друг", "friend"), ("семья", "family"), ("имя", "name"),
    ("время", "time"), ("день", "day"), ("утро", "morning"), ("вечер", "evening"),
    ("ночь", "night"), ("стрим", "stream"), ("игра", "game"), ("чат", "chat"),
    ("смотри", "watch"), ("люблю", "love"), ("любовь", "love"), ("счастлив", "happy"),
    ("думаю", "think"), ("знаю", "know"), ("хочу", "want"), ("могу", "can"),
    ("давай", "let's"), ("погнали", "let's go"), ("вау", "wow"), ("лол", "lol"),
];
