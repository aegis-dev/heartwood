//! GEDCOM dates (5.5.1 and 7.0) for people to read.

use regex::{Captures, Regex};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// "2027-01-05"
pub fn today() -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() / 86400);
    iso(days as i64)
}

/// A day, counted from 1970
pub fn iso(days: i64) -> String {
    let (year, month, day) = date_of(days);
    format!("{year}-{month:02}-{day:02}")
}

pub fn this_year() -> i32 {
    today()[..4].parse().unwrap()
}

/// Days since 1970 to a date, by Howard Hinnant's algorithm: years begin in March, so that leap days come last
fn date_of(days: i64) -> (i64, i64, i64) {
    let days = days + 719468;
    let era = days.div_euclid(146097);
    let day = days.rem_euclid(146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let january = i64::from(month >= 10);
    (year + era * 400 + january, month + 3 - 12 * january, day - (153 * month + 2) / 5 + 1)
}

/// The seconds since 1970 of a time such as "2026-12-27T16:20:00.5+00:00", which has to be in UTC
pub fn seconds_of(time: &str) -> Option<u64> {
    let (date, clock) = time.trim_end_matches("+00:00").trim_end_matches('Z').split_once('T')?;
    let numbers = |text: &str, by: char| text.split(by).map(|n| n.parse().ok()).collect::<Option<Vec<i64>>>();
    let (date, clock) = (numbers(date, '-')?, numbers(clock.split('.').next()?, ':')?);
    let ([year, month, day], [hours, minutes, seconds]) = (date[..].try_into().ok()?, clock[..].try_into().ok()?);
    // the other way round there is no formula to repeat: the day is near this guess
    let guess = (year - 1970) * 365 + (year - 1969) / 4 + (month - 1) * 30;
    let days = (guess - 5..guess + 45).find(|days| date_of(*days) == (year, month, day))?;
    u64::try_from(days * 86400 + hours * 3600 + minutes * 60 + seconds).ok()
}

#[test]
fn days_are_dates() {
    assert_eq!(seconds_of("1970-01-02T00:00:01Z"), Some(86401));
    assert_eq!(seconds_of("2026-12-27T01:00:00.123456+00:00"), Some(20814 * 86400 + 3600));
    assert_eq!(seconds_of("2028-12-31T00:00:00Z"), Some(21549 * 86400));
    assert_eq!(seconds_of("2026-12-27T01:00:00+02:00"), None);
    assert_eq!(date_of(0), (1970, 1, 1));
    assert_eq!(date_of(11016), (2000, 2, 29));
    assert_eq!(date_of(20814), (2026, 12, 27));
}

/// Year in our calendar, negative for BC. Hebrew and French years are converted roughly.
pub fn year_of(date: &str) -> Option<i32> {
    static PHRASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)?").unwrap());
    static YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[\s@])(\d{1,4})(?:/\d{2,4})?\s*(B\.?\s?C\.?(?:\s?E\.?)?)?(?:\s*$|\s+(?:AND|TO|B\.?C)\b)")
            .unwrap()
    });
    static FOUR_DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{4})\b").unwrap());
    let text = PHRASE.replace_all(date, " ");
    let Some(m) = YEAR.captures(&text) else {
        return FOUR_DIGITS.captures(&text)?[1].parse().ok();
    };
    let year: i32 = m[1].parse().ok()?;
    let before = &text[..m.get(1).unwrap().start()];
    Some(if m.get(2).is_some() {
        -year
    } else if before.contains("HEBREW") {
        year - 3761
    } else if before.contains("FRENCH") {
        year + 1791
    } else {
        year
    })
}

/// A date as GEDCOM wants it, None if it is written in some other way: "1985-05-04" -> "4 MAY 1985"
pub fn gedcom(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-(\d\d)(?:-(\d\d))?$").unwrap());
    static VALID: LazyLock<Regex> = LazyLock::new(|| {
        let months = "TSH|CSH|KSL|TVT|SHV|ADR|ADS|NSN|IYR|SVN|TMZ|AAV|ELL|\
                      VEND|BRUM|FRIM|NIVO|PLUV|VENT|GERM|FLOR|PRAI|MESS|THER|FRUC|COMP";
        let day = format!(
            r"(?:@#D[A-Z ]+@ |(?:GREGORIAN|JULIAN|HEBREW|FRENCH_R) )?(?:(?:\d{{1,2}} )?(?:{}|{months}) )?\d{{1,4}}(?:/\d\d)?(?: ?B\.?C\.?E?)?",
            MONTHS.join("|")
        );
        let forms = [
            format!("(?:(?:ABT|CAL|EST|BEF|AFT|FROM|TO) )?{day}"),
            format!("BET {day} AND {day}"),
            format!("FROM {day} TO {day}"),
            format!(r"INT {day} \(.*\)"),
            r"\(.*\)".into(),
        ];
        Regex::new(&format!("^(?:{})$", forms.join("|"))).unwrap()
    });
    if let Some(m) = ISO.captures(date) {
        let month = MONTHS.get(m[2].parse::<usize>().ok()?.checked_sub(1)?)?;
        let day = m.get(3).map_or(String::new(), |day| format!("{} ", day.as_str().trim_start_matches('0')));
        return Some(format!("{day}{month} {}", &m[1]));
    }
    // what is in brackets is kept as it is written
    let (coded, phrase) = date.split_at(date.find('(').unwrap_or(date.len()));
    Some(coded.to_uppercase() + phrase).filter(|date| VALID.is_match(date))
}

