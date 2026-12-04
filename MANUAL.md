# Manuale di Logyx

- **Autore:** Daniele Deplano (RedRider21) · **Licenza:** AGPL-3.0 · **Aggiornato:** 2026-09-28

Manuale di riferimento del linguaggio **Logyx** e delle sue funzioni, aggiornato via via che il progetto
cresce. Descrive ciò che il prototipo esegue davvero oggi; le parti non ancora fatte sono elencate in fondo.

> **Logyx in breve:** è un linguaggio **contemporaneamente client e server** (un solo sorgente per
> route, HTML, API e database sul server e per interfaccia, eventi e WebAssembly nel browser) e funziona
> **indifferentemente interpretato o compilato** (esecuzione immediata con l'interprete, oppure binario
> nativo / WebAssembly con il compilatore), con lo stesso risultato nei due modi.

Legenda stato: ✅ implementato · 🟡 parziale · ⏳ previsto.

---

## Come funziona: compilatore, server, client

Il quadro d'insieme prima dei dettagli — utile soprattutto se sei nuovo al linguaggio.

`logyxc` (e il prototipo `python3 main.py`) è uno **strumento da sviluppo**: gira **sulla tua macchina**,
come `gcc` o `rustc`. Non si installa né sul server né nel browser; prende il tuo sorgente `.logyx` e
**produce artefatti**. *Dove* va ciascun artefatto dipende dal comando:

- `build` → un **eseguibile nativo** (gira dove lo metti tu);
- `build-server` / `serve` → un **binario server HTTP**, da tenere **su un server** (o su `localhost` in sviluppo);
- `build-wasm` → un `.wasm` + un `.html` da aprire **nel browser** (file statici);
- `render` → stampa l'HTML di una route (per controllare in sviluppo).

**Un sorgente, due nature.** In un file web il codice è di due tipi, con il confine esplicito:

- il **codice server** (`route`, `render`, le funzioni) finisce nel **binario server** e gira sul server;
- le **isole client** (`@start-client … @end-client`) sono compilate a **JavaScript** e **inviate nella
  pagina** al browser, dove girano (clic, DOM, stato).

**Cosa succede quando qualcuno usa l'app.** Tu compili una volta sulla tua macchina e avvii il binario
server (`serve`); resta in ascolto su una porta. L'utente apre il browser → richiesta HTTP → il server
esegue la route, rende l'HTML e vi include lo `<script>` dell'isola → il browser mostra la pagina ed
esegue il JavaScript. È lo stesso schema di PHP o Next.js, ma server e client **nascono dallo stesso
file e dallo stesso linguaggio**.

**Mettere online** significa copiare quel binario su un server e avviarlo: è autosufficiente, e il
browser dell'utente non installa nulla (riceve pagine web normali). In locale provi già tutto con
`logyxc serve app.logyx 8080` e `http://127.0.0.1:8080`.

> Nota: `build-wasm` è un caso a parte — porta nel browser **funzioni di puro calcolo** come
> WebAssembly (per velocità) e può girare anche **senza server**, servendo i file statici. Le isole
> client, invece, servono l'interattività del DOM e per questo diventano JavaScript.

---

## 1. Eseguire un programma

Dal prototipo Python (cartella `prototype/`, serve solo Python 3.8+):

