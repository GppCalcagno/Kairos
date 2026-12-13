# tg_tracker

Un time tracker personale ispirato a Toggl Track (desktop). Registra in automatico quale app, sito e progetto VS Code usi, raggruppa l'attività in **sessioni** e ti mostra cosa hai fatto in ogni fascia oraria. Le **time entry** (`Progetto · descrizione`) le crei **tu**, partendo dalle sessioni o a mano. Gira su **macOS e Windows** (anche in versione portable) e sincronizza i dati su **Google Drive**.

**Obiettivo principale: un tracking accurato e completo.** L'app raccoglie i dati e mostra cosa è successo. **L'analisi vera si fa fuori dall'app**, con i dati esportati o letti da Drive (in futuro con la skill `/life-recap`).

> Stato: **step 1 (tracker) implementato su Mac**, in verifica. Windows scritto ma non ancora provato su una macchina reale.

---

## 0. Come lavorare su questo progetto (per Claude)

- **L'utente non legge il codice.** La complessità interna va bene se migliora affidabilità, accuratezza o prestazioni.
- **Evitare però l'over-engineering**: niente astrazioni, layer o dipendenze che non risolvono un problema reale.
- **Spiegare all'utente in chat** ogni scelta tecnica e ogni trade-off, in modo semplice.
- **Test automatici** sulle parti critiche: merge della sync, calcolo di sessioni e riepiloghi, estrazione di domini e workspace, import/export.
- **Nessuna categorizzazione automatica**: l'app mostra cosa hai fatto, ma il progetto lo assegni sempre tu.
- **L'attività registrata non si perde mai**:
  - `activity_events` viene salvata, sincronizzata ed esportata **sempre**, anche se l'utente non crea mai un'entry;
  - nessuna pulizia o scadenza automatica;
  - creare, modificare o cancellare un'entry **non tocca mai** l'attività sottostante.
  - Le entry sono uno strato **facoltativo** sopra i dati grezzi.

## Flusso d'uso

1. L'app traccia in background, senza fare nulla.
2. Quando vuoi, apri il Calendario, clicchi una sessione, guardi il riepilogo (§4) e assegni **progetto + descrizione**: nasce un'entry.
3. Le sessioni che non assegni restano comunque salvate e compaiono nella dashboard come **"non assegnato"**, con il dettaglio completo di app, siti e progetti VS Code.

---

## 1. Cosa deve fare (scope)

1. **Tracciamento automatico**: app attiva, titolo della finestra, URL dei browser, progetto VS Code. Si ferma quando sei inattivo, hai bloccato lo schermo o il PC è in sospensione.
2. **Sessioni con riepilogo leggibile**: ogni blocco della timeline mostra **cosa hai fatto** in quella fascia oraria, cioè quali app, quali siti e quali progetti VS Code, raggruppati in modo da non risultare frammentati (vedi §4).
3. **Time entry manuali**: le crei tu, in tre modi:
   - "Crea entry" su una sessione (precompila solo inizio e fine);
   - timer start/stop;
   - aggiunta manuale.
4. **Progetti e categorie**: es. progetto `robopack`, categoria `Work`, con un colore.
5. **Dashboard** del periodo che scegli tu (vedi §6).
6. **Import/export** dei dati dell'app (vedi §7).
7. **Sync** su Google Drive tra più PC (vedi §5).

Fuori scope: categorizzazione automatica, analisi e insight dentro l'app, import da Toggl, fatturazione, team, app mobile.

---

## 2. Stack tecnologico

