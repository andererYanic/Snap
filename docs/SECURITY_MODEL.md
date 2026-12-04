# Bedrohungsmodell

Stand: 2026-11-05 · Gilt für Daemon, CLI und Protokolle in diesem Repository.

## Was Snap schützt

| Schutzgut | Ziel |
|---|---|
| Dateiinhalte | Nur Geräte/Personen mit ausdrücklicher Berechtigung erhalten Inhalte. |
| Dateilisten (Ledger) | Nur gekoppelte Geräte mit `catalog.read`; Einträge sind fälschungssicher signiert. |
| Node-Schlüssel (`secret.key`) | Verlässt das Gerät nie; Rechte 0600. |
| Lokales System | Kein Zugriff über Snap auf Dateien außerhalb freigegebener Ordner; kein Fernsteuern. |
| Verfügbarkeit | Fehlerhafte oder bösartige Gegenstellen dürfen Abgleich und Daemon nicht dauerhaft blockieren. |

## Akteure und Vertrauen

| Akteur | Vertrauen | Darf |
|---|---|---|
| Lokaler Benutzer (gleiche uid) | voll | alles über den IPC-Socket |
| Andere lokale Benutzer | keines | nichts – Socket-Ordner 0700, Socket 0600, `SO_PEERCRED` |
| Gekoppeltes Gerät | begrenzt | nur gewährte Rechte; Standard `catalog.read`; beim Koppeln vorausgewählt: Vollzugriff (siehe unten) |
| Fremder mit Ticket | begrenzt | genau die eine per `publish` freigegebene Datei |
| Fremder ohne Ticket | keines | nichts (auch nicht prüfen, ob ein Hash vorhanden ist) |
| Relais / Netzbeobachter | keines | sieht verschlüsselten Verkehr und Metadaten (wer mit wem, wann) |

## Mechanismen

- **Transport:** QUIC/TLS (Iroh), Identität = Ed25519-Schlüssel der Node; die Gegenseite wird
  immer aus TLS bestimmt, nie aus Nachrichteninhalten.
- **Pairing:** Einmal-Code mit 256-Bit-Token (OS-Zufall), 10 min, einmalig, nur im Speicher,
  Vergleich in konstanter Zeit. TLS beweist dem Beitretenden die Identität des Gastgebers.
  **Seit 2026-11-27 mit Bestätigung:** Beide Geräte zeigen einen sechsstelligen Prüfcode aus der
  TLS-Sitzung (eigenes Exporter-Label); das einladende Gerät koppelt erst, wenn der Nutzer dort
  bestätigt (höchstens 2 Minuten, sonst abgelehnt). Ein abgefangener oder weitergegebener Code
  allein reicht damit nicht mehr; der Versuch verbraucht ihn. Tests: `core/tests/pairing.rs`.
- **Rechte:** eine Prüfstelle (`api/auth.rs`) für alle Operationen und Blob-Anfragen;
  ordnergebundene Rechte mit kanonisierten Pfaden, Symlink-Auflösung, Verbot von `..`/`.`;
  Snap-Daten, Socket und Systempfade sind immer gesperrt; `admin` für Geräte gesperrt.
- **Ledger:** jeder Eintrag vom Ursprungsgerät signiert; strenge Prüfung relativer Pfade;
  ungültige Einträge werden einzeln verworfen.
- **Freigaben:** Symlinks werden nie verfolgt; keine absoluten Pfade im Ledger.
- **Texterkennung (OCR):** läuft vollständig auf dem Gerät (Tesseract, keine Netzverbindung, keine
  Google-Dienste). Android dekodiert das Bild (höchstens 3000 px Kantenlänge), an Tesseract gehen nur
  Pixel – Tesseract/Leptonica lesen selbst keine Dateien von außen. Die Sprachdaten kommen aus der
  App (beim Bau per Prüfsumme gesichert). Der erkannte Text wird nicht gespeichert.
- **Bildformate von außen:** RAW-Fotos werden nicht entwickelt; ein eigener Parser sucht nur die
  eingebettete JPEG-Vorschau (jeder Versatz gegen die Dateigröße geprüft, höchstens 64 IFDs, 1024
  Einträge je IFD, Verschachtelung 4, Schleifen erkannt, Vorschau ≤ 64 MB) und gibt sie an den
  JPEG-Decoder mit dessen Grenzen. Fuzz-Ziel `raw_preview`. SVGs zeigt Android erst nach Bereinigung
  (keine Skripte, Fremdinhalte, Ereignis-Attribute, Entitäten oder Verweise nach außen – nur `#id`
  und eingebettete Bilder), damit eine Grafik beim Ansehen nichts nachlädt.
- **Volltextsuche:** Der Inhalt von Dokumenten wird nur lokal in `index.db` erfasst (nie an andere
  Geräte). Dateien kommen von außen: Größen begrenzt (Text 2 MB, Dokumente 50 MB, je Datei höchstens
  100 000 Zeichen, PDFs nur die ersten 50 Seiten), Leser mit eigenen Grenzen, Abstürze abgefangen.
  Suchbegriffe werden als Phrasen übergeben, die FTS5-Syntax von außen gilt wörtlich. Fuzz-Ziel
  `content_pdf`. Versteckte Dateien und der Tresor werden nie erfasst.
- **Favoriten / Zuletzt geöffnet:** nur lokal in den Einstellungen der App, nie abgeglichen.
- **Sicherheitsübersicht:** nur lesend und nur lokal (für Geräte `admin`, also gesperrt). Zeigt Rechte
  je Gerät (über das Übliche hinausgehende hervorgehoben), Freigaben, „Alle Dateien“, aktive Links,
  Snap-Drop-Sichtbarkeit, Tresor, abgewiesene Zugriffe der letzten 7 Tage und das Relais – mit
  Hinweisen als Code und Werten, damit die Oberflächen sie übersetzen. Test: `core/tests/security.rs`.
