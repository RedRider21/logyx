# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later

from .tokens import Token, T, KEYWORDS
from .errors import LogyxError



# Cifre ASCII (come Rust: niente cifre di altri alfabeti) e limiti dei letterali.
_DIGITS = "0123456789"
_BASE_DIGITS = {16: "0123456789abcdefABCDEF", 2: "01", 8: "01234567"}
_I64_MAX = 2 ** 63 - 1

class Lexer:
    """Trasforma il sorgente in una lista di token.

    Le stringhe con interpolazione ("Ciao {nome}") producono un token STRING il
    cui valore e' una lista di parti: ("lit", testo) oppure ("expr", sorgente).
    """

    def __init__(self, src, filename="<input>"):
        self.src = src
        self.i = 0
        self.line = 1
        self.col = 1
        self.filename = filename
        self.tokens = []

    def error(self, msg):
        raise LogyxError(f"{self.filename}:{self.line}:{self.col}: errore lessicale: {msg}")

    def peek(self, k=0):
        j = self.i + k
        return self.src[j] if j < len(self.src) else ""

    def advance(self):
        c = self.src[self.i]
        self.i += 1
        if c == "\n":
            self.line += 1
            self.col = 1
        else:
            self.col += 1
        return c

    def tokenize(self):
        while self.i < len(self.src):
            c = self.peek()
            if c in " \t\r\n":
                self.advance()
                continue
            if c == "/" and self.peek(1) == "/":
                while self.i < len(self.src) and self.peek() != "\n":
                    self.advance()
                continue
            if c == "/" and self.peek(1) == "*":
                self.advance()
                self.advance()
                while self.i < len(self.src) and not (self.peek() == "*" and self.peek(1) == "/"):
                    self.advance()
                if self.i < len(self.src):
                    self.advance()
                    self.advance()
                continue
            if c == "@":
                self.error(
                    "costrutti web/client (@..., route, render) non sono supportati dal "
                    "prototipo v0; usa il nucleo del linguaggio (vedi examples/hello.logyx, "
                    "examples/demo.logyx)"
                )
            if c == '"':
                self._string()
                continue
            if c == "'":
                self._raw_string()
                continue
            if c in _DIGITS:
                self._number()
                continue
            if c.isalpha() or c == "_":
                self._ident()
                continue
            self._operator()
        self.tokens.append(Token(T.EOF, None, self.line, self.col))
        return self.tokens

    def _digits(self, cifre):
        """Cifre (della base data) con separatori `_` ammessi solo fra due cifre."""
        out = []
        while self.peek() and (self.peek() in cifre
                               or (self.peek() == "_" and out and self.peek(1) and self.peek(1) in cifre)):
            c = self.advance()
            if c != "_":
                out.append(c)
        return "".join(out)

    def _number(self):
        sl, sc = self.line, self.col
        # interi in base 16 / 2 / 8: 0xFF, 0b1010, 0o17
        if self.peek() == "0" and self.peek(1) in ("x", "X", "b", "B", "o", "O") and self.peek(1):
            base = {"x": 16, "b": 2, "o": 8}[self.peek(1).lower()]
            self.advance()
            self.advance()
            cifre = self._digits(_BASE_DIGITS[base])
            if not cifre:
                self.error("numero senza cifre dopo il prefisso")
            v = int(cifre, base)
            if v > _I64_MAX:
                self.error("numero intero troppo grande (massimo 9223372036854775807)")
            self.tokens.append(Token(T.INT, v, sl, sc))
            return
        text = self._digits(_DIGITS)
        is_float = False
        if self.peek() == "." and self.peek(1) and self.peek(1) in _DIGITS:
            is_float = True
            self.advance()
            text += "." + self._digits(_DIGITS)
        # esponente: 1e21, 2.5e-3, 6.02E+23
        if self.peek() in ("e", "E") and self.peek() and (
                (self.peek(1) and self.peek(1) in _DIGITS)
                or (self.peek(1) in ("+", "-") and self.peek(2) and self.peek(2) in _DIGITS)):
            is_float = True
            text += self.advance()
            if self.peek() in ("+", "-"):
                text += self.advance()
            text += self._digits(_DIGITS)
        if is_float:
            v = float(text)
            if v == float("inf"):
                self.error("numero decimale troppo grande")
            self.tokens.append(Token(T.FLOAT, v, sl, sc))
        else:
            v = int(text)
            if v > _I64_MAX:
                self.error("numero intero troppo grande (massimo 9223372036854775807)")
            self.tokens.append(Token(T.INT, v, sl, sc))

    def _ident(self):
        sl, sc = self.line, self.col
        start = self.i
        while self.peek().isalnum() or self.peek() == "_":
            self.advance()
        text = self.src[start:self.i]
        if text == "render":
            self.tokens.append(Token(T.RENDER, "render", sl, sc))
            self._template()
            return
        ttype = KEYWORDS.get(text, T.IDENT)
        if ttype == T.TRUE:
            self.tokens.append(Token(T.TRUE, True, sl, sc))
        elif ttype == T.FALSE:
            self.tokens.append(Token(T.FALSE, False, sl, sc))
        elif ttype == T.NIL:
            self.tokens.append(Token(T.NIL, None, sl, sc))
        else:
            self.tokens.append(Token(ttype, text, sl, sc))

    def _raw_string(self):
        """Stringa tra apici singoli: testo letterale, SENZA interpolazione (come in PHP).
        Escape: solo \\' e \\\\; ogni altra \\ resta com'è (comodo per regex e JSON)."""
        sl, sc = self.line, self.col
        self.advance()  # apice di apertura
        buf = []
        while True:
            if self.i >= len(self.src):
                self.error("stringa non terminata")
            c = self.advance()
            if c == "'":
                break
            if c == "\\" and self.peek() in ("'", "\\") and self.peek():
                buf.append(self.advance())
                continue
            buf.append(c)
        parts = [("lit", "".join(buf))] if buf else []
        self.tokens.append(Token(T.STRING, parts, sl, sc))

    def _string(self):
        sl, sc = self.line, self.col
        self.advance()  # apre virgolette
        parts = []
        buf = []
        escapes = {"n": "\n", "t": "\t", "r": "\r", '"': '"', "\\": "\\", "{": "{", "}": "}"}
        while True:
            if self.i >= len(self.src):
                self.error("stringa non terminata")
            c = self.peek()
            if c == '"':
                self.advance()
                break
            if c == "\\":
                self.advance()
                e = self.advance()
                buf.append(escapes.get(e, e))
                continue
            if c == "{":
                self.advance()
                if buf:
                    parts.append(("lit", "".join(buf)))
                    buf = []
                expr = []
                depth = 0  # graffe annidate nell'espressione (es. una mappa letterale)
                while self.i < len(self.src) and (self.peek() != "}" or depth > 0):
                    if self.peek() == "{":
                        depth += 1
                    elif self.peek() == "}":
                        depth -= 1
                    expr.append(self.advance())
                if self.i >= len(self.src):
                    self.error("interpolazione non terminata (manca '}')")
                self.advance()  # chiude }
                src = "".join(expr).strip()
                if not src:
                    self.error("interpolazione vuota {}")
                parts.append(("expr", src))
                continue
            buf.append(self.advance())
        if buf:
            parts.append(("lit", "".join(buf)))
        self.tokens.append(Token(T.STRING, parts, sl, sc))

    def _operator(self):
        sl, sc = self.line, self.col
        two = self.peek() + self.peek(1)
        two_map = {
            "->": T.ARROW, "==": T.EQ, "!=": T.NE, "<=": T.LE, ">=": T.GE,
            "+=": T.PLUSEQ, "-=": T.MINUSEQ, "*=": T.STAREQ, "/=": T.SLASHEQ, "%=": T.PERCENTEQ,
            "**": T.STARSTAR, "<<": T.SHL, ">>": T.SHR,
        }
        if two in two_map:
            self.advance()
            self.advance()
            self.tokens.append(Token(two_map[two], two, sl, sc))
            return
        c = self.peek()
        singles = {
            "(": T.LPAREN, ")": T.RPAREN, "{": T.LBRACE, "}": T.RBRACE,
            "[": T.LBRACK, "]": T.RBRACK, ",": T.COMMA, ":": T.COLON,
            "=": T.ASSIGN, "+": T.PLUS, "-": T.MINUS, "*": T.STAR,
            "/": T.SLASH, "%": T.PERCENT, "<": T.LT, ">": T.GT,
            "?": T.QUESTION, "|": T.PIPE, ".": T.DOT,
            "&": T.AMP, "^": T.CARET, "~": T.TILDE,
        }
        if c in singles:
            self.advance()
            self.tokens.append(Token(singles[c], c, sl, sc))
            return
        self.error(f"carattere inatteso {c!r}")

    # --- cattura del template dopo 'render' ---

    def _template(self):
        """Cattura in modo grezzo il template HTML che segue 'render'.

        Delimita il template contando la profondita' dei tag, saltando i buchi
        di interpolazione {...} e le isole @start-client ... @end-client.
        """
        while self.peek() in " \t\r\n":
            self.advance()
        if self.peek() != "<":
            self.error("dopo 'render' e' atteso un template che inizia con '<'")
        sl, sc = self.line, self.col
        start = self.i
        depth = 0
        started = False
        while self.i < len(self.src):
            c = self.peek()
            if c == "{":
                self._skip_braces()
                continue
            if c == "@" and self.src.startswith("@start-client", self.i):
                self._skip_island()
                continue
            if c == "<":
                closing, selfclose = self._consume_tag()
                if closing:
                    depth -= 1
                elif not selfclose:
                    depth += 1
                    started = True
                elif selfclose and depth == 0:
                    started = True
                if started and depth == 0:
                    break
                continue
            self.advance()
        raw = self.src[start:self.i]
        self.tokens.append(Token(T.TEMPLATE, raw, sl, sc))

    def _consume_tag(self):
        self.advance()  # '<'
        closing = self.peek() == "/"
        last = ""
        while self.i < len(self.src) and self.peek() != ">":
            last = self.advance()
        if self.i >= len(self.src):
            self.error("tag del template non terminato (manca '>')")
        self.advance()  # '>'
        return closing, last == "/"

    def _skip_braces(self):
        self.advance()  # '{'
        depth = 1
        while self.i < len(self.src) and depth > 0:
            c = self.advance()
            if c == "{":
                depth += 1
            elif c == "}":
                depth -= 1
        if depth > 0:
            self.error("interpolazione non terminata nel template (manca '}')")

    def _skip_island(self):
        self._consume_literal("@start-client")
        end = "@end-client"
        while self.i < len(self.src) and not self.src.startswith(end, self.i):
            self.advance()
        if self.i >= len(self.src):
            self.error("isola client non terminata (manca @end-client)")
        self._consume_literal(end)

    def _consume_literal(self, lit):
        for _ in range(len(lit)):
            self.advance()
