# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later

import datetime
import hashlib
import json
import copy
import math
from decimal import Decimal
import os
import random as _random
import re as _re
import sqlite3 as _sqlite3
import subprocess as _subprocess
import sys
import time

from . import nodes as N
from .tokens import T
from .errors import LogyxError
from .client import compile_island


class _Return(Exception):
    def __init__(self, value):
        self.value = value


class _Response(Exception):
    def __init__(self, body, content_type="text/html; charset=utf-8"):
        self.body = body
        self.content_type = content_type


class _Break(Exception):
    pass


class _Continue(Exception):
    pass


class ErrValue:
    """Valore di errore recuperabile (modello Result). Porta un messaggio."""

    def __init__(self, message):
        self.message = message

    def __eq__(self, other):
        return isinstance(other, ErrValue) and other.message == self.message


class RecordValue:
    """Istanza di un record: un tipo con campi nominati."""

    def __init__(self, type_name, fields):
        self.type_name = type_name
        self.fields = fields  # dict nome_campo -> valore

    def __eq__(self, other):
        return (
            isinstance(other, RecordValue)
            and self.type_name == other.type_name
            and self.fields == other.fields
        )


class EnumValue:
    """Valore di una variante di enum (con payload posizionale opzionale)."""

    def __init__(self, type_name, variant, values=None):
        self.type_name = type_name
        self.variant = variant
        self.values = values or []

    def __eq__(self, other):
        return (
            isinstance(other, EnumValue)
            and self.type_name == other.type_name
            and self.variant == other.variant
            and self.values == other.values
        )

    def __hash__(self):
        return hash((self.type_name, self.variant, tuple(self.values)))


def html_escape(s):
    return (
        s.replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
    )


class ExternMarker:
    """Segnaposto per una funzione `extern rust`: eseguibile solo con `build`."""

    def __init__(self, name):
        self.name = name


class LogyxFunction:
    def __init__(self, decl, closure):
        self.decl = decl
        self.closure = closure

    @property
    def arity(self):
        return len(self.decl.params)


class Environment:
    """Ambito con catena verso il genitore."""

    def __init__(self, parent=None, builtins=False):
        self.vars = {}
        self.consts = set()
        self.parent = parent
        self.builtins = builtins  # ambito radice dei builtin (print, len, e, …)
        self.params = ()          # nomi dei parametri, nell'ambito di una chiamata di funzione

    def define(self, name, value, const=False):
        self.vars[name] = value
        if const:
            self.consts.add(name)

    def _holder(self, name):
        env = self
        while env is not None:
            if name in env.vars:
                return env
            env = env.parent
        return None

    def get(self, name):
        env = self._holder(name)
        if env is None:
            raise LogyxError(f"nome non definito: '{name}'")
        return env.vars[name]

    def assign(self, name, value):
        env = self._holder(name)
        if env is not None and name in env.params and isinstance(env.vars[name], (list, dict, set, RecordValue)):
            raise LogyxError(_PARAM_RIASSEGNATO.format(name=name))
        # nome libero, oppure che coincide con un builtin o con una funzione definita
        # altrove: l'assegnazione crea una variabile LOCALE (non sovrascrive il builtin
        # né la funzione), come nei backend tipizzati
        if env is None or (env is not self and (
                env.builtins or isinstance(env.vars[name], (LogyxFunction, ExternMarker)))):
            self.vars[name] = value
            return
        if name in env.consts:
            raise LogyxError(f"non si puo' riassegnare la costante '{name}'")
        env.vars[name] = value


def _float_str(v):
    """Float scritto come il Display di Rust: inf/-inf/NaN, niente esponente, niente '.0'."""
    if math.isnan(v):
        return "NaN"
    if math.isinf(v):
        return "inf" if v > 0 else "-inf"
    s = format(Decimal(repr(v)), "f")
    if "." in s:
        s = s.rstrip("0").rstrip(".")
    return s


