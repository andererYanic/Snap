// „Zuletzt verwendet“ – wie bei Google Drive, aber nur lokal auf diesem Gerät gespeichert.
import { useEffect, useState } from "react";
import { api, errorText, parentOf } from "./api";
import type { Toast } from "./App";
import { t } from "./i18n";
import { FileGlyph, Icon } from "./icons";
import * as places from "./places";

export default function Recent({ onFolder, notify }: { onFolder: (path: string) => void; notify: (t: Toast) => void }) {
  const [items, setItems] = useState<places.Place[] | null>(null);
  useEffect(() => {
    const load = () => places.recent().then(setItems);
    load();
    return places.subscribe(load);
  }, []);

  const open = (p: places.Place) => {
    places.noteOpened(p);
    api.open(p.path).catch((e) => notify({ text: errorText(e), error: true }));
  };

  return (
    <div className="page">
      <h1>{t("Zuletzt verwendet")}</h1>
      <section className="panel">
        {items === null ? (
          <p className="muted">{t("Lädt …")}</p>
        ) : items.length === 0 ? (
          <p className="muted">{t("Noch nichts geöffnet. Hier erscheinen die zuletzt geöffneten Dateien – nur auf diesem Gerät gespeichert.")}</p>
        ) : (
          <>
            {items.map((p) => (
              <div className="line setting" key={p.path}>
                <FileGlyph name={p.name} dir={false} />
                <div className="grow">
                  <button className="linkbtn strong" onClick={() => open(p)} title={p.path}>{p.name}</button>
                  <div className="muted small">{parentOf(p.path) ?? "/"}</div>
                </div>
                <button className="btn" onClick={() => onFolder(parentOf(p.path) ?? "/")}>
                  <Icon.open /> {t("Speicherort öffnen")}
                </button>
              </div>
            ))}
            <div className="line">
              <span className="grow" />
              <button className="btn" onClick={() => places.clearRecent()}>{t("Liste leeren")}</button>
            </div>
          </>
        )}
      </section>
    </div>
  );
}
