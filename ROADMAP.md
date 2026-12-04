# Logyx — Roadmap e gap-analysis

- **Autore:** Daniele Deplano (RedRider21) · **Licenza:** AGPL-3.0 · **Aggiornato:** 2026-12-04

Elenco ragionato di ciò che manca a Logyx per diventare un linguaggio "completo", nello spirito del
confronto con PHP e JavaScript. È una mappa delle priorità, non una promessa di avere tutto subito.

## Filosofia (da `DESIGN.md`)

> Il linguaggio resta piccolo, l'ecosistema copre i mondi.

A differenza di PHP (migliaia di funzioni nel cuore del linguaggio), Logyx punta a un **nucleo piccolo e
solido** e a una **libreria standard a strati**, scritta per quanto possibile **in Logyx stesso** (che è
anche il banco di prova verso il self-hosting). Quindi "coprire tutte le funzioni di PHP/JS nel
linguaggio" non è il traguardo: il traguardo è nucleo completo + librerie.

Legenda: ✅ fatto · 🟡 parziale · ⏳ da fare.

---

## Piano 1 — Costrutti del linguaggio (vanno nel compilatore)

Senza questi non si possono nemmeno *scrivere* le librerie: hanno la priorità più alta.

| Costrutto | Stato | Priorità |
| --- | --- | --- |
| `if`/`else`, `while`, `for` (range e liste) | ✅ | — |
| Funzioni con inferenza dei tipi | ✅ | — |
| Errori come valori (`fail`/`?`/`match ok/err`) | ✅ | — |
| Moduli (`import`) | ✅ | — |
| **`break` / `continue`** nei cicli | ✅ | — |
| **Operatori composti** (`+=`, `-=`, `*=`, …) | ✅ | — |
| **Funzioni come valori / closure / lambda** | ✅ lambda `|a,b| expr`; **valori funzione** (`Rc<dyn Fn>`) passabili, chiamabili, **restituiti** (closure che catturano l'ambiente) e **assegnabili a variabile** con tipo annotato (`f: fn(int)->int = |x| x+1`) | — |
| Parametri con default; numero variabile di argomenti | ✅ **default** `p = valore` (in coda); **varargs** `p: tipo...` (ultimo, raccoglie in lista) | — |
| **Record/struct** (tipi con campi, anche in liste/mappe) | ✅ | — |
| `match` generale (sui valori, con `else`) | ✅ | — |
| `enum` (tipi somma) | ✅ varianti con/senza **payload**, costruzione `Nome.Var(args)`, `==` e `match` con binding | 3 |
| Tuple; `for` con indice | ✅ **tuple** `(a, b)` con tipo `(T1, T2)`, ritorni multipli e destructuring `x, y = f()`; **`for` con indice** `for i, x in …` | — |
| **Variabili e costanti globali** (a primo livello, fuori dalle funzioni) | ✅ nei tre backend — `const NOME = …` (immutabile) e variabili globali mutabili; accesso da qualunque funzione, un locale/param omonimo le oscura. Nel backend tipizzato: `thread_local! RefCell` + getter/setter. v0: non ancora globali di tipo collezione/tupla | — |
| Conversioni esplicite (`int()`, `float()`) | ✅ | — |
| **Operatore condizionale (ternario)** `cond ? a : b` | ✅ nei tre backend — espressione, annidabile a destra; `?` disambiguato dalla propagazione errori (ternario solo se seguito da un valore). `examples/native_ternary.logyx` | — |
| **`in` come operatore booleano** (`x in lista`, `k in mappa`, `sub in stringa`) | ✅ nei tre backend — distinto dal `for … in`; lista→contiene, mappa→chiave, stringa→sottostringa. `examples/native_inop.logyx` | — |
| **Operatore di esponente** `**` | ✅ nei tre backend — più stretto di `*`/`/`, destra-assoc; interi→`pow`, float→`powf`. `examples/native_power.logyx` | — |
| **Operatori bit a bit** `& \| ^ << >> ~` | ✅ nei tre backend — su interi, precedenza come in C; il `\|` bit a bit non confligge con la lambda `\|x\|` né col tipo `T \| error` (posizioni diverse). `examples/native_bitwise.logyx` | — |
| **Indicizzazione di stringhe** (`s[i]`) | ✅ nei tre backend — `s[i]` → carattere come stringa di 1. `examples/native_strindex.logyx`. (Tipo carattere/bytes a sé: ⏳) | — |
| **Tipo `set`** (insieme, elementi unici) | ✅ nei tre backend — letterale `{a, b, …}` (distinto dalla mappa), `add`/`remove` per valore, `in`, `len`, `for` ordinato (`BTreeSet`). `examples/native_set.logyx` | — |
| **Collezioni vuote tipizzate** (`xs: [T] = []`, `m: {K: V} = {}`) | ✅ nei tre backend — l'annotazione dà il tipo che i backend tipizzati non possono dedurre. `examples/native_emptytyped.logyx` | — |
| **Stringhe in caratteri** (`len`/`s[i]`/`substring`/`index_of` su UTF-8) | ✅ nei tre backend — indici e lunghezze in caratteri, non byte (prima il nativo divergeva su accenti). `examples/native_utf8.logyx` | — |
| **List comprehension** (`[x*2 for x in xs if …]`) | ✅ nei tre backend — `[espr for var in iterabile (if cond)?]` → lista; itera range/lista/set/chiavi-mappa in ordine deterministico; distinta dalla lista letterale dal `for` dopo il primo elemento. `examples/native_comprehension.logyx` | — |

## Piano 2 — Libreria standard (funzioni, a strati)

Da costruire preferibilmente **in Logyx**, non come builtin infiniti nel compilatore.

| Area | Esempi | Stato |
| --- | --- | --- |
| Stringhe | `len`, `upper`, `lower`, `trim`, `trim_start`/`trim_end`, `index_of`, `last_index_of`, `count`, `substring`, `split`, `join`, `replace`, `repeat`, `reverse`, `pad_left`/`pad_right`, `ord`/`chr`, `fixed`, `matches` (regex) ✅ | ✅ |
| Collezioni di stringhe | liste e mappe di `String` ✅ (vedi `design/collezioni-stringhe.md`) | ✅ |
| Liste | `len`, `push`, `pop`, `insert`, `remove`, `contains`, `index_of`, `count`, `sum`, `min`/`max`, `sort`, `reverse`, `map`, `filter`, `reduce`, `any`, `all`, `slice`, `range` con passo, assegnazione `xs[i]=v` ✅ | ✅ |
| Mappe e insiemi | letterale, accesso, `len`, `has`, `get` (con predefinito), `remove`, `keys`, `values`, iterazione ordinata ✅ · insiemi: `add`, `remove`, `in`, `union`, `intersect`, `difference` ✅ | ✅ |
| Numeri | `abs`, `min`, `max`, `pow`, `floor`, `ceil`, `round`, `trunc`, `sign`, `clamp`, `sqrt`, `random`, `random_int`, conversioni `int`/`float` e fallibili `to_int`/`to_float` ✅ · **libreria matematica** `sin`/`cos`/`tan`, `asin`/`acos`/`atan`/`atan2`, `hypot`, `log`/`log10`/`exp`, `is_nan`/`is_inf`, costanti `pi()`/`e()` ✅ · letterali `1e21`, `0xFF`, `0b1010`, `0o17`, `1_000` ✅ | ✅ |
| I/O e sistema | `print`, `eprint`, **file** (`read_file`/`write_file`/`append_file`/`file_exists`/`delete_file`), **cartelle** (`make_dir`/`delete_dir` solo vuote/`is_dir`/`list_dir`), **stdin** (`read_line`/`read_all`), **ambiente** (`env`), **argomenti CLI** (`args`), **processi esterni** (`run`/`run_code`), `exit`, `sleep`, `clock_ms`, `assert` ✅ | ✅ |
| Dati | **JSON**: `to_json` + `from_json` (scalari/record/liste/mappe) ✅ · **date/tempo**: `now`, `format_date` (crate `chrono`) ✅ | ✅ |

## Piano 2.5 — Librerie esterne (l'ecosistema)

Logyx transpila a Rust: eredita tre porte verso le librerie esterne. **Da costruire** (oggi `import`
carica solo file `.logyx` locali).

| Porta | Cosa apre | Come | Priorità |
| --- | --- | --- | --- |
| **Crates Rust** | l'ecosistema crates.io (serde, reqwest, regex, DB, ...) | `use rust "crate"` + `extern rust fn` (binding), build ibrido `rustc`/`cargo` | ✅ **funziona** — builtin via crate (`sha256`/`from_json`) + **via generica** (`examples/native_extern.logyx`) |
| **FFI con C** | librerie di sistema / C | dichiarazione firme + linker | media |
| **Ponte Python** | numpy/pandas/ML | `PyO3` (CPython incorporato) | bassa (binario pesante, no WASM) |

Nota: il ponte Python è possibile ma costoso (perde il "puro nativo" e il target WASM) → opzione di
nicchia, non fondamento. Le crates Rust coprono quasi tutto ciò che serve.

## Piano 3 — Capacità di piattaforma (il confronto vero con PHP/JS)

Oggi esistono solo come abbozzi nel vecchio motore Python; **non** ancora nel compilatore nativo.

| Capacità | Esempi | Stato |
| --- | --- | --- |
| Web server | routing, HTTP, `render` (HTML) e **`respond`** (stringa/JSON, Content-Type dedicato): **nel compilatore nativo** — `logyxc render`/`serve`/`build-server` (crate `tiny_http`); **database SQLite** già integrato (riga sotto); sessioni ⏳ | 🟢 (nativo) |
| Database | **SQLite**: `db_open`/`db_exec`/`db_query(…, [Record])` (righe tipizzate via record) ✅; altri DB/ORM ⏳ | 🟢 (SQLite) |
| Client | isole `@start-client`→JS **nel compilatore nativo** (eventi, stato, DOM), servite con la pagina; **`fetch`** (chiamate HTTP dall'isola, aggiornamento DOM con la risposta) ✅ | 🟢 (nativo) |
| Target | **WebAssembly (client): Fasi 0+1+2 fatte** — `logyxc build-wasm` compila a WASM funzioni `int`/`float`/`bool`/`string` (stringhe via memoria lineare, senza `wasm-bindgen`), pagina HTML interattiva, e **DOM dal codice Logyx** (`dom_get`/`dom_set`/`dom_log` via import JS del modulo `env`) — `examples/native_wasm`/`native_webstr`/`native_wasmdom`; eventi DOM dal WASM ⏳ | 🟢 |

---

## Scelte di design da valutare (non "buchi": decisioni di paradigma)

Elementi che **alcuni** linguaggi famosi hanno e Logyx no — ma che sono scelte di stile, non lacune del
nucleo. **Aggiornamento 2026-12-03:** metodi/interfacce, generici e concorrenza sono **decisi** ed entrano
nel "Piano verso un linguaggio di primo piano" (sotto); restano da decidere argomenti con nome e spread.

| Elemento | Note / direzione possibile |
| --- | --- |
| **OOP classica**: classi, ereditarietà, **metodi** `x.metodo()`, interfacce | ✅ **Fatto 2026-12-05**: metodi su record ed enum (`fn Tipo.nome()`, `x.nome()`), interfacce implicite stile Go al posto dell'ereditarietà. Niente classi né ereditarietà (scelta). |
| **Generici / polimorfismo parametrico** (`fn<T>`) | **Deciso**: contenitori e librerie riusabili. Piano, punto 4. |
| **Concorrenza**: thread, `async`/`await`, canali | **Deciso**: `spawn` + canali (o `async`), senza data race. Piano, punto 3. |
| **Argomenti con nome** al call-site (`f(x=1)`) e **spread** `*args` in chiamata | Comodità ergonomiche, non essenziali al nucleo. |

## Piano verso un linguaggio di primo piano (metro di misura: Go)

**Obiettivo** (2026-12-03): portare Logyx fra i linguaggi migliori e più usati. Il metro di paragone è
**Go**, il riferimento per linguaggio compilato, semplice e da server; per la parte "un solo linguaggio
per client e server" il concorrente diretto è **TypeScript**. Per ogni area in cui oggi Logyx non è
concorrenziale l'obiettivo è **eguagliare o superare Go**, con una misura concreta che dica quando ci
siamo. **Priorità: prima le funzionalità**; la velocità di compilazione viene per ultima.

### Dove Logyx è già avanti (da mantenere)

| Area | Go | Logyx |
| --- | --- | --- |
| Errori | `if err != nil { return err }` ripetuto ovunque | `T \| error` + `?` + `match ok/err` (compatto, come Rust) |
| Tipi somma | assenti (solo costanti `iota`) | `enum` con dati + `match` con binding |
| `nil` | puntatore `nil` → crash a runtime | nessun `nil` nel compilato |
| Espressività | niente ternario, niente comprehension | ternario, comprehension, inferenza dei parametri |
| Un sorgente client+server | WebAssembly pesante (o TinyGo), nessuna isola client | isole → JavaScript, funzioni → WebAssembly, route sul server |
| Interpretato **o** compilato | solo compilato (`go run` compila) | interprete + compilatore, stesso risultato verificato |
| Aritmetica | overflow intero silenzioso (wrap) | interi verificati: overflow = errore esplicito |

### Dove Go è avanti: obiettivi e misure

| # | Area | Go oggi | Logyx oggi | Obiettivo Logyx | Misura del traguardo |
| --- | --- | --- | --- | --- | --- |
| 1 | ✅ **Errori leggibili** | messaggi chiari del compilatore | **fatto 2026-12-05**: ogni errore è di Logyx, con riga e funzione (nomi, tipi, argomenti, campi, ritorni, fallibilità…); se `rustc` fallisse comunque, messaggio di errore interno con i dettagli in `.rustc.log` | `tests/errori.sh`: 25/25 errori tipici con il loro messaggio, mai testo di Rust |
| 2 | ✅ **Metodi e interfacce** | metodi su tipi + interfacce implicite | **fatto 2026-12-05**: `fn Tipo.nome()` con `self`, campi modificabili, record per riferimento, interfacce implicite (trait nel nativo), errori dedicati | `examples/native_metodi`, `native_interfacce` in conformità |
| 3 | **Concorrenza** | goroutine + canali, nel cuore | assente | `spawn` + canali (o `async`), sicuri per costruzione (niente data race, come Rust) | server che gestisce N richieste in parallelo; test di carico |
| 4 | **Generici** | dal 2022 (1.18) | assenti | `fn primo<T>(xs: [T]) -> T`, contenitori generici | libreria standard scritta con i generici |
| 5 | **Prestazioni a runtime** | ottime (GC efficiente) | il nativo copia molto (liste e stringhe per valore) | passaggio per riferimento dove possibile: **pari o meglio di Go** | benchmark pubblicati contro Go (fib, ordinamenti, stringhe, JSON, HTTP) |
| 6 | **Libreria standard** | HTTP client/server + TLS, crypto, codifiche, tempo, file | nucleo completo, ma piccola | HTTP client (`http_get`…), TLS, crypto (hash, HMAC, cifratura), tempo, file/cartelle | elenco funzioni allineato alla stdlib di Go per le aree web/server |
| 7 | **Strumenti** | `go fmt`, `go test`, `go vet`, LSP, debugger, profiler | solo il compilatore | `logyx fmt`, `logyx test`, `logyx check`, LSP per VS Code, poi debugger | si scrive e prova Logyx in un editor con completamento ed errori in linea |
| 8 | **Pacchetti** | `go get`, moduli versionati | `import` di file locali + crate Rust | gestore di pacchetti con versioni e registro | installare una libreria di terzi con un comando |
| 9 | **Stabilità e documentazione** | promessa di compatibilità Go 1 (2012) | versione 0 | specifica del linguaggio + promessa di compatibilità dalla 1.0, tutorial, esempi | specifica pubblicata; nessuna rottura fra versioni minori |
| 10 | **Indipendenza dalla toolchain** | un solo strumento (~250 MB) | servono Python e Rust (~1 GB) | self-hosting + backend proprio: **solo Logyx** | `logyx` compila sé stesso senza Python né Rust installati |
| 11 | **Velocità di compilazione** *(ultima per scelta)* | rapidissima | lenta (passa da `rustc`) | arriva col backend proprio | tempo di build confrontato con `go build` |

### Facilità d'uso: le trappole da togliere per prime (verificate il 2026-12-04)

Per i primi passi Logyx è già vicino a Python (niente `;`, formattazione libera, tipi facoltativi,
`and`/`or`/`not`, interpolazione). Ma tre programmi naturali funzionano con l'interprete e **non** nel
compilato — proprio ciò che fa sembrare un linguaggio poco intuitivo. Vanno risolti per primi:

| Trappola | Oggi | Scelta consigliata |
| --- | --- | --- |
| ✅ Una funzione modifica una lista ricevuta (`push(xs, 99)`) | **fatto 2026-12-04**: identico nei tre backend (prima: interprete sì, compilato errore di Rust) | **collezioni passate per riferimento** (come Python, JavaScript, le slice di Go): stessa semantica ovunque; nel nativo `&mut` dove la funzione modifica, `&` dove legge (è anche il passo "prestazioni"); **assegnazione = copia** (niente alias a sorpresa); riassegnare un parametro collezione = errore chiaro |
| ✅ `1 + 2.5`, `n * 1.5` con `n` intero | **fatto 2026-12-04**: promozione in operazioni, confronti, variabili, ritorni, argomenti, campi, liste | **promozione automatica** int → float nelle operazioni miste (come Python/JavaScript; Go la vieta, ma è una delle sue rigidità più criticate) |
| ✅ `fn eco(x) { return x }` senza tipo | **fatto 2026-12-04**: il tipo si deduce dagli argomenti delle chiamate | **inferenza anche dalle chiamate**: il tipo del parametro si deduce dagli argomenti con cui la funzione viene chiamata |

Attriti minori, nello stesso blocco — **fatti 2026-12-05** ✅: stringhe letterali tra apici singoli
`'...'` (niente interpolazione, comode per JSON e regex), `print`/`eprint` con più argomenti (o
nessuno), messaggio chiaro per il ternario spezzato dopo il `?`.

### Il percorso per togliere Rust (e Python)

Python e Rust sono **impalcature temporanee** (vedi `DESIGN.md`). Si tolgono in due passi:

1. **Compilatore scritto in Logyx** (in corso: lexer ✅ e parser ✅ in `selfhost/`, poi inferenza e
   generazione). Python sparisce; il compilatore Logyx genera ancora Rust e usa `rustc`.
2. **Backend proprio**: il compilatore Logyx produce direttamente WebAssembly (il passo più semplice) e
   codice macchina x86-64/ARM. Rust sparisce. I test a specchio di oggi (`conformance`, `limiti`,
   `riferimento`, `selfhost_*`) diventano il collaudo del backend nuovo.

Alla fine restano **due esecutori scritti in Logyx**: il compilatore (produzione) e l'interprete (esecuzione
immediata, script, REPL, riferimento dei test).

## Ordine consigliato (le prossime tappe)

Fatto finora: **nucleo "da ogni linguaggio" completo** (Piano 1, incluse globali, ternario, `in`, `**`,
bit a bit, `s[i]`, set, comprehension), **libreria matematica**, **self-hosting fasi 1-2** (lexer e parser
in Logyx, 87/87 a specchio).

1. **Audit di tutti i comandi** (richiesto 2026-10-25): parte 1 inventario ✅, parte 2 esempi del
   riferimento ✅ (`tests/riferimento.sh`), parte 3 casi limite ✅ (`tests/limiti.sh`: interi verificati,
   float IEEE, indici, errori `Errore: <motivo>` uguali nei tre backend), **parte 4 completezza ✅**
   (2026-12-04): letterali `1e21`/`0xFF`/`0b1010`/`0o17`/`1_000`, conversioni fallibili `to_int`/
   `to_float`, 40 comandi nuovi su stringhe, liste, mappe, insiemi, matematica, file e sistema
   (vedi Piano 2). **Audit dei comandi completato.**
2. **Audit di cybersecurity** (richiesto 2026-10-25; si fa quando lo dice l'utente): memory-safety,
   panic, iniezioni in `run`/SQL/HTML, percorsi file, ricorsione profonda, hardening dei binari.
3. **Piano verso il primo piano** (sopra), **funzionalità prima**: **facilità d'uso** ✅ (collezioni per
   riferimento, promozione int → float, inferenza dalle chiamate, stringhe `'...'`, `print` con più
   argomenti, errore chiaro sul ternario spezzato) → errori sempre di Logyx ✅ → metodi e
   interfacce ✅ → concorrenza → generici → prestazioni (riferimenti, benchmark contro Go) → libreria
   standard → strumenti (`fmt`, `test`, LSP) → pacchetti → specifica e stabilità.
4. **Self-hosting fasi 3+** (inferenza, generazione, poi backend proprio): conviene **dopo** le nuove
   funzionalità, perché il compilatore in Logyx dovrà supportare tutto ciò che il linguaggio offre; le
   funzionalità si sviluppano prima nel compilatore attuale (più rapido da far evolvere).
5. **Scelte di design** ancora aperte (sopra): argomenti con nome, spread.

Ogni tappa segue il ciclo già rodato: implementare nei tre backend, aggiungere un esempio, mantenere
verde `tests/conformance.sh`.
