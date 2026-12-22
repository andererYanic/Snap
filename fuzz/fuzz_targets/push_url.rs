//! Push-Adressen und Weck-Nachrichten aus fremder Eingabe. Invarianten: `PushUrl::parse` stürzt
//! nie ab; eine angenommene Adresse ist immer `https`, ohne Zugangsdaten, ohne abweichenden Port
//! und mit öffentlichem Domainnamen – und lässt sich erneut parsen (stabil). `parse_body` rundet.
#![no_main]
use libfuzzer_sys::fuzz_target;
use space_core::push::{parse_body, valid_wake_key, PushUrl, BODY_LEN};

fuzz_target!(|data: &[u8]| {
    let s = String::from_utf8_lossy(data);

    // Beliebige Eingabe als Adresse: darf nie paniken.
    if let Ok(u) = PushUrl::parse(&s) {
        let a = u.as_str();
        assert!(a.starts_with("https://"), "{a}");
        assert!(!a.contains('@'), "keine Zugangsdaten: {a}");
        assert!(!a.contains('#'), "kein Fragment: {a}");
        assert!(a.len() <= 512);
        let dom = u.domain();
        assert!(dom.contains('.') && dom != "localhost");
        // Erneut parsen ergibt dieselbe (normalisierte) Adresse.
        let again = PushUrl::parse(a).expect("normalisierte Adresse ist wieder gültig");
        assert_eq!(again.as_str(), a);
        assert_eq!(again.domain(), dom);
    }

    // Weck-Schlüssel-Prüfung paniknie.
    let _ = valid_wake_key(&s);

    // Weck-Nachricht: genau BODY_LEN Byte runden; alles andere wird abgelehnt.
    let parsed = parse_body(data);
    if data.len() != BODY_LEN {
        assert!(parsed.is_none());
    }
    if let Some(tag) = parsed {
        assert_eq!(&data[2..], &tag);
    }
});
