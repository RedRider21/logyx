// Copyright (C) 2026 Daniele Deplano (RedRider21)
// SPDX-License-Identifier: AGPL-3.0-or-later
//! logyxc — compilatore di Logyx (Fase 1 del bootstrap).
//!
//! Comandi:
//!   logyxc tokens <file.logyx>    stampa i token del file
//!   logyxc parse  <file.logyx>    stampa l'AST del file
//!   logyxc gen    <file.logyx>    stampa il codice Rust generato
//!   logyxc build  <file.logyx>    genera il .rs e compila con rustc (se presente)

mod ast;
mod codegen;
mod error;
mod lexer;
mod modules;
mod parser;
mod token;

use std::process::exit;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("");
    // flag (--...) separati dagli argomenti posizionali
    let rest: Vec<&str> = args.iter().skip(2).map(|s| s.as_str()).collect();
    let harden = rest.contains(&"--harden");
    let positional: Vec<&str> = rest.iter().copied().filter(|a| !a.starts_with("--")).collect();
    let file = positional.first().copied();
    let arg2 = positional.get(1).copied();
    let result = match (cmd, file) {
        ("tokens", Some(p)) => run_tokens(p),
        ("parse", Some(p)) => run_parse(p),
        ("gen", Some(p)) => run_gen(p),
        ("build", Some(p)) => run_build(p, harden),
        ("build-wasm", Some(p)) => run_build_wasm(p),
        ("render", Some(p)) => run_render(p, arg2.unwrap_or("/")),
        ("build-server", Some(p)) => run_build_server(p),
        ("serve", Some(p)) => run_serve(p, arg2.unwrap_or("8080")),
        _ => {
            eprintln!(
                "uso: logyxc <tokens|parse|gen|build|build-wasm|render|build-server|serve> \
                 <file.logyx> [--harden] [percorso-route | porta]"
            );
            exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("Errore: {e}");
        exit(1);
    }
}

fn generate_rust(path: &str) -> Result<String, error::LogyxError> {
    let items = modules::load_program(path)?;
    codegen::Codegen::new().generate(&items)
}

fn run_gen(path: &str) -> Result<(), error::LogyxError> {
    print!("{}", generate_rust(path)?);
    Ok(())
}

fn run_build(path: &str, harden: bool) -> Result<(), error::LogyxError> {
    let items = modules::load_program(path)?;
    let mut cg = codegen::Codegen::new();
    let rust = cg.generate(&items)?;
    let deps = cg.deps.clone();
    if deps.is_empty() {
        build_rustc(path, &rust, harden)
    } else {
        build_cargo(path, &rust, &deps, harden)
    }
}

/// Fase 0 web→WASM: compila le funzioni del nucleo a WebAssembly (tipi numerici)
/// e genera una pagina HTML che le invoca dal browser.
fn run_build_wasm(path: &str) -> Result<(), error::LogyxError> {
    use ast::Item;
    let items = modules::load_program(path)?;
    let mut cg = codegen::Codegen::new();
    cg.set_wasm_mode(true);
    let rust = cg.generate(&items)?;
    let deps = cg.deps.clone();
    let uses_dom = cg.uses_dom;
    let names: Vec<String> = items
        .iter()
        .filter_map(|it| if let Item::Func(f) = it { Some(f.name.clone()) } else { None })
        .collect();
    let exports = cg.wasm_exports(&names);
    if exports.is_empty() {
        return Err(error::LogyxError::new(
            "build-wasm: nessuna funzione esportabile a WASM \
             (firma fatta di int/float/bool/string)",
        ));
    }
    // wrapper esportati verso WASM. int/bool -> i32 (così JS usa Number, non BigInt);
    // float -> f64; string -> i32 (puntatore, ABI a memoria lineare, vedi design/web-wasm-fase1.md).
    let wasm_ret_ty = |t: &str| if t == "float" { "f64" } else { "i32" };
    let has_string =
        exports.iter().any(|e| e.ret == "string" || e.params.iter().any(|(_, t)| t == "string"));
    let mut wrappers = String::new();
    if has_string || uses_dom {
        // Helper della ABI stringhe: allocatore condiviso con JS + ricostruzione/ritorno di String.
        wrappers += "\
use std::alloc::{alloc as __ralloc, dealloc as __rdealloc, Layout};

#[export_name = \"__logyx_alloc\"]
pub extern \"C\" fn __logyx_alloc(len: i32) -> i32 {
    let n = (len.max(0) as usize).max(1);
    unsafe { __ralloc(Layout::from_size_align(n, 1).unwrap()) as i32 }
}

#[export_name = \"__logyx_free\"]
pub extern \"C\" fn __logyx_free(ptr: i32, len: i32) {
    let n = (len.max(0) as usize).max(1);
    unsafe { __rdealloc(ptr as *mut u8, Layout::from_size_align(n, 1).unwrap()); }
}

