# Logyx — Grammatica v0

- **Autore:** Daniele Deplano (RedRider21) · **Licenza:** AGPL-3.0 · **Aggiornato:** 2026-12-04

Prima bozza della grammatica. Volutamente piccola: copre il minimo per scrivere il "ciao mondo"
multi-target e crescere per gradi. Le scelte qui sono coerenti con i principi in `DESIGN.md`.

## Scelte di base (v0)

| Aspetto | Decisione | Motivo |
| --- | --- | --- |
| Blocchi | Graffe `{ }` | Sintassi non posizionale, nessuna ambiguità tab/spazi |
| Fine istruzione | Nessun terminatore: le istruzioni si susseguono (a capo); `;` è un errore lessicale | Leggerezza; la struttura delimita le istruzioni |
| Commenti | `//` a riga singola, `/* ... */` a blocco | Familiari, coerenti con le graffe |
| Indentazione | Solo cosmetica | Non cambia il significato |
| Booleani / nulla | `true`, `false`, `nil` | — |
| Logici | `and`, `or`, `not` | Leggibili, stile Python |
| Stringhe | `"..."` con interpolazione `"Ciao {nome}"` | Comodo per il web |

## Elementi lessicali

```
Identificatore := lettera (lettera | cifra | "_")*
Intero         := cifre10 | "0" ("x"|"X") cifre16 | "0" ("b"|"B") cifre2 | "0" ("o"|"O") cifre8
                  // cifreN := cifra (("_")? cifra)*  — il separatore "_" solo fra due cifre (ASCII)
                  // valore massimo 9223372036854775807 (oltre: errore lessicale)
Float          := cifre10 "." cifre10 Esponente? | cifre10 Esponente
Esponente      := ("e"|"E") ("+"|"-")? cifre10      // es. 1e21, 2.5e-3, 6.02E+23
Stringa        := '"' ( carattere | "{" espressione "}" )* '"'     // con interpolazione
                | "'" carattere* "'"                           // letterale: escape solo \' e \\
Booleano       := "true" | "false"
Nullo          := "nil"
```

Parole chiave riservate (v0): `fn return if else while for in const import fail match break continue record enum use extern and or not true false nil route render`
più i marcatori di confine `@server @client @start-client @end-client`. Dentro `match` i rami sono
etichettati da `ok` ed `err` (parole contestuali), e `error` compare nei tipi fallibili `T | error`.

## Dichiarazioni e tipi

```
// variabile: dichiara e assegna; il tipo è opzionale (gradual typing)
x = 10
nome: string = "Ada"
const PI = 3.14159

// tipi base:  int  float  bool  string  nil
// collezioni: [T] lista        {K: V} mappa
numeri: [int] = [1, 2, 3]
utente: {string: string} = {"nome": "Ada"}
```

## Funzioni

```
fn saluta(nome: string) -> string {
    return "Ciao " + nome
}

// i tipi sono opzionali: questa è valida ed è dedotta dal compilatore
fn doppio(n) {
    return n * 2
}

// punto d'ingresso di un programma eseguibile
fn main() {
    print(saluta("mondo"))
}
```

## Controllo di flusso

```
if x > 0 {
    print("positivo")
} else if x == 0 {
    print("zero")
} else {
    print("negativo")
}

while x > 0 {
    x = x - 1
}

for n in numeri {
    print(n)
}
```

## Web: route, template e isole client

`route` definisce un indirizzo a cui risponde il **server**. `render` produce HTML con interpolazione
`{espressione}` e blocchi di controllo `{ for x in xs { <li>{x}</li> } }`.

Il codice dentro `@start-client ... @end-client` viene compilato a **JavaScript** e servito con la pagina.
Fuori da quei blocchi è tutto server. API client: `on "<evento>" of "<selettore>" { ... }`,
`set (text|html) of "<selettore>" to <espressione>` e `fetch <url> [...] [as <var>] { ... } [else { ... }]`.
(Nota: il DOM si manipola anche dal **WASM** di `build-wasm` con i builtin `dom_*`.)

```
route "/" {
    saluto = "Ciao, mondo!"          // SERVER (nativo)

    render <html>
      <body>
        <h1>{saluto}</h1>
        <button id="btn">Cliccami</button>
        <p id="out">—</p>

        @start-client                 // CLIENT (WASM)
          clic = 0
          on "click" of "#btn" {
              clic = clic + 1
              set text of "#out" to "Premuto {clic} volte"
          }
        @end-client
      </body>
    </html>
}
```

## Grammatica sintetica (EBNF, v0)

