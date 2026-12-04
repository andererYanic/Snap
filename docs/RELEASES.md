# Releases: signiert, nachprüfbar, mit Stückliste

Ein Release entsteht, sobald auf `main` eine neue Versionsnummer in der Datei `VERSION` landet
(z. B. `0.1.1`); der Workflow legt das Tag `v0.1.1` dann selbst an. Alternativ geht ein von Hand
gepushtes Tag (`git tag v0.2.0 && git push origin v0.2.0`). Gibt es die Version schon, passiert
nichts. Der Workflow `.github/workflows/release.yml` baut und veröffentlicht unter GitHub ›
Releases (Pakete liegen nie im Git-Repository, das bliebe sonst mit jeder Version dauerhaft
größer):

| Datei | Inhalt |
|---|---|
| `snap-<version>-arm64-v8a.apk` | Android-App für fast alle Handys seit etwa 2017 (64 Bit) – kleinste Wahl, empfohlen |
| `snap-<version>-armeabi-v7a.apk` | Android-App für ältere 32-Bit-Handys |
| `snap-<version>-x86_64.apk` | Android-App für Emulatoren und x86-Tablets |
| `snap-<version>.apk` | Android-App für alle drei Architekturen (etwa dreimal so groß; für bestehende Obtainium-Einträge) |
| `snap-daemon-<version>-linux-x86_64.tar.gz` | Dienst und CLI `space-daemon` |
| `snap-<version>.flatpak` | Desktop-App mit Dienst (Flatpak-Bündel) |
| `sbom-*.cdx.json` | Stücklisten (CycloneDX) aller Rust- und npm-Abhängigkeiten |
| `SHA256SUMS` | Prüfsummen aller Dateien |

Alle APKs sind mit dem eigenen Release-Schlüssel signiert und haben denselben versionCode; ein
Wechsel zwischen ihnen ist ein normales Update ohne Datenverlust.

**Versionen:** `VERSION` bzw. das Tag ist maßgeblich. Aus `vX.Y.Z` wird die Android-Version `X.Y.Z` mit
`versionCode = X·10000 + Y·100 + Z` (Y und Z unter 100), damit jede neue Version als Update über
die alte installiert werden kann. Ein Zusatz wie `v0.2.0-rc1` ergibt eine Vorabversion. Die
Release-Notizen listen automatisch die seit dem letzten Tag gemergten Pull Requests. Neue
Versionen gibt es nach jedem gemergten Paket mit sichtbaren Änderungen (Patch-Nummer + 1 in
`VERSION`, im selben Pull Request).

Zu jeder Datei gibt es einen **Herkunftsnachweis** (GitHub-Attestierung, Sigstore): Er belegt,
dass die Datei von diesem Workflow aus genau diesem Commit gebaut wurde.

## Einmalig: APK-Schlüssel anlegen (Nutzer, lokal)

Der Schlüssel entsteht auf deinem Rechner und liegt danach **nur** als GitHub-Secret vor – nie im
Repository. Bewahre `snap-release.keystore` und die Passwörter zusätzlich offline auf: Geht der
Schlüssel verloren, können installierte Apps keine Updates mehr bekommen.

```bash
keytool -genkeypair -v -keystore snap-release.keystore -alias snap -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Snap"
```

```bash
base64 -w0 snap-release.keystore | gh secret set SNAP_KEYSTORE_B64 --repo andererYanic/snap
```

Die drei Werte fragt `gh` verdeckt ab (nicht als Argument übergeben):

```bash
gh secret set SNAP_KEYSTORE_PASSWORD --repo andererYanic/snap
```

```bash
gh secret set SNAP_KEY_ALIAS --repo andererYanic/snap
```

```bash
gh secret set SNAP_KEY_PASSWORD --repo andererYanic/snap
```

Ohne diese Secrets bricht der Release-Workflow ab; mit dem Debug-Schlüssel wird nie veröffentlicht.

Gleichwertig sind die Namen `SNAP_RELEASE_KEYSTORE`, `SNAP_RELEASE_STORE_PASSWORD`,
`SNAP_RELEASE_KEY_ALIAS` und `SNAP_RELEASE_KEY_PASSWORD` (auch im Browser unter Settings › Secrets
and variables › Actions anlegbar). Fehlt das Schlüssel-Passwort, gilt das Keystore-Passwort.

**Testlauf:** Actions › Release › „Run workflow“ baut nur die signierte APK als Artefakt (Zertifikat
wird geprüft, kein Debug-Schlüssel) und veröffentlicht nichts. Veröffentlicht wird nur bei einer
neuen Version (`VERSION` oder Tag `v*`).

## Prüfen (Nutzer der Releases)

```bash
sha256sum -c SHA256SUMS
```

```bash
gh attestation verify snap-v0.2.0.apk --repo andererYanic/snap
```

APK-Zertifikat anzeigen und mit dem im README veröffentlichten Fingerabdruck vergleichen:

```bash
apksigner verify --print-certs snap-v0.2.0.apk
```

## Reproduzierbare Builds

- Feste Werkzeuge: Rust-Version im Workflow (`RUST_VERSION`), `--locked` für Cargo, `npm ci`,
  feste NDK-, SDK- und `cargo-ndk`-Versionen.
- Keine Bauumgebung im Ergebnis: `--remap-path-prefix` für Quell- und Cargo-Pfade,
  `SOURCE_DATE_EPOCH` aus dem Commit, Archive mit fester Reihenfolge, Zeit und Besitzer
  (`tar --sort=name --mtime … | gzip -n`).
- Nachbauen des Dienstes: dieselben Befehle wie im Job `linux` auf einem x86_64-Linux mit der
  genannten Rust-Version ausführen; die Prüfsumme des Archivs muss übereinstimmen.
- APK: Signaturblock unterscheidet sich naturgemäß. Vergleich ohne Signatur, z. B. mit
  `apksigcopier compare` oder `diffoscope` auf den entpackten Inhalt.
- **Offen:** automatischer Zweitbau in der CI mit Vergleich (geplant mit dem öffentlichen
  Repository).