- **Tresor:** Argon2id (64 MiB, 3 Durchläufe) → AES-256-GCM-verpackter 256-Bit-Tresorschlüssel;
  Dateien blockweise AES-256-GCM mit Reihenfolge und Ende im AAD, Namen nur im verschlüsselten
  Verzeichnis; Schlüssel nur im Speicher, Sperre nach 5 min bzw. beim Verlassen der App, wachsende
  Wartezeit nach falschen Versuchen; Wiederherstellungscode (160 Bit) nur beim Anlegen sichtbar.
  Nie in Freigaben, Sync, Suche oder Vorschaubildern; Passwörter erscheinen nie in Protokollen.
  Einzelheiten und Grenzen: `docs/VAULT_FORMAT.md`. Tests: `core/tests/vault.rs`, Fuzz-Ziel
  `vault_object`.
- **Ablaufende Snap-Drop-Sendungen:** Der Absender kann eine Frist vorschlagen (nur 1 h, 1 Tag,
  7 Tage – andere Werte lehnt der Empfänger ab), der Empfänger kann zusätzlich selbst eine setzen
  (`drop_expire_days`); es gilt die kürzere. Fällige Dateien landen im Papierkorb (nie über Symlinks,
  verschobene werden übersprungen). Das ist eine Abmachung, kein Schutz: Der Empfänger kann vorher
  kopieren – so steht es auch in der App. Ohne Frist bleibt das Angebotsformat unverändert.
- **Zwei-Wege-Sync (Pins mit `two_way`):** lokale Änderungen am Spiegel gehen ausschließlich über
  die Fernoperationen zum Ursprung und damit durch dessen Rechteprüfung (`files.write`, für Ersetzen
  und Löschen zusätzlich `files.delete`, ordnergebunden, nie Standard), Massenschutz und Audit-Log.
  Ersetzte und gelöschte Dateien landen auf beiden Seiten im Papierkorb, nie endgültig. Vor dem
  Senden wird der Katalog des Ursprungs aufgefrischt; hat er inzwischen eine neuere Fassung, gewinnt
  diese. Mehr als 20 Löschungen in einem Abgleich (in beide Richtungen) werden angehalten, bis der
  Nutzer bestätigt; ein verschwundener Spiegel-Ordner (z. B. ausgehängter Speicher) löst nie
  Löschungen beim Ursprung aus. Versteckte und temporäre Dateien werden nie gesendet. Tests:
  `core/tests/twoway.rs` (u. a. ohne Rechte, Offline-Konflikt, Massenlöschung, Zentrale).
- **Smart-Pinning:** Zielpfade aus fremden Einträgen werden streng geprüft (relativer Pfad,
  Freigabe- und Ordnername), es wird nie durch Symlinks geschrieben, Ziele müssen normale Dateien
  sein; lokal veränderte Kopien werden nie überschrieben oder gelöscht; Kontingent begrenzt den Platz.
  Ersatzquellen liefern nur, wenn sie selbst das Recht dazu vergeben haben.
- **Live-Verbindungen:** nur Hinweise (keine Daten), nur mit `catalog.read` in beide Richtungen,
  Frames ≤ 4 KiB, ≤ 50 Nachrichten/s, strikte Nachrichtentypen; Entzug trennt sofort.
  **Speichermeldung (Live-Protokoll 2):** Jede Seite meldet nur Summen (gesamt/frei) über die
  Laufwerke ihrer Freigaben – keine Ordner- oder Laufwerksnamen – und nur an Geräte, die bei ihr
  `catalog.read` haben (gleiche Prüfstelle). Empfangene Werte werden geprüft (0 < gesamt ≤ 1 EiB,
  frei ≤ gesamt, keine Zusatzfelder); Unsinn beendet die Verbindung. Übernahme höchstens alle 5 s
  je Gerät, Entkoppeln löscht den gemeldeten Wert. Gegenstellen mit Protokoll 1 bleiben verbunden,
  bekommen aber keine Meldung. Angriffstests: fremd, alt, manipuliert (5 Varianten), Flut,
  entzogenes Recht, entkoppelt.
