# Logyx

Un nuovo linguaggio di programmazione: versatile e conciso come Python, comodo per il web come PHP,
ma **compilato a codice macchina** e capace di girare **sia sul server sia sul client**.
Un solo sorgente, una sola sintassi, molti bersagli (server nativo, browser via WASM, desktop, mobile).

> **Le due nature di Logyx**
>
> - **Client e server insieme.** Un solo linguaggio e un solo sorgente per tutta l'applicazione: route,
>   HTML, API e database sul server; interfaccia, eventi, `fetch` e WebAssembly nel browser.
> - **Interpretato o compilato, a scelta.** Lo stesso programma si esegue subito con l'interprete
>   (`python3 prototype/main.py file.logyx`), oppure si compila a binario nativo o WebAssembly
>   (`logyxc build`, `logyxc build-wasm`, `logyxc build-server`). I due modi danno lo stesso risultato:
>   lo verificano i test di conformità su ogni esempio.

Il nome unisce la radice greca **λόγος** (parola, ragione, linguaggio) al suono `-yx` (dalla pietra onyx).

- **Estensione dei file:** `.logyx` (breve: `.lgx`)
- **Autore:** Daniele Deplano (RedRider21)
- **Licenza:** AGPL-3.0 (vedi `LICENSE`)
- **Stato:** **versione 0** — linguaggio **client + server**, eseguibile **interpretato o compilato**: interprete e **compilatore nativo `logyxc`** conformi fra loro (più un transpiler Python→Rust prototipo, ora congelato). In corso: self-hosting (lexer e parser già scritti in Logyx)
- **Sito:** https://redrider21.github.io/logyx/ · **Manuale online:** https://redrider21.github.io/logyx/manuale.html
- **Documento di design online:** https://claude.ai/code/artifact/0aa46f19-cef5-4728-8e26-4b83867259cd

## In due parole

Logyx nasce per **cancellare la divisione tra linguaggio server e linguaggio client**: un solo
sorgente, una sola sintassi, che gira nativo sul server e come WebAssembly nel browser. Deploy
semplice come PHP, velocità vicina al C, concisione di Python. Il backend **transpila verso Rust**
e da lì `rustc` raggiunge nativo, WASM, desktop e mobile.

## Come funziona (compilatore, server, client)

Se sei nuovo, il quadro d'insieme in poche righe:

- **Il compilatore `logyxc` gira sulla tua macchina** (come `gcc`/`rustc`): non si installa sul server né
  nel browser. Prende il sorgente `.logyx` e **produce artefatti**, diversi secondo il comando:
  `build` → eseguibile nativo; `build-server`/`serve` → **binario server HTTP** (da tenere su un server);
  `build-wasm` → `.wasm` + `.html` per il **browser**; `render` → stampa l'HTML di una route (debug).
- **Un sorgente, due nature.** Il **codice server** (`route`, `render`, funzioni) finisce nel binario
  server e gira sul server; le **isole client** (`@start-client … @end-client`) sono compilate a
  JavaScript e **inviate nella pagina** al browser, dove girano (clic, DOM, stato).
