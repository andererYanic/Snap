//! OnlyOffice-JWT (HS256) aus fremder Eingabe. Invarianten: `jwt_verify` stürzt nie ab, und ein
//! vom Angreifer geliefertes Token verifiziert nie gegen ein anderes Geheimnis als das echte.
//! Zusätzlich: selbst signierte Token runden korrekt (Rumpf kommt unverändert zurück).
#![no_main]
use libfuzzer_sys::fuzz_target;
use space_core::office::{jwt_sign, jwt_verify};

fuzz_target!(|data: &[u8]| {
    let s = String::from_utf8_lossy(data);
    // Beliebige Eingabe als Token: darf nie paniken.
    let _ = jwt_verify("geheim-geheim-geheim", &s);
    // Ein fremdes Token verifiziert nie gegen ein anderes Geheimnis.
    if jwt_verify("das-echte-geheimnis", &s).is_some() {
        assert!(jwt_verify("ein-anderes-geheimnis", &s).is_none());
    }
    // Selbst signierte Token runden: der Rumpf (als String) kommt unverändert zurück.
    let claims = serde_json::json!({ "x": s.chars().take(64).collect::<String>() });
    let tok = jwt_sign("das-echte-geheimnis", &claims).unwrap();
    assert_eq!(jwt_verify("das-echte-geheimnis", &tok).as_ref(), Some(&claims));
    assert!(jwt_verify("ein-anderes-geheimnis", &tok).is_none());
});