- **Snap Drop im Hintergrund (Android):** Wecken per Bluetooth-Werbung mit kurzlebigem Tag
  (HMAC-SHA256 über die 15-Minuten-Epoche mit einem aus dem Kontakt-Geheimnis abgeleiteten
  Weck-Schlüssel); geprüft wird in konstanter Zeit und gedrosselt, das Tag weckt nur – Annehmen,
  Prüfcode und verschlüsselte Übertragung bleiben unverändert. Weck-Schlüssel nie über die API,
  nur als private Datei (0600). Details und Risiken: [`DROP.md`](DROP.md#im-hintergrund-android).
- **Snap Drop von überall:** eigener Fern-Endpunkt mit dauerhaftem Schlüssel, nimmt nur
  gespeicherte Kontakte an (Kontakt-Tag), je Kontakt abschaltbar; die Kennung erfährt ein
  Empfänger erst nach dem Annehmen; der Sender prüft den Drop-Schlüssel gegen den Kontakt.
  Angriffstests in `core/tests/drop.rs` (Fremde, abgeschaltete Kontakte, manipulierte Adresse).
- **„Alle Dateien“:** eine Freigabe der Speicherwurzel (Android: gemeinsamer Speicher; sonst das
  Home-Verzeichnis) für alle gekoppelten Geräte, auch künftige – Standard aus, nur nach
  Bestätigung (Desktop: nativer Dialog). Ausgenommen beim Erfassen: versteckte Ordner,
  `Android/data|obb|media`, Snap-eigene Ordner (Daten, Spiegel, Downloads anderer Geräte,
  Papierkorb); geschützte Pfade bleiben zusätzlich bei jeder Leseanfrage gesperrt. Sicher erst
  durch die Kopplungs-Bestätigung (ein weitergegebener Code genügt nicht mehr).
- **Zwischenablage zwischen eigenen Geräten (`snap/clip/1`):** nur mit dem ausdrücklich vergebenen
  Recht `clipboard.write` (nie Standard, in eine Richtung, sofort entziehbar); alle anderen werden
  vor dem ersten Lesen abgewiesen, entkoppelte erfahren es (Code 3). Eine Nachricht ≤ 64 KB, strikte
  Felder, Text ohne Steuer- und Formatzeichen, höchstens 30 je Minute und Gerät. Der Inhalt wird nie
  protokolliert und nie gespeichert; ohne verbundene Oberfläche hält ihn der Dienst bis zu 5 Minuten
  im Speicher. Automatisches Senden ist je Gerät und nur lokal einstellbar (Standard aus); Android
  liest die Zwischenablage nur, solange Snap im Vordergrund ist. Angriffstests: `core/tests/clipboard.rs`,
  Fuzz-Ziel `clip_request`.
- **Gerät finden (`snap/ring/1`):** nur mit dem ausdrücklich vergebenen Recht `device.ring` („Klingeln
  lassen“, nie Standard, in eine Richtung, sofort entziehbar); alle anderen werden vor dem ersten
  Lesen abgewiesen. Die Nachricht kennt nur „klingeln“ oder „stoppen“ – Dauer (30 s) und Lautstärke
  bestimmt allein das klingelnde Gerät; höchstens 6 Anfragen je Minute und Gerät, jede im Audit-Log.
  Android stellt die Wecker-Lautstärke danach zurück. Angriffstests: `core/tests/ring.rs`, Fuzz-Ziel
  `ring_request`.
- **Entkoppeln in beide Richtungen:** Wer entkoppelt, schließt die Verbindung mit dem
  Anwendungscode 3 („unpaired“). Der Code kommt im verschlüsselten, per TLS als genau dieses Gerät
  ausgewiesenen QUIC-Kanal an und wirkt **nur auf den Absender selbst** – kein Gerät kann so ein
  drittes entkoppeln, Wiedereinspielen ist durch QUIC ausgeschlossen. Ist die Gegenseite offline,
  antwortet das entkoppelnde Gerät 90 Tage lang auf jeden Verbindungsversuch (Live, Ledger,
  Fernzugriff, Vorschaubilder) mit diesem Code; danach und für nie gekoppelte Geräte nur mit
  „nicht gekoppelt“ (Code 1), der nichts auslöst – so entkoppelt z. B. eine Neuinstallation nichts,
  und Fremde erfahren nicht, wen ein Gerät kennt. Beide Seiten löschen Katalog, Rechte, Adressen,
  wartende Aufträge, Offline-Kopien (nur unveränderte) und Vorschaubilder; die App leert den Cache
  geöffneter Dateien. Einträge entkoppelter Geräte werden auch über Dritte oder aus einem noch
  laufenden Abgleich nicht wieder übernommen, und der Namensabgleich koppelt nie neu.
  Ausdrücklich heruntergeladene Dateien bleiben. Rest: Eine einzelne bereits laufende
  Blob-Übertragung kann noch zu Ende gehen (neue Anfragen werden sofort abgewiesen).
  Angriffstests: `core/tests/unpair.rs` (sofort, offline, Neuinstallation, fremder und dritter Absender).
- **Lokale Suche & Explorer:** Index und Dateisystem-Zugriff sind nur lokal nutzbar (Recht `admin`,
  für Geräte gesperrt). Der Index liegt im privaten Datenordner (0700) und wird nicht repliziert.
  Die Snap-Daten werden weder indexiert noch als Suchort angenommen, auch nicht über Symlinks.
  Symlinks werden erfasst, aber nicht verfolgt. Suchbegriffe gehen nur als Parameter in die
  Datenbank; FTS5-Syntax wird neutralisiert (Fuzz-Ziel `search_query`). Zu große Antworten werden
  als Fehler gemeldet, statt die Verbindung abzubrechen.
- **Dateioperationen:** nie stillschweigend überschreiben (`RENAME_NOREPLACE`, „ersetzen“ nur
  über den Papierkorb); Symlinks werden weder beim Kopieren noch beim Löschen verfolgt;
  `.trashinfo` gilt als fremde Eingabe (strenger Parser, nur absolute Ziele ohne `..`, Fuzz-Ziel
  `trashinfo`). Papierkorb-Ordner müssen echte Ordner sein (keine Symlinks) und dem Benutzer
  gehören – außer auf Android: Der gemeinsame Speicher (FUSE) meldet dort nie die App als
  Besitzer, und jede App mit Speicherzugriff kann ihn ohnehin ändern; die Prüfung schützte dort
  nichts und ließ den Papierkorb scheitern.
- **Vorschaubilder & Metadaten:** Dateien fremder Herkunft werden nur mit reinen Rust-Decodern
  gelesen. Abmessungen und Speicherbedarf werden *vor* dem Decodieren selbst geprüft, weil nicht
  jeder Decoder seine Grenzen einhält: Per Fuzzing wurde eine 43-Byte-GIF-Datei gefunden, die
  ~780 MB reservierte. Höchstens 2 Decodierungen laufen gleichzeitig, Panics werden abgefangen,
  `O_NOFOLLOW`. `lofty` 0.25.5 hängt bei AAC mit Frame-Länge 0 in einer Endlosschleife (ebenfalls
  per Fuzzing gefunden); für AAC wird die Dauer deshalb nicht berechnet. Fuzz-Ziel `media`.
  Restrisiko: Endlosschleifen in weiteren Parsern lassen sich ohne Prozess-Isolation nicht
  abbrechen. Für die Mobile-Einbettung wird geprüft, die Decoder in einem eigenen Prozess bzw.
  einer eigenen Erweiterung auszuführen.
- **Streaming (lokaler HTTP-Server):** nur `127.0.0.1` (zusätzlich Loopback-Prüfung je
  Verbindung), Adressen mit 256-Bit-Token aus dem Betriebssystem-Zufall (12 h Gültigkeit ohne
  Nutzung, höchstens 1 000), Host-Kopf muss `127.0.0.1:<port>`/`localhost:<port>` sein (Schutz
  vor DNS-Rebinding aus Webseiten), nur GET/HEAD, hyper als HTTP-Parser, Kopf-Zeitlimit,
  höchstens 64 Verbindungen; `nosniff`, `no-store`, `no-referrer`. Daten sind BLAKE3/bao-
  verifiziert; das liefernde Gerät prüft seine Rechte bei jeder Anfrage. Fuzz-Ziel `stream_range`.
  Restrisiko: Andere lokale Prozesse, die eine Adresse kennen (z. B. aus der Prozessliste eines
  Players), können die Datei ebenfalls abrufen.
- **Vorschaubilder fremder Freigaben (`snap/thumb/1`):** nur gekoppelt, nur mit `files.read`,
  nur innerhalb von Freigaben ohne Symlinks auf dem Weg; Anfrage ≤ 4 KiB, Antwort ≤ 1 MiB;
  empfangene Bilder werden mit den begrenzten Decodern neu codiert, bevor sie im Cache landen.
- **Entpacken auf einem anderen Gerät (`Extract` über `snap/ops/1`, entschieden 2026-11-07):**
  braucht `files.read` am Archiv und `files.write` im Ordner; entpackt wird immer in einen neuen
  Ordner daneben (nie überschreiben, rückgängig machbar). Es gelten die Grenzen des Archivmoduls
  (100 000 Einträge, freier Platz minus Reserve, Verhältnis 1000 : 1, Zip-Slip und Links werden
  nie angelegt). Der Massenschutz zählt die Einträge des Archivs. Höchstens ein Entpacken je Gerät
  gleichzeitig, höchstens 5 falsche Passwörter je Gerät, Archiv und Stunde. Das Passwort reist nur
  in der verschlüsselten Verbindung, erscheint nie in `Debug`, Audit-Log oder Beschreibung und wird
  nie gespeichert – bei angehaltenen Anfragen liegt es höchstens eine Stunde im Speicher.
  Angriffstests: `core/tests/remote_ops.rs` (`remote_extract_*`), Fuzz-Ziel `ops_request`.
- **Hochladen (`Import` über `snap/ops/1`):** Das Ziel holt den Inhalt selbst per iroh-blobs. Ein
  Angebot gilt nur für genau dieses Gerät und diesen Hash (2 h) und wird danach zurückgezogen. Die
  Größe wird per BLAKE3/bao nachgewiesen und muss der Angabe entsprechen. Nur mit `files.write`;
  versteckte Namen sind verboten; hochgeladene Dateien sind nie ausführbar (0644) und
  überschreiben nie etwas („ersetzen“ nur mit `files.delete`, über den Papierkorb). Grenzen:
  `upload_daily_gb` je Gerät und Tag, `upload_reserve_gb` freier Platz. Hashes aus fremden
  Nachrichten werden streng geprüft (genau 64 Hex-Zeichen), denn `Hash::from_str` aus iroh-blobs
  stürzt bei Mehrbyte-Unicode ab (per Fuzzing gefunden).
- **Freigabelinks (Cloudflare Worker + R2):** Ende-zu-Ende-verschlüsselt (AES-256-GCM in
  64-KiB-Stücken, HKDF-SHA256, optional PBKDF2-SHA256 mit 600 000 Runden für ein Passwort; nur
  `ring` bzw. WebCrypto). Der Schlüssel steht nur im URL-Fragment, Speicher und Worker sehen nur
  Chiffretext. Stücknummer und Endmarke im Nonce erkennen Vertauschen und Abschneiden. Ein
  Kreuztest prüft die Browser-Implementierung gegen die Rust-Implementierung. Der Worker liefert
  nur GET/HEAD, strenge IDs, CSP `default-src 'none'`, `frame-ancestors 'none'`, keine fremden
  Skripte; Ablauf wird serverseitig durchgesetzt, abgelaufene Objekte werden gelöscht.
  Download-Grenzen über KV gelten nur näherungsweise. S3-Zugang mit SigV4 (geprüft gegen die
  AWS-Prüfwerte), nur HTTPS mit den Mozilla-Wurzelzertifikaten, Token nur für einen Bucket,
  gespeichert mit 0600; Geheimnisse werden verdeckt eingegeben, nie als Argument.
  **Restrisiken:** Wer den Link hat, hat die Datei (bis Ablauf/Widerruf). Cloudflare sieht
  Metadaten (Größe, Zeiten, IP-Adressen der Abrufer). Wer das Cloudflare-Konto übernimmt, könnte
  veränderten Seiten-Code ausliefern und Schlüssel abgreifen; dagegen hilft
  Zwei-Faktor-Anmeldung. Die Link-Geheimnisse liegen lokal in der Datenbank (privater
  Datenordner), damit Links später erneut angezeigt werden können.
- **Sicherungen:** Ende-zu-Ende-verschlüsselt (AES-256-GCM je Objekt, Objektname als AAD; IDs per
  HMAC-SHA256, damit das Ziel bekannte Dateien nicht erkennen kann); Hauptschlüssel verpackt mit
  Passwort (PBKDF2-SHA256, 600 000 Runden) und Wiederherstellungsschlüssel. Geladene Objekte werden
  gegen ihre ID geprüft; Manipulationen führen zu Fehlern statt falscher Daten (getestet).
  Wiederherstellen überschreibt nie, folgt keinen Symlinks (`create_new`), übernimmt keine
  setuid/setgid-Bits und verwirft ungültige oder doppelte Namen. Schlüsseldateien vom Ziel werden
  streng geprüft (Fuzz-Ziel `backup_keyfile`), die Inhaltsaufteilung hat ein eigenes Fuzz-Ziel.
  **Restrisiken:** Der Hauptschlüssel liegt auf dem sichernden Gerät (0600), damit Sicherungen
  ohne Eingabe laufen. Wer das Gerät übernimmt, kann die Sicherungen lesen. Wer Schreibzugriff
  auf das Ziel hat, kann Objekte löschen; Inhalte unbemerkt verändern kann er nicht.
- **Einstellungen:** nur lokal änderbar (für Geräte `admin`, also gesperrt), Wertebereiche
  geprüft; manipulierte gespeicherte Werte werden beim Laden verworfen.
- **Fernoperationen (`snap/ops/1`):** nicht gekoppelte Gegenstellen werden vor dem Lesen
  getrennt; nur relative Pfade innerhalb einer Freigabe, Symlinks auf dem Weg werden abgelehnt,
  Ziele zusätzlich kanonisiert geprüft; jede Operation läuft durch die zentrale Rechteprüfung
  mit ordnergebundenen Rechten und landet im Audit-Log. Löschen nur in den Papierkorb,
  endgültig nur mit `files.purge`. **Massenschutz** gegen kompromittierte Geräte: mehr als
  `ops_hourly_limit` Dateien pro Stunde → Bestätigung am Zielgerät (höchstens 100 offene Anfragen
  je Gerät). Frames ≤ 64 KiB, strikte Typen, Zeitlimits, ≤ 4 gleichzeitige Operationen
  (Fuzz-Ziel `ops_request`). Restrisiko: Ein Prozess *desselben Benutzers* auf dem Zielgerät
  könnte zwischen Prüfung und Ausführung einen Symlink austauschen (TOCTOU) – lokale Prozesse
  desselben Benutzers liegen außerhalb des Bedrohungsmodells.
- **Archive entpacken** (`fileops/archive.rs`, ZIP inkl. AES/ZipCrypto, tar, tar.gz): Archive
  gelten als feindlich. Entpackt wird in einen versteckten Arbeitsordner, der erst am Ende unter
  einem freien Namen sichtbar wird (Fehler/Abbruch hinterlassen nichts). Ein einziger Pfad mit
  `..`, absolutem Anfang, Laufwerksangabe, NUL-Byte, zu langem Namen oder mehr als 64 Ebenen lehnt
  das ganze Archiv ab. Verknüpfungen, Hardlinks und Gerätedateien werden nie angelegt, Rechte aus
  dem Archiv (setuid …) nie übernommen, Dateien nur mit `create_new` geschrieben. Gegen Zip-Bomben:
  ≤ 100 000 Einträge, entpackte Bytes ≤ freier Platz minus 512 MiB Reserve und ab 64 MiB höchstens
  1000-fache Archivgröße – gemessen beim Schreiben, nicht aus den Kopfdaten. Passwörter erscheinen
  nie in Protokollen. Nur reine Rust-Decoder (kein C-Code für fremde Archive). Fuzz-Ziel
  `archive_extract` prüft die Invarianten. Vorerst nur lokal; Entpacken auf anderen Geräten folgt
  mit eigenen Angriffstests. **Restrisiko:** ZipCrypto (altes ZIP-Verfahren) ist kryptografisch
  schwach – betrifft nur die Vertraulichkeit solcher Archive, nicht Snap.
- **Word-Leseansicht** (`docx.rs`): DOCX gilt als feindlich. Jeder ZIP-Teil höchstens 64 MiB
  (beim Lesen gemessen), höchstens 20 000 Blöcke und 16 MiB Text; kaputtes XML zeigt nur den
  lesbaren Anfang. XML ohne DTD und ohne eigene Entitäten (nur `&amp;` usw. und Zeichencodes) –
  kein XXE, kein „Billion Laughs“ (getestet). Bilder nur aus `word/`, nur Bildendungen, je
  ≤ 20 MiB, höchstens 100, unter eigenen Namen im App-Cache; Pfade mit `..`/absolut/URL werden
  verworfen. Links nur `http(s)`/`mailto`. Nur lokal (keine Anfrage für Geräte). Fuzz-Ziel
  `docx_read` prüft die Invarianten.
- **Eigene Schriftart (Android):** Nur auf Wunsch des Nutzers (Auswahldialog des Systems oder
  Dateimenü). Geprüft werden Größe (≤ 15 MB), Dateikopf (TrueType/OpenType) und ob Android die Datei
  lädt; erst dann ersetzt sie die bisherige (privater App-Speicher). Kaputte Schrift beim Start →
  Rückfall auf Inconsolata. **Restrisiko:** Schriften werden von Androids eigenem Schriftsystem
  ausgewertet; eine bösartige Schriftdatei könnte dort Fehler auslösen – sie kommt aber nur auf
  ausdrückliche Wahl des Nutzers in die App.
- **Eingaben von außen:** Größenlimits (IPC 1 MiB, Ledger-Seite 1000 Einträge / 8 MiB,
  Pairing 64 KiB), Timeouts, Fuzzing aller Parser (`fuzz/`).
- **Audit-Log:** abgelehnte und nicht-triviale Zugriffe fremder Geräte, entdoppelt und begrenzt.

## Desktop-App (Tauri)

- **Angreifer:** feindliche Dateinamen oder Metadaten, z. B. von gekoppelten Geräten oder aus
  Downloads, die in der Web-Ansicht landen (XSS).
- **Schutz in Schichten:**
  1. React stellt Namen nur als Text dar.
  2. Strenge CSP: nur eigene Skripte, keine Inline-Skripte, kein `eval`, keine Frames, `connect-src`
     nur zur App.
  3. Tauri-Rechte minimal: Ereignisse und Fensterleiste; keine Datei-, Shell- oder Dialogrechte.
  4. Keine allgemeine Durchreiche zum Daemon. Es gibt nur typisierte Befehle mit Eingabeprüfung
     (absolute Pfade ohne `..`, Längen, Mengen).
  5. Folgenreiches bestätigt ein **nativer** Dialog des Rust-Teils: endgültig löschen, Papierkorb
     leeren, ausführbare oder riskante Dateien öffnen, Rechte gewähren, entkoppeln,
     Fernänderungen zulassen, Sicherungen entfernen, **Freigabelink erstellen** (der Dialog nennt
     Datei und Ziel-Adresse, die der Rust-Teil selbst beim Dienst abfragt – eine von der
     Web-Ansicht untergeschobene Einrichtung fiele dort auf).
- Selbst ein gelungenes XSS kann daher höchstens rückgängig machbare Aktionen auslösen
  (Papierkorb, Verschieben, Umbenennen) und keine Daten unbestätigt nach außen senden.
- **Eigene Schriftart:** Die Datei wählt der Nutzer im nativen Dialog; der Rust-Teil prüft Größe
  (≤ 16 MB) und Kennung (TrueType/OpenType) und legt eine Kopie im Datenordner ab. Die Web-Ansicht
  bekommt nur die Bytes (kein Dateizugriff) und lädt sie über `FontFace`.
- **Vorschaubild-Protokoll `thumb:`:** nur lesend, nur JPEG aus dem Cache des Dienstes.
  Pfadprüfung nach der URL-Dekodierung; kodierte Ausbrüche (`%2E%2E`) sind getestet.

## Android-App

- Der Kern läuft im App-Prozess (`apps/mobile/core-ffi`). Daten, Schlüssel und Socket liegen im
  privaten App-Ordner, geschützt durch die Android-Sandbox.
- Die Oberfläche ist mitgelieferter nativer Code (React Native). Feindliche Dateinamen werden als
  Text dargestellt, nicht als HTML. Folgenreiches bestätigt die App trotzdem in nativen Dialogen.
- Ordneransicht anderer Geräte (`RemoteDir`) ist nur lokal erlaubt und liest die eigene Kopie des
  signierten Katalogs; Pfade dort sind feindlich: leere Teile werden übergangen, Eingaben auf Länge
  und NUL geprüft, `..` abgelehnt. Beim Öffnen wird der Zielname im Cache aus dem fremden Namen
  bereinigt (ein Pfadteil, ohne `/`, `\`, Steuerzeichen, nicht `.`/`..`), der Ordner kommt aus dem
  geprüften Hash – fremde Namen können so nicht aus dem Cache-Ordner heraus schreiben.
- Bild- und Videobearbeitung laufen nur auf dem Gerät (Android-Dekoder bzw. Media3 Transformer).
  Pfade aus der Oberfläche werden geprüft (absolut, ohne `..`, reguläre Datei); Ergebnisse werden
  nie über bestehende Dateien geschrieben (`createNewFile`), „Original ersetzen“ läuft über den Kern
  (Original in den Papierkorb, nur im selben Ordner, rückgängig machbar). Feindliche Mediendateien
  treffen dieselben Dekoder wie beim Abspielen; Bilder werden auf 24 MP begrenzt dekodiert.
- **Öffnen mit Snap, Ordner öffnen, Dateiauswahl (entschieden 2026-11-28):** Andere Apps können
  Snap Dateien bzw. Ordner zeigen (`ACTION_VIEW`) und Snap als Dateiauswahl nutzen
  (`ACTION_GET_CONTENT`). Adressen fremder Apps sind feindlich: Der Kern (`core/src/intent.rs`,
  Fuzz-Ziel `intent_uri`) übersetzt nur `file://` und die Dokument-Adressen des Systemspeichers bzw.
  Download-Ordners, löst Symlinks und `..` auf und lässt nur Pfade im gemeinsamen Speicher zu – nie
  Snaps eigene Ordner (privater Datenordner mit Schlüssel und Datenbank, `Android/data/<Paket>`).
  Andere `content://`-Inhalte werden in einen eigenen Cache kopiert (höchstens 2 GB), Snaps eigene
  Adressen abgewiesen. Angezeigt wird nur; nichts wird automatisch geteilt, gesendet oder
  verändert, und Unbekanntes wird nicht an eine andere App weitergereicht. Die Dateiauswahl gibt
  nur angetippte Dateien heraus, jede vorher vom Kern geprüft, passend zur verlangten Art, als
  `content://` nur lesend und nur für diesen Aufruf; keine Dateien anderer Geräte. Gegen
  Überlagerung (Tapjacking) ignoriert die Auswahl Berührungen unter fremden Fenstern. Das Extra
  `OPEN_PATH` (Snap-Drop-Mitteilung „öffnen“) durchläuft dieselbe Prüfung wie `file://`.
  „Downloads anzeigen“ (`VIEW_DOWNLOADS`) öffnet nur den Download-Ordner; Wurzel-Adressen
  (`…/root/downloads`, `…/root/primary`) bildet der Kern nur auf den gemeinsamen Speicher ab.
- **„Snap“ in der System-Dateiauswahl (entschieden 2026-11-28):** Ein `DocumentsProvider` zeigt
  in der Seitenleiste der System-Dateiauswahl die Dateien eigener Geräte (aus dem lokalen Katalog,
  gleiche Rechte wie in der App) und den Snap-Drop-Empfangsordner. Aufrufbar nur von der
  Systemoberfläche (`MANAGE_DOCUMENTS`); Apps erhalten von Android nur die eine angetippte Datei.
  Nur lesend (keine Schreib-, Lösch- oder Ordnerrechte, kein `FLAG_SUPPORTS_IS_CHILD` – keine
  Baumfreigaben). Dateien anderer Geräte werden erst beim Öffnen verschlüsselt in Snaps Cache
  geladen (Hash geprüft). Drop-Dateien prüft der Kern wie oben (gemeinsamer Speicher, nicht aus
  dem Empfangsordner hinaus). Kennungen zerlegt der Kern streng und nur in kanonischer Form
  (`intent::doc_id_decode`, Fuzz-Ziel `document_id`). Der Tresor erscheint dort nie.
- **Tresor per Biometrie (2026-11-30):** zuschaltbares drittes Schlüsselfach, Geräteschlüssel im
  Android-Keystore (nur nach Biometrie „Strong“ oder Bildschirmsperre, je Benutzung; ungültig
  bei neuem Fingerabdruck). Der Schlüssel geht nur in den Kern, nie zurück und nicht über die
  Oberfläche; Fehlversuche gedrosselt (`docs/VAULT_FORMAT.md`). `androidx.biometric` (AndroidX,
  ohne Google-Dienste).
- **Medien (2026-11-30):** Hintergrund-Wiedergabe über den nicht exportierten
  `VideoPlaybackService` (Media3); gesteuert wird über die Medien-Sitzung der Mitteilung. Ein
  gewählter Player bekommt die Datei nur lesend als `content://` (Paketname geprüft, nie Snap
  selbst). Links aus Snap Drop öffnen nur nach Antippen, nur `http(s)` (Kern und App prüfen),
  auf dem Sperrbildschirm erst nach dem Entsperren.
- Keine Google-Dienste und keine Tracker. Verteilung als signierte APK über GitHub.

## PDF-Signaturen und Textmarker (entschieden 2026-11-09)

- **Was eine Signatur belegt:** PAdES-B-B (`ETSI.CAdES.detached`, SHA-256, ECDSA P-256) über das ganze
  Dokument. Prüfprogramme (Acrobat, Poppler, pyHanko – alle drei getestet) melden „gültig,
  unverändert“; jede spätere Änderung fällt auf. Die Identität ist bei der eigenen, selbst
  signierten ID **nicht** von einer Zertifizierungsstelle bestätigt; Empfänger können den
  Fingerabdruck vergleichen (in den Einstellungen angezeigt). Keine qualifizierte Signatur (eIDAS).
- **Schlüssel:** RustCrypto `p256`, privater Schlüssel nur verschlüsselt gespeichert (Argon2id
  64 MiB/t=3 + AES-256-GCM, Zertifikat als AAD gegen Vertauschen), Datei 0600 im privaten
  Datenordner, portabel als verschlüsselte `.snapid`-Datei. Das Passwort reist nur über die lokale
  Schnittstelle (`Password`-Typ mit geschwärztem `Debug`), wird nie gespeichert oder protokolliert
  und erreicht nie das Netz. Manipulierte ID-Dateien mit überhöhten Argon2-Kosten werden abgelehnt.
- **Kein RSA zum Signieren** (RUSTSEC-2023-0071); RSA (`rsa` 0.10, PKCS#1 v1.5, ab 2048 Bit) nur zum
  Prüfen fremder Signaturen mit öffentlichen Schlüsseln. Kryptobibliotheken der Generation mit
  `crypto-bigint` ≥ 0.7.6 (RUSTSEC-2026-0387 behoben).
- **Feindliche PDFs:** Größe ≤ 256 MB, verschlüsselte PDFs abgelehnt, Formularbaum mit
  Zyklenschutz und Grenzen, CMS ≤ 512 KiB. Beim Prüfen muss die Lücke in `/ByteRange` exakt der
  Hex-Wert von `/Contents` sein (gegen Umpacken), es darf kein zusätzlicher Inhalt hinter der
  DER-Struktur stehen, und alles, was **nach** der Signatur angehängt wurde (inkrementelle
  Änderungen, „Shadow“-Angriffe), meldet die Anzeige deutlich („danach geändert“). Fuzz-Ziel
  `pdf_signatures`, Angriffstests in `core/src/pdfsign/mod.rs` (Byte geändert, Signatur
  vertauscht, Bereich manipuliert, Anhang nach dem Signieren) und `core/tests/pdf.rs`.
- **Schreiben:** immer als inkrementelles Update (Original bleibt Byte für Byte erhalten),
  Ergebnis neben dem Original ohne Überschreiben; „Original ersetzen“ über den Kern mit Papierkorb.
- **Sichtbarkeit:** Unterschrift und Textmarker werden Seiteninhalt (nicht Anmerkung), damit
  jede Anzeige und jeder Drucker sie zeigt. Das Signaturfeld selbst ist unsichtbar.
- **Offen:** Zeitstempel (RFC 3161, optional, neue Netzverbindung) und `.p12`-Import als eigene
  Schritte mit eigener Prüfung.

## Betrieb in fremden Umgebungen (geprüft 2026-11-06)

- **Mehrbenutzer-Rechner:**
  - Datenordner, Socket-Ordner und Schlüssel sind nur für den Besitzer zugänglich (0700/0600).
  - Fremde Besitzer oder Symlinks führen zum Abbruch.
  - Der Socket nimmt nur Verbindungen derselben uid an (`SO_PEERCRED`), auch falls die Rechte
    geändert werden.
- **Kein `$XDG_RUNTIME_DIR`** (z. B. Cron, Docker, SSH ohne systemd-Sitzung): Der Socket liegt
  dann im privaten Datenordner, nie in `/tmp`.
- **Betrieb als root / in Docker:**
  - Dieselben Prüfungen gelten mit der uid 0.
  - Geschützte Pfade (Datenordner, Socket) lassen sich weder freigeben noch über Fernoperationen
    ändern.
  - Empfehlung: als eigener Benutzer betreiben, Daten als Volume einhängen.
- **Netzwerk-Dateisysteme:**
  - Werden nicht automatisch indexiert oder beobachtet.
  - Liegt der Datenordner selbst auf NFS/SMB/SSHFS, warnt der Daemon beim Start: SQLite (WAL) ist
    dort bei gleichzeitigem Zugriff mehrerer Rechner nicht sicher.
- **`unsafe`:**
  - Nur dünne libc-Aufrufe: `renameat2`, `statvfs`, `geteuid`, `syncfs`, `tcgetattr`/`tcsetattr`.
  - Jeder Block ist begründet; das erzwingt `clippy::undocumented_unsafe_blocks`.
  - Beim Audit behoben: Schlug `tcgetattr` fehl, hätte die Passwortabfrage ein genulltes
    `termios` zurückgeschrieben und damit das Terminal unbrauchbar gemacht.

## Bewusst nicht abgedeckt

- **Metadaten gegenüber Relais/Netz:** Wer wann mit wem verbunden ist, ist sichtbar
  (besonders im Modus „immer live“). Abhilfe: eigenes Relais (`relay_urls`, Docker-Vorlage in
  `gateway/relay/` mit Allowlist der eigenen Node-IDs), `use_relay = false` im LAN. Eigene Relais
  müssen `https://` verwenden und dürfen keine Zugangsdaten in der Adresse enthalten.
- **Kompromittiertes gekoppeltes Gerät:** kann alles, was ihm gewährt wurde, und seine eigenen
  Ledger-Einträge fälschen – nicht die anderer Geräte.
- **Kompromittierter lokaler Benutzer / root:** hat vollen Zugriff auf Daten und Schlüssel.
- **Daten im Ruhezustand:** Blob-Store und Datenbank sind nicht zusätzlich verschlüsselt
  (Festplattenverschlüsselung des Systems verwenden).
- **Ticket-Weitergabe:** Wer ein Ticket weitergibt, gibt die Datei weiter.

## Prüfung

- Fuzz-Ziele: Einladungscodes, Ledger-Einträge, IPC-Frames, Pfade/Namen, Live-Nachrichten.
- Angriffstests für jede Netzwerkschnittstelle (`core/tests/`), Rechte-Matrix für jede Anfrageart.
- CI: Tests, Clippy, `cargo audit`, `cargo deny`, Fuzzing (Kurzlauf je PR, 20 min nächtlich).

## Vollzugriff für gekoppelte Geräte (2026-12-04)

Entscheidung des Nutzers: Beim Koppeln ist „Vollzugriff“ vorausgewählt und abwählbar; jedes Gerät
entscheidet für sich, was das andere bei ihm darf (Bestätigen bzw. Beitreten), und kann es unter
„Geräte“ jederzeit entziehen (`PairFullAccess`, nur lokal).

- Vergibt `files.read`, `files.write`, `files.delete` auf den Speicherort (Freigabe „Alle Dateien“,
  nur für dieses Gerät) und `clipboard.write`. **Nie** `files.purge` (endgültig löschen) oder `admin`.
- Gelöscht wird aus der Ferne nur in den Papierkorb; den Papierkorb leeren kann nur das Gerät selbst.
- Snaps eigene Daten (Schlüssel, Datenbank, Tresor) und der IPC-Socket bleiben geschützt – dieselbe
  Prüfstelle wie alle Rechte (`api/auth.rs`).
- Am Desktop wird Vollzugriff nur im nativen Dialog vergeben (eine manipulierte Web-Ansicht kann ihn
  nicht selbst einschalten).
- Risiko: Ein gestohlenes, entsperrtes Gerät hat bis zum Entkoppeln Zugriff auf alle Dateien.
- Tests: `core/tests/full_access.rs` (Vergeben beim Bestätigen und Beitreten, Bearbeiten und
  Papierkorb aus der Ferne, kein endgültiges Löschen, Snap-Daten geschützt, Entziehen sperrt sofort,
  keine Rechte für Fremde).

## Zwischenablage automatisch (2026-12-04)

Entscheidung des Nutzers: Was kopiert wird, geht sofort an alle eigenen Geräte – auch als vertraulich
markierte Einträge (Passwörter). Einstellung `clipboard_auto` (Standard an).

- Ankommen tut der Text nur bei Geräten, die das Recht `clipboard.write` vergeben haben (Teil des
  Vollzugriffs oder einzeln „Zwischenablage füllen“); alle anderen lehnen vor dem Lesen ab.
- Übertragung Ende-zu-Ende verschlüsselt (QUIC/TLS), nie protokolliert, nie auf die Platte geschrieben.
- Echo-Schutz (Prüfsumme des zuletzt abgeglichenen Textes), Drosselung beim Empfänger je Gerät.
- Linux-Desktop: eigener Thread im Dienst (Wayland-Data-Control bzw. X11), legt Empfangenes direkt in
  die Zwischenablage. Android: liest nur beim Öffnen der App (Systemgrenze seit Android 10).
- Risiko: Kopierte Passwörter landen auf allen Geräten mit Erlaubnis; wer eines davon entsperrt in der
  Hand hat, kann sie dort einfügen.
- Tests: `core/tests/clipboard.rs::automatik_an_alle_ohne_echo`.

