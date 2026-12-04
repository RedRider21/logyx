// Copyright (C) 2026 Daniele Deplano (RedRider21)
// SPDX-License-Identifier: AGPL-3.0-or-later
//! Backend: genera codice Rust dall'AST. Porting di `prototype/logyx/rustgen.py`.
//!
//! Supporta un sottoinsieme tipizzato: funzioni, aritmetica, confronti, logica,
//! stringhe e concatenazione, if/while/for (range e liste), ricorsione, liste e
//! mappe di scalari, moduli e gestione errori (`fail`/`?`/`match` -> Result).
//! I tipi di ritorno e dei parametri sono dedotti dall'uso.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::error::LogyxError;

type R<T> = Result<T, LogyxError>;

/// Firma di una funzione esportabile verso WASM (tipi numerici).
pub struct ExportSig {
    pub name: String,
    pub params: Vec<(String, String)>, // (nome, tipo Logyx: "int"/"float"/"bool"/"string")
    pub ret: String,                   // tipo Logyx
}

fn ty(t: &str) -> R<&'static str> {
    match t {
        "int" => Ok("i64"),
        "float" => Ok("f64"),
        "bool" => Ok("bool"),
        "string" => Ok("String"),
        other => Err(LogyxError::new(format!(
            "tipo non supportato dal backend: '{}'",
            other
        ))),
    }
}

/// Se `t` è un tipo lista `[T]`, ritorna `T`.
fn list_inner(t: &str) -> Option<&str> {
    t.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
}

/// Se `t` è un tipo mappa `{K: V}`, ritorna `(K, V)` (divisi sul primo ':').
fn map_inner(t: &str) -> Option<(&str, &str)> {
    let inner = t.strip_prefix('{').and_then(|s| s.strip_suffix('}'))?;
    let ci = inner.find(':')?;
    Some((inner[..ci].trim(), inner[ci + 1..].trim()))
}

/// Se `t` è un tipo tupla `(T1, T2, …)` (≥2 elementi), ritorna i tipi componenti,
/// dividendo sui soli ',' al livello più esterno. `None` altrimenti.
fn tuple_parts(t: &str) -> Option<Vec<String>> {
    let inner = t.strip_prefix('(').and_then(|s| s.strip_suffix(')'))?;
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, c) in inner.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(inner[start..].trim().to_string());
    if parts.len() < 2 {
        return None;
    }
    Some(parts)
}

fn rust_str_lit(s: &str) -> String {
    // {:?} produce una stringa Rust valida (virgolette ed escape corretti).
    format!("{:?}", s)
}

/// Rappresentazione testuale di un valore, identica nei tre backend (print, str,
/// interpolazione): liste `[a, b]`, mappe `{k: v}` con chiavi ordinate, insiemi
/// `{a, b}` ordinati, tuple `(a, b)`, record `Nome(campo: v)`, enum `Tipo.Variante`.
/// Supporto di esecuzione, identico nei tre backend: gli errori di esecuzione escono
/// come `Errore: <motivo>` (stderr, codice 1) invece che come panico di Rust; gli
/// interi sono verificati (overflow, divisione per zero, scorrimenti, esponenti);
/// gli indici fuori dai limiti danno un errore con indice e lunghezza.
const RT_HELPER: &str = r#"#[allow(dead_code)]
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
}"#;

const SHOW_HELPER: &str = r#"trait LxShow { fn lx(&self) -> String; }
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
}"#;

const JSON_HELPER: &str = r#"fn __json_str(s: &str) -> String {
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
}"#;

/// `main` per il comando `render`: rende la route del percorso passato come argomento.
const RENDER_MAIN: &str = r#"fn main() {
    __lx_hook_exit();
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).map(|s| s.as_str()).unwrap_or("/");
    match __render_path(path) {
        Some((body, _ct)) => println!("{}", body),
        None => { eprintln!("nessuna route per '{}'", path); std::process::exit(1); }
    }
}"#;

/// `main` per il server HTTP (Fase 2b, crate `tiny_http`): la porta è l'argomento (default 8080).
const SERVER_MAIN: &str = r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    let port = args.get(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(8080);
    let addr = format!("127.0.0.1:{}", port);
    let server = tiny_http::Server::http(addr.as_str()).unwrap();
    // un errore in una route non ferma il server: si registra e si risponde 500
    std::panic::set_hook(Box::new(|info| {
        eprintln!("Errore: {}", __lx_panic_msg(info.payload()));
    }));
    eprintln!("Logyx in ascolto su http://{}", addr);
    for req in server.incoming_requests() {
        let path = req.url().split('?').next().unwrap_or("/").to_string();
        match std::panic::catch_unwind(|| __render_path(&path)) {
            Ok(Some((body, ct))) => {
                let h = tiny_http::Header::from_bytes(&b"Content-Type"[..], ct.as_bytes()).unwrap();
                let _ = req.respond(tiny_http::Response::from_string(body).with_header(h));
            }
            Ok(None) => {
                let _ = req.respond(tiny_http::Response::from_string("not found").with_status_code(404));
            }
            Err(_) => {
                let _ = req.respond(tiny_http::Response::from_string("errore interno").with_status_code(500));
            }
        }
    }
}"#;

/// Helper per il render HTML server-side (Fase 2): escaping e display identici al prototipo.
const HTML_HELPER: &str = r#"fn __html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn __disp_float(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 { format!("{}", x as i64) } else { format!("{}", x) }
}"#;

/// Da un tipo funzione "fn(T1,T2)->R" estrae (["T1","T2"], "R"). None se non è un tipo funzione.
fn parse_fn_type(t: &str) -> Option<(Vec<String>, String)> {
    let rest = t.strip_prefix("fn(")?;
    let close = rest.find(")->")?;
    let params_str = &rest[..close];
    let ret = rest[close + 3..].to_string();
    let params = if params_str.is_empty() {
        Vec::new()
    } else {
        params_str.split(',').map(|s| s.trim().to_string()).collect()
    };
    Some((params, ret))
}

fn binop_sym(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "**", // non usato: Pow è generato a parte (pow/powf)
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
    }
}

fn is_cmp(op: &BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    )
}

/// I caratteri `chars[i..]` iniziano con `lit`?
fn slice_starts_with(chars: &[char], i: usize, lit: &str) -> bool {
    let want: Vec<char> = lit.chars().collect();
    if i + want.len() > chars.len() {
        return false;
    }
    want.iter().enumerate().all(|(k, ch)| chars[i + k] == *ch)
}

/// Parsa una singola espressione Logyx da sorgente (per le interpolazioni dei template).
fn parse_expr_src(src: &str) -> R<Expr> {
    let toks = crate::lexer::Lexer::new(src, "<template>").tokenize()?;
    let mut p = crate::parser::Parser::new(toks, "<template>".to_string());
    p.parse_expression()
}

fn stringish(e: &Expr) -> bool {
    match e {
        Expr::Str(_) => true,
        Expr::Binary { op: BinOp::Add, left, right } => stringish(left) || stringish(right),
        _ => false,
    }
}

/// Raccoglie (nome, argomenti) di ogni chiamata a `fname` nelle istruzioni (funzioni
/// annidate escluse); con `fname` vuoto raccoglie tutte le chiamate a funzioni nominate.
fn calls_in_stmts<'a>(stmts: &'a [Stmt], fname: &str, out: &mut Vec<(&'a str, &'a [Expr], Option<&'a Expr>)>) {
    for s in stmts {
        match s {
            Stmt::Decl { value, .. } | Stmt::Destructure { value, .. } => calls_in_expr(value, fname, out),
            Stmt::Assign { target, value } => {
                calls_in_expr(target, fname, out);
                calls_in_expr(value, fname, out);
            }
            Stmt::Expr(e) | Stmt::Fail(e) | Stmt::Respond(e) => calls_in_expr(e, fname, out),
            Stmt::Return(v) => {
                if let Some(e) = v {
                    calls_in_expr(e, fname, out);
                }
            }
            Stmt::If { cond, then_block, else_block } => {
                calls_in_expr(cond, fname, out);
                calls_in_stmts(then_block, fname, out);
                if let Some(b) = else_block {
                    calls_in_stmts(b, fname, out);
                }
            }
            Stmt::While { cond, body } => {
                calls_in_expr(cond, fname, out);
                calls_in_stmts(body, fname, out);
            }
            Stmt::For { iterable, body, .. } => {
                calls_in_expr(iterable, fname, out);
                calls_in_stmts(body, fname, out);
            }
            Stmt::Match { subject, ok_block, err_block, .. } => {
                calls_in_expr(subject, fname, out);
                calls_in_stmts(ok_block, fname, out);
                calls_in_stmts(err_block, fname, out);
            }
            Stmt::MatchValue { subject, cases, else_block } => {
                calls_in_expr(subject, fname, out);
                for (p, b) in cases {
                    calls_in_expr(p, fname, out);
                    calls_in_stmts(b, fname, out);
                }
                if let Some(b) = else_block {
                    calls_in_stmts(b, fname, out);
                }
            }
            Stmt::MatchEnum { subject, cases, else_block } => {
                calls_in_expr(subject, fname, out);
                for c in cases {
                    calls_in_stmts(&c.block, fname, out);
                }
                if let Some(b) = else_block {
                    calls_in_stmts(b, fname, out);
                }
            }
            Stmt::Break | Stmt::Continue | Stmt::Func(_) | Stmt::Render { .. } | Stmt::Line(_) => {}
        }
    }
}

fn calls_in_expr<'a>(e: &'a Expr, fname: &str, out: &mut Vec<(&'a str, &'a [Expr], Option<&'a Expr>)>) {
    match e {
        Expr::Call { callee, args } => {
            if let Expr::Ident(n) = &**callee {
                if fname.is_empty() || n == fname {
                    out.push((n.as_str(), args, None));
                }
            }
            // chiamata di metodo x.m(args): raccolta solo nella modalità "tutte le chiamate"
            if let Expr::Field { target, name } = &**callee {
                if fname.is_empty() {
                    out.push((name.as_str(), args, Some(&**target)));
                }
            }
            calls_in_expr(callee, fname, out);
            for a in args {
                calls_in_expr(a, fname, out);
            }
        }
        Expr::Unary { operand, .. } => calls_in_expr(operand, fname, out),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            calls_in_expr(left, fname, out);
            calls_in_expr(right, fname, out);
        }
        Expr::Index { target, index } => {
            calls_in_expr(target, fname, out);
            calls_in_expr(index, fname, out);
        }
        Expr::Field { target, .. } => calls_in_expr(target, fname, out),
        Expr::List(xs) | Expr::Set(xs) | Expr::Tuple(xs) => {
            for x in xs {
                calls_in_expr(x, fname, out);
            }
        }
        Expr::Map(ps) => {
            for (k, v) in ps {
                calls_in_expr(k, fname, out);
                calls_in_expr(v, fname, out);
            }
        }
        Expr::Comprehension { expr, iterable, cond, .. } => {
            calls_in_expr(expr, fname, out);
            calls_in_expr(iterable, fname, out);
            if let Some(c) = cond {
                calls_in_expr(c, fname, out);
            }
        }
        Expr::Ternary { cond, then, els } => {
            calls_in_expr(cond, fname, out);
            calls_in_expr(then, fname, out);
            calls_in_expr(els, fname, out);
        }
        Expr::In { item, coll } => {
            calls_in_expr(item, fname, out);
            calls_in_expr(coll, fname, out);
        }
        Expr::Try(inner) => calls_in_expr(inner, fname, out),
        Expr::Lambda { body, .. } => calls_in_expr(body, fname, out),
        Expr::Str(parts) => {
            for p in parts {
                if let StrPart::Expr(x) = p {
                    calls_in_expr(x, fname, out);
                }
            }
        }
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Nil | Expr::Ident(_) => {}
    }
}

/// Errore per la riassegnazione di un parametro collezione (stesso testo nei tre backend).
fn param_riassegnato(name: &str) -> LogyxError {
    LogyxError::new(format!(
        "non si può riassegnare il parametro '{name}': è la collezione passata dal chiamante \
         (le funzioni lavorano sulla stessa collezione); usa una variabile nuova"
    ))
}

/// Un tipo collezione (lista, mappa, insieme): passa alle funzioni per riferimento.
fn is_collection(t: &str) -> bool {
    list_inner(t).is_some() || map_inner(t).is_some() || t.starts_with("set<")
}

/// Nome Rust di una funzione: un metodo "Tipo.nome" diventa `Tipo__nome`.
fn rust_fn(name: &str) -> String {
    name.replace('.', "__")
}

/// Nome Rust di una variabile: `self` (parola riservata di Rust) diventa `__self`.
fn rust_var(name: &str) -> String {
    if name == "self" {
        "__self".to_string()
    } else {
        name.to_string()
    }
}

/// Variabile alla radice di un bersaglio di assegnazione (`p.x`, `xs[i].y` → p, xs).
fn target_root(e: &Expr) -> Option<&str> {
    match e {
        Expr::Ident(n) => Some(n),
        Expr::Index { target, .. } | Expr::Field { target, .. } => target_root(target),
        _ => None,
    }
}

/// C'è un'assegnazione a un elemento o a un campo di `name` (`name[i] = v`, `name.x = v`)?
fn index_assigned(stmts: &[Stmt], name: &str) -> bool {
    stmts.iter().any(|s| match s {
        Stmt::Assign { target: t @ (Expr::Index { .. } | Expr::Field { .. }), .. } => {
            target_root(t) == Some(name)
        }
        Stmt::If { then_block, else_block, .. } => {
            index_assigned(then_block, name) || else_block.as_ref().map_or(false, |b| index_assigned(b, name))
        }
        Stmt::While { body, .. } | Stmt::For { body, .. } => index_assigned(body, name),
        Stmt::Match { ok_block, err_block, .. } => {
            index_assigned(ok_block, name) || index_assigned(err_block, name)
        }
        Stmt::MatchValue { cases, else_block, .. } => {
            cases.iter().any(|(_, b)| index_assigned(b, name))
                || else_block.as_ref().map_or(false, |b| index_assigned(b, name))
        }
        Stmt::MatchEnum { cases, else_block, .. } => {
            cases.iter().any(|c| index_assigned(&c.block, name))
                || else_block.as_ref().map_or(false, |b| index_assigned(b, name))
        }
        _ => false,
    })
}

/// Registra il tipo di un locale: se riceve sia interi sia float diventa float
/// (promozione automatica, come in Python/JavaScript).
fn unify_local(types: &mut HashMap<String, Option<String>>, name: &str, t: String) {
    match types.get(name).cloned().flatten() {
        Some(old) if (old == "int" && t == "float") || (old == "float" && t == "int") => {
            types.insert(name.to_string(), Some("float".to_string()));
        }
        Some(_) => {}
        None => {
            types.insert(name.to_string(), Some(t));
        }
    }
}

/// Simbolo Logyx di un operatore binario (per i messaggi d'errore).
fn binop_logyx(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
    }
}

fn value_kind(e: &Expr) -> Option<&'static str> {
    match e {
        Expr::List(_) => Some("list"),
        Expr::Comprehension { .. } => Some("list"),
        Expr::Map(_) => Some("map"),
        Expr::Set(_) => Some("set"),
        // builtin che restituiscono un insieme o una lista
        Expr::Call { callee, .. } => match &**callee {
            Expr::Ident(n) if matches!(n.as_str(), "union" | "intersect" | "difference") => Some("set"),
            Expr::Ident(n) if matches!(n.as_str(), "range" | "list_dir") => Some("list"),
            _ => None,
        },
        _ => None,
    }
}

fn resolve_ev(ev: &HashSet<String>) -> Option<String> {
    // priorità: string > float > int/num > bool
    if ev.contains("string") {
        return Some("string".into());
    }
    if ev.contains("float") {
        return Some("float".into());
    }
    if ev.contains("int") || ev.contains("num") {
        return Some("int".into());
    }
    if ev.contains("bool") {
        return Some("bool".into());
    }
    None
}

pub struct Codegen {
    ptype: HashMap<String, HashMap<String, Option<String>>>,
    param_order: HashMap<String, Vec<String>>,
    defaults: HashMap<String, Vec<Option<Expr>>>,
    variadic: HashMap<String, bool>, // la funzione ha l'ultimo parametro varargs?
    rets: HashMap<String, Option<String>>,
    fallible: HashMap<String, bool>,
    records: HashMap<String, Vec<(String, String)>>,
    // nome enum -> varianti, ciascuna (nome, tipi del payload posizionale)
    enums: HashMap<String, Vec<(String, Vec<String>)>>,
    tmp: usize,
    cur_fallible: bool,
    cur_ret: Option<String>,
    /// tipi finali dei locali della funzione corrente (int e float misti → float)
    local_final: HashMap<String, Option<String>>,
    /// riga del sorgente dell'istruzione in generazione (0 = sconosciuta)
    cur_line: usize,
    /// funzione (o route) in generazione, per i messaggi d'errore
    cur_fn: String,
    /// interfacce dichiarate: nome → metodi richiesti
    interfaces: HashMap<String, Vec<InterfaceMethod>>,
    /// nomi visibili nel punto in generazione (variabili, parametri, binding)
    visible: HashSet<String>,
    /// controllo dei nomi attivo (dentro il corpo di una funzione o di una route)
    check_scope: bool,
    /// l'espressione in generazione può valere un risultato fallibile (Result)
    result_ok: bool,
    /// modalità dei parametri: 0 per valore, 1 riferimento (`&`), 2 modificabile (`&mut`)
    param_modes: HashMap<String, Vec<u8>>,
    /// parametri collezione della funzione corrente passati per riferimento (nome → modificabile)
    ref_params: HashMap<String, bool>,
    kinds: HashMap<String, String>,
    cur_types: HashMap<String, Option<String>>,
    // Per le variabili lista: tipo JSON dell'elemento (per `to_json`), es. "int" o "Persona".
    list_elem: HashMap<String, String>,
    // Per le variabili mappa: (tipo chiave, tipo valore) JSON (per `to_json`).
    map_val: HashMap<String, (String, String)>,
    uses_json: bool,
    /// usa la rappresentazione testuale di valori non scalari (trait LxShow)
    uses_show: bool,
    uses_serde: bool,
    uses_html: bool,
    /// true = genera un server HTTP (`tiny_http`); false = un binario `render` (default).
    emit_server: bool,
    /// true = destinazione WebAssembly: abilita i builtin DOM (`dom_set`/`dom_get`/`dom_log`).
    wasm: bool,
    /// impostato a true se il programma usa un builtin DOM (serve alla pagina/host WASM).
    pub uses_dom: bool,
    /// variabili e costanti globali (a primo livello): nome -> (tipo Logyx, is_const).
    globals: HashMap<String, (String, bool)>,
    pub deps: HashMap<String, String>,
}

impl Codegen {
    pub fn new() -> Self {
        Codegen {
            ptype: HashMap::new(),
            param_order: HashMap::new(),
            defaults: HashMap::new(),
            variadic: HashMap::new(),
            rets: HashMap::new(),
            fallible: HashMap::new(),
            records: HashMap::new(),
            enums: HashMap::new(),
            tmp: 0,
            cur_fallible: false,
            cur_ret: None,
            local_final: HashMap::new(),
            cur_line: 0,
            cur_fn: String::new(),
            interfaces: HashMap::new(),
            visible: HashSet::new(),
            check_scope: false,
            result_ok: false,
            param_modes: HashMap::new(),
            ref_params: HashMap::new(),
            kinds: HashMap::new(),
            cur_types: HashMap::new(),
            list_elem: HashMap::new(),
            map_val: HashMap::new(),
            uses_json: false,
            uses_show: false,
            uses_serde: false,
            uses_html: false,
            emit_server: false,
            wasm: false,
            uses_dom: false,
            globals: HashMap::new(),
            deps: HashMap::new(),
        }
    }

    /// Abilita la generazione di un server HTTP (`tiny_http`) per le route, invece
    /// del binario `render`. Va impostato prima di `generate`.
    pub fn set_server_mode(&mut self, on: bool) {
        self.emit_server = on;
    }

    pub fn set_wasm_mode(&mut self, on: bool) {
        self.wasm = on;
    }

