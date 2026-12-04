// Copyright (C) 2026 Daniele Deplano (RedRider21)
// SPDX-License-Identifier: AGPL-3.0-or-later
//! Albero sintattico (AST) di Logyx. Porting dei nodi del prototipo Python.

/// Un tipo è conservato come stringa (gradual typing), come nel prototipo.
/// Un tipo fallibile ha la forma `"int|error"`.
pub type TypeRef = String;

#[derive(Debug, Clone, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LogOp {
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UnOp {
    Not,
    Neg,
    BitNot,
}

/// Pezzo di una stringa: testo letterale o espressione interpolata.
#[derive(Debug, Clone, PartialEq)]
pub enum StrPart {
    Lit(String),
    Expr(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(i64),
    Float(f64),
    Bool(bool),
    Nil,
    Str(Vec<StrPart>),
    Ident(String),
    Unary { op: UnOp, operand: Box<Expr> },
    Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    Logical { op: LogOp, left: Box<Expr>, right: Box<Expr> },
    Call { callee: Box<Expr>, args: Vec<Expr> },
    Index { target: Box<Expr>, index: Box<Expr> },
    Field { target: Box<Expr>, name: String },
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    /// Insieme `{a, b, …}` (elementi unici, senza `:`).
    Set(Vec<Expr>),
    /// List comprehension: `[espr for var in iterabile (if cond)?]` → lista.
    Comprehension {
        expr: Box<Expr>,
        var: String,
        iterable: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    /// Tupla `(a, b, …)` (almeno 2 elementi).
    Tuple(Vec<Expr>),
    /// Espressione condizionale: `then if cond else els`.
    Ternary { cond: Box<Expr>, then: Box<Expr>, els: Box<Expr> },
    /// Test di appartenenza: `item in coll` → bool (lista/mappa/stringa).
    In { item: Box<Expr>, coll: Box<Expr> },
    Try(Box<Expr>),
    /// Lambda inline `|p1, p2| espressione` (v0: argomento di map/filter/reduce).
    Lambda { params: Vec<String>, body: Box<Expr> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// Riga del sorgente dell'istruzione che segue (per i messaggi d'errore). Non
    /// produce codice; `logyxc parse` non la mostra.
    Line(usize),
    Decl { name: String, value: Expr, is_const: bool, ty: Option<String> },
    Assign { target: Expr, value: Expr },
    /// Destructuring di una tupla: `a, b = espressione`.
    Destructure { names: Vec<String>, value: Expr },
    Expr(Expr),
    If { cond: Expr, then_block: Vec<Stmt>, else_block: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    For { var: String, iterable: Expr, body: Vec<Stmt>, index: Option<String> },
    Return(Option<Expr>),
    Break,
    Continue,
    Fail(Expr),
    Match {
        subject: Expr,
        ok_var: String,
        ok_block: Vec<Stmt>,
        err_var: String,
        err_block: Vec<Stmt>,
    },
    MatchValue {
        subject: Expr,
        cases: Vec<(Expr, Vec<Stmt>)>,
        else_block: Option<Vec<Stmt>>,
    },
    Func(Function),
    /// `render <template>`: template HTML grezzo (interpolazione risolta in codegen).
    Render { template: String },
    /// `respond <espr>`: risponde con la stringa data (Content-Type JSON). Per le API.
    Respond(Expr),
    /// `match x { Variante(bind…) { … } … else { … } }` su un enum con payload.
    MatchEnum { subject: Expr, cases: Vec<EnumCase>, else_block: Option<Vec<Stmt>> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumCase {
    pub variant: String,
    pub binds: Vec<String>,
    pub block: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeRef>,       // per un varargs è il tipo ELEMENTO
    pub default: Option<Expr>,
    pub variadic: bool,            // parametro varargs `nome: tipo...` (raccoglie gli argomenti in coda)
}

/// Un metodo richiesto da un'interfaccia: nome, parametri (senza `self`), tipo di ritorno.
#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceMethod {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeRef>,
}

/// Una funzione. Un METODO `fn Tipo.nome(…)` è una funzione di nome "Tipo.nome" con un
/// primo parametro implicito `self: Tipo`.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeRef>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordDef {
    pub name: String,
    pub fields: Vec<(String, TypeRef)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternFn {
    pub name: String,
    pub params: Vec<(String, TypeRef)>,
    pub ret: TypeRef,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Func(Function),
    Record(RecordDef),
    UseRust { crate_name: String, version: String },
    ExternFn(ExternFn),
    Import(String),
    Stmt(Stmt),
    /// `route "<path>" { <stmt> … render <template> }` — handler server-side.
    Route { path: String, body: Vec<Stmt> },
    /// `enum Nome { VarA, VarB(tipo, …), … }` — varianti con payload posizionale opzionale.
    Enum { name: String, variants: Vec<(String, Vec<TypeRef>)> },
    /// `interface Nome { metodo(param…) -> tipo … }` — soddisfatta implicitamente (come in Go)
    /// da ogni record che ha quei metodi.
    Interface { name: String, methods: Vec<InterfaceMethod> },
}

/// Toglie i marcatori di riga (`Stmt::Line`) da un blocco, anche annidati: la forma
/// "pulita" dell'albero, quella stampata da `logyxc parse`.
pub fn without_lines(stmts: &[Stmt]) -> Vec<Stmt> {
    stmts
        .iter()
        .filter(|s| !matches!(s, Stmt::Line(_)))
        .map(|s| match s {
            Stmt::If { cond, then_block, else_block } => Stmt::If {
                cond: cond.clone(),
                then_block: without_lines(then_block),
                else_block: else_block.as_ref().map(|b| without_lines(b)),
            },
            Stmt::While { cond, body } => Stmt::While { cond: cond.clone(), body: without_lines(body) },
            Stmt::For { var, iterable, body, index } => Stmt::For {
                var: var.clone(),
                iterable: iterable.clone(),
                body: without_lines(body),
                index: index.clone(),
            },
            Stmt::Match { subject, ok_var, ok_block, err_var, err_block } => Stmt::Match {
                subject: subject.clone(),
                ok_var: ok_var.clone(),
                ok_block: without_lines(ok_block),
                err_var: err_var.clone(),
                err_block: without_lines(err_block),
            },
            Stmt::MatchValue { subject, cases, else_block } => Stmt::MatchValue {
                subject: subject.clone(),
                cases: cases.iter().map(|(p, b)| (p.clone(), without_lines(b))).collect(),
                else_block: else_block.as_ref().map(|b| without_lines(b)),
            },
            Stmt::MatchEnum { subject, cases, else_block } => Stmt::MatchEnum {
                subject: subject.clone(),
                cases: cases
                    .iter()
                    .map(|c| EnumCase { variant: c.variant.clone(), binds: c.binds.clone(), block: without_lines(&c.block) })
                    .collect(),
                else_block: else_block.as_ref().map(|b| without_lines(b)),
            },
            Stmt::Func(f) => Stmt::Func(function_without_lines(f)),
            other => other.clone(),
        })
        .collect()
}

pub fn function_without_lines(f: &Function) -> Function {
    Function { name: f.name.clone(), params: f.params.clone(), ret: f.ret.clone(), body: without_lines(&f.body) }
}

/// L'elemento di primo livello senza marcatori di riga.
pub fn item_without_lines(it: &Item) -> Item {
    match it {
        Item::Func(f) => Item::Func(function_without_lines(f)),
        Item::Route { path, body } => Item::Route { path: path.clone(), body: without_lines(body) },
        Item::Stmt(s) => Item::Stmt(without_lines(std::slice::from_ref(s)).pop().unwrap_or(Stmt::Break)),
        other => other.clone(),
    }
}
