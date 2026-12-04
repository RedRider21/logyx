# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Transpiler v0: da un sottoinsieme tipizzato di Logyx a codice Rust.

Supporta: funzioni con tipi espliciti (int/float/bool/string), aritmetica,
confronti e logica, if/else, while, for su range(n), return, print, ricorsione.
Non supporta ancora liste/mappe, route/render o codice dinamico: in quei casi
solleva un errore chiaro. Serve a dimostrare il percorso di compilazione nativa.
"""

import dataclasses

from . import nodes as N
from .errors import LogyxError

_TYPES = {"int": "i64", "float": "f64", "bool": "bool", "string": "String"}

# Tipi attesi dagli argomenti dei builtin aggiunti con l'audit di completezza (per
# dedurre i tipi dei parametri), come extra_params nel compilatore.
_EXTRA_PARAMS = {
    "repeat": ("string", "int"),
    **{n: ("string",) for n in ("trim_start", "trim_end", "ord", "to_int", "to_float",
                                "delete_file", "delete_dir", "make_dir", "is_dir", "list_dir")},
    "last_index_of": ("string", "string"), "append_file": ("string", "string"),
    "pad_left": ("string", "int", "string"), "pad_right": ("string", "int", "string"),
    "chr": ("int",), "sleep": ("int",), "exit": ("int",),
    "fixed": ("num", "int"),
    **{n: ("num",) for n in ("asin", "acos", "atan", "trunc", "is_nan", "is_inf")},
    "atan2": ("num", "num"), "hypot": ("num", "num"),
    "random_int": ("int", "int"),
    "assert": ("bool", "string"),
}

_MISSING = object()


_PARAM_RIASSEGNATO = (
    "non si può riassegnare il parametro '{name}': è la collezione passata dal chiamante "
    "(le funzioni lavorano sulla stessa collezione); usa una variabile nuova")


def _is_collection(t):
    """Un tipo collezione (lista, mappa, insieme): passa alle funzioni per riferimento."""
    return isinstance(t, str) and (_list_inner(t) is not None or _map_inner(t) is not None
                                   or t.startswith("set<"))


def _index_assigned(stmts, name):
    """C'è un'assegnazione a un elemento di `name` (`name[i] = v`) nelle istruzioni?"""
    for s in stmts:
        t = type(s).__name__
        if t == "Assign" and isinstance(s.target, N.Index) and isinstance(s.target.target, N.Identifier) \
                and s.target.target.name == name:
            return True
        for campo in ("then_block", "else_block", "body", "ok_block", "err_block"):
            blocco = getattr(s, campo, None)
            if isinstance(blocco, list) and _index_assigned(blocco, name):
                return True
        if t in ("MatchValue", "MatchEnum"):
            for caso in s.cases:
                if _index_assigned(caso[-1], name):
                    return True
    return False


def _unify_local(types, name, t):
    """Tipo di un locale: se riceve sia interi sia float diventa float (promozione)."""
    old = types.get(name)
    if old is None:
        types[name] = t
    elif {old, t} == {"int", "float"}:
        types[name] = "float"


def _find_calls(node, fname, out):
    """Raccoglie in `out` gli argomenti di ogni chiamata a `fname` sotto `node`; con
    `fname` vuoto raccoglie le coppie (nome, argomenti) di tutte le chiamate nominate."""
    if isinstance(node, (list, tuple)):
        for x in node:
            _find_calls(x, fname, out)
        return
    if not dataclasses.is_dataclass(node) or isinstance(node, N.FunctionDef):
        return
    if isinstance(node, N.Call) and isinstance(node.callee, N.Identifier):
        if fname == "":
            out.append((node.callee.name, node.args))
        elif node.callee.name == fname:
            out.append(node.args)
    for f in dataclasses.fields(node):
        _find_calls(getattr(node, f.name), fname, out)  # sentinella: assenza di una chiave (per salvataggio/ripristino tipi)


def _list_inner(t):
    """Se t è un tipo lista '[T]' ritorna 'T', altrimenti None."""
    if isinstance(t, str) and t.startswith("[") and t.endswith("]"):
        return t[1:-1]
    return None

def _map_inner(t):
    """Se t è un tipo mappa '{K: V}' ritorna (K, V) sul primo ':', altrimenti None."""
    if isinstance(t, str) and t.startswith("{") and t.endswith("}"):
        inner = t[1:-1]
        ci = inner.find(":")
        if ci >= 0:
            return inner[:ci].strip(), inner[ci + 1:].strip()
    return None

def _tuple_parts(t):
    """Se t è un tipo tupla '(T1,T2,…)' (≥2) ritorna la lista dei tipi (split sui ',' esterni)."""
    if not (isinstance(t, str) and t.startswith("(") and t.endswith(")")):
        return None
    inner = t[1:-1]
    parts, depth, start = [], 0, 0
    for i, c in enumerate(inner):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(inner[start:i].strip())
            start = i + 1
    parts.append(inner[start:].strip())
    return parts if len(parts) >= 2 else None

def _parse_fn_type(t):
    """Da 'fn(T1,T2)->R' ritorna (['T1','T2'], 'R'); None se non è un tipo funzione."""
    if not isinstance(t, str) or not t.startswith("fn("):
        return None
    rest = t[3:]
    close = rest.find(")->")
    if close < 0:
        return None
    params_str = rest[:close]
    ret = rest[close + 3:]
    params = [s.strip() for s in params_str.split(",")] if params_str else []
    return params, ret

# Supporto di esecuzione comune ai tre backend (errori `Errore: <motivo>`, interi
# verificati, indici controllati). Stesso testo di RT_HELPER nel compilatore.
_RT_HELPER = r'''#[allow(dead_code)]
fn __lx_fail(msg: String) -> ! { panic!("__lx:{}", msg) }
#[allow(dead_code)]
fn __lx_msg(m: &str) -> String {
    if let Some(r) = m.strip_prefix("__lx:") { return r.to_string(); }
    if m.starts_with("attempt to divide by zero") { return "divisione per zero".to_string(); }
    if m.starts_with("attempt to calculate the remainder with a divisor of zero") { return "modulo per zero".to_string(); }
    if m.starts_with("attempt to shift") { return "scorrimento fuori dai limiti (0..63)".to_string(); }
    if m.starts_with("attempt to") && m.contains("overflow") { return "overflow intero".to_string(); }
    format!("errore interno: {}", m)
}
#[allow(dead_code)]
fn __lx_panic_msg(p: &(dyn std::any::Any + Send)) -> String {
    let raw = if let Some(s) = p.downcast_ref::<&str>() { s.to_string() }
        else if let Some(s) = p.downcast_ref::<String>() { s.clone() }
        else { "errore sconosciuto".to_string() };
    __lx_msg(&raw)
}
#[allow(dead_code)]
fn __lx_hook_exit() {
    let _ = __LX_T0.set(std::time::Instant::now());
    std::panic::set_hook(Box::new(|info| {
        eprintln!("Errore: {}", __lx_panic_msg(info.payload()));
        std::process::exit(1);
    }));
}
#[allow(dead_code)]
fn __lx_idx(i: i64, len: usize) -> usize {
    if i < 0 || (i as u64) >= len as u64 { __lx_fail(format!("indice fuori dai limiti: {} (lunghezza {})", i, len)) }
    i as usize
}
#[allow(dead_code)]
fn __lx_char(s: &str, i: i64) -> String {
    let n = s.chars().count();
    s.chars().nth(__lx_idx(i, n)).unwrap().to_string()
}
#[allow(dead_code)]
fn __lx_clamp(i: i64, len: usize) -> usize { if i < 0 { 0 } else if (i as u64) > len as u64 { len } else { i as usize } }
#[allow(dead_code)]
fn __lx_substr(s: &str, a: i64, b: i64) -> String {
    let n = s.chars().count();
    let (a, b) = (__lx_clamp(a, n), __lx_clamp(b, n));
    if a >= b { return String::new(); }
    s.chars().skip(a).take(b - a).collect()
}
#[allow(dead_code)]
fn __lx_slice<T: Clone>(v: &[T], a: i64, b: i64) -> Vec<T> {
    let (a, b) = (__lx_clamp(a, v.len()), __lx_clamp(b, v.len()));
    if a >= b { return Vec::new(); }
    v[a..b].to_vec()
}
#[allow(dead_code)]
fn __lx_pow(b: i64, e: i64) -> i64 {
    if e < 0 { __lx_fail("esponente negativo in una potenza intera (usa un float)".to_string()) }
    if e > u32::MAX as i64 { __lx_fail("overflow intero".to_string()) }
    match b.checked_pow(e as u32) { Some(r) => r, None => __lx_fail("overflow intero".to_string()) }
}
#[allow(dead_code)]
fn __lx_split(s: &str, sep: &str) -> Vec<String> {
    if sep.is_empty() { return s.chars().map(|c| c.to_string()).collect(); }
    s.split(sep).map(|x| x.to_string()).collect()
}
#[allow(dead_code)]
static __LX_T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
#[allow(dead_code)]
fn __lx_clock_ms() -> i64 { __LX_T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as i64 }
#[allow(dead_code)]
fn __lx_range(a: i64, b: i64, s: i64) -> Vec<i64> {
    if s == 0 { __lx_fail("range: il passo non può essere zero".to_string()) }
    let mut v = Vec::new();
    let mut i = a;
    if s > 0 { while i < b { v.push(i); i += s; } } else { while i > b { v.push(i); i += s; } }
    v
}
#[allow(dead_code)]
fn __lx_pad(s: &str, n: i64, c: &str, left: bool) -> String {
    let ch = c.chars().next().unwrap_or(' ');
    let len = s.chars().count() as i64;
    if n <= len { return s.to_string(); }
    let fill: String = std::iter::repeat(ch).take((n - len) as usize).collect();
    if left { format!("{}{}", fill, s) } else { format!("{}{}", s, fill) }
}
#[allow(dead_code)]
fn __lx_last_index_of(s: &str, sub: &str) -> i64 {
    match s.rfind(sub) { Some(i) => s[..i].chars().count() as i64, None => -1 }
}
#[allow(dead_code)]
fn __lx_ord(s: &str) -> i64 {
    match s.chars().next() { Some(c) => c as i64, None => __lx_fail("ord: stringa vuota".to_string()) }
}
#[allow(dead_code)]
fn __lx_chr(n: i64) -> String {
    if n < 0 || n > 0x10FFFF { __lx_fail(format!("chr: codice non valido: {}", n)) }
    match char::from_u32(n as u32) { Some(c) => c.to_string(), None => __lx_fail(format!("chr: codice non valido: {}", n)) }
}
#[allow(dead_code)]
fn __lx_fixed(x: f64, n: i64) -> String {
    if !x.is_finite() { return format!("{}", x); }
    format!("{:.*}", if n < 0 { 0 } else { n as usize }, x)
}
#[allow(dead_code)]
fn __lx_to_int(s: &str) -> Result<i64, String> {
    s.trim().parse::<i64>().map_err(|_| format!("non è un numero intero valido: \"{}\"", s))
}
#[allow(dead_code)]
fn __lx_to_float(s: &str) -> Result<f64, String> {
    s.trim().parse::<f64>().map_err(|_| format!("non è un numero valido: \"{}\"", s))
}
#[allow(dead_code)]
fn __lx_pop<T>(v: &mut Vec<T>) -> T {
    match v.pop() { Some(x) => x, None => __lx_fail("pop: lista vuota".to_string()) }
}
#[allow(dead_code)]
fn __lx_insert<T>(v: &mut Vec<T>, i: i64, x: T) {
    if i < 0 || (i as u64) > v.len() as u64 { __lx_fail(format!("indice fuori dai limiti: {} (lunghezza {})", i, v.len())) }
    v.insert(i as usize, x);
}
#[allow(dead_code)]
fn __lx_index_of<T: PartialEq>(v: &[T], x: &T) -> i64 { v.iter().position(|e| e == x).map(|i| i as i64).unwrap_or(-1) }
#[allow(dead_code)]
fn __lx_count<T: PartialEq>(v: &[T], x: &T) -> i64 { v.iter().filter(|e| *e == x).count() as i64 }
#[allow(dead_code)]
fn __lx_min_of<T: PartialOrd + Clone>(v: &[T]) -> T {
    if v.is_empty() { __lx_fail("min: lista vuota".to_string()) }
    let mut m = v[0].clone();
    for e in v { if *e < m { m = e.clone(); } }
    m
}
#[allow(dead_code)]
fn __lx_max_of<T: PartialOrd + Clone>(v: &[T]) -> T {
    if v.is_empty() { __lx_fail("max: lista vuota".to_string()) }
    let mut m = v[0].clone();
    for e in v { if *e > m { m = e.clone(); } }
    m
}
#[allow(dead_code)]
fn __lx_clampv<T: PartialOrd>(x: T, lo: T, hi: T) -> T {
    if lo > hi { __lx_fail("clamp: il minimo è maggiore del massimo".to_string()) }
    if x < lo { lo } else if x > hi { hi } else { x }
}
#[allow(dead_code)]
fn __lx_signf(x: f64) -> f64 { if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { x } }
#[allow(dead_code)]
fn __lx_append_file(p: &str, s: &str) -> bool {
    use std::io::Write;
    match std::fs::OpenOptions::new().append(true).create(true).open(p) {
        Ok(mut f) => f.write_all(s.as_bytes()).is_ok(),
        Err(_) => false,
    }
}
#[allow(dead_code)]
fn __lx_list_dir(p: &str) -> Vec<String> {
    let mut v: Vec<String> = match std::fs::read_dir(p) {
        Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}'''

# Rappresentazione testuale comune (print, str, interpolazione): identica nei tre
# backend. Stesso testo di SHOW_HELPER nel compilatore.
_SHOW_HELPER = r'''trait LxShow { fn lx(&self) -> String; }
impl LxShow for i64 { fn lx(&self) -> String { self.to_string() } }
impl LxShow for f64 { fn lx(&self) -> String { format!("{}", self) } }
impl LxShow for bool { fn lx(&self) -> String { self.to_string() } }
impl LxShow for String { fn lx(&self) -> String { self.clone() } }
impl LxShow for str { fn lx(&self) -> String { self.to_string() } }
impl<T: LxShow + ?Sized> LxShow for &T { fn lx(&self) -> String { (**self).lx() } }
impl<T: LxShow> LxShow for Vec<T> {
    fn lx(&self) -> String { format!("[{}]", self.iter().map(|x| x.lx()).collect::<Vec<_>>().join(", ")) }
}
impl<T: LxShow> LxShow for std::collections::BTreeSet<T> {
    fn lx(&self) -> String { format!("{{{}}}", self.iter().map(|x| x.lx()).collect::<Vec<_>>().join(", ")) }
}
impl<K: LxShow + Ord + std::hash::Hash, V: LxShow> LxShow for std::collections::HashMap<K, V> {
    fn lx(&self) -> String {
        let mut ks: Vec<&K> = self.keys().collect();
        ks.sort();
        format!("{{{}}}", ks.iter().map(|k| format!("{}: {}", k.lx(), self[*k].lx())).collect::<Vec<_>>().join(", "))
    }
}
impl<A: LxShow, B: LxShow> LxShow for (A, B) {
    fn lx(&self) -> String { format!("({}, {})", self.0.lx(), self.1.lx()) }
}
impl<A: LxShow, B: LxShow, C: LxShow> LxShow for (A, B, C) {
    fn lx(&self) -> String { format!("({}, {}, {})", self.0.lx(), self.1.lx(), self.2.lx()) }
}
impl<A: LxShow, B: LxShow, C: LxShow, D: LxShow> LxShow for (A, B, C, D) {
    fn lx(&self) -> String { format!("({}, {}, {}, {})", self.0.lx(), self.1.lx(), self.2.lx(), self.3.lx()) }
}'''

_JSON_HELPER = r'''fn __json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn __json_float(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 {
        format!("{}.0", x)
    } else {
        format!("{}", x)
    }
}

fn __json_obj(mut entries: Vec<(String, String)>) -> String {
    entries.sort();
    let mut out = String::from("{");
    for (i, (k, v)) in entries.iter().enumerate() {
        if i > 0 { out.push(','); }
        out.push_str(&__json_str(k));
        out.push(':');
        out.push_str(v);
    }
    out.push('}');
    out
}'''


def _rust_str(s):
    """Letterale di stringa Rust valido (UTF-8 diretto, escape alla Rust).

    Nota: non si usa json.dumps perché produce escape \\uXXXX, che Rust rifiuta
    (vuole \\u{XXXX}); i caratteri non-ASCII vanno invece lasciati così come sono.
    """
    out = ['"']
    for ch in s:
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\r":
            out.append("\\r")
        elif ord(ch) < 0x20:
            out.append(f"\\u{{{ord(ch):x}}}")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


class RustTranspiler:
    def transpile(self, items):
        # Il transpiler Python è un'impalcatura CONGELATA (2026-12): le funzionalità nuove
        # (metodi, interfacce, campi modificabili…) esistono nell'interprete e in logyxc.
        for i in items:
            if isinstance(i, N.InterfaceDef) or (isinstance(i, N.FunctionDef) and "." in i.name):
                raise LogyxError(
                    "metodi e interfacce non sono supportati dal transpiler prototipo (congelato): "
                    "compila con 'logyxc build'")
        funcs = [i for i in items if isinstance(i, N.FunctionDef)]
        records = [i for i in items if isinstance(i, N.RecordDef)]
        enums = [i for i in items if isinstance(i, N.EnumDef)]
        externs = [i for i in items if isinstance(i, N.ExternFn)]
        uses = [i for i in items if isinstance(i, N.UseRust)]
        allowed = (N.FunctionDef, N.RecordDef, N.EnumDef, N.ExternFn, N.UseRust)
        # variabili e costanti globali a primo livello: (nome, is_const, valore)
        global_defs = []
        others = []
        for i in items:
            if isinstance(i, allowed):
                continue
            if isinstance(i, N.Decl):
                global_defs.append((i.name, i.is_const, i.value))
            elif isinstance(i, N.Assign) and isinstance(i.target, N.Identifier):
                global_defs.append((i.target.name, False, i.value))
            else:
                others.append(i)
        if others:
            raise LogyxError(
                "il transpiler Rust v0 supporta solo funzioni, record, use/extern rust e "
                "variabili/costanti globali (niente route/render o altro codice a primo livello)"
            )
        self.globals = {}  # nome -> (tipo Logyx, is_const)
        if not any(f.name == "main" for f in funcs):
            raise LogyxError("manca 'fn main()': serve un punto d'ingresso")
        self.records = {r.name: r.fields for r in records}
        self.enums = {e.name: e.variants for e in enums}
        self.param_types = {
            f.name: dict(zip(f.params, f.param_types or [None] * len(f.params))) for f in funcs
        }
        # ordine dei parametri e relativi valori di default (per riempire le chiamate)
        self.param_names = {f.name: list(f.params) for f in funcs}
        self.param_defaults = {
            f.name: list(f.param_defaults or [None] * len(f.params)) for f in funcs
        }
        # registro varargs: la funzione ha l'ultimo parametro varargs?
        self.variadic = {
            f.name: bool((f.param_variadic or [False] * len(f.params))[-1]) if f.params else False
            for f in funcs
        }
        for f in funcs:
            pt = self.param_types[f.name]
            vfl = f.param_variadic or [False] * len(f.params)
            for i, name in enumerate(f.params):
                # varargs: il parametro è una lista [E] dell'elemento annotato
                if vfl[i] and pt.get(name) is not None:
                    pt[name] = f"[{pt[name]}]"
            # se un parametro ha un default ma nessuna annotazione, deduci il tipo dal default
            for name, d in zip(f.params, self.param_defaults[f.name]):
                if pt.get(name) is None and d is not None:
                    dt = self._type_of(d, {})
                    if dt:
                        pt[name] = dt
        self.func_rets = {}
        self.fallible = {}
        for f in funcs:
            rt, fal = f.ret_type, False
            if rt and rt.endswith("|error"):
                rt, fal = rt[: -len("|error")], True
            if self._body_has_fail_or_try(f.body):
                fal = True
            self.func_rets[f.name] = rt or None
            self.fallible[f.name] = fal
        # funzioni extern: firma dichiarata (tipi noti, non fallibili)
        for ex in externs:
            self.param_types[ex.name] = dict(zip(ex.params, ex.param_types))
            self.func_rets[ex.name] = ex.ret_type
            self.fallible[ex.name] = False
        # tipi dei globali (in ordine: un globale può riferirne uno definito prima)
        for name, is_const, value in global_defs:
            if name in self.globals:
                raise LogyxError(f"globale '{name}' definito più volte")
            ty = self._type_of(value, {})
            if ty is None:
                raise LogyxError(
                    f"non riesco a dedurre il tipo del globale '{name}' (v0: usa un valore "
                    "scalare, stringa, record o enum; l'inizializzatore non può chiamare funzioni)"
                )
            if _list_inner(ty) or _map_inner(ty) or _tuple_parts(ty):
                raise LogyxError(
                    f"v0: il globale '{name}' è di tipo collezione/tupla, non ancora supportato "
                    "(usa scalari, stringhe, record o enum)"
                )
            self.globals[name] = (ty, is_const)
        self._tmp = 0
        self.uses_json = False
        self.uses_show = False  # usa LxShow (valori non scalari come testo)
        self.uses_serde = False
        self.deps = {}  # crate -> spec TOML (dopo '='), es. '"0.10"' o '{ version = "1", ... }'
        for u in uses:
            self.deps[u.crate] = f'"{u.version}"'
        self._infer(funcs)
        self._compute_param_modes(funcs)
        # globali: static thread_local (RefCell) + getter (clone) + setter (se non const)
        global_code = []
        for name, is_const, value in global_defs:
            ty, _ = self.globals[name]
            rty = self.ty(ty)
            self.cur_types = {}
            init = self.expr(value)
            global_code.append(
                f"thread_local! {{ static __G_{name}: std::cell::RefCell<{rty}> = "
                f"std::cell::RefCell::new({init}); }}\n"
                f"fn __get_{name}() -> {rty} {{ __G_{name}.with(|__c| __c.borrow().clone()) }}"
            )
            if not is_const:
                global_code.append(
                    f"fn __set_{name}(__v: {rty}) {{ __G_{name}.with(|__c| *__c.borrow_mut() = __v); }}"
                )
        extern_defs = []
        for ex in externs:
            params = ", ".join(f"{n}: {self.ty(t)}" for n, t in zip(ex.params, ex.param_types))
            extern_defs.append(f"fn {ex.name}({params}) -> {self.ty(ex.ret_type)} {{ {ex.body} }}")
        func_defs = [self.func(f) for f in funcs]  # può impostare uses_json / uses_serde / deps
        derive = "Clone, PartialEq, Serialize, Deserialize" if self.uses_serde else "Clone, PartialEq"
        struct_defs = []
        for name in sorted(self.records):
            fields = ", ".join(f"{fn}: {self.ty(ft)}" for fn, ft in self.records[name])
            struct_defs.append(f"#[derive({derive})]\nstruct {name} {{ {fields} }}")
        for name in sorted(self.enums):
            vs = []
            for vname, payload in self.enums[name]:
                if payload:
                    vs.append(f"{vname}({', '.join(self.ty(t) for t in payload)})")
                else:
                    vs.append(vname)
            struct_defs.append(f"#[derive(Clone, PartialEq)]\nenum {name} {{ {', '.join(vs)} }}")
        # gli errori "costanti" (es. 1 / 0 nel sorgente) restano errori di esecuzione
        pieces = ["#![allow(arithmetic_overflow, unconditional_panic)]"]
        if self.uses_serde:
            pieces.append("use serde::{Serialize, Deserialize};")
        pieces.append(_RT_HELPER)
        if self.uses_json:
            pieces.append(_JSON_HELPER)
        if self.uses_show:
            pieces.append(_SHOW_HELPER)
            # record → `Nome(campo: valore, …)`; enum → `Tipo.Variante`
            for name in sorted(self.records):
                fs = ", ".join(f'format!("{f}: {{}}", self.{f}.lx())' for f, _ in self.records[name])
                pieces.append(f'impl LxShow for {name} {{ fn lx(&self) -> String {{ '
                              f'format!("{name}({{}})", vec![{fs}].join(", ")) }} }}')
            for name in sorted(self.enums):
                arms = ", ".join(f'{name}::{v}{"(..)" if pl else ""} => "{name}.{v}".to_string()'
                                 for v, pl in self.enums[name])
                pieces.append(f"impl LxShow for {name} {{ fn lx(&self) -> String {{ match self {{ {arms} }} }} }}")
        pieces += struct_defs + global_code + extern_defs + func_defs
        return "\n\n".join(pieces) + "\n"

    # --- rilevazione di fallibilità (presenza di `fail` o `?`) ---

    def _body_has_fail_or_try(self, stmts):
        for s in stmts:
            t = type(s).__name__
            if t == "Fail":
                return True
            if t == "Return":
                if s.value is not None and self._expr_has_try(s.value):
                    return True
            elif t in ("Decl", "Assign", "Destructure"):
                if self._expr_has_try(s.value):
                    return True
            elif t == "ExprStmt":
                if self._expr_has_try(s.expr):
                    return True
            elif t == "If":
                if self._body_has_fail_or_try(s.then_block):
                    return True
                if s.else_block and self._body_has_fail_or_try(s.else_block):
                    return True
            elif t in ("While", "For"):
                if self._body_has_fail_or_try(s.body):
                    return True
            elif t == "Match":
                if self._expr_has_try(s.subject) or self._body_has_fail_or_try(s.ok_block) \
                        or self._body_has_fail_or_try(s.err_block):
                    return True
            elif t == "MatchValue":
                if self._expr_has_try(s.subject) \
                        or any(self._body_has_fail_or_try(blk) for _, blk in s.cases) \
                        or (s.else_block and self._body_has_fail_or_try(s.else_block)):
                    return True
            elif t == "MatchEnum":
                if self._expr_has_try(s.subject) \
                        or any(self._body_has_fail_or_try(blk) for _, _, blk in s.cases) \
                        or (s.else_block and self._body_has_fail_or_try(s.else_block)):
                    return True
        return False

    def _expr_has_try(self, e):
        t = type(e).__name__
        if t == "Try":
            return True
        if t in ("Binary", "Logical"):
            return self._expr_has_try(e.left) or self._expr_has_try(e.right)
        if t == "Unary":
            return self._expr_has_try(e.operand)
        if t == "Call":
            return any(self._expr_has_try(a) for a in e.args)
        if t == "Index":
            return self._expr_has_try(e.target) or self._expr_has_try(e.index)
        if t == "Field":
            return self._expr_has_try(e.target)
        if t == "StringLit":
            return any(self._expr_has_try(v) for k, v in e.parts if k != "lit")
        if t in ("ListLit", "TupleLit", "SetLit"):
            return any(self._expr_has_try(x) for x in e.elements)
        if t == "MapLit":
            return any(self._expr_has_try(k) or self._expr_has_try(v) for k, v in e.pairs)
        if t == "Ternary":
            return (self._expr_has_try(e.cond) or self._expr_has_try(e.then)
                    or self._expr_has_try(e.els))
        if t == "In":
            return self._expr_has_try(e.item) or self._expr_has_try(e.coll)
        if t == "Comprehension":
            return (self._expr_has_try(e.expr) or self._expr_has_try(e.iterable)
                    or (e.cond is not None and self._expr_has_try(e.cond)))
        return False

    def func(self, f):
        pt = self.param_types[f.name]
        missing = [n for n in f.params if pt.get(n) is None]
        if missing:
            raise LogyxError(
                f"non riesco a inferire il tipo del parametro '{missing[0]}' di '{f.name}'; "
                f"aggiungi l'annotazione '{missing[0]}: tipo'"
            )
        # collezioni per riferimento: `&mut` se la funzione le modifica, `&` se le legge
        modes = self.param_modes.get(f.name, [0] * len(f.params))
        self.ref_params = {n: m == 2 for n, m in zip(f.params, modes) if m}
        params = ", ".join(
            f"{n}: {('&mut ' if m == 2 else '&' if m == 1 else '')}{self.ty(pt[n])}"
            for n, m in zip(f.params, modes))
        ret = self.func_rets.get(f.name)
        if ret is None:
            raise LogyxError(
                f"non riesco a inferire il tipo di ritorno di '{f.name}'; "
                "aggiungi l'annotazione '-> tipo'"
            )
        self.cur_fallible = self.fallible.get(f.name, False)
        self.cur_ret = ret
        if self.cur_fallible:
            inner = "()" if ret == "__void__" else self.ty(ret)
            ret_str = f" -> Result<{inner}, String>"
        else:
            ret_str = "" if ret == "__void__" else f" -> {self.ty(ret)}"
        declared = set(f.params)
        self.kinds = {}  # nome -> "list" | "map" (categoria delle variabili locali)
        self.list_elem = {}  # nome lista -> tipo JSON dell'elemento (per to_json)
        self.map_val = {}  # nome mappa -> (tipo chiave, tipo valore) JSON (per to_json)
        self.cur_types = {n: t for n, t in pt.items() if t}  # tipi noti (param + locali)
        # tipi finali dei locali (int e float sulla stessa variabile → float)
        self.local_final = dict(self.cur_types)
        self._collect_local_types(f.body, self.local_final)
        # parametri di tipo collezione: registra il "kind" (list/map) e il tipo elemento
        for n in f.params:
            t = pt.get(n)
            inner = _list_inner(t)
            if inner is not None:
                self.kinds[n] = "list"
                self.list_elem[n] = inner
                continue
            kv = _map_inner(t)
            if kv is not None:
                self.kinds[n] = "map"
                self.map_val[n] = kv
        body = self.block(f.body, declared, 1)
        if f.name == "main":
            # errori di esecuzione: `Errore: <motivo>` e codice 1 (come l'interprete)
            body = "    __lx_hook_exit();\n" + body
        return f"fn {f.name}({params}){ret_str} {{\n{body}\n}}"

    @staticmethod
    def _value_kind(v):
        t = type(v).__name__
        if t == "ListLit":
            return "list"
        if t == "MapLit":
            return "map"
        if t == "SetLit":
            return "set"
        if t == "Comprehension":
            return "list"
        # builtin che restituiscono un insieme o una lista
        if t == "Call" and isinstance(v.callee, N.Identifier):
            if v.callee.name in ("union", "intersect", "difference"):
                return "set"
            if v.callee.name in ("range", "list_dir"):
                return "list"
        return None

    # --- inferenza (punto fisso su parametri e tipi di ritorno) ---

    def _infer(self, funcs):
        changed = True
        while changed:
            changed = False
            if self._infer_params_once(funcs):
                changed = True
            if self._infer_returns_once(funcs):
                changed = True

    def _infer_returns_once(self, funcs):
        changed = False
        for f in funcs:
            if self.func_rets[f.name] is not None:
                continue
            inferred = self._infer_func_ret(f)
            if inferred is not None:
                self.func_rets[f.name] = inferred
                changed = True
        return changed

    # --- inferenza dei tipi dei parametri dall'uso nel corpo ---

    def _infer_params_once(self, funcs):
        changed = False
        for f in funcs:
            pt = self.param_types[f.name]
            ev = {p: set() for p in f.params if pt.get(p) is None}
            if not ev:
                continue
            self._scan_stmts(f.body, pt, ev, f.name)
            for p, e in ev.items():
                t = self._resolve_ev(e)
                if t is not None:
                    pt[p] = t
                    changed = True
            # parametri ancora senza tipo: lo si ricava dagli argomenti delle chiamate
            # (se tutte le chiamate concordano), es. `fn eco(x) { return x }` + eco("ciao")
            for i, p in enumerate(f.params):
                if pt.get(p) is None:
                    t = self._call_site_type(funcs, f.name, i)
                    if t is not None:
                        pt[p] = t
                        changed = True
        return changed

    def _call_site_type(self, funcs, fname, i):
        """Tipo dell'i-esimo argomento in tutte le chiamate a `fname`; None se ignoto o
        se le chiamate non concordano."""
        visti = set()
        for g in funcs:
            types = {n: t for n, t in self.param_types[g.name].items() if t}
            self._collect_local_types(g.body, types)
            chiamate = []
            _find_calls(g.body, fname, chiamate)
            for args in chiamate:
                if i < len(args):
                    visti.add(self._type_of(args[i], types))
        visti.discard(None)
        return visti.pop() if len(visti) == 1 else None

    @staticmethod
    def _resolve_ev(e):
        # priorita': string > float > int/num > bool
        if "string" in e:
            return "string"
        if "float" in e:
            return "float"
        if "int" in e or "num" in e:
            return "int"
        if "bool" in e:
            return "bool"
        return None

    def _scan_stmts(self, stmts, pt, ev, fname):
        for s in stmts:
            self._scan_stmt(s, pt, ev, fname)

    def _scan_stmt(self, s, pt, ev, fname):
        t = type(s).__name__
        if t == "If":
            self._cond_bool(s.cond, ev)
            self._scan_expr(s.cond, pt, ev)
            self._scan_stmts(s.then_block, pt, ev, fname)
            if s.else_block:
                self._scan_stmts(s.else_block, pt, ev, fname)
        elif t == "While":
            self._cond_bool(s.cond, ev)
            self._scan_expr(s.cond, pt, ev)
            self._scan_stmts(s.body, pt, ev, fname)
        elif t == "For":
            self._scan_expr(s.iterable, pt, ev)
            self._scan_stmts(s.body, pt, ev, fname)
        elif t == "Return":
            if s.value is not None:
                rt = self.func_rets.get(fname)
                if isinstance(s.value, N.Identifier) and s.value.name in ev and rt in _TYPES:
                    ev[s.value.name].add(rt)
                self._scan_expr(s.value, pt, ev)
        elif t in ("Decl", "Assign"):
            self._scan_expr(s.value, pt, ev)
        elif t == "ExprStmt":
            self._scan_expr(s.expr, pt, ev)
        elif t == "Fail":
            self._scan_expr(s.value, pt, ev)
        elif t == "Match":
            self._scan_expr(s.subject, pt, ev)
            self._scan_stmts(s.ok_block, pt, ev, fname)
            self._scan_stmts(s.err_block, pt, ev, fname)
        elif t == "MatchValue":
            for pat, blk in s.cases:
                self._compare_ev(s.subject, pat, pt, ev)
                self._compare_ev(pat, s.subject, pt, ev)
                self._scan_expr(pat, pt, ev)
                self._scan_stmts(blk, pt, ev, fname)
            self._scan_expr(s.subject, pt, ev)
            if s.else_block:
                self._scan_stmts(s.else_block, pt, ev, fname)
        elif t == "MatchEnum":
            self._scan_expr(s.subject, pt, ev)
            for _, _, blk in s.cases:
                self._scan_stmts(blk, pt, ev, fname)
            if s.else_block:
                self._scan_stmts(s.else_block, pt, ev, fname)

    @staticmethod
    def _cond_bool(cond, ev):
        if isinstance(cond, N.Identifier) and cond.name in ev:
            ev[cond.name].add("bool")

    def _scan_expr(self, e, pt, ev):
        t = type(e).__name__
        if t == "Binary":
            self._binary_ev(e, pt, ev)
            self._scan_expr(e.left, pt, ev)
            self._scan_expr(e.right, pt, ev)
        elif t == "Logical":
            for side in (e.left, e.right):
                if isinstance(side, N.Identifier) and side.name in ev:
                    ev[side.name].add("bool")
            self._scan_expr(e.left, pt, ev)
            self._scan_expr(e.right, pt, ev)
        elif t == "Unary":
            if isinstance(e.operand, N.Identifier) and e.operand.name in ev:
                mark = {"not": "bool", "~": "int"}.get(e.op, "num")
                ev[e.operand.name].add(mark)
            self._scan_expr(e.operand, pt, ev)
        elif t == "Try":
            self._scan_expr(e.operand, pt, ev)
        elif t == "Ternary":
            if isinstance(e.cond, N.Identifier) and e.cond.name in ev:
                ev[e.cond.name].add("bool")
            self._scan_expr(e.cond, pt, ev)
            self._scan_expr(e.then, pt, ev)
            self._scan_expr(e.els, pt, ev)
        elif t == "In":
            self._scan_expr(e.item, pt, ev)
            self._scan_expr(e.coll, pt, ev)
        elif t == "Comprehension":
            # la variabile di ciclo è locale: niente inferenza su di essa
            self._scan_expr(e.iterable, pt, ev)
        elif t == "Call":
            self._call_ev(e, pt, ev)
            for a in e.args:
                self._scan_expr(a, pt, ev)
        elif t == "StringLit":
            for kind, val in e.parts:
                if kind != "lit":
                    self._scan_expr(val, pt, ev)
        elif t == "Index":
            if isinstance(e.index, N.Identifier) and e.index.name in ev:
                ev[e.index.name].add("int")
            self._scan_expr(e.target, pt, ev)
            self._scan_expr(e.index, pt, ev)
        elif t == "Field":
            self._scan_expr(e.target, pt, ev)

    def _binary_ev(self, e, pt, ev):
        op, L, R = e.op, e.left, e.right
        if op in ("==", "!=", "<", "<=", ">", ">="):
            self._compare_ev(L, R, pt, ev)
            self._compare_ev(R, L, pt, ev)
        elif op in ("&", "|", "^", "<<", ">>"):
            # operatori bit a bit: entrambi gli operandi sono interi
            for side in (L, R):
                if isinstance(side, N.Identifier) and side.name in ev:
                    ev[side.name].add("int")
        elif op in ("-", "*", "/", "%", "**"):
            self._arith_ev(L, R, pt, ev)
            self._arith_ev(R, L, pt, ev)
        elif op == "+":
            lt, rt = self._type_of(L, pt), self._type_of(R, pt)
            if "string" in (lt, rt) or self._stringish(L) or self._stringish(R):
                for side in (L, R):
                    if isinstance(side, N.Identifier) and side.name in ev:
                        ev[side.name].add("string")
            else:
                self._arith_ev(L, R, pt, ev)
                self._arith_ev(R, L, pt, ev)

    def _compare_ev(self, x, other, pt, ev):
        if isinstance(x, N.Identifier) and x.name in ev:
            ot = self._type_of(other, pt)
            ev[x.name].add(ot if ot in _TYPES else "num")

    def _arith_ev(self, x, other, pt, ev):
        if isinstance(x, N.Identifier) and x.name in ev:
            ot = self._type_of(other, pt)
            ev[x.name].add(ot if ot in ("int", "float") else "num")

    def _call_ev(self, e, pt, ev):
        if not isinstance(e.callee, N.Identifier):
            return
        name = e.callee.name
        tags = _EXTRA_PARAMS.get(name)
        if tags and not self._is_user_fn(name):
            for a, tg in zip(e.args, tags):
                if isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add(tg)
            return
        if name == "range":
            for a in e.args:
                if isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add("int")
            return
        if name in ("abs", "min", "max", "pow", "floor", "ceil", "sqrt", "round",
                    "sin", "cos", "tan", "log", "log10", "exp"):
            for a in e.args:
                if isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add("num")
            return
        if name in ("upper", "lower", "trim", "index_of", "split", "replace",
                    "starts_with", "ends_with"):
            for a in e.args:
                if isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add("string")
            return
        if name == "join":
            if len(e.args) == 2 and isinstance(e.args[1], N.Identifier) and e.args[1].name in ev:
                ev[e.args[1].name].add("string")
            return
        if name == "substring":
            if e.args and isinstance(e.args[0], N.Identifier) and e.args[0].name in ev:
                ev[e.args[0].name].add("string")
            for a in e.args[1:3]:
                if isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add("int")
            return
        if name == "remove":
            if len(e.args) == 2 and isinstance(e.args[1], N.Identifier) and e.args[1].name in ev:
                ev[e.args[1].name].add("int")
            return
        if name in self.param_types:
            pnames = list(self.param_types[name].keys())
            for i, a in enumerate(e.args):
                if i >= len(pnames):
                    break
                target_t = self.param_types[name][pnames[i]]
                if target_t in _TYPES and isinstance(a, N.Identifier) and a.name in ev:
                    ev[a.name].add(target_t)

    def _infer_func_ret(self, f):
        types = self._local_types(f, self.param_types[f.name])
        value_rets = [r for r in self._returns(f.body) if r.value is not None]
        if not value_rets:
            return "__void__"
        tipi = [self._type_of(r.value, types) for r in value_rets]
        tipi = [t for t in tipi if t is not None]
        if "float" in tipi and "int" in tipi:
            return "float"          # ritorni interi e float misti → float
        return tipi[0] if tipi else None

    def _local_types(self, f, ptypes):
        """Tipi dei parametri + tipi dedotti delle variabili locali (per l'inferenza)."""
        types = dict(ptypes)
        self._collect_local_types(f.body, types)
        return types

    def _collect_local_types(self, stmts, types):
        for s in stmts:
            t = type(s).__name__
            if t == "Decl":
                dt = getattr(s, "decl_type", None)
                # un tipo annotato vince sempre sull'inferenza (lambda, lista/mappa vuota…)
                if dt:
                    types[s.name] = dt
                else:
                    vt = self._type_of(s.value, types)
                    if vt:
                        _unify_local(types, s.name, vt)
            elif t == "Assign":
                if isinstance(s.target, N.Identifier):
                    vt = self._type_of(s.value, types)
                    if vt:
                        _unify_local(types, s.target.name, vt)
            elif t == "Destructure":
                vt = self._type_of(s.value, types)
                parts = _tuple_parts(vt) if vt else None
                if parts:
                    for n, pt in zip(s.names, parts):
                        types[n] = pt
            elif t == "If":
                self._collect_local_types(s.then_block, types)
                if s.else_block:
                    self._collect_local_types(s.else_block, types)
            elif t == "While":
                self._collect_local_types(s.body, types)
            elif t == "For":
                # la variabile di ciclo ha il tipo dell'elemento (serve alla promozione
                # int → float di un accumulatore: `for x in xs { tot = tot + x }`)
                it = s.iterable
                if (isinstance(it, N.Call) and isinstance(it.callee, N.Identifier)
                        and it.callee.name == "range"):
                    elem = "int"
                elif type(it).__name__ == "ListLit":
                    elem = self._elems_type(it.elements)
                else:
                    elem = _list_inner(self._type_of(it, types))
                if elem is not None:
                    types.setdefault(s.var, elem)
                if s.index is not None:
                    types.setdefault(s.index, "int")
                self._collect_local_types(s.body, types)
            elif t == "Match":
                self._collect_local_types(s.ok_block, types)
                self._collect_local_types(s.err_block, types)
            elif t == "MatchValue":
                for _, blk in s.cases:
                    self._collect_local_types(blk, types)
                if s.else_block:
                    self._collect_local_types(s.else_block, types)
            elif t == "MatchEnum":
                for _, _, blk in s.cases:
                    self._collect_local_types(blk, types)
                if s.else_block:
                    self._collect_local_types(s.else_block, types)

    def _returns(self, stmts):
        for s in stmts:
            t = type(s).__name__
            if t == "Return":
                yield s
            elif t == "If":
                yield from self._returns(s.then_block)
                if s.else_block:
                    yield from self._returns(s.else_block)
            elif t in ("While", "For"):
                yield from self._returns(s.body)
            elif t == "Match":
                yield from self._returns(s.ok_block)
                yield from self._returns(s.err_block)
            elif t == "MatchValue":
                for _, blk in s.cases:
                    yield from self._returns(blk)
                if s.else_block:
                    yield from self._returns(s.else_block)
            elif t == "MatchEnum":
                for _, _, blk in s.cases:
                    yield from self._returns(blk)
                if s.else_block:
                    yield from self._returns(s.else_block)

    def _type_of(self, e, ptypes):
        t = type(e).__name__
        if t == "Try":
            return self._type_of(e.operand, ptypes)
        if t == "TupleLit":
            parts = [self._type_of(x, ptypes) for x in e.elements]
            if all(parts):
                return "(" + ",".join(parts) + ")"
            return None
        if t == "Ternary":
            return self._type_of(e.then, ptypes) or self._type_of(e.els, ptypes)
        if t == "In":
            return "bool"
        if t == "Call":
            # costruzione di variante enum con payload: E.Var(args) -> tipo E
            if (isinstance(e.callee, N.Field) and isinstance(e.callee.target, N.Identifier)
                    and e.callee.target.name in getattr(self, "enums", {})
                    and any(v[0] == e.callee.name for v in self.enums[e.callee.target.name])):
                return e.callee.target.name
        if t == "Field":
            # variante di enum: Nome.Variante -> tipo Nome
            if isinstance(e.target, N.Identifier) and e.target.name in getattr(self, "enums", {}):
                if any(v[0] == e.name for v in self.enums[e.target.name]):
                    return e.target.name
            tt = self._type_of(e.target, ptypes)
            for fn, ft in getattr(self, "records", {}).get(tt, []):
                if fn == e.name:
                    return ft
            return None
        if t == "Index":
            # stringa -> carattere (stringa); lista -> tipo elemento; mappa -> tipo valore
            if self._type_of(e.target, ptypes) == "string":
                return "string"
            if isinstance(e.target, N.Identifier):
                el = getattr(self, "list_elem", {}).get(e.target.name)
                if el:
                    return el
                mv = getattr(self, "map_val", {}).get(e.target.name)
                if mv:
                    return mv[1]
            # altrimenti dal tipo del bersaglio (campo di record `[T]`/`{K: V}`, xs[i][j])
            tt = self._type_of(e.target, ptypes)
            inner = _list_inner(tt)
            if inner is not None:
                return inner
            kv = _map_inner(tt)
            return kv[1] if kv else None
        if t == "StringLit":
            return "string"
        if t == "Literal":
            v = e.value
            if isinstance(v, bool):
                return "bool"
            if isinstance(v, int):
                return "int"
            if isinstance(v, float):
                return "float"
            return None
        if t == "Identifier":
            if e.name in ptypes:
                return ptypes.get(e.name)
            g = getattr(self, "globals", {}).get(e.name)
            return g[0] if g else None
        if t == "Unary":
            return "bool" if e.op == "not" else self._type_of(e.operand, ptypes)
        if t == "Logical":
            return "bool"
        if t == "Binary":
            if e.op in ("==", "!=", "<", "<=", ">", ">="):
                return "bool"
            lt = self._type_of(e.left, ptypes)
            rt = self._type_of(e.right, ptypes)
            if e.op == "+" and (lt == "string" or rt == "string"):
                return "string"
            if "float" in (lt, rt):
                return "float"
            if lt == "int" and rt == "int":
                return "int"
            return None
        if t == "Call" and isinstance(e.callee, N.Identifier):
            name = e.callee.name
            if not self._is_user_fn(name):
                xt = self._extra_ret(name, e.args, ptypes)
                if xt is not None:
                    return xt
            if name == "str":
                return "string"
            if name == "int":
                return "int"
            if name == "float":
                return "float"
            if name == "len":
                return "int"
            if name in ("abs", "pow") and e.args:
                return self._type_of(e.args[0], ptypes)
            if name in ("min", "max"):
                for a in e.args:
                    tt = self._type_of(a, ptypes)
                    if tt is not None:
                        return tt
                return None
            if name in ("upper", "lower", "trim", "substring", "join", "replace",
                        "to_json", "sha256", "format_date", "read_file",
                        "read_line", "read_all", "env", "run"):
                return "string"
            if name in ("now", "run_code"):
                return "int"
            if name in ("contains", "has", "starts_with", "ends_with",
                        "write_file", "file_exists", "matches"):
                return "bool"
            if name == "index_of":
                return "int"
            if name == "sum":
                return "int"
            if name in ("floor", "ceil", "round"):
                return "int"
            if name in ("sqrt", "random", "sin", "cos", "tan", "log", "log10", "exp", "pi", "e"):
                return "float"
            if name == "reduce" and len(e.args) >= 2:
                return self._type_of(e.args[1], ptypes)
            if name in getattr(self, "records", {}):
                return name
            if name == "from_json" and len(e.args) == 2:
                return self._json_arg_type(e.args[1])
            if name == "db_open":
                return "DB"
            if name == "db_exec":
                return "int"
            if name == "db_query" and len(e.args) == 3:
                return self._json_arg_type(e.args[2])
            return self.func_rets.get(name)
        return None

    def ty(self, t):
        if t is None:
            raise LogyxError("il transpiler v0 richiede tipi espliciti su parametri e tipo di ritorno")
        if t in _TYPES:
            return _TYPES[t]
        if t in getattr(self, "records", {}) or t in getattr(self, "enums", {}):
            return t
        parsed = _parse_fn_type(t)
        if parsed is not None:
            ps, ret = parsed
            params_rust = ", ".join(self.ty(p) for p in ps)
            return f"std::rc::Rc<dyn Fn({params_rust}) -> {self.ty(ret)}>"
        # tipi collezione: lista [T] → Vec<T>, mappa {K: V} → HashMap<K, V>
        inner = _list_inner(t)
        if inner is not None:
            return f"Vec<{self.ty(inner)}>"
        kv = _map_inner(t)
        if kv is not None:
            return f"std::collections::HashMap<{self.ty(kv[0])}, {self.ty(kv[1])}>"
        if isinstance(t, str) and t.startswith("set<") and t.endswith(">"):
            return f"std::collections::BTreeSet<{self.ty(t[4:-1])}>"
        parts = _tuple_parts(t)
        if parts is not None:
            return "(" + ", ".join(self.ty(p) for p in parts) + ")"
        if t == "DB":
            return "std::rc::Rc<rusqlite::Connection>"
        raise LogyxError(f"tipo non supportato dal transpiler v0: '{t}'")

    # --- istruzioni ---

    def block(self, stmts, declared, indent):
        return "\n".join(self.stmt(s, declared, indent) for s in stmts)

    def stmt(self, s, declared, indent):
        pad = "    " * indent
        t = type(s).__name__
        if t == "Return":
            def gen(e):
                # ritorno di un valore funzione: lambda/nome -> Rc<dyn Fn>
                if e is not None and _parse_fn_type(getattr(self, "cur_ret", None)) is not None:
                    return self._fn_value_arg(e, self.cur_ret)
                if getattr(self, "cur_ret", None) == "float":
                    return self._coerce(e, "float")   # intero restituito da una funzione float
                if isinstance(e, N.Identifier) and e.name in getattr(self, "ref_params", {}):
                    return self._arg(e)               # collezione per riferimento: si restituisce una copia
                return self.expr(e)
            if self.cur_fallible:
                # `return g(…)` con g fallibile: il Result passa così com'è (errore compreso)
                v = s.value
                if (isinstance(v, N.Call) and isinstance(v.callee, N.Identifier)
                        and self.fallible.get(v.callee.name)):
                    return pad + f"return {self.expr(v)};"
                inner = "()" if s.value is None else gen(s.value)
                return pad + f"return Ok({inner});"
            return pad + ("return;" if s.value is None else f"return {gen(s.value)};")
        if t == "Fail":
            return pad + f"return Err({self.expr(s.value)});"
        if t == "Match":
            subj = self.expr(s.subject)
            ok_decl, err_decl = set(declared), set(declared)
            ok_decl.add(s.ok_var)
            err_decl.add(s.err_var)
            okb = self.block(s.ok_block, ok_decl, indent + 2)
            errb = self.block(s.err_block, err_decl, indent + 2)
            arm = "    " * (indent + 1)
            return (
                pad + f"match {subj} {{\n"
                + arm + f"Ok({s.ok_var}) => {{\n" + okb + "\n" + arm + "}\n"
                + arm + f"Err({s.err_var}) => {{\n" + errb + "\n" + arm + "}\n"
                + pad + "}"
            )
        if t == "MatchValue":
            subj = self.expr(s.subject)
            out = ""
            for i, (pat, blk) in enumerate(s.cases):
                body = self.block(blk, declared, indent + 1)
                cond = f"({subj} == {self.expr(pat)})"
                head = "if" if i == 0 else " else if"
                lead = pad if i == 0 else ""
                out += lead + f"{head} {cond} {{\n" + body + "\n" + pad + "}"
            if s.else_block is not None:
                body = self.block(s.else_block, declared, indent + 1)
                if not s.cases:
                    out = pad + "{\n" + body + "\n" + pad + "}"
                else:
                    out += " else {\n" + body + "\n" + pad + "}"
            return out or (pad + "{}")
        if t == "MatchEnum":
            etype = self._type_of(s.subject, self.cur_types)
            if not etype or etype not in self.enums:
                raise LogyxError(
                    "match su enum: non riesco a dedurre il tipo del soggetto "
                    "(annota il tipo del parametro)"
                )
            variants = dict(self.enums[etype])  # nome variante -> tipi del payload
            subj = self.expr(s.subject)
            if type(s.subject).__name__ == "Identifier":
                subj += ".clone()"
            arm = "    " * (indent + 1)
            saved = dict(self.cur_types)
            out = pad + f"match {subj} {{\n"
            for variant, binds, block in s.cases:
                payload = variants.get(variant, [])
                pat = f"{etype}::{variant}({', '.join(binds)})" if binds else f"{etype}::{variant}"
                self.cur_types = dict(saved)
                decl = set(declared)
                for i, b in enumerate(binds):
                    decl.add(b)
                    if i < len(payload):
                        self.cur_types[b] = payload[i]
                body = self.block(block, decl, indent + 2)
                out += arm + f"{pat} => {{\n" + body + "\n" + arm + "}\n"
            if s.else_block is not None:
                self.cur_types = dict(saved)
                body = self.block(s.else_block, set(declared), indent + 2)
                out += arm + "_ => {\n" + body + "\n" + arm + "}\n"
            self.cur_types = saved
            return out + pad + "}"
        # ogni blocco ha il suo ambito: le variabili nate dentro non escono
        # (copia di `declared`), come in Rust e nell'interprete
        if t == "If":
            out = pad + f"if {self.expr(s.cond)} {{\n"
            out += self.block(s.then_block, set(declared), indent + 1) + "\n" + pad + "}"
            if s.else_block is not None:
                out += (" else {\n" + self.block(s.else_block, set(declared), indent + 1)
                        + "\n" + pad + "}")
            return out
        if t == "While":
            return (
                pad + f"while {self.expr(s.cond)} {{\n"
                + self.block(s.body, set(declared), indent + 1) + "\n" + pad + "}"
            )
        if t == "For":
            return self.for_stmt(s, set(declared), indent)
        if t == "Break":
            return pad + "break;"
        if t == "Continue":
            return pad + "continue;"
        if t == "Decl":
            if s.name in getattr(self, "ref_params", {}):
                raise LogyxError(_PARAM_RIASSEGNATO.format(name=s.name))
            declared.add(s.name)
            kw = "let" if s.is_const else "let mut"
            # lambda memorizzata in variabile con tipo funzione annotato
            # (f: fn(int)->int = |x| x+1) → valore funzione Rc<dyn Fn>
            dt = getattr(s, "decl_type", None)
            if type(s.value).__name__ == "Lambda" and _parse_fn_type(dt) is not None:
                self.cur_types[s.name] = dt
                return pad + f"{kw} {s.name} = {self._fn_value_arg(s.value, dt)};"
            # collezione con tipo annotato (xs: [T] = [], m: {K: V} = {}): il tipo viene
            # dall'annotazione, così anche la collezione VUOTA è ammessa
            if dt:
                vn = type(s.value).__name__
                empty = ((vn == "ListLit" and not s.value.elements)
                         or (vn == "MapLit" and not s.value.pairs))
                inner, kv = _list_inner(dt), _map_inner(dt)
                if inner is not None:
                    self.kinds[s.name] = "list"
                    self.list_elem[s.name] = inner
                    self.cur_types[s.name] = dt
                    if empty:
                        return pad + f"let mut {s.name}: {self.ty(dt)} = Vec::new();"
                elif kv is not None:
                    self.kinds[s.name] = "map"
                    self.map_val[s.name] = kv
                    self.cur_types[s.name] = dt
                    if empty:
                        return pad + (f"let mut {s.name}: {self.ty(dt)} = "
                                      "std::collections::HashMap::new();")
            k = self._value_kind(s.value)
            if k:
                self.kinds[s.name] = k
            self._track_list_elem(s.name, s.value)
            vt = self._type_of(s.value, self.cur_types)
            if vt:
                self.cur_types[s.name] = vt
            # marca il nome come locale in scope (anche se il tipo è ignoto)
            self.cur_types.setdefault(s.name, None)
            # valore da una variabile: si copia (altrimenti la sorgente verrebbe "mossa")
            if getattr(self, "local_final", {}).get(s.name) == "float":
                self.cur_types[s.name] = "float"      # variabile che riceve anche float
                return pad + f"{kw} {s.name} = {self._coerce(s.value, 'float')};"
            return pad + f"{kw} {s.name} = {self._arg(s.value)};"
        if t == "Destructure":
            # destructuring di tupla: let (a, b) = valore;
            vt = self._type_of(s.value, self.cur_types)
            parts = _tuple_parts(vt) if vt else None
            if parts and len(parts) != len(s.names):
                raise LogyxError(
                    f"destructuring: {len(s.names)} nomi ma la tupla ha {len(parts)} elementi"
                )
            for i, n in enumerate(s.names):
                declared.add(n)
                if parts:
                    pt = parts[i]
                    self.cur_types[n] = pt
                    inner = _list_inner(pt)
                    if inner is not None:
                        self.kinds[n] = "list"
                        self.list_elem[n] = inner
                    else:
                        kv = _map_inner(pt)
                        if kv is not None:
                            self.kinds[n] = "map"
                            self.map_val[n] = kv
            return pad + f"let ({', '.join(s.names)}) = {self.expr(s.value)};"
        if t == "Assign":
            # assegnazione a un elemento: xs[i] = v (lista) oppure m[k] = v (mappa)
            if type(s.target).__name__ == "Index":
                base = self.expr(s.target.target)
                is_map = (isinstance(s.target.target, N.Identifier)
                          and getattr(self, "kinds", {}).get(s.target.target.name) == "map")
                val = self._arg(s.value)
                if is_map:
                    return pad + f"{base}.insert({self._arg(s.target.index)}, {val});"
                return pad + (f"{{ let __i = __lx_idx({self.expr(s.target.index)}, {base}.len()); "
                              f"{base}[__i] = {val}; }}")
            if not isinstance(s.target, N.Identifier):
                raise LogyxError("il transpiler v0 assegna solo a variabili o a elementi (x[i] = v)")
            name = s.target.name
            if name in getattr(self, "ref_params", {}):
                raise LogyxError(_PARAM_RIASSEGNATO.format(name=name))
            # assegnazione a una variabile GLOBALE (non oscurata da un locale in scope)
            if name in getattr(self, "globals", {}) and name not in declared:
                if self.globals[name][1]:
                    raise LogyxError(f"non si può riassegnare la costante globale '{name}'")
                return pad + f"__set_{name}({self._arg(s.value)});"
            k = self._value_kind(s.value)
            if k:
                self.kinds[name] = k
            self._track_list_elem(name, s.value)
            vt = self._type_of(s.value, self.cur_types)
            if vt:
                self.cur_types[name] = vt
            self.cur_types.setdefault(name, None)
            if getattr(self, "local_final", {}).get(name) == "float":
                self.cur_types[name] = "float"         # variabile che riceve anche float
                val = self._coerce(s.value, "float")
            else:
                val = self._arg(s.value)  # da variabile: copia, non "muove" la sorgente
            if name in declared:
                return pad + f"{name} = {val};"
            declared.add(name)
            return pad + f"let mut {name} = {val};"
        if t == "ExprStmt":
            e = s.expr
            if isinstance(e, N.Call) and isinstance(e.callee, N.Identifier):
                if e.callee.name == "print":
                    return pad + self.print_call(e.args)
                if e.callee.name == "push":
                    return pad + self.push_call(e.args)
                if e.callee.name == "add":
                    return pad + self.add_call(e.args)
                if e.callee.name == "remove":
                    return pad + self.remove_call(e.args)
                if e.callee.name == "sort":
                    return pad + self.sort_call(e.args)
            return pad + self.expr(e) + ";"
        raise LogyxError(f"istruzione non supportata dal transpiler v0: {t}")

    def for_stmt(self, s, declared, indent):
        pad = "    " * indent
        it = s.iterable
        is_range = (isinstance(it, N.Call) and isinstance(it.callee, N.Identifier)
                    and it.callee.name == "range" and len(it.args) in (1, 2))
        declared.add(s.var)
        idx = s.index
        if idx is not None:
            declared.add(idx)
            self.cur_types[idx] = "int"   # l'indice è sempre un intero 0-based
        # pattern della variabile di ciclo: con indice usiamo .enumerate()
        pat = f"({idx}, {s.var})" if idx is not None else s.var
        # con l'indice il contatore è usize → lo riportiamo a i64 in testa al corpo
        pre = (("    " * (indent + 1)) + f"let {idx} = {idx} as i64;\n") if idx is not None else ""
        # tipo dell'elemento: tipizza la variabile di ciclo nel corpo (s[i], p.campo, concat…)
        kinds = getattr(self, "kinds", {})
        if is_range:
            elem = "int"
        elif isinstance(it, N.Identifier) and kinds.get(it.name) == "map":
            mv = self.map_val.get(it.name)
            elem = mv[0] if mv else None
        elif isinstance(it, N.Identifier):
            elem = self.list_elem.get(it.name)
        elif type(it).__name__ == "ListLit" and it.elements:
            elem = self._elems_type(it.elements)
        else:
            elem = None
        if elem is None:
            # altrimenti dal tipo dell'espressione iterata (es. campo di record `[string]`)
            elem = _list_inner(self._type_of(it, self.cur_types))
        if elem is not None:
            prev = self.cur_types.get(s.var, _MISSING)
            self.cur_types[s.var] = elem
            try:
                return self._for_gen(s, it, is_range, idx, pat, pre, declared, indent, pad)
            finally:
                if prev is _MISSING:
                    self.cur_types.pop(s.var, None)
                else:
                    self.cur_types[s.var] = prev
        return self._for_gen(s, it, is_range, idx, pat, pre, declared, indent, pad)

    def _for_gen(self, s, it, is_range, idx, pat, pre, declared, indent, pad):

        if is_range:
            if len(it.args) == 1:
                lo, hi = "0i64", self.expr(it.args[0])
            else:
                lo, hi = self.expr(it.args[0]), self.expr(it.args[1])
            src = f"(({lo})..({hi})).enumerate()" if idx is not None else f"({lo})..({hi})"
            body = self.block(s.body, declared, indent + 1)
            return pad + f"for {pat} in {src} {{\n" + pre + body + "\n" + pad + "}"
        # iterazione su mappa: sulle chiavi ordinate (HashMap non ha ordine → deterministico)
        if isinstance(it, N.Identifier) and getattr(self, "kinds", {}).get(it.name) == "map":
            keys_expr = ("{ let mut __k: Vec<_> = (" + it.name
                         + ").keys().cloned().collect(); __k.sort(); __k }")
            src = keys_expr + (".into_iter().enumerate()" if idx is not None else ".into_iter()")
            body = self.block(s.body, declared, indent + 1)
            return pad + f"for {pat} in " + src + " {\n" + pre + body + "\n" + pad + "}"
        # iterazione su lista: per valore; cloned() vale sia per gli scalari sia per String
        src = f"({self.expr(it)}).iter().cloned()"
        if idx is not None:
            src += ".enumerate()"
        body = self.block(s.body, declared, indent + 1)
        return pad + f"for {pat} in {src} {{\n" + pre + body + "\n" + pad + "}"

    def push_call(self, args):
        if len(args) != 2:
            raise LogyxError("push accetta due argomenti: push(lista, valore)")
        if not isinstance(args[0], N.Identifier):
            raise LogyxError("push nel transpiler v0 richiede una variabile lista come primo argomento")
        # il valore inserito si copia (una variabile resta usabile e indipendente)
        return f"{args[0].name}.push({self._arg(args[1])});"

    def add_call(self, args):
        if len(args) != 2:
            raise LogyxError("add accetta due argomenti: add(insieme, valore)")
        if not isinstance(args[0], N.Identifier):
            raise LogyxError("add nel transpiler v0 richiede una variabile insieme come primo argomento")
        return f"{args[0].name}.insert({self.expr(args[1])});"

    def remove_call(self, args):
        if len(args) != 2:
            raise LogyxError("remove accetta due argomenti: remove(lista, indice)")
        if not isinstance(args[0], N.Identifier):
            raise LogyxError("remove nel transpiler v0 richiede una variabile lista come primo argomento")
        # insieme → rimozione per valore; lista → rimozione per indice
        if getattr(self, "kinds", {}).get(args[0].name) == "set":
            return f"{args[0].name}.remove(&({self.expr(args[1])}));"
        # mappa → rimozione della chiave (nessun errore se assente)
        if getattr(self, "kinds", {}).get(args[0].name) == "map":
            return f"{args[0].name}.remove(&({self._arg(args[1])}));"
        n = args[0].name
        return f"{{ let __i = __lx_idx({self.expr(args[1])}, {n}.len()); {n}.remove(__i); }}"

    def sort_call(self, args):
        if len(args) != 1:
            raise LogyxError("sort accetta un solo argomento: sort(lista)")
        if not isinstance(args[0], N.Identifier):
            raise LogyxError("sort nel transpiler v0 richiede una variabile lista come argomento")
        if self.list_elem.get(args[0].name) == "float":
            # i float non hanno un ordine totale in Rust → total_cmp
            return f"{args[0].name}.sort_by(|a, b| a.total_cmp(b));"
        return f"{args[0].name}.sort();"

    def _json_value(self, rust_expr, type_str):
        if type_str in ("int", "bool"):
            return f'format!("{{}}", ({rust_expr}))'
        if type_str == "float":
            return f"__json_float(({rust_expr}))"
        if type_str == "string":
            return f"__json_str(&({rust_expr}))"
        if type_str.startswith("list<") and type_str.endswith(">"):
            elem = type_str[5:-1]
            elem_json = self._json_value("__x.clone()", elem)
            return (
                f"{{ let __items: Vec<String> = ({rust_expr}).iter().map(|__x| {elem_json}).collect(); "
                'format!("[{}]", __items.join(",")) }'
            )
        if type_str.startswith("map<") and type_str.endswith(">"):
            inner = type_str[4:-1]
            comma = inner.find(",")
            if comma < 0:
                raise LogyxError("to_json: tipo mappa malformato")
            kt, vt = inner[:comma], inner[comma + 1:]
            if kt != "string":
                raise LogyxError("to_json di mappe: v0 supporta solo chiavi string")
            val_json = self._json_value("__v.clone()", vt)
            return (
                f"__json_obj(({rust_expr}).iter().map(|(__k, __v)| (__k.clone(), {val_json}))"
                ".collect::<Vec<(String, String)>>())"
            )
        if type_str in getattr(self, "records", {}):
            parts, args = [], []
            for fn, ft in self.records[type_str]:
                parts.append('\\"' + fn + '\\":{}')
                args.append(self._json_value(f"({rust_expr}).{fn}", ft))
            fmt = "{{" + ",".join(parts) + "}}"
            return 'format!("' + fmt + '", ' + ", ".join(args) + ")"
        raise LogyxError(
            f"to_json non supporta il tipo '{type_str}' (v0: int, float, bool, string, record, liste, mappe)"
        )

    def _json_type_of(self, e):
        """Tipo JSON di un'espressione per to_json: i tipi noti, più le liste
        (letterali o variabili) come 'list<ELEM>'."""
        t = self._type_of(e, getattr(self, "cur_types", {}))
        if t:
            return t
        if type(e).__name__ == "ListLit":
            if e.elements:
                elem = self._elems_type(e.elements)
                if elem:
                    return f"list<{elem}>"
            return None
        if type(e).__name__ == "Comprehension":
            _, elem_ty = self._comp_iter(e.iterable)
            prev = self.cur_types.get(e.var, _MISSING)
            if elem_ty is not None:
                self.cur_types[e.var] = elem_ty
            inner = self._json_type_of(e.expr)
            if prev is _MISSING:
                self.cur_types.pop(e.var, None)
            else:
                self.cur_types[e.var] = prev
            return f"list<{inner}>" if inner else None
        if type(e).__name__ == "MapLit":
            if e.pairs:
                k, v = e.pairs[0]
                kt, vt = self._json_type_of(k), self._json_type_of(v)
                if kt and vt:
                    return f"map<{kt},{vt}>"
            return None
        if isinstance(e, N.Identifier):
            el = getattr(self, "list_elem", {}).get(e.name)
            if el:
                return f"list<{el}>"
            mv = getattr(self, "map_val", {}).get(e.name)
            if mv:
                return f"map<{mv[0]},{mv[1]}>"
        return None

    def _track_list_elem(self, name, value):
        """Se value è una lista/mappa letterale non vuota, ricorda i tipi dei suoi elementi."""
        if type(value).__name__ in ("ListLit", "SetLit") and value.elements:
            el = self._elems_type(value.elements)
            if el:
                self.list_elem[name] = el
        elif type(value).__name__ == "Comprehension":
            _, elem_ty = self._comp_iter(value.iterable)
            prev = self.cur_types.get(value.var, _MISSING)
            if elem_ty is not None:
                self.cur_types[value.var] = elem_ty
            el = self._json_type_of(value.expr)
            if prev is _MISSING:
                self.cur_types.pop(value.var, None)
            else:
                self.cur_types[value.var] = prev
            if el:
                self.list_elem[name] = el
        elif type(value).__name__ == "MapLit" and value.pairs:
            k, v = value.pairs[0]
            kt, vt = self._json_type_of(k), self._json_type_of(v)
            if kt and vt:
                self.map_val[name] = (kt, vt)
        elif (type(value).__name__ == "Call" and isinstance(value.callee, N.Identifier)
              and value.callee.name == "from_json" and len(value.args) == 2):
            spec = value.args[1]
            if type(spec).__name__ == "ListLit" and spec.elements:
                # from_json(testo, [tipo]) -> lista
                elem = self._json_arg_type(spec.elements[0])
                if elem:
                    self.list_elem[name] = elem
            elif type(spec).__name__ == "MapLit" and spec.pairs:
                # from_json(testo, {K:V}) -> mappa
                k, v = spec.pairs[0]
                kt, vt = self._json_arg_type(k), self._json_arg_type(v)
                if kt and vt:
                    self.map_val[name] = (kt, vt)
        elif (type(value).__name__ == "Call" and isinstance(value.callee, N.Identifier)
              and value.callee.name == "db_query" and len(value.args) == 3):
            spec = value.args[2]
            if type(spec).__name__ == "ListLit" and spec.elements:
                elem = self._json_arg_type(spec.elements[0])
                if elem:
                    self.list_elem[name] = elem

    def _json_arg_type(self, e):
        if isinstance(e, N.Identifier):
            if e.name in ("int", "float", "bool", "string") or e.name in self.records:
                return e.name
            return None
        if type(e).__name__ == "ListLit" and len(e.elements) == 1:
            t = self._json_arg_type(e.elements[0])
            return f"list<{t}>" if t else None
        if type(e).__name__ == "MapLit" and len(e.pairs) == 1:
            k, v = e.pairs[0]
            kt, vt = self._json_arg_type(k), self._json_arg_type(v)
            if kt == "string" and vt:
                return f"map<{kt},{vt}>"
            return None
        return None

    def _rust_json_target(self, logyx):
        if logyx.startswith("list<") and logyx.endswith(">"):
            return f"Vec<{self.ty(logyx[5:-1])}>"
        if logyx.startswith("map<") and logyx.endswith(">"):
            inner = logyx[4:-1]
            comma = inner.find(",")
            k, v = inner[:comma], inner[comma + 1:]
            return f"std::collections::HashMap<{self.ty(k)}, {self.ty(v)}>"
        return self.ty(logyx)

    def _make_record_expr(self, name, args):
        fields = self.records[name]
        if len(args) != len(fields):
            raise LogyxError(f"il record '{name}' ha {len(fields)} campi, forniti {len(args)}")
        # campo float con un intero → float (promozione automatica)
        parts = ", ".join(f"{fn}: {self._coerce(a, ft)}" for (fn, ft), a in zip(fields, args))
        return f"{name} {{ {parts} }}"

    def _coerce(self, e, expected):
        """Come `_arg`, ma un intero dove si attende un float diventa float (promozione)."""
        if expected == "float" and self._type_of(e, getattr(self, "cur_types", {})) == "int":
            return f"(({self.expr(e)}) as f64)"
        return self._arg(e)

    def _elems_type(self, els):
        """Tipo degli elementi di un letterale: quello del primo, float se int e float misti."""
        if not els:
            return None
        first = self._json_type_of(els[0])
        if first == "int" and any(self._json_type_of(x) == "float" for x in els):
            return "float"
        return first

    def _arg(self, a):
        # Una variabile passata a una funzione la "muove"; cloniamo per riusabilità.
        # Per i tipi Copy il clone è gratuito dopo l'ottimizzazione.
        if isinstance(a, N.Identifier):
            return self.expr(a) + ".clone()"
        return self.expr(a)

    # --- collezioni passate per riferimento (facilità d'uso, 2026-12) ---

    def _compute_param_modes(self, funcs):
        """Modalità dei parametri: 0 per valore, 1 riferimento (`&`), 2 modificabile
        (`&mut`, se la funzione li modifica, anche passandoli a chi li modifica)."""
        self.param_modes = {}
        for f in funcs:
            pt = self.param_types[f.name]
            self.param_modes[f.name] = [1 if _is_collection(pt.get(p)) else 0 for p in f.params]
        changed = True
        while changed:
            changed = False
            for f in funcs:
                for i, p in enumerate(f.params):
                    if self.param_modes[f.name][i] == 1 and self._mutates(f.body, p):
                        self.param_modes[f.name][i] = 2
                        changed = True

    def _mutates(self, stmts, name):
        """Le istruzioni modificano la collezione `name`?"""
        if _index_assigned(stmts, name):
            return True
        chiamate = []
        _find_calls(stmts, "", chiamate)
        for c, args in chiamate:
            is_name = [isinstance(a, N.Identifier) and a.name == name for a in args]
            modes = self.param_modes.get(c)
            if modes is not None:
                if any(ok and i < len(modes) and modes[i] == 2 for i, ok in enumerate(is_name)):
                    return True
            elif c in ("push", "pop", "insert", "remove", "sort", "add") and is_name and is_name[0]:
                return True
        return False

    def _arg_for(self, fname, i, a, expected):
        """Argomento per il parametro `i` di `fname`: riferimento, promozione o copia."""
        modes = self.param_modes.get(fname, [])
        m = modes[i] if i < len(modes) else 0
        if m == 1:
            return f"&{self.expr(a)}"
        if m == 2:
            return f"&mut {self.expr(a)}"
        return self._coerce(a, expected)

    # --- builtin aggiunti con l'audit di completezza (2026-12) ---

    def _is_user_fn(self, name):
        """Il nome è una funzione del programma (che ha la precedenza sui builtin)?"""
        return name in getattr(self, "param_types", {})

    def _extra_ret(self, name, args, pt):
        """Tipo del risultato di un builtin nuovo (None se non è uno di questi)."""
        a0 = (lambda: self._type_of(args[0], pt)) if args else (lambda: None)
        if name in ("repeat", "trim_start", "trim_end", "pad_left", "pad_right", "chr", "fixed"):
            return "string"
        if name in ("last_index_of", "ord", "random_int", "trunc", "clock_ms", "to_int", "count"):
            return "int"
        if name == "index_of" and len(args) == 2:
            return "int"
        if name in ("asin", "acos", "atan", "atan2", "hypot", "to_float"):
            return "float"
        if name in ("any", "all", "is_nan", "is_inf", "append_file", "delete_file", "delete_dir",
                    "make_dir", "is_dir"):
            return "bool"
        if name == "list_dir":
            return "[string]"
        if name == "range":
            return "[int]"
        if name in ("reverse", "sign", "clamp", "union", "intersect", "difference"):
            return a0()
        if (name in ("min", "max") and len(args) == 1) or name == "pop":
            return _list_inner(a0())
        if name == "get":
            if args and isinstance(args[0], N.Identifier):
                mv = getattr(self, "map_val", {}).get(args[0].name)
                if mv:
                    return mv[1]
            kv = _map_inner(a0())
            return kv[1] if kv else None
        return None

    def _extra_builtin(self, name, args):
        """Codice Rust di un builtin nuovo; None se il nome non è uno di questi."""
        t0 = self._type_of(args[0], self.cur_types) if args else None
        kinds = getattr(self, "kinds", {})
        is_list0 = (_list_inner(t0) is not None
                    or (args and isinstance(args[0], N.Identifier) and kinds.get(args[0].name) == "list")
                    or (args and type(args[0]).__name__ in ("ListLit", "Comprehension")))
        if (name == "index_of" and not is_list0) or (name in ("min", "max") and len(args) != 1) \
                or (name == "range" and len(args) != 3):
            return None

        def arity(n, firma):
            if len(args) != n:
                raise LogyxError(f"{name} accetta {n} argomento/i: {firma}")

        E, A = self.expr, self._arg
        if name == "repeat":
            arity(2, "repeat(stringa, volte)")
            n = E(args[1])
            return f"({E(args[0])}).repeat(if ({n}) < 0 {{ 0 }} else {{ ({n}) as usize }})"
        if name == "reverse":
            arity(1, "reverse(stringa o lista)")
            if t0 == "string":
                return f"({E(args[0])}).chars().rev().collect::<String>()"
            return f"{{ let mut __r = ({E(args[0])}).clone(); __r.reverse(); __r }}"
        if name in ("trim_start", "trim_end"):
            arity(1, f"{name}(stringa)")
            return f"({E(args[0])}).{name}().to_string()"
        if name == "last_index_of":
            arity(2, "last_index_of(stringa, parte)")
            return f"__lx_last_index_of(&({E(args[0])}), &({E(args[1])}))"
        if name == "count":
            arity(2, "count(stringa o lista, valore)")
            if t0 == "string":
                return f"(({E(args[0])}).matches(({E(args[1])}).as_str()).count() as i64)"
            return f"__lx_count(&({E(args[0])}), &({E(args[1])}))"
        if name == "index_of":
            return f"__lx_index_of(&({E(args[0])}), &({E(args[1])}))"
        if name in ("pad_left", "pad_right"):
            arity(3, f"{name}(stringa, lunghezza, carattere)")
            left = "true" if name == "pad_left" else "false"
            return f"__lx_pad(&({E(args[0])}), {E(args[1])}, &({E(args[2])}), {left})"
        if name == "ord":
            arity(1, "ord(carattere)")
            return f"__lx_ord(&({E(args[0])}))"
        if name == "chr":
            arity(1, "chr(codice)")
            return f"__lx_chr({E(args[0])})"
        if name == "fixed":
            arity(2, "fixed(numero, decimali)")
            return f"__lx_fixed(({E(args[0])}) as f64, {E(args[1])})"
        if name in ("to_int", "to_float"):
            arity(1, f"{name}(stringa)")
            return f"__lx_{name}(&({E(args[0])}))"
        if name == "pop":
            arity(1, "pop(lista)")
            if not isinstance(args[0], N.Identifier):
                raise LogyxError("pop richiede una variabile lista")
            return f"__lx_pop(&mut {E(args[0])})"
        if name == "insert":
            arity(3, "insert(lista, indice, valore)")
            if not isinstance(args[0], N.Identifier):
                raise LogyxError("insert richiede una variabile lista")
            return f"__lx_insert(&mut {E(args[0])}, {E(args[1])}, {A(args[2])})"
        if name in ("any", "all"):
            arity(2, f"{name}(lista, funzione)")
            cl = self._lambda_closure(args[1], 1, f"{name}(lista, funzione)")
            return f"({E(args[0])}).iter().{name}({cl})"
        if name in ("min", "max"):
            return f"__lx_{name}_of(&({E(args[0])}))"
        if name == "range":
            return f"__lx_range({E(args[0])}, {E(args[1])}, {E(args[2])})"
        if name == "get":
            arity(3, "get(mappa, chiave, predefinito)")
            return f"({E(args[0])}).get(&({A(args[1])})).cloned().unwrap_or({A(args[2])})"
        if name in ("union", "intersect", "difference"):
            arity(2, f"{name}(insieme, insieme)")
            m = "intersection" if name == "intersect" else name
            return (f"({E(args[0])}).{m}(&({E(args[1])})).cloned()"
                    ".collect::<std::collections::BTreeSet<_>>()")
        if name in ("asin", "acos", "atan"):
            arity(1, f"{name}(numero)")
            return f"(({E(args[0])}) as f64).{name}()"
        if name in ("atan2", "hypot"):
            arity(2, f"{name}(a, b)")
            return f"(({E(args[0])}) as f64).{name}(({E(args[1])}) as f64)"
        if name == "trunc":
            arity(1, "trunc(numero)")
            return f"((({E(args[0])}) as f64).trunc() as i64)"
        if name == "sign":
            arity(1, "sign(numero)")
            if t0 == "float":
                return f"__lx_signf({E(args[0])})"
            return f"({E(args[0])}).signum()"
        if name == "clamp":
            arity(3, "clamp(valore, minimo, massimo)")
            return f"__lx_clampv({A(args[0])}, {A(args[1])}, {A(args[2])})"
        if name == "random_int":
            arity(2, "random_int(da, a)")
            self.deps["rand"] = '"0.8"'
            return (f"{{ let (__a, __b): (i64, i64) = ({E(args[0])}, {E(args[1])}); if __a > __b "
                    '{ __lx_fail("random_int: il primo estremo è maggiore del secondo".to_string()) } '
                    "(__a as i128 + (rand::random::<u64>() as i128 % (__b as i128 - __a as i128 + 1))) as i64 }")
        if name in ("is_nan", "is_inf"):
            arity(1, f"{name}(numero)")
            m = "is_nan" if name == "is_nan" else "is_infinite"
            return f"(({E(args[0])}) as f64).{m}()"
        if name == "exit":
            arity(1, "exit(codice)")
            return f"std::process::exit(({E(args[0])}) as i32)"
        if name == "eprint":
            fmt, fargs = self._print_format(args)
            return f"eprintln!({_rust_str(fmt)}{fargs})"
        if name == "sleep":
            arity(1, "sleep(millisecondi)")
            n = E(args[0])
            return (f"std::thread::sleep(std::time::Duration::from_millis("
                    f"if ({n}) < 0 {{ 0 }} else {{ ({n}) as u64 }}))")
        if name == "clock_ms":
            arity(0, "clock_ms()")
            return "__lx_clock_ms()"
        if name == "assert":
            arity(2, "assert(condizione, messaggio)")
            return (f'if !({E(args[0])}) {{ __lx_fail(format!("asserzione fallita: {{}}", '
                    f"{E(args[1])})) }}")
        if name == "append_file":
            arity(2, "append_file(percorso, testo)")
            return f"__lx_append_file(&({E(args[0])}), &({E(args[1])}))"
        if name == "delete_file":
            arity(1, "delete_file(percorso)")
            return f"std::fs::remove_file(&({E(args[0])})).is_ok()"
        if name == "delete_dir":
            # solo cartelle VUOTE: nessuna cancellazione ricorsiva (sicurezza)
            arity(1, "delete_dir(percorso)")
            return f"std::fs::remove_dir(&({E(args[0])})).is_ok()"
        if name == "make_dir":
            arity(1, "make_dir(percorso)")
            return f"std::fs::create_dir_all(&({E(args[0])})).is_ok()"
        if name == "is_dir":
            arity(1, "is_dir(percorso)")
            return f"std::path::Path::new(&({E(args[0])})).is_dir()"
        if name == "list_dir":
            arity(1, "list_dir(percorso)")
            return f"__lx_list_dir(&({E(args[0])}))"
        return None

    def _lambda_closure(self, arg, arity, usage):
        """Closure Rust da una lambda |a,b| expr o dal nome di una funzione.
        I parametri sono legati a valori clonati (gestisce anche il &T di filter)."""
        base = usage.split("(")[0]
        if isinstance(arg, N.Lambda):
            if len(arg.params) != arity:
                raise LogyxError(f"{base}: la lambda deve avere {arity} parametro/i")
            names, body = list(arg.params), self.expr(arg.body)
        elif isinstance(arg, N.Identifier):
            names = [f"__n{i}" for i in range(arity)]
            body = f"{arg.name}({', '.join(names)})"
        else:
            raise LogyxError(f"{base}: l'argomento funzione dev'essere una lambda |…| … o un nome di funzione")
        ps = [f"__p{i}" for i in range(arity)]
        lets = "".join(f"let {n} = __p{i}.clone(); " for i, n in enumerate(names))
        return f"|{', '.join(ps)}| {{ {lets}{body} }}"

    def print_call(self, args):
        fmt, fargs = self._print_format(args)
        return f"println!({_rust_str(fmt)}{fargs});"

    def _print_format(self, args):
        """Formato di print/eprint: più argomenti separati da uno spazio (come Python),
        nessun argomento = riga vuota."""
        fmt, fargs = "", ""
        for i, a in enumerate(args):
            if i > 0:
                fmt += " "
            if isinstance(a, N.StringLit):
                f, fa = self._format(a)
                fmt += f
                fargs += fa
            else:
                fmt += "{}"
                fargs += ", " + self._show(a)
        return fmt, fargs

    def _show(self, e):
        """Valore come testo: gli scalari vanno diretti in `{}`, il resto (liste, mappe,
        insiemi, tuple, record, enum) passa dalla rappresentazione comune `LxShow`."""
        if self._type_of(e, self.cur_types) in ("int", "float", "bool", "string"):
            return self.expr(e)
        self.uses_show = True
        return f"({self.expr(e)}).lx()"

    # --- espressioni ---

    def _format(self, string_lit):
        fmt, fargs = "", []
        for kind, val in string_lit.parts:
            if kind == "lit":
                fmt += val.replace("{", "{{").replace("}", "}}")
            else:
                fmt += "{}"
                fargs.append(self._show(val))
        return fmt, "".join(", " + x for x in fargs)

    def _stringish(self, e):
        """Euristica v0: l'espressione produce (probabilmente) una stringa."""
        if isinstance(e, N.StringLit):
            return True
        if isinstance(e, N.Literal) and isinstance(e.value, str):
            return True
        if isinstance(e, N.Binary) and e.op == "+":
            return self._stringish(e.left) or self._stringish(e.right)
        return False

    def _is_string_expr(self, e):
        """Come `_stringish`, ma usa anche i tipi noti (param + locali): così
        `r = r + testo` fra due `String` genera `format!`, non `r + testo`."""
        if self._stringish(e):
            return True
        return self._type_of(e, getattr(self, "cur_types", {})) == "string"

    def _comp_iter(self, iterable):
        """Ritorna (codice Rust iterabile, tipo elemento o None) per una comprehension."""
        if (type(iterable).__name__ == "Call" and isinstance(iterable.callee, N.Identifier)
                and iterable.callee.name == "range" and len(iterable.args) in (1, 2)):
            if len(iterable.args) == 1:
                lo, hi = "0i64", self.expr(iterable.args[0])
            else:
                lo, hi = self.expr(iterable.args[0]), self.expr(iterable.args[1])
            return f"({lo})..({hi})", "int"
        kinds = getattr(self, "kinds", {})
        if isinstance(iterable, N.Identifier) and kinds.get(iterable.name) == "map":
            mv = getattr(self, "map_val", {}).get(iterable.name)
            elem = mv[0] if mv else None
            return (f"{{ let mut __k: Vec<_> = ({iterable.name}).keys().cloned().collect(); "
                    f"__k.sort(); __k }}.into_iter()"), elem
        elem = None
        if isinstance(iterable, N.Identifier):
            elem = getattr(self, "list_elem", {}).get(iterable.name)
        elif type(iterable).__name__ in ("ListLit", "SetLit") and iterable.elements:
            elem = self._elems_type(iterable.elements)
        return f"({self.expr(iterable)}).iter().cloned()", elem

    def expr(self, e):
        t = type(e).__name__
        if t == "Literal":
            v = e.value
            if isinstance(v, bool):
                return "true" if v else "false"
            if v is None:
                raise LogyxError("nil non supportato dal transpiler v0")
            if isinstance(v, str):
                return _rust_str(v) + ".to_string()"
            if isinstance(v, int):
                return f"{v}i64"
            return f"{v}f64"
        if t == "StringLit":
            if all(kind == "lit" for kind, _ in e.parts):
                text = "".join(val for _, val in e.parts)
                return _rust_str(text) + ".to_string()"
            fmt, fargs = self._format(e)
            return f"format!({_rust_str(fmt)}{fargs})"
        if t == "Identifier":
            # globale (se non oscurato da un locale/param in scope) -> getter
            if e.name in getattr(self, "globals", {}) and e.name not in self.cur_types:
                return f"__get_{e.name}()"
            if e.name in getattr(self, "ref_params", {}):
                return f"(*{e.name})"   # collezione ricevuta per riferimento
            return e.name
        if t == "Unary":
            # in Rust `!` è sia il NOT booleano sia il NOT bit a bit (su interi)
            sym = "!" if e.op in ("not", "~") else "-"
            return f"({sym}({self.expr(e.operand)}))"
        if t == "Binary":
            if e.op == "**":
                # esponente: se uno dei due è float → powf, interi → potenza verificata
                lt = self._type_of(e.left, self.cur_types)
                if lt == "float" or self._type_of(e.right, self.cur_types) == "float":
                    return f"(({self.expr(e.left)}) as f64).powf(({self.expr(e.right)}) as f64)"
                return f"__lx_pow({self.expr(e.left)}, {self.expr(e.right)})"
            if e.op == "+" and (self._is_string_expr(e.left) or self._is_string_expr(e.right)):
                return f'format!("{{}}{{}}", {self.expr(e.left)}, {self.expr(e.right)})'
            # int e float misti (anche nei confronti): l'intero diventa float
            if {self._type_of(e.left, self.cur_types), self._type_of(e.right, self.cur_types)} == {"int", "float"}:
                return f"({self._coerce(e.left, 'float')} {e.op} {self._coerce(e.right, 'float')})"
            return f"({self.expr(e.left)} {e.op} {self.expr(e.right)})"
        if t == "Logical":
            return f"({self.expr(e.left)} {'&&' if e.op == 'and' else '||'} {self.expr(e.right)})"
        if t == "ListLit":
            if not e.elements:
                raise LogyxError(
                    "il transpiler v0 non deduce il tipo di una lista vuota; "
                    "usa una lista con almeno un elemento"
                )
            # da variabile: copia; con un float nella lista gli interi diventano float
            if self._elems_type(e.elements) == "float":
                return "vec![" + ", ".join(self._coerce(x, "float") for x in e.elements) + "]"
            return "vec![" + ", ".join(self._arg(x) for x in e.elements) + "]"
        if t == "SetLit":
            if not e.elements:
                raise LogyxError(
                    "il transpiler v0 non deduce il tipo di un insieme vuoto; "
                    "usa un insieme con almeno un elemento"
                )
            name = f"__set{self._tmp}"
            self._tmp += 1
            inserts = " ".join(f"{name}.insert({self._arg(x)});" for x in e.elements)
            return f"{{ let mut {name} = std::collections::BTreeSet::new(); {inserts} {name} }}"
        if t == "Comprehension":
            iter_rust, elem_ty = self._comp_iter(e.iterable)
            prev = self.cur_types.get(e.var, _MISSING)
            if elem_ty is not None:
                self.cur_types[e.var] = elem_ty
            body = self.expr(e.expr)
            cond_rust = self.expr(e.cond) if e.cond is not None else None
            if prev is _MISSING:
                self.cur_types.pop(e.var, None)
            else:
                self.cur_types[e.var] = prev
            push = (f"if {cond_rust} {{ __comp.push({body}); }}"
                    if cond_rust is not None else f"__comp.push({body});")
            return (f"{{ let mut __comp = Vec::new(); "
                    f"for {e.var} in {iter_rust} {{ {push} }} __comp }}")
        if t == "TupleLit":
            return "(" + ", ".join(self._arg(x) for x in e.elements) + ")"
        if t == "Ternary":
            # i rami presi da una variabile si copiano (altrimenti la sorgente verrebbe "mossa")
            return (f"(if ({self.expr(e.cond)}) {{ {self._arg(e.then)} }} "
                    f"else {{ {self._arg(e.els)} }})")
        if t == "In":
            coll_ty = self._type_of(e.coll, self.cur_types)
            kinds = getattr(self, "kinds", {})
            is_map = (type(e.coll).__name__ == "MapLit"
                      or (isinstance(e.coll, N.Identifier) and kinds.get(e.coll.name) == "map"))
            is_set = (type(e.coll).__name__ == "SetLit"
                      or (isinstance(e.coll, N.Identifier) and kinds.get(e.coll.name) == "set"))
            c, x = self.expr(e.coll), self.expr(e.item)
            if coll_ty == "string":
                return f"(({c}).contains(({x}).as_str()))"
            if is_map:
                return f"(({c}).contains_key(&({x})))"
            if is_set:
                return f"(({c}).contains(&({x})))"
            return f"(({c}).iter().any(|__e| *__e == ({x})))"
        if t == "MapLit":
            if not e.pairs:
                raise LogyxError(
                    "il transpiler v0 non deduce il tipo di una mappa vuota; "
                    "usa una mappa con almeno una coppia"
                )
            name = f"__m{self._tmp}"
            self._tmp += 1
            inserts = " ".join(
                f"{name}.insert({self._arg(k)}, {self._arg(v)});" for k, v in e.pairs
            )
            return f"{{ let mut {name} = std::collections::HashMap::new(); {inserts} {name} }}"
        if t == "Try":
            return f"({self.expr(e.operand)})?"
        if t == "Index":
            if isinstance(e.target, N.Identifier) and getattr(self, "kinds", {}).get(e.target.name) == "map":
                # chiave assente → errore di esecuzione con la chiave
                self.uses_show = True
                return (f"{{ let __k = {self._arg(e.index)}; match {self.expr(e.target)}.get(&__k) "
                        '{ Some(__v) => __v.clone(), None => __lx_fail(format!("chiave non presente: {}", '
                        "__k.lx())) } }")
            # indicizzazione di stringa: s[i] → il carattere come stringa di 1
            if self._type_of(e.target, self.cur_types) == "string":
                return f"__lx_char(&({self.expr(e.target)}), {self.expr(e.index)})"
            return (f"{{ let __v = &({self.expr(e.target)}); "
                    f"__v[__lx_idx({self.expr(e.index)}, __v.len())].clone() }}")
        if t == "Field":
            # variante di enum senza payload: Nome.Variante -> Nome::Variante
            if isinstance(e.target, N.Identifier) and e.target.name in getattr(self, "enums", {}):
                if any(v[0] == e.name for v in self.enums[e.target.name]):
                    return f"{e.target.name}::{e.name}"
            return f"{self.expr(e.target)}.{e.name}.clone()"
        if t == "Call":
            # costruzione di variante enum con payload: E.Var(args) -> E::Var(args)
            if (isinstance(e.callee, N.Field) and isinstance(e.callee.target, N.Identifier)
                    and e.callee.target.name in getattr(self, "enums", {})
                    and any(v[0] == e.callee.name for v in self.enums[e.callee.target.name])):
                vals = ", ".join(self._arg(a) for a in e.args)
                return f"{e.callee.target.name}::{e.callee.name}({vals})"
            if isinstance(e.callee, N.Identifier) and e.callee.name in getattr(self, "records", {}):
                return self._make_record_expr(e.callee.name, e.args)
            if isinstance(e.callee, N.Identifier):
                nm = e.callee.name
                # builtin aggiunti con l'audit di completezza (una funzione del programma
                # con lo stesso nome ha la precedenza)
                if not self._is_user_fn(nm):
                    gen = self._extra_builtin(nm, e.args)
                    if gen is not None:
                        return gen
                if nm == "print":
                    raise LogyxError("usa print come istruzione, non dentro un'espressione")
                if nm == "push":
                    raise LogyxError("usa push come istruzione, non dentro un'espressione")
                if nm == "remove":
                    raise LogyxError("usa remove come istruzione, non dentro un'espressione")
                if nm == "len":
                    if len(e.args) != 1:
                        raise LogyxError("len accetta un solo argomento")
                    # stringa → numero di CARATTERI (come s[i] e l'interprete), non di byte
                    if self._type_of(e.args[0], self.cur_types) == "string":
                        return f"(({self.expr(e.args[0])}).chars().count() as i64)"
                    return f"(({self.expr(e.args[0])}).len() as i64)"
                if nm == "str":
                    if len(e.args) != 1:
                        raise LogyxError("str accetta un solo argomento")
                    return f'format!("{{}}", {self._show(e.args[0])})'
                if nm in ("int", "float"):
                    if len(e.args) != 1:
                        raise LogyxError(f"{nm} accetta un solo argomento")
                    at = self._type_of(e.args[0], self.cur_types)
                    ex = self.expr(e.args[0])
                    rust_ty, default = ("i64", "0") if nm == "int" else ("f64", "0.0")
                    if at in ("int", "float"):
                        return f"(({ex}) as {rust_ty})"
                    return f"({ex}).trim().parse::<{rust_ty}>().unwrap_or({default})"
                if nm == "abs":
                    if len(e.args) != 1:
                        raise LogyxError("abs accetta un solo argomento")
                    return f"({self.expr(e.args[0])}).abs()"
                if nm in ("min", "max"):
                    if len(e.args) != 2:
                        raise LogyxError(f"{nm} accetta due argomenti")
                    ta = self._type_of(e.args[0], self.cur_types)
                    tb = self._type_of(e.args[1], self.cur_types)
                    if "float" in (ta, tb):
                        # int e float misti: si confronta (e si restituisce) come float
                        return f"(({self.expr(e.args[0])}) as f64).{nm}(({self.expr(e.args[1])}) as f64)"
                    return f"({self.expr(e.args[0])}).{nm}({self.expr(e.args[1])})"
                if nm in ("upper", "lower"):
                    if len(e.args) != 1:
                        raise LogyxError(f"{nm} accetta un solo argomento")
                    method = "to_uppercase" if nm == "upper" else "to_lowercase"
                    return f"({self.expr(e.args[0])}).{method}()"
                if nm == "contains":
                    if len(e.args) != 2:
                        raise LogyxError("contains accetta due argomenti: contains(lista, valore)")
                    return f"({self.expr(e.args[0])}).contains(&({self.expr(e.args[1])}))"
                if nm == "has":
                    if len(e.args) != 2:
                        raise LogyxError("has accetta due argomenti: has(mappa, chiave)")
                    return f"({self.expr(e.args[0])}).contains_key(&({self.expr(e.args[1])}))"
                if nm == "keys":
                    if len(e.args) != 1:
                        raise LogyxError("keys accetta un solo argomento: keys(mappa)")
                    return ("{ let mut __k: Vec<_> = (" + self.expr(e.args[0])
                            + ").keys().cloned().collect(); __k.sort(); __k }")
                if nm == "values":
                    if len(e.args) != 1:
                        raise LogyxError("values accetta un solo argomento: values(mappa)")
                    return ("{ let __m = &(" + self.expr(e.args[0]) + "); "
                            "let mut __k: Vec<_> = __m.keys().cloned().collect(); __k.sort(); "
                            "__k.iter().map(|__x| __m.get(__x).unwrap().clone()).collect::<Vec<_>>() }")
                if nm == "trim":
                    if len(e.args) != 1:
                        raise LogyxError("trim accetta un solo argomento")
                    return f"({self.expr(e.args[0])}).trim().to_string()"
                if nm == "read_file":
                    if len(e.args) != 1:
                        raise LogyxError("read_file accetta un solo argomento: read_file(percorso)")
                    return f"std::fs::read_to_string(&({self.expr(e.args[0])})).unwrap_or_default()"
                if nm == "write_file":
                    if len(e.args) != 2:
                        raise LogyxError("write_file accetta due argomenti: write_file(percorso, testo)")
                    return f"std::fs::write(&({self.expr(e.args[0])}), &({self.expr(e.args[1])})).is_ok()"
                if nm == "file_exists":
                    if len(e.args) != 1:
                        raise LogyxError("file_exists accetta un solo argomento: file_exists(percorso)")
                    return f"std::path::Path::new(&({self.expr(e.args[0])})).exists()"
                if nm == "read_line":
                    if e.args:
                        raise LogyxError("read_line non accetta argomenti")
                    return ("{ let mut __s = String::new(); let _ = std::io::stdin().read_line(&mut __s); "
                            "__s.trim_end_matches(|c| c == '\\n' || c == '\\r').to_string() }")
                if nm == "read_all":
                    if e.args:
                        raise LogyxError("read_all non accetta argomenti")
                    return ("{ use std::io::Read; let mut __s = String::new(); "
                            "let _ = std::io::stdin().read_to_string(&mut __s); __s }")
                if nm == "env":
                    if len(e.args) != 1:
                        raise LogyxError("env accetta un solo argomento: env(nome)")
                    return f"std::env::var(&({self.expr(e.args[0])})).unwrap_or_default()"
                if nm == "args":
                    if e.args:
                        raise LogyxError("args non accetta argomenti")
                    return "std::env::args().skip(1).collect::<Vec<String>>()"
                if nm == "pow":
                    if len(e.args) != 2:
                        raise LogyxError("pow accetta due argomenti: pow(base, esponente)")
                    # float → powf; interi → potenza verificata (overflow, esponente negativo)
                    if "float" in (self._type_of(e.args[0], self.cur_types),
                                   self._type_of(e.args[1], self.cur_types)):
                        return f"(({self.expr(e.args[0])}) as f64).powf(({self.expr(e.args[1])}) as f64)"
                    return f"__lx_pow({self.expr(e.args[0])}, {self.expr(e.args[1])})"
                if nm == "sum":
                    if len(e.args) != 1:
                        raise LogyxError("sum accetta un solo argomento")
                    return f"({self.expr(e.args[0])}).iter().sum::<i64>()"
                if nm in ("floor", "ceil"):
                    if len(e.args) != 1:
                        raise LogyxError(f"{nm} accetta un solo argomento")
                    return f"(({self.expr(e.args[0])}) as f64).{nm}() as i64"
                if nm == "sqrt":
                    if len(e.args) != 1:
                        raise LogyxError("sqrt accetta un solo argomento")
                    return f"(({self.expr(e.args[0])}) as f64).sqrt()"
                if nm in ("sin", "cos", "tan", "exp"):
                    if len(e.args) != 1:
                        raise LogyxError(f"{nm} accetta un solo argomento")
                    return f"(({self.expr(e.args[0])}) as f64).{nm}()"
                if nm == "log":
                    if len(e.args) != 1:
                        raise LogyxError("log accetta un solo argomento (ln)")
                    return f"(({self.expr(e.args[0])}) as f64).ln()"
                if nm == "log10":
                    if len(e.args) != 1:
                        raise LogyxError("log10 accetta un solo argomento")
                    return f"(({self.expr(e.args[0])}) as f64).log10()"
                if nm == "pi":
                    if len(e.args) != 0:
                        raise LogyxError("pi non accetta argomenti")
                    return "std::f64::consts::PI"
                if nm == "e":
                    if len(e.args) != 0:
                        raise LogyxError("e non accetta argomenti")
                    return "std::f64::consts::E"
                if nm == "round":
                    if len(e.args) != 1:
                        raise LogyxError("round accetta un solo argomento")
                    return f"(({self.expr(e.args[0])}) as f64).round() as i64"
                if nm == "slice":
                    if len(e.args) != 3:
                        raise LogyxError("slice accetta tre argomenti: slice(lista, inizio, fine)")
                    return (f"__lx_slice(&({self.expr(e.args[0])}), {self.expr(e.args[1])}, "
                            f"{self.expr(e.args[2])})")
                if nm == "random":
                    if len(e.args) != 0:
                        raise LogyxError("random non accetta argomenti")
                    self.deps["rand"] = '"0.8"'
                    return "rand::random::<f64>()"
                if nm == "index_of":
                    if len(e.args) != 2:
                        raise LogyxError("index_of accetta due argomenti: index_of(stringa, sottostringa)")
                    # indice in CARATTERI (non byte): coerente con s[i]/substring
                    return (f"{{ let __s = &({self.expr(e.args[0])}); "
                            f"__s.find(({self.expr(e.args[1])}).as_str())"
                            ".map(|i| __s[..i].chars().count() as i64).unwrap_or(-1i64) }")
                if nm == "matches":
                    if len(e.args) != 2:
                        raise LogyxError("matches accetta due argomenti: matches(stringa, pattern)")
                    self.deps["regex"] = '"1"'
                    return (f"regex::Regex::new(({self.expr(e.args[1])}).as_str()).unwrap()"
                            f".is_match(({self.expr(e.args[0])}).as_str())")
                if nm == "substring":
                    if len(e.args) != 3:
                        raise LogyxError("substring accetta tre argomenti: substring(stringa, inizio, fine)")
                    # indici in CARATTERI (non byte), limiti riportati nell'intervallo valido
                    return f"__lx_substr(&({self.expr(e.args[0])}), {self.expr(e.args[1])}, {self.expr(e.args[2])})"
                if nm == "split":
                    if len(e.args) != 2:
                        raise LogyxError("split accetta due argomenti: split(stringa, separatore)")
                    # separatore vuoto → lista dei caratteri
                    return f"__lx_split(&({self.expr(e.args[0])}), &({self.expr(e.args[1])}))"
                if nm == "join":
                    if len(e.args) != 2:
                        raise LogyxError("join accetta due argomenti: join(lista, separatore)")
                    return f"({self.expr(e.args[0])}).join(({self.expr(e.args[1])}).as_str())"
                if nm == "replace":
                    if len(e.args) != 3:
                        raise LogyxError("replace accetta tre argomenti: replace(stringa, da, a)")
                    return (f"({self.expr(e.args[0])}).replace(({self.expr(e.args[1])}).as_str(), "
                            f"({self.expr(e.args[2])}).as_str())")
                if nm == "to_json":
                    if len(e.args) != 1:
                        raise LogyxError("to_json accetta un solo argomento")
                    ta = self._json_type_of(e.args[0])
                    if not ta:
                        raise LogyxError("to_json: non riesco a dedurre il tipo dell'argomento")
                    self.uses_json = True
                    return self._json_value(self.expr(e.args[0]), ta)
                if nm in ("starts_with", "ends_with"):
                    if len(e.args) != 2:
                        raise LogyxError(f"{nm} accetta due argomenti: {nm}(stringa, parte)")
                    method = "starts_with" if nm == "starts_with" else "ends_with"
                    return f"({self.expr(e.args[0])}).{method}(({self.expr(e.args[1])}).as_str())"
                if nm == "now":
                    if len(e.args) != 0:
                        raise LogyxError("now non accetta argomenti")
                    return ("(std::time::SystemTime::now()"
                            ".duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64)")
                if nm == "run":
                    if len(e.args) != 1:
                        raise LogyxError("run accetta un solo argomento: run(comando)")
                    return ('match std::process::Command::new("sh").arg("-c")'
                            f'.arg(({self.expr(e.args[0])}).as_str()).output() '
                            '{ Ok(__o) => String::from_utf8_lossy(&__o.stdout).into_owned(), '
                            'Err(_) => String::new() }')
                if nm == "run_code":
                    if len(e.args) != 1:
                        raise LogyxError("run_code accetta un solo argomento: run_code(comando)")
                    return ('std::process::Command::new("sh").arg("-c")'
                            f'.arg(({self.expr(e.args[0])}).as_str()).output()'
                            '.map(|__o| __o.status.code().unwrap_or(-1) as i64).unwrap_or(-1)')
                if nm == "format_date":
                    if len(e.args) != 1:
                        raise LogyxError("format_date accetta un solo argomento (timestamp)")
                    self.deps["chrono"] = '"0.4"'
                    return ("chrono::DateTime::from_timestamp((" + self.expr(e.args[0])
                            + "), 0).unwrap().format(\"%Y-%m-%d %H:%M:%S\").to_string()")
                if nm == "from_json":
                    if len(e.args) != 2:
                        raise LogyxError(
                            "from_json richiede: from_json(testo, tipo), con tipo = int/float/bool/string/Record, [tipo] o {string: tipo}")
                    logyx = self._json_arg_type(e.args[1])
                    if not logyx:
                        raise LogyxError(
                            "from_json: il 2º argomento dev'essere un tipo (int/float/bool/string/Record), [tipo] o {string: tipo}")
                    target = self._rust_json_target(logyx)
                    self.uses_serde = True
                    self.deps["serde"] = '{ version = "1", features = ["derive"] }'
                    self.deps["serde_json"] = '"1"'
                    return f"serde_json::from_str::<{target}>(&({self.expr(e.args[0])})).unwrap()"
                if nm == "db_open":
                    if len(e.args) != 1:
                        raise LogyxError("db_open accetta un solo argomento: db_open(percorso)")
                    self.deps["rusqlite"] = '{ version = "0.31", features = ["bundled"] }'
                    return (f"std::rc::Rc::new(rusqlite::Connection::open"
                            f"(({self.expr(e.args[0])}).as_str()).unwrap())")
                if nm == "db_exec":
                    if len(e.args) != 2:
                        raise LogyxError("db_exec accetta: db_exec(db, sql)")
                    self.deps["rusqlite"] = '{ version = "0.31", features = ["bundled"] }'
                    return (f"(({self.expr(e.args[0])}).execute"
                            f"(({self.expr(e.args[1])}).as_str(), []).unwrap() as i64)")
                if nm == "db_query":
                    if len(e.args) != 3:
                        raise LogyxError("db_query richiede: db_query(db, sql, [Record])")
                    logyx = self._json_arg_type(e.args[2])
                    rec = None
                    if logyx and logyx.startswith("list<") and logyx.endswith(">"):
                        inner = logyx[5:-1]
                        if inner in self.records:
                            rec = inner
                    if rec is None:
                        raise LogyxError("db_query: il 3º argomento dev'essere [NomeRecord]")
                    inits = ", ".join(
                        f"{fname}: row.get({i})?" for i, (fname, _ft) in enumerate(self.records[rec])
                    )
                    self.deps["rusqlite"] = '{ version = "0.31", features = ["bundled"] }'
                    return (f"{{ let __conn = ({self.expr(e.args[0])}).clone(); "
                            f"let mut __st = __conn.prepare(({self.expr(e.args[1])}).as_str()).unwrap(); "
                            f"let __rows = __st.query_map([], |row| Ok({rec} {{ {inits} }})).unwrap(); "
                            f"__rows.map(|__r| __r.unwrap()).collect::<Vec<{rec}>>() }}")
                if nm == "sha256":
                    if len(e.args) != 1:
                        raise LogyxError("sha256 accetta un solo argomento")
                    self.deps["sha2"] = '"0.10"'
                    return ("{ use sha2::{Sha256, Digest}; let mut __h = Sha256::new(); "
                            "__h.update((" + self.expr(e.args[0])
                            + ").as_bytes()); format!(\"{:x}\", __h.finalize()) }")
                if nm == "map":
                    if len(e.args) != 2:
                        raise LogyxError("map accetta due argomenti: map(lista, funzione)")
                    cl = self._lambda_closure(e.args[1], 1, "map(lista, funzione)")
                    return (f"({self.expr(e.args[0])}).iter().cloned().map({cl})"
                            ".collect::<Vec<_>>()")
                if nm == "filter":
                    if len(e.args) != 2:
                        raise LogyxError("filter accetta due argomenti: filter(lista, funzione)")
                    cl = self._lambda_closure(e.args[1], 1, "filter(lista, funzione)")
                    return (f"({self.expr(e.args[0])}).iter().cloned().filter({cl})"
                            ".collect::<Vec<_>>()")
                if nm == "reduce":
                    if len(e.args) != 3:
                        raise LogyxError("reduce accetta tre argomenti: reduce(lista, iniziale, funzione)")
                    cl = self._lambda_closure(e.args[2], 2, "reduce(lista, iniziale, funzione)")
                    return (f"({self.expr(e.args[0])}).iter().cloned()"
                            f".fold({self.expr(e.args[1])}, {cl})")
                if nm == "sort":
                    raise LogyxError("usa sort come istruzione, non dentro un'espressione")
            # chiamata di un valore funzione (variabile di tipo funzione): (*g)(args)
            if isinstance(e.callee, N.Identifier):
                gt = getattr(self, "cur_types", {}).get(e.callee.name)
                if gt and _parse_fn_type(gt) is not None:
                    a = ", ".join(self._arg(x) for x in e.args)
                    return f"(*{e.callee.name})({a})"
            # chiamata a funzione definita: args a parametro funzione -> valori funzione
            if isinstance(e.callee, N.Identifier):
                ptypes = getattr(self, "param_types", {}).get(e.callee.name)
                if ptypes is not None:
                    order = list(ptypes.keys())
                    # varargs: l'ultimo parametro raccoglie gli argomenti in coda in un vec![…]
                    if getattr(self, "variadic", {}).get(e.callee.name):
                        fixed = len(order) - 1
                        if len(e.args) < fixed:
                            raise LogyxError(
                                f"la funzione '{e.callee.name}' attende almeno {fixed} "
                                f"argomenti, ricevuti {len(e.args)}"
                            )
                        parts = []
                        for i in range(fixed):
                            expected = ptypes.get(order[i])
                            if expected and _parse_fn_type(expected) is not None:
                                parts.append(self._fn_value_arg(e.args[i], expected))
                            else:
                                parts.append(self._arg_for(e.callee.name, i, e.args[i], expected))
                        rest = ", ".join(self._arg(a) for a in e.args[fixed:])
                        # il parametro varargs è una lista: per riferimento come le altre
                        m = self.param_modes.get(e.callee.name, [])
                        pre = {1: "&", 2: "&mut "}.get(m[fixed] if fixed < len(m) else 0, "")
                        parts.append(f"{pre}vec![{rest}]")
                        return f"{e.callee.name}({', '.join(parts)})"
                    # argomenti mancanti in coda -> riempiti con i valori di default
                    full = list(e.args)
                    defs = getattr(self, "param_defaults", {}).get(e.callee.name, [])
                    if len(full) < len(order):
                        for d in defs[len(full):]:
                            if d is None:
                                break
                            full.append(d)
                    parts = []
                    for i, arg in enumerate(full):
                        expected = ptypes.get(order[i]) if i < len(order) else None
                        if expected and _parse_fn_type(expected) is not None:
                            parts.append(self._fn_value_arg(arg, expected))
                        else:
                            parts.append(self._arg_for(e.callee.name, i, arg, expected))
                    return f"{e.callee.name}({', '.join(parts)})"
            args = ", ".join(self._arg(a) for a in e.args)
            return f"{self.expr(e.callee)}({args})"
        raise LogyxError(f"espressione non supportata dal transpiler v0: {t}")

    def _fn_value_arg(self, arg, fn_type):
        ptypes, _ret = _parse_fn_type(fn_type)
        rust_ty = self.ty(fn_type)
        if type(arg).__name__ == "Lambda":
            if len(arg.params) != len(ptypes):
                raise LogyxError(
                    f"la lambda ha {len(arg.params)} parametri, ma il tipo funzione ne richiede {len(ptypes)}"
                )
            saved = dict(self.cur_types)
            rp = []
            for p, pt in zip(arg.params, ptypes):
                self.cur_types[p] = pt
                rp.append(f"{p}: {self.ty(pt)}")
            b = self.expr(arg.body)
            self.cur_types = saved
            return f"(std::rc::Rc::new(move |{', '.join(rp)}| {b}) as {rust_ty})"
        if isinstance(arg, N.Identifier):
            vt = getattr(self, "cur_types", {}).get(arg.name)
            if vt and _parse_fn_type(vt) is not None:
                return f"{arg.name}.clone()"
            return f"(std::rc::Rc::new({arg.name}) as {rust_ty})"
        raise LogyxError("per un parametro di tipo funzione serve una lambda o il nome di una funzione")