```
programma    := elemento*
elemento     := funzione | route | dichiarazione | import | record | enum | interfaccia | useRust | externRust
import       := "import" STRINGA           // percorso di un file .logyx
record       := "record" IDENT "{" campo ("," campo)* "}"
campo        := IDENT ":" tipo
enum         := "enum" IDENT "{" variante ("," variante)* "}"
variante     := IDENT ( "(" tipo ("," tipo)* ")" )?       // payload posizionale opzionale
useRust      := "use" "rust" STRINGA "=" STRINGA               // dipendenza crate
externRust   := "extern" "rust" "fn" IDENT "(" parametri ")" "->" tipo "=" STRINGA  // corpo Rust
// costruzione: Nome(v1, v2, ...) posizionale · accesso campo: espressione "." IDENT

funzione     := "fn" IDENT ("." IDENT)? "(" parametri? ")" ("->" tipo)? blocco
                // "fn Tipo.nome(…)" = METODO: self (il valore su cui si chiama) è implicito
interfaccia  := "interface" IDENT "{" (IDENT "(" parametri? ")" ("->" tipo)? ","?)* "}"
                // "interface" è contestuale; un record la soddisfa se ha tutti quei metodi
parametri    := parametro ("," parametro)*
parametro    := IDENT (":" tipo)? ("...")? ("=" espressione)?   // "..." = varargs (solo l'ultimo); default in coda

route        := "route" STRINGA ("(" IDENT ")")? blocco

dichiarazione:= ("const")? IDENT (":" tipo)? "=" espressione
assegnazione := bersaglio ("=" | "+=" | "-=" | "*=" | "/=" | "%=") espressione
bersaglio    := IDENT ( "[" espressione "]" | "." IDENT )*     // xs[i], p.x, gente[0].casa.citta

blocco       := "{" istruzione* "}"
istruzione   := dichiarazione | assegnazione | destructuring | if | while | for
              | "return" espressione? | "fail" espressione | match
              | "break" | "continue"
              | espressione | render | "respond" espressione | isolaClient
destructuring:= IDENT ("," IDENT)+ "=" espressione        // da una tupla: a, b = f()
// DSL dell'isola client (compilata a JavaScript):
//   on "<evento>" of "<sel>" { ... }      gestore di evento
//   set (text|html) of "<sel>" to <espr>  aggiorna il DOM
//   fetch <url> [method <e>] [body <e>] [as <var>] { ... } [else { ... }]   chiamata HTTP
isolaClient  := "@start-client" istruzione* "@end-client"

match        := matchValore | matchErrori | matchEnum
matchValore  := "match" espressione "{" (espressione blocco)* ("else" blocco)? "}"
matchErrori  := "match" espressione "{" "ok" IDENT blocco "err" IDENT blocco "}"
matchEnum    := "match" espressione "{" (variantePat blocco)* ("else" blocco)? "}"   // enum con payload
variantePat  := IDENT ( "(" IDENT ("," IDENT)* ")" )?       // Variante oppure Variante(bind, …)

if           := "if" espressione blocco ("else" "if" espressione blocco)* ("else" blocco)?
while        := "while" espressione blocco
for          := "for" IDENT ("," IDENT)? "in" espressione blocco   // "for indice, elemento in ..."

render       := "render" template
espressione  := condizionale
condizionale := orExpr ("?" orExpr ":" espressione)?    // ternario: cond ? a : b (destra-assoc)
                // livello confronto: include anche `item in collezione` (lista/mappa/stringa) -> bool
orExpr       := ... (aritmetici, confronto, logici, "**" esponente, bit a bit "& | ^ << >> ~", "in", postfisso "?", lambda)
                // letterali: lista [..] ; mappa {k: v} ; insieme {a, b, ..} (senza ':') ; {} = mappa vuota
                // list comprehension: "[" espressione "for" IDENT "in" espressione ("if" espressione)? "]" -> lista
                //   (il "for" dopo il primo elemento distingue la comprehension dalla lista letterale)
                // precedenza bit a bit come in C: ~ ; << >> ; & ; ^ ; | (sotto l'uguaglianza)
                // e? propaga l'errore (postfisso): è ternario solo se "?" è seguito da un valore
                //   che inizia SULLA STESSA RIGA (gli a-capo non sono token)
                // Nota: niente ";" — gli statement sono delimitati dalla struttura (a-capo liberi)
lambda       := "|" (IDENT ("," IDENT)*)? "|" espressione    // passabile, ritornabile, assegnabile a variabile (con tipo fn(...)->...)
tipo         := tipoBase ("|" "error")?          // "T | error" = fallibile (Result in Rust)
tipoBase     := "int" | "float" | "bool" | "string" | "nil"
              | "[" tipoBase "]" | "{" tipoBase ":" tipoBase "}"
              | "(" tipoBase ("," tipoBase)+ ")"           // tipo tupla (T1, T2, …)
              | "fn" "(" (tipoBase ("," tipoBase)*)? ")" "->" tipoBase   // tipo funzione (valore funzione)
```

Le parti marcate `...` (precedenze degli operatori, template dettagliato) saranno formalizzate quando
scriveremo il parser del prototipo.