unsafe fn __logyx_take_str(ptr: i32, len: i32) -> String {
    let n = len.max(0) as usize;
    let v = std::slice::from_raw_parts(ptr as *const u8, n).to_vec();
    __rdealloc(ptr as *mut u8, Layout::from_size_align(n.max(1), 1).unwrap());
    String::from_utf8_lossy(&v).into_owned()
}

fn __logyx_ret_str(s: String) -> i32 {
    let b = s.into_bytes();
    let total = 4 + b.len();
    let layout = Layout::from_size_align(total.max(1), 1).unwrap();
    unsafe {
        let p = __ralloc(layout);
        let lb = (b.len() as u32).to_le_bytes();
        std::ptr::copy_nonoverlapping(lb.as_ptr(), p, 4);
        if !b.is_empty() { std::ptr::copy_nonoverlapping(b.as_ptr(), p.add(4), b.len()); }
        p as i32
    }
}

";
    }
    if uses_dom {
        // import dal lato JS (modulo \"env\") + ricezione di una stringa restituita da JS
        wrappers += "\
#[link(wasm_import_module = \"env\")]
extern \"C\" {
    fn __logyx_dom_set(sp: i32, sl: i32, vp: i32, vl: i32);
    fn __logyx_dom_log(sp: i32, sl: i32);
    fn __logyx_dom_get(sp: i32, sl: i32) -> i32;
}

unsafe fn __logyx_recv_str(ptr: i32) -> String {
    let p = ptr as *const u8;
    let len = (*p as u32
        | ((*p.add(1) as u32) << 8)
        | ((*p.add(2) as u32) << 16)
        | ((*p.add(3) as u32) << 24)) as usize;
    let v = std::slice::from_raw_parts(p.add(4), len).to_vec();
    __rdealloc(ptr as *mut u8, Layout::from_size_align((4 + len).max(1), 1).unwrap());
    String::from_utf8_lossy(&v).into_owned()
}

