use chrono::{DateTime, NaiveDateTime, TimeZone, Timelike};
use chrono_tz::Tz;
use std::{collections::HashMap, io::Read};

use super::Timing;

pub struct Invitation {
    uid: String,
    summary: String,
    organizer: String,
    start: DateTime<Tz>,
    end: DateTime<Tz>,
}

impl Invitation {
    pub fn read(input: impl Read) -> Option<Self> {
        let mut bytes = Vec::new();
        input.take(65537).read_to_end(&mut bytes).ok()?;
        if bytes.len() > 65536 { return None; }

        // A fold can split a UTF-8 character. Remove it before decoding.
        let mut unfolded = Vec::with_capacity(bytes.len());
        for line in bytes.split_inclusive(|&byte| byte == b'\n') {
            let line = match line.strip_suffix(b"\n") {
                Some(body) => body.strip_suffix(b"\r").unwrap_or(body),
                None => line,
            };
            if line.is_empty() || line.contains(&b'\r') { return None; }
            if matches!(line.first(), Some(b' ' | b'\t')) {
                if unfolded.is_empty() { return None; }
                unfolded.extend_from_slice(&line[1..]);
            } else {
                if !unfolded.is_empty() { unfolded.push(b'\n'); }
                unfolded.extend_from_slice(line);
            }
        }

        let text = std::str::from_utf8(&unfolded).ok()?;
        let mut calendar = Calendar::default();
        for line in text.split('\n') {
            if line.len() > 4096 || line.chars().any(|c| c.is_control() || matches!(c,
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )) { return None; }
            calendar.push(Property::parse(line)?)?;
        }
        calendar.invitation()
    }

    pub fn uid(&self) -> &str { &self.uid }
    pub fn organizer(&self) -> &str { &self.organizer }
    pub fn title(&self) -> &str { &self.summary }

    pub fn timing(&self) -> Timing {
        Timing::Timed {
            start: self.start.naive_local(), end: self.end.naive_local(),
            time_zone: self.start.timezone(),
        }
    }

    pub fn message(&self) -> String {
        let format = if self.start.second() == 0 && self.end.second() == 0 {
            "%b %-d, %Y · %-I:%M %p %Z"
        } else {
            "%b %-d, %Y · %-I:%M:%S %p %Z"
        };
        format!(
            "{}\n\nOrganizer (unverified)\n{}\n\nStarts {}\nEnds {}\n{}",
            self.summary, self.organizer, self.start.format(format), self.end.format(format),
            self.start.timezone(),
        )
    }
}

#[derive(Default, PartialEq)]
enum Section {
    #[default]
    Start,
    Calendar,
    Zone,
    Daylight,
    Standard,
    Event,
    AfterEvent,
    End,
}

#[derive(Default)]
struct Calendar<'a> {
    section: Section,
    zone: Option<Tz>,
    fields: HashMap<String, Property<'a>>,
}

impl<'a> Calendar<'a> {
    fn push(&mut self, property: Property<'a>) -> Option<()> {
        use Section::*;
        let name = property.name.as_str();
        let value = property.value;
        if matches!(name, "BEGIN" | "END") {
            self.section = match (&self.section, name, value.to_ascii_uppercase().as_str()) {
                (Start, "BEGIN", "VCALENDAR") => Calendar,
                (Calendar, "BEGIN", "VTIMEZONE") if self.zone.is_none() => Zone,
                (Zone, "BEGIN", "DAYLIGHT") => Daylight,
                (Zone, "BEGIN", "STANDARD") => Standard,
                (Daylight, "END", "DAYLIGHT") | (Standard, "END", "STANDARD") => Zone,
                (Zone, "END", "VTIMEZONE") if self.zone.is_some() => Calendar,
                (Calendar, "BEGIN", "VEVENT") => Event,
                (Event, "END", "VEVENT") => AfterEvent,
                (AfterEvent, "END", "VCALENDAR") => End,
                _ => return None,
            };
            return Some(());
        }

        match (&self.section, name) {
            (Calendar, "VERSION") if value == "2.0" => {}
            (Calendar, "METHOD") if value.eq_ignore_ascii_case("REQUEST") => {}
            (Calendar, "CALSCALE") if value.eq_ignore_ascii_case("GREGORIAN") => {}
            (Calendar, "PRODID") => {}
            (Zone, "TZID") if self.zone.is_none() => {
                self.zone = Some(value.parse().ok()?);
                return Some(());
            }
            // Only the bundled IANA database supplies offsets. Never expand file rules.
            (Zone, "X-LIC-LOCATION") |
            (Daylight | Standard, "TZOFFSETFROM" | "TZOFFSETTO" | "TZNAME" | "DTSTART" | "RRULE") => {
                return Some(());
            }
            (Event, "ATTENDEE") => return property.mailbox().map(|_| ()),
            (Event, "ORGANIZER" | "UID" | "SUMMARY" | "DTSTART" | "DTEND") => {}
            (Event, "STATUS") if matches!(value, "CONFIRMED" | "TENTATIVE") => {}
            (Event, "SEQUENCE") if value == "0" => {}
            (Event, "DTSTAMP" | "CREATED" | "LAST-MODIFIED" | "DESCRIPTION" | "LOCATION" |
                "TRANSP" | "X-MICROSOFT-CDO-OWNERAPPTID" | "INVITATION-TOKEN" |
                "GUEST-CANNOT-INVITE-OTHERS") => {}
            _ => return None,
        }
        self.fields.insert(property.name.clone(), property).is_none().then_some(())
    }

