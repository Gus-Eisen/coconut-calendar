use super::*;

#[test]
fn folded_request_preserves_identity_and_resolves_the_iana_zone() {
    let sample = include_str!("request.ics");
    for input in [sample.to_owned(), sample.replace('\n', "\r\n")] {
        let event = Invitation::read(input.as_bytes()).unwrap();
        assert_eq!(event.uid, "example-event-01@example.invalid");
        assert_eq!(event.organizer, "organizer@example.invalid");
        assert_eq!(event.summary, "Coconut interoperability TEST — no meeting");
        assert_eq!(event.start.timezone(), Tz::America__Chicago);
        assert_eq!(event.start.to_utc().to_rfc3339(), "2027-01-14T15:00:00+00:00");
        assert_eq!(event.end.to_utc().to_rfc3339(), "2027-01-14T15:30:00+00:00");
        let message = event.message();
        assert!(message.contains("America/Chicago"));
        assert!(!message.contains("100000001") && !message.contains("guest@"));
    }
}

#[test]
fn utc_request_unfolds_bytes_before_decoding_and_unescapes_text_once() {
    let input = b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:request\r\nBEGIN:VEVENT\r\n\
        UID:a\\,b\r\nORGANIZER;CN=\"Example: A; B\":MAILTO:a+b@example.invalid\r\n\
        DTSTART:20270703T233000Z\r\nDTEND;VALUE=DATE-TIME:20270704T003000Z\r\n\
        SUMMARY:Caf\xc3\r\n\t\xa9\\, tea\\; A\\\\B\\nC\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let event = Invitation::read(input.as_slice()).unwrap();
    assert_eq!(event.summary, "Café, tea; A\\B C");
    assert_eq!(event.uid, "a,b");
    assert_eq!(event.organizer, "a+b@example.invalid");
    assert_eq!(event.start.timezone(), Tz::UTC);
    assert_eq!(event.end - event.start, chrono::TimeDelta::hours(1));
}

#[test]
fn rejects_unsupported_or_ambiguous_requests() {
    let sample = include_str!("request.ics");
    for (from, to) in [
        ("METHOD:REQUEST", "METHOD:CANCEL"), ("STATUS:CONFIRMED", "STATUS:CANCELLED"),
        ("METHOD:REQUEST", "METHOD:REQUEST\nmethod:request"), ("VERSION:2.0", "VERSION:1.0"),
        ("SEQUENCE:0", "SEQUENCE:1"), ("SEQUENCE:0", "SEQUENCE:-1"),
        ("SEQUENCE:0", "SEQUENCE:"), ("SEQUENCE:0", "SEQUENCE:bad"),
        ("SUMMARY:", "SUMMARY:https://example.invalid/?token=secret "),
        ("SUMMARY:", "SUMMARY:meet.google.com/abc "),
        ("UID:", "UID:second\nUID:"), ("UID:", "X-UID:"), ("SUMMARY:", "SUMMARY:bad\\x"),
        ("SUMMARY:", "SUMMARY:\u{202e}spoof"), ("SUMMARY:", "SUMMARY:\0"),
        ("CN=Bob", "SENT-BY=\"mailto:b@example.invalid\""), ("CN=Bob", "CN=\"unterminated"),
        ("RSVP=", "DELEGATED-TO=\"mailto:b@example.invalid\";RSVP="),
        ("NEEDS-ACTION", "DELEGATED"), ("mailto:organizer", "https://organizer"),
        ("organizer@example.invalid", "o@example.invalid?bcc=b@example.invalid"),
        ("END:VEVENT", "END:VEVENT\nBEGIN:VEVENT\nEND:VEVENT"),
        ("END:VEVENT", "END:VTODO"), ("END:VCALENDAR", ""), ("END:VCALENDAR", "END:VCALENDAR\nx"),
        ("America/Chicago", "Custom/Unknown"), ("TZID:America/Chicago", "TZID:Europe/Paris"),
        (";TZID=America/Chicago:", ":"), (";TZID=America/Chicago:", ";VALUE=DATE:"),
        ("T090000", "T090000Z"), ("T093000", "T085959"), ("T093000", "T090000"),
        ("20270114T093000", "20270314T023000"), ("SUMMARY:", "SUMMARY:<a>"),
        ("20270114T093000", "20271107T013000"), ("T090000", "T096000"),
    ] {
        let input = sample.replace(from, to);
        assert!(Invitation::read(input.as_bytes()).is_none(), "{from} -> {to}");
    }
    for extra in [
        "rrule:FREQ=DAILY", "RDATE:20270114T150000Z", "EXDATE:20270114T150000Z",
        "RECURRENCE-ID:20270114T150000Z", "BEGIN:VALARM\nEND:VALARM",
        "ATTACH:file:///tmp/other", "URL:https://example.invalid", "X-ALT-DESC:<b>x</b>",
    ] {
        let input = sample.replace("END:VEVENT", &format!("{extra}\nEND:VEVENT"));
        assert!(Invitation::read(input.as_bytes()).is_none(), "{extra}");
    }
}

#[test]
fn bounds_reads_even_for_streams_and_rejects_invalid_encoding() {
    let mut stream = std::io::repeat(b'x');
    let mut limited = (&mut stream).take(100000);
    assert!(Invitation::read(&mut limited).is_none());
    assert_eq!(limited.limit(), 100000 - 65537);
    let sample = include_str!("request.ics");
    let long = sample.replace("DESCRIPTION:", &format!("DESCRIPTION:{}", "x".repeat(4096)));
    assert!(Invitation::read(long.as_bytes()).is_none());
    let mut bytes = sample.as_bytes().to_vec();
    bytes[20] = 0xff;
    assert!(Invitation::read(bytes.as_slice()).is_none());
}