| Comando | Cosa fa |
| --- | --- |
| `python3 main.py <file>.logyx` | Esegue il programma (chiama `main()` se presente) |
| `python3 main.py render <file> <percorso>` | Stampa l'HTML reso da una route |
| `python3 main.py serve <file> [porta]` | Avvia un server HTTP |
| `python3 main.py build <file>` | Transpila un sottoinsieme tipizzato in Rust (compila se c'è `rustc`) |

Dal compilatore nativo `logyxc` (cartella `compiler/`, build con `cargo build --release`):

| Comando | Cosa fa |
| --- | --- |
| `logyxc build <file>` | Transpila a Rust, compila a nativo ed esegue |
| `logyxc build --harden <file>` | Come `build`, ma **blinda** il binario (`panic=abort`, overflow-checks, strip, LTO) e scrive il **checksum** `<bin>.sha256` (verifica: `sha256sum -c`) |
| `logyxc gen <file>` | Stampa il codice Rust generato |
| `logyxc tokens <file>` / `logyxc parse <file>` | Diagnostica: token / AST |
| `logyxc build-wasm <file>` | Compila a WebAssembly le funzioni `int`/`float`/`bool`/`string` + pagina HTML interattiva |
| `logyxc render <file> <percorso>` | Rende e stampa l'HTML di una `route` (lato server) |
| `logyxc build-server <file>` | Compila un server HTTP (crate `tiny_http`) e stampa il path del binario |
| `logyxc serve <file> [porta]` | Compila e avvia il server HTTP (default porta 8080) |

## 2. Sintassi di base ✅

- **Non posizionale**: i blocchi usano le graffe `{ }`; l'indentazione è solo estetica.
- **Niente terminatori di statement**: non si usa il `;` (è un errore lessicale). Le istruzioni sono
  delimitate dalla struttura; gli a-capo sono liberi (un'espressione può continuare sulla riga successiva).
- **Commenti**: `//` a riga singola, `/* ... */` a blocco.
- **Poche parentesi tonde**: nei costrutti di controllo NON si usano `()` attorno alla condizione.

```
if x > 0 { print("positivo") }      // non:  if (x > 0)
```

## 3. Tipi e valori ✅

| Tipo | Esempi | Note |
| --- | --- | --- |
| `int` | `42`, `-7`, `1_000_000`, `0xFF`, `0b1010`, `0o17` | interi a 64 bit verificati; basi 16/2/8 e separatori `_` fra le cifre |
| `float` | `3.14`, `1e21`, `2.5e-3` | virgola mobile IEEE (anche in notazione scientifica) |
| `bool` | `true`, `false` | |
| `string` | `"ciao"` | con interpolazione `"{...}"` |
| `nil` | `nil` | assenza di valore (solo nell'interprete; nei backend compilati usa `T \| error` o un enum) |
| lista `[T]` | `[1, 2, 3]` | vedi §7 |
| mappa `{K: V}` | `{"nome": "Ada"}` | vedi §7 |

I tipi sono **opzionali** (gradual typing): si annotano dove servono, con `nome: tipo`.

## 4. Variabili, costanti, operatori ✅

```
x = 10                 // dichiarazione + assegnazione
nome: string = "Ada"   // con tipo esplicito
const PI = 3.14159     // costante (non riassegnabile)
```

**Variabili e costanti globali** (a primo livello, fuori dalle funzioni): si dichiarano come le locali
(`const NOME = …` oppure `totale = 0`) e sono accessibili da **qualunque funzione**; le `const` non si
riassegnano. Un parametro o un locale con lo stesso nome **oscura** il globale. Funzionano nei tre backend
(nel compilatore/transpiler sono realizzate con `thread_local!` + `RefCell`). v0: non ancora globali di
tipo collezione/tupla nel backend tipizzato. Esempio `examples/native_globals.logyx`.

- Aritmetici: `+  -  *  /  %` — fra interi `/` è divisione intera troncata verso zero (come Rust)
- **Esponente**: `**` (es. `2 ** 10`) — più stretto di `*`/`/`, associativo a destra (`2 ** 3 ** 2` = `2 ** 9`)
- Confronto: `==  !=  <  <=  >  >=`
- **Appartenenza**: `elemento in collezione` → `bool` (lista: contiene il valore; mappa: ha la chiave;
  stringa: contiene la sottostringa). È distinto dal ciclo `for x in …`.
- Logici: `and  or  not`
- **Bit a bit** (su interi): `&` AND, `|` OR, `^` XOR, `<<`/`>>` shift, `~` NOT. Precedenza come in C
  (`~` unario; poi `<<`/`>>`; poi `&`; poi `^`; poi `|`). Il `|` bit a bit non si confonde con la lambda
  `|x|` né col tipo `T | error` (sono in posizioni diverse).
- **Condizionale (ternario)**: `cond ? a : b` (vedi §5).
- `+` fra stringhe (o stringa e numero) concatena.
- Assegnazione composta: `+=  -=  *=  /=  %=` — per esempio `x += 1` equivale a `x = x + 1`.

### Numeri ed errori di esecuzione: le regole (uguali in interprete e compilato)

- **Interi e float insieme**: in un'operazione con un float l'intero diventa float in automatico
  (`1 + 2.5` = `3.5`, `n * 1.5`, confronti, variabili che ricevono sia interi sia float come un totale
  che parte da `0`, ritorni misti, argomenti/campi dichiarati `float`, liste `[1, 2.5]`). Fra **due
  interi** `/` resta la divisione intera (`7 / 2` = `3`): per il decimale `float(7) / 2` = `3.5`.
- **Interi a 64 bit verificati**: un risultato fuori da −9223372036854775808…9223372036854775807 non
  "ricomincia da capo" in silenzio ma ferma il programma con `Errore: overflow intero` (vale per `+ - *`,
  `**`, `abs`, il meno unario). Fra interi `/` tronca verso zero, `%` ha il segno del dividendo; dividere
  (o fare il resto) per zero dà `Errore: divisione per zero` / `Errore: modulo per zero`.
- **Potenza intera**: `**` e `pow` fra interi vogliono un esponente ≥ 0 (altrimenti errore: per le frazioni
  usa un float, `2.0 ** -1` = `0.5`). **Scorrimenti** `<<`/`>>`: da 0 a 63 posizioni, su 64 bit in
  complemento a due.
- **Float IEEE 754** (come Go, Rust, Java, JavaScript): `1.0 / 0.0` = `inf`, `-1.0 / 0.0` = `-inf`,
  `0.0 / 0.0` = `NaN`, `sqrt(-1.0)` = `NaN`, `log(0.0)` = `-inf`. Si stampano senza notazione esponenziale
  (`0.0000001`) e senza `.0` finale se interi (`2.0` → `2`).
- **Indici**: da 0 a `len - 1` per liste e stringhe; negativo od oltre la fine → `Errore: indice fuori dai
  limiti: 5 (lunghezza 3)`. Chiave di mappa assente → `Errore: chiave non presente: …` (usa `has`).
  `substring` e `slice` invece sono **tolleranti**: limiti riportati nell'intervallo valido.
- **Formato degli errori**: sempre `Errore: <motivo>` su stderr e codice d'uscita 1, con l'interprete come
  con il binario compilato (mai la traccia interna di Python o di Rust). In un **server** un errore in una
  route non ferma il servizio: la richiesta riceve `500 errore interno` e l'errore viene registrato.

Queste regole sono verificate dal test `tests/limiti.sh` (39 casi limite nei tre backend).

## 5. Controllo di flusso ✅

```
if x > 0 { ... } else if x == 0 { ... } else { ... }
while x > 0 { x = x - 1 }
for n in numeri { print(n) }
```

Dentro `while` e `for` si possono usare `break` (esce dal ciclo) e `continue` (passa all'iterazione
successiva).

**Operatore condizionale (ternario)**: `condizione ? valore_se_vero : valore_se_falso`. A differenza
dell'istruzione `if`, è un'**espressione** (ha un valore) e si usa ovunque serva un valore. Si annida a
destra. (Il `?` qui non si confonde con la propagazione errori `espr?`: è ternario solo quando il valore
che segue inizia **sulla stessa riga** del `?`. Così `x = f()?` a fine riga, seguito da una riga che
comincia con un nome, resta una propagazione d'errore; un ternario spezzato dopo il `?` dà un errore che
lo spiega.)

```
segno = n > 0 ? "positivo" : n < 0 ? "negativo" : "zero"
assoluto = n < 0 ? -n : n
print(x > 5 ? "grande" : "piccolo")
```

Il `for` ha anche la forma **con indice**: `for i, x in …` lega `i` all'indice (intero, 0-based) e
`x` all'elemento. Vale su liste, `range` e chiavi (ordinate) di mappa.

```
for i, f in ["mela", "pera"] { print("{i}: {f}") }   // 0: mela / 1: pera
```

Il costrutto `match` sceglie un ramo **per valore** (confronto di uguaglianza); `else` è il ramo di
default, opzionale:

```
match n {
    0 { print("zero") }
    1 { print("uno") }
    else { print("altro") }
}
```

(Il `match` con i rami `ok`/`err` è invece la gestione degli errori, vedi §6c.)

## 6. Funzioni ✅

```
fn saluta(nome: string) -> string {
    return "Ciao " + nome
}

fn doppio(n) { return n * 2 }   // tipi opzionali

fn main() { print(saluta("mondo")) }
```

Se esiste `main()`, viene chiamata automaticamente.

**Tipi dedotti.** I tipi di parametri e ritorno si possono omettere: si deducono dall'uso nel corpo e,
se non basta, **dagli argomenti delle chiamate** (`fn eco(x) { return x }` chiamata con `eco("ciao")`
→ `x` è `string`). L'annotazione serve solo se le chiamate usano tipi diversi.

**Collezioni e funzioni.** Una lista, una mappa o un insieme passati a una funzione sono **quelli del
chiamante**: la funzione può modificarli (come in Python e JavaScript). Un'**assegnazione** `b = a`
invece fa una **copia** indipendente (niente modifiche a sorpresa). Riassegnare un parametro
collezione (`xs = [...]`) è un errore: si usa una variabile nuova. Nel compilato le collezioni passano
per riferimento senza copie (`&`, o `&mut` se la funzione le modifica): è anche più veloce.

```
fn aggiungi(xs: [int]) { push(xs, 99) }
a = [1, 2]
aggiungi(a)      // a = [1, 2, 99]
b = a            // copia
push(b, 5)       // a resta [1, 2, 99]
```

**Parametri con valore di default.** Un parametro può avere un valore di default (`p = espressione`);
gli argomenti in coda si possono allora omettere nella chiamata. I parametri con default devono stare
**in fondo** alla lista. Il tipo, se non annotato, è dedotto dal valore di default.

```
fn saluta(nome: string, saluto: string = "Ciao") -> string {
    return saluto + ", " + nome
}
fn passo(n, step = 1) { return n + step }   // step dedotto int dal default

saluta("Ada")           // Ciao, Ada
saluta("Ada", "Ehi")    // Ehi, Ada
passo(10)               // 11
```

**Numero variabile di argomenti (varargs).** L'ultimo parametro può essere un `varargs`, scritto
`nome: tipo...` (tre punti): raccoglie gli argomenti in coda in una **lista** `[tipo]`. Può essere solo
l'ultimo parametro e non può avere un default.

```
fn somma(nums: int...) -> int {
    tot = 0
    for n in nums { tot += n }
    return tot
}
somma(1, 2, 3)   // 6
somma()          // 0
```

## 6b. Moduli e import ✅

`import "file.logyx"` porta nel programma le definizioni (funzioni) di un altro file. Il percorso è
relativo al file che importa; l'estensione `.logyx` può essere omessa.

```
// lib_math.logyx
fn quadrato(n) { return n * n }

// main.logyx
import "lib_math.logyx"
fn main() { print(quadrato(9)) }     // 81
```

- Ogni file è caricato **una sola volta** (import ripetuti o ciclici sono gestiti).
- Un nome di funzione definito in più moduli dà un errore chiaro (niente collisioni silenziose).
- Vale sia per l'interprete sia per la compilazione nativa (`build`): l'inferenza dei tipi funziona
  anche fra le funzioni importate. Vedi `examples/use_import.logyx` e `examples/lib_math.logyx`.

## 6c. Gestione degli errori ✅

Gli errori sono **valori** (modello Result), non eccezioni. Una funzione che può fallire lo dichiara con
`-> T | error` (o lo si lascia dedurre): restituisce un valore di tipo `T` **oppure** un errore.

| Costrutto | Effetto |
| --- | --- |
| `fail "messaggio"` | Esce dalla funzione restituendo un errore con quel messaggio |
| `espr?` | Se `espr` è un errore, lo propaga (esce dalla funzione); altrimenti dà il valore |
| `match espr { ok v { … } err e { … } }` | Gestisce i due casi: `v` è il valore, `e` è il messaggio d'errore |

```
fn dividi(a, b) -> int | error {
    if b == 0 { fail "divisione per zero" }
    return a / b
}

fn meta(x) -> int | error {
    return dividi(x, 2)?          // propaga se dividi fallisce
}

fn main() {
    match dividi(10, 0) {
        ok v  { print("risultato = {v}") }
        err e { print("errore: {e}") }
    }
}
```

Vale sia per l'interprete sia per `build`: in Rust `-> T | error` diventa `Result<T, String>`, `fail`
diventa `return Err(...)`, `?` è l'omonimo operatore di Rust e `match ok/err` diventa `match Ok/Err`.
Il tipo fallibile è **dedotto** anche senza annotazione, se il corpo usa `fail` o `?`. Vedi
`examples/errori.logyx`.

## 6d. Record (tipi con campi) ✅

Un `record` è un tipo con **campi nominati** (come una struct).

```
record Persona {
    nome: string,
    eta: int
}

fn descrivi(p: Persona) -> string {
    return p.nome + " ha " + str(p.eta) + " anni"
}

fn main() {
    ada = Persona("Ada", 36)     // costruzione posizionale
    print(descrivi(ada))
    print(ada.nome)              // accesso ai campi: Ada
}
```

- **Definizione:** `record Nome { campo: tipo, ... }` — i campi hanno tipi espliciti.
- **Costruzione:** `Nome(v1, v2, ...)`, nell'ordine dei campi.
- **Accesso ai campi:** `valore.campo`.
- I record si possono passare alle funzioni e restituire. Vale per l'interprete e per `build`: in Rust
  diventano `struct` con `#[derive(Clone, PartialEq)]`. Vedi `examples/native_record.logyx`.
- I record possono stare in **liste e mappe**: `[Persona("Ada", 36), ...]`, `{"k": Persona(...)}`;
  si iterano, indicizzano e se ne accede ai campi (`gente[0].nome`, `for p in gente { p.eta }`). Vedi
  `examples/native_recordlist.logyx`.
- **Campi modificabili:** `p.eta = 37`, anche annidati (`p.casa.citta = "Parigi"`) e sugli elementi di
  liste e mappe (`gente[0].eta += 1`). Come per le collezioni, una funzione che riceve un record **lavora
  sull'originale** (può modificarlo), mentre `b = a` fa una **copia** indipendente.

### Metodi ✅

Un **metodo** si definisce con `fn Tipo.nome(…)`: dentro, `self` è il valore su cui viene chiamato (non
si dichiara). Si chiama con `valore.nome(…)`. Vale per i record e per gli enum.

```
record Persona { nome: string, eta: int }

fn Persona.saluto() -> string { return "Ciao, sono {self.nome}" }
fn Persona.compleanno() { self.eta += 1 }          // modifica il record del chiamante

ada = Persona("Ada", 36)
ada.compleanno()
print(ada.saluto(), ada.eta)                       // Ciao, sono Ada 37
gente[0].compleanno()                              // modifica l'elemento della lista
```

Nel compilato un metodo è una funzione che riceve `self` per riferimento: `&` se lo legge soltanto,
`&mut` se lo modifica. Vedi `examples/native_metodi.logyx`.

### Interfacce ✅

Un'**interfaccia** elenca dei metodi; un record la **soddisfa da solo** se li ha tutti, come in Go (non
si scrive "implements"). Una variabile, una lista o un parametro di tipo interfaccia accettano qualsiasi
record che la soddisfa: è il **polimorfismo** di Logyx.

```
interface Forma {
    area() -> float
    nome() -> string
}
fn Cerchio.area() -> float { return 3.14159 * self.r * self.r }
fn Cerchio.nome() -> string { return "cerchio" }
// … stessi metodi per Rettangolo e Quadrato …

fn descrivi(f: Forma) -> string { return f.nome() + " di area " + fixed(f.area(), 2) }

forme: [Forma] = [Cerchio(1.0), Rettangolo(2.0, 3.0)]   // record diversi nella stessa lista
push(forme, Quadrato(2.5))
for f in forme { print(descrivi(f)) }
```

- `interface` è una parola contestuale (come `route`): si può ancora usare come nome di variabile.
- Tramite un'interfaccia i metodi possono solo **leggere** il record: un metodo che modifica `self`
  non è utilizzabile da un valore di tipo interfaccia (errore chiaro). Il compilatore verifica anche
  che il record abbia tutti i metodi con i tipi di ritorno giusti.
- Nel compilato le interfacce diventano **trait** di Rust (valori `Rc<dyn Interfaccia>`, parametri
  `&dyn Interfaccia`). Vedi `examples/native_interfacce.logyx`.

### Enum ✅

Un `enum` è un tipo con un insieme chiuso di **varianti**. Le varianti possono avere un **payload**
(dati associati, posizionali e tipizzati).

```
// varianti semplici: confronto con == e match per valore
enum Colore { Rosso, Verde, Blu }

c = Colore.Verde          // accesso qualificato alla variante
c == Colore.Verde         // → true
match c {
    Colore.Rosso { return "rosso" }
    Colore.Verde { return "verde" }
    else         { return "altro" }
}

// varianti con payload: match che lega i dati
enum Forma {
    Cerchio(float),
    Rettangolo(float, float),
    Punto
}

fn area(f: Forma) {
    match f {
        Cerchio(r)       { return 3.14 * r * r }   // r legato al payload
        Rettangolo(b, h) { return b * h }
        Punto            { return 0.0 }
    }
}

a = area(Forma.Cerchio(2.0))                       // costruzione: Nome.Variante(args)
```

- **Definizione:** `enum Nome { VarA, VarB(tipo, ...), ... }` (payload posizionale opzionale).
- **Costruzione:** `Nome.Variante` (senza payload) oppure `Nome.Variante(v1, v2)` (con payload).
- **Uso:** confronto con `==` e `match` — per le varianti **senza payload** il match confronta per valore;
  per quelle **con payload** i rami `Variante(bind, ...)` **legano** i campi a nuovi nomi (usa `else` o
  copri tutte le varianti). In Rust diventa un `enum` con `#[derive(Clone, PartialEq)]`.
- Passabile/ritornabile dalle funzioni (annota il tipo: `fn f(c: Colore)`).
  Vedi `examples/native_enum.logyx` e `examples/native_enumpayload.logyx`.

### Tuple ✅

Una **tupla** raggruppa più valori, anche di tipo diverso: letterale `(a, b, …)`, tipo `(T1, T2, …)`.
Servono soprattutto per **restituire più valori** da una funzione, letti con il **destructuring**
`x, y = …` (dichiara `x` e `y` dai componenti).

```
fn minmax(a: int, b: int) -> (int, int) {
    if a < b { return (a, b) }
    return (b, a)
}

fn main() {
    lo, hi = minmax(8, 3)        // destructuring
    print(lo)                    // 3
    nome, eta = ("Ada", 36)      // tupla eterogenea
    print(eta)                   // 36
}
```

- **Letterale:** `(a, b, …)` (almeno 2 elementi; `(x)` è solo un raggruppamento).
- **Tipo:** `(T1, T2, …)` → in Rust una tupla `(R1, R2, …)`.
- **Destructuring:** `a, b = espressione` lega i nomi ai componenti della tupla (binding immutabili).
- v0: l'accesso per posizione `t.0` non c'è ancora; si usa il destructuring. Vedi
  `examples/native_tuple.logyx`.

## 7. Collezioni ✅

Liste e mappe: letterali, indicizzazione, `len`, iterazione con `for`.

```
xs = [3, 1, 2]
xs[0]            // 3  (lettura)
xs[0] = 9        // assegnazione a un elemento
len(xs)          // 3
for x in xs { ... }

m = {"nome": "Ada"}
m["nome"]              // "Ada"
m["eta"] = 36          // aggiunge/aggiorna una chiave
has(m, "nome")         // true
keys(m)                // chiavi, ordinate (deterministico)
values(m)              // valori, nell'ordine delle chiavi
for k in m { ... }     // itera le chiavi della mappa, ordinate
```

Mutazioni: `push(lista, x)` aggiunge `x` in coda, `remove(lista, i)` toglie l'elemento all'indice `i`,
`sort(lista)` ordina in place. Altre operazioni: `sum(lista)`, `contains(lista, x)`, `has(mappa, chiave)`,
`map`/`filter`/`reduce` (con una funzione nominata **o** una lambda inline). Le chiavi di mappa si
iterano **ordinate** (`for k in m`, `keys(m)`): l'ordine è deterministico, quindi prototipo e compilatore
nativo danno lo stesso risultato. Porzioni di lista con `slice(lista, a, b)`. Liste e mappe si passano
alle funzioni e si restituiscono (anche nel compilatore nativo). Una lista/mappa **vuota** si dichiara col
suo tipo, così i backend tipizzati sanno cosa conterrà:

```
nums: [int] = []               // lista vuota di interi
conta: {string: int} = {}      // mappa vuota stringa → intero
push(nums, 10)
conta["a"] = 1
```

**Insiemi (`set`)**: collezione di **elementi unici**, letterale `{a, b, …}` (senza `:`, così si distingue
dalla mappa `{k: v}`; `{}` resta la mappa vuota). I duplicati nel letterale vengono fusi. Operazioni:
`add(s, x)` aggiunge, `remove(s, x)` toglie **per valore**, `x in s` appartenenza, `len(s)` cardinalità,
`for x in s` scorre gli elementi **ordinati** (deterministico, come le chiavi di mappa). Nel nativo è un
`BTreeSet`.

```
s = {3, 1, 2, 2}     // {1, 2, 3}
add(s, 5)
print(2 in s)        // true
print(len(s))        // 4
```

**List comprehension**: `[espr for var in iterabile (if cond)?]` costruisce una **lista** scorrendo
`iterabile` (un `range`, una lista, un insieme o le chiavi di una mappa — in ordine deterministico),
legando `var` a ogni elemento e raccogliendo il valore di `espr`; con `if cond` filtra. È distinta dalla
lista letterale `[a, b, …]` dalla parola `for` subito dopo il primo elemento. Il risultato è una lista a
tutti gli effetti (iterabile, indicizzabile, `len`, `sum`, …).

```
nums = [1, 2, 3, 4, 5]
doppi    = [x * 2 for x in nums]              // [2, 4, 6, 8, 10]
pari     = [x for x in nums if x % 2 == 0]    // [2, 4]
quadrati = [i * i for i in range(1, 6)]       // [1, 4, 9, 16, 25]
```

## 8. Stringhe e interpolazione ✅

```
nome = "Logyx"
print("Ciao da {nome}!")     // Ciao da Logyx!
```

**Stringhe tra apici singoli** (`'...'`): testo **letterale**, senza interpolazione, come in PHP: le
graffe restano graffe (`'{"anni": 36}'`) e le barre non vanno raddoppiate (`'\d{4}'` per le regex).
Escape solo `\'` e `\\`; può andare a capo. Le stringhe tra virgolette `"..."` interpolano.

**Sequenze di escape**: `\n` (a capo), `\t` (tabulazione), `\r` (ritorno carrello), `\"` (virgolette),
`\\` (barra rovesciata), `\{` e `\}` (graffe letterali, che altrimenti aprono un'interpolazione).
Qualsiasi altro carattere dopo `\` vale sé stesso.

**Indicizzazione**: `s[i]` restituisce il carattere in posizione `i` come **stringa di 1** (non c'è un
tipo carattere a sé). Si concatena e si confronta come una normale stringa. Per sottostringhe più lunghe
c'è `substring(s, a, b)`.

```
s = "logyx"
print(s[0])        // l
print(s[0] + s[1]) // lo
```

## 9. Funzioni builtin ✅

| Funzione | Descrizione |
| --- | --- |
| `print(x)` / `print(a, b, …)` / `print()` | Stampa (più argomenti separati da uno spazio; senza argomenti una riga vuota). Liste `[a, b]`, mappe `{k: v}` con chiavi ordinate, insiemi `{a, b}` ordinati, tuple `(a, b)`, record `Nome(campo: v)`, enum `Tipo.Variante`: la stessa forma in `str(x)`, nell'interpolazione `"{x}"` e in tutti i backend |
| `len(x)` | Lunghezza di lista, mappa o stringa |
| `str(x)` | Converte in stringa |
| `int(x)` | Converte in intero: da stringa (0 se non valido) o da float (tronca) |
| `float(x)` | Converte in float: da stringa (0.0 se non valido) o da intero |
| `range(n)` / `range(a, b)` | Lista `0 .. n-1`, oppure `a .. b-1` |
| `push(lista, x)` | Aggiunge `x` in coda alla lista (la muta); usala come istruzione |
| `remove(lista, i)` | Toglie l'elemento all'indice `i` (lista) o **per valore** `x` (insieme); muta la collezione; usala come istruzione |
| `add(insieme, x)` | Aggiunge `x` a un **insieme** (ignorato se già presente); muta l'insieme; usala come istruzione |
| `abs(x)` | Valore assoluto di `x` (int o float) |
| `min(a, b)` / `max(a, b)` | Il minore / il maggiore fra due numeri dello stesso tipo |
| `pow(base, esp)` | `base` elevato a `esp` (interi, `esp >= 0`) |
| `floor(x)` / `ceil(x)` | Arrotonda verso il basso / verso l'alto (ritorna un intero) |
| `round(x)` | Arrotonda all'intero più vicino, metà lontano dallo zero (`2.5`→`3`, `-2.5`→`-3`) |
| `sqrt(x)` | Radice quadrata (ritorna un float) |
| `sin(x)` / `cos(x)` / `tan(x)` | Funzioni trigonometriche (radianti); ritornano un float |
| `log(x)` / `log10(x)` | Logaritmo naturale (`ln`) / in base 10 |
| `exp(x)` | Esponenziale `e^x` |
| `pi()` / `e()` | Costanti π ed e (float) |
| `random()` | Float casuale in `[0, 1)` (crate `rand`); non deterministico, come `now()` |
| `sum(lista)` | Somma degli elementi (lista di interi) |
| `sort(lista)` | Ordina la lista in ordine crescente (la muta); usala come istruzione |
| `upper(s)` / `lower(s)` | La stringa `s` in maiuscolo / minuscolo |
| `contains(lista, x)` | `true` se la lista contiene il valore `x` |
| `slice(lista, a, b)` | Nuova lista con gli elementi da `a` incluso a `b` escluso (non muta l'originale) |
| `trim(s)` | La stringa `s` senza gli spazi iniziali e finali |
| `has(mappa, chiave)` | `true` se la mappa contiene la chiave |
| `keys(mappa)` | Lista delle chiavi, **ordinate** (output deterministico) |
| `values(mappa)` | Lista dei valori, nell'ordine delle chiavi ordinate |
| `index_of(s, sub)` | Posizione (ASCII) della prima occorrenza di `sub` in `s`, oppure -1 |
| `substring(s, a, b)` | Sottostringa (ASCII) da `a` incluso a `b` escluso |
| `split(s, sep)` | Divide `s` sul separatore `sep` → lista di stringhe |
| `join(lista, sep)` | Unisce una lista di stringhe con `sep` → stringa |
| `replace(s, da, a)` | Sostituisce tutte le occorrenze di `da` con `a` in `s` |
| `starts_with(s, p)` / `ends_with(s, p)` | `true` se `s` inizia / finisce con `p` |
| `matches(s, pattern)` | `true` se la regex `pattern` trova una corrispondenza in `s` (crate `regex`) |
| `map(lista, f)` | Nuova lista con la funzione `f` applicata a ogni elemento |
| `filter(lista, p)` | Gli elementi della lista per cui la funzione `p` è vera |
| `reduce(lista, init, f)` | Accumula da `init` applicando `f(acc, elemento)` |
| `to_json(x)` | Serializza `x` (int, float, bool, string, record, lista o mappa) in una stringa JSON |
| `from_json(testo, tipo)` | Deserializza il JSON nel tipo: scalare, record, `[tipo]` (lista) o `{string: tipo}` (mappa) (crate `serde`) |
| `sha256(s)` | Hash SHA-256 di `s` in esadecimale (usa la crate Rust `sha2`) |
| `now()` | Timestamp Unix corrente in secondi (`int`) |
| `format_date(ts)` | Formatta il timestamp Unix `ts` come data UTC `YYYY-MM-DD HH:MM:SS` (crate `chrono`) |
| `read_file(percorso)` | Legge il file e ne restituisce il contenuto come stringa (vuota se non leggibile) |
| `write_file(percorso, testo)` | Scrive `testo` nel file; restituisce `true` se riuscito |
| `file_exists(percorso)` | `true` se il file esiste |
| `read_line()` | Legge una riga da stdin (senza il newline finale; `""` a fine input) |
| `read_all()` | Legge tutto lo stdin come stringa |
| `env(nome)` | Valore della variabile d'ambiente `nome` (`""` se assente) |
| `args()` | Lista degli argomenti da riga di comando (esclude il nome del programma) |
| `run(comando)` | Esegue `comando` via `sh -c` e restituisce il suo **stdout** come stringa (l'output è catturato) |
| `run_code(comando)` | Esegue `comando` via `sh -c` e restituisce il suo **codice d'uscita** (int) |
| `repeat(s, n)` / `reverse(x)` | Ripete la stringa `n` volte; inverte una stringa o (nuova copia) una lista |
| `trim_start(s)` / `trim_end(s)` | Toglie gli spazi solo all'inizio / solo alla fine |
| `last_index_of(s, parte)` | Posizione (in caratteri) dell'ultima occorrenza, `-1` se assente |
| `count(s, parte)` / `count(lista, x)` | Occorrenze (non sovrapposte) in una stringa, o elementi uguali in una lista |
| `pad_left(s, n, c)` / `pad_right(s, n, c)` | Allunga a `n` caratteri aggiungendo `c` a sinistra / a destra |
| `ord(c)` / `chr(n)` | Codice Unicode di un carattere e viceversa (vuota o codice non valido → errore) |
| `fixed(x, decimali)` | Numero scritto con decimali fissi, arrotondato (`fixed(3.14159, 2)` → `3.14`) |
| `to_int(s)` / `to_float(s)` | Conversioni **fallibili** (`int \| error`, `float \| error`): l'errore invece dello 0 silenzioso |
| `pop(lista)` / `insert(lista, i, x)` | Toglie e restituisce l'ultimo elemento (vuota → errore); inserisce in posizione `i` (0…`len`) |
| `index_of(lista, x)` | Posizione del primo elemento uguale a `x`, `-1` se assente (con una stringa: posizione della sottostringa) |
| `any(lista, f)` / `all(lista, f)` | Vero se almeno un elemento / tutti soddisfano `f` (lambda o funzione) |
| `min(lista)` / `max(lista)` | Minimo / massimo di una lista (vuota → errore) |
| `range(a, b, passo)` | Da `a` (incluso) a `b` (escluso) con passo, anche negativo (0 → errore) |
| `get(mappa, k, predefinito)` / `remove(mappa, k)` | Lettura senza errore se la chiave manca; rimozione della chiave |
| `union(a, b)` / `intersect(a, b)` / `difference(a, b)` | Operazioni fra insiemi (nuovo insieme) |
| `asin` / `acos` / `atan` / `atan2(y, x)` / `hypot(a, b)` | Trigonometria inversa (radianti) e ipotenusa |
| `trunc(x)` / `sign(x)` / `clamp(x, min, max)` | Parte intera verso zero; segno (-1, 0, 1); valore riportato nell'intervallo |
| `is_nan(x)` / `is_inf(x)` | Riconoscono `NaN` e infiniti |
| `random_int(a, b)` | Intero casuale fra `a` e `b` inclusi |
| `eprint(x)` | Come `print`, ma sullo standard error |
| `append_file(p, testo)` / `delete_file(p)` | Aggiunge in fondo a un file (creandolo); cancella un file |
| `make_dir(p)` / `delete_dir(p)` / `is_dir(p)` / `list_dir(p)` | Crea una cartella; la rimuove **solo se vuota** (niente cancellazione ricorsiva, per sicurezza); verifica; elenca i nomi in ordine |
| `exit(codice)` / `sleep(ms)` / `clock_ms()` | Termina con il codice dato; attende; millisecondi dall'avvio (per misurare le durate) |
| `assert(cond, messaggio)` | Se `cond` è falsa: `Errore: asserzione fallita: messaggio` |

In `map`/`filter`/`reduce` la funzione può essere il **nome di una funzione** definita con `fn` **oppure
una lambda inline** `|parametri| espressione`:

```
map(nums, |x| x * 2)            // lambda a un parametro
filter(nums, |n| n > 2)
reduce(nums, 0, |acc, x| acc + x)   // due parametri
map(parole, grida)             // o il nome di una funzione
```

Le lambda (v0) hanno un **corpo-espressione**.

**Valori funzione.** Una funzione o una lambda si può **passare a un parametro di tipo funzione**,
annotato come `fn(T1, ...) -> R`, e chiamare nel corpo:

```
fn raddoppia(n: int) -> int { return n * 2 }

fn applica(g: fn(int) -> int, x: int) -> int {
    return g(x)
}

applica(raddoppia, 5)      // 10  (nome di funzione)
applica(|y| y + 1, 5)      // 6   (lambda)
```

Una funzione può anche **restituire una funzione** (il tipo di ritorno è `fn(...)->...`), creando una
**closure** che cattura l'ambiente:

```
fn sommatore(n: int) -> fn(int) -> int {
    return |x| x + n            // la lambda cattura n
}

add5 = sommatore(5)
add5(10)                        // 15
```

In Rust il valore funzione è un `Rc<dyn Fn(...) -> ...>`. I valori funzione si **passano** come argomenti
a parametri `fn(...)->...`, si **chiamano**, si **restituiscono** (il risultato è memorizzabile e
ri-chiamabile) e si possono **assegnare a una variabile** annotandone il tipo funzione:

```
inc: fn(int) -> int = |x| x + 1
print(inc(5))            // 6
```

Nel compilatore nativo (e nel transpiler) la lambda in variabile richiede l'**annotazione di tipo**
`fn(...)->...` (serve al backend tipizzato); nell'interprete funziona anche senza. Esempi:
`examples/native_lambda.logyx`, `examples/native_funval.logyx`, `examples/native_closure.logyx`,
`examples/native_lambdavar.logyx`.

`to_json` serializza **int**, **float**, **bool**, **string**, **record** (anche annidati) e **liste**,
in formato compatto; le stringhe sono "escaped". I float finiti e interi escono con il decimale (`3.0`);
le liste possono contenere qualunque tipo supportato, record e liste annidate inclusi — il tipo
dell'elemento si deduce da una lista letterale o da una variabile a cui è stata assegnata una lista
letterale (`numeri = [1,2,3]; to_json(numeri)`). Anche le **mappe** sono serializzabili (v0: solo
chiavi `string`); le chiavi escono **ordinate** così l'output è deterministico
(`prezzi = {"pane":2,"latte":1}; to_json(prezzi)` → `{"latte":1,"pane":2}`). `from_json(testo, tipo)` fa
l'inverso: deserializza in uno scalare (`int`/`float`/`bool`/`string`), in un **record**, in una **lista**
con `[tipo]` o in una **mappa** con `{string: tipo}` (es. `from_json("[1,2,3]", [int])`,
`from_json(elenco, [Persona])`, `from_json(testo, {string: int})`), usando la crate `serde`.
Vedi `examples/native_json.logyx` e `examples/native_fromjson.logyx`.

Nota: nelle **stringhe letterali** i caratteri `{` e `}` avviano l'interpolazione; per inserirli alla
lettera (es. in un JSON scritto a mano) vanno escapati con `\{` e `\}`.

### Librerie esterne (crates Rust)

Alcuni builtin usano **librerie dell'ecosistema Rust** "sotto il cofano": `sha256` (crate `sha2`) e
`from_json` (crate `serde`). Quando un programma usa una dipendenza esterna, il comando `build` **passa
automaticamente da `rustc` a `cargo`** (build ibrido): crea al volo un piccolo progetto `cargo`, scarica e
compila le crate, ed esegue. Senza dipendenze resta `rustc` diretto (veloce). Vedi
`examples/native_crate.logyx`.

#### Importare una crate qualsiasi (`use rust` / `extern rust`)

Oltre ai builtin, puoi agganciare **qualunque crate** dichiarando la dipendenza e scrivendo una funzione
`extern rust` con un piccolo corpo Rust che usa la crate:

```
use rust "hex" = "0.4"

extern rust fn to_hex(s: string) -> string = "hex::encode(s.as_bytes())"

fn main() {
    print(to_hex("ciao"))        // 6369616f
}
```

- `use rust "<crate>" = "<versione>"` dichiara la dipendenza (finisce nel `Cargo.toml`).
- `extern rust fn nome(p: tipo, ...) -> tipo = "<espressione Rust>"` definisce una funzione il cui corpo
  è codice Rust (i parametri sono i tipi Logyx mappati: `string`→`String`, `int`→`i64`, …). Il corpo
  controlla le conversioni verso la crate (come un binding FFI): sei tu a scrivere il "glue".
- Le funzioni `extern` girano **solo con `build`** (il nativo), non nell'interprete. Vedi
  `examples/native_extern.logyx`.

#### Quali librerie si possono usare (panoramica per categoria)

Poiché Logyx **transpila verso Rust**, in prospettiva è utilizzabile **tutto l'ecosistema di
[crates.io](https://crates.io)**. L'elenco qui sotto è **orientativo** e cresce man mano che i binding
si arricchiscono: oggi `extern rust` gestisce bene firme con tipi semplici (`int`/`float`/`bool`/`string`);
le librerie che lavorano con oggetti complessi (GUI, connessioni a database, handle grafici) diventeranno
comode quando il linguaggio esporrà tipi opachi/handle. Alcune categorie (file via `std`, matematica,
hashing, HTTP semplice) sono già alla portata.

| Categoria | Crate tipiche |
| --- | --- |
| **File e filesystem** | `std::fs` (nella libreria standard), `walkdir`, `glob` |
| **Matematica / numerico** | `num`, `nalgebra` (algebra lineare), `rand` (numeri casuali), `statrs` |
| **Data e tempo** | `chrono` (già usata da `format_date`), `time` |
| **Serializzazione / dati** | `serde` + `serde_json` (già usate da `from_json`), `toml`, `csv` |
| **Testo / regex** | `regex`, `unicode-segmentation` |
| **Crittografia / hash** | `sha2` (già usata da `sha256`), `blake3`, `argon2`, `hmac` |
| **Rete / HTTP** | `reqwest` o `ureq` (client), `tiny_http` (server, già usata da `serve`), `axum` |
| **Database** | `rusqlite` (SQLite), `postgres` (PostgreSQL), `mysql`, `redis`, `sled` (key-value) |
| **Grafica / immagini** | `image`, `plotters` (grafici), `tiny-skia`, `raqote` |
| **Finestre / GUI** | `egui`/`eframe`, `iced`, `gtk4`, `fltk`, `winit` (gestione finestre), `minifb` |
| **Audio** | `rodio`, `cpal` |
| **CLI / terminale** | `clap`, `crossterm`, `ratatui` |
| **Compressione / archivi** | `flate2`, `zip`, `tar` |

> Nota: l'obiettivo del **compilatore finale** è rendere queste librerie comode da usare da Logyx (con
> binding pronti per le più comuni). Fino ad allora si agganciano caso per caso con `use rust` /
> `extern rust` come mostrato sopra.

#### Compilare a WebAssembly (web → WASM)

Primo passo verso la visione "un sorgente, server + client": il comando `build-wasm` compila le funzioni
con firma fatta di `int`/`float`/`bool`/`string` a **WebAssembly** e genera una pagina HTML interattiva
che le invoca dal browser.

```
logyxc build-wasm examples/native_wasm.logyx     # funzioni numeriche
logyxc build-wasm examples/native_webstr.logyx   # funzioni su stringhe
# → <file>.wasm + <file>.html
# servi la cartella (python3 -m http.server) e apri la pagina
```

Nella pagina ogni funzione esportata ha i suoi campi (numerici o di testo) e un pulsante "esegui": è
Logyx che gira nel browser come WASM.

- **Fase 0 — numeri** (`int`/`float`/`bool`): esportati come funzioni "C", chiamati da JS con `Number`.
- **Fase 1 — stringhe**: le stringhe attraversano il confine JS↔WASM tramite la **memoria lineare** del
  modulo (il modulo esporta `__logyx_alloc`/`__logyx_free`; i parametri stringa arrivano come coppia
  `ptr, len`, i ritorni stringa come puntatore a un blocco con prefisso di lunghezza). Niente
  `wasm-bindgen`: solo il target `wasm32-unknown-unknown`. L'interattività (eventi) vive nel collante JS
  generato.
- **Fase 2 — DOM dal codice Logyx**: tre builtin disponibili **solo in `build-wasm`** manipolano il DOM
  dal WASM, chiamando funzioni **importate** dal lato JS (modulo `env`), sempre via memoria lineare:

  | Funzione | Effetto |
  | --- | --- |
  | `dom_get(selettore)` → string | Legge `.value` (o `.textContent`) dell'elemento |
  | `dom_set(selettore, testo)` | Scrive il testo dell'elemento |
  | `dom_log(testo)` | `console.log` |

  Gli handler sono normali funzioni Logyx (anche **senza valore di ritorno**); la pagina generata le
  espone con un pulsante "esegui" e include una piccola **sandbox DOM** (`#in`, `#out`) come bersaglio.
  Chiamarli in `build`/interprete dà un errore chiaro (sono solo-WASM). Esempio `examples/native_wasmdom.logyx`.

```
fn saluta() {                 // handler void
    nome = dom_get("#in")
    dom_set("#out", "Ciao " + upper(nome) + "!")
    dom_log("fatto dentro il WASM")
}
```

Vedi `design/web-wasm.md`, `design/web-wasm-fase1.md` e gli esempi `native_wasm`/`native_webstr`/`native_wasmdom`.

#### Pagine server-side: `route` e `render` (web → server, Fase 2a)

Il lato **server** del web: una `route` definisce il gestore di un percorso; al suo interno si calcolano
valori (codice che gira sul server, compilato a nativo) e si rende un template HTML con `render`. Nel
template, `{espressione}` interpola un valore, **con HTML-escaping automatico** (`& < > "`).

```
fn saluto(nome) { return "Ciao, " + nome + "!" }

route "/" {
    titolo = saluto("mondo")
    render <html>
      <body><h1>{titolo}</h1></body>
    </html>
}
```

Il comando `logyxc render <file> <percorso>` compila il file a un binario server nativo e stampa l'HTML
reso per quel percorso (stesso output del prototipo `python main.py render`). Un file con `route` non
deve definire `fn main` (il main è il server). Esempio: `examples/web_demo.logyx`.

Per servire le route via HTTP (Fase 2b, crate `tiny_http`):

```
logyxc serve <file> [porta]       # compila e avvia il server (default porta 8080)
logyxc build-server <file>        # compila soltanto, stampa il path del binario
```

Il server risponde a ogni percorso con il corpo della route corrispondente, o `404` se la route non
esiste. Il binario accetta la porta come argomento.

**Route "API" con `respond`.** Oltre a `render` (HTML), una route può rispondere con una **stringa**
tramite `respond <espressione>`: il corpo è la stringa data e il `Content-Type` è
`application/json; charset=utf-8` (comodo per le API consumate via `fetch`, vedi §11).

```
route "/api/saluto" {
    respond to_json(Saluto("ciao dal server", 2026))   // {"messaggio":"...","anno":2026}
}
```

Nel template si usano anche i **costrutti di controllo** `{for <var> in <lista o range> { … }}` e
`{if <cond> { … } else { … }}` (anche `else if`); il corpo è a sua volta un template (interpolazioni
annidate incluse). Esempio: `examples/web_loop.logyx`.

Le **isole client** `@start-client … @end-client` dentro il template sono supportate: il loro corpo si
compila a **JavaScript** (eventi, stato, aggiornamento del DOM — `on "click" of "#btn" { … }`,
`set text of "#out" to …`) e viene iniettato come `<script>` nella pagina resa. Esempio:
`examples/hello_web.logyx`. L'output coincide con quello del prototipo (`python3 main.py render`).

## 10. Web lato server ✅

- `route "/percorso" { ... }` definisce un endpoint; il corpo gira sul server.
- `render <html>...</html>` produce HTML con:
  - **interpolazione** `{espressione}` e **escaping automatico** dei valori;
  - **blocchi di controllo**: `{ for x in xs { ... } }` e `{ if cond { ... } else { ... } }`.

```
route "/todo" {
    voci = ["pane", "latte"]
    render <html><body>
      <ul>{ for v in voci { <li>{v}</li> } }</ul>
    </body></html>
}
```

Nota: i tag void vanno auto-chiusi (`<br/>`). 🟡

## 11. Isole client (→ JavaScript) ✅

Il codice fra `@start-client` e `@end-client` è compilato a JavaScript ed emesso in uno `<script>`.

DSL client v0:

| Costrutto | Effetto |
| --- | --- |
| `nome = <espr>` | stato / assegnazione |
| `on "<evento>" of "<sel>" { ... }` | gestore di evento (`addEventListener`) |
| `set text of "<sel>" to <espr>` | aggiorna `textContent` |
| `set html of "<sel>" to <espr>` | aggiorna `innerHTML` |
| `fetch <url> [method <e>] [body <e>] [as <var>] { ... } [else { ... }]` | chiamata HTTP al server |
| `if` / `for` / `while` | controllo di flusso (tradotto in JS) |

Un piccolo runtime rende disponibili anche nel client `range`, `len`, `str`, `print`.

**`fetch` — chiamare il server dall'isola.** Compila a `fetch(...)` del browser: fa la richiesta HTTP,
e al completamento esegue il blocco con la **risposta (testo)** legata a `<var>` (`as <var>`, opzionale).
Di default è una GET; `method "POST"`/`body <espr>` per inviare dati; `else { ... }` gestisce l'errore
di rete. Chiude il ciclo **un sorgente, server + client**: l'isola chiama una `route` (tipicamente una
route `respond`, §10) e aggiorna il DOM con il risultato.

```
on "click" of "#carica" {
    fetch "/api/saluto" as risposta {
        set text of "#out" to risposta
    } else {
        set text of "#out" to "errore di rete"
    }
}
```

Esempio completo (pagina + route API): `examples/web_fetch.logyx`. Il DOM si può manipolare anche dal
**WASM** (builtin `dom_*`, vedi "Compilare a WebAssembly"); compilare le isole stesse a WASM (anziché a
JavaScript) resta previsto. ⏳

## 11b. Messaggi d'errore del compilatore ✅

Il compilatore controlla il programma prima di generare il codice e risponde con messaggi di Logyx,
con la **riga** e la **funzione** in cui si trova il problema — mai con gli errori di Rust:

```
Errore: riga 4, in 'main': il parametro 'a' di 'f' è int, ma riceve un string
Errore: riga 2, in 'main': variabile non definita: 'y' (va assegnata prima di usarla, …)
Errore: riga 5, in 'main': il record 'P' non ha il campo 'y' (campi: x)
Errore: in 'f': la funzione restituisce int, ma può arrivare alla fine senza 'return' (…)
Errore: riga 6, in 'main': 'f' può fallire: gestisci l'errore con 'match …' oppure propagalo con '?'
```

Si controllano: variabili e funzioni non definite; numero e tipo degli argomenti; campi di record e
varianti di enum inesistenti; condizioni che non sono `bool`; operazioni fra tipi incompatibili
(`true + 1`, `"a" < 3`); `not`, `-`, `~` sul tipo sbagliato; liste e mappe con valori di tipi diversi;
`len`/`upper`/… su valori del tipo sbagliato; `for` su un numero; una variabile che cambia tipo;
ritorni del tipo sbagliato o mancanti; funzioni fallibili usate senza `match` o `?`.

Se nonostante i controlli il codice generato non compilasse, Logyx lo segnala come **errore interno**
(un difetto del compilatore, non del programma) e mette i dettagli tecnici in `<programma>.rustc.log`;
con `LOGYX_RUSTC=1` si vedono anche a schermo. La batteria `tests/errori.sh` verifica 25 errori tipici.

## 12. Compilazione nativa (transpiler Rust) 🟡

`build` traduce un **sottoinsieme tipizzato** in Rust, che `rustc` compila a eseguibile nativo.

- Supporta: funzioni con tipi (`int`/`float`/`bool`/`string`) ed **inferenza**, aritmetica, confronti,
  logica, concatenazione di stringhe con `+`, `if`/`else`, `while`, `for` (anche con indice), `break`/
  `continue`, `match`, `return`, ricorsione; **record**, **enum** (con payload), **tuple** e destructuring;
  **lambda/closure** e valori funzione; **errori** come `Result`; **parametri con default** e **varargs**;
  tutta la **libreria builtin** (numeri, stringhe+regex, liste+`slice`, mappe, JSON, date, I/O file,
  stdin/ambiente, processi esterni); **database SQLite**; **web** (`route`/`render`/`respond`, server HTTP,
  isole client→JS) e **WebAssembly** (`build-wasm`, DOM via `dom_*`). Gli interi sono `i64`; `/` è
  divisione intera.
- **Tipi di ritorno e dei parametri possono essere omessi**: vengono dedotti dall'uso —
  aritmetica → `int`/`float`, concatenazione con `+` → `string`, `not`/`and`/`or` o uso come condizione
  → `bool`, confronti e chiamate propagano il tipo dell'altro lato. L'annotazione resta possibile e serve
  solo quando l'uso non basta (es. un parametro che compare unicamente in un'interpolazione).
- **Liste** (di `int`/`float`/`bool` **o `string`**): letterale `[...]` → `Vec<T>`, indicizzazione
  `xs[i]`, `len(xs)`, e `for x in xs`. Vedi `examples/native_list.logyx` e `examples/native_strlist.logyx`.
- **Mappe**: letterale `{k: v}` → `HashMap<K, V>`, accesso `m[k]`, `len(m)`, `has(m, k)`, `keys`/`values`,
  `for k in m` (chiavi ordinate). Chiavi e valori scalari **o stringhe**. Vedi `examples/native_map.logyx`.
- **Liste e mappe come parametro e tipo di ritorno** di funzione: `fn somma(xs: [int]) -> int`,
  `fn chiavi(m: {string: int}) -> [string]`. Vedi `examples/native_collparams.logyx`.
- **Variabili e costanti globali** a primo livello: supportate (vedi §4). v0: non ancora globali di tipo
  collezione/tupla.
- Lista/mappa **vuota**: nel backend tipizzato va annotata (`xs: [int] = []`), altrimenti il tipo non è
  deducibile; codice dinamico senza tipi non è supportato. In quei casi dà un errore chiaro.
- Le stringhe si misurano e si indicizzano in **caratteri** (`len`, `s[i]`, `substring`, `index_of`),
  non in byte UTF-8: accenti e simboli danno lo stesso risultato in tutti i backend.

```
fn fib(n) {                       // nessuna annotazione
    if n < 2 { return n }
    return fib(n - 1) + fib(n - 2)
}
```
→ genera `fn fib(n: i64) -> i64 { ... }` in Rust: `n` è dedotto `int` dall'uso (`n < 2`, `n - 1`),
il ritorno `int` dal corpo. Vedi `examples/native_infer.logyx`.

## 13. Database (SQLite) ✅

Accesso a un database **SQLite** con tre builtin. Nativo via la crate `rusqlite` (opzione `bundled`:
compila SQLite da sorgente, nessuna dipendenza di sistema); nell'interprete via il modulo `sqlite3`.

| Funzione | Descrizione |
| --- | --- |
| `db_open(percorso)` | Apre (o crea) il database e ne restituisce la connessione. Usa `":memory:"` per un DB in memoria |
| `db_exec(db, sql)` | Esegue un comando (CREATE/INSERT/UPDATE/DELETE) e restituisce il numero di righe modificate (`int`) |
| `db_query(db, sql, [Record])` | Esegue una SELECT e restituisce una **lista di record**: le colonne vanno nei campi del record **per posizione** (come `from_json`) |

```
record Persona { nome: string, eta: int }

fn main() {
    db = db_open(":memory:")
    db_exec(db, "CREATE TABLE persone (nome TEXT, eta INTEGER)")
    db_exec(db, "INSERT INTO persone VALUES ('Ada', 36), ('Bob', 29)")

    gente = db_query(db, "SELECT nome, eta FROM persone ORDER BY nome", [Persona])
    for p in gente { print(p.nome + " ha " + str(p.eta)) }
}
```

- I tipi dei campi del record guidano la lettura delle colonne (`string`→TEXT, `int`→INTEGER,
  `float`→REAL, `bool`→0/1). L'ordine delle colonne nella SELECT deve corrispondere ai campi del record.
- La connessione è un **handle opaco** (`DB`), clonabile: in Rust è `Rc<rusqlite::Connection>`.
- Esempio completo: `examples/native_db.logyx` (verificato nei tre backend da `tests/db_smoke.sh`).

## 14. Self-hosting: Logyx scritto in Logyx 🟡

L'obiettivo di lungo periodo è un compilatore di Logyx **scritto in Logyx**, senza dipendere né da Python
né da Rust. Si procede a fasi, ognuna verificata **a specchio** contro il compilatore attuale.

**Fase 1 — il lexer ✅** (`selfhost/lexer.logyx`, libreria): porting di `compiler/src/lexer.rs`.
`selfhost/tokens.logyx` stampa i token nello **stesso formato** di `logyxc tokens`.

**Fase 2 — il parser ✅** (`selfhost/parser.logyx`, libreria): porting di `compiler/src/parser.rs`, dai
token all'albero sintattico. `selfhost/parse.logyx` stampa l'albero nello **stesso formato** di
`logyxc parse`. L'albero è fatto di nodi generici (`Node`) che rispecchiano l'AST del compilatore; le
precedenze degli operatori usano un'unica funzione a tabella ("precedence climbing").

Entrambi girano con l'interprete e compilati a nativo da `logyxc` (Logyx che compila sé stesso):

```
python3 prototype/main.py selfhost/parse.logyx examples/native_fib.logyx   # interprete
cd selfhost && logyxc build parse.logyx && ./parse_bin ../examples/native_fib.logyx
./tests/selfhost_lexer.sh        # test a specchio dei token  (87/87)
./tests/selfhost_parser.sh       # test a specchio dell'albero (87/87)
```

I test confrontano l'output con il compilatore su ogni sorgente del progetto, compresi quelli del
self-hosting, nei due modi di esecuzione e con gli stessi messaggi d'errore. Scriverli ha fatto emergere
e correggere lacune reali: collezioni vuote tipizzate, stringhe misurate in caratteri, l'escape `\r`,
l'ambito delle variabili per blocco, il tipo della variabile del `for` e dell'indice di indice, il `?` a
fine riga scambiato per ternario, `return g()` fra funzioni fallibili, l'assegnazione `a = b` che
"muoveva" la sorgente nel nativo, i nomi di builtin (`e`, `len`…) usati come variabili locali
nell'interprete.

Prossime fasi: **inferenza dei tipi** → **backend**. Alla fine resteranno **due esecutori scritti in
Logyx**, come oggi lo sono in Python/Rust: il **compilatore** (binari nativi e WebAssembly, per la
produzione) e l'**interprete** (esecuzione immediata, script, REPL, riferimento per i test).

## 15. Cosa non c'è ancora ⏳

- Lista/mappa vuota **senza annotazione di tipo** nel backend tipizzato; globali di tipo collezione/tupla;
  accesso a tupla per posizione (`t.0`).
- Nucleo "da ogni linguaggio" **completo**: operatore ternario, `in` come operatore, esponente `**`,
  bitwise, tipo `set`, comprehension sono tutti implementati nei tre backend (vedi `ROADMAP.md`).
- Dict/set comprehension (oggi c'è la **list** comprehension); OOP classica, generici, concorrenza
  (scelte di design, vedi `ROADMAP.md`).
- Database oltre SQLite (PostgreSQL/MySQL); sessioni HTTP; eventi DOM dal WASM (oggi gli handler si
  invocano dai pulsanti della pagina generata); self-hosting completo (fatto il lexer, vedi §14).