| Ambito | Scelta | Perché |
|---|---|---|
| App desktop | **Tauri 2** | Un codice solo per Mac e Windows. Pesa circa 10 MB, contro i circa 150 MB di Electron, e usa poca RAM, cosa importante perché resta acceso tutto il giorno. Su Windows produce un `.exe` portable. |
| **Core (Rust)** | tracker, database, sync, import/export, calcolo riepiloghi | Tutto il lavoro in background sta nel processo nativo, che resta vivo finché l'app è nella tray, mentre la WebView può essere sospesa. Un solo processo scrive nel DB, quindi non ci sono problemi di concorrenza. |
| UI | **React + TypeScript + Vite** | Fa solo da "vista": chiama i comandi Rust (`invoke`) e mostra i risultati. |
| Database locale | **SQLite** via `rusqlite` (WAL) | Un file unico, senza server, robusto alle chiusure improvvise, e i riepiloghi sono query SQL. |
| Finestra attiva | `active-win-pos-rs` (o `x-win`) | App, titolo e percorso del processo su Mac e Windows. |
| URL browser (Mac) | AppleScript tramite `osascript` | Safari, Chrome, Arc, Brave ed Edge espongono l'URL della tab attiva. |
| URL browser (Windows) | crate `uiautomation` | Legge la barra degli indirizzi di Chrome, Edge e Brave, senza estensioni da installare. |
| Dominio dall'URL | crate `psl` (Public Suffix List) | Riduce `old.reddit.com` e `www.reddit.com` a `reddit.com`, e `support.industry.siemens.com` a `siemens.com`. |
| Inattività | `user-idle` | Secondi dall'ultimo input. |
| Blocco schermo e sospensione | controllo ad ogni lettura (vedi §9) | Senza, il tempo con lo schermo bloccato verrebbe contato. |
| Tray e autostart | tray di Tauri, `tauri-plugin-autostart` | |
| Token Google | `keyring` | Portachiavi macOS / Windows Credential Manager. |
| Grafici | `recharts` | |
| Test | `cargo test` (core), `vitest` (UI) | |

**Perché non Electron:** l'unico vantaggio era avere tutto in TypeScript, quindi leggibile. Visto che il codice non va letto, Tauri vince su peso, RAM e accesso alle API native.