pub fn year_text(year: i32) -> String {
    if year < 0 { format!("{} BC", -year) } else { year.to_string() }
}

/// "ABT 1902" -> "c. 1902"
pub fn short_year(date: &str) -> Option<String> {
    static ROUGH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(ABT|EST|CAL|INT|BET|FROM|TO|BEF|AFT|HEBREW|FRENCH[ _]R)\b").unwrap());
    let year = year_text(year_of(date)?);
    Some(if ROUGH.is_match(date) { format!("c. {year}") } else { year })
}

/// "BET 24 JUN 1958 AND ..." -> "between 24 Jun 1958 and ..."
pub fn readable(date: &str) -> String {
    static CALENDAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@#D([A-Z ]+)@|\b(JULIAN|HEBREW|FRENCH_R)\b").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{2,9}\b").unwrap());
    // leave a phrase in brackets alone
    let (coded, phrase) = date.split_at(date.find('(').unwrap_or(date.len()));
    let mut calendar = "";
    let text = CALENDAR.replace_all(coded, |m: &Captures| {
        calendar = match m.get(1).or(m.get(2)).unwrap().as_str() {
            "JULIAN" => "(Julian calendar)",
            "HEBREW" => "(Hebrew calendar)",
            name if name.starts_with("FRENCH") => "(French Republican calendar)",
            _ => calendar,
        };
        ""
    });
    let text = WORD.replace_all(&text, |m: &Captures| word(&m[0]));
    format!("{text} {calendar} {phrase}").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn word(code: &str) -> String {
    let word = match code {
        "ABT" | "EST" | "CAL" => "about",
        "INT" | "GREGORIAN" | "UNKNOWN" => "",
        "BET" => "between",
        "AND" => "and",
        "FROM" => "from",
        "TO" => "to",
        "BEF" => "before",
        "AFT" => "after",
        "BC" | "BCE" => "BC",
        // Hebrew months
        "TSH" => "Tishrei",
        "CSH" => "Marcheshvan",
        "KSL" => "Kislev",
        "TVT" => "Tevet",
        "SHV" => "Shevat",
        "ADR" => "Adar I",
        "ADS" => "Adar",
        "NSN" => "Nisan",
        "IYR" => "Iyar",
        "SVN" => "Sivan",
        "TMZ" => "Tammuz",
        "AAV" => "Av",
        "ELL" => "Elul",
        // French Republican months
        "VEND" => "Vendémiaire",
        "BRUM" => "Brumaire",
        "FRIM" => "Frimaire",
        "NIVO" => "Nivôse",
        "PLUV" => "Pluviôse",
        "VENT" => "Ventôse",
        "GERM" => "Germinal",
        "FLOR" => "Floréal",
        "PRAI" => "Prairial",
        "MESS" => "Messidor",
        "THER" => "Thermidor",
        "FRUC" => "Fructidor",
        "COMP" => "jour complémentaire",
        _ => return code[..1].to_string() + &code[1..].to_lowercase(),
    };
    word.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_year() {
        for (date, year) in [
            ("15 JUL 1995", Some(1995)),
            ("BET 1890 AND 1899", Some(1890)),
            ("FROM 24 JUN 1958 TO 28 JUN 1958", Some(1958)),
            ("ABT 850", Some(850)),
            ("11 FEB 1699/00", Some(1699)),
            ("44 BCE", Some(-44)),
            ("100 B.C.", Some(-100)),
            ("@#DJULIAN@ 25 DEC 1899", Some(1899)),
            ("HEBREW 2 TVT 5758", Some(1997)),
            ("@#DFRENCH R@ 11 NIVO 6", Some(1797)),
            ("INT 1900 (about 12 years old)", Some(1900)),
            ("(unknown)", None),
            ("", None),
            ("1995-07-15", Some(1995)),
            ("15 JUL", None),
        ] {
            assert_eq!(year_of(date), year, "{date}");
        }
        assert_eq!(short_year("ABT 1902").unwrap(), "c. 1902");
        assert_eq!(short_year("44 BCE").unwrap(), "44 BC");
    }

    #[test]
    fn dates_for_gedcom() {
        for (date, text) in [
            ("1985-05-04", Some("4 MAY 1985")),
            ("1985-05", Some("MAY 1985")),
            ("1985-13-04", None),
            ("abt 1902", Some("ABT 1902")),
            ("bet 4 May 1890 and 1899", Some("BET 4 MAY 1890 AND 1899")),
            ("@#DJULIAN@ 25 DEC 1899", Some("@#DJULIAN@ 25 DEC 1899")),
            ("INT 1900 (WWI era)", Some("INT 1900 (WWI era)")),
            ("44 BCE", Some("44 BCE")),
            ("about 1902", None),
            ("May 4, 1985", None),
        ] {
            assert_eq!(gedcom(date).as_deref(), text, "{date}");
        }
    }

    #[test]
    fn reads_well() {
        for (date, text) in [
            ("BET 1 JAN 1890 AND 1899", "between 1 Jan 1890 and 1899"),
            ("@#DJULIAN@ 25 DEC 1899", "25 Dec 1899 (Julian calendar)"),
            ("HEBREW 2 TVT 5758", "2 Tevet 5758 (Hebrew calendar)"),
            ("INT 1900 (WWI era)", "1900 (WWI era)"),
            ("1995-07-15", "1995-07-15"),
        ] {
            assert_eq!(readable(date), text);
        }
    }
}
