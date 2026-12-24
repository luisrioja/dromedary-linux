//! Durations, sizes and dates, in the app's language (which may differ from the system locale).

use super::i18n::{Language, language, trf};
use gtk::glib;

/// "3:07" or "1:02:45".
pub fn playback_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".into();
    }
    let total = seconds.round() as u64;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// Decimal units, like the file sizes in the iOS app.
pub fn byte_count(bytes: i64) -> String {
    let bytes = bytes.max(0) as f64;
    let (value, unit, decimals) = match bytes {
        b if b < 1e3 => (b, "bytes", 0),
        b if b < 1e6 => (b / 1e3, "kB", 0),
        b if b < 1e9 => (b / 1e6, "MB", 1),
        b if b < 1e12 => (b / 1e9, "GB", 2),
        b => (b / 1e12, "TB", 2),
    };
    let number = format!("{value:.decimals$}");
    if language() == Language::En { format!("{number} {unit}") } else { format!("{} {unit}", number.replace('.', ",")) }
}

const MONTHS: [[&str; 12]; 4] = [
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"],
    ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"],
];

fn local(timestamp: i64) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_local(timestamp).ok()
}

/// "24 de diciembre de 2026".
pub fn long_date(timestamp: i64) -> String {
    let Some(date) = local(timestamp) else { return String::new() };
    let (day, year) = (date.day_of_month(), date.year());
    let month = MONTHS[language() as usize][date.month() as usize - 1];
    match language() {
        Language::Es => format!("{day} de {month} de {year}"),
        Language::En => format!("{month} {day}, {year}"),
        Language::De => format!("{day}. {month} {year}"),
        Language::Nl => format!("{day} {month} {year}"),
    }
}

/// "24 dic 2026".
pub fn short_date(timestamp: i64) -> String {
    let Some(date) = local(timestamp) else { return String::new() };
    let (day, year) = (date.day_of_month(), date.year());
    let month: String = MONTHS[language() as usize][date.month() as usize - 1].chars().take(3).collect();
    match language() {
        Language::En => format!("{month} {day}, {year}"),
        Language::De => format!("{day}. {month} {year}"),
        Language::Es | Language::Nl => format!("{day} {month} {year}"),
    }
}

/// Release dates are calendar days stored as UTC midnight: the local zone could shift the year.
pub fn year(timestamp: i64) -> String {
    glib::DateTime::from_unix_utc(timestamp).map(|date| date.year().to_string()).unwrap_or_default()
}

/// "hace 5 min", "hace 3 h", "hace 2 d", or the date when older than a week.
pub fn relative(timestamp: i64, now: i64) -> String {
    match (now - timestamp).max(0) {
        seconds if seconds < 3600 => trf("hace %lld min", &[&(seconds / 60)]),
        seconds if seconds < 86_400 => trf("hace %lld h", &[&(seconds / 3600)]),
        seconds if seconds < 7 * 86_400 => trf("hace %lld d", &[&(seconds / 86_400)]),
        _ => short_date(timestamp),
    }
}

/// Podcast descriptions are HTML; show them as plain text.
pub fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        match rest[start..].find('>') {
            // "<>" is not a tag, as in the original `<[^>]+>`.
            Some(end) if end > 1 => rest = &rest[start + end + 1..],
            _ => {
                out.push('<');
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(playback_time(187.0), "3:07");
        assert_eq!(playback_time(3765.0), "1:02:45");
        assert_eq!(playback_time(f64::NAN), "--:--");
        assert_eq!(playback_time(-1.0), "--:--");
    }

    #[test]
    fn html() {
        assert_eq!(strip_html("<p>Uno &amp; <b>dos</b></p>\n"), "Uno & dos");
        assert_eq!(strip_html("a < b"), "a < b");
        assert_eq!(strip_html("sin cerrar <b"), "sin cerrar <b");
    }

    #[test]
    fn years_do_not_shift_with_the_time_zone() {
        assert_eq!(year(1_199_145_600), "2008"); // 2008-01-01T00:00:00Z
    }
}