**Riferimento:** [ActivityWatch](https://github.com/ActivityWatch/activitywatch) (open source) per le tecniche di tracking. Non è una dipendenza.

---

## 3. Architettura

```
┌──────────────────────────── App Tauri ──────────────────────────────┐
│  CORE RUST (sempre attivo, in tray)                                 │
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────┐  ┌──────────┐ │
│  │ Tracker      │  │ Riepiloghi   │  │ Sync Drive   │  │ Import / │ │
│  │ ogni 2s:     │  │ sessioni e   │  │ ogni 5 min + │  │ Export   │ │
│  │ app, titolo, │  │ dashboard    │  │ avvio/chiusura│ │          │ │
│  │ URL, idle,   │  └──────┬───────┘  └──────┬───────┘  └────┬─────┘ │
│  │ lock/sleep   │         │                 │               │       │
│  └──────┬───────┘         ▼                 │               │       │
│         └───────────► SQLite ◄──────────────┴───────────────┘       │
│                         ▲                                           │
│                         │ comandi (invoke)                          │
│  UI (WebView React): Calendario · Lista · Dashboard · Impostazioni  │
└─────────────────────────┼───────────────────────────────────────────┘
                          ▼
     Google Drive → cartella "tg_tracker/" (vedi §5)
```

**Flusso del tracker:**
1. Ogni 2 secondi legge la finestra attiva. Calcola anche il **contesto**: il dominio del sito per i browser, il nome del workspace per VS Code e Cursor (vedi §4).
2. Se app e contesto sono uguali a prima, **allunga** l'evento in corso (tecnica *heartbeat*), altrimenti ne apre uno nuovo. Il DB salva circa centinaia di righe al giorno.
3. **Pausa automatica** in questi casi:
   - inattività superiore a 5 minuti (configurabile);
   - schermo bloccato;
   - sospensione del PC.
4. **Eccezioni all'inattività**: con Zoom, Meet o Teams in primo piano, oppure con un video in riproduzione (YouTube e simili), l'assenza di input non conta come inattività. Senza questa regola le call verrebbero tagliate.
5. **Al rientro da una pausa lunga** (più di 15 minuti), una notifica chiede se vuoi registrare quel tempo con un'entry (es. riunione). Se la ignori, non succede nulla.
6. Le **sessioni** si calcolano al volo e non si salvano: sono eventi separati da meno di N minuti (default 5).

---

## 4. Cosa ho fatto in quel timeslot (riepilogo sessione)

È la funzione chiave. Cliccando su una sessione, o selezionando una fascia oraria nel calendario, compare un riepilogo **gerarchico**: prima le app, e sotto le app "contenitore" il dettaglio. Esempio:

```
14:02 – 16:10 · 2h 08m attivi

VS Code                 1h 05m
  └ robopack               52m
  └ tg_tracker             13m
Chrome                    41m
  └ github.com             18m
  └ siemens.com            15m
  └ altro                   8m
Telegram                  14m
altre app                  8m

[ Crea entry ]
```

**Regole anti-frammentazione:**
- **Browser**: il dettaglio è per **dominio registrabile** (`reddit.com`), mai per URL o pagina.
- **VS Code e Cursor**: il dettaglio è per **workspace**, preso dal titolo `file — <workspace> — Visual Studio Code`. Per le sessioni remote (`[SSH: piComputer]`) si tiene solo il nome del workspace.
- Al massimo **5 voci per livello**. Le voci sotto 2 minuti o sotto il 3% della sessione finiscono in **"altro"** (soglie configurabili).
- Le altre app (Telegram, Finder…) non hanno dettaglio: compare solo il nome.
- **Nomi leggibili**: `Code` diventa `VS Code`, `chrome.exe` diventa `Chrome`, così lo stesso programma ha lo stesso nome su Mac e Windows.

**Info extra, solo se utili e senza frammentare:**
- una riga di sintesi in alto, es. *"Principalmente: VS Code (robopack) · github.com"*;
- numero di cambi di app nella sessione (un solo numero, utile per capire se era lavoro concentrato o dispersivo);
- un indicatore se la sessione è già coperta in tutto o in parte da una tua entry.

Lo stesso riepilogo, con le stesse regole, si usa nella dashboard per l'intero periodo.

---

## 5. Sync tra dispositivi

### Scelta: Google Drive API, cartella visibile, file per dispositivo

Scope **`drive.file`**: l'app accede **solo ai file che crea lei**, ed è un permesso non sensibile. La cartella è **visibile** nel tuo Drive, quindi in futuro `/life-recap` potrà leggerla tramite il connettore Drive.

```
Il mio Drive/tg_tracker/
├── devices/<deviceId>/state.json                  # progetti, entry, settings (snapshot)
└── devices/<deviceId>/activity/2026-12-13.json.gz # attività del giorno
```

**Algoritmo:**
1. Scarica gli `state.json` degli altri dispositivi e unisce i record per `id`, tenendo quello con `updated_at` più recente (*last-write-wins*).
2. Carica il proprio `state.json` intero: è piccolo, meno di 1 MB l'anno.
3. Per l'attività carica **solo il file di oggi**, perché i giorni passati non cambiano più. Degli altri dispositivi scarica solo i file più recenti dell'ultima sync.

**Perché funziona bene:**
- Ogni dispositivo scrive solo nella sua cartella, quindi non ci sono conflitti.
- È offline-first: la sync recupera quando torna la rete.
- Le cancellazioni si propagano grazie ai tombstone.
- La dashboard vede l'attività di **tutti i PC**.

**Login Google (OAuth desktop):**
- Client "Desktop app" su Google Cloud Console con Drive API abilitata, redirect loopback `127.0.0.1` + PKCE.
- Refresh token nel keyring dell'OS.
- ⚠️ La schermata di consenso va impostata **"In production"**: in "Testing" il token scade ogni 7 giorni. Da verificare in fase di setup.

### Alternative valutate

| Opzione | Pro | Contro | Verdetto |
|---|---|---|---|
| **A. Drive API, file per dispositivo** | Gratis, nessun server, funziona col portable, dati leggibili fuori dall'app | Non è in tempo reale (ritardo massimo 5 minuti), serve configurare OAuth una volta | ✅ **Scelta** |
| B. Cartella sincronizzata (Drive Desktop, iCloud, Syncthing) | Zero OAuth, stesso formato di file di A | Serve il client di sync su ogni PC, quindi niente portable su PC altrui | Ripiego |
| C. Server sul Raspberry Pi (PocketBase) + Tailscale | Sync istantanea, dashboard web anche da telefono | Il Pi deve restare acceso e raggiungibile, i backup sono a carico tuo | Solo se serve una dashboard web |
| D. Database cloud gestito (Supabase, Turso) | Sync robusta | Un altro account, dati presso terzi, più codice per l'offline | Non giustificato |
| E. Google Sheets come database | Leggibile a occhio | Lento, limiti API, schema fragile | ❌ |
| F. Framework CRDT/local-first | Merge automatico | Over-engineering per un solo utente | ❌ |

---

## 6. Dashboard (dentro l'app)

Mostra **cosa è successo** nel periodo scelto, senza analisi né consigli.

**Selettore del periodo:** Oggi · Ultima settimana · Ultimo mese · Personalizzato (da/a).

**Contenuto:**
- **Tempo attivo totale** e **tempo coperto da entry** (es. "32h attive, 27h in entry");
- **Tempo per progetto e categoria**, preso dalle tue entry;
- **Tempo per giorno**: barre impilate per progetto, più il tempo non assegnato;
- **App, siti e progetti VS Code**: lo stesso riepilogo gerarchico del §4, calcolato su tutto il periodo;
- filtro per dispositivo (tutti, Mac, Windows).

L'analisi vera (trend, confronti, considerazioni) si fa **fuori dall'app** con l'export o, in futuro, con `/life-recap`.

---

## 7. Import / Export (solo formato dell'app)

| Funzione | Formato | Note |
|---|---|---|
| **Export completo** | `tg_tracker-export-AAAA-MM-GG.zip` con `data.json` (tutte le tabelle + `format_version`) | È anche un backup. Ripristinabile al 100%. |
| **Import completo** | lo stesso `.zip` | Unisce per `id` con last-write-wins, quindi è **idempotente**: reimportare lo stesso file non crea duplicati. |
| **Export CSV** | `entries.csv`, `activity.csv` (filtro per periodo) | Per analizzare i dati fuori dall'app (Excel, Sheets, Claude). |
| Backup automatico locale | copia del DB una volta al giorno, ultime 7 tenute | Protezione extra oltre a Drive. |

Test obbligatorio di round-trip: export → import su DB vuoto → contenuto identico.

---

## 8. Modello dati (SQLite)

`id` = **UUID** generati sul client. Orari in **UTC, millisecondi Unix**; il fuso orario si applica solo nella UI. I record sincronizzati hanno `updated_at` e `deleted` (tombstone), e **non si fa mai `DELETE`**.

```sql
CREATE TABLE activity_events (
  id           TEXT PRIMARY KEY,
  device_id    TEXT NOT NULL,
  start_ms     INTEGER NOT NULL,
  end_ms       INTEGER NOT NULL,
  app          TEXT NOT NULL,     -- nome normalizzato: "VS Code", "Chrome"
  title        TEXT,              -- titolo grezzo (per debug ed export)
  url          TEXT,              -- URL grezzo
  context_kind TEXT,              -- NULL | 'site' | 'workspace'
  context      TEXT               -- "reddit.com" | "robopack"
);

CREATE TABLE projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, category TEXT, color TEXT,
  archived INTEGER DEFAULT 0, updated_at INTEGER NOT NULL, deleted INTEGER DEFAULT 0
);

CREATE TABLE time_entries (
  id TEXT PRIMARY KEY, project_id TEXT REFERENCES projects(id),
  description TEXT, start_ms INTEGER NOT NULL, end_ms INTEGER,  -- NULL = timer in corso
  source TEXT,            -- 'manual' | 'timer' | 'session'
  device_id TEXT, updated_at INTEGER NOT NULL, deleted INTEGER DEFAULT 0
);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at INTEGER NOT NULL);
```

**Conservazione:** `activity_events` è indipendente da `time_entries`: nessuna foreign key, nessuna cancellazione a cascata. Non viene mai cancellata automaticamente. Il volume stimato è di qualche centinaio di righe al giorno per PC, quindi poche decine di MB all'anno: nessun bisogno di sfoltire.

**Perché `context` viene calcolato e salvato subito:** dominio e workspace vengono estratti una volta sola, al momento del tracking. Così riepiloghi e dashboard sono semplici `GROUP BY app, context`, veloci anche su mesi di dati. Titolo e URL grezzi restano salvati per poter ricalcolare il contesto se le regole di estrazione migliorano.

---

## 9. Implementazione per piattaforma

### macOS
- **Permessi**:
  - "Registrazione schermo", senza cui i titoli delle finestre (e quindi i workspace VS Code) non sono leggibili;
  - "Automazione" per ciascun browser, per leggere gli URL.
  - Al primo avvio una schermata guidata li richiede e controlla se sono stati concessi.
- **Blocco**: a ogni lettura si controlla `CGSessionCopyCurrentDictionary` → `CGSSessionScreenIsLocked`.
- **Sospensione** (uguale su Windows): se tra due letture passano più di 15 secondi, il PC era sospeso e l'evento si chiude all'ultima lettura. Più semplice e affidabile che ascoltare le notifiche dell'OS.
- **Firefox**: non espone l'URL su Mac, quindi niente contesto (il titolo resta salvato). Usare i titoli come contesto frammenterebbe troppo.
- **Titolo VS Code su Mac**: è `file — workspace`, senza il nome dell'app in fondo. Il parser gestisce entrambi i formati.
- **Firma**: senza un Apple Developer account (99 €/anno), l'app si apre con tasto destro → Apri. ⚠️ Con build non firmate macOS può **revocare i permessi a ogni aggiornamento**.
- **Portable**: il `.app` è già autonomo, si distribuisce in `.zip` o `.dmg`.

### Windows
- Titoli e URL (con UI Automation) leggibili senza permessi speciali.
- **Blocco**: `OpenInputDesktop` / `SwitchDesktop` falliscono mentre è attiva la schermata di blocco. **Sospensione**: come su Mac (salto tra due letture).
- **WebView2**: preinstallato su Windows 10 e 11.
- **Portable**: `.exe` autonomo in uno zip. **SmartScreen** senza firma: "Ulteriori informazioni" → "Esegui comunque".

### Dove stanno i dati
- Se accanto all'eseguibile c'è `portable.txt`, i dati vanno in `./data/` accanto all'app.
- Altrimenti vanno nella cartella standard dell'OS: `~/Library/Application Support/dev.peppos.tgtracker` (Mac), `%APPDATA%\dev.peppos.tgtracker` (Windows). Le build di sviluppo usano lo stesso percorso con suffisso `-dev`.
- Il token Google resta sempre nel keyring dell'OS.

### Build
GitHub Actions con `tauri-apps/tauri-action`, matrice `macos-latest` + `windows-latest`. A ogni tag escono `.dmg`/`.app.zip` ed `.exe`/`.msi`.

---

## 10. Struttura cartelle

```
tg_tracker/
├── CLAUDE.md
├── src/                     # UI React (solo viste)
│   └── views/               # Calendar, List, Dashboard, Settings
├── src-tauri/src/
│   ├── lib.rs               # setup, tray, comandi esposti alla UI
│   ├── tracker/             # mod.rs (loop + logica testata), mac.rs, windows.rs
│   ├── context.rs           # normalizzazione nomi app, dominio, workspace VS Code
│   ├── db.rs                # schema, migrazioni, query
│   ├── summary.rs           # sessioni + riepilogo gerarchico (§4) + dashboard (§6)
│   ├── sync/                # drive.rs (API + OAuth), merge.rs
│   └── io/                  # export.rs, import.rs
└── .github/workflows/build.yml
```

---

## 11. Roadmap

1. **Tracker affidabile**: finestra attiva, URL, contesto (dominio e workspace), idle, lock e sleep salvati su SQLite. *Il tracking prima di tutto: tutto il resto dipende dalla qualità di questi dati.*
2. **Timeline e riepilogo sessione**: vista Calendario con il riepilogo gerarchico del §4.
3. **Progetti ed entry**: CRUD, timer, "Crea entry" da sessione, vista Lista.
4. **Dashboard** con selettore del periodo.
5. **Import/export**.
6. **Sync Google Drive**.
7. **Rifiniture**: notifica al rientro dall'inattività, eccezioni per call e video.

---

## 12. Flusso di sviluppo Mac + Windows

**Principio:** si sviluppa sul **Mac**, la CI su GitHub compila e testa **sempre anche per Windows**, e le parti specifiche di Windows si provano su una macchina Windows vera.

### Setup
- **Repo Git privato su GitHub** fin dal primo commit: serve per la CI e per spostare il codice tra le macchine.
- **Mac**: Xcode Command Line Tools, Rust (`rustup`), Node LTS, npm. L'utente installa i tool con **Homebrew**.
- **Windows** (PC fisico o VM): Rust (toolchain MSVC), Visual Studio Build Tools con "Sviluppo desktop con C++", Node LTS, npm, Git. Opzioni per la macchina:
  - un PC Windows fisico, la soluzione migliore;
  - una VM sul Mac (Parallels o UTM con Windows 11 ARM). Va bene per sviluppo e test, ma l'URL dei browser e il blocco schermo vanno comunque verificati su un PC vero prima di usarla ogni giorno.
- Claude Code installato su **entrambe** le macchine, con lo stesso repo e lo stesso CLAUDE.md. Su Windows si fa `git pull`, si prova e si correggono lì i problemi specifici di Windows.

### CI (GitHub Actions, dal giorno 1)
- A ogni push: `cargo test` + `cargo clippy` + build su `macos-latest` **e** `windows-latest`. Se una modifica fatta sul Mac rompe Windows, lo si vede subito.
- A ogni tag `v*`: `tauri-action` produce `.dmg`/`.app.zip` ed `.exe` portable come release.
- **Non** si fa cross-compilazione locale verso Windows: su Tauri è sperimentale e fragile. Per questo serve la CI.

### Come è organizzato il codice
- Il codice specifico di ogni OS sta **solo** in `tracker/`, dietro `#[cfg(target_os = "...")]`, con un'interfaccia comune (`fn active_window() -> WindowInfo`).
- Tutto il resto (contesto, sessioni, riepiloghi, sync, import/export) è uguale su entrambi gli OS e viene testato con **dati di esempio reali** (titoli e URL raccolti da Mac e Windows) in `src-tauri/tests/fixtures/`.

### Dati durante lo sviluppo
- Le build di sviluppo usano una **cartella dati separata** (`tg_tracker-dev`) e una **cartella Drive separata** (`tg_tracker-dev/`), così i test non sporcano i dati reali.

### Permessi macOS durante lo sviluppo
- Con `npm run tauri dev` lanciato dal terminale di VS Code, macOS attribuisce i permessi a **VS Code** (verificato): "Registrazione schermo" e "Automazione" vanno concessi a VS Code. Dopo aver concesso il permesso serve riavviare l'app.
- Quando si inizia a usare l'app ogni giorno, conviene firmarla con un **certificato self-signed** creato in "Accesso Portachiavi". L'identità della firma resta la stessa tra una build e l'altra, così macOS non revoca i permessi a ogni aggiornamento. Gratis, senza Apple Developer account.

### Validazione di ogni step
- Per lo step 1 (tracker) serve una **checklist manuale per OS**. Va completata su Mac **e** su Windows prima di passare allo step 2:
  - app normale;
  - Chrome con URL;
  - Safari (Mac) / Edge (Windows);
  - workspace VS Code, anche remoto via SSH;
  - inattività;
  - blocco schermo;
  - sospensione;
  - call su Meet.
- **Prova sul campo**: una settimana di uso reale **in parallelo a Toggl** su entrambi i PC, poi si confrontano i totali giorno per giorno. Se la differenza è sotto il 5%, il tracking è affidabile.

### Dopo (fuori da questo progetto)
- Collegare la skill **`/life-recap`** ai dati della settimana nella cartella Drive `tg_tracker/`. Il formato andrà definito allora: un export settimanale dedicato, oppure la lettura diretta dei file di sync.