";
    }
    for e in &exports {
        let mut params = Vec::new();
        let mut prologue = String::new();
        let mut argvals = Vec::new();
        for (n, t) in &e.params {
            match t.as_str() {
                "string" => {
                    params.push(format!("{n}_ptr: i32, {n}_len: i32"));
                    prologue +=
                        &format!("    let {n} = unsafe {{ __logyx_take_str({n}_ptr, {n}_len) }};\n");
                    argvals.push(n.clone());
                }
                "int" => {
                    params.push(format!("{n}: i32"));
                    argvals.push(format!("{n} as i64"));
                }
                "bool" => {
                    params.push(format!("{n}: i32"));
                    argvals.push(format!("({n} != 0)"));
                }
                _ => {
                    params.push(format!("{n}: f64")); // float
                    argvals.push(n.clone());
                }
            }
        }
        let call = format!("{}({})", e.name, argvals.join(", "));
        let body = match e.ret.as_str() {
            "string" => format!("__logyx_ret_str({call})"),
            "int" | "bool" => format!("({call}) as i32"),
            "void" => format!("{call};"),
            _ => call, // float
        };
        let ret_decl = if e.ret == "void" {
            String::new()
        } else {
            format!(" -> {}", wasm_ret_ty(&e.ret))
        };
        wrappers += &format!(
            "#[export_name = \"{}\"]\npub extern \"C\" fn __wasm_{}({}){} {{\n{}    {}\n}}\n\n",
            e.name,
            e.name,
            params.join(", "),
            ret_decl,
            prologue,
            body
        );
    }
    let lib = format!("#![allow(dead_code, unused)]\n\n{}\n{}", rust, wrappers);
    // crate cdylib
    let dir = format!("{}_wasm", strip_ext(path));
    std::fs::create_dir_all(format!("{dir}/src")).map_err(|e| error::LogyxError::new(format!("{dir}: {e}")))?;
    let mut toml = String::from(
        "[package]\nname = \"logyxwasm\"\nversion = \"0.0.1\"\nedition = \"2021\"\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\npath = \"src/lib.rs\"\n\n[dependencies]\n",
    );
    let mut keys: Vec<&String> = deps.keys().collect();
    keys.sort();
    for k in &keys {
        toml += &format!("{} = {}\n", k, deps[*k]);
    }
    toml += "\n[profile.release]\nopt-level = \"z\"\nlto = true\noverflow-checks = true\n";
    std::fs::write(format!("{dir}/Cargo.toml"), toml)
        .map_err(|e| error::LogyxError::new(format!("{dir}/Cargo.toml: {e}")))?;
    std::fs::write(format!("{dir}/src/lib.rs"), lib)
        .map_err(|e| error::LogyxError::new(format!("{dir}/src/lib.rs: {e}")))?;
    if !which("cargo") {
        return Err(error::LogyxError::new("cargo non installato"));
    }
    let comp = std::process::Command::new("cargo")
        .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
        .current_dir(&dir)
        .output()
        .map_err(|e| error::LogyxError::new(format!("cargo: {e}")))?;
    if !comp.status.success() {
        return Err(errore_interno(path, &comp.stderr));
    }
    let wasm_src = format!("{dir}/target/wasm32-unknown-unknown/release/logyxwasm.wasm");
    let base = strip_ext(path);
    let wasm_out = format!("{base}.wasm");
    let html_out = format!("{base}.html");
    std::fs::copy(&wasm_src, &wasm_out).map_err(|e| error::LogyxError::new(format!("{wasm_out}: {e}")))?;
    let wasm_name = std::path::Path::new(&wasm_out)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or(wasm_out.clone());
    std::fs::write(&html_out, wasm_demo_html(&wasm_name, &exports, uses_dom))
        .map_err(|e| error::LogyxError::new(format!("{html_out}: {e}")))?;
    let fn_list: Vec<String> = exports
        .iter()
        .map(|e| format!("{}({})", e.name, e.params.len()))
        .collect();
    println!("// WASM generato: {wasm_out}");
    println!("// Pagina demo: {html_out}  (funzioni: {})", fn_list.join(", "));
    let html_name = wasm_name.replace(".wasm", ".html");
    println!("Apri nel browser servendo la cartella, es.:");
    println!("  python3 -m http.server --directory {} 8000", parent_dir(&html_out));
    println!("  poi apri http://localhost:8000/{html_name}");
    Ok(())
}

fn parent_dir(p: &str) -> String {
    std::path::Path::new(p)
        .parent()
        .map(|d| d.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".".to_string())
}

fn wasm_demo_html(wasm_name: &str, exports: &[codegen::ExportSig], uses_dom: bool) -> String {
    // Sandbox DOM + import host (solo se il programma usa i builtin dom_*).
    let dom_sandbox = if uses_dom {
        "<p>Sandbox DOM (bersagli per <code>dom_set</code>/<code>dom_get</code>): \
         <input id=\"in\" type=\"text\" placeholder=\"#in\"> \
         <span id=\"out\" style=\"font-weight:700;color:#5b4be1\">#out</span></p>"
    } else {
        ""
    };
    let dom_imports = if uses_dom {
        r#"
  function __readStr(ptr, len) { return dec.decode(new Uint8Array(ex.memory.buffer, ptr, len)); }
  function __writeStr(s) {
    const b = enc.encode(s), ptr = ex.__logyx_alloc(4 + b.length), m = new Uint8Array(ex.memory.buffer);
    m[ptr] = b.length & 255; m[ptr+1] = (b.length>>8)&255; m[ptr+2] = (b.length>>16)&255; m[ptr+3] = (b.length>>24)&255;
    new Uint8Array(ex.memory.buffer, ptr + 4, b.length).set(b);
    return ptr;
  }
  imports.env = {
    __logyx_dom_set: (sp, sl, vp, vl) => { const el = document.querySelector(__readStr(sp, sl)); if (el) el.textContent = __readStr(vp, vl); },
    __logyx_dom_log: (sp, sl) => { console.log(__readStr(sp, sl)); },
    __logyx_dom_get: (sp, sl) => { const el = document.querySelector(__readStr(sp, sl)); const s = el ? (el.value != null ? el.value : el.textContent) : ""; return __writeStr(s); },
  };"#
    } else {
        ""
    };
    wasm_demo_html_impl(wasm_name, exports, dom_sandbox, dom_imports)
}