- **A runtime**: l'utente apre il browser → richiesta HTTP → il server rende l'HTML (con dentro lo
  `<script>` dell'isola) → il browser mostra la pagina ed esegue il JS. Stesso schema di PHP/Next.js, ma
  server e client **dallo stesso file e linguaggio**.
- **Online**: copi il binario su un server e lo avvii; è autosufficiente e il browser non installa nulla.
  In locale provi già tutto con `logyxc serve app.logyx 8080` → `http://127.0.0.1:8080`.

(`build-wasm` è un caso a parte: porta nel browser funzioni di **puro calcolo** come WebAssembly e può
girare anche **senza server**, servendo i file statici.)

## Siamo alla versione 0

Logyx è alla **versione 0**. Il prototipo in **Python** e la transpilazione verso **Rust** sono
impalcature temporanee per far nascere il linguaggio e sperimetrarne la semantica. L'orizzonte è un
Logyx **self-hosted** — un compilatore scritto in Logyx stesso, che genera direttamente codice
macchina — in cui **né Python né Rust resteranno una dipendenza**. Sono i ponteggi, non l'edificio.

## Cosa funziona già

Tutto quanto segue è implementato e **conforme fra interprete e compilatore nativo `logyxc`** (e, per
le funzionalità precedenti al 2026-12, anche nel transpiler prototipo, ora congelato), salvo dove indicato. Il dettaglio con esempi è nel `MANUAL.md` e nel
[Riferimento del sito](https://redrider21.github.io/logyx/riferimento.html); la legenda ✅/🟡/⏳ e le
priorità sono in `ROADMAP.md`.

- **Nucleo**: variabili, `if`/`while`/`for` (anche con **indice** `for i, x in …`), `break`/`continue`,
  operatori composti, `match`, interpolazione di stringhe, inferenza dei tipi.
- **Funzioni**: tipi opzionali e dedotti (anche dagli argomenti delle chiamate), collezioni passate
  **per riferimento** (la funzione lavora sulla lista del chiamante; `b = a` invece copia), interi e
  float insieme con **promozione automatica**, **parametri con default**, **varargs** (`resto: tipo...`),
  **lambda/closure** e valori funzione (passabili, ritornabili, assegnabili a variabile).
- **Tipi dati**: **record** (con campi modificabili), **enum** (con payload e `match` con binding),
  **tuple** con ritorni multipli e destructuring (`a, b = f()`), liste e mappe (anche come
  parametro/ritorno di funzione).
- **Metodi e interfacce**: `fn Tipo.nome()` con `self` (su record ed enum), chiamati come `x.nome()`;
  **interfacce implicite** come in Go (`interface Forma { area() -> float }`) per il polimorfismo,
  anche in liste di record diversi.
- **Collezioni ed espressioni**: liste, mappe, **insiemi** (`{a, b}`), **list comprehension**
  (`[x*2 for x in xs if x > 1]`), ternario `c ? a : b`, `x in coll`, esponente `**`, bit a bit
  (`& | ^ << >> ~`), `s[i]` su stringhe, **variabili/costanti globali**.
- **Errori** come valori (Result): `fail`, `?`, `match { ok v { } err e { } }`.
- **Moduli**: `import "file.logyx"` (dedup e cicli gestiti).
- **Libreria builtin** (circa 100 comandi): numeri (`abs`/`min`/`max`/`pow`/`floor`/`ceil`/`round`/`trunc`/
  `sign`/`clamp`/`sqrt`/`random`/`random_int`, trigonometria anche inversa, `hypot`, `log`/`exp`,
  `is_nan`/`is_inf`, `pi()`/`e()`), stringhe (`upper`/`lower`/`trim`/`split`/`join`/`replace`/`repeat`/
  `reverse`/`pad_left`/`fixed`/`ord`/`chr`/`count`/`matches` regex…), conversioni fallibili (`to_int`/
  `to_float`), liste (`push`/`pop`/`insert`/`remove`/`sort`/`sum`/`min`/`max`/`slice`/`map`/`filter`/
  `reduce`/`any`/`all`), mappe e insiemi (`has`/`get`/`keys`/`values`/`union`/`intersect`/`difference`),
  **JSON** (`to_json`/`from_json`), **date** (`now`/`format_date`), **file e cartelle**,
  **stdin/ambiente/CLI**, **processi esterni** (`run`), `exit`/`sleep`/`clock_ms`/`assert`.
- **Letterali**: `1_000_000`, `0xFF`, `0b1010`, `0o17`, `1e21`, `2.5e-3`; stringhe `"Ciao {nome}"` (con
  interpolazione) e `'testo {letterale}'` (senza, comode per JSON e regex).
- **Database SQLite**: `db_open`/`db_exec`/`db_query(…, [Record])` (righe tipizzate via record).
- **Web lato server**: `route` + `render` (interpolazione, escaping, blocchi `{for}`/`{if}`) e `respond`
  (risposta stringa/JSON); server HTTP con `serve`/`build-server` (crate `tiny_http`).
- **Client**: isole `@start-client … @end-client` compilate a **JavaScript** (eventi, DOM, stato) con
  **`fetch`** verso il server; servite con la pagina.
- **WebAssembly**: `build-wasm` compila funzioni a WASM (numeri e stringhe via memoria lineare, senza
  `wasm-bindgen`) e permette di manipolare il **DOM dal codice Logyx** (`dom_get`/`dom_set`/`dom_log`).
- **Librerie esterne**: `use rust` / `extern rust` per agganciare qualunque crate di crates.io.

Non ancora (vedi `ROADMAP.md`): globali di tipo collezione/tupla, lista/mappa vuota **senza annotazione**
nel backend tipizzato (con `xs: [int] = []` funziona), accesso a tupla per posizione (`t.0`),
database oltre SQLite, e il **self-hosting** completo del compilatore (fatti **lexer e parser in Logyx**, in
`selfhost/`; prossimi inferenza e backend). Il piano verso un linguaggio di primo piano, con il confronto con Go, è in `ROADMAP.md`. Il punto di ripresa è in `CONTEXT.md`.

## Librerie esterne

Logyx transpila verso Rust, quindi in prospettiva può usare **tutto l'ecosistema di
[crates.io](https://crates.io)**. Oggi si agganciano le librerie così:

```
use rust "hex" = "0.4"
extern rust fn to_hex(s: string) -> string = "hex::encode(s.as_bytes())"
```

`use rust` dichiara la dipendenza, `extern rust fn` definisce il binding (il "glue" verso la crate).
Il comando `build` passa automaticamente a `cargo`, scarica e compila le crate.

Nel `MANUAL.md` c'è una **panoramica per categoria** delle librerie utilizzabili — file, matematica, data/
tempo, serializzazione, regex, crittografia, rete/HTTP, **database** (SQLite, PostgreSQL, MySQL, …),
**grafica**, **gestione finestre/GUI**, audio, CLI, compressione. L'elenco cresce man mano che i binding
maturano; l'obiettivo del compilatore finale è renderle comode con binding già pronti per le più comuni.

## Intestazione di copyright per i file di programma

Ogni file sorgente del progetto deve iniziare con:

```
Copyright (C) 2026 Daniele Deplano (RedRider21)
SPDX-License-Identifier: AGPL-3.0-or-later
```

## Com'è organizzata questa cartella

| File / cartella | Contenuto |
| --- | --- |
| `README.md` | Questo file: cos'è Logyx e come riprendere |
| `MANUAL.md` | Manuale del linguaggio e delle funzioni (aggiornato) |
| `GRAMMAR.md` | Grammatica v0 (EBNF) |
| `DESIGN.md` | Appunti di design completi e portabili |
| `CONTEXT.md` | Punto di ripresa: dove siamo e prossimo passo |
| `ROADMAP.md` | Gap-analysis e priorità: cosa manca verso un linguaggio completo |
| `design/` | Mini-design dei fronti grossi (collezioni, record, JSON, crate, web→WASM…) |
| `prototype/` | Interprete/transpiler in Python (lexer, parser, interprete, rustgen) |
| `compiler/` | Il compilatore vero in Rust (`logyxc`): lexer, parser, inferenza, backend |
| `tests/` | `conformance.sh` (interprete e compilatore — e il transpiler congelato dove applicabile — danno lo stesso output su ogni esempio), `riferimento.sh` (ogni esempio della pagina di riferimento eseguito e verificato nei tre backend), `limiti.sh` (casi limite: overflow, divisione per zero, indici, float IEEE, errori uguali nei tre backend), `errori.sh` (29 errori di programmazione tipici: ognuno con il suo messaggio di Logyx, mai testo di Rust), `selfhost_*.sh` (self-hosting a specchio), smoke test WASM/server/DB |
| `examples/` | Programmi di esempio `.logyx` |
| `selfhost/` | Il compilatore di Logyx **scritto in Logyx** (self-hosting): lexer e parser fatti, verificati a specchio con `tests/selfhost_lexer.sh` e `tests/selfhost_parser.sh` |
| `docs/` | Sito (GitHub Pages) e documenti esportati (es. il documento di design in `.md`/`.pdf`); git li versiona col resto, così restano con te quando cloni il progetto |
| `LICENSE` | Testo completo della licenza AGPL-3.0 |

### Dentro `compiler/` (il compilatore Rust `logyxc`)

Fase 1 del bootstrap: il compilatore vero, in **Rust**. Build con `cargo build --release`
(→ `compiler/target/release/logyxc`).

| File | Ruolo |
| --- | --- |
| `src/token.rs` | Tipi di token |
| `src/lexer.rs` | Lexer (sorgente → token), inclusa la cattura dei template web dopo `render` |
| `src/ast.rs` | Albero sintattico |
| `src/parser.rs` | Parser a discesa ricorsiva (token → AST) e compilazione delle isole client `@start-client` → JavaScript |
| `src/modules.rs` | Risoluzione degli `import` |
| `src/codegen.rs` | Inferenza dei tipi e generazione del codice Rust (nativo, WASM, render/server) |
| `src/error.rs` | Tipo d'errore con posizione |
| `src/main.rs` | CLI: `build`/`gen`/`tokens`/`parse`/`build-wasm`/`render`/`build-server`/`serve` |

### Dentro `prototype/` (il frontend in Python)

Prima implementazione eseguibile (lexer → parser → interprete tree-walking), più il transpiler verso
Rust. Solo Python 3.8+, nessuna dipendenza. Convenzione: se il file definisce `fn main()`, viene chiamata
automaticamente.

| File | Ruolo |
| --- | --- |
| `logyx/lexer.py` | Sorgente → token (commenti, interpolazione, template) |
| `logyx/tokens.py` | Tipi di token e parole chiave |
| `logyx/parser.py` | Token → AST (discesa ricorsiva) |
| `logyx/nodes.py` | Nodi dell'AST |
| `logyx/interpreter.py` | Esecuzione dell'AST (ambiti, funzioni, builtin, render delle route) |
| `logyx/client.py` | Compila le isole `@start-client` in JavaScript |
| `logyx/rustgen.py` | Transpiler: AST → Rust (comando `build`) |
| `logyx/modules.py` | Risoluzione degli `import` |
| `logyx/errors.py` | Tipo d'errore |
| `main.py` | CLI del prototipo: esegui · `render` · `serve` · `build` |

## Prerequisiti

Il progetto è tutto qui dentro; sulla macchina servono solo gli strumenti standard:

- **Python 3.8+** — per eseguire il prototipo (nessuna dipendenza esterna).
- **Rust** (`rustc`) — *opzionale*, solo per compilare a nativo con `build`. Senza Rust, `build` genera
  comunque il codice `.rs` da compilare altrove.

## Come iniziare

Due modi: il **prototipo Python** (per provare al volo, senza Rust) e il **compilatore nativo `logyxc`**
(la via completa: nativo, WebAssembly, server HTTP). Fanno le stesse cose sul nucleo e sono verificati
conformi; i comandi di `logyxc` sono nella tabella qui sotto.

```bash
git clone https://github.com/RedRider21/logyx.git
cd logyx

# --- prototipo Python (solo Python 3.8+, nessuna dipendenza) ---
cd prototype
python3 main.py ../examples/hello.logyx                 # esegue un programma
python3 main.py serve ../examples/web_demo.logyx 8137   # server web di prova
cd ..

# --- compilatore nativo logyxc (richiede Rust) ---
cd compiler && cargo build --release && cd ..           # costruisce ./compiler/target/release/logyxc
./compiler/target/release/logyxc build examples/native_fib.logyx   # compila a nativo ed esegue
./compiler/target/release/logyxc serve examples/web_demo.logyx 8137 # server HTTP → http://127.0.0.1:8137
```

## Comandi del compilatore nativo (`logyxc`)

Compila il binario una volta con `cd compiler && cargo build --release`
(→ `compiler/target/release/logyxc`); negli esempi `logyxc` sta per quel percorso (mettilo nel `PATH`,
o usa `./compiler/target/release/logyxc`). Dalla radice del repo:

| Comando | Cosa fa |
|---|---|
| `logyxc build <file>` | Transpila a Rust, compila a nativo ed esegue |
| `logyxc build --harden <file>` | Come `build`, con **hardening** del binario (panic=abort, overflow-checks, strip, LTO) + **checksum** `<bin>.sha256` per la verifica d'integrità |
| `logyxc gen <file>` | Stampa il codice Rust generato |
| `logyxc tokens <file>` / `logyxc parse <file>` | Diagnostica: token / AST |
| `logyxc build-wasm <file>` | Compila a WebAssembly le funzioni `int`/`float`/`bool`/`string` + pagina HTML interattiva |
| `logyxc render <file> <percorso>` | Rende l'HTML di una `route` (lato server) e lo stampa |
| `logyxc build-server <file>` | Compila un server HTTP (crate `tiny_http`) e stampa il path del binario |
| `logyxc serve <file> [porta]` | Compila e avvia il server HTTP (default porta 8080) |

```bash
logyxc build       examples/native_fib.logyx
logyxc build-wasm  examples/native_webstr.logyx   # → .wasm + .html (apri servendo la cartella)
logyxc render      examples/web_demo.logyx /       # stampa l'HTML della route "/"
logyxc serve       examples/web_demo.logyx 8137    # http://127.0.0.1:8137
```