    /// Funzioni fra `names` con firma interamente numerica (int/float/bool),
    /// esportabili verso WASM senza wasm-bindgen. Da chiamare dopo `generate`.
    /// Funzioni esportabili a WASM: firma fatta di tipi `int|float|bool|string`
    /// (Fase 0 solo numerici; Fase 1 aggiunge `string` via memoria lineare).
    pub fn wasm_exports(&self, names: &[String]) -> Vec<ExportSig> {
        let supported = |t: &str| matches!(t, "int" | "float" | "bool" | "string");
        let mut out = Vec::new();
        for name in names {
            if name == "main" {
                continue;
            }
            let (pt, order) = match (self.ptype.get(name), self.param_order.get(name)) {
                (Some(p), Some(o)) => (p, o),
                _ => continue,
            };
            let ret = match self.rets.get(name) {
                Some(Some(r)) if supported(r) => r.clone(),
                Some(Some(r)) if r == "__void__" => "void".to_string(), // handler DOM senza ritorno
                _ => continue,
            };
            let mut params = Vec::new();
            let mut ok = true;
            for pn in order {
                match pt.get(pn) {
                    Some(Some(t)) if supported(t) => params.push((pn.clone(), t.clone())),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                out.push(ExportSig { name: name.clone(), params, ret });
            }
        }
        out
    }

    /// Tipo Rust di un tipo Logyx (base o nome di record).
    fn rust_type(&self, t: &str) -> R<String> {
        if self.interfaces.contains_key(t) {
            return Ok(format!("std::rc::Rc<dyn {t}>"));
        }
        if self.records.contains_key(t) || self.enums.contains_key(t) {
            return Ok(t.to_string());
        }
        // tipi collezione: lista [T] → Vec<T>, mappa {K: V} → HashMap<K, V>
        if let Some(inner) = list_inner(t) {
            return Ok(format!("Vec<{}>", self.rust_type(inner)?));
        }
        if let Some((k, v)) = map_inner(t) {
            return Ok(format!(
                "std::collections::HashMap<{}, {}>",
                self.rust_type(k)?,
                self.rust_type(v)?
            ));
        }
        if let Some(inner) = t.strip_prefix("set<").and_then(|s| s.strip_suffix('>')) {
            return Ok(format!("std::collections::BTreeSet<{}>", self.rust_type(inner)?));
        }
        if let Some(parts) = tuple_parts(t) {
            let rs: Result<Vec<String>, _> = parts.iter().map(|p| self.rust_type(p)).collect();
            return Ok(format!("({})", rs?.join(", ")));
        }
        if t == "DB" {
            // handle opaco a una connessione SQLite, clonabile (condivide la connessione)
            return Ok("std::rc::Rc<rusqlite::Connection>".to_string());
        }
        if let Some((params, ret)) = parse_fn_type(t) {
            // valore funzione: Rc<dyn Fn(...)> (clonabile → compatibile col clone uniforme)
            let mut rp = Vec::new();
            for p in &params {
                rp.push(self.rust_type(p)?);
            }
            return Ok(format!(
                "std::rc::Rc<dyn Fn({}) -> {}>",
                rp.join(", "),
                self.rust_type(&ret)?
            ));
        }
        Ok(ty(t)?.to_string())
    }

    pub fn generate(&mut self, items: &[Item]) -> R<String> {
        self.uses_json = false;
        self.uses_show = false;
        self.uses_serde = false;
        self.uses_html = false;
        self.deps.clear();
        let mut funcs: Vec<Function> = Vec::new();
        let mut externs: Vec<ExternFn> = Vec::new();
        let mut routes: Vec<(String, Vec<Stmt>)> = Vec::new();
        // globali a primo livello: (nome, is_const, valore iniziale)
        let mut global_defs: Vec<(String, bool, Expr)> = Vec::new();
        for it in items {
            match it {
                Item::Func(f) => funcs.push(f.clone()),
                Item::Record(r) => {
                    self.records.insert(r.name.clone(), r.fields.clone());
                }
                Item::UseRust { crate_name, version } => {
                    self.deps.insert(crate_name.clone(), format!("\"{}\"", version));
                }
                Item::ExternFn(ex) => externs.push(ex.clone()),
                Item::Import(_) => {} // già espansi dal resolver
                Item::Route { path, body } => routes.push((path.clone(), body.clone())),
                Item::Enum { name, variants } => {
                    self.enums.insert(name.clone(), variants.clone());
                }
                Item::Interface { name, methods } => {
                    self.interfaces.insert(name.clone(), methods.clone());
                }
                // variabili e costanti globali a primo livello
                Item::Stmt(Stmt::Decl { name, value, is_const, .. }) => {
                    global_defs.push((name.clone(), *is_const, value.clone()));
                }
                Item::Stmt(Stmt::Assign { target: Expr::Ident(n), value }) => {
                    global_defs.push((n.clone(), false, value.clone()));
                }
                Item::Stmt(_) => {
                    return Err(LogyxError::new(
                        "al primo livello sono ammesse solo funzioni, record, enum e \
                         variabili/costanti globali (non altro codice)",
                    ))
                }
            }
        }
        // tipi dei globali (in ordine: un globale può riferirne uno definito prima)
        for (name, is_const, value) in &global_defs {
            if self.globals.contains_key(name) {
                return Err(LogyxError::new(format!("globale '{}' definito più volte", name)));
            }
            let ty = self.type_of(value, &HashMap::new()).ok_or_else(|| {
                LogyxError::new(format!(
                    "non riesco a dedurre il tipo del globale '{}' (v0: usa un valore scalare, \
                     stringa, record o enum; l'inizializzatore non può chiamare funzioni definite)",
                    name
                ))
            })?;
            if list_inner(&ty).is_some() || map_inner(&ty).is_some() || tuple_parts(&ty).is_some() {
                return Err(LogyxError::new(format!(
                    "v0: il globale '{}' è di tipo collezione/tupla, non ancora supportato \
                     nel backend tipizzato (usa scalari, stringhe, record o enum)",
                    name
                )));
            }
            self.globals.insert(name.clone(), (ty, *is_const));
        }
        if routes.is_empty() && !funcs.iter().any(|f| f.name == "main") {
            return Err(LogyxError::new("manca 'fn main()': serve un punto d'ingresso"));
        }
        if !routes.is_empty() && funcs.iter().any(|f| f.name == "main") {
            return Err(LogyxError::new(
                "un file con route non deve definire anche 'fn main()' (il main è il server)",
            ));
        }
        // firme delle funzioni extern (tipi dichiarati, non fallibili)
        for ex in &externs {
            let mut m = HashMap::new();
            for (n, t) in &ex.params {
                m.insert(n.clone(), Some(t.clone()));
            }
            self.ptype.insert(ex.name.clone(), m);
            self.param_order
                .insert(ex.name.clone(), ex.params.iter().map(|(n, _)| n.clone()).collect());
            self.rets.insert(ex.name.clone(), Some(ex.ret.clone()));
            self.fallible.insert(ex.name.clone(), false);
        }
        for f in &funcs {
            let mut m = HashMap::new();
            for p in &f.params {
                // varargs: il parametro è una lista [E] dell'elemento annotato
                let ty = if p.variadic {
                    p.ty.as_ref().map(|e| format!("[{e}]"))
                } else {
                    // parametro con default ma senza annotazione → tipo dedotto dal default
                    match (&p.ty, &p.default) {
                        (None, Some(d)) => self.type_of(d, &HashMap::new()),
                        _ => p.ty.clone(),
                    }
                };
                m.insert(p.name.clone(), ty);
            }
            self.ptype.insert(f.name.clone(), m);
            self.param_order
                .insert(f.name.clone(), f.params.iter().map(|p| p.name.clone()).collect());
            self.defaults
                .insert(f.name.clone(), f.params.iter().map(|p| p.default.clone()).collect());
            self.variadic
                .insert(f.name.clone(), f.params.last().map_or(false, |p| p.variadic));
            let (rt, mut fal) = match &f.ret {
                Some(r) if r.ends_with("|error") => {
                    (Some(r[..r.len() - "|error".len()].to_string()), true)
                }
                Some(r) => (Some(r.clone()), false),
                None => (None, false),
            };
            if self.body_has_fail_or_try(&f.body) {
                fal = true;
            }
            self.rets.insert(f.name.clone(), rt);
            self.fallible.insert(f.name.clone(), fal);
        }
        self.infer(&funcs);
        self.compute_param_modes(&funcs);
        // globali: static thread_local (RefCell) + getter (clone) + setter (se non const).
        // Generati dopo la registrazione delle firme; l'init non deve dipendere da cur_types,
        // così un riferimento a un altro globale diventa __get_<altro>().
        let mut global_code = Vec::new();
        for (name, is_const, value) in &global_defs {
            let (ty, _) = self.globals[name].clone();
            let rty = self.rust_type(&ty)?;
            self.cur_types = HashMap::new();
            let init = self.expr(value)?;
            global_code.push(format!(
                "thread_local! {{ static __G_{name}: std::cell::RefCell<{rty}> = std::cell::RefCell::new({init}); }}\n\
                 fn __get_{name}() -> {rty} {{ __G_{name}.with(|__c| __c.borrow().clone()) }}"
            ));
            if !is_const {
                global_code.push(format!(
                    "fn __set_{name}(__v: {rty}) {{ __G_{name}.with(|__c| *__c.borrow_mut() = __v); }}"
                ));
            }
        }
        // le funzioni per prime: possono impostare uses_json / uses_serde / deps
        let mut func_defs = Vec::new();
        for f in &funcs {
            func_defs.push(self.func(f)?);
        }
        // route: una fn per ciascuna (ritorna l'HTML) + __render_path + un main
        // (render da riga di comando, oppure server HTTP `tiny_http`).
        let mut route_defs = Vec::new();
        if !routes.is_empty() {
            let mut arms = Vec::new();
            for (idx, (path, body)) in routes.iter().enumerate() {
                route_defs.push(self.route_fn(idx, body)?);
                arms.push(format!("        {:?} => Some(__route_{}()),", path, idx));
            }
            route_defs.push(format!(
                "fn __render_path(path: &str) -> Option<(String, &'static str)> {{\n    match path {{\n{}\n        _ => None,\n    }}\n}}",
                arms.join("\n")
            ));
            if self.emit_server {
                self.deps.insert("tiny_http".to_string(), "\"0.12\"".to_string());
                route_defs.push(SERVER_MAIN.to_string());
            } else {
                route_defs.push(RENDER_MAIN.to_string());
            }
        }
        // funzioni extern (corpo Rust fornito dall'utente)
        let mut extern_defs = Vec::new();
        for ex in &externs {
            let mut ps = Vec::new();
            for (n, t) in &ex.params {
                ps.push(format!("{}: {}", n, self.rust_type(t)?));
            }
            extern_defs.push(format!(
                "fn {}({}) -> {} {{ {} }}",
                ex.name,
                ps.join(", "),
                self.rust_type(&ex.ret)?,
                ex.body
            ));
        }
        // struct dei record (derive condizionale su serde)
        let derive = if self.uses_serde {
            "Clone, PartialEq, Serialize, Deserialize"
        } else {
            "Clone, PartialEq"
        };
        let mut structs = Vec::new();
        let mut rec_names: Vec<String> = self.records.keys().cloned().collect();
        rec_names.sort();
        for name in &rec_names {
            let fields = self.records[name].clone();
            let mut parts = Vec::new();
            for (fname, ftype) in &fields {
                parts.push(format!("{}: {}", fname, self.rust_type(ftype)?));
            }
            structs.push(format!(
                "#[derive({})]\nstruct {} {{ {} }}",
                derive,
                name,
                parts.join(", ")
            ));
        }
        // enum (varianti senza payload): derive Clone + PartialEq per confronto e match.
        let mut enum_names: Vec<String> = self.enums.keys().cloned().collect();
        enum_names.sort();
        for name in &enum_names {
            let mut vs = Vec::new();
            for (vname, payload) in &self.enums[name] {
                if payload.is_empty() {
                    vs.push(vname.clone());
                } else {
                    let mut types = Vec::new();
                    for t in payload {
                        types.push(self.rust_type(t)?);
                    }
                    vs.push(format!("{}({})", vname, types.join(", ")));
                }
            }
            structs.push(format!("#[derive(Clone, PartialEq)]\nenum {} {{ {} }}", name, vs.join(", ")));
        }
        let mut out = Vec::new();
        // gli errori "costanti" (es. 1 / 0 scritto nel sorgente) restano errori di
        // esecuzione con il messaggio di Logyx, invece di bloccare la compilazione
        out.push("#![allow(arithmetic_overflow, unconditional_panic)]".to_string());
        if self.uses_serde {
            out.push("use serde::{Serialize, Deserialize};".to_string());
        }
        out.push(RT_HELPER.to_string());
        if self.uses_json {
            out.push(JSON_HELPER.to_string());
        }
        if self.uses_html {
            out.push(HTML_HELPER.to_string());
        }
        // le interfacce stampano i valori tramite i record che le soddisfano
        if !self.interfaces.is_empty() {
            self.uses_show = true;
        }
        if self.uses_show {
            out.push(SHOW_HELPER.to_string());
            // record → `Nome(campo: valore, …)`; enum → `Tipo.Variante`
            for name in &rec_names {
                let fs: Vec<String> = self.records[name]
                    .iter()
                    .map(|(f, _)| format!("format!(\"{f}: {{}}\", self.{f}.lx())"))
                    .collect();
                out.push(format!(
                    "impl LxShow for {name} {{ fn lx(&self) -> String {{ format!(\"{name}({{}})\", vec![{}].join(\", \")) }} }}",
                    fs.join(", ")
                ));
            }
            for name in &enum_names {
                let arms: Vec<String> = self.enums[name]
                    .iter()
                    .map(|(v, payload)| {
                        let pat = if payload.is_empty() { String::new() } else { "(..)".to_string() };
                        format!("{name}::{v}{pat} => \"{name}.{v}\".to_string()")
                    })
                    .collect();
                out.push(format!(
                    "impl LxShow for {name} {{ fn lx(&self) -> String {{ match self {{ {} }} }} }}",
                    arms.join(", ")
                ));
            }
        }
        out.extend(structs);
        out.extend(self.interface_code(&rec_names)?);
        out.extend(global_code);
        out.extend(extern_defs);
        out.extend(func_defs);
        out.extend(route_defs);
        Ok(out.join("\n\n") + "\n")
    }

    // --- fallibilità (presenza di `fail` o `?`) ---

    fn body_has_fail_or_try(&self, stmts: &[Stmt]) -> bool {
        stmts.iter().any(|s| match s {
            Stmt::Fail(_) => true,
            Stmt::Return(Some(e)) => self.expr_has_try(e),
            Stmt::Decl { value, .. }
            | Stmt::Assign { value, .. }
            | Stmt::Destructure { value, .. } => self.expr_has_try(value),
            Stmt::Expr(e) => self.expr_has_try(e),
            Stmt::If { then_block, else_block, .. } => {
                self.body_has_fail_or_try(then_block)
                    || else_block.as_ref().map_or(false, |b| self.body_has_fail_or_try(b))
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => self.body_has_fail_or_try(body),
            Stmt::Match { subject, ok_block, err_block, .. } => {
                self.expr_has_try(subject)
                    || self.body_has_fail_or_try(ok_block)
                    || self.body_has_fail_or_try(err_block)
            }
            Stmt::MatchValue { subject, cases, else_block } => {
                self.expr_has_try(subject)
                    || cases.iter().any(|(_, blk)| self.body_has_fail_or_try(blk))
                    || else_block.as_ref().map_or(false, |b| self.body_has_fail_or_try(b))
            }
            _ => false,
        })
    }

    fn expr_has_try(&self, e: &Expr) -> bool {
        match e {
            Expr::Try(_) => true,
            Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
                self.expr_has_try(left) || self.expr_has_try(right)
            }
            Expr::Unary { operand, .. } => self.expr_has_try(operand),
            Expr::Call { args, .. } => args.iter().any(|a| self.expr_has_try(a)),
            Expr::Index { target, index } => self.expr_has_try(target) || self.expr_has_try(index),
            Expr::Field { target, .. } => self.expr_has_try(target),
            Expr::Str(parts) => parts.iter().any(|p| match p {
                StrPart::Expr(e) => self.expr_has_try(e),
                _ => false,
            }),
            Expr::List(xs) | Expr::Set(xs) => xs.iter().any(|x| self.expr_has_try(x)),
            Expr::Tuple(xs) => xs.iter().any(|x| self.expr_has_try(x)),
            Expr::Map(ps) => ps.iter().any(|(k, v)| self.expr_has_try(k) || self.expr_has_try(v)),
            Expr::Ternary { cond, then, els } => {
                self.expr_has_try(cond) || self.expr_has_try(then) || self.expr_has_try(els)
            }
            Expr::In { item, coll } => self.expr_has_try(item) || self.expr_has_try(coll),
            Expr::Comprehension { expr, iterable, cond, .. } => {
                self.expr_has_try(expr)
                    || self.expr_has_try(iterable)
                    || cond.as_deref().map_or(false, |c| self.expr_has_try(c))
            }
            _ => false,
        }
    }

    // --- inferenza (punto fisso: parametri + tipi di ritorno) ---

    fn infer(&mut self, funcs: &[Function]) {
        loop {
            let mut changed = false;
            if self.infer_params_once(funcs) {
                changed = true;
            }
            if self.infer_returns_once(funcs) {
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    fn infer_params_once(&mut self, funcs: &[Function]) -> bool {
        let mut changed = false;
        for f in funcs {
            let pt = self.ptype[&f.name].clone();
            let unknown: Vec<String> = f
                .params
                .iter()
                .filter(|p| pt.get(&p.name).map_or(true, |o| o.is_none()))
                .map(|p| p.name.clone())
                .collect();
            if unknown.is_empty() {
                continue;
            }
            let mut ev: HashMap<String, HashSet<String>> =
                unknown.iter().map(|n| (n.clone(), HashSet::new())).collect();
            self.scan_stmts(&f.body, &pt, &mut ev, &f.name);
            for (p, e) in &ev {
                if let Some(t) = resolve_ev(e) {
                    let slot = self.ptype.get_mut(&f.name).unwrap().get_mut(p).unwrap();
                    if slot.is_none() {
                        *slot = Some(t);
                        changed = true;
                    }
                }
            }
            // parametri ancora senza tipo: lo si ricava dagli argomenti delle chiamate
            // (se tutte le chiamate concordano), es. `fn eco(x) { return x }` + eco("ciao")
            for (i, p) in f.params.iter().enumerate() {
                if self.ptype[&f.name].get(&p.name).map_or(true, |o| o.is_none()) {
                    if let Some(t) = self.call_site_type(funcs, &f.name, i) {
                        *self.ptype.get_mut(&f.name).unwrap().get_mut(&p.name).unwrap() = Some(t);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Tipo dell'i-esimo argomento in tutte le chiamate a `fname`; None se ignoto o se
    /// le chiamate non concordano.
    fn call_site_type(&self, funcs: &[Function], fname: &str, i: usize) -> Option<String> {
        let mut visti: HashSet<String> = HashSet::new();
        for g in funcs {
            let mut types = self.ptype[&g.name].clone();
            self.collect_local_types(&g.body, &mut types);
            let mut chiamate: Vec<(&str, &[Expr], Option<&Expr>)> = Vec::new();
            calls_in_stmts(&g.body, fname, &mut chiamate);
            for (_, args, _) in chiamate {
                if let Some(a) = args.get(i) {
                    if let Some(t) = self.type_of(a, &types) {
                        visti.insert(t);
                    }
                }
            }
        }
        if visti.len() == 1 {
            visti.into_iter().next()
        } else {
            None
        }
    }

    fn infer_returns_once(&mut self, funcs: &[Function]) -> bool {
        let mut changed = false;
        for f in funcs {
            if self.rets[&f.name].is_some() {
                continue;
            }
            if let Some(t) = self.infer_func_ret(f) {
                self.rets.insert(f.name.clone(), Some(t));
                changed = true;
            }
        }
        changed
    }

    fn infer_func_ret(&self, f: &Function) -> Option<String> {
        // tipi dei parametri + tipi dedotti delle variabili locali
        let mut types = self.ptype[&f.name].clone();
        self.collect_local_types(&f.body, &mut types);
        let mut values: Vec<&Expr> = Vec::new();
        collect_return_values(&f.body, &mut values);
        if values.is_empty() {
            return Some("__void__".into());
        }
        let mut first: Option<String> = None;
        let mut has_float = false;
        let mut has_int = false;
        for v in values {
            if let Some(t) = self.type_of(v, &types) {
                has_float |= t == "float";
                has_int |= t == "int";
                if first.is_none() {
                    first = Some(t);
                }
            }
        }
        // ritorni interi e float misti → la funzione restituisce float
        if has_float && has_int {
            return Some("float".into());
        }
        first
    }

    fn collect_local_types(&self, stmts: &[Stmt], types: &mut HashMap<String, Option<String>>) {
        for s in stmts {
            match s {
                Stmt::Decl { name, value, ty, .. } => {
                    // un tipo annotato vince sempre sull'inferenza (lambda, lista/mappa vuota…)
                    if let Some(t) = ty {
                        types.insert(name.clone(), Some(t.clone()));
                    } else if let Some(vt) = self.type_of(value, types) {
                        unify_local(types, name, vt);
                    }
                }
                Stmt::Assign { target: Expr::Ident(n), value } => {
                    if let Some(vt) = self.type_of(value, types) {
                        unify_local(types, n, vt);
                    }
                }
                Stmt::Destructure { names, value } => {
                    if let Some(parts) = self.type_of(value, types).as_deref().and_then(tuple_parts) {
                        for (n, t) in names.iter().zip(parts.iter()) {
                            types.insert(n.clone(), Some(t.clone()));
                        }
                    }
                }
                Stmt::If { then_block, else_block, .. } => {
                    self.collect_local_types(then_block, types);
                    if let Some(eb) = else_block {
                        self.collect_local_types(eb, types);
                    }
                }
                Stmt::While { body, .. } => self.collect_local_types(body, types),
                Stmt::For { var, iterable, body, index } => {
                    // la variabile di ciclo ha il tipo dell'elemento (serve alla promozione
                    // int → float di un accumulatore: `for x in xs { tot = tot + x }`)
                    let elem = match iterable {
                        Expr::Call { callee, .. } if matches!(&**callee, Expr::Ident(n) if n == "range") => {
                            Some("int".to_string())
                        }
                        Expr::List(els) => self.elems_type(els),
                        _ => self
                            .type_of(iterable, types)
                            .as_deref()
                            .and_then(list_inner)
                            .map(|t| t.to_string()),
                    };
                    if let Some(t) = elem {
                        types.entry(var.clone()).or_insert(Some(t));
                    }
                    if let Some(i) = index {
                        types.entry(i.clone()).or_insert(Some("int".to_string()));
                    }
                    self.collect_local_types(body, types)
                }
                Stmt::Match { ok_block, err_block, .. } => {
                    self.collect_local_types(ok_block, types);
                    self.collect_local_types(err_block, types);
                }
                Stmt::MatchValue { cases, else_block, .. } => {
                    for (_, blk) in cases {
                        self.collect_local_types(blk, types);
                    }
                    if let Some(eb) = else_block {
                        self.collect_local_types(eb, types);
                    }
                }
                _ => {}
            }
        }
    }

    fn type_of(&self, e: &Expr, ptypes: &HashMap<String, Option<String>>) -> Option<String> {
        match e {
            Expr::Try(inner) => self.type_of(inner, ptypes),
            Expr::Ternary { then, els, .. } => {
                self.type_of(then, ptypes).or_else(|| self.type_of(els, ptypes))
            }
            Expr::In { .. } => Some("bool".into()),
            Expr::Tuple(xs) => {
                let parts: Option<Vec<String>> =
                    xs.iter().map(|x| self.type_of(x, ptypes)).collect();
                parts.map(|p| format!("({})", p.join(",")))
            }
            Expr::Str(_) => Some("string".into()),
            Expr::Int(_) => Some("int".into()),
            Expr::Float(_) => Some("float".into()),
            Expr::Bool(_) => Some("bool".into()),
            Expr::Nil => None,
            Expr::Ident(name) => ptypes
                .get(name)
                .cloned()
                .flatten()
                // non locale/param → eventuale globale
                .or_else(|| {
                    if ptypes.contains_key(name) {
                        None
                    } else {
                        self.globals.get(name).map(|(t, _)| t.clone())
                    }
                }),
            Expr::Unary { op, operand } => match op {
                UnOp::Not => Some("bool".into()),
                UnOp::Neg => self.type_of(operand, ptypes),
                UnOp::BitNot => Some("int".into()),
            },
            Expr::Logical { .. } => Some("bool".into()),
            Expr::Binary { op, left, right } => {
                if is_cmp(op) {
                    return Some("bool".into());
                }
                let lt = self.type_of(left, ptypes);
                let rt = self.type_of(right, ptypes);
                let s = Some("string".to_string());
                if *op == BinOp::Add && (lt == s || rt == s) {
                    return Some("string".into());
                }
                let f = Some("float".to_string());
                if lt == f || rt == f {
                    return Some("float".into());
                }
                if lt == Some("int".into()) && rt == Some("int".into()) {
                    return Some("int".into());
                }
                None
            }
            Expr::Call { callee, args } => {
                // costruzione di variante enum con payload: E.Var(args) -> tipo E
                if let Expr::Field { target, name } = &**callee {
                    if let Expr::Ident(e) = &**target {
                        if let Some(variants) = self.enums.get(e) {
                            if variants.iter().any(|(v, _)| v == name) {
                                return Some(e.clone());
                            }
                        }
                    }
                    // metodo: tipo di ritorno del metodo (record/enum) o dell'interfaccia
                    if let Some(t) = self.type_of(target, ptypes) {
                        if let Some(ms) = self.interfaces.get(&t) {
                            return ms.iter().find(|m| m.name == *name).and_then(|m| m.ret.clone());
                        }
                        return self
                            .rets
                            .get(&format!("{t}.{name}"))
                            .cloned()
                            .flatten()
                            .filter(|r| r != "__void__");
                    }
                    return None;
                }
                if let Expr::Ident(name) = &**callee {
                    if !self.is_user_fn(name) {
                        if let Some(t) = self.extra_ret(name, args, ptypes) {
                            return Some(t);
                        }
                    }
                    if name == "str" {
                        return Some("string".into());
                    }
                    if name == "len" {
                        return Some("int".into());
                    }
                    if name == "abs" || name == "pow" {
                        return args.first().and_then(|a| self.type_of(a, ptypes));
                    }
                    if name == "min" || name == "max" {
                        return args.iter().find_map(|a| self.type_of(a, ptypes));
                    }
                    if name == "upper" || name == "lower" || name == "trim" || name == "substring"
                        || name == "join" || name == "replace" || name == "to_json"
                        || name == "sha256" || name == "format_date" || name == "read_file"
                        || name == "read_line" || name == "read_all" || name == "env"
                        || name == "run"
                    {
                        return Some("string".into());
                    }
                    if name == "now" {
                        return Some("int".into());
                    }
                    if name == "contains" || name == "has"
                        || name == "starts_with" || name == "ends_with"
                        || name == "write_file" || name == "file_exists"
                        || name == "matches"
                    {
                        return Some("bool".into());
                    }
                    if name == "index_of" || name == "int" || name == "run_code" {
                        return Some("int".into());
                    }
                    if name == "float" {
                        return Some("float".into());
                    }
                    if name == "sum" {
                        return Some("int".into());
                    }
                    if name == "floor" || name == "ceil" || name == "round" {
                        return Some("int".into());
                    }
                    if matches!(
                        name.as_str(),
                        "sqrt" | "random" | "sin" | "cos" | "tan" | "log" | "log10" | "exp" | "pi" | "e"
                    ) {
                        return Some("float".into());
                    }
                    if name == "reduce" {
                        return args.get(1).and_then(|a| self.type_of(a, ptypes));
                    }
                    if self.records.contains_key(name) {
                        return Some(name.clone());
                    }
                    if name == "from_json" {
                        return args.get(1).and_then(|e| self.json_arg_type(e));
                    }
                    if name == "db_open" {
                        return Some("DB".into());
                    }
                    if name == "db_exec" {
                        return Some("int".into());
                    }
                    if name == "db_query" {
                        return args.get(2).and_then(|e| self.json_arg_type(e));
                    }
                    if name == "dom_get" {
                        return Some("string".into());
                    }
                    return self.rets.get(name).cloned().flatten();
                }
                None
            }
            Expr::Field { target, name } => {
                // accesso a una variante di enum: Nome.Variante → tipo Nome
                if let Expr::Ident(e) = &**target {
                    if let Some(variants) = self.enums.get(e) {
                        if variants.iter().any(|(v, _)| v == name) {
                            return Some(e.clone());
                        }
                    }
                }
                let tt = self.type_of(target, ptypes)?;
                self.records
                    .get(&tt)
                    .and_then(|fields| fields.iter().find(|(f, _)| f == name).map(|(_, t)| t.clone()))
            }
            Expr::Index { target, .. } => {
                // stringa → carattere (stringa); lista → tipo elemento; mappa → tipo valore
                if self.type_of(target, ptypes).as_deref() == Some("string") {
                    return Some("string".into());
                }
                if let Expr::Ident(n) = &**target {
                    if let Some(elem) = self.list_elem.get(n) {
                        return Some(elem.clone());
                    }
                    if let Some((_, v)) = self.map_val.get(n) {
                        return Some(v.clone());
                    }
                }
                // altrimenti dal tipo del bersaglio (es. campo di record `[T]`/`{K: V}`,
                // indice di indice `xs[i][j]`)
                let tt = self.type_of(target, ptypes)?;
                if let Some(inner) = list_inner(&tt) {
                    return Some(inner.to_string());
                }
                map_inner(&tt).map(|(_, v)| v.to_string())
            }
            _ => None,
        }
    }

    fn scan_stmts(
        &self,
        stmts: &[Stmt],
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
        fname: &str,
    ) {
        for s in stmts {
            self.scan_stmt(s, pt, ev, fname);
        }
    }

    fn scan_stmt(
        &self,
        s: &Stmt,
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
        fname: &str,
    ) {
        match s {
            Stmt::If { cond, then_block, else_block } => {
                self.cond_bool(cond, ev);
                self.scan_expr(cond, pt, ev);
                self.scan_stmts(then_block, pt, ev, fname);
                if let Some(b) = else_block {
                    self.scan_stmts(b, pt, ev, fname);
                }
            }
            Stmt::While { cond, body } => {
                self.cond_bool(cond, ev);
                self.scan_expr(cond, pt, ev);
                self.scan_stmts(body, pt, ev, fname);
            }
            Stmt::For { iterable, body, .. } => {
                self.scan_expr(iterable, pt, ev);
                self.scan_stmts(body, pt, ev, fname);
            }
            Stmt::Return(Some(e)) => {
                if let (Expr::Ident(n), Some(Some(rt))) = (e, self.rets.get(fname)) {
                    if ev.contains_key(n) && ["int", "float", "bool", "string"].contains(&rt.as_str()) {
                        ev.get_mut(n).unwrap().insert(rt.clone());
                    }
                }
                self.scan_expr(e, pt, ev);
            }
            Stmt::Return(None) => {}
            Stmt::Decl { value, .. }
            | Stmt::Assign { value, .. }
            | Stmt::Destructure { value, .. } => self.scan_expr(value, pt, ev),
            Stmt::Expr(e) => self.scan_expr(e, pt, ev),
            Stmt::Fail(e) => self.scan_expr(e, pt, ev),
            Stmt::Respond(e) => self.scan_expr(e, pt, ev),
            Stmt::Match { subject, ok_block, err_block, .. } => {
                self.scan_expr(subject, pt, ev);
                self.scan_stmts(ok_block, pt, ev, fname);
                self.scan_stmts(err_block, pt, ev, fname);
            }
            Stmt::MatchValue { subject, cases, else_block } => {
                for (pat, blk) in cases {
                    self.compare_ev(subject, pat, pt, ev);
                    self.compare_ev(pat, subject, pt, ev);
                    self.scan_expr(pat, pt, ev);
                    self.scan_stmts(blk, pt, ev, fname);
                }
                self.scan_expr(subject, pt, ev);
                if let Some(eb) = else_block {
                    self.scan_stmts(eb, pt, ev, fname);
                }
            }
            Stmt::MatchEnum { subject, cases, else_block } => {
                self.scan_expr(subject, pt, ev);
                for c in cases {
                    self.scan_stmts(&c.block, pt, ev, fname);
                }
                if let Some(eb) = else_block {
                    self.scan_stmts(eb, pt, ev, fname);
                }
            }
            Stmt::Break | Stmt::Continue | Stmt::Func(_) | Stmt::Render { .. } | Stmt::Line(_) => {}
        }
    }

    fn cond_bool(&self, cond: &Expr, ev: &mut HashMap<String, HashSet<String>>) {
        if let Expr::Ident(n) = cond {
            if let Some(set) = ev.get_mut(n) {
                set.insert("bool".into());
            }
        }
    }

    fn scan_expr(
        &self,
        e: &Expr,
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
    ) {
        match e {
            Expr::Binary { op, left, right } => {
                self.binary_ev(op, left, right, pt, ev);
                self.scan_expr(left, pt, ev);
                self.scan_expr(right, pt, ev);
            }
            Expr::Logical { left, right, .. } => {
                for side in [left, right] {
                    if let Expr::Ident(n) = &**side {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("bool".into());
                        }
                    }
                }
                self.scan_expr(left, pt, ev);
                self.scan_expr(right, pt, ev);
            }
            Expr::Unary { op, operand } => {
                if let Expr::Ident(n) = &**operand {
                    if let Some(set) = ev.get_mut(n) {
                        let ty = match op {
                            UnOp::Not => "bool",
                            UnOp::BitNot => "int",
                            UnOp::Neg => "num",
                        };
                        set.insert(ty.into());
                    }
                }
                self.scan_expr(operand, pt, ev);
            }
            Expr::Try(inner) => self.scan_expr(inner, pt, ev),
            Expr::Ternary { cond, then, els } => {
                self.cond_bool(cond, ev);
                self.scan_expr(cond, pt, ev);
                self.scan_expr(then, pt, ev);
                self.scan_expr(els, pt, ev);
            }
            Expr::In { item, coll } => {
                self.scan_expr(item, pt, ev);
                self.scan_expr(coll, pt, ev);
            }
            Expr::Comprehension { expr, iterable, cond, .. } => {
                self.scan_expr(iterable, pt, ev);
                self.scan_expr(expr, pt, ev);
                if let Some(c) = cond {
                    self.scan_expr(c, pt, ev);
                }
            }
            Expr::Tuple(xs) => {
                for x in xs {
                    self.scan_expr(x, pt, ev);
                }
            }
            Expr::Call { callee, args } => {
                self.call_ev(callee, args, ev);
                for a in args {
                    self.scan_expr(a, pt, ev);
                }
            }
            Expr::Str(parts) => {
                for p in parts {
                    if let StrPart::Expr(e) = p {
                        self.scan_expr(e, pt, ev);
                    }
                }
            }
            Expr::Index { target, index } => {
                if let Expr::Ident(n) = &**index {
                    if let Some(set) = ev.get_mut(n) {
                        set.insert("int".into());
                    }
                }
                self.scan_expr(target, pt, ev);
                self.scan_expr(index, pt, ev);
            }
            Expr::Field { target, .. } => self.scan_expr(target, pt, ev),
            Expr::List(xs) | Expr::Set(xs) => {
                for x in xs {
                    self.scan_expr(x, pt, ev);
                }
            }
            Expr::Map(ps) => {
                for (k, v) in ps {
                    self.scan_expr(k, pt, ev);
                    self.scan_expr(v, pt, ev);
                }
            }
            _ => {}
        }
    }

    fn binary_ev(
        &self,
        op: &BinOp,
        l: &Expr,
        r: &Expr,
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
    ) {
        if is_cmp(op) {
            self.compare_ev(l, r, pt, ev);
            self.compare_ev(r, l, pt, ev);
        } else if matches!(
            op,
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr
        ) {
            // operatori bit a bit: entrambi gli operandi sono interi
            for side in [l, r] {
                if let Expr::Ident(n) = side {
                    if let Some(set) = ev.get_mut(n) {
                        set.insert("int".into());
                    }
                }
            }
        } else if matches!(op, BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow) {
            self.arith_ev(l, r, pt, ev);
            self.arith_ev(r, l, pt, ev);
        } else if *op == BinOp::Add {
            let lt = self.type_of(l, pt);
            let rt = self.type_of(r, pt);
            let s = Some("string".to_string());
            if lt == s || rt == s || stringish(l) || stringish(r) {
                for side in [l, r] {
                    if let Expr::Ident(n) = side {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("string".into());
                        }
                    }
                }
            } else {
                self.arith_ev(l, r, pt, ev);
                self.arith_ev(r, l, pt, ev);
            }
        }
    }

    fn compare_ev(
        &self,
        x: &Expr,
        other: &Expr,
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
    ) {
        if let Expr::Ident(n) = x {
            if ev.contains_key(n) {
                let ot = self.type_of(other, pt);
                let tag = match ot.as_deref() {
                    Some(t @ ("int" | "float" | "bool" | "string")) => t.to_string(),
                    _ => "num".to_string(),
                };
                ev.get_mut(n).unwrap().insert(tag);
            }
        }
    }

    fn arith_ev(
        &self,
        x: &Expr,
        other: &Expr,
        pt: &HashMap<String, Option<String>>,
        ev: &mut HashMap<String, HashSet<String>>,
    ) {
        if let Expr::Ident(n) = x {
            if ev.contains_key(n) {
                let ot = self.type_of(other, pt);
                let tag = match ot.as_deref() {
                    Some("float") => "float",
                    Some("int") => "int",
                    _ => "num",
                };
                ev.get_mut(n).unwrap().insert(tag.into());
            }
        }
    }

    fn call_ev(
        &self,
        callee: &Expr,
        args: &[Expr],
        ev: &mut HashMap<String, HashSet<String>>,
    ) {
        if let Expr::Ident(name) = callee {
            if let Some(tags) = Self::extra_params(name) {
                if !self.is_user_fn(name) {
                    for (a, t) in args.iter().zip(tags.iter()) {
                        if let Expr::Ident(n) = a {
                            if let Some(set) = ev.get_mut(n) {
                                set.insert((*t).to_string());
                            }
                        }
                    }
                    return;
                }
            }
            if name == "range" {
                for a in args {
                    if let Expr::Ident(n) = a {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("int".into());
                        }
                    }
                }
                return;
            }
            if name == "abs" || name == "min" || name == "max" || name == "pow"
                || name == "floor" || name == "ceil" || name == "sqrt" || name == "round"
                || matches!(name.as_str(), "sin" | "cos" | "tan" | "log" | "log10" | "exp")
            {
                for a in args {
                    if let Expr::Ident(n) = a {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("num".into());
                        }
                    }
                }
                return;
            }
            if name == "upper" || name == "lower" || name == "trim" || name == "index_of"
                || name == "split" || name == "replace"
                || name == "starts_with" || name == "ends_with"
            {
                for a in args {
                    if let Expr::Ident(n) = a {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("string".into());
                        }
                    }
                }
                return;
            }
            if name == "join" {
                if let Some(Expr::Ident(n)) = args.get(1) {
                    if let Some(set) = ev.get_mut(n) {
                        set.insert("string".into());
                    }
                }
                return;
            }
            if name == "substring" {
                if let Some(Expr::Ident(n)) = args.first() {
                    if let Some(set) = ev.get_mut(n) {
                        set.insert("string".into());
                    }
                }
                for a in args.iter().skip(1).take(2) {
                    if let Expr::Ident(n) = a {
                        if let Some(set) = ev.get_mut(n) {
                            set.insert("int".into());
                        }
                    }
                }
                return;
            }
            if name == "remove" {
                if let Some(Expr::Ident(n)) = args.get(1) {
                    if let Some(set) = ev.get_mut(n) {
                        set.insert("int".into());
                    }
                }
                return;
            }
            if let Some(callee_pt) = self.ptype.get(name) {
                // ordine dei parametri: lo ricaviamo dall'ordine di dichiarazione
                // (ricostruito sotto in generate tramite funcs); qui usiamo la mappa
                // con l'ordine salvato in param_order.
                if let Some(order) = self.param_order.get(name) {
                    for (i, a) in args.iter().enumerate() {
                        if i >= order.len() {
                            break;
                        }
                        if let Some(Some(t)) = callee_pt.get(&order[i]) {
                            if let Expr::Ident(n) = a {
                                if let Some(set) = ev.get_mut(n) {
                                    if ["int", "float", "bool", "string"].contains(&t.as_str()) {
                                        set.insert(t.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // --- generazione ---

    fn func(&mut self, f: &Function) -> R<String> {
        let pt = self.ptype[&f.name].clone();
        for p in &f.params {
            if pt.get(&p.name).map_or(true, |o| o.is_none()) {
                return Err(LogyxError::new(format!(
                    "non riesco a inferire il tipo del parametro '{}' di '{}'; \
                     aggiungi l'annotazione '{}: tipo'",
                    p.name, f.name, p.name
                )));
            }
        }
        let mut params = Vec::new();
        self.ref_params.clear();
        let modes = self.param_modes.get(&f.name).cloned().unwrap_or_default();
        for (i, p) in f.params.iter().enumerate() {
            let rt = self.rust_type(pt[&p.name].as_ref().unwrap())?;
            // collezioni per riferimento: `&mut` se la funzione le modifica, `&` se le legge
            let rt = match modes.get(i) {
                Some(1) => format!("&{rt}"),
                Some(2) => format!("&mut {rt}"),
                _ => rt,
            };
            if matches!(modes.get(i), Some(1) | Some(2)) {
                self.ref_params.insert(p.name.clone(), modes[i] == 2);
            }
            // un parametro di tipo interfaccia è un riferimento a un valore che la soddisfa
            let rt = match pt[&p.name].as_deref() {
                Some(t) if self.interfaces.contains_key(t) => format!("&dyn {t}"),
                _ => rt,
            };
            params.push(format!("{}: {}", rust_var(&p.name), rt));
        }
        let params = params.join(", ");
        let ret = self.rets[&f.name].clone().ok_or_else(|| {
            LogyxError::new(format!(
                "non riesco a inferire il tipo di ritorno di '{}'; aggiungi l'annotazione '-> tipo'",
                f.name
            ))
        })?;
        self.cur_fallible = self.fallible[&f.name];
        self.cur_ret = Some(ret.clone());
        let ret_str = if self.cur_fallible {
            let inner = if ret == "__void__" { "()".to_string() } else { self.rust_type(&ret)? };
            format!(" -> Result<{}, String>", inner)
        } else if ret == "__void__" {
            String::new()
        } else {
            format!(" -> {}", self.rust_type(&ret)?)
        };
        let mut declared: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
        self.kinds.clear();
        self.list_elem.clear();
        self.map_val.clear();
        self.cur_types = pt.clone();
        let mut lf = pt.clone();
        self.collect_local_types(&f.body, &mut lf);
        self.local_final = lf;
        // parametri di tipo collezione: registra il "kind" (list/map) e il tipo elemento,
        // così indicizzazione, len, has e for funzionano come sui locali
        for p in &f.params {
            if let Some(Some(t)) = pt.get(&p.name) {
                if let Some(inner) = list_inner(t) {
                    self.kinds.insert(p.name.clone(), "list".to_string());
                    self.list_elem.insert(p.name.clone(), inner.to_string());
                } else if let Some((k, v)) = map_inner(t) {
                    self.kinds.insert(p.name.clone(), "map".to_string());
                    self.map_val.insert(p.name.clone(), (k.to_string(), v.to_string()));
                }
            }
        }
        self.cur_fn = f.name.clone();
        self.cur_line = 0;
        if ret != "__void__" && !self.always_returns(&f.body) {
            return Err(LogyxError::new(format!(
                "in '{}': la funzione restituisce {ret}, ma può arrivare alla fine senza 'return' \
                 (aggiungi un 'return' finale, o un 'else' che restituisca un valore)",
                f.name
            )));
        }
        self.check_scope = true;
        let r = self.block(&f.body, &mut declared, 1);
        self.check_scope = false;
        let mut body = r.map_err(|e| self.locate(e))?;
        if f.name == "main" {
            // errori di esecuzione: `Errore: <motivo>` e codice 1 (come l'interprete)
            body = format!("    __lx_hook_exit();\n{body}");
        }
        Ok(format!("fn {}({}){} {{\n{}\n}}", rust_fn(&f.name), params, ret_str, body))
    }

    /// Genera la funzione di una route: nessun parametro, ritorna l'HTML (`String`).
    fn route_fn(&mut self, idx: usize, body: &[Stmt]) -> R<String> {
        if !body
            .iter()
            .any(|s| matches!(s, Stmt::Render { .. } | Stmt::Respond(_)))
        {
            return Err(LogyxError::new("una route deve contenere un 'render' o un 'respond'"));
        }
        self.cur_fallible = false;
        self.kinds.clear();
        self.list_elem.clear();
        self.map_val.clear();
        self.cur_types = HashMap::new();
        let mut declared: HashSet<String> = HashSet::new();
        self.cur_fn = format!("route {}", idx);
        self.cur_line = 0;
        self.check_scope = true;
        let r = self.block(body, &mut declared, 1);
        self.check_scope = false;
        let bod = r.map_err(|e| self.locate(e))?;
        // la route ritorna (corpo, content-type)
        Ok(format!("fn __route_{}() -> (String, &'static str) {{\n{}\n}}", idx, bod))
    }

    /// Dal template HTML grezzo costruisce un'espressione Rust `String`: testo
    /// letterale verbatim, interpolazioni `{expr}` con HTML-escaping type-directed.
    fn render_template(&mut self, raw: &str) -> R<String> {
        self.uses_html = true;
        let chars: Vec<char> = raw.chars().collect();
        let n = chars.len();
        let mut i = 0;
        let mut body = String::from("{ let mut __h = String::new(); ");
        let mut lit = String::new();
        while i < n {
            let c = chars[i];
            if c == '{' {
                if !lit.is_empty() {
                    body += &format!("__h.push_str({}); ", rust_str_lit(&lit));
                    lit.clear();
                }
                let mut depth = 1;
                let mut j = i + 1;
                let start = j;
                while j < n && depth > 0 {
                    if chars[j] == '{' {
                        depth += 1;
                    } else if chars[j] == '}' {
                        depth -= 1;
                    }
                    j += 1;
                }
                if depth > 0 {
                    return Err(LogyxError::new("interpolazione non terminata nel template"));
                }
                let hole: String = chars[start..j - 1].iter().collect();
                body += &self.render_hole(&hole)?;
                body.push(' ');
                i = j;
            } else if slice_starts_with(&chars, i, "@start-client") {
                if !lit.is_empty() {
                    body += &format!("__h.push_str({}); ", rust_str_lit(&lit));
                    lit.clear();
                }
                let start_mark = "@start-client";
                let end_mark = "@end-client";
                let body_start = i + start_mark.chars().count();
                let mut k = body_start;
                while k < n && !slice_starts_with(&chars, k, end_mark) {
                    k += 1;
                }
                if k >= n {
                    return Err(LogyxError::new("isola client non terminata (manca @end-client)"));
                }
                let island_src: String = chars[body_start..k].iter().collect();
                let js = crate::parser::compile_island(&island_src, "<island>")?;
                body += &format!("__h.push_str({}); ", rust_str_lit(&js));
                i = k + end_mark.chars().count();
            } else {
                lit.push(c);
                i += 1;
            }
        }
        if !lit.is_empty() {
            body += &format!("__h.push_str({}); ", rust_str_lit(&lit));
        }
        body.push_str("__h }");
        Ok(body)
    }

    /// Un'interpolazione `{expr}` → `__h.push_str(&__html_escape(...));` type-directed.
    fn render_hole(&mut self, hole: &str) -> R<String> {
        let s = hole.trim();
        if s.starts_with("for ") || s.starts_with("for\t") {
            return self.render_for_hole(s);
        }
        if s.starts_with("if ") || s.starts_with("if\t") {
            return self.render_if_hole(s);
        }
        let e = parse_expr_src(s)?;
        let ct = self.cur_types.clone();
        let t = self.type_of(&e, &ct);
        let ex = self.expr(&e)?;
        let rendered = match t.as_deref() {
            Some("string") => format!("__html_escape(&({}))", ex),
            Some("int") | Some("bool") => format!("__html_escape(&format!(\"{{}}\", {}))", ex),
            Some("float") => format!("__html_escape(&__disp_float({}))", ex),
            _ => {
                return Err(LogyxError::new(format!(
                    "non riesco a dedurre il tipo dell'interpolazione '{}' nel template",
                    s
                )))
            }
        };
        Ok(format!("__h.push_str(&{});", rendered))
    }

    /// Da `keyword <header> { <inner> } <rest>` → (header, inner, rest).
    fn split_block<'a>(s: &'a str, keyword: &str) -> R<(String, String, String)> {
        let chars: Vec<char> = s.chars().collect();
        let brace = chars.iter().position(|&c| c == '{').ok_or_else(|| {
            LogyxError::new(format!("costrutto '{}' nel template: manca '{{'", keyword))
        })?;
        let header: String = chars[keyword.len()..brace].iter().collect();
        let mut depth = 1;
        let mut i = brace + 1;
        while i < chars.len() && depth > 0 {
            if chars[i] == '{' {
                depth += 1;
            } else if chars[i] == '}' {
                depth -= 1;
            }
            i += 1;
        }
        let inner: String = chars[brace + 1..i - 1].iter().collect();
        let rest: String = chars[i..].iter().collect();
        Ok((header.trim().to_string(), inner, rest.trim().to_string()))
    }

    /// `{for <var> in <expr> { <inner> }}` → loop Rust che concatena il render di `inner`.
    fn render_for_hole(&mut self, s: &str) -> R<String> {
        let (header, inner, _) = Self::split_block(s, "for")?;
        let idx = header.find(" in ").ok_or_else(|| {
            LogyxError::new("ciclo 'for' nel template: manca 'in'")
        })?;
        let var = header[..idx].trim().to_string();
        let iter_src = header[idx + 4..].trim();
        let e = parse_expr_src(iter_src)?;
        // iterabile Rust + tipo dell'elemento (per le interpolazioni dentro inner)
        let (iter_rust, elem) = self.for_iter(&e)?;
        let prev = self.cur_types.get(&var).cloned();
        self.cur_types.insert(var.clone(), elem);
        // la variabile del ciclo è visibile nel corpo del template
        let salvati = self.visible.clone();
        self.visible.insert(var.clone());
        let inner_rust = self.render_template(&inner);
        self.visible = salvati;
        // ripristina l'ambiente dei tipi
        match prev {
            Some(p) => {
                self.cur_types.insert(var.clone(), p);
            }
            None => {
                self.cur_types.remove(&var);
            }
        }
        let inner_rust = inner_rust?;
        Ok(format!("for {} in {} {{ __h.push_str(&{}); }}", var, iter_rust, inner_rust))
    }

    /// Restituisce (espressione-iterabile Rust, tipo dell'elemento) per un `for` di template.
    fn for_iter(&mut self, e: &Expr) -> R<(String, Option<String>)> {
        if let Expr::Call { callee, args } = e {
            if let Expr::Ident(name) = &**callee {
                if name == "range" && (args.len() == 1 || args.len() == 2) {
                    let (lo, hi) = if args.len() == 1 {
                        ("0i64".to_string(), self.expr(&args[0])?)
                    } else {
                        (self.expr(&args[0])?, self.expr(&args[1])?)
                    };
                    return Ok((format!("({})..({})", lo, hi), Some("int".to_string())));
                }
            }
        }
        let elem = match e {
            Expr::Ident(n) => self.list_elem.get(n).cloned(),
            Expr::List(els) => self.elems_type(els),
            _ => None,
        };
        let it = self.expr(e)?;
        Ok((format!("({}).iter().cloned()", it), elem))
    }

    /// `{if <cond> { <inner> } [else { … }] [else if …]}` → if/else Rust che concatena i render.
    fn render_if_hole(&mut self, s: &str) -> R<String> {
        let (header, inner, rest) = Self::split_block(s, "if")?;
        let cond_e = parse_expr_src(&header)?;
        let cond = self.expr(&cond_e)?;
        let inner_rust = self.render_template(&inner)?;
        let mut out = format!("if {} {{ __h.push_str(&{}); }}", cond, inner_rust);
        if let Some(after) = rest.strip_prefix("else") {
            let after = after.trim();
            if after.starts_with("if ") || after.starts_with("if\t") {
                out += &format!(" else {{ {} }}", self.render_if_hole(after)?);
            } else if after.starts_with('{') {
                let (_, inner2, _) = Self::split_block(&format!("x {}", after), "x")?;
                let inner2_rust = self.render_template(&inner2)?;
                out += &format!(" else {{ __h.push_str(&{}); }}", inner2_rust);
            }
        }
        Ok(out)
    }

    fn block(&mut self, stmts: &[Stmt], declared: &mut HashSet<String>, indent: usize) -> R<String> {
        let mut out = Vec::new();
        for s in stmts {
            out.push(self.stmt(s, declared, indent)?);
        }
        Ok(out.join("\n"))
    }

    fn stmt(&mut self, s: &Stmt, declared: &mut HashSet<String>, indent: usize) -> R<String> {
        let pad = "    ".repeat(indent);
        match s {
            // marcatore di riga: nessun codice, aggiorna la riga per i messaggi d'errore
            Stmt::Line(n) => {
                self.cur_line = *n;
                // nomi visibili qui: quelli dichiarati finora in questo blocco e nei contenitori
                self.visible = declared.clone();
                Ok(String::new())
            }
            Stmt::Return(v) => {
                if let (Some(rt), Some(e)) = (self.cur_ret.clone(), v) {
                    if rt != "__void__" && parse_fn_type(&rt).is_none() {
                        if let Some(vt) = self.ty_now(e) {
                            if !self.tipi_compatibili(&rt, &vt) {
                                return Err(LogyxError::new(format!(
                                    "'{}' restituisce {rt}, ma qui restituisce un {vt}",
                                    self.cur_fn
                                )));
                            }
                        }
                    }
                }
                // se la funzione ritorna un valore funzione, converte lambda/nome in Rc<dyn Fn>
                let gen = |s: &mut Self, e: &Expr| -> R<String> {
                    match &s.cur_ret {
                        Some(rt) if parse_fn_type(rt).is_some() => {
                            let rt = rt.clone();
                            s.fn_value_arg(e, &rt)
                        }
                        // intero restituito da una funzione float → promozione
                        Some(rt) if rt == "float" => s.coerce(e, "float"),
                        // record restituito come interfaccia
                        Some(rt) if s.interfaces.contains_key(rt) => {
                            let rt = rt.clone();
                            s.coerce(e, &rt)
                        }
                        // collezione ricevuta per riferimento: si restituisce una copia
                        _ if matches!(e, Expr::Ident(n) if s.ref_params.contains_key(n)) => s.arg(e),
                        _ => s.expr(e),
                    }
                };
                if self.cur_fallible {
                    // `return g(…)` con g fallibile: il Result passa così com'è (errore compreso)
                    if let Some(Expr::Call { callee, .. }) = v {
                        if let Expr::Ident(n) = &**callee {
                            if self.fallible.get(n).copied().unwrap_or(false) {
                                self.result_ok = true; // il Result passa al chiamante
                                return Ok(format!("{pad}return {};", self.expr(v.as_ref().unwrap())?));
                            }
                        }
                    }
                    let inner = match v {
                        None => "()".to_string(),
                        Some(e) => gen(self, e)?,
                    };
                    Ok(format!("{pad}return Ok({inner});"))
                } else {
                    match v {
                        None => Ok(format!("{pad}return;")),
                        Some(e) => Ok(format!("{pad}return {};", gen(self, e)?)),
                    }
                }
            }
            Stmt::Render { template } => {
                let html = self.render_template(template)?;
                Ok(format!("{pad}return ({}, \"text/html; charset=utf-8\");", html))
            }
            Stmt::Respond(e) => {
                // risponde con la stringa data e Content-Type JSON
                Ok(format!(
                    "{pad}return (format!(\"{{}}\", {}), \"application/json; charset=utf-8\");",
                    self.expr(e)?
                ))
            }
            Stmt::Break => Ok(format!("{pad}break;")),
            Stmt::Continue => Ok(format!("{pad}continue;")),
            Stmt::Fail(e) => Ok(format!("{pad}return Err({});", self.expr(e)?)),
            Stmt::MatchValue { subject, cases, else_block } => {
                let subj = self.expr(subject)?;
                let mut out = String::new();
                for (i, (pat, blk)) in cases.iter().enumerate() {
                    let body = self.block(blk, declared, indent + 1)?;
                    let cond = format!("({} == {})", subj, self.expr(pat)?);
                    if i == 0 {
                        out = format!("{pad}if {cond} {{\n{body}\n{pad}}}");
                    } else {
                        out += &format!(" else if {cond} {{\n{body}\n{pad}}}");
                    }
                }
                if let Some(eb) = else_block {
                    let body = self.block(eb, declared, indent + 1)?;
                    if cases.is_empty() {
                        out = format!("{pad}{{\n{body}\n{pad}}}");
                    } else {
                        out += &format!(" else {{\n{body}\n{pad}}}");
                    }
                }
                if out.is_empty() {
                    out = format!("{pad}{{}}");
                }
                Ok(out)
            }
            Stmt::MatchEnum { subject, cases, else_block } => {
                let ct = self.cur_types.clone();
                let etype = self.type_of(subject, &ct).ok_or_else(|| {
                    LogyxError::new(
                        "match su enum: non riesco a dedurre il tipo del soggetto \
                         (annota il tipo del parametro)",
                    )
                })?;
                let variants = self.enums.get(&etype).cloned().ok_or_else(|| {
                    LogyxError::new(format!("match: '{}' non è un enum", etype))
                })?;
                // clona il soggetto se è una variabile, così resta usabile dopo il match
                let subj = match subject {
                    Expr::Ident(_) => format!("{}.clone()", self.expr(subject)?),
                    _ => self.expr(subject)?,
                };
                let arm = "    ".repeat(indent + 1);
                let mut out = format!("{pad}match {subj} {{\n");
                for case in cases {
                    let payload = variants
                        .iter()
                        .find(|(v, _)| *v == case.variant)
                        .map(|(_, p)| p.clone())
                        .ok_or_else(|| {
                            LogyxError::new(format!(
                                "la variante '{}' non appartiene all'enum '{}'",
                                case.variant, etype
                            ))
                        })?;
                    let pat = if case.binds.is_empty() {
                        format!("{}::{}", etype, case.variant)
                    } else {
                        format!("{}::{}({})", etype, case.variant, case.binds.join(", "))
                    };
                    self.cur_types = ct.clone();
                    let mut decl = declared.clone();
                    for (i, b) in case.binds.iter().enumerate() {
                        decl.insert(b.clone());
                        self.cur_types.insert(b.clone(), payload.get(i).cloned());
                    }
                    let body = self.block(&case.block, &mut decl, indent + 2)?;
                    out += &format!("{arm}{pat} => {{\n{body}\n{arm}}}\n");
                }
                if let Some(eb) = else_block {
                    self.cur_types = ct.clone();
                    let mut decl = declared.clone();
                    let body = self.block(eb, &mut decl, indent + 2)?;
                    out += &format!("{arm}_ => {{\n{body}\n{arm}}}\n");
                }
                out += &format!("{pad}}}");
                self.cur_types = ct;
                Ok(out)
            }
            Stmt::Match { subject, ok_var, ok_block, err_var, err_block } => {
                let fallibile = match subject {
                    Expr::Call { callee, .. } => {
                        matches!(&**callee, Expr::Ident(n) if self.is_fallible_call(n))
                    }
                    Expr::Ident(_) | Expr::Try(_) => true,
                    _ => false,
                };
                if !fallibile {
                    return Err(LogyxError::new(
                        "'match' con i rami ok/err serve per un risultato che può fallire \
                         (una funzione '-> tipo | error', to_int, to_float)",
                    ));
                }
                self.result_ok = true;
                let subj = self.expr(subject)?;
                let mut ok_decl = declared.clone();
                ok_decl.insert(ok_var.clone());
                let mut err_decl = declared.clone();
                err_decl.insert(err_var.clone());
                let okb = self.block(ok_block, &mut ok_decl, indent + 2)?;
                let errb = self.block(err_block, &mut err_decl, indent + 2)?;
                let arm = "    ".repeat(indent + 1);
                Ok(format!(
                    "{pad}match {subj} {{\n{arm}Ok({ok_var}) => {{\n{okb}\n{arm}}}\n{arm}Err({err_var}) => {{\n{errb}\n{arm}}}\n{pad}}}"
                ))
            }
            Stmt::If { cond, then_block, else_block } => {
                // ogni blocco ha il suo ambito: le variabili nate dentro non escono
                // (copia di `declared`), come in Rust e nell'interprete
                self.check_cond(cond, "dell'if")?;
                let mut out = format!("{pad}if {} {{\n", self.expr(cond)?);
                out += &self.block(then_block, &mut declared.clone(), indent + 1)?;
                out += &format!("\n{pad}}}");
                if let Some(eb) = else_block {
                    let b = self.block(eb, &mut declared.clone(), indent + 1)?;
                    out += &format!(" else {{\n{}\n{pad}}}", b);
                }
                Ok(out)
            }
            Stmt::While { cond, body } => {
                self.check_cond(cond, "del while")?;
                Ok(format!(
                    "{pad}while {} {{\n{}\n{pad}}}",
                    self.expr(cond)?,
                    self.block(body, &mut declared.clone(), indent + 1)?
                ))
            }
            Stmt::For { var, iterable, body, index } => {
                self.for_stmt(var, iterable, body, index, &mut declared.clone(), indent)
            }
            Stmt::Decl { name, value, is_const, ty } => {
                if self.ref_params.contains_key(name) {
                    return Err(param_riassegnato(name));
                }
                declared.insert(name.clone());
                let kw = if *is_const { "let" } else { "let mut" };
                // lambda memorizzata in variabile con tipo funzione annotato
                // (`f: fn(int)->int = |x| x+1`) → valore funzione Rc<dyn Fn>
                if let (Expr::Lambda { .. }, Some(t)) = (value, ty) {
                    if parse_fn_type(t).is_some() {
                        self.cur_types.insert(name.clone(), Some(t.clone()));
                        let rhs = self.fn_value_arg(value, t)?;
                        return Ok(format!("{pad}{kw} {name} = {rhs};"));
                    }
                }
                // collezione con tipo annotato (`xs: [T] = []`, `m: {K: V} = {}`): il tipo
                // viene dall'annotazione, così anche la collezione VUOTA è ammessa
                if let Some(t) = ty {
                    // valore di tipo interfaccia: `f: Forma = Cerchio(1.0)`
                    if self.interfaces.contains_key(t) {
                        self.cur_types.insert(name.clone(), Some(t.clone()));
                        let rt = self.rust_type(t)?;
                        return Ok(format!("{pad}let mut {name}: {rt} = {};", self.coerce(value, t)?));
                    }
                    // lista di interfacce: `forme: [Forma] = [Cerchio(1.0), Quadrato(2.0)]`
                    if let (Some(inner), Expr::List(els)) = (list_inner(t), value) {
                        if self.interfaces.contains_key(inner) && !els.is_empty() {
                            self.kinds.insert(name.clone(), "list".to_string());
                            self.list_elem.insert(name.clone(), inner.to_string());
                            self.cur_types.insert(name.clone(), Some(t.clone()));
                            let mut parts = Vec::new();
                            for x in els {
                                parts.push(self.coerce(x, inner)?);
                            }
                            let rt = self.rust_type(t)?;
                            return Ok(format!("{pad}let mut {name}: {rt} = vec![{}];", parts.join(", ")));
                        }
                    }
                    let empty = matches!(value, Expr::List(v) if v.is_empty())
                        || matches!(value, Expr::Map(v) if v.is_empty());
                    if let Some(inner) = list_inner(t) {
                        self.kinds.insert(name.clone(), "list".to_string());
                        self.list_elem.insert(name.clone(), inner.to_string());
                        self.cur_types.insert(name.clone(), Some(t.clone()));
                        if empty {
                            let rt = self.rust_type(t)?;
                            return Ok(format!("{pad}let mut {name}: {rt} = Vec::new();"));
                        }
                    } else if let Some((k, v)) = map_inner(t) {
                        self.kinds.insert(name.clone(), "map".to_string());
                        self.map_val.insert(name.clone(), (k.to_string(), v.to_string()));
                        self.cur_types.insert(name.clone(), Some(t.clone()));
                        if empty {
                            let rt = self.rust_type(t)?;
                            return Ok(format!(
                                "{pad}let mut {name}: {rt} = std::collections::HashMap::new();"
                            ));
                        }
                    }
                }
                if let Some(k) = value_kind(value) {
                    self.kinds.insert(name.clone(), k.to_string());
                }
                self.track_list_elem(name, value);
                if let Some(vt) = self.type_of(value, &self.cur_types.clone()) {
                    self.cur_types.insert(name.clone(), Some(vt));
                }
                // marca il nome come locale in scope (anche se il tipo è ignoto): così un
                // globale omonimo non viene scambiato per il locale (vedi expr Ident)
                self.cur_types.entry(name.clone()).or_insert(None);
                // variabile che riceve anche float → l'intero diventa float
                if self.local_final.get(name).cloned().flatten().as_deref() == Some("float") {
                    self.cur_types.insert(name.clone(), Some("float".to_string()));
                    return Ok(format!("{pad}{kw} {name} = {};", self.coerce(value, "float")?));
                }
                // valore da una variabile: si copia (altrimenti la sorgente verrebbe "mossa")
                Ok(format!("{pad}{kw} {name} = {};", self.arg(value)?))
            }
            Stmt::Destructure { names, value } => {
                // destructuring di tupla: `let (a, b) = valore;`
                let vt = self.type_of(value, &self.cur_types.clone());
                let parts = vt.as_deref().and_then(tuple_parts);
                if let Some(ref ps) = parts {
                    if ps.len() != names.len() {
                        return Err(LogyxError::new(format!(
                            "destructuring: {} nomi ma la tupla ha {} elementi",
                            names.len(),
                            ps.len()
                        )));
                    }
                }
                for (i, n) in names.iter().enumerate() {
                    declared.insert(n.clone());
                    if let Some(ref ps) = parts {
                        let t = ps[i].clone();
                        if list_inner(&t).is_some() {
                            self.kinds.insert(n.clone(), "list".to_string());
                            if let Some(inner) = list_inner(&t) {
                                self.list_elem.insert(n.clone(), inner.to_string());
                            }
                        } else if let Some((k, v)) = map_inner(&t) {
                            self.kinds.insert(n.clone(), "map".to_string());
                            self.map_val.insert(n.clone(), (k.to_string(), v.to_string()));
                        }
                        self.cur_types.insert(n.clone(), Some(t));
                    }
                }
                Ok(format!("{pad}let ({}) = {};", names.join(", "), self.expr(value)?))
            }
            Stmt::Assign { target, value } => {
                // assegnazione a un campo: p.x = v (anche p.a.b, xs[i].x)
                if let Expr::Field { target: inner, name: campo } = target {
                    let rt = self.ty_now(inner);
                    let ftype = match rt.as_deref().and_then(|t| self.records.get(t)) {
                        Some(fs) => match fs.iter().find(|(f, _)| f == campo) {
                            Some((_, ft)) => Some(ft.clone()),
                            None => {
                                let nomi: Vec<&str> = fs.iter().map(|(f, _)| f.as_str()).collect();
                                return Err(LogyxError::new(format!(
                                    "il record '{}' non ha il campo '{campo}' (campi: {})",
                                    rt.unwrap_or_default(),
                                    nomi.join(", ")
                                )));
                            }
                        },
                        None => {
                            return Err(LogyxError::new(format!(
                                "'.{campo} = …' si usa sui campi di un record{}",
                                rt.map(|t| format!(", non su un {t}")).unwrap_or_default()
                            )))
                        }
                    };
                    if let (Some(ft), Some(vt)) = (&ftype, self.ty_now(value)) {
                        if !self.tipi_compatibili(ft, &vt) {
                            return Err(LogyxError::new(format!(
                                "il campo '{campo}' è {ft}: non può ricevere un {vt}"
                            )));
                        }
                    }
                    let posto = self.place(target)?;
                    let val = match &ftype {
                        Some(ft) => self.coerce(value, ft)?,
                        None => self.arg(value)?,
                    };
                    return Ok(format!("{pad}{posto} = {val};"));
                }
                // assegnazione a un elemento: xs[i] = v (lista) oppure m[k] = v (mappa)
                if let Expr::Index { target: inner, index } = target {
                    let base = self.place(inner)?;
                    let is_map = matches!(&**inner,
                        Expr::Ident(n) if self.kinds.get(n).map(|s| s.as_str()) == Some("map"));
                    // il valore deve essere del tipo degli elementi della collezione
                    let atteso = match &**inner {
                        Expr::Ident(n) if is_map => self.map_val.get(n).map(|(_, v)| v.clone()),
                        Expr::Ident(n) => self.list_elem.get(n).cloned(),
                        _ => None,
                    };
                    let atteso_tipo = atteso.clone();
                    if let (Some(at), Some(vt)) = (atteso, self.ty_now(value)) {
                        if !self.tipi_compatibili(&at, &vt) {
                            return Err(LogyxError::new(format!(
                                "{} contiene valori {at}: non può ricevere un {vt}",
                                if is_map { "la mappa" } else { "la lista" }
                            )));
                        }
                    }
                    let val = match &atteso_tipo {
                        Some(at) => self.coerce(value, at)?,
                        None => self.arg(value)?,
                    };
                    return if is_map {
                        Ok(format!("{pad}{}.insert({}, {});", base, self.arg(index)?, val))
                    } else {
                        Ok(format!(
                            "{pad}{{ let __i = __lx_idx({}, {}.len()); {}[__i] = {}; }}",
                            self.expr(index)?,
                            base,
                            base,
                            val
                        ))
                    };
                }
                if let Expr::Ident(n) = target {
                    if self.ref_params.contains_key(n) {
                        return Err(param_riassegnato(n));
                    }
                    // una variabile conserva il suo tipo
                    if declared.contains(n) {
                        if let (Some(Some(vecchio)), Some(nuovo)) = (self.cur_types.get(n).cloned(), self.ty_now(value)) {
                            if !self.tipi_compatibili(&vecchio, &nuovo) {
                                return Err(LogyxError::new(format!(
                                    "la variabile '{n}' contiene un {vecchio}: non può ricevere un {nuovo} \
                                     (una variabile conserva il suo tipo; usane una nuova)"
                                )));
                            }
                        }
                    }
                }
                let name = match target {
                    Expr::Ident(n) => n.clone(),
                    _ => {
                        return Err(LogyxError::new(
                            "il backend assegna solo a variabili o a elementi (x[i] = v)",
                        ))
                    }
                };
                // assegnazione a una variabile GLOBALE (non oscurata da un locale in scope)
                if self.globals.contains_key(&name) && !declared.contains(&name) {
                    if self.globals[&name].1 {
                        return Err(LogyxError::new(format!(
                            "non si può riassegnare la costante globale '{}'",
                            name
                        )));
                    }
                    let val = self.arg(value)?;
                    return Ok(format!("{pad}__set_{name}({val});"));
                }
                if let Some(k) = value_kind(value) {
                    self.kinds.insert(name.clone(), k.to_string());
                }
                self.track_list_elem(&name, value);
                if let Some(vt) = self.type_of(value, &self.cur_types.clone()) {
                    self.cur_types.insert(name.clone(), Some(vt));
                }
                self.cur_types.entry(name.clone()).or_insert(None);
                // variabile che riceve anche float → l'intero diventa float
                let val = if self.local_final.get(&name).cloned().flatten().as_deref() == Some("float") {
                    self.cur_types.insert(name.clone(), Some("float".to_string()));
                    self.coerce(value, "float")?
                } else {
                    // valore da una variabile: si copia (altrimenti la sorgente verrebbe "mossa")
                    self.arg(value)?
                };
                if declared.contains(&name) {
                    Ok(format!("{pad}{name} = {val};"))
                } else {
                    declared.insert(name.clone());
                    Ok(format!("{pad}let mut {name} = {val};"))
                }
            }
            Stmt::Expr(e) => {
                if let Expr::Call { callee, args } = e {
                    if let Expr::Ident(n) = &**callee {
                        if n == "print" {
                            return Ok(format!("{pad}{}", self.print_call(args)?));
                        }
                        if n == "push" {
                            return Ok(format!("{pad}{}", self.push_call(args)?));
                        }
                        if n == "add" {
                            return Ok(format!("{pad}{}", self.add_call(args)?));
                        }
                        if n == "remove" {
                            return Ok(format!("{pad}{}", self.remove_call(args)?));
                        }
                        if n == "sort" {
                            return Ok(format!("{pad}{}", self.sort_call(args)?));
                        }
                    }
                }
                self.result_ok = true;
                Ok(format!("{pad}{};", self.expr(e)?))
            }
            Stmt::Func(_) => Err(LogyxError::new(
                "il backend non supporta le funzioni annidate",
            )),
        }
    }

    fn for_stmt(
        &mut self,
        var: &str,
        iterable: &Expr,
        body: &[Stmt],
        index: &Option<String>,
        declared: &mut HashSet<String>,
        indent: usize,
    ) -> R<String> {
        let pad = "    ".repeat(indent);
        if let Some(t) = self.ty_now(iterable) {
            if matches!(t.as_str(), "int" | "float" | "bool") {
                return Err(LogyxError::new(format!(
                    "non si può scorrere un {t} con 'for': per ripetere N volte usa 'for i in range(N)'"
                )));
            }
        }
        declared.insert(var.to_string());
        // la variabile di ciclo è una copia dell'elemento: `mut` se il corpo la modifica
        let tipo_el = self
            .ty_now(iterable)
            .as_deref()
            .and_then(list_inner)
            .map(|t| t.to_string())
            .unwrap_or_default();
        let var_pat = if self.mutates(body, var, &tipo_el) { format!("mut {var}") } else { var.to_string() };
        // pattern della variabile di ciclo: con indice usiamo .enumerate()
        let (pat, pre) = if let Some(idx) = index {
            declared.insert(idx.clone());
            self.cur_types.insert(idx.clone(), Some("int".to_string())); // indice intero 0-based
            // enumerate() dà usize → lo riportiamo a i64 in testa al corpo
            (
                format!("({idx}, {var_pat})"),
                format!("{}let {idx} = {idx} as i64;\n", "    ".repeat(indent + 1)),
            )
        } else {
            (var_pat.clone(), String::new())
        };
        let en = if index.is_some() { ".enumerate()" } else { "" };
        // tipo dell'elemento (per tipizzare la variabile di ciclo nel corpo: p.campo, concat…)
        let elem_ty: Option<String> = match iterable {
            Expr::Call { callee, args }
                if matches!(&**callee, Expr::Ident(n) if n == "range")
                    && (args.len() == 1 || args.len() == 2) =>
            {
                Some("int".to_string())
            }
            Expr::Ident(n) if self.kinds.get(n).map(|s| s.as_str()) == Some("map") => {
                self.map_val.get(n).map(|(k, _)| k.clone())
            }
            Expr::Ident(n) => self.list_elem.get(n).cloned(),
            Expr::List(els) => self.elems_type(els),
            _ => None,
        }
        // altrimenti dal tipo dell'espressione iterata (es. campo di record `[string]`)
        .or_else(|| {
            self.type_of(iterable, &self.cur_types.clone())
                .as_deref()
                .and_then(list_inner)
                .map(|t| t.to_string())
        });
        // range(n) oppure range(a, b)?
        if let Expr::Call { callee, args } = iterable {
            if let Expr::Ident(name) = &**callee {
                if name == "range" && (args.len() == 1 || args.len() == 2) {
                    let (lo, hi) = if args.len() == 1 {
                        ("0i64".to_string(), self.expr(&args[0])?)
                    } else {
                        (self.expr(&args[0])?, self.expr(&args[1])?)
                    };
                    let b = self.block_typed_var(var, elem_ty, body, declared, indent + 1)?;
                    return Ok(format!("{pad}for {pat} in (({lo})..({hi})){en} {{\n{pre}{b}\n{pad}}}"));
                }
            }
        }
        // iterazione su mappa: sulle chiavi ordinate (HashMap non ha ordine → deterministico)
        if let Expr::Ident(n) = iterable {
            if self.kinds.get(n).map(|s| s.as_str()) == Some("map") {
                let b = self.block_typed_var(var, elem_ty, body, declared, indent + 1)?;
                let src = format!(
                    "{{ let mut __k: Vec<_> = ({n}).keys().cloned().collect(); __k.sort(); __k }}.into_iter(){en}"
                );
                return Ok(format!("{pad}for {pat} in {src} {{\n{pre}{b}\n{pad}}}"));
            }
        }
        // iterazione su lista (per valore; cloned() vale per scalari e per String)
        let it = self.expr(iterable)?;
        let b = self.block_typed_var(var, elem_ty, body, declared, indent + 1)?;
        Ok(format!("{pad}for {pat} in ({it}).iter().cloned(){en} {{\n{pre}{b}\n{pad}}}"))
    }

    /// Sorgente di iterazione Rust + tipo dell'elemento per una comprehension
    /// (stessa logica del `for`: range, chiavi ordinate di mappa, lista/set).
    fn comp_iter(&mut self, iterable: &Expr) -> R<(String, Option<String>)> {
        if let Expr::Call { callee, args } = iterable {
            if let Expr::Ident(name) = &**callee {
                if name == "range" && (args.len() == 1 || args.len() == 2) {
                    let (lo, hi) = if args.len() == 1 {
                        ("0i64".to_string(), self.expr(&args[0])?)
                    } else {
                        (self.expr(&args[0])?, self.expr(&args[1])?)
                    };
                    return Ok((format!("({lo})..({hi})"), Some("int".to_string())));
                }
            }
        }
        if let Expr::Ident(n) = iterable {
            if self.kinds.get(n).map(|s| s.as_str()) == Some("map") {
                let elem = self.map_val.get(n).map(|(k, _)| k.clone());
                return Ok((
                    format!("{{ let mut __k: Vec<_> = ({n}).keys().cloned().collect(); __k.sort(); __k }}.into_iter()"),
                    elem,
                ));
            }
        }
        let elem = match iterable {
            Expr::Ident(n) => self.list_elem.get(n).cloned(),
            Expr::List(els) | Expr::Set(els) => self.elems_type(els),
            _ => None,
        };
        Ok((format!("({}).iter().cloned()", self.expr(iterable)?), elem))
    }

    /// Genera un blocco con la variabile di ciclo `var` tipizzata a `ty` (se noto),
    /// ripristinando l'ambiente dei tipi dopo.
    fn block_typed_var(
        &mut self,
        var: &str,
        ty: Option<String>,
        body: &[Stmt],
        declared: &mut HashSet<String>,
        indent: usize,
    ) -> R<String> {
        let prev = self.cur_types.get(var).cloned();
        if let Some(t) = ty {
            self.cur_types.insert(var.to_string(), Some(t));
        }
        let b = self.block(body, declared, indent);
        match prev {
            Some(p) => {
                self.cur_types.insert(var.to_string(), p);
            }
            None => {
                self.cur_types.remove(var);
            }
        }
        b
    }

    fn push_call(&mut self, args: &[Expr]) -> R<String> {
        if args.len() != 2 {
            return Err(LogyxError::new("push accetta due argomenti: push(lista, valore)"));
        }
        let name = match &args[0] {
            Expr::Ident(n) => n.clone(),
            _ => {
                return Err(LogyxError::new(
                    "push richiede una variabile lista come primo argomento",
                ))
            }
        };
        if let (Some(et), Some(vt)) = (self.list_elem.get(&name).cloned(), self.ty_now(&args[1])) {
            if !self.tipi_compatibili(&et, &vt) {
                return Err(LogyxError::new(format!(
                    "la lista '{name}' contiene valori {et}: non si può aggiungere un {vt}"
                )));
            }
        }
        // il valore inserito si copia (una variabile resta usabile e indipendente); un
        // intero in una lista di float diventa float, un record in una lista di interfacce
        let val = match self.list_elem.get(&name).cloned() {
            Some(et) => self.coerce(&args[1], &et)?,
            None => self.arg(&args[1])?,
        };
        Ok(format!("{}.push({});", name, val))
    }

    fn add_call(&mut self, args: &[Expr]) -> R<String> {
        if args.len() != 2 {
            return Err(LogyxError::new("add accetta due argomenti: add(insieme, valore)"));
        }
        let name = match &args[0] {
            Expr::Ident(n) => n.clone(),
            _ => {
                return Err(LogyxError::new(
                    "add richiede una variabile insieme come primo argomento",
                ))
            }
        };
        Ok(format!("{}.insert({});", name, self.expr(&args[1])?))
    }

    fn remove_call(&mut self, args: &[Expr]) -> R<String> {
        if args.len() != 2 {
            return Err(LogyxError::new("remove accetta due argomenti: remove(lista, indice)"));
        }
        let name = match &args[0] {
            Expr::Ident(n) => n.clone(),
            _ => {
                return Err(LogyxError::new(
                    "remove richiede una variabile lista come primo argomento",
                ))
            }
        };
        // insieme → rimozione per valore; lista → rimozione per indice
        if self.kinds.get(&name).map(|s| s.as_str()) == Some("set") {
            return Ok(format!("{}.remove(&({}));", name, self.expr(&args[1])?));
        }
        // mappa → rimozione della chiave (nessun errore se assente)
        if self.kinds.get(&name).map(|s| s.as_str()) == Some("map") {
            return Ok(format!("{}.remove(&({}));", name, self.arg(&args[1])?));
        }
        Ok(format!("{{ let __i = __lx_idx({}, {}.len()); {}.remove(__i); }}", self.expr(&args[1])?, name, name))
    }

    fn sort_call(&mut self, args: &[Expr]) -> R<String> {
        if args.len() != 1 {
            return Err(LogyxError::new("sort accetta un solo argomento: sort(lista)"));
        }
        match &args[0] {
            Expr::Ident(n) => {
                if self.list_elem.get(n).map(|s| s.as_str()) == Some("float") {
                    Ok(format!("{}.sort_by(|a, b| a.total_cmp(b));", n))
                } else {
                    Ok(format!("{}.sort();", n))
                }
            }
            _ => Err(LogyxError::new(
                "sort richiede una variabile lista come argomento",
            )),
        }
    }

    fn print_call(&mut self, args: &[Expr]) -> R<String> {
        let (fmt, fargs) = self.print_format(args)?;
        Ok(format!("println!({}{});", rust_str_lit(&fmt), fargs))
    }

    /// Formato di `print`/`eprint`: più argomenti separati da uno spazio (come Python),
    /// nessun argomento = riga vuota.
    fn print_format(&mut self, args: &[Expr]) -> R<(String, String)> {
        let mut fmt = String::new();
        let mut fargs = String::new();
        for (i, a) in args.iter().enumerate() {
            if i > 0 {
                fmt.push(' ');
            }
            match a {
                Expr::Str(parts) => {
                    let (f, fa) = self.format(parts)?;
                    fmt += &f;
                    fargs += &fa;
                }
                other => {
                    fmt += "{}";
                    fargs += &format!(", {}", self.show(other)?);
                }
            }
        }
        Ok((fmt, fargs))
    }

    // --- controlli di tipo: errori di Logyx invece che di Rust (2026-12) ---

    /// Tipo noto di un'espressione nel punto in generazione.
    fn ty_now(&self, e: &Expr) -> Option<String> {
        self.type_of(e, &self.cur_types.clone())
    }

    /// Due tipi sono compatibili? Prudente: `false` solo quando sono sicuramente diversi
    /// (scalari diversi, scalare contro collezione, record/enum diversi). Un intero va bene
    /// dove si attende un float (promozione automatica).
    fn tipi_compatibili(&self, atteso: &str, trovato: &str) -> bool {
        if atteso == trovato || (atteso == "float" && trovato == "int") {
            return true;
        }
        if self.interfaces.contains_key(atteso) {
            return self.records.contains_key(trovato) && self.implements(trovato, atteso).is_ok();
        }
        let base = |t: &str| matches!(t, "int" | "float" | "bool" | "string");
        let coll = |t: &str| {
            t.starts_with('[') || t.starts_with('{') || t.starts_with("set<") || t.starts_with("list<")
                || t.starts_with("map<")
        };
        let nominale = |t: &str| self.records.contains_key(t) || self.enums.contains_key(t);
        let noto = |t: &str| base(t) || coll(t) || nominale(t);
        if base(atteso) && base(trovato) {
            return false;
        }
        if (nominale(atteso) && noto(trovato)) || (nominale(trovato) && noto(atteso)) {
            return false;
        }
        if (base(atteso) && coll(trovato)) || (coll(atteso) && base(trovato)) {
            return false;
        }
        true
    }

    /// Il blocco termina sempre con `return` o `fail`, su ogni percorso?
    fn always_returns(&self, stmts: &[Stmt]) -> bool {
        stmts.iter().any(|s| match s {
            Stmt::Return(_) | Stmt::Fail(_) => true,
            Stmt::If { then_block, else_block: Some(eb), .. } => {
                self.always_returns(then_block) && self.always_returns(eb)
            }
            Stmt::Match { ok_block, err_block, .. } => {
                self.always_returns(ok_block) && self.always_returns(err_block)
            }
            Stmt::MatchValue { cases, else_block: Some(eb), .. } => {
                cases.iter().all(|(_, b)| self.always_returns(b)) && self.always_returns(eb)
            }
            Stmt::MatchEnum { cases, else_block, .. } => {
                cases.iter().all(|c| self.always_returns(&c.block))
                    && match else_block {
                        Some(eb) => self.always_returns(eb),
                        // senza else: tutte le varianti devono essere coperte
                        None => cases.first().map_or(false, |c0| {
                            self.enums.values().any(|vs| {
                                vs.iter().any(|(v, _)| *v == c0.variant)
                                    && vs.iter().all(|(v, _)| cases.iter().any(|c| c.variant == *v))
                            })
                        }),
                    }
            }
            _ => false,
        })
    }

    /// La condizione di if/while/ternario deve essere un bool.
    fn check_cond(&self, cond: &Expr, dove: &str) -> R<()> {
        if let Some(t) = self.ty_now(cond) {
            if t != "bool" {
                return Err(LogyxError::new(format!(
                    "la condizione {dove} deve essere un bool (vero/falso), trovato {t}"
                )));
            }
        }
        Ok(())
    }

    /// Il nome indica una chiamata che può fallire (risultato `T | error`)?
    fn is_fallible_call(&self, name: &str) -> bool {
        if self.ptype.contains_key(name) {
            return self.fallible.get(name).copied().unwrap_or(false);
        }
        matches!(name, "to_int" | "to_float")
    }

    /// Aggiunge a un errore la posizione: riga del sorgente e funzione in generazione.
    fn locate(&self, e: LogyxError) -> LogyxError {
        let m = e.to_string();
        if m.starts_with("riga ") || m.contains(": errore di sintassi:") || m.contains(": errore lessicale:") {
            return e;
        }
        let dove = if self.cur_fn.starts_with("route ") {
            "in una route".to_string()
        } else {
            format!("in '{}'", self.cur_fn)
        };
        if self.cur_line > 0 {
            LogyxError::new(format!("riga {}, {}: {}", self.cur_line, dove, m))
        } else {
            LogyxError::new(format!("{}: {}", dove, m))
        }
    }

    // --- metodi e interfacce (2026-12) ---

    /// Trait Rust delle interfacce + implementazione per ogni record che le soddisfa
    /// (implicita, come in Go): ogni metodo del trait chiama la funzione "Record.metodo".
    fn interface_code(&self, rec_names: &[String]) -> R<Vec<String>> {
        let mut out = Vec::new();
        let mut nomi: Vec<&String> = self.interfaces.keys().collect();
        nomi.sort();
        for iname in nomi {
            let metodi = &self.interfaces[iname];
            let mut firme = Vec::new();
            for m in metodi {
                let mut ps = vec!["&self".to_string()];
                for p in &m.params {
                    let t = p.ty.clone().ok_or_else(|| {
                        LogyxError::new(format!(
                            "interfaccia '{iname}', metodo '{}': il parametro '{}' richiede un tipo",
                            m.name, p.name
                        ))
                    })?;
                    ps.push(format!("mut {}: {}", rust_var(&p.name), self.rust_type(&t)?));
                }
                let ret = match &m.ret {
                    Some(r) => format!(" -> {}", self.rust_type(r)?),
                    None => String::new(),
                };
                firme.push((format!("fn {}({}){}", m.name, ps.join(", "), ret), m));
            }
            let decl: Vec<String> = firme.iter().map(|(f, _)| format!("    {f};")).collect();
            out.push(format!(
                "trait {iname} {{\n{}\n    fn __lx(&self) -> String;\n}}\n\nimpl LxShow for std::rc::Rc<dyn {iname}> {{ fn lx(&self) -> String {{ self.__lx() }} }}",
                decl.join("\n")
            ));
            for rec in rec_names {
                if self.implements(rec, iname).is_err() {
                    continue;
                }
                let mut corpi = Vec::new();
                for (firma, m) in &firme {
                    let f = format!("{rec}.{}", m.name);
                    let modes = self.param_modes.get(&f).cloned().unwrap_or_default();
                    let mut args = vec!["self".to_string()];
                    for (j, p) in m.params.iter().enumerate() {
                        let n = rust_var(&p.name);
                        args.push(match modes.get(j + 1) {
                            Some(1) => format!("&{n}"),
                            Some(2) => format!("&mut {n}"),
                            _ => n,
                        });
                    }
                    corpi.push(format!("    {firma} {{ {}({}) }}", rust_fn(&f), args.join(", ")));
                }
                out.push(format!(
                    "impl {iname} for {rec} {{\n{}\n    fn __lx(&self) -> String {{ self.lx() }}\n}}",
                    corpi.join("\n")
                ));
            }
        }
        Ok(out)
    }

    /// Espressione "posto" (assegnabile) di un bersaglio: `p`, `p.x`, `xs[i].y`…
    fn place(&mut self, e: &Expr) -> R<String> {
        match e {
            Expr::Field { target, name } => Ok(format!("{}.{}", self.place(target)?, name)),
            Expr::Index { target, index } => {
                let base = self.place(target)?;
                let is_map = matches!(&**target, Expr::Ident(n) if self.kinds.get(n).map(|k| k.as_str()) == Some("map"))
                    || self.ty_now(target).map_or(false, |t| map_inner(&t).is_some());
                if is_map {
                    // elemento di mappa modificabile (chiave assente → errore di esecuzione)
                    self.uses_show = true;
                    return Ok(format!(
                        "(*{{ let __k = {}; match {base}.get_mut(&__k) {{ Some(__v) => __v, None => __lx_fail(format!(\"chiave non presente: {{}}\", __k.lx())) }} }})",
                        self.arg(index)?
                    ));
                }
                // indice calcolato prima, poi il riferimento all'elemento (borrow checker)
                Ok(format!(
                    "(*{{ let __i = __lx_idx({}, {base}.len()); &mut {base}[__i] }})",
                    self.expr(index)?
                ))
            }
            _ => self.expr(e),
        }
    }

    /// Metodi di un tipo (record o enum): nomi "m" per cui esiste la funzione "Tipo.m".
    fn methods_of(&self, tipo: &str) -> Vec<String> {
        let pre = format!("{tipo}.");
        let mut v: Vec<String> =
            self.ptype.keys().filter_map(|k| k.strip_prefix(&pre).map(|m| m.to_string())).collect();
        v.sort();
        v
    }

    /// Il record soddisfa l'interfaccia? Err con il motivo se no.
    fn implements(&self, rec: &str, iface: &str) -> Result<(), String> {
        let metodi = match self.interfaces.get(iface) {
            Some(m) => m,
            None => return Err(format!("'{iface}' non è un'interfaccia")),
        };
        for m in metodi {
            let f = format!("{rec}.{}", m.name);
            if !self.ptype.contains_key(&f) {
                return Err(format!("'{rec}' non soddisfa l'interfaccia '{iface}': manca il metodo '{}'", m.name));
            }
            if self.param_modes.get(&f).and_then(|v| v.first()) == Some(&2) {
                return Err(format!(
                    "'{rec}' non può essere usato come '{iface}': il metodo '{}' modifica il record \
                     (tramite un'interfaccia i metodi possono solo leggere)",
                    m.name
                ));
            }
            let atteso = m.ret.clone().unwrap_or_else(|| "__void__".to_string());
            let reale = self.rets.get(&f).cloned().flatten().unwrap_or_else(|| "__void__".to_string());
            if atteso != reale {
                return Err(format!(
                    "'{rec}.{}' restituisce {reale}, ma l'interfaccia '{iface}' richiede {atteso}",
                    m.name
                ));
            }
        }
        Ok(())
    }

    /// `x.m(args)`: metodo di un record/enum (→ chiamata della funzione "Tipo.m" con x
    /// come self) oppure metodo di un'interfaccia (→ chiamata del metodo del trait).
    fn method_call(&mut self, target: &Expr, m: &str, args: &[Expr], result_ok: bool) -> R<String> {
        let tipo = match self.ty_now(target) {
            Some(t) => t,
            None => {
                return Err(LogyxError::new(format!(
                    "non so di che tipo è il valore su cui chiami '.{m}()': annota il tipo della variabile"
                )))
            }
        };
        if let Some(metodi) = self.interfaces.get(&tipo).cloned() {
            let im = metodi.iter().find(|x| x.name == m).ok_or_else(|| {
                let nomi: Vec<&str> = metodi.iter().map(|x| x.name.as_str()).collect();
                LogyxError::new(format!("l'interfaccia '{tipo}' non ha il metodo '{m}' (metodi: {})", nomi.join(", ")))
            })?;
            if args.len() != im.params.len() {
                return Err(LogyxError::new(format!(
                    "'{m}' di '{tipo}' accetta {} argomento/i, ricevuti {}",
                    im.params.len(),
                    args.len()
                )));
            }
            let mut a = Vec::new();
            for (p, arg) in im.params.iter().zip(args) {
                a.push(match &p.ty {
                    Some(t) => self.coerce(arg, t)?,
                    None => self.arg(arg)?,
                });
            }
            return Ok(format!("({}).{}({})", self.expr(target)?, m, a.join(", ")));
        }
        let f = format!("{tipo}.{m}");
        if !self.ptype.contains_key(&f) {
            let elenco = self.methods_of(&tipo);
            return Err(LogyxError::new(if elenco.is_empty() {
                format!("'{tipo}' non ha metodi: '.{m}()' non esiste")
            } else {
                format!("'{tipo}' non ha il metodo '{m}' (metodi: {})", elenco.join(", "))
            }));
        }
        // stessa strada di una chiamata normale: argomenti, tipi, riferimenti, errori
        let mut tutti = vec![target.clone()];
        tutti.extend(args.iter().cloned());
        let chiamata = Expr::Call { callee: Box::new(Expr::Ident(f)), args: tutti };
        self.result_ok = result_ok;
        self.expr(&chiamata)
    }

    /// Espressione convertita al tipo atteso quando serve: un intero dove si attende un
    /// float diventa float (promozione automatica). Altrimenti come `arg` (copia le variabili).
    fn coerce(&mut self, e: &Expr, expected: &str) -> R<String> {
        if self.interfaces.contains_key(expected) {
            match self.ty_now(e) {
                Some(t) if t == expected => return self.arg(e),
                Some(t) if self.records.contains_key(&t) => {
                    self.implements(&t, expected).map_err(LogyxError::new)?;
                    return Ok(format!(
                        "(std::rc::Rc::new({}) as std::rc::Rc<dyn {expected}>)",
                        self.arg(e)?
                    ));
                }
                _ => {}
            }
        }
        if expected == "float"
            && self.type_of(e, &self.cur_types.clone()).as_deref() == Some("int")
        {
            return Ok(format!("(({}) as f64)", self.expr(e)?));
        }
        self.arg(e)
    }

    /// Valore come testo: gli scalari vanno diretti in `{}`, il resto (liste, mappe,
    /// insiemi, tuple, record, enum) passa dalla rappresentazione comune `LxShow`.
    fn show(&mut self, e: &Expr) -> R<String> {
        let t = self.type_of(e, &self.cur_types.clone());
        if matches!(t.as_deref(), Some("int") | Some("float") | Some("bool") | Some("string")) {
            return self.expr(e);
        }
        self.uses_show = true;
        Ok(format!("({}).lx()", self.expr(e)?))
    }

    fn format(&mut self, parts: &[StrPart]) -> R<(String, String)> {
        let mut fmt = String::new();
        let mut fargs = String::new();
        for p in parts {
            match p {
                StrPart::Lit(s) => fmt += &s.replace('{', "{{").replace('}', "}}"),
                StrPart::Expr(e) => {
                    fmt += "{}";
                    fargs += &format!(", {}", self.show(e)?);
                }
            }
        }
        Ok((fmt, fargs))
    }

    fn json_value(&self, rust_expr: &str, type_str: &str) -> R<String> {
        match type_str {
            "int" | "bool" => Ok(format!("format!(\"{{}}\", ({}))", rust_expr)),
            "float" => Ok(format!("__json_float(({}))", rust_expr)),
            "string" => Ok(format!("__json_str(&({}))", rust_expr)),
            t if t.starts_with("list<") && t.ends_with('>') => {
                let elem = &t[5..t.len() - 1];
                let elem_json = self.json_value("__x.clone()", elem)?;
                Ok(format!(
                    "{{ let __items: Vec<String> = ({}).iter().map(|__x| {}).collect(); \
                     format!(\"[{{}}]\", __items.join(\",\")) }}",
                    rust_expr, elem_json
                ))
            }
            t if t.starts_with("map<") && t.ends_with('>') => {
                let inner = &t[4..t.len() - 1];
                let comma = inner.find(',').ok_or_else(|| {
                    LogyxError::new("to_json: tipo mappa malformato")
                })?;
                let (kt, vt) = (&inner[..comma], &inner[comma + 1..]);
                if kt != "string" {
                    return Err(LogyxError::new(
                        "to_json di mappe: v0 supporta solo chiavi string",
                    ));
                }
                let val_json = self.json_value("__v.clone()", vt)?;
                Ok(format!(
                    "__json_obj(({}).iter().map(|(__k, __v)| (__k.clone(), {})).collect::<Vec<(String, String)>>())",
                    rust_expr, val_json
                ))
            }
            t if self.records.contains_key(t) => {
                let fields = self.records[t].clone();
                let mut fmt_parts = Vec::new();
                let mut vals = Vec::new();
                for (fname, ftype) in &fields {
                    fmt_parts.push(format!("\\\"{}\\\":{{}}", fname));
                    vals.push(self.json_value(&format!("({}).{}", rust_expr, fname), ftype)?);
                }
                let mut fmt = String::from("{{");
                fmt.push_str(&fmt_parts.join(","));
                fmt.push_str("}}");
                Ok(format!("format!(\"{}\", {})", fmt, vals.join(", ")))
            }
            other => Err(LogyxError::new(format!(
                "to_json non supporta il tipo '{}' (v0: int, float, bool, string, record, liste, mappe)",
                other
            ))),
        }
    }

    /// Tipo JSON di un'espressione passata a `to_json`: i tipi noti via `type_of`,
    /// più le liste (letterali o variabili) come `list<ELEM>`.
    /// Il tipo bersaglio di `from_json` dato il 2º argomento-tipo: uno scalare
    /// (`int`/`float`/`bool`/`string`), un nome di record, oppure `list<T>` per `[T]`.
    fn json_arg_type(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Ident(n) => {
                if matches!(n.as_str(), "int" | "float" | "bool" | "string")
                    || self.records.contains_key(n)
                {
                    Some(n.clone())
                } else {
                    None
                }
            }
            Expr::List(els) if els.len() == 1 => {
                self.json_arg_type(&els[0]).map(|t| format!("list<{}>", t))
            }
            Expr::Map(ps) if ps.len() == 1 => {
                let (k, v) = &ps[0];
                let kt = self.json_arg_type(k)?;
                let vt = self.json_arg_type(v)?;
                if kt != "string" {
                    return None; // le chiavi JSON sono sempre stringhe
                }
                Some(format!("map<{},{}>", kt, vt))
            }
            _ => None,
        }
    }

    /// Tipo Rust bersaglio per `from_json`: `Vec<T>` per `list<T>`,
    /// `HashMap<String,V>` per `map<string,V>`, altrimenti `rust_type`.
    fn rust_json_target(&self, logyx: &str) -> R<String> {
        if let Some(elem) = logyx.strip_prefix("list<").and_then(|s| s.strip_suffix('>')) {
            Ok(format!("Vec<{}>", self.rust_type(elem)?))
        } else if let Some(inner) = logyx.strip_prefix("map<").and_then(|s| s.strip_suffix('>')) {
            let comma = inner.find(',').ok_or_else(|| LogyxError::new("tipo mappa malformato"))?;
            let (k, v) = (&inner[..comma], &inner[comma + 1..]);
            Ok(format!("std::collections::HashMap<{}, {}>", self.rust_type(k)?, self.rust_type(v)?))
        } else {
            self.rust_type(logyx)
        }
    }

    /// Tipo degli elementi di un letterale di collezione: quello del primo, ma se
    /// interi e float sono misti è float (promozione automatica).
    fn elems_type(&self, els: &[Expr]) -> Option<String> {
        let first = self.json_type_of(els.first()?)?;
        if first == "int" && els.iter().any(|x| self.json_type_of(x).as_deref() == Some("float")) {
            return Some("float".into());
        }
        Some(first)
    }

    fn json_type_of(&self, e: &Expr) -> Option<String> {
        if let Some(t) = self.type_of(e, &self.cur_types) {
            return Some(t);
        }
        match e {
            Expr::List(els) => {
                let elem = self.elems_type(els)?;
                Some(format!("list<{}>", elem))
            }
            Expr::Map(ps) => {
                let (k, v) = ps.first()?;
                let kt = self.json_type_of(k)?;
                let vt = self.json_type_of(v)?;
                Some(format!("map<{},{}>", kt, vt))
            }
            Expr::Ident(n) => {
                if let Some(el) = self.list_elem.get(n) {
                    return Some(format!("list<{}>", el));
                }
                self.map_val.get(n).map(|(kt, vt)| format!("map<{},{}>", kt, vt))
            }
            _ => None,
        }
    }

    /// Se `value` è una lista o mappa letterale non vuota, ricorda i tipi dei suoi
    /// elementi per la variabile `name` (usato da `to_json`).
    fn track_list_elem(&mut self, name: &str, value: &Expr) {
        match value {
            // liste e insiemi: ricorda il tipo dell'elemento (per `in`, `for`, to_json…)
            Expr::List(els) | Expr::Set(els) => {
                if let Some(el) = self.elems_type(els) {
                    self.list_elem.insert(name.to_string(), el);
                }
            }
            Expr::Map(ps) => {
                if let Some((k, v)) = ps.first() {
                    if let (Some(kt), Some(vt)) = (self.json_type_of(k), self.json_type_of(v)) {
                        self.map_val.insert(name.to_string(), (kt, vt));
                    }
                }
            }
            // from_json(testo, [tipo] | {K:V}) -> lista/mappa: ricorda i tipi (per to_json ecc.)
            Expr::Call { callee, args } => {
                if let Expr::Ident(f) = &**callee {
                    if f == "from_json" {
                        match args.get(1) {
                            Some(Expr::List(els)) => {
                                if let Some(elem) = els.first().and_then(|e| self.json_arg_type(e)) {
                                    self.list_elem.insert(name.to_string(), elem);
                                }
                            }
                            Some(Expr::Map(ps)) => {
                                if let Some((k, v)) = ps.first() {
                                    if let (Some(kt), Some(vt)) =
                                        (self.json_arg_type(k), self.json_arg_type(v))
                                    {
                                        self.map_val.insert(name.to_string(), (kt, vt));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    // db_query(db, sql, [Record]) -> lista di record
                    if f == "db_query" {
                        if let Some(Expr::List(els)) = args.get(2) {
                            if let Some(elem) = els.first().and_then(|e| self.json_arg_type(e)) {
                                self.list_elem.insert(name.to_string(), elem);
                            }
                        }
                    }
                }
            }
            // comprehension `[espr for var in it …]` → lista; tipo elemento = tipo di `espr`
            Expr::Comprehension { expr, var, iterable, .. } => {
                if let Ok((_, Some(elem))) = self.comp_iter(iterable) {
                    let mut ct = self.cur_types.clone();
                    ct.insert(var.clone(), Some(elem));
                    if let Some(t) = self.type_of(expr, &ct) {
                        self.list_elem.insert(name.to_string(), t);
                    }
                }
            }
            _ => {}
        }
    }

    /// Genera una closure Rust da un argomento funzione: una lambda `|a,b| expr`
    /// oppure il nome di una funzione. I parametri sono legati a valori clonati,
    /// così il corpo lavora sempre su valori (gestisce anche il `&T` di `filter`).
    // --- collezioni passate per riferimento (facilità d'uso, 2026-12) ---

    /// Modalità dei parametri: le collezioni passano per riferimento, `&mut` se la funzione
    /// le modifica (anche passandole a un'altra funzione che le modifica), altrimenti `&`.
    fn compute_param_modes(&mut self, funcs: &[Function]) {
        for f in funcs {
            let pt = &self.ptype[&f.name];
            let modes: Vec<u8> = f
                .params
                .iter()
                .map(|p| match pt.get(&p.name) {
                    Some(Some(t))
                        if is_collection(t) || self.records.contains_key(t) || self.interfaces.contains_key(t) =>
                    {
                        1
                    }
                    _ => 0,
                })
                .collect();
            self.param_modes.insert(f.name.clone(), modes);
        }
        loop {
            let mut changed = false;
            for f in funcs {
                for (i, p) in f.params.iter().enumerate() {
                    let tipo = self.ptype[&f.name].get(&p.name).cloned().flatten().unwrap_or_default();
                    if self.param_modes[&f.name][i] == 1
                        && !self.interfaces.contains_key(&tipo)
                        && self.mutates(&f.body, &p.name, &tipo)
                    {
                        self.param_modes.get_mut(&f.name).unwrap()[i] = 2;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Le istruzioni modificano la collezione (o il record) `name` di tipo `tipo`?
    fn mutates(&self, stmts: &[Stmt], name: &str, tipo: &str) -> bool {
        if index_assigned(stmts, name) {
            return true;
        }
        let mut chiamate: Vec<(&str, &[Expr], Option<&Expr>)> = Vec::new();
        calls_in_stmts(stmts, "", &mut chiamate);
        for (c, args, recv) in chiamate {
            let is_name = |a: &Expr| matches!(a, Expr::Ident(n) if n == name);
            // metodo chiamato sul record stesso: lo modifica se il metodo modifica `self`
            if let Some(r) = recv {
                if is_name(r)
                    && self.param_modes.get(&format!("{tipo}.{c}")).and_then(|m| m.first()) == Some(&2)
                {
                    return true;
                }
                continue;
            }
            if let Some(modes) = self.param_modes.get(c) {
                if args.iter().enumerate().any(|(i, a)| is_name(a) && modes.get(i) == Some(&2)) {
                    return true;
                }
            } else if matches!(c, "push" | "pop" | "insert" | "remove" | "sort" | "add")
                && args.first().map_or(false, is_name)
            {
                return true;
            }
        }
        false
    }

    /// Argomento passato per riferimento: `&valore` oppure `&mut valore`.
    fn arg_ref(&mut self, a: &Expr, modificabile: bool) -> R<String> {
        // un elemento o un campo da modificare: si passa il posto vero, non una copia
        let e = if modificabile && matches!(a, Expr::Index { .. } | Expr::Field { .. }) {
            self.place(a)?
        } else {
            self.expr(a)?
        };
        Ok(if modificabile { format!("&mut {e}") } else { format!("&{e}") })
    }

    /// Argomento per il parametro `i` della funzione `fname` (riferimento, promozione, copia).
    fn arg_for(&mut self, fname: &str, i: usize, a: &Expr, expected: &Option<String>) -> R<String> {
        if let (Some(et), Some(at)) = (expected, self.ty_now(a)) {
            if self.interfaces.contains_key(et) && self.records.contains_key(&at) {
                self.implements(&at, et).map_err(LogyxError::new)?;
            }
            if !self.tipi_compatibili(et, &at) {
                let pn = self.param_order.get(fname).and_then(|o| o.get(i)).cloned().unwrap_or_default();
                return Err(LogyxError::new(format!(
                    "il parametro '{pn}' di '{fname}' è {et}, ma riceve un {at}"
                )));
            }
        }
        // un valore che è già un'interfaccia (Rc<dyn I>) si passa come &dyn I
        if let Some(et) = expected {
            if self.interfaces.contains_key(et) && self.ty_now(a).as_deref() == Some(et.as_str()) {
                return Ok(format!("&*({})", self.expr(a)?));
            }
        }
        match self.param_modes.get(fname).and_then(|m| m.get(i)).copied() {
            Some(1) => return self.arg_ref(a, false),
            Some(2) => return self.arg_ref(a, true),
            _ => {}
        }
        match expected {
            Some(et) => self.coerce(a, et),
            None => self.arg(a),
        }
    }

    // --- builtin aggiunti con l'audit di completezza (2026-12) ---

    /// Il nome è una funzione definita dal programma (che ha la precedenza sui builtin)?
    fn is_user_fn(&self, name: &str) -> bool {
        self.ptype.contains_key(name)
    }

    /// Tipo del risultato di un builtin nuovo (None se non è uno di questi o non è deducibile).
    fn extra_ret(&self, name: &str, args: &[Expr], pt: &HashMap<String, Option<String>>) -> Option<String> {
        let a0 = || args.first().and_then(|a| self.type_of(a, pt));
        let t = match name {
            "repeat" | "trim_start" | "trim_end" | "pad_left" | "pad_right" | "chr" | "fixed" => "string",
            "last_index_of" | "ord" | "random_int" | "trunc" | "clock_ms" | "to_int" => "int",
            "asin" | "acos" | "atan" | "atan2" | "hypot" | "to_float" => "float",
            "any" | "all" | "is_nan" | "is_inf" | "append_file" | "delete_file" | "delete_dir" | "make_dir"
            | "is_dir" => "bool",
            "list_dir" => "[string]",
            "range" => "[int]",
            "count" => "int",
            "index_of" if args.len() == 2 => "int",
            "reverse" | "sign" | "clamp" | "union" | "intersect" | "difference" => return a0(),
            "min" | "max" if args.len() == 1 => {
                return a0().as_deref().and_then(list_inner).map(|x| x.to_string());
            }
            "pop" => return a0().as_deref().and_then(list_inner).map(|x| x.to_string()),
            "get" => {
                if let Some(Expr::Ident(n)) = args.first() {
                    if let Some((_, v)) = self.map_val.get(n) {
                        return Some(v.clone());
                    }
                }
                return a0().as_deref().and_then(map_inner).map(|(_, v)| v.to_string());
            }
            _ => return None,
        };
        Some(t.to_string())
    }

    /// Tipi attesi dagli argomenti dei builtin nuovi (per dedurre i tipi dei parametri).
    fn extra_params(name: &str) -> Option<&'static [&'static str]> {
        Some(match name {
            "repeat" => &["string", "int"],
            "trim_start" | "trim_end" | "ord" | "to_int" | "to_float" | "delete_file" | "delete_dir"
            | "make_dir" | "is_dir" | "list_dir" => &["string"],
            "last_index_of" | "append_file" => &["string", "string"],
            "pad_left" | "pad_right" => &["string", "int", "string"],
            "chr" | "sleep" | "exit" => &["int"],
            "fixed" => &["num", "int"],
            "asin" | "acos" | "atan" | "trunc" | "is_nan" | "is_inf" => &["num"],
            "atan2" | "hypot" => &["num", "num"],
            "random_int" => &["int", "int"],
            "assert" => &["bool", "string"],
            _ => return None,
        })
    }

    /// Codice Rust di un builtin nuovo; None se il nome non è uno di questi.
    fn extra_builtin(&mut self, name: &str, args: &[Expr]) -> Option<R<String>> {
        let ct = self.cur_types.clone();
        let t0 = args.first().and_then(|a| self.type_of(a, &ct));
        let is_list0 = t0.as_deref().map_or(false, |t| list_inner(t).is_some())
            || matches!(args.first(), Some(Expr::Ident(n)) if self.kinds.get(n).map(|s| s.as_str()) == Some("list"))
            || matches!(args.first(), Some(Expr::List(_)) | Some(Expr::Comprehension { .. }));
        let arity = |n: usize, firma: &str| -> R<()> {
            if args.len() != n {
                return Err(LogyxError::new(format!("{} accetta {} argomento/i: {}", name, n, firma)));
            }
            Ok(())
        };
        // nomi già esistenti con significato nuovo solo in certe forme
        match name {
            "index_of" if !is_list0 => return None,
            "min" | "max" if args.len() != 1 => return None,
            "range" if args.len() != 3 => return None,
            _ => {}
        }
        let r = (|| -> R<String> {
            Ok(match name {
                "repeat" => {
                    arity(2, "repeat(stringa, volte)")?;
                    let n = self.expr(&args[1])?;
                    format!("({}).repeat(if ({n}) < 0 {{ 0 }} else {{ ({n}) as usize }})", self.expr(&args[0])?)
                }
                "reverse" => {
                    arity(1, "reverse(stringa o lista)")?;
                    if t0.as_deref() == Some("string") {
                        format!("({}).chars().rev().collect::<String>()", self.expr(&args[0])?)
                    } else {
                        format!("{{ let mut __r = ({}).clone(); __r.reverse(); __r }}", self.expr(&args[0])?)
                    }
                }
                "trim_start" | "trim_end" => {
                    arity(1, &format!("{name}(stringa)"))?;
                    format!("({}).{}().to_string()", self.expr(&args[0])?, name)
                }
                "last_index_of" => {
                    arity(2, "last_index_of(stringa, parte)")?;
                    format!("__lx_last_index_of(&({}), &({}))", self.expr(&args[0])?, self.expr(&args[1])?)
                }
                "count" => {
                    arity(2, "count(stringa o lista, valore)")?;
                    if t0.as_deref() == Some("string") {
                        format!("(({}).matches(({}).as_str()).count() as i64)", self.expr(&args[0])?, self.expr(&args[1])?)
                    } else {
                        format!("__lx_count(&({}), &({}))", self.expr(&args[0])?, self.expr(&args[1])?)
                    }
                }
                "index_of" => format!("__lx_index_of(&({}), &({}))", self.expr(&args[0])?, self.expr(&args[1])?),
                "pad_left" | "pad_right" => {
                    arity(3, &format!("{name}(stringa, lunghezza, carattere)"))?;
                    format!(
                        "__lx_pad(&({}), {}, &({}), {})",
                        self.expr(&args[0])?,
                        self.expr(&args[1])?,
                        self.expr(&args[2])?,
                        name == "pad_left"
                    )
                }
                "ord" => {
                    arity(1, "ord(carattere)")?;
                    format!("__lx_ord(&({}))", self.expr(&args[0])?)
                }
                "chr" => {
                    arity(1, "chr(codice)")?;
                    format!("__lx_chr({})", self.expr(&args[0])?)
                }
                "fixed" => {
                    arity(2, "fixed(numero, decimali)")?;
                    format!("__lx_fixed(({}) as f64, {})", self.expr(&args[0])?, self.expr(&args[1])?)
                }
                "to_int" | "to_float" => {
                    arity(1, &format!("{name}(stringa)"))?;
                    format!("__lx_{}(&({}))", name, self.expr(&args[0])?)
                }
                "pop" => {
                    arity(1, "pop(lista)")?;
                    match &args[0] {
                        Expr::Ident(_) => format!("__lx_pop(&mut {})", self.expr(&args[0])?),
                        _ => return Err(LogyxError::new("pop richiede una variabile lista")),
                    }
                }
                "insert" => {
                    arity(3, "insert(lista, indice, valore)")?;
                    match &args[0] {
                        Expr::Ident(_) => format!(
                            "__lx_insert(&mut {}, {}, {})",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            self.arg(&args[2])?
                        ),
                        _ => return Err(LogyxError::new("insert richiede una variabile lista")),
                    }
                }
                "any" | "all" => {
                    arity(2, &format!("{name}(lista, funzione)"))?;
                    let cl = self.lambda_closure(&args[1], 1, &format!("{name}(lista, funzione)"))?;
                    format!("({}).iter().{}({})", self.expr(&args[0])?, name, cl)
                }
                "min" | "max" => format!("__lx_{}_of(&({}))", name, self.expr(&args[0])?),
                "range" => format!("__lx_range({}, {}, {})", self.expr(&args[0])?, self.expr(&args[1])?, self.expr(&args[2])?),
                "get" => {
                    arity(3, "get(mappa, chiave, predefinito)")?;
                    format!("({}).get(&({})).cloned().unwrap_or({})", self.expr(&args[0])?, self.arg(&args[1])?, self.arg(&args[2])?)
                }
                "union" | "intersect" | "difference" => {
                    arity(2, &format!("{name}(insieme, insieme)"))?;
                    let m = if name == "intersect" { "intersection" } else { name };
                    format!(
                        "({}).{}(&({})).cloned().collect::<std::collections::BTreeSet<_>>()",
                        self.expr(&args[0])?,
                        m,
                        self.expr(&args[1])?
                    )
                }
                "asin" | "acos" | "atan" => {
                    arity(1, &format!("{name}(numero)"))?;
                    format!("(({}) as f64).{}()", self.expr(&args[0])?, name)
                }
                "atan2" | "hypot" => {
                    arity(2, &format!("{name}(a, b)"))?;
                    format!("(({}) as f64).{}(({}) as f64)", self.expr(&args[0])?, name, self.expr(&args[1])?)
                }
                "trunc" => {
                    arity(1, "trunc(numero)")?;
                    format!("((({}) as f64).trunc() as i64)", self.expr(&args[0])?)
                }
                "sign" => {
                    arity(1, "sign(numero)")?;
                    if t0.as_deref() == Some("float") {
                        format!("__lx_signf({})", self.expr(&args[0])?)
                    } else {
                        format!("({}).signum()", self.expr(&args[0])?)
                    }
                }
                "clamp" => {
                    arity(3, "clamp(valore, minimo, massimo)")?;
                    format!("__lx_clampv({}, {}, {})", self.arg(&args[0])?, self.arg(&args[1])?, self.arg(&args[2])?)
                }
                "random_int" => {
                    arity(2, "random_int(da, a)")?;
                    self.deps.insert("rand".to_string(), "\"0.8\"".to_string());
                    let (a, b) = (self.expr(&args[0])?, self.expr(&args[1])?);
                    format!(
                        "{{ let (__a, __b): (i64, i64) = ({a}, {b}); if __a > __b {{ __lx_fail(\"random_int: il primo estremo è maggiore del secondo\".to_string()) }} \
                         (__a as i128 + (rand::random::<u64>() as i128 % (__b as i128 - __a as i128 + 1))) as i64 }}"
                    )
                }
                "is_nan" | "is_inf" => {
                    arity(1, &format!("{name}(numero)"))?;
                    let m = if name == "is_nan" { "is_nan" } else { "is_infinite" };
                    format!("(({}) as f64).{}()", self.expr(&args[0])?, m)
                }
                "exit" => {
                    arity(1, "exit(codice)")?;
                    format!("std::process::exit(({}) as i32)", self.expr(&args[0])?)
                }
                "eprint" => {
                    let (fmt, fargs) = self.print_format(args)?;
                    format!("eprintln!({}{})", rust_str_lit(&fmt), fargs)
                }
                "sleep" => {
                    arity(1, "sleep(millisecondi)")?;
                    let n = self.expr(&args[0])?;
                    format!("std::thread::sleep(std::time::Duration::from_millis(if ({n}) < 0 {{ 0 }} else {{ ({n}) as u64 }}))")
                }
                "clock_ms" => {
                    arity(0, "clock_ms()")?;
                    "__lx_clock_ms()".to_string()
                }
                "assert" => {
                    arity(2, "assert(condizione, messaggio)")?;
                    format!(
                        "if !({}) {{ __lx_fail(format!(\"asserzione fallita: {{}}\", {})) }}",
                        self.expr(&args[0])?,
                        self.expr(&args[1])?
                    )
                }
                "append_file" => {
                    arity(2, "append_file(percorso, testo)")?;
                    format!("__lx_append_file(&({}), &({}))", self.expr(&args[0])?, self.expr(&args[1])?)
                }
                "delete_file" => {
                    arity(1, "delete_file(percorso)")?;
                    format!("std::fs::remove_file(&({})).is_ok()", self.expr(&args[0])?)
                }
                "delete_dir" => {
                    // solo cartelle VUOTE: nessuna cancellazione ricorsiva (sicurezza)
                    arity(1, "delete_dir(percorso)")?;
                    format!("std::fs::remove_dir(&({})).is_ok()", self.expr(&args[0])?)
                }
                "make_dir" => {
                    arity(1, "make_dir(percorso)")?;
                    format!("std::fs::create_dir_all(&({})).is_ok()", self.expr(&args[0])?)
                }
                "is_dir" => {
                    arity(1, "is_dir(percorso)")?;
                    format!("std::path::Path::new(&({})).is_dir()", self.expr(&args[0])?)
                }
                "list_dir" => {
                    arity(1, "list_dir(percorso)")?;
                    format!("__lx_list_dir(&({}))", self.expr(&args[0])?)
                }
                _ => return Err(LogyxError::new("__non_mio__")),
            })
        })();
        match r {
            Err(e) if e.to_string().contains("__non_mio__") => None,
            other => Some(other),
        }
    }

    fn lambda_closure(&mut self, arg: &Expr, arity: usize, usage: &str) -> R<String> {
        let base = usage.split('(').next().unwrap_or(usage);
        let (names, body) = match arg {
            Expr::Lambda { params, body } => {
                if params.len() != arity {
                    return Err(LogyxError::new(format!(
                        "{base}: la lambda deve avere {arity} parametro/i, non {}",
                        params.len()
                    )));
                }
                // i parametri della lambda sono visibili nel suo corpo
                let salvati = self.visible.clone();
                self.visible.extend(params.iter().cloned());
                let b = self.expr(body);
                self.visible = salvati;
                (params.clone(), b?)
            }
            Expr::Ident(fname) => {
                let ns: Vec<String> = (0..arity).map(|i| format!("__n{}", i)).collect();
                (ns.clone(), format!("{}({})", rust_fn(fname), ns.join(", ")))
            }
            _ => {
                return Err(LogyxError::new(format!(
                    "{base}: l'argomento funzione dev'essere una lambda |…| … o il nome di una funzione"
                )))
            }
        };
        let ps: Vec<String> = (0..arity).map(|i| format!("__p{}", i)).collect();
        let mut lets = String::new();
        for (i, n) in names.iter().enumerate() {
            lets += &format!("let {} = __p{}.clone(); ", n, i);
        }
        Ok(format!("|{}| {{ {}{} }}", ps.join(", "), lets, body))
    }

    /// Genera un valore funzione (`Rc<dyn Fn...>`) per un argomento destinato a un
    /// parametro di tipo `fn(...)->...`: una lambda, un nome di funzione, o una
    /// variabile già di tipo funzione.
    fn fn_value_arg(&mut self, arg: &Expr, fn_type: &str) -> R<String> {
        let (ptypes, _ret) = parse_fn_type(fn_type).ok_or_else(|| {
            LogyxError::new("tipo funzione non valido")
        })?;
        let rust_ty = self.rust_type(fn_type)?;
        match arg {
            Expr::Lambda { params, body } => {
                if params.len() != ptypes.len() {
                    return Err(LogyxError::new(format!(
                        "la lambda ha {} parametri, ma il tipo funzione ne richiede {}",
                        params.len(),
                        ptypes.len()
                    )));
                }
                let saved = self.cur_types.clone();
                let mut rp = Vec::new();
                for (p, pt) in params.iter().zip(ptypes.iter()) {
                    self.cur_types.insert(p.clone(), Some(pt.clone()));
                    rp.push(format!("{}: {}", p, self.rust_type(pt)?));
                }
                // i parametri della lambda sono visibili nel suo corpo
                let salvati = self.visible.clone();
                self.visible.extend(params.iter().cloned());
                let b = self.expr(body);
                self.visible = salvati;
                let b = b?;
                self.cur_types = saved;
                Ok(format!("(std::rc::Rc::new(move |{}| {}) as {})", rp.join(", "), b, rust_ty))
            }
            Expr::Ident(n) => {
                // variabile già di tipo funzione: passala clonata (incrementa il refcount)
                if matches!(self.cur_types.get(n), Some(Some(t)) if parse_fn_type(t).is_some()) {
                    return Ok(format!("{}.clone()", n));
                }
                // altrimenti il nome di una funzione definita
                Ok(format!("(std::rc::Rc::new({}) as {})", rust_fn(n), rust_ty))
            }
            _ => Err(LogyxError::new(
                "per un parametro di tipo funzione serve una lambda |…| … o il nome di una funzione",
            )),
        }
    }

    fn arg(&mut self, a: &Expr) -> R<String> {
        // Una variabile passata a una funzione la muove; cloniamo per riusabilità
        // (gratuito per i tipi Copy dopo l'ottimizzazione).
        match a {
            Expr::Ident(_) => Ok(format!("{}.clone()", self.expr(a)?)),
            _ => self.expr(a),
        }
    }

    /// Un'espressione è una stringa? Riconosce i letterali (`stringish`) e, grazie
    /// all'ambiente dei tipi correnti, anche le variabili/espressioni di tipo `string`
    /// (così `r = r + testo` fra `String` genera `format!`, non `r + testo`).
    fn is_string_expr(&self, e: &Expr) -> bool {
        stringish(e) || self.type_of(e, &self.cur_types) == Some("string".to_string())
    }

    fn expr(&mut self, e: &Expr) -> R<String> {
        let result_ok = std::mem::replace(&mut self.result_ok, false);
        match e {
            Expr::Int(v) => Ok(format!("{v}i64")),
            Expr::Float(v) => Ok(format!("{v}f64")),
            Expr::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
            Expr::Nil => Err(LogyxError::new("nil non supportato dal backend")),
            Expr::Str(parts) => {
                if parts.iter().all(|p| matches!(p, StrPart::Lit(_))) {
                    let text: String = parts
                        .iter()
                        .map(|p| match p {
                            StrPart::Lit(s) => s.clone(),
                            _ => String::new(),
                        })
                        .collect();
                    Ok(format!("{}.to_string()", rust_str_lit(&text)))
                } else {
                    let (fmt, fargs) = self.format(parts)?;
                    Ok(format!("format!({}{})", rust_str_lit(&fmt), fargs))
                }
            }
            Expr::Ident(name) => {
                // globale (se non oscurato da un locale/param in scope) → getter
                if self.globals.contains_key(name) && !self.cur_types.contains_key(name) {
                    Ok(format!("__get_{name}()"))
                } else if self.ref_params.contains_key(name) {
                    // collezione o record ricevuti per riferimento: si usano come il valore stesso
                    Ok(format!("(*{})", rust_var(name)))
                } else {
                    if self.check_scope
                        && !self.visible.contains(name)
                        && !self.globals.contains_key(name)
                        && !self.ptype.contains_key(name)
                    {
                        return Err(LogyxError::new(format!(
                            "variabile non definita: '{name}' (va assegnata prima di usarla, nello stesso blocco o in uno che lo contiene)"
                        )));
                    }
                    if self.ptype.contains_key(name) {
                        return Ok(rust_fn(name)); // funzione usata come valore
                    }
                    Ok(rust_var(name))
                }
            }
            Expr::Unary { op, operand } => {
                if let Some(t) = self.ty_now(operand) {
                    let ok = match op {
                        UnOp::Not => t == "bool",
                        UnOp::Neg => t == "int" || t == "float",
                        UnOp::BitNot => t == "int",
                    };
                    if !ok {
                        let (o, voluto) = match op {
                            UnOp::Not => ("not", "un bool"),
                            UnOp::Neg => ("-", "un numero"),
                            UnOp::BitNot => ("~", "un int"),
                        };
                        return Err(LogyxError::new(format!("'{o}' vuole {voluto}, trovato {t}")));
                    }
                }
                let s = self.expr(operand)?;
                // in Rust `!` è sia il NOT booleano sia il NOT bit a bit (su interi)
                let sym = match op {
                    UnOp::Not | UnOp::BitNot => "!",
                    UnOp::Neg => "-",
                };
                Ok(format!("({}({}))", sym, s))
            }
            Expr::Binary { op, left, right } => {
                if *op == BinOp::Pow {
                    // esponente: se uno dei due è float → powf, interi → potenza verificata
                    let ct = self.cur_types.clone();
                    let lt = if self.type_of(right, &ct).as_deref() == Some("float") {
                        Some("float".to_string())
                    } else {
                        self.type_of(left, &ct)
                    };
                    return Ok(if lt.as_deref() == Some("float") {
                        format!("(({}) as f64).powf(({}) as f64)", self.expr(left)?, self.expr(right)?)
                    } else {
                        format!("__lx_pow({}, {})", self.expr(left)?, self.expr(right)?)
                    });
                }
                if *op == BinOp::Add && (self.is_string_expr(left) || self.is_string_expr(right)) {
                    Ok(format!(
                        "format!(\"{{}}{{}}\", {}, {})",
                        self.expr(left)?,
                        self.expr(right)?
                    ))
                } else {
                    // int e float misti (anche nei confronti): l'intero diventa float
                    let ct = self.cur_types.clone();
                    let (lt, rt) = (self.type_of(left, &ct), self.type_of(right, &ct));
                    if let (Some(a), Some(b)) = (lt.as_deref(), rt.as_deref()) {
                        let num = |t: &str| t == "int" || t == "float";
                        let ok = match op {
                            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => num(a) && num(b),
                            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                                (num(a) && num(b)) || (a == "string" && b == "string")
                            }
                            BinOp::Eq | BinOp::Ne => {
                                (num(a) && num(b)) || self.tipi_compatibili(a, b) || self.tipi_compatibili(b, a)
                            }
                            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                                a == "int" && b == "int"
                            }
                            BinOp::Pow => true,
                        };
                        if !ok {
                            return Err(LogyxError::new(format!(
                                "operazione '{}' non valida fra {a} e {b}",
                                binop_logyx(op)
                            )));
                        }
                    }
                    let misti = matches!((lt.as_deref(), rt.as_deref()),
                        (Some("int"), Some("float")) | (Some("float"), Some("int")));
                    let (l, r) = if misti {
                        (self.coerce(left, "float")?, self.coerce(right, "float")?)
                    } else {
                        (self.expr(left)?, self.expr(right)?)
                    };
                    Ok(format!("({} {} {})", l, binop_sym(op), r))
                }
            }
            Expr::Logical { op, left, right } => Ok(format!(
                "{}",
                {
                    let o = if *op == LogOp::And { "and" } else { "or" };
                    for lato in [left, right] {
                        if let Some(t) = self.ty_now(lato) {
                            if t != "bool" {
                                return Err(LogyxError::new(format!(
                                    "'{o}' vuole valori bool (vero/falso), trovato {t}"
                                )));
                            }
                        }
                    }
                    String::new()
                }
            ) + &format!(
                "({} {} {})",
                self.expr(left)?,
                if *op == LogOp::And { "&&" } else { "||" },
                self.expr(right)?
            )),
            Expr::List(els) => {
                if els.is_empty() {
                    return Err(LogyxError::new(
                        "il backend non deduce il tipo di una lista vuota; usa almeno un elemento",
                    ));
                }
                let ct = self.cur_types.clone();
                let any_float = els.iter().any(|x| self.type_of(x, &ct).as_deref() == Some("float"));
                // tutti gli elementi dello stesso tipo (int e float insieme vanno bene)
                let tipi: Vec<String> = els.iter().filter_map(|x| self.type_of(x, &ct)).collect();
                for t in &tipi {
                    let a = &tipi[0];
                    if !(self.tipi_compatibili(a, t) || self.tipi_compatibili(t, a)) {
                        return Err(LogyxError::new(format!(
                            "gli elementi di una lista devono avere tutti lo stesso tipo: trovati {a} e {t} \
                             (per dati di tipi diversi usa un record o una tupla)"
                        )));
                    }
                }
                let mut parts = Vec::new();
                for x in els {
                    // da variabile: copia, non "muove"; con un float nella lista gli interi diventano float
                    parts.push(if any_float { self.coerce(x, "float")? } else { self.arg(x)? });
                }
                Ok(format!("vec![{}]", parts.join(", ")))
            }
            Expr::Tuple(els) => {
                let mut parts = Vec::new();
                for x in els {
                    parts.push(self.arg(x)?);
                }
                Ok(format!("({})", parts.join(", ")))
            }
            Expr::Map(ps) => {
                if ps.is_empty() {
                    return Err(LogyxError::new(
                        "il backend non deduce il tipo di una mappa vuota; usa almeno una coppia",
                    ));
                }
                let name = format!("__m{}", self.tmp);
                self.tmp += 1;
                let mut inserts = String::new();
                for (k, v) in ps {
                    inserts += &format!("{name}.insert({}, {}); ", self.arg(k)?, self.arg(v)?);
                }
                Ok(format!(
                    "{{ let mut {name} = std::collections::HashMap::new(); {inserts}{name} }}"
                ))
            }
            Expr::Set(els) => {
                if els.is_empty() {
                    return Err(LogyxError::new(
                        "il backend non deduce il tipo di un insieme vuoto; usa almeno un elemento",
                    ));
                }
                // BTreeSet: iterazione ordinata → deterministica (come le chiavi di mappa)
                let name = format!("__set{}", self.tmp);
                self.tmp += 1;
                let mut inserts = String::new();
                for x in els {
                    inserts += &format!("{name}.insert({}); ", self.arg(x)?);
                }
                Ok(format!(
                    "{{ let mut {name} = std::collections::BTreeSet::new(); {inserts}{name} }}"
                ))
            }
            Expr::Comprehension { expr, var, iterable, cond } => {
                let (iter_rust, elem_ty) = self.comp_iter(iterable)?;
                let prev = self.cur_types.get(var).cloned();
                if let Some(t) = elem_ty {
                    self.cur_types.insert(var.clone(), Some(t));
                }
                // la variabile della comprehension è visibile nell'espressione e nel filtro
                let salvati = self.visible.clone();
                self.visible.insert(var.clone());
                let body = self.expr(expr)?;
                let cond_rust = match cond {
                    Some(c) => Some(self.expr(c)?),
                    None => None,
                };
                self.visible = salvati;
                match prev {
                    Some(p) => {
                        self.cur_types.insert(var.clone(), p);
                    }
                    None => {
                        self.cur_types.remove(var);
                    }
                }
                let push = match cond_rust {
                    Some(c) => format!("if {} {{ __comp.push({}); }}", c, body),
                    None => format!("__comp.push({});", body),
                };
                Ok(format!(
                    "{{ let mut __comp = Vec::new(); for {} in {} {{ {} }} __comp }}",
                    var, iter_rust, push
                ))
            }
            // i rami presi da una variabile si copiano (altrimenti la sorgente verrebbe "mossa")
            Expr::Ternary { cond, then, els } => Ok(format!(
                "{}",
                {
                    self.check_cond(cond, "del ternario")?;
                    String::new()
                }
            ) + &format!(
                "(if ({}) {{ {} }} else {{ {} }})",
                self.expr(cond)?,
                self.arg(then)?,
                self.arg(els)?
            )),
            Expr::In { item, coll } => {
                let coll_ty = self.type_of(coll, &self.cur_types.clone());
                let is_map = matches!(&**coll, Expr::Map(_))
                    || matches!(&**coll, Expr::Ident(n)
                        if self.kinds.get(n).map(|s| s.as_str()) == Some("map"));
                let is_set = matches!(&**coll, Expr::Set(_))
                    || matches!(&**coll, Expr::Ident(n)
                        if self.kinds.get(n).map(|s| s.as_str()) == Some("set"));
                let c = self.expr(coll)?;
                let x = self.expr(item)?;
                if coll_ty.as_deref() == Some("string") {
                    Ok(format!("(({}).contains(({}).as_str()))", c, x))
                } else if is_map || is_set {
                    // mappa → contains_key; set → contains (entrambi su &elemento)
                    let m = if is_map { "contains_key" } else { "contains" };
                    Ok(format!("(({}).{}(&({})))", c, m, x))
                } else {
                    Ok(format!("(({}).iter().any(|__e| *__e == ({})))", c, x))
                }
            }
            Expr::Try(inner) => {
                if !self.cur_fallible {
                    return Err(LogyxError::new(format!(
                        "'?' propaga un errore, ma '{}' non può fallire: dichiarala '-> tipo | error' \
                         oppure gestisci l'errore con match ok/err",
                        self.cur_fn
                    )));
                }
                self.result_ok = true;
                Ok(format!("({})?", self.expr(inner)?))
            }
            Expr::Lambda { .. } => Err(LogyxError::new(
                "le lambda |…| … sono ammesse solo come argomento di map/filter/reduce",
            )),
            Expr::Index { target, index } => {
                // indice di una lista (anche se il suo tipo non è ancora noto in forma esplicita)
                if let Expr::Ident(n) = &**target {
                    if self.kinds.get(n).map(|k| k.as_str()) == Some("list") {
                        if let Some(it) = self.ty_now(index) {
                            if it != "int" {
                                return Err(LogyxError::new(format!(
                                    "l'indice di una lista deve essere un int, trovato {it}"
                                )));
                            }
                        }
                    }
                }
                if let Some(t) = self.ty_now(target) {
                    if matches!(t.as_str(), "int" | "float" | "bool") || self.records.contains_key(&t) {
                        return Err(LogyxError::new(format!(
                            "non si può indicizzare un {t}: le parentesi [ ] valgono per liste, mappe e stringhe"
                        )));
                    }
                    let lista = t.starts_with('[') || t.starts_with("list<") || t == "string"
                        || matches!(&**target, Expr::Ident(n) if self.kinds.get(n).map(|k| k.as_str()) == Some("list"));
                    if let (true, Some(it)) = (lista, self.ty_now(index)) {
                        if it != "int" {
                            return Err(LogyxError::new(format!(
                                "l'indice di {} deve essere un int, trovato {it}",
                                if t == "string" { "una stringa" } else { "una lista" }
                            )));
                        }
                    }
                }
                if let Expr::Ident(n) = &**target {
                    if self.kinds.get(n).map(|s| s.as_str()) == Some("map") {
                        // chiave assente → errore di esecuzione con la chiave
                        self.uses_show = true;
                        return Ok(format!(
                            "{{ let __k = {}; match {}.get(&__k) {{ Some(__v) => __v.clone(), None => __lx_fail(format!(\"chiave non presente: {{}}\", __k.lx())) }} }}",
                            self.arg(index)?,
                            self.expr(target)?
                        ));
                    }
                }
                // indicizzazione di stringa: `s[i]` → il carattere come stringa di 1
                if self.type_of(target, &self.cur_types.clone()).as_deref() == Some("string") {
                    return Ok(format!(
                        "__lx_char(&({}), {})",
                        self.expr(target)?,
                        self.expr(index)?
                    ));
                }
                Ok(format!(
                    "{{ let __v = &({}); __v[__lx_idx({}, __v.len())].clone() }}",
                    self.expr(target)?,
                    self.expr(index)?
                ))
            }
            Expr::Field { target, name } => {
                // variante di enum: Nome.Variante → Nome::Variante
                if let Expr::Ident(e) = &**target {
                    if let Some(variants) = self.enums.get(e) {
                        if variants.iter().any(|(v, _)| v == name) {
                            return Ok(format!("{}::{}", e, name));
                        }
                        let nomi: Vec<&str> = variants.iter().map(|(v, _)| v.as_str()).collect();
                        return Err(LogyxError::new(format!(
                            "l'enum '{e}' non ha la variante '{name}' (varianti: {})",
                            nomi.join(", ")
                        )));
                    }
                }
                if let Some(t) = self.ty_now(target) {
                    if let Some(campi) = self.records.get(&t) {
                        if !campi.iter().any(|(f, _)| f == name) {
                            let nomi: Vec<&str> = campi.iter().map(|(f, _)| f.as_str()).collect();
                            return Err(LogyxError::new(format!(
                                "il record '{t}' non ha il campo '{name}' (campi: {})",
                                nomi.join(", ")
                            )));
                        }
                    } else if matches!(t.as_str(), "int" | "float" | "bool" | "string") || t.starts_with('[') {
                        return Err(LogyxError::new(format!(
                            "un {t} non ha campi: '.{name}' si usa solo sui record"
                        )));
                    }
                }
                Ok(format!("{}.{}.clone()", self.expr(target)?, name))
            }
            Expr::Call { callee, args } => {
                if let Expr::Ident(n) = &**callee {
                    if !self.is_user_fn(n) {
                        if let Some(t0) = args.first().and_then(|a| self.ty_now(a)) {
                            let vuole_stringa = matches!(
                                n.as_str(),
                                "upper" | "lower" | "trim" | "trim_start" | "trim_end" | "split" | "replace"
                                    | "starts_with" | "ends_with" | "substring" | "repeat" | "pad_left"
                                    | "pad_right" | "last_index_of" | "ord" | "matches" | "to_int" | "to_float"
                            );
                            if vuole_stringa && t0 != "string" {
                                return Err(LogyxError::new(format!(
                                    "'{n}' vuole una stringa come primo argomento, trovato {t0}"
                                )));
                            }
                            if n == "len" && matches!(t0.as_str(), "int" | "float" | "bool") {
                                return Err(LogyxError::new(format!(
                                    "'len' vale per stringhe e collezioni, non per un {t0}"
                                )));
                            }
                        }
                    }
                    if !result_ok && self.is_fallible_call(n) {
                        return Err(LogyxError::new(format!(
                            "'{n}' può fallire: gestisci l'errore con 'match … {{ ok v {{ … }} err e {{ … }} }}' \
                             oppure propagalo con '?' (es. {n}(…)?)"
                        )));
                    }
                }
                // costruzione di variante enum con payload: E.Var(a, b) -> E::Var(a, b)
                if let Expr::Field { target, name } = &**callee {
                    if let Expr::Ident(e) = &**target {
                        if let Some(variants) = self.enums.get(e) {
                            if variants.iter().any(|(v, _)| v == name) {
                                let mut vals = Vec::new();
                                for a in args {
                                    vals.push(self.arg(a)?);
                                }
                                return Ok(format!("{}::{}({})", e, name, vals.join(", ")));
                            }
                        }
                    }
                }
                if let Expr::Field { target, name: m } = &**callee {
                    let enum_ctor = matches!(&**target, Expr::Ident(e) if self.enums.contains_key(e));
                    if !enum_ctor {
                        return self.method_call(target, m, args, result_ok);
                    }
                }
                if let Expr::Ident(name) = &**callee {
                    // builtin aggiunti con l'audit di completezza (una funzione del
                    // programma con lo stesso nome ha la precedenza)
                    if !self.is_user_fn(name) {
                        if let Some(r) = self.extra_builtin(name, args) {
                            return r;
                        }
                    }
                    if name == "print" {
                        return Err(LogyxError::new(
                            "usa print come istruzione, non dentro un'espressione",
                        ));
                    }
                    if name == "push" {
                        return Err(LogyxError::new(
                            "usa push come istruzione, non dentro un'espressione",
                        ));
                    }
                    if name == "remove" {
                        return Err(LogyxError::new(
                            "usa remove come istruzione, non dentro un'espressione",
                        ));
                    }
                    if name == "len" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("len accetta un solo argomento"));
                        }
                        // stringa → numero di CARATTERI (come s[i] e l'interprete), non di byte
                        if self.type_of(&args[0], &self.cur_types.clone()).as_deref() == Some("string") {
                            return Ok(format!("(({}).chars().count() as i64)", self.expr(&args[0])?));
                        }
                        return Ok(format!("(({}).len() as i64)", self.expr(&args[0])?));
                    }
                    if name == "str" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("str accetta un solo argomento"));
                        }
                        return Ok(format!("format!(\"{{}}\", {})", self.show(&args[0])?));
                    }
                    if name == "int" || name == "float" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(format!("{name} accetta un solo argomento")));
                        }
                        let ct = self.cur_types.clone();
                        let at = self.type_of(&args[0], &ct);
                        let e = self.expr(&args[0])?;
                        let (rust_ty, default) =
                            if name == "int" { ("i64", "0") } else { ("f64", "0.0") };
                        return Ok(match at.as_deref() {
                            // numero -> numero: cast diretto
                            Some("int") | Some("float") => format!("(({}) as {})", e, rust_ty),
                            // stringa (o tipo non deducibile): parsing, 0 se non valido
                            _ => format!("({}).trim().parse::<{}>().unwrap_or({})", e, rust_ty, default),
                        });
                    }
                    if name == "abs" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("abs accetta un solo argomento"));
                        }
                        return Ok(format!("({}).abs()", self.expr(&args[0])?));
                    }
                    if name == "min" || name == "max" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(format!("{name} accetta due argomenti")));
                        }
                        let ct = self.cur_types.clone();
                        let (ta, tb) = (self.type_of(&args[0], &ct), self.type_of(&args[1], &ct));
                        if ta.as_deref() == Some("float") || tb.as_deref() == Some("float") {
                            // int e float misti: si confronta (e si restituisce) come float
                            return Ok(format!(
                                "(({}) as f64).{}(({}) as f64)",
                                self.expr(&args[0])?,
                                name,
                                self.expr(&args[1])?
                            ));
                        }
                        return Ok(format!(
                            "({}).{}({})",
                            self.expr(&args[0])?,
                            name,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "upper" || name == "lower" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(format!("{name} accetta un solo argomento")));
                        }
                        let method = if name == "upper" { "to_uppercase" } else { "to_lowercase" };
                        return Ok(format!("({}).{}()", self.expr(&args[0])?, method));
                    }
                    if name == "contains" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "contains accetta due argomenti: contains(lista, valore)",
                            ));
                        }
                        return Ok(format!(
                            "({}).contains(&({}))",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "has" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "has accetta due argomenti: has(mappa, chiave)",
                            ));
                        }
                        return Ok(format!(
                            "({}).contains_key(&({}))",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "keys" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("keys accetta un solo argomento: keys(mappa)"));
                        }
                        // chiavi ordinate: HashMap non è deterministico (come in to_json).
                        return Ok(format!(
                            "{{ let mut __k: Vec<_> = ({}).keys().cloned().collect(); __k.sort(); __k }}",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "values" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "values accetta un solo argomento: values(mappa)",
                            ));
                        }
                        // valori nell'ordine delle chiavi ordinate (deterministico).
                        return Ok(format!(
                            "{{ let __m = &({}); let mut __k: Vec<_> = __m.keys().cloned().collect(); \
                             __k.sort(); __k.iter().map(|__x| __m.get(__x).unwrap().clone()).collect::<Vec<_>>() }}",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "trim" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("trim accetta un solo argomento"));
                        }
                        return Ok(format!("({}).trim().to_string()", self.expr(&args[0])?));
                    }
                    if name == "read_file" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("read_file accetta un solo argomento: read_file(percorso)"));
                        }
                        // contenuto del file, o stringa vuota se non leggibile
                        return Ok(format!(
                            "std::fs::read_to_string(&({})).unwrap_or_default()",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "write_file" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "write_file accetta due argomenti: write_file(percorso, testo)",
                            ));
                        }
                        // scrive il testo nel file; true se riuscito
                        return Ok(format!(
                            "std::fs::write(&({}), &({})).is_ok()",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "file_exists" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "file_exists accetta un solo argomento: file_exists(percorso)",
                            ));
                        }
                        return Ok(format!(
                            "std::path::Path::new(&({})).exists()",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "read_line" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("read_line non accetta argomenti"));
                        }
                        // una riga da stdin, senza il newline finale ("" su EOF)
                        return Ok("{ let mut __s = String::new(); let _ = std::io::stdin().read_line(&mut __s); __s.trim_end_matches(|c| c == '\\n' || c == '\\r').to_string() }".to_string());
                    }
                    if name == "read_all" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("read_all non accetta argomenti"));
                        }
                        // tutto lo stdin come stringa
                        return Ok("{ use std::io::Read; let mut __s = String::new(); let _ = std::io::stdin().read_to_string(&mut __s); __s }".to_string());
                    }
                    if name == "env" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("env accetta un solo argomento: env(nome)"));
                        }
                        // valore della variabile d'ambiente, "" se assente
                        return Ok(format!(
                            "std::env::var(&({})).unwrap_or_default()",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "args" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("args non accetta argomenti"));
                        }
                        // argomenti da riga di comando, escluso il nome del programma
                        return Ok("std::env::args().skip(1).collect::<Vec<String>>()".to_string());
                    }
                    if name == "pow" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "pow accetta due argomenti: pow(base, esponente)",
                            ));
                        }
                        // float → powf; interi → potenza verificata (overflow, esponente negativo)
                        let ct = self.cur_types.clone();
                        if self.type_of(&args[0], &ct).as_deref() == Some("float")
                            || self.type_of(&args[1], &ct).as_deref() == Some("float")
                        {
                            return Ok(format!(
                                "(({}) as f64).powf(({}) as f64)",
                                self.expr(&args[0])?,
                                self.expr(&args[1])?
                            ));
                        }
                        return Ok(format!(
                            "__lx_pow({}, {})",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "sum" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("sum accetta un solo argomento"));
                        }
                        return Ok(format!("({}).iter().sum::<i64>()", self.expr(&args[0])?));
                    }
                    if name == "floor" || name == "ceil" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(format!("{name} accetta un solo argomento")));
                        }
                        return Ok(format!("(({}) as f64).{}() as i64", self.expr(&args[0])?, name));
                    }
                    if name == "sqrt" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("sqrt accetta un solo argomento"));
                        }
                        return Ok(format!("(({}) as f64).sqrt()", self.expr(&args[0])?));
                    }
                    // libreria matematica: funzioni f64 della std di Rust
                    if matches!(name.as_str(), "sin" | "cos" | "tan" | "exp") {
                        if args.len() != 1 {
                            return Err(LogyxError::new(format!("{name} accetta un solo argomento")));
                        }
                        return Ok(format!("(({}) as f64).{}()", self.expr(&args[0])?, name));
                    }
                    if name == "log" {
                        // log(x) = logaritmo naturale (ln)
                        if args.len() != 1 {
                            return Err(LogyxError::new("log accetta un solo argomento (ln)"));
                        }
                        return Ok(format!("(({}) as f64).ln()", self.expr(&args[0])?));
                    }
                    if name == "log10" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("log10 accetta un solo argomento"));
                        }
                        return Ok(format!("(({}) as f64).log10()", self.expr(&args[0])?));
                    }
                    if name == "pi" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("pi non accetta argomenti"));
                        }
                        return Ok("std::f64::consts::PI".to_string());
                    }
                    if name == "e" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("e non accetta argomenti"));
                        }
                        return Ok("std::f64::consts::E".to_string());
                    }
                    if name == "round" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("round accetta un solo argomento"));
                        }
                        return Ok(format!("(({}) as f64).round() as i64", self.expr(&args[0])?));
                    }
                    if name == "slice" {
                        if args.len() != 3 {
                            return Err(LogyxError::new(
                                "slice accetta tre argomenti: slice(lista, inizio, fine)",
                            ));
                        }
                        return Ok(format!(
                            "__lx_slice(&({}), {}, {})",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            self.expr(&args[2])?
                        ));
                    }
                    if name == "random" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("random non accetta argomenti"));
                        }
                        self.deps.insert("rand".to_string(), "\"0.8\"".to_string());
                        return Ok("rand::random::<f64>()".to_string());
                    }
                    if name == "index_of" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "index_of accetta due argomenti: index_of(stringa, sottostringa)",
                            ));
                        }
                        // indice in CARATTERI (non byte): coerente con s[i]/substring
                        return Ok(format!(
                            "{{ let __s = &({}); __s.find(({}).as_str()).map(|i| __s[..i].chars().count() as i64).unwrap_or(-1i64) }}",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "matches" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "matches accetta due argomenti: matches(stringa, pattern)",
                            ));
                        }
                        self.deps.insert("regex".to_string(), "\"1\"".to_string());
                        return Ok(format!(
                            "regex::Regex::new(({}).as_str()).unwrap().is_match(({}).as_str())",
                            self.expr(&args[1])?,
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "substring" {
                        if args.len() != 3 {
                            return Err(LogyxError::new(
                                "substring accetta tre argomenti: substring(stringa, inizio, fine)",
                            ));
                        }
                        // indici in CARATTERI (non byte), limiti riportati nell'intervallo valido
                        return Ok(format!(
                            "__lx_substr(&({}), {}, {})",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            self.expr(&args[2])?
                        ));
                    }
                    if name == "split" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "split accetta due argomenti: split(stringa, separatore)",
                            ));
                        }
                        // separatore vuoto → lista dei caratteri
                        return Ok(format!(
                            "__lx_split(&({}), &({}))",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "join" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "join accetta due argomenti: join(lista, separatore)",
                            ));
                        }
                        return Ok(format!(
                            "({}).join(({}).as_str())",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "replace" {
                        if args.len() != 3 {
                            return Err(LogyxError::new(
                                "replace accetta tre argomenti: replace(stringa, da, a)",
                            ));
                        }
                        return Ok(format!(
                            "({}).replace(({}).as_str(), ({}).as_str())",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            self.expr(&args[2])?
                        ));
                    }
                    if name == "starts_with" || name == "ends_with" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(format!(
                                "{name} accetta due argomenti: {name}(stringa, parte)"
                            )));
                        }
                        return Ok(format!(
                            "({}).{}(({}).as_str())",
                            self.expr(&args[0])?,
                            name,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "now" {
                        if !args.is_empty() {
                            return Err(LogyxError::new("now non accetta argomenti"));
                        }
                        return Ok("(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64)".to_string());
                    }
                    if name == "run" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "run accetta un solo argomento: run(comando)",
                            ));
                        }
                        return Ok(format!(
                            "match std::process::Command::new(\"sh\").arg(\"-c\").arg(({}).as_str()).output() {{ Ok(__o) => String::from_utf8_lossy(&__o.stdout).into_owned(), Err(_) => String::new() }}",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "run_code" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "run_code accetta un solo argomento: run_code(comando)",
                            ));
                        }
                        return Ok(format!(
                            "std::process::Command::new(\"sh\").arg(\"-c\").arg(({}).as_str()).output().map(|__o| __o.status.code().unwrap_or(-1) as i64).unwrap_or(-1)",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "format_date" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "format_date accetta un solo argomento (timestamp)",
                            ));
                        }
                        self.deps.insert("chrono".to_string(), "\"0.4\"".to_string());
                        return Ok(format!(
                            "chrono::DateTime::from_timestamp(({}), 0).unwrap().format(\"%Y-%m-%d %H:%M:%S\").to_string()",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "from_json" {
                        if args.len() != 2 {
                            return Err(LogyxError::new(
                                "from_json richiede: from_json(testo, tipo), con tipo = int/float/bool/string/Record, [tipo] o {string: tipo}",
                            ));
                        }
                        let logyx = self.json_arg_type(&args[1]).ok_or_else(|| {
                            LogyxError::new(
                                "from_json: il 2º argomento dev'essere un tipo (int/float/bool/string/Record), [tipo] o {string: tipo}",
                            )
                        })?;
                        let target = self.rust_json_target(&logyx)?;
                        self.uses_serde = true;
                        self.deps.insert(
                            "serde".to_string(),
                            "{ version = \"1\", features = [\"derive\"] }".to_string(),
                        );
                        self.deps.insert("serde_json".to_string(), "\"1\"".to_string());
                        return Ok(format!(
                            "serde_json::from_str::<{}>(&({})).unwrap()",
                            target,
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "db_open" {
                        if args.len() != 1 {
                            return Err(LogyxError::new(
                                "db_open accetta un solo argomento: db_open(percorso)",
                            ));
                        }
                        self.deps.insert(
                            "rusqlite".to_string(),
                            "{ version = \"0.31\", features = [\"bundled\"] }".to_string(),
                        );
                        return Ok(format!(
                            "std::rc::Rc::new(rusqlite::Connection::open(({}).as_str()).unwrap())",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "db_exec" {
                        if args.len() != 2 {
                            return Err(LogyxError::new("db_exec accetta: db_exec(db, sql)"));
                        }
                        self.deps.insert(
                            "rusqlite".to_string(),
                            "{ version = \"0.31\", features = [\"bundled\"] }".to_string(),
                        );
                        return Ok(format!(
                            "(({}).execute(({}).as_str(), []).unwrap() as i64)",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?
                        ));
                    }
                    if name == "db_query" {
                        if args.len() != 3 {
                            return Err(LogyxError::new(
                                "db_query richiede: db_query(db, sql, [Record])",
                            ));
                        }
                        let logyx = self.json_arg_type(&args[2]);
                        let rec = logyx
                            .as_deref()
                            .and_then(|t| t.strip_prefix("list<").and_then(|s| s.strip_suffix('>')))
                            .filter(|r| self.records.contains_key(*r))
                            .map(|r| r.to_string())
                            .ok_or_else(|| {
                                LogyxError::new("db_query: il 3º argomento dev'essere [NomeRecord]")
                            })?;
                        let fields = self.records[&rec].clone();
                        let mut inits = Vec::new();
                        for (i, (fname, _ft)) in fields.iter().enumerate() {
                            inits.push(format!("{}: row.get({})?", fname, i));
                        }
                        self.deps.insert(
                            "rusqlite".to_string(),
                            "{ version = \"0.31\", features = [\"bundled\"] }".to_string(),
                        );
                        return Ok(format!(
                            "{{ let __conn = ({}).clone(); let mut __st = __conn.prepare(({}).as_str()).unwrap(); \
                             let __rows = __st.query_map([], |row| Ok({} {{ {} }})).unwrap(); \
                             __rows.map(|__r| __r.unwrap()).collect::<Vec<{}>>() }}",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            rec,
                            inits.join(", "),
                            rec
                        ));
                    }
                    if name == "dom_set" || name == "dom_log" || name == "dom_get" {
                        if !self.wasm {
                            return Err(LogyxError::new(format!(
                                "'{name}' è disponibile solo con build-wasm (manipola il DOM dal WASM)"
                            )));
                        }
                        self.uses_dom = true;
                        if name == "dom_set" {
                            if args.len() != 2 {
                                return Err(LogyxError::new(
                                    "dom_set accetta: dom_set(selettore, testo)",
                                ));
                            }
                            return Ok(format!(
                                "{{ let __s = {}; let __v = {}; unsafe {{ __logyx_dom_set(__s.as_ptr() as i32, __s.len() as i32, __v.as_ptr() as i32, __v.len() as i32) }} }}",
                                self.expr(&args[0])?,
                                self.expr(&args[1])?
                            ));
                        }
                        if name == "dom_log" {
                            if args.len() != 1 {
                                return Err(LogyxError::new("dom_log accetta un solo argomento"));
                            }
                            return Ok(format!(
                                "{{ let __s = {}; unsafe {{ __logyx_dom_log(__s.as_ptr() as i32, __s.len() as i32) }} }}",
                                self.expr(&args[0])?
                            ));
                        }
                        // dom_get(selettore) -> string
                        if args.len() != 1 {
                            return Err(LogyxError::new("dom_get accetta un solo argomento"));
                        }
                        return Ok(format!(
                            "{{ let __s = {}; let __p = unsafe {{ __logyx_dom_get(__s.as_ptr() as i32, __s.len() as i32) }}; unsafe {{ __logyx_recv_str(__p) }} }}",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "sha256" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("sha256 accetta un solo argomento"));
                        }
                        self.deps.insert("sha2".to_string(), "\"0.10\"".to_string());
                        return Ok(format!(
                            "{{ use sha2::{{Sha256, Digest}}; let mut __h = Sha256::new(); __h.update(({}).as_bytes()); format!(\"{{:x}}\", __h.finalize()) }}",
                            self.expr(&args[0])?
                        ));
                    }
                    if name == "to_json" {
                        if args.len() != 1 {
                            return Err(LogyxError::new("to_json accetta un solo argomento"));
                        }
                        let ta = self.json_type_of(&args[0]).ok_or_else(|| {
                            LogyxError::new("to_json: non riesco a dedurre il tipo dell'argomento")
                        })?;
                        self.uses_json = true;
                        let ex = self.expr(&args[0])?;
                        return self.json_value(&ex, &ta);
                    }
                    if name == "map" {
                        if args.len() != 2 {
                            return Err(LogyxError::new("map accetta due argomenti: map(lista, funzione)"));
                        }
                        let cl = self.lambda_closure(&args[1], 1, "map(lista, funzione)")?;
                        return Ok(format!(
                            "({}).iter().cloned().map({}).collect::<Vec<_>>()",
                            self.expr(&args[0])?,
                            cl
                        ));
                    }
                    if name == "filter" {
                        if args.len() != 2 {
                            return Err(LogyxError::new("filter accetta due argomenti: filter(lista, funzione)"));
                        }
                        let cl = self.lambda_closure(&args[1], 1, "filter(lista, funzione)")?;
                        return Ok(format!(
                            "({}).iter().cloned().filter({}).collect::<Vec<_>>()",
                            self.expr(&args[0])?,
                            cl
                        ));
                    }
                    if name == "reduce" {
                        if args.len() != 3 {
                            return Err(LogyxError::new(
                                "reduce accetta tre argomenti: reduce(lista, iniziale, funzione)",
                            ));
                        }
                        let cl = self.lambda_closure(&args[2], 2, "reduce(lista, iniziale, funzione)")?;
                        return Ok(format!(
                            "({}).iter().cloned().fold({}, {})",
                            self.expr(&args[0])?,
                            self.expr(&args[1])?,
                            cl
                        ));
                    }
                    if name == "sort" {
                        return Err(LogyxError::new(
                            "usa sort come istruzione, non dentro un'espressione",
                        ));
                    }
                    // costruzione di un record: Nome(v1, v2, ...) posizionale
                    if let Some(fields) = self.records.get(name).cloned() {
                        if args.len() != fields.len() {
                            return Err(LogyxError::new(format!(
                                "il record '{}' ha {} campi, forniti {}",
                                name,
                                fields.len(),
                                args.len()
                            )));
                        }
                        let mut parts = Vec::new();
                        for ((fname, ftype), arg) in fields.iter().zip(args.iter()) {
                            parts.push(format!("{}: {}", fname, self.coerce(arg, ftype)?));
                        }
                        return Ok(format!("{} {{ {} }}", name, parts.join(", ")));
                    }
                }
                // chiamata di un valore funzione (variabile di tipo funzione): (*g)(args)
                if let Expr::Ident(g) = &**callee {
                    if matches!(self.cur_types.get(g), Some(Some(t)) if parse_fn_type(t).is_some()) {
                        let mut a = Vec::new();
                        for arg in args {
                            a.push(self.arg(arg)?);
                        }
                        return Ok(format!("(*{})({})", g, a.join(", ")));
                    }
                }
                // chiamata a funzione definita: gli argomenti destinati a un parametro di
                // tipo funzione diventano valori funzione (Rc<dyn Fn>)
                if let Expr::Ident(name) = &**callee {
                    if let Some(order) = self.param_order.get(name).cloned() {
                        let ptypes = self.ptype.get(name).cloned().unwrap_or_default();
                        // varargs: l'ultimo parametro raccoglie gli argomenti in coda in un vec![…]
                        if *self.variadic.get(name).unwrap_or(&false) {
                            let fixed = order.len() - 1;
                            if args.len() < fixed {
                                return Err(LogyxError::new(format!(
                                    "la funzione '{}' attende almeno {} argomenti, ricevuti {}",
                                    name,
                                    fixed,
                                    args.len()
                                )));
                            }
                            let mut a = Vec::new();
                            for (i, arg) in args.iter().take(fixed).enumerate() {
                                let expected =
                                    order.get(i).and_then(|pn| ptypes.get(pn)).cloned().flatten();
                                match &expected {
                                    Some(et) if parse_fn_type(et).is_some() => {
                                        a.push(self.fn_value_arg(arg, et)?)
                                    }
                                    _ => a.push(self.arg_for(name, i, arg, &expected)?),
                                }
                            }
                            let mut rest = Vec::new();
                            for arg in &args[fixed..] {
                                rest.push(self.arg(arg)?);
                            }
                            // il parametro varargs è una lista: per riferimento come le altre
                            let v = format!("vec![{}]", rest.join(", "));
                            a.push(match self.param_modes.get(name).and_then(|m| m.get(fixed)).copied() {
                                Some(1) => format!("&{v}"),
                                Some(2) => format!("&mut {v}"),
                                _ => v,
                            });
                            return Ok(format!("{}({})", rust_fn(name), a.join(", ")));
                        }
                        let defs = self.defaults.get(name).cloned().unwrap_or_default();
                        let obbligatori = (0..order.len())
                            .filter(|i| defs.get(*i).map_or(true, |d| d.is_none()))
                            .count();
                        if args.len() > order.len() || args.len() < obbligatori {
                            let quanti = if obbligatori == order.len() {
                                format!("{}", order.len())
                            } else {
                                format!("da {} a {}", obbligatori, order.len())
                            };
                            return Err(LogyxError::new(format!(
                                "'{}' accetta {} argomento/i ({}), ricevuti {}",
                                name,
                                quanti,
                                order.join(", "),
                                args.len()
                            )));
                        }
                        // argomenti mancanti in coda → riempiti con i valori di default
                        let mut all: Vec<Expr> = args.to_vec();
                        if all.len() < order.len() {
                            for d in defs.iter().skip(all.len()) {
                                match d {
                                    Some(e) => all.push(e.clone()),
                                    None => break,
                                }
                            }
                        }
                        let mut a = Vec::new();
                        for (i, arg) in all.iter().enumerate() {
                            let expected =
                                order.get(i).and_then(|pn| ptypes.get(pn)).cloned().flatten();
                            match &expected {
                                Some(et) if parse_fn_type(et).is_some() => {
                                    a.push(self.fn_value_arg(arg, et)?)
                                }
                                _ => a.push(self.arg_for(name, i, arg, &expected)?),
                            }
                        }
                        return Ok(format!("{}({})", rust_fn(name), a.join(", ")));
                    }
                }
                if let Expr::Ident(n) = &**callee {
                    let is_var = self.visible.contains(n) || self.cur_types.contains_key(n);
                    if !is_var && !self.ptype.contains_key(n) {
                        return Err(LogyxError::new(format!("funzione non definita: '{n}'")));
                    }
                    if is_var && !self.ptype.contains_key(n) {
                        return Err(LogyxError::new(format!(
                            "'{n}' non è una funzione: non si può chiamare"
                        )));
                    }
                }
                let mut a = Vec::new();
                for arg in args {
                    a.push(self.arg(arg)?);
                }
                Ok(format!("{}({})", self.expr(callee)?, a.join(", ")))
            }
        }
    }
}

fn collect_return_values<'a>(stmts: &'a [Stmt], out: &mut Vec<&'a Expr>) {
    for s in stmts {
        match s {
            Stmt::Return(Some(e)) => out.push(e),
            Stmt::If { then_block, else_block, .. } => {
                collect_return_values(then_block, out);
                if let Some(b) = else_block {
                    collect_return_values(b, out);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => collect_return_values(body, out),
            Stmt::Match { ok_block, err_block, .. } => {
                collect_return_values(ok_block, out);
                collect_return_values(err_block, out);
            }
            Stmt::MatchValue { cases, else_block, .. } => {
                for (_, blk) in cases {
                    collect_return_values(blk, out);
                }
                if let Some(eb) = else_block {
                    collect_return_values(eb, out);
                }
            }
            Stmt::MatchEnum { cases, else_block, .. } => {
                for c in cases {
                    collect_return_values(&c.block, out);
                }
                if let Some(eb) = else_block {
                    collect_return_values(eb, out);
                }
            }
            _ => {}
        }
    }
}
