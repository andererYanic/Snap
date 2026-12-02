# Snap Drop

Snap Drop ist seit 2026-12-02 ein eigenes Repository:
[andererYanic/Snap-Drop](https://github.com/andererYanic/Snap-Drop). Snap bindet es als
Git-Submodul unter `drop/` ein (Rust-Bibliothek `snap-drop`).

- Entwurf, Protokoll, Risiken: [`drop/docs/DROP.md`](../drop/docs/DROP.md)
- Angriffstests und Messungen: `drop/crates/snap-drop/tests/`
- Fuzz-Ziele: `drop/fuzz/`
- Anbindung an Snap (Datenbank, Ereignisse, Medien- und Archivwerkzeuge): `core/src/drop/mod.rs`;
  `core/tests/drop.rs` prüft dieselben Abläufe gegen Snaps Datenbank.

Arbeiten am Submodul:

```bash
git submodule update --init
```

Neuen Stand von Snap Drop übernehmen (nach dem Merge dort):

```bash
git -C drop pull origin main && git add drop
```