    fn invitation(self) -> Option<Invitation> {
        if self.section != Section::End { return None; }
        self.fields.get("VERSION")?;
        self.fields.get("METHOD")?;
        let start = self.fields.get("DTSTART")?.time()?;
        let end = self.fields.get("DTEND")?.time()?;
        if end <= start || end.timezone() != start.timezone()
            || self.zone.is_some_and(|zone| zone != start.timezone()) { return None; }
        let uid = self.fields.get("UID")?.text()?;
        if uid.contains('\n') { return None; }
        let summary = self.fields.get("SUMMARY")?.text()?.replace('\n', " ").trim().to_string();
        let mut links = linkify::LinkFinder::new();
        links.kinds(&[linkify::LinkKind::Url]).url_must_have_scheme(false);
        if summary.contains("://") || links.links(&summary).next().is_some() { return None; }
        Some(Invitation {
            uid, summary,
            organizer: self.fields.get("ORGANIZER")?.mailbox()?.into(), start, end,
        })
    }
}

struct Property<'a> {
    name: String,
    value: &'a str,
    zone: Option<Tz>,
}

impl<'a> Property<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let mut quoted = false;
        let mut parts = Vec::new();
        let mut start = 0;
        for (index, byte) in line.bytes().enumerate() {
            match byte {
                b'"' => quoted = !quoted,
                b';' | b':' if !quoted => {
                    parts.push(&line[start..index]);
                    if parts.len() > 16 { return None; }
                    start = index + 1;
                    if byte == b':' { break; }
                }
                _ => {}
            }
        }
        if !line[..start].ends_with(':') { return None; }
        let name = parts[0].to_ascii_uppercase();
        let mut zone = None;
        let mut seen = Vec::new();
        for part in &parts[1..] {
            let (key, value) = part.split_once('=')?;
            let key = key.to_ascii_uppercase();
            let value = match value.strip_prefix('"') {
                Some(inner) => inner.strip_suffix('"')?,
                None => value,
            };
            if value.is_empty() || value.contains('"') || seen.contains(&key) { return None; }
            match (name.as_str(), key.as_str()) {
                ("DTSTART" | "DTEND", "TZID") => zone = Some(value.parse().ok()?),
                ("DTSTART" | "DTEND", "VALUE") if value.eq_ignore_ascii_case("DATE-TIME") => {}
                ("ORGANIZER" | "ATTENDEE", "CN") => {}
                ("ATTENDEE", "CUTYPE") if value.eq_ignore_ascii_case("INDIVIDUAL") => {}
                ("ATTENDEE", "PARTSTAT") if matches!(value.to_ascii_uppercase().as_str(),
                    "NEEDS-ACTION" | "ACCEPTED" | "DECLINED" | "TENTATIVE"
                ) => {}
                ("ATTENDEE", "ROLE" | "RSVP" | "X-NUM-GUESTS") => {}
                _ => return None,
            }
            seen.push(key);
        }
        Some(Self { name, value: &line[start..], zone })
    }

    fn text(&self) -> Option<String> {
        if self.value.len() > 255 || self.value.contains(['<', '>']) { return None; }
        let mut text = String::new();
        let mut chars = self.value.chars();
        while let Some(c) = chars.next() {
            text.push(match c {
                '\\' => match chars.next()? {
                    'n' | 'N' => '\n',
                    c @ (',' | ';' | '\\') => c,
                    _ => return None,
                },
                ',' | ';' => return None,
                _ => c,
            });
        }
        (!text.trim().is_empty()).then_some(text)
    }

    fn mailbox(&self) -> Option<&str> {
        let (scheme, address) = self.value.split_once(':')?;
        let (local, domain) = address.split_once('@')?;
        if !scheme.eq_ignore_ascii_case("mailto") || address.len() > 254
            || local.is_empty() || local.starts_with('.') || local.ends_with('.')
            || local.contains("..") || !local.bytes().all(|b| b.is_ascii_alphanumeric()
                || b"._+-".contains(&b)) { return None; }
        for label in domain.split('.') {
            if label.is_empty() || label.starts_with('-') || label.ends_with('-')
                || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return None; }
        }
        Some(address)
    }

    fn time(&self) -> Option<DateTime<Tz>> {
        let (value, zone) = match (self.value.strip_suffix('Z'), self.zone) {
            (Some(utc), None) => (utc, Tz::UTC),
            (None, Some(zone)) => (self.value, zone),
            _ => return None,
        };
        if value.len() != 15 || !value.bytes().enumerate().all(|(i, b)| {
            if i == 8 { b == b'T' } else { b.is_ascii_digit() }
        }) || value.ends_with("60") { return None; }
        let local = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").ok()?;
        zone.from_local_datetime(&local).single()
    }
}

#[cfg(test)]
mod tests;