fn wasm_demo_html_impl(
    wasm_name: &str,
    exports: &[codegen::ExportSig],
    dom_sandbox: &str,
    dom_imports: &str,
) -> String {
    // Descrittore JS delle firme: guida sia la UI sia il marshalling degli argomenti.
    let sigs = exports
        .iter()
        .map(|e| {
            let ps = e
                .params
                .iter()
                .map(|(_, t)| format!("\"{}\"", t))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{name:\"{}\",params:[{}],ret:\"{}\"}}", e.name, ps, e.ret)
        })
        .collect::<Vec<_>>()
        .join(",\n    ");
    format!(
        r#"<!doctype html>
<html lang="it">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Logyx → WebAssembly</title>
<style>
  body{{font-family:-apple-system,Segoe UI,Roboto,sans-serif; max-width:680px; margin:40px auto; padding:0 20px; color:#171a2b}}
  h1{{letter-spacing:-.02em}}
  .fn{{border:1px solid #e3e5ef; border-radius:12px; padding:14px 16px; margin:12px 0}}
  code{{font-family:ui-monospace,monospace; color:#5b4be1; font-weight:600}}
  input{{padding:4px 6px; margin:0 2px}}
  input[type=number]{{width:70px}}
  input[type=text]{{width:170px}}
  button{{margin-left:8px; padding:5px 12px; border-radius:8px; border:1px solid #5b4be1; background:#5b4be1; color:#fff; cursor:pointer}}
  .res{{font-weight:700; color:#5b4be1; margin-left:8px; word-break:break-word}}
</style>
</head>
<body>
<h1>Logyx → WebAssembly</h1>
<p>Funzioni di Logyx compilate a WASM e invocate direttamente nel browser. Le stringhe passano il
confine JS↔WASM tramite la memoria lineare del modulo (ABI minimale, nessun <code>wasm-bindgen</code>).</p>
{dom_sandbox}
<div id="app">caricamento…</div>
<script>
const SIGS = [
    {sigs}
];
const enc = new TextEncoder(), dec = new TextDecoder();
let ex;
let imports = {{}};{dom_imports}
function callFn(sig, raw) {{
  const args = [];
  for (let i = 0; i < sig.params.length; i++) {{
    const t = sig.params[i];
    if (t === "string") {{
      const bytes = enc.encode(raw[i] != null ? String(raw[i]) : "");
      const ptr = ex.__logyx_alloc(bytes.length);
      new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
      args.push(ptr, bytes.length);
    }} else if (t === "bool") {{
      args.push(Number(raw[i]) ? 1 : 0);
    }} else {{
      args.push(Number(raw[i]));
    }}
  }}
  const r = ex[sig.name](...args);
  if (sig.ret === "void") return "(fatto)";
  if (sig.ret === "string") {{
    const m = new Uint8Array(ex.memory.buffer);
    const len = m[r] | (m[r + 1] << 8) | (m[r + 2] << 16) | (m[r + 3] * 16777216);
    const out = dec.decode(m.subarray(r + 4, r + 4 + len));
    ex.__logyx_free(r, 4 + len);
    return out;
  }}
  if (sig.ret === "bool") return (r !== 0);
  return r;
}}
(async () => {{
  const app = document.getElementById("app");
  try {{
    const bytes = await (await fetch("{wasm}")).arrayBuffer();
    const {{ instance }} = await WebAssembly.instantiate(bytes, imports);
    ex = instance.exports;
    app.innerHTML = "";
    for (const sig of SIGS) {{
      const div = document.createElement("div"); div.className = "fn";
      const lab = document.createElement("span"); lab.innerHTML = "<code>" + sig.name + "</code> ( ";
      div.appendChild(lab);
      const inputs = [];
      sig.params.forEach((t, i) => {{
        const inp = document.createElement("input");
        if (t === "string") {{ inp.type = "text"; inp.placeholder = "testo"; }}
        else {{ inp.type = "number"; inp.value = "0"; }}
        inputs.push(inp); div.appendChild(inp);
        if (i < sig.params.length - 1) div.appendChild(document.createTextNode(", "));
      }});
      div.appendChild(document.createTextNode(" ) "));
      const btn = document.createElement("button"); btn.textContent = "esegui";
      const res = document.createElement("span"); res.className = "res";
      btn.onclick = () => {{
        try {{ res.textContent = "= " + callFn(sig, inputs.map(x => x.value)); }}
        catch (e) {{ res.textContent = "errore: " + e; }}
      }};
      div.appendChild(btn); div.appendChild(res);
      app.appendChild(div);
    }}
  }} catch (e) {{
    app.textContent = "Errore nel caricare il WASM: " + e + " (servi la pagina via http, non file://)";
  }}
}})();
</script>
</body>
</html>
"#,
        wasm = wasm_name,
        sigs = sigs,
        dom_sandbox = dom_sandbox,
        dom_imports = dom_imports
    )
}

/// Web Fase 2a: compila il file (route + render) a un binario server nativo e ne
/// stampa l'HTML reso per il percorso `route_path` (come `python main.py render`).
fn run_render(path: &str, route_path: &str) -> Result<(), error::LogyxError> {
    let items = modules::load_program(path)?;
    let mut cg = codegen::Codegen::new();
    let rust = cg.generate(&items)?;
    if !cg.deps.is_empty() {
        return Err(error::LogyxError::new(
            "render: i file con dipendenze da crate ('use rust') non sono ancora supportati",
        ));
    }
    if !which("rustc") {
        return Err(error::LogyxError::new("rustc non installato"));
    }
    let out_rs = change_ext(path, "rs");
    std::fs::write(&out_rs, &rust).map_err(|e| error::LogyxError::new(format!("{out_rs}: {e}")))?;
    let bin = local_exe(strip_ext(path) + "_bin");
    let comp = std::process::Command::new("rustc")
        .args(["-O", "-C", "overflow-checks=on", &out_rs, "-o", &bin])
        .output()
        .map_err(|e| error::LogyxError::new(format!("rustc: {e}")))?;
    if !comp.status.success() {
        return Err(errore_interno(path, &comp.stderr));
    }
    let run = std::process::Command::new(&bin)
        .arg(route_path)
        .output()
        .map_err(|e| error::LogyxError::new(format!("{bin}: {e}")))?;
    print!("{}", String::from_utf8_lossy(&run.stdout));
    if !run.status.success() {
        eprint!("{}", String::from_utf8_lossy(&run.stderr));
        return Err(error::LogyxError::new("render: route non trovata"));
    }
    Ok(())
}

fn build_rustc(path: &str, rust: &str, harden: bool) -> Result<(), error::LogyxError> {
    let out_rs = change_ext(path, "rs");
    std::fs::write(&out_rs, rust).map_err(|e| error::LogyxError::new(format!("{out_rs}: {e}")))?;
    println!("// Rust generato in {out_rs}");
    if !which("rustc") {
        println!("──── rustc non installato ────");
        println!("Per compilare:  rustc -O {out_rs} -o app && ./app");
        return Ok(());
    }
    let bin = local_exe(strip_ext(path) + "_bin");
    // overflow-checks sempre: gli interi di Logyx sono verificati in ogni build
    let mut rustc_args: Vec<&str> = vec!["-O", "-C", "overflow-checks=on", &out_rs, "-o", &bin];
    if harden {
        // hardening: niente unwinding sfruttabile, simboli rimossi
        rustc_args.extend(["-C", "panic=abort", "-C", "strip=symbols"]);
        println!("// build hardened (panic=abort, overflow-checks, strip)");
    }
    let comp = std::process::Command::new("rustc")
        .args(&rustc_args)
        .output()
        .map_err(|e| error::LogyxError::new(format!("rustc: {e}")))?;
    if !comp.status.success() {
        return Err(errore_interno(path, &comp.stderr));
    }
    if harden {
        write_checksum(&bin);
    }
    println!("──── esecuzione del binario nativo ────");
    let run = std::process::Command::new(&bin)
        .output()
        .map_err(|e| error::LogyxError::new(format!("{bin}: {e}")))?;
    print!("{}", String::from_utf8_lossy(&run.stdout));
    Ok(())
}

/// Scrive accanto al binario il suo SHA-256 (`<bin>.sha256`, formato `sha256sum`),
/// per la verifica d'integrità: `sha256sum -c <bin>.sha256`. Richiede `sha256sum`.
fn write_checksum(bin: &str) {
    if !which("sha256sum") {
        println!("// (sha256sum non trovato: checksum saltato)");
        return;
    }
    if let Ok(out) = std::process::Command::new("sha256sum").arg(bin).output() {
        if out.status.success() {
            let line = String::from_utf8_lossy(&out.stdout).to_string();
            let sum_path = format!("{bin}.sha256");
            if std::fs::write(&sum_path, line.as_bytes()).is_ok() {
                let hash = line.split_whitespace().next().unwrap_or("");
                println!("// checksum SHA-256: {hash}");
                println!("//   scritto in {sum_path} — verifica: sha256sum -c {sum_path}");
            }
        }
    }
}

/// Web Fase 2b: genera un progetto cargo con il server HTTP (`tiny_http`) e lo
/// compila; ritorna il percorso del binario (senza avviarlo).
fn compile_server(path: &str) -> Result<String, error::LogyxError> {
    let items = modules::load_program(path)?;
    let mut cg = codegen::Codegen::new();
    cg.set_server_mode(true);
    let rust = cg.generate(&items)?;
    if !which("cargo") {
        return Err(error::LogyxError::new("cargo non installato"));
    }
    let dir = format!("{}_server", strip_ext(path));
    std::fs::create_dir_all(format!("{dir}/src"))
        .map_err(|e| error::LogyxError::new(format!("{dir}: {e}")))?;
    let mut keys: Vec<&String> = cg.deps.keys().collect();
    keys.sort();
    let mut toml = String::from(
        "[package]\nname = \"logyxserver\"\nversion = \"0.0.1\"\nedition = \"2021\"\n\n[dependencies]\n",
    );
    for k in &keys {
        toml += &format!("{} = {}\n", k, cg.deps[*k]);
    }
    toml += "\n[[bin]]\nname = \"logyxserver\"\npath = \"src/main.rs\"\n\n[profile.release]\nopt-level = 3\noverflow-checks = true\n";
    std::fs::write(format!("{dir}/Cargo.toml"), toml)
        .map_err(|e| error::LogyxError::new(format!("{dir}/Cargo.toml: {e}")))?;
    std::fs::write(format!("{dir}/src/main.rs"), &rust)
        .map_err(|e| error::LogyxError::new(format!("{dir}/src/main.rs: {e}")))?;
    let comp = std::process::Command::new("cargo")
        .args(["build", "--release"])
        .current_dir(&dir)
        .output()
        .map_err(|e| error::LogyxError::new(format!("cargo: {e}")))?;
    if !comp.status.success() {
        return Err(errore_interno(path, &comp.stderr));
    }
    Ok(format!("{dir}/target/release/logyxserver"))
}

fn run_build_server(path: &str) -> Result<(), error::LogyxError> {
    let bin = compile_server(path)?;
    println!("// server compilato: {bin}");
    println!("Avvialo con:  {bin} [porta]   (default 8080)");
    Ok(())
}

fn run_serve(path: &str, port: &str) -> Result<(), error::LogyxError> {
    let bin = compile_server(path)?;
    // esecuzione in foreground (eredita stdout/stderr): bloccante fino a Ctrl-C.
    let status = std::process::Command::new(&bin)
        .arg(port)
        .status()
        .map_err(|e| error::LogyxError::new(format!("{bin}: {e}")))?;
    if !status.success() {
        return Err(error::LogyxError::new("il server è terminato con errore"));
    }
    Ok(())
}

fn build_cargo(
    path: &str,
    rust: &str,
    deps: &std::collections::HashMap<String, String>,
    harden: bool,
) -> Result<(), error::LogyxError> {
    let dir = format!("{}_cargo", strip_ext(path));
    std::fs::create_dir_all(format!("{dir}/src"))
        .map_err(|e| error::LogyxError::new(format!("{dir}: {e}")))?;
    let mut keys: Vec<&String> = deps.keys().collect();
    keys.sort();
    let mut toml = String::from(
        "[package]\nname = \"logyxprog\"\nversion = \"0.0.1\"\nedition = \"2021\"\n\n[dependencies]\n",
    );
    for k in &keys {
        toml += &format!("{} = {}\n", k, deps[*k]);
    }
    if harden {
        // hardening: profilo release blindato
        toml += "\n[[bin]]\nname = \"logyxprog\"\npath = \"src/main.rs\"\n\n\
                 [profile.release]\nopt-level = 3\noverflow-checks = true\nlto = true\ncodegen-units = 1\n\
                 panic = \"abort\"\noverflow-checks = true\nstrip = true\n";
        println!("// build hardened (panic=abort, overflow-checks, strip, lto)");
    } else {
        toml += "\n[[bin]]\nname = \"logyxprog\"\npath = \"src/main.rs\"\n\n[profile.release]\nopt-level = 3\noverflow-checks = true\n";
    }
    std::fs::write(format!("{dir}/Cargo.toml"), toml)
        .map_err(|e| error::LogyxError::new(format!("{dir}/Cargo.toml: {e}")))?;
    std::fs::write(format!("{dir}/src/main.rs"), rust)
        .map_err(|e| error::LogyxError::new(format!("{dir}/src/main.rs: {e}")))?;
    let names: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    println!("// progetto cargo in {dir} (dipendenze: {})", names.join(", "));
    if !which("cargo") {
        println!("──── cargo non installato ────");
        return Ok(());
    }
    let comp = std::process::Command::new("cargo")
        .args(["build", "--release"])
        .current_dir(&dir)
        .output()
        .map_err(|e| error::LogyxError::new(format!("cargo: {e}")))?;
    if !comp.status.success() {
        return Err(errore_interno(path, &comp.stderr));
    }
    if harden {
        write_checksum(&format!("{dir}/target/release/logyxprog"));
    }
    println!("──── esecuzione del binario nativo ────");
    let run = std::process::Command::new(format!("{dir}/target/release/logyxprog"))
        .output()
        .map_err(|e| error::LogyxError::new(format!("binario: {e}")))?;
    print!("{}", String::from_utf8_lossy(&run.stdout));
    Ok(())
}

fn which(cmd: &str) -> bool {
    std::process::Command::new(cmd)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Errore di `rustc`/`cargo` sul codice generato: non si mostra mai il testo di Rust
/// (è un difetto di Logyx, non del programma). I dettagli vanno in `<programma>.rustc.log`;
/// con la variabile d'ambiente LOGYX_RUSTC=1 si vedono anche a schermo.
fn errore_interno(path: &str, stderr: &[u8]) -> error::LogyxError {
    let testo = String::from_utf8_lossy(stderr).to_string();
    let log = format!("{}.rustc.log", strip_ext(path));
    let _ = std::fs::write(&log, &testo);
    if std::env::var("LOGYX_RUSTC").map_or(false, |v| v == "1") {
        eprintln!("{testo}");
    }
    let rete = ["failed to download", "Unable to update registry", "failed to get", "Couldn't resolve host"];
    if rete.iter().any(|r| testo.contains(r)) {
        return error::LogyxError::new(format!(
            "impossibile scaricare le librerie (crate) che il programma usa: la prima compilazione \
             richiede la connessione a Internet (dettagli in {log})"
        ));
    }
    error::LogyxError::new(format!(
        "errore interno del compilatore: il codice generato per questo programma non compila. \
         È un difetto di Logyx, non del tuo programma: segnalalo allegando il sorgente \
         (dettagli tecnici in {log})"
    ))
}

fn strip_ext(path: &str) -> String {
    match path.rfind('.') {
        Some(i) => path[..i].to_string(),
        None => path.to_string(),
    }
}

/// Percorso eseguibile di un binario generato: senza cartella (`file_bin`) verrebbe
/// cercato nel PATH, quindi si antepone `./`.
fn local_exe(p: String) -> String {
    if p.contains('/') {
        p
    } else {
        format!("./{p}")
    }
}

fn change_ext(path: &str, ext: &str) -> String {
    format!("{}.{}", strip_ext(path), ext)
}

fn run_parse(path: &str) -> Result<(), error::LogyxError> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| error::LogyxError::new(format!("{path}: {e}")))?;
    let toks = lexer::Lexer::new(&src, path).tokenize()?;
    let items = parser::Parser::new(toks, path.to_string()).parse()?;
    for it in &items {
        // i marcatori di riga servono ai messaggi d'errore, non alla forma dell'albero
        println!("{:#?}", ast::item_without_lines(it));
    }
    Ok(())
}

fn run_tokens(path: &str) -> Result<(), error::LogyxError> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| error::LogyxError::new(format!("{path}: {e}")))?;
    let toks = lexer::Lexer::new(&src, path).tokenize()?;
    for t in &toks {
        println!("{:>4}:{:<3} {:?}", t.line, t.col, t.kind);
    }
    println!("({} token)", toks.len());
    Ok(())
}
