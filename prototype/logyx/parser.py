# Copyright (C) 2026 Daniele Deplano (RedRider21)
# SPDX-License-Identifier: AGPL-3.0-or-later

from .tokens import T
from . import nodes as N
from .errors import LogyxError
from .lexer import Lexer

# token che possono iniziare un'espressione (per distinguere `?` ternario da propagazione)
_STARTS_EXPR = {
    T.INT, T.FLOAT, T.STRING, T.TRUE, T.FALSE, T.NIL, T.IDENT,
    T.LPAREN, T.LBRACK, T.LBRACE, T.MINUS, T.NOT, T.PIPE,
}


def _starts_expr(ttype):
    return ttype in _STARTS_EXPR


class Parser:
    """Discesa ricorsiva: dai token all'AST."""

    def __init__(self, tokens, filename="<input>"):
        self.toks = tokens
        self.i = 0
        self.filename = filename

    # --- utilita' ---

    def peek(self, k=0):
        return self.toks[self.i + k]

    def at(self, ttype):
        return self.peek().type == ttype

    def advance(self):
        t = self.toks[self.i]
        self.i += 1
        return t

    def expect(self, ttype, what=None):
        if not self.at(ttype):
            t = self.peek()
            self.error(f"atteso {what or ttype}, trovato {t.type} ({t.value!r})", t)
        return self.advance()

    def error(self, msg, tok=None):
        tok = tok or self.peek()
        raise LogyxError(f"{self.filename}:{tok.line}:{tok.col}: errore di sintassi: {msg}")

    # --- programma ---

    def parse(self):
        items = []
        while not self.at(T.EOF):
            if self.at(T.IMPORT):
                items.append(self.import_stmt())
            elif self.at(T.RECORD):
                items.append(self.record_def())
            elif self.at(T.ENUM):
                items.append(self.enum_def())
            elif self.at(T.USE):
                items.append(self.use_rust())
            elif self.at(T.EXTERN):
                items.append(self.extern_fn())
            elif self.at(T.FN):
                items.append(self.function())
            elif self.at(T.IDENT) and self.peek().value == "route":
                items.append(self.route_def())
            elif (self.at(T.IDENT) and self.peek().value == "interface"
                  and self.peek(1).type == T.IDENT and self.peek(2).type == T.LBRACE):
                items.append(self.interface_def())
            else:
                items.append(self.statement())
        return items

    def record_def(self):
        self.expect(T.RECORD)
        name = self.expect(T.IDENT, "nome del record").value
        self.expect(T.LBRACE)
        fields = []
        if not self.at(T.RBRACE):
            fields.append(self.record_field())
            while self.at(T.COMMA):
                self.advance()
                if self.at(T.RBRACE):
                    break
                fields.append(self.record_field())
        self.expect(T.RBRACE)
        return N.RecordDef(name, fields)

    def enum_def(self):
        self.expect(T.ENUM)
        name = self.expect(T.IDENT, "nome dell'enum").value
        self.expect(T.LBRACE)
        variants = []
        if not self.at(T.RBRACE):
            variants.append(self.enum_variant())
            while self.at(T.COMMA):
                self.advance()
                if self.at(T.RBRACE):
                    break
                variants.append(self.enum_variant())
        self.expect(T.RBRACE)
        return N.EnumDef(name, variants)

    def enum_variant(self):
        vname = self.expect(T.IDENT, "nome di variante").value
        payload = []
        if self.at(T.LPAREN):
            self.advance()
            if not self.at(T.RPAREN):
                payload.append(self.type_ref())
                while self.at(T.COMMA):
                    self.advance()
                    payload.append(self.type_ref())
            self.expect(T.RPAREN)
        return (vname, payload)

    def record_field(self):
        fname = self.expect(T.IDENT, "nome del campo").value
        self.expect(T.COLON)
        ftype = self.type_ref()
        return (fname, ftype)

    def _simple_string(self, what):
        tok = self.expect(T.STRING, what)
        parts = tok.value
        if len(parts) != 1 or parts[0][0] != "lit":
            self.error(f"{what}: è attesa una stringa semplice (senza interpolazione)")
        return parts[0][1]

    def use_rust(self):
        self.expect(T.USE)
        kw = self.expect(T.IDENT, "'rust'").value
        if kw != "rust":
            self.error("dopo 'use' è atteso 'rust'")
        crate = self._simple_string("nome della crate")
        self.expect(T.ASSIGN)
        version = self._simple_string("versione della crate")
        return N.UseRust(crate, version)

    def extern_fn(self):
        self.expect(T.EXTERN)
        kw = self.expect(T.IDENT, "'rust'").value
        if kw != "rust":
            self.error("dopo 'extern' è atteso 'rust'")
        self.expect(T.FN)
        name = self.expect(T.IDENT, "nome di funzione").value
        self.expect(T.LPAREN)
        params, ptypes = [], []
        if not self.at(T.RPAREN):
            n, t, _d, _v = self.param()
            if t is None:
                self.error("i parametri di una funzione extern richiedono un tipo")
            params.append(n)
            ptypes.append(t)
            while self.at(T.COMMA):
                self.advance()
                n, t, _d, _v = self.param()
                if t is None:
                    self.error("i parametri di una funzione extern richiedono un tipo")
                params.append(n)
                ptypes.append(t)
        self.expect(T.RPAREN)
        self.expect(T.ARROW, "'->' con il tipo di ritorno")
        ret = self.type_ref()
        self.expect(T.ASSIGN)
        body = self._simple_string("corpo Rust dell'extern")
        return N.ExternFn(name, params, ptypes, ret, body)

    def import_stmt(self):
        self.expect(T.IMPORT)
        tok = self.expect(T.STRING, "percorso del modulo da importare")
        parts = tok.value
        if len(parts) != 1 or parts[0][0] != "lit":
            self.error("il percorso di 'import' deve essere una stringa semplice (senza interpolazione)")
        return N.Import(parts[0][1])

    def route_def(self):
        self.advance()  # 'route'
        tok = self.expect(T.STRING, "percorso della route")
        parts = tok.value
        if len(parts) != 1 or parts[0][0] != "lit":
            self.error("il percorso della route deve essere una stringa semplice (senza interpolazione)")
        path = parts[0][1]
        return N.RouteDef(path, self.block())

    def render_stmt(self):
        self.expect(T.RENDER)
        tok = self.expect(T.TEMPLATE, "template dopo 'render'")
        return N.Render(tok.value)

    def interface_def(self):
        """`interface Nome { metodo(param…) -> tipo … }` (virgole fra i metodi facoltative)."""
        self.advance()  # 'interface' (parola contestuale)
        name = self.expect(T.IDENT, "nome dell'interfaccia").value
        self.expect(T.LBRACE)
        methods = []
        while not self.at(T.RBRACE) and not self.at(T.EOF):
            mname = self.expect(T.IDENT, "nome di metodo").value
            self.expect(T.LPAREN)
            ps, ts = [], []
            if not self.at(T.RPAREN):
                n, t, _, _ = self.param()
                ps.append(n); ts.append(t)
                while self.at(T.COMMA):
                    self.advance()
                    n, t, _, _ = self.param()
                    ps.append(n); ts.append(t)
            self.expect(T.RPAREN)
            ret = None
            if self.at(T.ARROW):
                self.advance()
                ret = self.type_ref()
            methods.append((mname, ps, ts, ret))
            if self.at(T.COMMA):
                self.advance()
        self.expect(T.RBRACE)
        return N.InterfaceDef(name, methods)

    def function(self):
        self.expect(T.FN)
        name = self.expect(T.IDENT, "nome di funzione").value
        params, ptypes, defaults, variadics = [], [], [], []
        # metodo: `fn Tipo.nome(…)` → funzione "Tipo.nome" con `self: Tipo` implicito
        if self.at(T.DOT):
            self.advance()
            metodo = self.expect(T.IDENT, "nome del metodo").value
            params.append("self"); ptypes.append(name); defaults.append(None); variadics.append(False)
            name = f"{name}.{metodo}"
        self.expect(T.LPAREN)
        if not self.at(T.RPAREN):
            n, t, d, v = self.param()
            params.append(n); ptypes.append(t); defaults.append(d); variadics.append(v)
            while self.at(T.COMMA):
                self.advance()
                n, t, d, v = self.param()
                params.append(n); ptypes.append(t); defaults.append(d); variadics.append(v)
        self.expect(T.RPAREN)
        # i parametri con valore di default devono stare in coda
        seen = False
        for d in defaults:
            if d is not None:
                seen = True
            elif seen:
                self.error("un parametro senza valore di default non può seguirne uno con default")
        # un parametro varargs può essere solo l'ultimo
        for i, v in enumerate(variadics):
            if v and i != len(variadics) - 1:
                self.error("un parametro varargs può essere solo l'ultimo")
        ret = None
        if self.at(T.ARROW):
            self.advance()
            ret = self.type_ref()
        body = self.block()
        return N.FunctionDef(name, params, body, ptypes, ret, defaults, variadics)

    def param(self):
        name = self.expect(T.IDENT, "nome di parametro").value
        ptype = None
        if self.at(T.COLON):
            self.advance()
            ptype = self.type_ref()
        # varargs: 'nome: tipo...' (tre punti)
        variadic = False
        if self.at(T.DOT):
            self.advance()
            self.expect(T.DOT)
            self.expect(T.DOT)
            variadic = True
        default = None
        if self.at(T.ASSIGN):
            self.advance()
            default = self.expression()
        if variadic and default is not None:
            self.error("un parametro varargs non può avere un valore di default")
        return name, ptype, default, variadic

    def type_ref(self):
        # Un tipo, eventualmente fallibile:  T | error
        base = self._type_base()
        if self.at(T.PIPE):
            self.advance()
            w = self.expect(T.IDENT, "'error'")
            if w.value != "error":
                self.error(f"dopo '|' nel tipo è atteso 'error', trovato '{w.value}'")
            return base + "|error"
        return base

    def _type_base(self):
        # I tipi sono opzionali (gradual typing): li conserviamo come stringa.
        if self.at(T.LBRACK):
            self.advance()
            inner = self._type_base()
            self.expect(T.RBRACK)
            return "[" + inner + "]"
        if self.at(T.LBRACE):
            self.advance()
            k = self._type_base()
            self.expect(T.COLON)
            v = self._type_base()
            self.expect(T.RBRACE)
            return "{" + k + ": " + v + "}"
        if self.at(T.LPAREN):
            # tipo tupla (T1, T2, …); con un solo tipo è un raggruppamento
            self.advance()
            ts = [self._type_base()]
            while self.at(T.COMMA):
                self.advance()
                ts.append(self._type_base())
            self.expect(T.RPAREN)
            return ts[0] if len(ts) == 1 else "(" + ",".join(ts) + ")"
        if self.at(T.NIL):
            self.advance()
            return "nil"
        if self.at(T.FN):
            # tipo funzione: fn(T1, T2) -> R
            self.advance()
            self.expect(T.LPAREN)
            ps = []
            if not self.at(T.RPAREN):
                ps.append(self._type_base())
                while self.at(T.COMMA):
                    self.advance()
                    ps.append(self._type_base())
            self.expect(T.RPAREN)
            self.expect(T.ARROW)
            ret = self._type_base()
            return "fn(" + ",".join(ps) + ")->" + ret
        return self.expect(T.IDENT, "tipo").value

    def block(self):
        self.expect(T.LBRACE)
        stmts = []
        while not self.at(T.RBRACE) and not self.at(T.EOF):
            stmts.append(self.function() if self.at(T.FN) else self.statement())
        self.expect(T.RBRACE)
        return stmts

    # --- istruzioni ---

    def statement(self):
        t = self.peek()
        if t.type == T.IF:
            return self.if_stmt()
        if t.type == T.WHILE:
            return self.while_stmt()
        if t.type == T.FOR:
            return self.for_stmt()
        if t.type == T.RETURN:
            return self.return_stmt()
        if t.type == T.FAIL:
            return self.fail_stmt()
        if t.type == T.MATCH:
            return self.match_stmt()
        if t.type == T.BREAK:
            self.advance()
            return N.Break()
        if t.type == T.CONTINUE:
            self.advance()
            return N.Continue()
        if t.type == T.CONST:
            return self.const_decl()
        if t.type == T.RENDER:
            return self.render_stmt()
        # respond <espr>: risposta "API" (Content-Type JSON)
        if t.type == T.IDENT and t.value == "respond" and self.peek(1).type != T.ASSIGN:
            self.advance()  # 'respond'
            return N.Respond(self.expression())
        # destructuring di tupla:  IDENT ',' IDENT (',' IDENT)* '=' espressione
        if t.type == T.IDENT and self.peek(1).type == T.COMMA:
            k = 0
            is_destr = True
            while True:
                if self.peek(k).type != T.IDENT:
                    is_destr = False
                    break
                nxt = self.peek(k + 1).type
                if nxt == T.COMMA:
                    k += 2
                elif nxt == T.ASSIGN:
                    break
                else:
                    is_destr = False
                    break
            if is_destr:
                names = [self.advance().value]
                while self.at(T.COMMA):
                    self.advance()
                    names.append(self.expect(T.IDENT, "nome").value)
                self.expect(T.ASSIGN)
                return N.Destructure(names, self.expression())
        # dichiarazione tipizzata:  IDENT ':' tipo '=' espressione
        if t.type == T.IDENT and self.peek(1).type == T.COLON:
            # `x = c ?` a capo `a : b`: non è una dichiarazione ma un ternario spezzato
            dopo_question = self.i > 0 and self.toks[self.i - 1].type == T.QUESTION
            name = self.advance().value
            self.advance()  # ':'
            declared_type = self.type_ref()
            if dopo_question and not self.at(T.ASSIGN):
                self.error("il valore dopo '?' di un ternario va sulla stessa riga (cond ? a : b): un '?' a fine riga propaga l'errore")
            self.expect(T.ASSIGN)
            return N.Decl(name, self.expression(), False, declared_type)
        expr = self.expression()
        if self.at(T.ASSIGN):
            self.advance()
            value = self.expression()
            if isinstance(expr, (N.Identifier, N.Index, N.Field)):
                return N.Assign(expr, value)
            self.error("assegnazione a un bersaglio non valido")
        compound = {
            T.PLUSEQ: "+", T.MINUSEQ: "-", T.STAREQ: "*", T.SLASHEQ: "/", T.PERCENTEQ: "%",
        }
        if self.peek().type in compound:
            op = compound[self.advance().type]
            rhs = self.expression()
            if isinstance(expr, (N.Identifier, N.Index, N.Field)):
                return N.Assign(expr, N.Binary(op, expr, rhs))
            self.error("assegnazione composta a un bersaglio non valido")
        return N.ExprStmt(expr)

    def if_stmt(self):
        self.expect(T.IF)
        cond = self.expression()
        then_block = self.block()
        else_block = None
        if self.at(T.ELSE):
            self.advance()
            else_block = [self.if_stmt()] if self.at(T.IF) else self.block()
        return N.If(cond, then_block, else_block)

    def while_stmt(self):
        self.expect(T.WHILE)
        cond = self.expression()
        return N.While(cond, self.block())

    def for_stmt(self):
        self.expect(T.FOR)
        first = self.expect(T.IDENT, "variabile di ciclo").value
        index = None
        var = first
        if self.at(T.COMMA):                     # for indice, elemento in ...
            self.expect(T.COMMA)
            index = first
            var = self.expect(T.IDENT, "variabile di ciclo").value
        self.expect(T.IN)
        iterable = self.expression()
        return N.For(var, iterable, self.block(), index)

    def return_stmt(self):
        self.expect(T.RETURN)
        if self.at(T.RBRACE) or self.at(T.EOF):
            return N.Return(None)
        return N.Return(self.expression())

    def fail_stmt(self):
        self.expect(T.FAIL)
        return N.Fail(self.expression())

    def match_stmt(self):
        self.expect(T.MATCH)
        subject = self.expression()
        self.expect(T.LBRACE)
        # match sugli errori (ok/err) oppure match sui valori
        if self.at(T.IDENT) and self.peek().value in ("ok", "err"):
            return self._match_result(subject)
        cases = []
        else_block = None
        while not self.at(T.RBRACE) and not self.at(T.EOF):
            if self.at(T.ELSE):
                self.advance()
                else_block = self.block()
            else:
                pat = self.expression()
                blk = self.block()
                cases.append((pat, blk))
        self.expect(T.RBRACE)
        # match su enum con payload: se almeno un pattern è `Variante(bind, ...)`
        is_enum = any(
            type(p).__name__ == "Call"
            and type(p.callee).__name__ == "Identifier"
            and all(type(a).__name__ == "Identifier" for a in p.args)
            for p, _ in cases
        )
        if is_enum:
            ecases = []
            for p, blk in cases:
                tp = type(p).__name__
                if tp == "Call":
                    variant = p.callee.name
                    binds = [a.name for a in p.args]
                elif tp == "Identifier":
                    variant, binds = p.name, []
                else:
                    self.error("in 'match' su enum i rami sono 'Variante(bind…)' o 'Variante'", self.peek())
                ecases.append((variant, binds, blk))
            return N.MatchEnum(subject, ecases, else_block)
        return N.MatchValue(subject, cases, else_block)

    def _match_result(self, subject):
        ok_var = ok_block = err_var = err_block = None
        while not self.at(T.RBRACE) and not self.at(T.EOF):
            tag = self.expect(T.IDENT, "ramo 'ok' oppure 'err'").value
            if tag not in ("ok", "err"):
                self.error(f"in 'match' sono ammessi solo i rami 'ok' e 'err', trovato '{tag}'")
            var = self.expect(T.IDENT, "nome della variabile del ramo").value
            block = self.block()
            if tag == "ok":
                ok_var, ok_block = var, block
            else:
                err_var, err_block = var, block
        self.expect(T.RBRACE)
        if ok_block is None or err_block is None:
            self.error("'match' richiede entrambi i rami 'ok' e 'err'")
        return N.Match(subject, ok_var, ok_block, err_var, err_block)

    def const_decl(self):
        self.expect(T.CONST)
        name = self.expect(T.IDENT, "nome costante").value
        declared_type = None
        if self.at(T.COLON):
            self.advance()
            declared_type = self.type_ref()
        self.expect(T.ASSIGN)
        return N.Decl(name, self.expression(), True, declared_type)

    # --- espressioni (per precedenza crescente) ---

    def expression(self):
        cond = self.or_expr()
        # espressione condizionale (ternario): `cond ? then : els`
        if self.at(T.QUESTION):
            self.advance()
            then = self.or_expr()
            self.expect(T.COLON)
            els = self.expression()  # destra-associativo
            return N.Ternary(cond, then, els)
        return cond

    def or_expr(self):
        left = self.and_expr()
        while self.at(T.OR):
            self.advance()
            left = N.Logical("or", left, self.and_expr())
        return left

    def and_expr(self):
        left = self.bitor()
        while self.at(T.AND):
            self.advance()
            left = N.Logical("and", left, self.bitor())
        return left

    # bitwise: `|` più lasco di `^` più lasco di `&` (sotto l'uguaglianza, come in C)
    def bitor(self):
        left = self.bitxor()
        while self.at(T.PIPE):
            self.advance()
            left = N.Binary("|", left, self.bitxor())
        return left

    def bitxor(self):
        left = self.bitand()
        while self.at(T.CARET):
            self.advance()
            left = N.Binary("^", left, self.bitand())
        return left

    def bitand(self):
        left = self.equality()
        while self.at(T.AMP):
            self.advance()
            left = N.Binary("&", left, self.equality())
        return left

    def equality(self):
        left = self.comparison()
        while self.peek().type in (T.EQ, T.NE):
            op = self.advance().value
            left = N.Binary(op, left, self.comparison())
        return left

    def comparison(self):
        left = self.shift()
        while True:
            # test di appartenenza: `item in coll`
            if self.at(T.IN):
                self.advance()
                left = N.In(left, self.shift())
                continue
            if self.peek().type in (T.LT, T.LE, T.GT, T.GE):
                op = self.advance().value
                left = N.Binary(op, left, self.shift())
                continue
            break
        return left

    def shift(self):
        # scorrimenti `<<`/`>>`: fra l'additivo e il confronto
        left = self.term()
        while self.peek().type in (T.SHL, T.SHR):
            op = self.advance().value
            left = N.Binary(op, left, self.term())
        return left

    def term(self):
        left = self.factor()
        while self.peek().type in (T.PLUS, T.MINUS):
            op = self.advance().value
            left = N.Binary(op, left, self.factor())
        return left

    def factor(self):
        left = self.power()
        while self.peek().type in (T.STAR, T.SLASH, T.PERCENT):
            op = self.advance().value
            left = N.Binary(op, left, self.power())
        return left

    def power(self):
        # esponente `**`: più stretto di `*`/`/`, associativo a destra
        base = self.unary()
        if self.at(T.STARSTAR):
            self.advance()
            return N.Binary("**", base, self.power())
        return base

    def unary(self):
        if self.at(T.NOT):
            self.advance()
            return N.Unary("not", self.unary())
        if self.at(T.MINUS):
            self.advance()
            return N.Unary("-", self.unary())
        if self.at(T.TILDE):
            self.advance()
            return N.Unary("~", self.unary())
        return self.postfix()

    def postfix(self):
        e = self.primary()
        while True:
            if self.at(T.LPAREN):
                self.advance()
                args = []
                if not self.at(T.RPAREN):
                    args.append(self.expression())
                    while self.at(T.COMMA):
                        self.advance()
                        args.append(self.expression())
                self.expect(T.RPAREN)
                e = N.Call(e, args)
            elif self.at(T.LBRACK):
                self.advance()
                idx = self.expression()
                self.expect(T.RBRACK)
                e = N.Index(e, idx)
            elif self.at(T.QUESTION):
                # `?` è ternario se seguito da un inizio di espressione SULLA STESSA RIGA;
                # altrimenti è propagazione (gli a-capo non sono token: `x = f()?` seguito
                # da una riga che inizia con un nome non deve diventare un ternario)
                nxt = self.peek(1)
                if _starts_expr(nxt.type) and nxt.line == self.peek(0).line:
                    break
                self.advance()
                e = N.Try(e)
            elif self.at(T.DOT):
                self.advance()
                fname = self.expect(T.IDENT, "nome del campo").value
                e = N.Field(e, fname)
            else:
                break
        return e

    def lambda_expr(self):
        self.expect(T.PIPE)
        params = []
        if not self.at(T.PIPE):
            params.append(self.expect(T.IDENT, "parametro della lambda").value)
            while self.at(T.COMMA):
                self.advance()
                params.append(self.expect(T.IDENT, "parametro della lambda").value)
        self.expect(T.PIPE)
        body = self.expression()
        return N.Lambda(params, body)

    def primary(self):
        t = self.peek()
        if t.type == T.PIPE:
            return self.lambda_expr()
        if t.type in (T.INT, T.FLOAT, T.TRUE, T.FALSE):
            self.advance()
            return N.Literal(t.value)
        if t.type == T.NIL:
            self.advance()
            return N.Literal(None)
        if t.type == T.STRING:
            self.advance()
            return self.build_string(t.value)
        if t.type == T.IDENT:
            self.advance()
            return N.Identifier(t.value)
        if t.type == T.LPAREN:
            self.advance()
            e = self.expression()
            # tupla (a, b, …) se c'è una virgola; altrimenti raggruppamento
            if self.at(T.COMMA):
                elements = [e]
                while self.at(T.COMMA):
                    self.advance()
                    if self.at(T.RPAREN):
                        break
                    elements.append(self.expression())
                self.expect(T.RPAREN)
                return N.TupleLit(elements)
            self.expect(T.RPAREN)
            return e
        if t.type == T.LBRACK:
            self.advance()
            if self.at(T.RBRACK):
                self.advance()
                return N.ListLit([])
            first = self.expression()
            # list comprehension: [espr for var in iterabile (if cond)?]
            if self.at(T.FOR):
                self.advance()
                var = self.expect(T.IDENT, "variabile della comprehension").value
                self.expect(T.IN)
                iterable = self.expression()
                cond = None
                if self.at(T.IF):
                    self.advance()
                    cond = self.expression()
                self.expect(T.RBRACK)
                return N.Comprehension(first, var, iterable, cond)
            elements = [first]
            while self.at(T.COMMA):
                self.advance()
                if self.at(T.RBRACK):
                    break
                elements.append(self.expression())
            self.expect(T.RBRACK)
            return N.ListLit(elements)
        if t.type == T.LBRACE:
            self.advance()
            # {} = mappa vuota; {k: v, …} = mappa; {a, b, …} = insieme (set)
            if self.at(T.RBRACE):
                self.advance()
                return N.MapLit([])
            first = self.expression()
            if self.at(T.COLON):
                self.advance()
                pairs = [(first, self.expression())]
                while self.at(T.COMMA):
                    self.advance()
                    if self.at(T.RBRACE):
                        break
                    pairs.append(self.map_pair())
                self.expect(T.RBRACE)
                return N.MapLit(pairs)
            elements = [first]
            while self.at(T.COMMA):
                self.advance()
                if self.at(T.RBRACE):
                    break
                elements.append(self.expression())
            self.expect(T.RBRACE)
            return N.SetLit(elements)
        self.error(f"espressione attesa, trovato {t.type} ({t.value!r})", t)

    def map_pair(self):
        key = self.expression()
        self.expect(T.COLON)
        return (key, self.expression())

    def build_string(self, parts):
        out = []
        for kind, val in parts:
            if kind == "lit":
                out.append(("lit", val))
            else:
                sub = Lexer(val, self.filename).tokenize()
                p = Parser(sub, self.filename)
                node = p.expression()
                if not p.at(T.EOF):
                    self.error(f"interpolazione con espressione non valida: {{{val}}}")
                out.append(("expr", node))
        return N.StringLit(out)
