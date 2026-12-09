const VERSION_MARKERS: &[&str] = &[
    "live",
    "remix",
    "sped up",
    "sped-up",
    "slowed",
    "reverb",
    "cover",
    "karaoke",
    "instrumental",
    "acoustic",
    "8d",
    "nightcore",
    "mashup",
    "edit",
    "bootleg",
    "demo",
];

pub fn canonical_key(title: &str, artist: &str) -> String {
    format!("{}|{}", normalize_title(title), normalize_token(artist))
}

pub fn version_penalty(title: &str) -> f32 {
    let lower = title.to_lowercase();
    let hits = VERSION_MARKERS
        .iter()
        .filter(|m| lower.contains(*m))
        .count();
    (hits as f32 * 0.5).min(1.0)
}

fn normalize_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut depth = 0i32;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    normalize_token(&out)
}

fn normalize_token(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}
