#!/usr/bin/env bash
# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Suite di conformità: verifica che i TRE backend — compilatore Rust (logyxc), transpiler
# Python→Rust e interprete Python — producano lo STESSO output (non vuoto) su tutti gli
# esempi nativi.
# Esce con 0 se tutto conforme, 1 se qualcosa diverge, 2 in caso di errore di setup.
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROTO="$ROOT/prototype"
EXAMPLES="$ROOT/examples"
LOGYXC="$ROOT/compiler/target/release/logyxc"

# Esempi supportati dal compilatore nativo (niente costrutti web).
CASES="native_fib native_hello native_range native_infer native_list native_map native_push native_math native_mathlib native_power native_bitwise native_text native_remove native_contains native_trim native_pow native_breakcont native_compound native_ternary native_inop native_comprehension native_metodi native_interfacce native_stringhe2 native_misti native_riferimenti native_dotazione native_file2 native_letterali native_show native_parsefix native_emptytyped native_utf8 native_forindex native_globals native_listops native_round native_slice native_has native_set native_sqrt native_strops native_strindex native_strlist native_splitjoin native_replace native_regex native_mapfilter native_reduce native_record native_collparams native_json native_matchval native_crate native_strcheck native_fromjson native_extern native_date native_recordlist native_localret native_webstr native_mapkeys native_formap native_enum native_enumpayload native_tuple native_lambda native_funval native_closure native_lambdavar native_defaults native_varargs native_indexset native_convert native_fileio native_proc use_import errori"

# Casi che girano SOLO nei backend tipizzati (es. `extern rust`): esclusi dal confronto con l'interprete.
NATIVE_ONLY=" native_extern "

# Funzionalità arrivate dopo il congelamento del transpiler Python (2026-12): per questi casi
# si confrontano interprete e compilatore logyxc (il transpiler non li supporta).
SENZA_TRANSPILER=" native_metodi native_interfacce "

echo "== build del compilatore Rust (release) =="
( cd "$ROOT/compiler" && cargo build --release ) >/dev/null 2>&1 \
    || { echo "errore: 'cargo build --release' fallito"; exit 2; }

# Estrae l'output d'esecuzione (tutto ciò che segue la riga 'esecuzione').
exec_output() { sed -n '/esecuzione/,$p' | tail -n +2; }

pass=0; fail=0; failed=""
for c in $CASES; do
    f="$EXAMPLES/$c.logyx"
    rs=$( "$LOGYXC" build "$f" 2>/dev/null | exec_output )
    case "$SENZA_TRANSPILER" in
        *" $c "*) py="$rs" ;;   # non confrontato: il transpiler è congelato
        *) py=$( cd "$PROTO" && python3 main.py build "$f" 2>/dev/null | exec_output ) ;;
    esac
    # terzo backend: l'interprete (salvo i casi solo-nativi)
    case "$NATIVE_ONLY" in
        *" $c "*) it="$rs" ;;
        *) it=$( cd "$PROTO" && python3 main.py "$f" 2>&1 </dev/null ) ;;
    esac
    if [ -n "$py" ] && [ "$py" = "$rs" ] && [ "$it" = "$rs" ]; then
        echo "  OK    $c"
        pass=$((pass + 1))
    else
        echo "  DIFF  $c"
        fail=$((fail + 1)); failed="$failed $c"
        echo "    --- transpiler (python) ---"; echo "$py" | sed 's/^/    /'
        echo "    --- compilatore (rust)  ---"; echo "$rs" | sed 's/^/    /'
        echo "    --- interprete          ---"; echo "$it" | sed 's/^/    /'
    fi
done

# Route: render server-side (web Fase 2a) — confronto `render <file> <path>` fra i due backend.
WEB_CASES="web_demo:/ hello_web:/ web_loop:/ web_fetch:/ web_fetch:/api/saluto"
for wc in $WEB_CASES; do
    file="${wc%%:*}"; rp="${wc##*:}"
    f="$EXAMPLES/$file.logyx"
    py=$( cd "$PROTO" && python3 main.py render "$f" "$rp" 2>/dev/null )
    rs=$( "$LOGYXC" render "$f" "$rp" 2>/dev/null )
    if [ "$py" = "$rs" ]; then
        echo "  OK    render $file $rp"
        pass=$((pass + 1))
    else
        echo "  DIFF  render $file $rp"
        fail=$((fail + 1)); failed="$failed render:$file"
        echo "    --- prototipo (python) ---"; echo "$py" | sed 's/^/    /'
        echo "    --- compilatore (rust)  ---"; echo "$rs" | sed 's/^/    /'
    fi
done

# Pulizia degli artefatti generati accanto agli esempi (sono comunque gitignored).
rm -f "$EXAMPLES"/*.rs "$EXAMPLES"/*_bin; rm -rf "$EXAMPLES"/*_cargo

echo "---------------------------------------"
echo "Conformi: $pass   Differenti: $fail"
if [ "$fail" -eq 0 ]; then
    echo "TUTTO CONFORME ✅"
    exit 0
else
    echo "NON conformi:$failed"
    exit 1
fi
