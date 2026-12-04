#!/usr/bin/env python3
# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Esegue un programma Logyx col prototipo (lexer -> parser -> interprete).

Uso:
  python main.py <file.logyx>              esegue il programma (chiama main())
  python main.py render <file> <percorso>  stampa l'HTML reso da una route
  python main.py serve  <file> [porta]     avvia un server HTTP (default 8080)
  python main.py build  <file>             transpila in Rust (e compila se c'e' rustc)
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from logyx.interpreter import Interpreter
from logyx.modules import load_program
from logyx.errors import LogyxError


def _load(path):
    items = load_program(path)  # legge il file ed espande gli import
    interp = Interpreter()
    return interp, items


def cmd_run(path, prog_args=None):
    interp, items = _load(path)
    interp.program_args = list(prog_args or [])  # argomenti visti da args()
    interp.run(items)
    if interp.routes and "main" not in interp.globals.vars:
        print(
            f"(nessuna funzione main; il file definisce {len(interp.routes)} route: "
            f"prova  python main.py render {path} <percorso>  oppure  serve)",
            file=sys.stderr,
        )
    return 0


def cmd_render(path, route_path):
    interp, items = _load(path)
    interp.load(items)
    body, _ct = interp.render_route(route_path)
    print(body)
    return 0


def cmd_serve(path, port):
    from http.server import BaseHTTPRequestHandler, HTTPServer

    interp, items = _load(path)
    interp.load(items)

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            route_path = self.path.split("?", 1)[0]
            try:
                text, content_type = interp.render_route(route_path)
                body = text.encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except LogyxError as e:
                body = f"404 - {e}".encode("utf-8")
                self.send_response(404)
                self.send_header("Content-Type", "text/plain; charset=utf-8")
                self.end_headers()
                self.wfile.write(body)

        def log_message(self, *args):
            pass

    server = HTTPServer(("127.0.0.1", port), Handler)
    rotte = ", ".join(sorted(interp.routes)) or "(nessuna)"
    print(f"Logyx in ascolto su http://127.0.0.1:{port}  route: {rotte}")
    print("Ctrl+C per fermare.")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nServer fermato.")
    return 0


def _errore_interno(path, stderr):
    """Errore di rustc/cargo sul codice generato: mai il testo di Rust a schermo (dettagli in
    <programma>.rustc.log; con LOGYX_RUSTC=1 anche a schermo)."""
    log = os.path.splitext(path)[0] + ".rustc.log"
    with open(log, "w", encoding="utf-8") as f:
        f.write(stderr)
    if os.environ.get("LOGYX_RUSTC") == "1":
        print(stderr, file=sys.stderr)
    print("Errore: errore interno del compilatore: il codice generato per questo programma non "
          "compila. È un difetto di Logyx, non del tuo programma: segnalalo allegando il sorgente "
          f"(dettagli tecnici in {log})", file=sys.stderr)


def cmd_build(path):
    import shutil
    import subprocess
    from logyx.rustgen import RustTranspiler

    _, items = _load(path)
    tr = RustTranspiler()
    rust = tr.transpile(items)
    deps = getattr(tr, "deps", {})
    base = os.path.splitext(path)[0]

    if not deps:
        # nessuna dipendenza esterna: compilazione diretta con rustc
        out_rs = base + ".rs"
        with open(out_rs, "w", encoding="utf-8") as f:
            f.write(rust)
        print(f"// Rust generato in {out_rs}\n")
        print(rust)
        if shutil.which("rustc"):
            binp = base + "_bin"
            if not os.path.dirname(binp):
                binp = "./" + binp  # senza cartella verrebbe cercato nel PATH
            # overflow-checks sempre: gli interi di Logyx sono verificati in ogni build
            comp = subprocess.run(["rustc", "-O", "-C", "overflow-checks=on", out_rs, "-o", binp],
                                  capture_output=True, text=True)
            if comp.returncode != 0:
                _errore_interno(path, comp.stderr)
                return 1
            print("──── esecuzione del binario nativo ────")
            run = subprocess.run([binp], capture_output=True, text=True)
            sys.stdout.write(run.stdout)
            sys.stderr.write(run.stderr)
            return run.returncode
        print("──── rustc non installato ────")
        print(f"Per compilare dove Rust e' presente:  rustc -O {out_rs} -o app && ./app")
        return 0

    # dipendenze esterne: progetto cargo al volo
    cdir = base + "_cargo"
    os.makedirs(os.path.join(cdir, "src"), exist_ok=True)
    toml = '[package]\nname = "logyxprog"\nversion = "0.0.1"\nedition = "2021"\n\n[dependencies]\n'
    for k in sorted(deps):
        toml += f"{k} = {deps[k]}\n"
    toml += '\n[[bin]]\nname = "logyxprog"\npath = "src/main.rs"\n\n[profile.release]\nopt-level = 3\noverflow-checks = true\n'
    with open(os.path.join(cdir, "Cargo.toml"), "w", encoding="utf-8") as f:
        f.write(toml)
    with open(os.path.join(cdir, "src", "main.rs"), "w", encoding="utf-8") as f:
        f.write(rust)
    print(f"// progetto cargo in {cdir} (dipendenze: {', '.join(sorted(deps))})")
    if not shutil.which("cargo"):
        print("──── cargo non installato ────")
        return 0
    comp = subprocess.run(["cargo", "build", "--release"], cwd=cdir, capture_output=True, text=True)
    if comp.returncode != 0:
        _errore_interno(path, comp.stderr)
        return 1
    print("──── esecuzione del binario nativo ────")
    run = subprocess.run([os.path.join(cdir, "target", "release", "logyxprog")],
                         capture_output=True, text=True)
    sys.stdout.write(run.stdout)
    return run.returncode


def main(argv):
    if len(argv) < 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    try:
        if argv[1] == "render":
            if len(argv) < 4:
                print("uso: python main.py render <file> <percorso>", file=sys.stderr)
                return 2
            return cmd_render(argv[2], argv[3])
        if argv[1] == "serve":
            if len(argv) < 3:
                print("uso: python main.py serve <file> [porta]", file=sys.stderr)
                return 2
            port = int(argv[3]) if len(argv) > 3 and argv[3].isdigit() else 8080
            return cmd_serve(argv[2], port)
        if argv[1] == "build":
            if len(argv) < 3:
                print("uso: python main.py build <file>", file=sys.stderr)
                return 2
            return cmd_build(argv[2])
        return cmd_run(argv[1], argv[2:])
    except LogyxError as e:
        print(f"Errore: {e}", file=sys.stderr)
        return 1
    except OSError as e:
        print(f"Errore: {e}", file=sys.stderr)
        return 1
    except RecursionError:
        print("Errore: ricorsione troppo profonda", file=sys.stderr)
        return 1
    except Exception as e:  # mai una traccia di Python: errore nel formato di Logyx
        print(f"Errore: errore interno: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
