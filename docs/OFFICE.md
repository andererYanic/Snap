# OnlyOffice-Anbindung (Snap als Host)

Snap kann Office-Dateien (`.docx/.odt/.xlsx/.ods/.pptx/.odp/.txt/.csv` u. a.) in **OnlyOffice
Docs** bearbeiten lassen. OnlyOffice läuft als **eigener Container** neben dem Snap-Server-Dienst;
Snap ist nur der **Host**: Es liefert die Datei und nimmt die bearbeitete Fassung entgegen. Das
Parsen fremder Office-Dateien passiert ausschließlich im OnlyOffice-Container, nie im Snap-Kern.

Diese Datei beschreibt die **Snap-Seite**. Die Entscheidung dazu steht in `docs/ROADMAP.md`
(2026-12-21); sie revidiert für OnlyOffice die frühere Ablehnung einer Office-Engine (2026-11-07).

## Ablauf

1. App/Desktop bittet den Server über `RemoteOfficeOpen { share, path, write }` (Protokoll
   `snap/ops/1`) um eine Bearbeitungs-Sitzung. Rechte: `office.open` (geräteweit) **und**
   `files.read` (ansehen) bzw. `files.write` (bearbeiten) am Pfad.
2. Der Server gibt eine **JWT-signierte Editor-Config** zurück (`onlyoffice_url`, `config`, `token`)
   mit kurzlebigem Sitzungs-Token.
3. Der Client lädt `…/web-apps/apps/api/documents/api.js` von der öffentlichen OnlyOffice-URL und
   öffnet den Editor mit der Config.
4. Der OnlyOffice-Container holt die Datei von `HOST_URL/office/<token>` und meldet beim Speichern
   an `HOST_URL/office/<token>/callback`. Snap lädt die neue Fassung vom **internen** Ursprung und
   schreibt sie atomar in die Freigabe zurück (nur mit `files.write`).

## Konfiguration (Umgebungsvariablen im Snap-Container)

Das JWT-Geheimnis kommt aus einer Datei und läuft nie über das Handy. Fehlen die Variablen, ist die
Funktion aus (sichere Voreinstellung).

| Variable | Beispiel | Bedeutung |
|---|---|---|
| `SNAP_OFFICE_PUBLIC_URL` | `https://office.example.de` | OnlyOffice für Clients (nur `https`). |
| `SNAP_OFFICE_INTERNAL_URL` | `http://onlyoffice` | Ursprung, von dem Snap die gespeicherte Fassung lädt (SSRF-Schutz). |
| `SNAP_OFFICE_HOST_URL` | `http://snap:11205` | Adresse, unter der OnlyOffice **diesen** Dienst erreicht. |
| `SNAP_OFFICE_LISTEN` | `0.0.0.0:11205` | Lauschadresse im Container (nicht veröffentlichen!). |
| `SNAP_OFFICE_JWT_FILE` | `/run/secrets/office_jwt` | Datei mit dem gemeinsamen JWT-Geheimnis (HS256). |

## Sicherheit

- **Nicht nach außen veröffentlichen:** Der Host-Endpunkt (`SNAP_OFFICE_LISTEN`) gehört nur ins
  interne Compose-Netz; kein veröffentlichter Port. Die Absicherung trägt JWT + Token, nicht die
  Netztrennung allein.
- **JWT (HS256):** Editor-Config und Callback sind signiert; Snap weist unsignierte oder falsch
  signierte Rückrufe ab (Header `Authorization: Bearer …` oder Body-Feld `token`).
- **SSRF-Schutz:** Die Callback-`url` muss zum öffentlichen OnlyOffice-Ursprung gehören; Snap holt
  die Datei dann vom internen Ursprung (Pfad/Query bleiben). Fremde Hosts werden abgewiesen.
- **Rechte + Pfad:** Öffnen prüft `office.open` und `files.read`/`files.write`; der Pfad bleibt
  immer innerhalb der Freigabe. Zurückgeschrieben wird nur mit `files.write` und nur in die Freigabe.
- **Grenzen:** Rückschreibungen bis 512 MB; Sitzungs-Token laufen nach 12 h ab.

## Beispiel `compose.override.yml` (Ausschnitt)

```yaml
services:
  snap:
    environment:
      SNAP_OFFICE_PUBLIC_URL: https://office.example.de
      SNAP_OFFICE_INTERNAL_URL: http://onlyoffice
      SNAP_OFFICE_HOST_URL: http://snap:11205
      SNAP_OFFICE_LISTEN: 0.0.0.0:11205
      SNAP_OFFICE_JWT_FILE: /run/secrets/office_jwt
    secrets: [office_jwt]
  onlyoffice:
    image: onlyoffice/documentserver:latest
    environment:
      JWT_ENABLED: "true"
      JWT_HEADER: Authorization
      JWT_IN_BODY: "true"
      ALLOW_PRIVATE_IP_ADDRESS: "true"   # OnlyOffice darf http://snap:11205 abrufen
      WOPI_ENABLED: "false"
secrets:
  office_jwt:
    file: ./office_jwt.txt
```

Beide Container müssen dasselbe Docker-Netz teilen. Port `11205` nie veröffentlichen.

## Clients: wie der Editor angezeigt wird

- **Handy (Android):** Die App zeigt den OnlyOffice-Editor in einer eingebetteten WebView
  (`react-native-webview`), die `api.js` von der öffentlichen OnlyOffice-Adresse lädt.
- **Desktop (Linux):** Snap öffnet den Editor **im Standard-Browser**. Dazu stellt der lokale
  Dienst die Editor-Seite kurzlebig unter `http://127.0.0.1:<Port>/office/<Token>` bereit (nur
  Loopback, Host-Prüfung gegen DNS-Rebinding, Token verfällt). Die Seite bekommt eine
  Content-Security-Policy, die **ausschließlich die konfigurierte OnlyOffice-Adresse** erlaubt. So
  läuft das Editor-Skript außerhalb der App; die strenge CSP des Snap-Fensters bleibt unberührt.

In beiden Fällen reicht Snap nur die JWT-signierte Config durch; die Datei lädt und speichert der
OnlyOffice-Container über die internen Adressen (`host_url`/`internal_url`).