def logyx_str(v):
    if v is True:
        return "true"
    if v is False:
        return "false"
    if v is None:
        return "nil"
    if isinstance(v, str):
        return v
    if isinstance(v, float):
        return _float_str(v)
    # collezioni: rappresentazione comune ai tre backend (mappe e insiemi ORDINATI)
    if isinstance(v, list):
        return "[" + ", ".join(logyx_str(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{" + ", ".join(f"{logyx_str(k)}: {logyx_str(v[k])}" for k in sorted(v)) + "}"
    if isinstance(v, (set, frozenset)):
        return "{" + ", ".join(logyx_str(x) for x in sorted(v)) + "}"
    if isinstance(v, tuple):
        return "(" + ", ".join(logyx_str(x) for x in v) + ")"
    if isinstance(v, LogyxFunction):
        return f"<fn {v.decl.name}>"
    if isinstance(v, ErrValue):
        return f"<error: {v.message}>"
    if isinstance(v, RecordValue):
        inner = ", ".join(f"{k}: {logyx_str(val)}" for k, val in v.fields.items())
        return f"{v.type_name}({inner})"
    if isinstance(v, EnumValue):
        return f"{v.type_name}.{v.variant}"
    return str(v)


# --- semantica numerica comune ai tre backend ---
# Interi a 64 bit verificati: un risultato fuori dal range è "overflow intero" (come
# Rust con overflow-checks); i float seguono IEEE 754 (inf, -inf, NaN) invece di
# sollevare eccezioni come farebbe Python.
I64_MIN, I64_MAX = -(2 ** 63), 2 ** 63 - 1


def _is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def _ck(v):
    if _is_int(v) and not (I64_MIN <= v <= I64_MAX):
        raise LogyxError("overflow intero")
    return v


def _ipow(b, e):
    if e < 0:
        raise LogyxError("esponente negativo in una potenza intera (usa un float)")
    if b in (0, 1):
        return b if e > 0 else 1
    if b == -1:
        return 1 if e % 2 == 0 else -1
    if e > 63:
        raise LogyxError("overflow intero")
    return _ck(b ** e)


def _fdiv(a, b):
    if b == 0:
        if a == 0 or math.isnan(a):
            return math.nan
        return math.copysign(math.inf, a) * math.copysign(1.0, b)
    return a / b


def _fpow(a, b):
    try:
        return math.pow(a, b)
    except OverflowError:
        neg = a < 0 and float(b).is_integer() and int(b) % 2 == 1
        return -math.inf if neg else math.inf
    except ValueError:
        return math.nan


def _fmath(f):
    """Funzione matematica con risultato IEEE: domini non validi → NaN, overflow → inf."""
    def g(x):
        try:
            return f(x)
        except OverflowError:
            return math.inf
        except ValueError:
            if f in (math.log, math.log10) and x == 0:
                return -math.inf
            return math.nan
    return g


def _shift(a, b, left):
    if b < 0 or b > 63:
        raise LogyxError("scorrimento fuori dai limiti (0..63)")
    if not left:
        return a >> b
    v = (a << b) & 0xFFFFFFFFFFFFFFFF          # 64 bit, complemento a due (come Rust)
    return v - (1 << 64) if v >= (1 << 63) else v


def _idx(i, n):
    if not _is_int(i) or i < 0 or i >= n:
        raise LogyxError(f"indice fuori dai limiti: {logyx_str(i)} (lunghezza {n})")
    return i


def _clamp(i, n):
    return 0 if i < 0 else (n if i > n else i)


_INT_RE = _re.compile(r"[+-]?[0-9]+")
_FLOAT_RE = _re.compile(r"[+-]?([0-9]+\.?[0-9]*([eE][+-]?[0-9]+)?|\.[0-9]+([eE][+-]?[0-9]+)?"
                        r"|inf|infinity|nan)", _re.IGNORECASE)


_PARAM_RIASSEGNATO = (
    "non si può riassegnare il parametro '{name}': è la collezione (o il record) passata dal "
    "chiamante (le funzioni lavorano sull'originale); usa una variabile nuova")

_COLLEZIONI = (list, dict, set, tuple)


def _salva(v):
    """Copia di una collezione o di un record da memorizzare (valore indipendente)."""
    return copy.deepcopy(v) if isinstance(v, _COLLEZIONI + (RecordValue,)) else v


def _valore(self, nodo, env):
    """Valuta `nodo` per MEMORIZZARLO: una collezione letta da una variabile, da un
    elemento o da un campo viene copiata (assegnare = copiare, come nel compilato);
    un valore nuovo (letterale, risultato di una chiamata) no."""
    v = self.eval(nodo, env)
    if isinstance(nodo, (N.Identifier, N.Index, N.Field)):
        return _salva(v)
    return v


def _promuovi(v, tipo):
    """Promozione automatica: un intero dove è dichiarato `float` diventa float."""
    if tipo == "float" and _is_int(v):
        return float(v)
    if isinstance(tipo, str) and tipo.startswith("[") and tipo[1:-1] == "float" and isinstance(v, list):
        # sul posto: la funzione deve continuare a lavorare sulla lista del chiamante
        for i, x in enumerate(v):
            if _is_int(x):
                v[i] = float(x)
    return v


_NIENTE = object()  # argomento facoltativo non passato (es. min/max con una sola lista)


def _intdiv(a, b):
    """Divisione intera troncata verso lo zero (come Rust su i64)."""
    q = abs(a) // abs(b)
    return -q if (a < 0) != (b < 0) else q


def truthy(v):
    if v is None or v is False:
        return False
    if v is True:
        return True
    return bool(v)


class Interpreter:
    def __init__(self):
        self.builtin_env = Environment(builtins=True)
        self.globals = Environment(self.builtin_env)
        self.routes = {}
        self.records = {}  # nome -> lista di (nome_campo, tipo)
        self.enums = {}    # nome -> lista di varianti
        self.interfaces = {}  # nome -> metodi richiesti
        self.program_args = []  # argomenti da riga di comando visti da args()
        self.t0 = time.monotonic()  # inizio del programma (per clock_ms)
        self._install_builtins()

    def _install_builtins(self):
        g = self.builtin_env
        g.define("print", lambda *a: print(" ".join(logyx_str(x) for x in a)))
        g.define("len", lambda x: len(x))
        g.define("str", logyx_str)

        def _to_int(x):
            if isinstance(x, bool):
                return 1 if x else 0
            if isinstance(x, str):
                # come Rust: cifre ASCII con segno opzionale, spazi ai lati ignorati;
                # non valido o fuori range → 0
                t = x.strip()
                if not _INT_RE.fullmatch(t):
                    return 0
                v = int(t)
                return v if I64_MIN <= v <= I64_MAX else 0
            if isinstance(x, float):
                # float → int: tronca verso zero, satura ai limiti, NaN → 0 (come `as i64`)
                if math.isnan(x):
                    return 0
                if x >= I64_MAX:
                    return I64_MAX
                if x <= I64_MIN:
                    return I64_MIN
                return int(x)
            return x

        def _to_float(x):
            if isinstance(x, str):
                t = x.strip()
                return float(t) if _FLOAT_RE.fullmatch(t) else 0.0
            return float(x)

        g.define("int", _to_int)
        g.define("float", _to_float)

        def _range(*args):
            if len(args) == 1:
                return list(range(int(args[0])))
            if len(args) == 2:
                return list(range(int(args[0]), int(args[1])))
            if len(args) == 3:
                if args[2] == 0:
                    raise LogyxError("range: il passo non può essere zero")
                return list(range(int(args[0]), int(args[1]), int(args[2])))
            raise LogyxError("range accetta da 1 a 3 argomenti")

        g.define("range", _range)

        def _push(lst, value):
            if not isinstance(lst, list):
                raise LogyxError("push: il primo argomento deve essere una lista")
            lst.append(value)
            return None

        g.define("push", _push)

        def _remove(coll, x):
            # insieme → rimozione per valore; lista → rimozione per indice
            if isinstance(coll, set):
                coll.discard(x)
                return None
            if isinstance(coll, dict):          # mappa → rimozione della chiave
                coll.pop(x, None)
                return None
            if not isinstance(coll, list):
                raise LogyxError("remove: il primo argomento deve essere una lista o un insieme")
            if not isinstance(x, int) or isinstance(x, bool):
                raise LogyxError("remove: l'indice deve essere un intero")
            _idx(x, len(coll))
            coll.pop(x)
            return None

        g.define("remove", _remove)
        g.define("add", lambda s, x: s.add(x))
        g.define("abs", lambda x: _ck(abs(x)))
        # int e float misti: si confronta (e si restituisce) come float
        def _min_max(nome, a, b, meno):
            if b is _NIENTE:
                if not isinstance(a, list):
                    raise LogyxError(f"{nome} accetta due numeri oppure una lista")
                if not a:
                    raise LogyxError(f"{nome}: lista vuota")
                m = a[0]
                for e in a:
                    if (e < m) if meno else (e > m):
                        m = e
                return m
            scelto = (a if a <= b else b) if meno else (a if a >= b else b)
            return float(scelto) if isinstance(a, float) or isinstance(b, float) else scelto

        g.define("min", lambda a, b=_NIENTE: _min_max("min", a, b, True))
        g.define("max", lambda a, b=_NIENTE: _min_max("max", a, b, False))
        g.define("upper", lambda s: s.upper())
        g.define("lower", lambda s: s.lower())
        g.define("contains", lambda lst, x: x in lst)
        g.define("trim", lambda s: s.strip())
        g.define("pow", lambda b, e: _ipow(b, e) if _is_int(b) and _is_int(e) else _fpow(b, e))
        g.define("sum", lambda lst: sum(lst))

        def _sort(lst):
            if not isinstance(lst, list):
                raise LogyxError("sort: il primo argomento deve essere una lista")
            lst.sort()
            return None

        g.define("sort", _sort)
        g.define("floor", lambda x: math.floor(x))
        g.define("ceil", lambda x: math.ceil(x))
        # round: metà lontano dallo zero (come f64::round di Rust, non il banker's di Python)
        g.define(
            "round",
            lambda x: int(math.floor(x + 0.5)) if x >= 0 else int(math.ceil(x - 0.5)),
        )
        # slice(lista, inizio, fine) → nuova lista (copia), come (&v[a..b]).to_vec()
        # limiti riportati nell'intervallo valido (negativi → 0); inizio ≥ fine → vuota
        g.define("slice", lambda lst, a, b: list(lst[_clamp(a, len(lst)):_clamp(b, len(lst))]))
        # random → float in [0,1); non deterministico (fuori dalla suite di conformità)
        g.define("random", lambda: _random.random())
        g.define("has", lambda m, k: k in m)
        # chiavi ordinate (deterministico, come in to_json): HashMap Rust non ha ordine
        g.define("keys", lambda m: sorted(m.keys()))
        g.define("values", lambda m: [m[k] for k in sorted(m.keys())])

        def _read_file(p):
            try:
                with open(p, encoding="utf-8") as fh:
                    return fh.read()
            except OSError:
                return ""

        def _write_file(p, t):
            try:
                with open(p, "w", encoding="utf-8") as fh:
                    fh.write(t)
                return True
            except OSError:
                return False

        g.define("read_file", _read_file)
        g.define("write_file", _write_file)
        g.define("file_exists", lambda p: os.path.exists(p))
        # stdin / ambiente (una riga senza newline finale; "" su EOF)
        g.define("read_line", lambda: sys.stdin.readline().rstrip("\n\r"))
        g.define("read_all", lambda: sys.stdin.read())
        g.define("env", lambda name: os.environ.get(name, ""))
        g.define("args", lambda: list(self.program_args))
        # processi esterni: run(cmd) -> stdout (stringa), run_code(cmd) -> codice d'uscita
        # eseguiti via "sh -c"; l'output e' catturato (non inquina lo stdout del programma)
        g.define(
            "run",
            lambda c: _subprocess.run(
                c, shell=True, capture_output=True, text=True
            ).stdout,
        )
        # database SQLite: db_open(path) -> connessione; db_exec(db, sql) -> righe modificate
        # (db_query è gestito in ex_Call perché il 3° argomento è un tipo [Record])

        def _db_open(path):
            conn = _sqlite3.connect(path)
            return conn

        def _db_exec(db, sql):
            cur = db.execute(sql)
            db.commit()
            return max(cur.rowcount, 0)

        g.define("db_open", _db_open)
        g.define("db_exec", _db_exec)
        g.define(
            "run_code",
            lambda c: _subprocess.run(c, shell=True, capture_output=True).returncode,
        )
        g.define("sqrt", _fmath(math.sqrt))
        # libreria matematica (float): trigonometria, logaritmi, esponenziale, costanti
        g.define("sin", _fmath(math.sin))
        g.define("cos", _fmath(math.cos))
        g.define("tan", _fmath(math.tan))
        g.define("log", _fmath(math.log))      # logaritmo naturale (ln)
        g.define("log10", _fmath(math.log10))
        g.define("exp", _fmath(math.exp))
        g.define("pi", lambda: math.pi)
        g.define("e", lambda: math.e)
        # matches(stringa, pattern): vero se la regex trova una corrispondenza (ovunque)
        g.define("matches", lambda s, p: _re.search(p, s) is not None)
        # stringa → posizione della sottostringa; lista → posizione dell'elemento (-1 se assente)
        g.define("index_of", lambda s, x: s.find(x) if isinstance(s, str)
                 else next((i for i, e in enumerate(s) if e == x), -1))
        g.define("substring", lambda s, a, b: s[_clamp(a, len(s)):_clamp(b, len(s))])
        # separatore vuoto → lista dei caratteri
        g.define("split", lambda s, sep: list(s) if sep == "" else s.split(sep))
        g.define("join", lambda lista, sep: sep.join(lista))
        g.define("replace", lambda s, frm, to: s.replace(frm, to))

        def _map(lista, f):
            return [self.call(f, [x]) for x in lista]

        def _filter(lista, p):
            return [x for x in lista if truthy(self.call(p, [x]))]

        def _reduce(lista, init, f):
            acc = init
            for x in lista:
                acc = self.call(f, [acc, x])
            return acc

        g.define("map", _map)
        g.define("filter", _filter)
        g.define("reduce", _reduce)
        self._install_dotazione(g)

        def _json_escape(s):
            out = ['"']
            for c in s:
                if c == '"':
                    out.append('\\"')
                elif c == "\\":
                    out.append("\\\\")
                elif c == "\n":
                    out.append("\\n")
                elif c == "\t":
                    out.append("\\t")
                elif c == "\r":
                    out.append("\\r")
                elif ord(c) < 0x20:
                    out.append("\\u%04x" % ord(c))
                else:
                    out.append(c)
            out.append('"')
            return "".join(out)

        def _fmt_float(x):
            if x != x or x in (float("inf"), float("-inf")):
                raise LogyxError("to_json: float non finito")
            if float(x).is_integer():
                return "%d.0" % int(x)
            return repr(x)

        def _to_json(v):
            if isinstance(v, bool):
                return "true" if v else "false"
            if isinstance(v, int):
                return str(v)
            if isinstance(v, float):
                return _fmt_float(v)
            if isinstance(v, str):
                return _json_escape(v)
            if isinstance(v, list):
                return "[" + ",".join(_to_json(x) for x in v) + "]"
            if isinstance(v, dict):
                items = []
                for k in sorted(v.keys()):
                    if not isinstance(k, str):
                        raise LogyxError("to_json di mappe: v0 supporta solo chiavi string")
                    items.append(_json_escape(k) + ":" + _to_json(v[k]))
                return "{" + ",".join(items) + "}"
            if isinstance(v, RecordValue):
                parts = [
                    '"%s":%s' % (fn, _to_json(v.fields[fn]))
                    for fn, _ in self.records[v.type_name]
                ]
                return "{" + ",".join(parts) + "}"
            raise LogyxError(
                "to_json non supporta questo tipo (v0: int, float, bool, string, record, liste)"
            )

        g.define("to_json", _to_json)
        g.define("sha256", lambda s: hashlib.sha256(s.encode("utf-8")).hexdigest())
        g.define("starts_with", lambda s, p: s.startswith(p))
        g.define("ends_with", lambda s, p: s.endswith(p))
        g.define("now", lambda: int(time.time()))
        g.define(
            "format_date",
            lambda s: datetime.datetime.fromtimestamp(s, datetime.timezone.utc).strftime(
                "%Y-%m-%d %H:%M:%S"
            ),
        )

    def _install_dotazione(self, g):
        """Builtin aggiunti con l'audit di completezza (2026-12): stessa semantica dei
        backend compilati (vedi RT_HELPER nel compilatore)."""
        # --- stringhe ---
        g.define("repeat", lambda s, n: s * max(n, 0))
        g.define("reverse", lambda x: x[::-1] if isinstance(x, str) else list(reversed(x)))
        g.define("trim_start", lambda s: s.lstrip())
        g.define("trim_end", lambda s: s.rstrip())
        g.define("last_index_of", lambda s, sub: s.rfind(sub))
        g.define("count", lambda x, y: x.count(y))

        def _pad(s, n, c, left):
            ch = c[0] if c else " "
            return s.rjust(n, ch) if left else s.ljust(n, ch)

        g.define("pad_left", lambda s, n, c: _pad(s, n, c, True))
        g.define("pad_right", lambda s, n, c: _pad(s, n, c, False))

        def _ord(c):
            if not c:
                raise LogyxError("ord: stringa vuota")
            return ord(c[0])

        def _chr(n):
            if not _is_int(n) or n < 0 or n > 0x10FFFF or 0xD800 <= n <= 0xDFFF:
                raise LogyxError(f"chr: codice non valido: {logyx_str(n)}")
            return chr(n)

        def _fixed(x, n):
            x = float(x)
            if not math.isfinite(x):
                return _float_str(x)
            return format(x, f".{max(n, 0)}f")

        g.define("ord", _ord)
        g.define("chr", _chr)
        g.define("fixed", _fixed)

        # --- conversioni sicure (risultato fallibile) ---
        def _to_int(s):
            t = s.strip()
            if _INT_RE.fullmatch(t) and I64_MIN <= int(t) <= I64_MAX:
                return int(t)
            return ErrValue(f'non è un numero intero valido: "{s}"')

        def _to_float(s):
            t = s.strip()
            if _FLOAT_RE.fullmatch(t):
                return float(t)
            return ErrValue(f'non è un numero valido: "{s}"')

        g.define("to_int", _to_int)
        g.define("to_float", _to_float)

        # --- liste ---
        def _pop(xs):
            if not xs:
                raise LogyxError("pop: lista vuota")
            return xs.pop()

        def _insert(xs, i, x):
            if not _is_int(i) or i < 0 or i > len(xs):
                raise LogyxError(f"indice fuori dai limiti: {logyx_str(i)} (lunghezza {len(xs)})")
            xs.insert(i, x)

        g.define("pop", _pop)
        g.define("insert", _insert)
        g.define("any", lambda xs, f: any(truthy(self.call(f, [x])) for x in xs))
        g.define("all", lambda xs, f: all(truthy(self.call(f, [x])) for x in xs))

        # --- mappe e insiemi ---
        g.define("get", lambda m, k, d: m[k] if k in m else d)
        g.define("union", lambda a, b: a | b)
        g.define("intersect", lambda a, b: a & b)
        g.define("difference", lambda a, b: a - b)

        # --- matematica ---
        g.define("asin", _fmath(math.asin))
        g.define("acos", _fmath(math.acos))
        g.define("atan", _fmath(math.atan))
        g.define("atan2", lambda y, x: math.atan2(y, x))
        g.define("hypot", lambda a, b: math.hypot(a, b))

        def _trunc(x):
            if _is_int(x):
                return x
            x = float(x)
            if math.isnan(x):
                return 0
            return I64_MAX if x >= I64_MAX else (I64_MIN if x <= I64_MIN else int(x))

        def _sign(x):
            if _is_int(x):
                return (x > 0) - (x < 0)
            return 1.0 if x > 0 else (-1.0 if x < 0 else x)

        def _clamp(x, lo, hi):
            if lo > hi:
                raise LogyxError("clamp: il minimo è maggiore del massimo")
            return lo if x < lo else (hi if x > hi else x)

        def _random_int(a, b):
            if a > b:
                raise LogyxError("random_int: il primo estremo è maggiore del secondo")
            return _random.randint(a, b)

        g.define("trunc", _trunc)
        g.define("sign", _sign)
        g.define("clamp", _clamp)
        g.define("random_int", _random_int)
        g.define("is_nan", lambda x: math.isnan(float(x)))
        g.define("is_inf", lambda x: math.isinf(float(x)))

        # --- sistema e file ---
        def _exit(code):
            sys.stdout.flush()
            raise SystemExit(code % 256)

        def _assert(c, msg):
            if not truthy(c):
                raise LogyxError(f"asserzione fallita: {logyx_str(msg)}")

        def _append_file(p, s):
            try:
                with open(p, "a", encoding="utf-8") as f:
                    f.write(s)
                return True
            except OSError:
                return False

        def _delete_file(p):
            try:
                os.remove(p)
                return True
            except OSError:
                return False

        def _delete_dir(p):
            # solo cartelle VUOTE: nessuna cancellazione ricorsiva (sicurezza)
            try:
                os.rmdir(p)
                return True
            except OSError:
                return False

        def _make_dir(p):
            try:
                os.makedirs(p, exist_ok=True)
                return True
            except OSError:
                return False

        def _list_dir(p):
            try:
                return sorted(os.listdir(p))
            except OSError:
                return []

        g.define("exit", _exit)
        g.define("eprint", lambda *a: print(" ".join(logyx_str(x) for x in a), file=sys.stderr))
        g.define("sleep", lambda ms: time.sleep(max(ms, 0) / 1000))
        g.define("clock_ms", lambda: int((time.monotonic() - self.t0) * 1000))
        g.define("assert", _assert)
        g.define("append_file", _append_file)
        g.define("delete_file", _delete_file)
        g.define("delete_dir", _delete_dir)
        g.define("make_dir", _make_dir)
        g.define("is_dir", lambda p: os.path.isdir(p))
        g.define("list_dir", _list_dir)

    def load(self, items):
        """Registra funzioni e route ed esegue le istruzioni di primo livello.

        Non chiama main(): serve anche per rendere una route o avviare il server.
        Restituisce la funzione main se definita.
        """
        main = None
        for item in items:
            if isinstance(item, N.FunctionDef):
                fn = LogyxFunction(item, self.globals)
                self.globals.define(item.name, fn)
                if item.name == "main":
                    main = fn
            elif isinstance(item, N.RouteDef):
                self.routes[item.path] = item
            elif isinstance(item, N.RecordDef):
                self.records[item.name] = item.fields
            elif isinstance(item, N.EnumDef):
                self.enums[item.name] = [v[0] for v in item.variants]  # nomi delle varianti
            elif isinstance(item, N.InterfaceDef):
                # interfacce: nell'interprete i metodi si risolvono al momento (duck typing)
                self.interfaces[item.name] = item.methods
            elif isinstance(item, N.UseRust):
                pass  # dipendenze crate: rilevanti solo per 'build'
            elif isinstance(item, N.ExternFn):
                self.globals.define(item.name, ExternMarker(item.name))
            else:
                self.exec(item, self.globals)
        return main

    def run(self, items):
        main = self.load(items)
        if main is not None:
            self.call(main, [])

    def render_route(self, path):
        route = self.routes.get(path)
        if route is None:
            raise LogyxError(f"nessuna route definita per il percorso '{path}'")
        env = Environment(self.globals)
        try:
            self._exec_all(route.body, env)
        except _Response as r:
            return r.body, r.content_type
        return "", "text/html; charset=utf-8"

    def eval_source(self, src, env):
        from .lexer import Lexer
        from .parser import Parser
        tokens = Lexer(src, "<template>").tokenize()
        p = Parser(tokens, "<template>")
        node = p.expression()
        if not p.at(T.EOF):
            raise LogyxError(f"espressione non valida nel template: {src!r}")
        return self.eval(node, env)

    def render_template(self, raw, env):
        out = []
        i, n = 0, len(raw)
        island_end = "@end-client"
        while i < n:
            c = raw[i]
            if c == "{":
                depth, j = 1, i + 1
                while j < n and depth > 0:
                    if raw[j] == "{":
                        depth += 1
                    elif raw[j] == "}":
                        depth -= 1
                    j += 1
                self._render_hole(raw[i + 1:j - 1], env, out)
                i = j
            elif raw.startswith("@start-client", i):
                k = raw.find(island_end, i)
                if k == -1:
                    raise LogyxError("isola client non terminata nel template")
                body_src = raw[i + len("@start-client"):k]
                out.append(compile_island(body_src))
                i = k + len(island_end)
            else:
                out.append(c)
                i += 1
        return "".join(out)

    def _render_hole(self, hole, env, out):
        s = hole.strip()
        if s.startswith("for ") or s.startswith("for\t"):
            self._render_for(s, env, out)
        elif s.startswith("if ") or s.startswith("if\t"):
            self._render_if(s, env, out)
        else:
            out.append(html_escape(logyx_str(self.eval_source(s, env))))

    def _split_block(self, s, keyword):
        """Da 'keyword <header> { <inner> } <rest>' restituisce (header, inner, rest)."""
        brace = s.index("{")
        header = s[len(keyword):brace].strip()
        depth, i = 1, brace + 1
        while i < len(s) and depth > 0:
            if s[i] == "{":
                depth += 1
            elif s[i] == "}":
                depth -= 1
            i += 1
        return header, s[brace + 1:i - 1], s[i:].strip()

    def _render_for(self, s, env, out):
        header, inner, _ = self._split_block(s, "for")
        idx = header.find(" in ")
        if idx == -1:
            raise LogyxError("ciclo 'for' nel template: manca 'in'")
        var = header[:idx].strip()
        iterable = self.eval_source(header[idx + 4:].strip(), env)
        if isinstance(iterable, dict):
            iterable = list(iterable.keys())
        for item in iterable:
            child = Environment(env)
            child.define(var, item)
            out.append(self.render_template(inner, child))

    def _render_if(self, s, env, out):
        header, inner, rest = self._split_block(s, "if")
        if truthy(self.eval_source(header, env)):
            out.append(self.render_template(inner, env))
            return
        if rest.startswith("else"):
            after = rest[4:].strip()
            if after.startswith("if"):
                self._render_hole(after, env, out)
            elif after.startswith("{"):
                depth, i = 1, 1
                while i < len(after) and depth > 0:
                    if after[i] == "{":
                        depth += 1
                    elif after[i] == "}":
                        depth -= 1
                    i += 1
                out.append(self.render_template(after[1:i - 1], env))

    # --- istruzioni ---

    def exec(self, stmt, env):
        method = getattr(self, "st_" + type(stmt).__name__, None)
        if method is None:
            raise LogyxError(f"istruzione non gestita: {type(stmt).__name__}")
        return method(stmt, env)

    def exec_block(self, stmts, env):
        self._exec_all(stmts, Environment(env))

    def _exec_all(self, stmts, env):
        for stmt in stmts:
            self.exec(stmt, env)

    def st_FunctionDef(self, s, env):
        env.define(s.name, LogyxFunction(s, env))

    def st_Decl(self, s, env):
        h = env._holder(s.name)
        if h is not None and s.name in h.params and isinstance(h.vars[s.name], (list, dict, set, RecordValue)):
            raise LogyxError(_PARAM_RIASSEGNATO.format(name=s.name))
        env.define(s.name, _valore(self, s.value, env), s.is_const)

    def st_Assign(self, s, env):
        value = _valore(self, s.value, env)
        target = s.target
        if isinstance(target, N.Identifier):
            env.assign(target.name, value)
        elif isinstance(target, N.Field):
            obj = self.eval(target.target, env)
            if not isinstance(obj, RecordValue) or target.name not in obj.fields:
                raise LogyxError(f"campo '{target.name}' non trovato")
            tipo = dict(self.records.get(obj.type_name, [])).get(target.name)
            obj.fields[target.name] = _promuovi(value, tipo)
        elif isinstance(target, N.Index):
            coll = self.eval(target.target, env)
            idx = self.eval(target.index, env)
            if isinstance(coll, list):
                idx = _idx(idx, len(coll))
            coll[idx] = value
        else:
            raise LogyxError("bersaglio di assegnazione non valido")

    def st_Destructure(self, s, env):
        value = self.eval(s.value, env)
        if not isinstance(value, (tuple, list)) or len(value) != len(s.names):
            raise LogyxError(
                f"destructuring: attesi {len(s.names)} valori da una tupla"
            )
        for name, v in zip(s.names, value):
            env.define(name, v)

    def st_ExprStmt(self, s, env):
        self.eval(s.expr, env)

    def st_If(self, s, env):
        if truthy(self.eval(s.cond, env)):
            self.exec_block(s.then_block, env)
        elif s.else_block is not None:
            self.exec_block(s.else_block, env)

    def st_While(self, s, env):
        while truthy(self.eval(s.cond, env)):
            try:
                self.exec_block(s.body, env)
            except _Break:
                break
            except _Continue:
                continue

    def st_For(self, s, env):
        iterable = self.eval(s.iterable, env)
        if isinstance(iterable, dict):
            iterable = sorted(iterable.keys())  # chiavi ordinate (deterministico, come nel nativo)
        elif isinstance(iterable, set):
            iterable = sorted(iterable)         # insieme ordinato (come BTreeSet nel nativo)
        for i, value in enumerate(iterable):
            child = Environment(env)
            if s.index is not None:
                child.define(s.index, i)
            child.define(s.var, _salva(value))   # l'elemento è una copia, come nel compilato
            try:
                self._exec_all(s.body, child)
            except _Break:
                break
            except _Continue:
                continue

    def st_Break(self, s, env):
        raise _Break()

    def st_Continue(self, s, env):
        raise _Continue()

    def st_Return(self, s, env):
        raise _Return(_valore(self, s.value, env) if s.value is not None else None)

    def st_Fail(self, s, env):
        raise _Return(ErrValue(logyx_str(self.eval(s.value, env))))

    def st_Match(self, s, env):
        subject = self.eval(s.subject, env)
        child = Environment(env)
        if isinstance(subject, ErrValue):
            child.define(s.err_var, subject.message)
            self._exec_all(s.err_block, child)
        else:
            child.define(s.ok_var, subject)
            self._exec_all(s.ok_block, child)

    def st_MatchValue(self, s, env):
        subject = self.eval(s.subject, env)
        for pat, block in s.cases:
            if subject == self.eval(pat, env):
                self.exec_block(block, env)
                return
        if s.else_block is not None:
            self.exec_block(s.else_block, env)

    def st_MatchEnum(self, s, env):
        subject = self.eval(s.subject, env)
        for variant, binds, block in s.cases:
            if isinstance(subject, EnumValue) and subject.variant == variant:
                child = Environment(env)
                for name, value in zip(binds, subject.values):
                    child.define(name, value)
                self._exec_all(block, child)
                return
        if s.else_block is not None:
            self.exec_block(s.else_block, env)

    def st_Render(self, s, env):
        raise _Response(self.render_template(s.raw, env), "text/html; charset=utf-8")

    def st_Respond(self, s, env):
        raise _Response(logyx_str(self.eval(s.value, env)), "application/json; charset=utf-8")

    # --- espressioni ---

    def eval(self, node, env):
        method = getattr(self, "ex_" + type(node).__name__, None)
        if method is None:
            raise LogyxError(f"espressione non gestita: {type(node).__name__}")
        return method(node, env)

    def ex_Literal(self, n, env):
        return n.value

    def ex_StringLit(self, n, env):
        out = []
        for kind, val in n.parts:
            out.append(val if kind == "lit" else logyx_str(self.eval(val, env)))
        return "".join(out)

    def ex_Identifier(self, n, env):
        return env.get(n.name)

    def ex_ListLit(self, n, env):
        xs = [_valore(self, e, env) for e in n.elements]
        # interi e float misti → tutti float (come nel compilato)
        if any(isinstance(x, float) for x in xs) and any(_is_int(x) for x in xs):
            xs = [float(x) if _is_int(x) else x for x in xs]
        return xs

    def ex_TupleLit(self, n, env):
        return tuple(_valore(self, e, env) for e in n.elements)

    def ex_Ternary(self, n, env):
        return self.eval(n.then, env) if self.eval(n.cond, env) else self.eval(n.els, env)

    def ex_In(self, n, env):
        return self.eval(n.item, env) in self.eval(n.coll, env)

    def ex_MapLit(self, n, env):
        return {self.eval(k, env): _valore(self, v, env) for k, v in n.pairs}

    def ex_SetLit(self, n, env):
        return set(_valore(self, e, env) for e in n.elements)

    def ex_Comprehension(self, n, env):
        iterable = self.eval(n.iterable, env)
        if isinstance(iterable, dict):
            iterable = sorted(iterable.keys())  # chiavi ordinate (deterministico, come nel nativo)
        elif isinstance(iterable, set):
            iterable = sorted(iterable)         # insieme ordinato (come BTreeSet nel nativo)
        out = []
        for value in iterable:
            child = Environment(env)
            child.define(n.var, _salva(value))
            if n.cond is None or truthy(self.eval(n.cond, child)):
                out.append(self.eval(n.expr, child))
        return out

    def ex_Unary(self, n, env):
        v = self.eval(n.operand, env)
        if n.op == "not":
            return not truthy(v)
        if n.op == "-":
            return _ck(-v)
        if n.op == "~":
            return ~v
        raise LogyxError(f"operatore unario sconosciuto: {n.op}")

    def ex_Logical(self, n, env):
        left = self.eval(n.left, env)
        if n.op == "and":
            return self.eval(n.right, env) if truthy(left) else left
        return left if truthy(left) else self.eval(n.right, env)

    def ex_Binary(self, n, env):
        a = self.eval(n.left, env)
        b = self.eval(n.right, env)
        op = n.op
        if op == "+":
            if isinstance(a, str) or isinstance(b, str):
                return logyx_str(a) + logyx_str(b)
            return _ck(a + b)
        if op == "-":
            return _ck(a - b)
        if op == "*":
            return _ck(a * b)
        if op == "**":
            if _is_int(a) and _is_int(b):
                return _ipow(a, b)
            return _fpow(a, b)
        if op == "&":
            return a & b
        if op == "|":
            return a | b
        if op == "^":
            return a ^ b
        if op == "<<":
            return _shift(a, b, True)
        if op == ">>":
            return _shift(a, b, False)
        if op == "/":
            if _is_int(a) and _is_int(b):
                if b == 0:
                    raise LogyxError("divisione per zero")
                return _ck(_intdiv(a, b))
            return _fdiv(a, b)
        if op == "%":
            if _is_int(a) and _is_int(b):
                if b == 0:
                    raise LogyxError("modulo per zero")
                if a == I64_MIN and b == -1:
                    raise LogyxError("overflow intero")
                return a - _intdiv(a, b) * b
            # float: resto con il segno del dividendo (fmod, come Rust); per zero → NaN
            return math.fmod(a, b) if b != 0 else math.nan
        if op == "==":
            return a == b
        if op == "!=":
            return a != b
        if op == "<":
            return a < b
        if op == "<=":
            return a <= b
        if op == ">":
            return a > b
        if op == ">=":
            return a >= b
        raise LogyxError(f"operatore sconosciuto: {op}")

    def ex_Try(self, n, env):
        v = self.eval(n.operand, env)
        if isinstance(v, ErrValue):
            raise _Return(v)  # propaga l'errore alla funzione chiamante
        return v

    def ex_Index(self, n, env):
        coll = self.eval(n.target, env)
        idx = self.eval(n.index, env)
        if isinstance(coll, dict):
            if idx not in coll:
                raise LogyxError(f"chiave non presente: {logyx_str(idx)}")
            return coll[idx]
        if isinstance(coll, (list, str, tuple)):
            return coll[_idx(idx, len(coll))]
        raise LogyxError("indice non valido")

    def _method_call(self, n, env):
        """`x.m(args)`: chiama la funzione "Tipo.m" con `x` come `self` (per riferimento)."""
        recv = self.eval(n.callee.target, env)
        if isinstance(recv, RecordValue):
            tipo = recv.type_name
        elif isinstance(recv, EnumValue):
            tipo = recv.type_name
        else:
            raise LogyxError(f"'.{n.callee.name}()' si usa su un record o un enum, non su {logyx_str(recv)}")
        h = env._holder(f"{tipo}.{n.callee.name}")
        if h is None:
            metodi = sorted(k.split(".", 1)[1] for k in self.globals.vars
                            if k.startswith(tipo + ".") and isinstance(self.globals.vars[k], LogyxFunction))
            raise LogyxError(f"'{tipo}' non ha il metodo '{n.callee.name}'"
                             + (f" (metodi: {', '.join(metodi)})" if metodi else ""))
        args = [self.eval(a, env) for a in n.args]
        return self.call(h.vars[f"{tipo}.{n.callee.name}"], [recv] + args)

    def ex_Call(self, n, env):
        # costruzione di variante enum con payload: E.Var(args) -> EnumValue
        if isinstance(n.callee, N.Field) and isinstance(n.callee.target, N.Identifier):
            ename = n.callee.target.name
            if ename in self.enums and n.callee.name in self.enums[ename]:
                return EnumValue(ename, n.callee.name, [self.eval(a, env) for a in n.args])
        # chiamata di metodo: x.m(args) (escluse le varianti di enum: E.Var(args))
        if isinstance(n.callee, N.Field) and not (
                isinstance(n.callee.target, N.Identifier) and n.callee.target.name in self.enums):
            return self._method_call(n, env)
        if isinstance(n.callee, N.Identifier):
            cname = n.callee.name
            if cname in self.records:
                return self._make_record(cname, [_valore(self, a, env) for a in n.args])
            # valori inseriti in una collezione: copiati (la collezione stessa no)
            if cname in ("push", "insert", "add") and n.args and not self._is_user_fn(cname, env):
                coll = self.eval(n.args[0], env)
                resto = [_valore(self, a, env) for a in n.args[1:]]
                return self.call(self.eval(n.callee, env), [coll] + resto)
            if cname == "from_json":
                return self._from_json(n, env)
            if cname == "db_query":
                return self._db_query(n, env)
        callee = self.eval(n.callee, env)
        args = [self.eval(a, env) for a in n.args]
        return self.call(callee, args)

    def _is_user_fn(self, name, env):
        h = env._holder(name)
        return h is not None and isinstance(h.vars[name], LogyxFunction)

    def _db_query(self, n, env):
        # db_query(db, sql, [Record]) -> lista di record (colonne -> campi, per posizione)
        if len(n.args) != 3:
            raise LogyxError("db_query richiede: db_query(db, sql, [Record])")
        spec = n.args[2]
        if not (type(spec).__name__ == "ListLit" and len(spec.elements) == 1
                and isinstance(spec.elements[0], N.Identifier)
                and spec.elements[0].name in self.records):
            raise LogyxError("db_query: il 3° argomento dev'essere [NomeRecord]")
        recname = spec.elements[0].name
        db = self.eval(n.args[0], env)
        sql = self.eval(n.args[1], env)
        rows = db.execute(sql).fetchall()
        return [self._make_record(recname, list(row)) for row in rows]

    def _from_json(self, n, env):
        if len(n.args) != 2:
            raise LogyxError(
                "from_json richiede: from_json(testo, NomeRecord) oppure from_json(testo, [NomeRecord])"
            )
        spec = n.args[1]
        testo = self.eval(n.args[0], env)
        try:
            data = json.loads(testo)
        except Exception:
            raise LogyxError("from_json: JSON non valido")
        return self._json_build(spec, data)

    def _json_build(self, spec, data):
        # lista: [tipo]
        if type(spec).__name__ == "ListLit" and len(spec.elements) == 1:
            if not isinstance(data, list):
                raise LogyxError("from_json: atteso un array JSON")
            return [self._json_build(spec.elements[0], d) for d in data]
        # mappa: {K: V}
        if type(spec).__name__ == "MapLit" and len(spec.pairs) == 1:
            if not isinstance(data, dict):
                raise LogyxError("from_json: atteso un oggetto JSON")
            _k_spec, v_spec = spec.pairs[0]
            return {k: self._json_build(v_spec, val) for k, val in data.items()}
        if isinstance(spec, N.Identifier):
            name = spec.name
            if name in ("int", "float", "bool", "string"):
                return data  # json.loads dà già int/float/bool/str
            if name in self.records:
                return self._record_from_data(name, data)
        raise LogyxError(
            "from_json: il secondo argomento deve essere un tipo (int/float/bool/string/Record), [tipo] o {string: tipo}"
        )

    def _record_from_data(self, rec, data):
        fields = {}
        for fname, _ in self.records[rec]:
            if fname not in data:
                raise LogyxError(f"from_json: campo mancante '{fname}'")
            fields[fname] = data[fname]
        return RecordValue(rec, fields)

    def _make_record(self, name, args):
        fields = self.records[name]
        if len(args) != len(fields):
            raise LogyxError(
                f"il record '{name}' ha {len(fields)} campi, forniti {len(args)}"
            )
        # campo float con un intero → float (promozione automatica, come nel compilato)
        return RecordValue(name, {fname: _promuovi(val, ftype)
                                  for (fname, ftype), val in zip(fields, args)})

    def ex_Lambda(self, n, env):
        # una lambda è un valore chiamabile che valuta il corpo nell'ambiente catturato
        def _fn(*args):
            child = Environment(env)
            for name, value in zip(n.params, args):
                child.define(name, value)
            return self.eval(n.body, child)
        return _fn

    def ex_Field(self, n, env):
        # variante di enum: Nome.Variante (Nome è un enum, non una variabile)
        if isinstance(n.target, N.Identifier) and n.target.name in self.enums:
            if n.name in self.enums[n.target.name]:
                return EnumValue(n.target.name, n.name)
            raise LogyxError(
                f"l'enum '{n.target.name}' non ha la variante '{n.name}'"
            )
        target = self.eval(n.target, env)
        if isinstance(target, RecordValue) and n.name in target.fields:
            return target.fields[n.name]
        raise LogyxError(f"campo '{n.name}' non trovato")

    def call(self, callee, args):
        if isinstance(callee, ExternMarker):
            raise LogyxError(
                f"'{callee.name}' è una funzione extern (Rust): disponibile solo con 'build', "
                "non nell'interprete"
            )
        if isinstance(callee, LogyxFunction):
            params = callee.decl.params
            defaults = callee.decl.param_defaults or [None] * len(params)
            variadics = callee.decl.param_variadic or [False] * len(params)
            env = Environment(callee.closure)
            env.params = tuple(params)
            if variadics and variadics[-1]:
                # varargs: l'ultimo parametro raccoglie gli argomenti in coda in una lista
                fixed = len(params) - 1
                if len(args) < fixed:
                    raise LogyxError(
                        f"la funzione '{callee.decl.name}' attende almeno {fixed} "
                        f"argomenti, ricevuti {len(args)}"
                    )
                for i in range(fixed):
                    env.define(params[i], args[i])
                env.define(params[-1], list(args[fixed:]))
            else:
                required = sum(1 for d in defaults if d is None)
                if len(args) < required or len(args) > len(params):
                    attesi = f"{required}" if required == len(params) else f"{required}-{len(params)}"
                    raise LogyxError(
                        f"la funzione '{callee.decl.name}' attende {attesi} "
                        f"argomenti, ricevuti {len(args)}"
                    )
                ptypes = callee.decl.param_types or [None] * len(params)
                for i, name in enumerate(params):
                    # argomento fornito, oppure valore di default (valutato ora)
                    value = args[i] if i < len(args) else self.eval(defaults[i], env)
                    # parametro float con un intero → float (come nel compilato)
                    env.define(name, _promuovi(value, ptypes[i]))
            try:
                self._exec_all(callee.decl.body, env)
            except _Return as r:
                return _promuovi(r.value, callee.decl.ret_type)
            return None
        if callable(callee):
            return callee(*args)
        raise LogyxError("valore non chiamabile")
