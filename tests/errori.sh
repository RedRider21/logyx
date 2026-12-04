#!/usr/bin/env bash
# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Errori di compilazione: ogni programma sbagliato di tests/errori/ deve dare il SUO
# messaggio di Logyx (tests/errori/attesi.txt), mai un errore interno né testo di Rust.
# Esce con 0 se tutto conforme, 1 altrimenti, 2 in caso di errore di setup.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
LOGYXC="$ROOT/compiler/target/release/logyxc"
( cd "$ROOT/compiler" && cargo build --release ) >/dev/null 2>&1 \
    || { echo "errore: 'cargo build --release' fallito"; exit 2; }
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
ok=0; ko=0
while IFS='|' read -r nome atteso; do
    [ -z "$nome" ] && continue
    cp "$ROOT/tests/errori/$nome.logyx" "$TMP/"
    out=$( cd "$TMP" && "$LOGYXC" build "$nome.logyx" 2>&1 )
    if echo "$out" | grep -qF "$atteso" && ! echo "$out" | grep -q "errore interno\|error\[E\|esecuzione del binario"; then
        echo "  OK    $nome"
        ok=$((ok + 1))
    else
        echo "  DIFF  $nome"
        echo "    atteso:  $atteso"
        echo "    ottenuto: $(echo "$out" | grep -m1 'Errore\|esecuzione' )"
        ko=$((ko + 1))
    fi
done < "$ROOT/tests/errori/attesi.txt"
echo "---------------------------------------"
echo "Errori di compilazione conformi: $ok   Differenti: $ko"
[ $ko -eq 0 ] && { echo "ERRORI CONFORMI ✅"; exit 0; }
exit 1
