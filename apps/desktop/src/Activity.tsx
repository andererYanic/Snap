// „Aktivität“ (wie Google Drive „Aktivität“): zeigt, was gekoppelte Geräte getan haben –
// aus dem lokalen Audit-Log des Dienstes. Nur lesen; die Daten verlassen das Gerät nicht.
import { useEffect, useState } from "react";
import { api3, errorText, formatDate, type AuditEntry } from "./api";
import { t } from "./i18n";
import { Icon } from "./icons";

// Lesbare Bezeichnungen der Operationen (Fallback: der rohe Bezeichner).
function opLabel(op: string): string {
  const map: Record<string, string> = {
    "files.read": t("Datei gelesen"),
    "files.write": t("Datei geschrieben"),
    "files.delete": t("Datei gelöscht"),
    "files.purge": t("Endgültig gelöscht"),
    thumbnail: t("Vorschaubild abgerufen"),
    metadata: t("Metadaten abgerufen"),
    stream: t("Medienstrom abgerufen"),
    upload: t("Hochgeladen"),
    "ops.copy": t("Kopiert"),
    "ops.move": t("Verschoben"),
    "ops.rename": t("Umbenannt"),
    "ops.mkdir": t("Ordner angelegt"),
    "ops.trash": t("In den Papierkorb"),
    "ops.purge": t("Endgültig gelöscht"),
    "ops.extract": t("Entpackt"),
    "ops.import": t("Hochgeladen"),
    "ops.approval": t("Bestätigung"),
    "ops.connect": t("Verbindung"),
    ops: t("Operation"),
    "office.open": t("Office-Datei geöffnet"),
    "link.create": t("Freigabelink erstellt"),
    "link.list": t("Freigabelinks aufgelistet"),
    "link.revoke": t("Freigabelink widerrufen"),
    "link.setup": t("Link-Ziel eingerichtet"),
    "push.set": t("Push-Adresse hinterlegt"),
    "push.clear": t("Push-Adresse entfernt"),
    "device.ring": t("Gerät klingeln lassen"),
    "device.ring.stop": t("Klingeln gestoppt"),
    "pair.full_access": t("Vollzugriff gewährt"),
    "pair.full_access.off": t("Vollzugriff entzogen"),
  };
  return map[op] ?? op;
}

export default function Activity() {
  const [entries, setEntries] = useState<AuditEntry[] | null>(null);
  const [names, setNames] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);

  const load = () => {
    api3
      .audit(500)
      .then((r) => setEntries(r.entries))
      .catch((e) => setError(errorText(e)));
    api3
      .devices()
      .then((r) => setNames(Object.fromEntries(r.devices.map((d) => [d.node_id, d.name]))))
      .catch(() => {});
  };
  useEffect(load, []);

  const device = (id: string) => names[id] ?? `${id.slice(0, 8)}…`;

  return (
    <div className="page">
      <h1>{t("Aktivität")}</h1>
      <section className="panel">
        <div className="line">
          <span className="muted small grow">{t("Was gekoppelte Geräte getan haben – nur auf diesem Gerät gespeichert.")}</span>
          <button className="btn" onClick={load}><Icon.refresh /> {t("Aktualisieren")}</button>
        </div>
        {error ? (
          <p className="muted">{error}</p>
        ) : entries === null ? (
          <p className="muted">{t("Lädt …")}</p>
        ) : entries.length === 0 ? (
          <p className="muted">{t("Noch keine Aktivität. Hier erscheint, was gekoppelte Geräte auf deinen Freigaben tun.")}</p>
        ) : (
          <div className="list">
            {entries.map((e, i) => (
              <div className="line setting" key={`${e.ts}-${i}`}>
                <Icon.devices size={16} />
                <div className="grow">
                  <div>
                    <span className="strong">{device(e.node_id)}</span> · {opLabel(e.operation)}
                    {!e.allowed && <span className="tag danger" style={{ marginLeft: 6 }}>{t("abgelehnt")}</span>}
                  </div>
                  <div className="muted small">
                    {formatDate(e.ts)}
                    {e.target ? ` · ${e.target}` : ""}
                    {e.detail ? ` · ${e.detail}` : ""}
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
