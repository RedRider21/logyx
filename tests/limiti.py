#!/usr/bin/env python3
# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Casi limite (overflow, divisione per zero, indici, conversioni, float IEEE…) nei
tre backend: interprete, transpiler Python→Rust e compilatore `logyxc`.

Per ogni caso (tests/limiti/casi.txt) devono coincidere l'output, il messaggio
d'errore (`Errore: <motivo>`) e il codice d'uscita. Esce con 0 se tutto conforme.
"""
import os, re, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MAIN = os.path.join(ROOT, "prototype", "main.py")
LOGYXC = os.path.join(ROOT, "compiler", "target", "release", "logyxc")
ESEC = "──── esecuzione del binario nativo ────"


def casi():
    out, nome, corpo = [], None, []
    for r in open(os.path.join(ROOT, "tests", "limiti", "casi.txt"), encoding="utf-8"):
        r = r.rstrip("\n")
        if r.startswith("#") or not r.strip():
            continue
        m = re.match(r"^(\w+)\|(.*)$", r)
        if m:
            if nome:
                out.append((nome, corpo))
            nome, corpo = m.group(1), [m.group(2)]
        else:
            corpo.append(r)
    if nome:
        out.append((nome, corpo))
    return out


def esegui(cmd, cwd):
    p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=180,
                       stdin=subprocess.DEVNULL)
    return p.stdout, p.stderr, p.returncode


def ultima(err):
    righe = [r for r in err.strip().split("\n") if r.strip()]
    return righe[-1] if righe else ""


def main():
    tmp = tempfile.mkdtemp(prefix="logyx_limiti_")
    ok = ko = 0
    try:
        for nome, corpo in casi():
            f = os.path.join(tmp, nome + ".logyx")
            open(f, "w", encoding="utf-8").write(
                "fn main() {\n" + "\n".join("    " + c for c in corpo) + "\n}\n")
            io, ie, ic = esegui(["python3", MAIN, f], tmp)
            interp = (io.strip(), ultima(ie), ic)
            # transpiler: stampa il Rust generato, poi l'esecuzione dopo il separatore
            po, pe, pc = esegui(["python3", MAIN, "build", f], tmp)
            trans = (po.split(ESEC, 1)[1].strip() if ESEC in po else "NON COMPILA", ultima(pe), pc)
            # compilatore: si compila e si esegue il binario direttamente
            esegui([LOGYXC, "build", f], tmp)
            binario = os.path.join(tmp, nome + "_bin")
            if os.path.exists(binario):
                no, ne, nc = esegui([binario], tmp)
                comp = (no.strip(), ultima(ne), nc)
            else:
                comp = ("NON COMPILA", "", -1)
            if interp == trans == comp:
                ok += 1
                print(f"  OK    {nome:20} {interp[0][:30]!r:34} {interp[1][:60]}")
            else:
                ko += 1
                print(f"  DIFF  {nome}")
                print(f"    interprete:  {interp}")
                print(f"    transpiler:  {trans}")
                print(f"    compilatore: {comp}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("---------------------------------------")
    print(f"Casi limite conformi: {ok}   Differenti: {ko}")
    print("CASI LIMITE CONFORMI ✅" if ko == 0 else "CASI LIMITE NON CONFORMI")
    return 0 if ko == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
