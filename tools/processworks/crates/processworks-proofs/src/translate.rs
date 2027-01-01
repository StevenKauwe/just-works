//! Writes the Rust in `processworks/src/proved` again as AnTT, the language of the proofs.
//!
//! Each file becomes two. `Code/<File>.antt` does on Rattle's IEEE 754 doubles what the Rust does on `f64`, operation for
//! operation. `Meaning/<File>.antt` says what it is about: of a function that gives a [`Near`](processworks::proved), the
//! same formula over the real numbers, and the proof that one is as near to the other as it says; of one that gives a
//! `bool`, what `true` tells about the real numbers, and the proof of that.
//!
//! Only a small part of Rust is understood, and anything else is an error, never a guess: doubles and their operations,
//! plain structs and slices of them, `let`, `if`, calls, `sum(…)`, `….iter().all(…)`, and recursion over a count.

use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use syn::{BinOp, Expr, Item, Lit, Pat, Stmt, UnOp, punctuated::Punctuated, token::Comma};

pub type Result<T> = std::result::Result<T, String>;

/// Functions whose answer is only a guess that the code checks: the model takes them as given, whatever they do.
const GUESSES: &[(&str, &str)] = &[("halvings", "times"), ("logarithm", "ln")];
/// Functions that the proofs model by hand, beside a quote of them.
const BY_HAND: &[&str] = &["sum", "equations", "lines"];
/// Words of AnTT that Rust may use as names.
const WORDS: &[&str] = &[
    "open", "yes", "no", "at", "in", "let", "with", "where", "from", "use", "of", "then", "over",
    "record", "data", "rat", "abs", "total", "every", "elim", "go", "only", "max", "min",
];

#[derive(Debug, Clone, PartialEq)]
enum Type {
    Float,
    Near,
    Bool,
    Count,
    Struct(String),
    List(Box<Type>),
    Pair(Box<Type>, Box<Type>),
}

#[derive(Clone)]
struct Function {
    module: String,
    name: String,
    params: Vec<(String, Type)>,
    gives: Type,
    body: syn::Block,
    /// Whether it uses a guess.
    guesses: bool,
}

struct Struct {
    module: String,
    fields: Vec<(String, Type)>,
}

/// All of the files, read.
#[derive(Default)]
pub struct Code {
    modules: Vec<String>,
    functions: Vec<Function>,
    constants: BTreeMap<String, (String, Type, Expr)>,
    /// In the order of the source.
    order: Vec<String>,
    structs: BTreeMap<String, Struct>,
}

/// What `proofs/src/Words.antt` has for the files that say what the code means.
const MEANINGS: &[&str] = &[
    "real",
    "neg",
    "abs",
    "abs_ok",
    "powf_ok",
    "suc",
    "zero",
    "refl",
    "sqrt",
    "ℝ",
    "ℝ_archimedean",
    "ℝ_complete",
    "ℝ_field",
    "𝟘",
    "𝟙",
    "◌*◌",
    "◌+◌",
    "◌-◌",
    "◌<◌",
    "◌≡◌",
    "◌≤±◌",
    "◌≤◌",
    "exp_ok",
    "ln_ok",
    "Bool",
    "Float",
    "Guesses",
    "List",
    "down",
    "every",
    "if_",
    "infinite",
    "le",
    "lt",
    "mag",
    "not",
    "root",
    "true",
    "false",
    "up",
    "◌&&◌",
    "◌||◌",
    "◌⊕◌",
    "◌⊖◌",
    "◌⊗◌",
    "◌⊘◌",
    "Maths",
    "Sound",
    "add_ok",
    "div_ok",
    "exact_ok",
    "minus_ok",
    "mul_ok",
    "nonnegative_ok",
    "positive_ok",
    "sqrt_ok",
    "sub_ok",
    "within_ok",
    "both",
    "All",
    "every_ok",
    "if_ok",
    "sum",
    "sum_ok",
    "total",
    "exp",
    "both_ok",
];

/// An expression in AnTT and what it is.
struct Said {
    code: String,
    of: Type,
}

/// What an expression means over the reals: a number with the proof that the computed one is near it, or a claim with
/// the proof that it holds.
struct Meant {
    real: String,
    proof: String,
}

type Scope = BTreeMap<String, Type>;

fn named(name: &str) -> String {
    if WORDS.contains(&name) {
        format!("{name}'")
    } else {
        name.to_string()
    }
}

fn title(module: &str) -> String {
    let mut letters = module.chars();
    letters
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + letters.as_str())
        .unwrap_or_default()
}

/// A double as AnTT's `up m k` (m 2ᵏ) or `down m k` (m 2⁻⁽ᵏ⁺¹⁾).
pub(crate) fn literal(x: f64) -> String {
    if x.is_infinite() {
        return "infinite".into();
    }
    if x == 0.0 {
        return "(up 0 0)".into();
    }
    let bits = x.to_bits();
    let (raw, mut mantissa) = ((bits >> 52 & 0x7ff) as i64, bits & ((1 << 52) - 1));
    let mut power = if raw == 0 {
        -1074
    } else {
        mantissa |= 1 << 52;
        raw - 1075
    };
    let even = i64::from(mantissa.trailing_zeros());
    mantissa >>= even;
    power += even;
    // The model's literals are whole where they can be: it compares them by their values.
    if power >= 0 {
        format!("(up {mantissa} {power})")
    } else {
        format!("(down {mantissa} {})", -power - 1)
    }
}

fn path_of(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

impl Code {
    /// Read the files: each a module's name and its text, a module after those that it uses.
    pub fn read(files: &[(&str, String)]) -> Result<Code> {
        let mut code = Code::default();
        let mut parsed = Vec::new();
        for (module, text) in files {
            let file = syn::parse_file(text).map_err(|e| format!("{module}: {e}"))?;
            code.modules.push((*module).to_string());
            parsed.push((*module, file));
        }
        for (module, file) in &parsed {
            for item in &file.items {
                if let Item::Struct(s) = item {
                    let fields = s.fields.iter().map(|f| {
                        let name = f.ident.as_ref().ok_or("a struct's fields need names")?;
                        Ok((name.to_string(), code.type_of(&f.ty, None)?))
                    });
                    let fields = fields
                        .collect::<Result<_>>()
                        .map_err(|e| format!("{module}: {}: {e}", s.ident))?;
                    code.structs.insert(
                        s.ident.to_string(),
                        Struct {
                            module: (*module).into(),
                            fields,
                        },
                    );
                    code.order.push(format!("struct {}", s.ident));
                }
            }
        }
        for (module, file) in parsed {
            for item in file.items {
                code.item(module, item)
                    .map_err(|e| format!("{module}: {e}"))?;
            }
        }
        code.find_guesses();
        code.sort()?;
        Ok(code)
    }

    fn item(&mut self, module: &str, item: Item) -> Result<()> {
        match item {
            Item::Use(_) | Item::Struct(_) | Item::Mod(_) => Ok(()),
            Item::Const(c) => {
                let of = self.type_of(&c.ty, None)?;
                self.order.push(format!("const {}", c.ident));
                self.constants
                    .insert(c.ident.to_string(), (module.into(), of, *c.expr));
                Ok(())
            }
            Item::Fn(f) => self.function(module, None, &f.sig, *f.block),
            Item::Impl(i) => {
                let syn::Type::Path(of) = &*i.self_ty else {
                    return Err("an impl of something that isn't a struct".into());
                };
                let of = path_of(&of.path);
                for item in i.items {
                    match item {
                        syn::ImplItem::Fn(f) => {
                            self.function(module, Some(&of), &f.sig, f.block)?
                        }
                        syn::ImplItem::Type(_) => (),
                        _ => return Err(format!("something in an impl of {of}")),
                    }
                }
                Ok(())
            }
            _ => Err("an item that isn't a function, a constant or a struct".into()),
        }
    }

    fn function(
        &mut self,
        module: &str,
        of: Option<&str>,
        sig: &syn::Signature,
        body: syn::Block,
    ) -> Result<()> {
        let name = match sig.ident.to_string() {
            name if name == "neg" => "minus".into(), // `neg` is the sign of a double
            name => name,
        };
        let wrong = |e: String| format!("{name}: {e}");
        if BY_HAND.contains(&name.as_str()) || GUESSES.iter().any(|g| g.0 == name) {
            return Ok(()); // the proofs have their own
        }
        let mut params = Vec::new();
        for input in &sig.inputs {
            params.push(match input {
                syn::FnArg::Receiver(_) => (
                    "self".to_string(),
                    self.struct_type(of.unwrap_or_default())?,
                ),
                syn::FnArg::Typed(p) => {
                    let Pat::Ident(i) = &*p.pat else {
                        return Err(wrong("a parameter without a plain name".into()));
                    };
                    (i.ident.to_string(), self.type_of(&p.ty, of).map_err(wrong)?)
                }
            });
        }
        let syn::ReturnType::Type(_, gives) = &sig.output else {
            return Err(wrong("it gives nothing".into()));
        };
        let gives = self.type_of(gives, of).map_err(wrong)?;
        if self
            .functions
            .iter()
            .any(|f| f.name == name && f.module == module)
        {
            return Err(wrong("two functions of this name in one file".into()));
        }
        self.order.push(format!("fn {module}::{name}"));
        self.functions.push(Function {
            module: module.into(),
            name,
            params,
            gives,
            body,
            guesses: false,
        });
        Ok(())
    }

    fn struct_type(&self, name: &str) -> Result<Type> {
        match name {
            "Near" => Ok(Type::Near),
            _ if self.structs.contains_key(name) => Ok(Type::Struct(name.into())),
            _ => Err(format!("the type {name}")),
        }
    }

    fn type_of(&self, ty: &syn::Type, this: Option<&str>) -> Result<Type> {
        match ty {
            syn::Type::Reference(r) => self.type_of(&r.elem, this),
            syn::Type::Slice(s) => Ok(Type::List(Box::new(self.type_of(&s.elem, this)?))),
            syn::Type::Tuple(t) if t.elems.len() == 2 => Ok(Type::Pair(
                Box::new(self.type_of(&t.elems[0], this)?),
                Box::new(self.type_of(&t.elems[1], this)?),
            )),
            syn::Type::Path(p) => {
                let last = p.path.segments.last().ok_or("an empty type")?;
                match last.ident.to_string().as_str() {
                    "f64" => Ok(Type::Float),
                    "bool" => Ok(Type::Bool),
                    "u32" | "usize" => Ok(Type::Count),
                    "Self" => self.struct_type(this.ok_or("Self outside of an impl")?),
                    "Vec" => {
                        let syn::PathArguments::AngleBracketed(a) = &last.arguments else {
                            return Err("Vec".into());
                        };
                        let Some(syn::GenericArgument::Type(of)) = a.args.first() else {
                            return Err("Vec".into());
                        };
                        Ok(Type::List(Box::new(self.type_of(of, this)?)))
                    }
                    name => self.struct_type(name),
                }
            }
            _ => Err("a type that the proofs don't have".into()),
        }
    }

    /// A function that calls one that guesses needs the guesses too.
    fn find_guesses(&mut self) {
        // The names that stand before a bracket.
        let called = |text: &str| {
            let before = text.split('(').map(|t| t.trim_end());
            let name = |t: &str| {
                t.rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .map(String::from)
            };
            before.filter_map(name).collect::<BTreeSet<String>>()
        };
        let calls: Vec<_> = self
            .functions
            .iter()
            .map(|f| called(&words(&f.body)))
            .collect();
        loop {
            let guessing: BTreeSet<String> = self
                .functions
                .iter()
                .filter(|f| f.guesses)
                .map(|f| f.name.clone())
                .collect();
            let mut more = false;
            for (f, calls) in self.functions.iter_mut().zip(&calls) {
                let needs = calls
                    .iter()
                    .any(|c| guessing.contains(c) || GUESSES.iter().any(|g| g.0 == c));
                if needs && !f.guesses {
                    f.guesses = true;
                    more = true;
                }
            }
            if !more {
                return;
            }
        }
    }

    /// Put each item behind those that it uses: Rust doesn't mind the order, AnTT does.
    fn sort(&mut self) -> Result<()> {
        let uses = |item: &String| -> Vec<String> {
            let (kind, name) = item.split_once(' ').unwrap_or_default();
            let text = match kind {
                "const" => self.constants[name].2.to_token_stream().to_string(),
                "fn" => {
                    let same = |f: &&Function| format!("{}::{}", f.module, f.name) == name;
                    self.functions
                        .iter()
                        .find(same)
                        .map(|f| words(&f.body))
                        .unwrap_or_default()
                }
                _ => return Vec::new(),
            };
            let words: BTreeSet<&str> = text
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .collect();
            let module = name.split("::").next().unwrap_or_default();
            let named = |other: &&String| {
                let (kind, full) = other.split_once(' ').unwrap_or_default();
                let (of, short) = full.split_once("::").unwrap_or((module, full));
                *other != item && words.contains(short) && (kind != "fn" || of == module)
            };
            self.order.iter().filter(named).cloned().collect()
        };
        let graph: BTreeMap<String, Vec<String>> =
            self.order.iter().map(|i| (i.clone(), uses(i))).collect();
        fn visit(
            item: &String,
            graph: &BTreeMap<String, Vec<String>>,
            state: &mut BTreeMap<String, bool>,
            out: &mut Vec<String>,
        ) -> Result<()> {
            match state.get(item) {
                Some(true) => return Ok(()),
                Some(false) => return Err(format!("{item} uses itself by way of others")),
                None => (),
            }
            state.insert(item.clone(), false);
            for other in &graph[item] {
                visit(other, graph, state, out)?;
            }
            state.insert(item.clone(), true);
            out.push(item.clone());
            Ok(())
        }
        let (mut state, mut out) = (BTreeMap::new(), Vec::new());
        for item in &self.order {
            visit(item, &graph, &mut state, &mut out)?;
        }
        self.order = out;
        let place = |f: &Function| {
            self.order
                .iter()
                .position(|o| *o == format!("fn {}::{}", f.module, f.name))
        };
        self.functions.sort_by_key(place);
        Ok(())
    }

    fn find(&self, module: &str, name: &str) -> Result<&Function> {
        let here = self
            .functions
            .iter()
            .find(|f| f.name == name && f.module == module);
        let mut elsewhere = self.functions.iter().filter(|f| f.name == name);
        match (here, elsewhere.next(), elsewhere.next()) {
            (Some(f), ..) | (None, Some(f), None) => Ok(f),
            (None, None, _) => Err(format!(
                "calls {name}, which isn't among the proved functions"
            )),
            _ => Err(format!("{name} is the name of more than one function")),
        }
    }

    fn called(&self, from: &str, f: &Function) -> String {
        let guess = if f.guesses { " G" } else { "" };
        let name = named(&f.name);
        if f.module == from {
            format!("{name}{guess}")
        } else {
            format!("{}.{name}{guess}", title(&f.module))
        }
    }

    fn type_name(&self, from: &str, of: &Type) -> String {
        match of {
            Type::Float => "Float".into(),
            Type::Bool => "Bool".into(),
            Type::Count => "ℕ".into(),
            Type::Near if from == "near" => "Near".into(),
            Type::Near => "Near.Near".into(),
            Type::Struct(name) => match self.structs.get(name) {
                Some(s) if s.module != from => format!("{}.{name}", title(&s.module)),
                _ => name.clone(),
            },
            Type::List(of) => format!("(List {})", self.type_name(from, of)),
            Type::Pair(a, b) => format!(
                "({} × {})",
                self.type_name(from, a),
                self.type_name(from, b)
            ),
        }
    }

    // ---- What the code does.

    fn say_all(&self, m: &str, scope: &Scope, args: &Punctuated<Expr, Comma>) -> Result<Vec<Said>> {
        args.iter().map(|a| self.say(m, scope, a)).collect()
    }

    fn block(&self, m: &str, scope: &Scope, block: &syn::Block) -> Result<Said> {
        let mut scope = scope.clone();
        let mut code = String::new();
        for (i, stmt) in block.stmts.iter().enumerate() {
            match stmt {
                Stmt::Local(l) => {
                    let (name, value) = local(l)?;
                    let value = self.say(m, &scope, value)?;
                    code += &format!("let {} = {} in ", named(&name), value.code);
                    scope.insert(name, value.of);
                }
                Stmt::Expr(e, None) if i + 1 == block.stmts.len() => {
                    let last = self.say(m, &scope, e)?;
                    return Ok(Said {
                        code: if code.is_empty() {
                            last.code
                        } else {
                            format!("({code}{})", last.code)
                        },
                        of: last.of,
                    });
                }
                _ => return Err("a statement that isn't a let".into()),
            }
        }
        Err("a block without a value".into())
    }

    fn say(&self, m: &str, scope: &Scope, e: &Expr) -> Result<Said> {
        let said = |code: String, of: Type| Ok(Said { code, of });
        match e {
            Expr::Paren(p) => self.say(m, scope, &p.expr),
            Expr::Reference(r) => self.say(m, scope, &r.expr),
            Expr::Block(b) => self.block(m, scope, &b.block),
            Expr::Lit(l) => match &l.lit {
                Lit::Float(x) => said(
                    literal(x.base10_parse().map_err(|e| format!("{e}"))?),
                    Type::Float,
                ),
                Lit::Int(n) => said(n.base10_digits().to_string(), Type::Count),
                Lit::Bool(b) => said(b.value.to_string(), Type::Bool),
                _ => Err("a literal that isn't a double".into()),
            },
            Expr::Path(p) => {
                let name = path_of(&p.path);
                if let Some(of) = scope.get(&name) {
                    return said(named(&name), of.clone());
                }
                match name.as_str() {
                    "f64::EPSILON" => return said(literal(f64::EPSILON), Type::Float),
                    "f64::INFINITY" => return said("infinite".into(), Type::Float),
                    _ => (),
                }
                let (module, of, _) = self
                    .constants
                    .get(&name)
                    .ok_or(format!("{name} isn't known"))?;
                let name = if module == m {
                    name
                } else {
                    format!("{}.{name}", title(module))
                };
                said(name, of.clone())
            }
            Expr::Field(f) => {
                let base = self.say(m, scope, &f.base)?;
                let field = match &f.member {
                    syn::Member::Named(n) => n.to_string(),
                    syn::Member::Unnamed(i) => i.index.to_string(),
                };
                let of = match &base.of {
                    Type::Near => Type::Float,
                    Type::Pair(a, b) => {
                        if field == "0" {
                            (**a).clone()
                        } else {
                            (**b).clone()
                        }
                    }
                    Type::Struct(s) => {
                        let fields = &self.structs[s].fields;
                        fields
                            .iter()
                            .find(|x| x.0 == field)
                            .map(|x| x.1.clone())
                            .ok_or(format!("no field {field}"))?
                    }
                    _ => return Err(format!("the field {field} of something without fields")),
                };
                said(format!("({}).{}", base.code, named(&field)), of)
            }
            Expr::Struct(s) => {
                let name = path_of(&s.path);
                let of = self.struct_type(&name)?;
                let fields = [
                    ("v".to_string(), Type::Float),
                    ("e".to_string(), Type::Float),
                ];
                let wanted: &[_] = if of == Type::Near {
                    &fields
                } else {
                    &self
                        .structs
                        .get(&name)
                        .ok_or(format!("the struct {name}"))?
                        .fields
                };
                let parts = wanted.iter().map(|(field, _)| -> Result<String> {
                    let given = s
                        .fields
                        .iter()
                        .find(|f| matches!(&f.member, syn::Member::Named(n) if n == field));
                    let value = self
                        .say(
                            m,
                            scope,
                            &given.ok_or(format!("{name} without {field}"))?.expr,
                        )?
                        .code;
                    Ok(format!("{} = {value}", named(field)))
                });
                said(
                    format!(
                        "(record {{ {} }})",
                        parts.collect::<Result<Vec<_>>>()?.join("; ")
                    ),
                    of,
                )
            }
            Expr::Tuple(t) if t.elems.len() == 2 => {
                let parts = self.say_all(m, scope, &t.elems)?;
                let [a, b] = <[Said; 2]>::try_from(parts).map_err(|_| "a tuple")?;
                said(
                    format!("({}, {})", a.code, b.code),
                    Type::Pair(Box::new(a.of), Box::new(b.of)),
                )
            }
            Expr::Unary(u) => {
                let x = self.say(m, scope, &u.expr)?;
                match (&u.op, &x.of) {
                    (UnOp::Neg(_), Type::Float) => said(format!("(neg {})", x.code), Type::Float),
                    (UnOp::Neg(_), Type::Near) => said(
                        format!("({} {})", self.core(m, "minus"), x.code),
                        Type::Near,
                    ),
                    (UnOp::Not(_), Type::Bool) => said(format!("(not {})", x.code), Type::Bool),
                    (UnOp::Deref(_), _) => Ok(x),
                    _ => Err("a sign on something that isn't a number".into()),
                }
            }
            Expr::Binary(b) => {
                let (x, y) = (self.say(m, scope, &b.left)?, self.say(m, scope, &b.right)?);
                if x.of != y.of {
                    return Err(format!("an operation on {:?} and {:?}", x.of, y.of));
                }
                let (x, y, of) = (x.code, y.code, x.of);
                let (code, gives) = match (&b.op, &of) {
                    (BinOp::Add(_), Type::Float) => (format!("({x} ⊕ {y})"), Type::Float),
                    (BinOp::Sub(_), Type::Float) => (format!("({x} ⊖ {y})"), Type::Float),
                    (BinOp::Mul(_), Type::Float) => (format!("({x} ⊗ {y})"), Type::Float),
                    (BinOp::Div(_), Type::Float) => (format!("({x} ⊘ {y})"), Type::Float),
                    (BinOp::Eq(_), Type::Float) => (format!("(eq {x} {y})"), Type::Bool),
                    (BinOp::Le(_), Type::Float) => (format!("(le {x} {y})"), Type::Bool),
                    (BinOp::Lt(_), Type::Float) => (format!("(lt {x} {y})"), Type::Bool),
                    (BinOp::Ge(_), Type::Float) => (format!("(le {y} {x})"), Type::Bool),
                    (BinOp::Gt(_), Type::Float) => (format!("(lt {y} {x})"), Type::Bool),
                    (BinOp::And(_), Type::Bool) => (format!("({x} && {y})"), Type::Bool),
                    (BinOp::Or(_), Type::Bool) => (format!("({x} || {y})"), Type::Bool),
                    (op, Type::Near) => (
                        format!("({} {x} {y})", self.core(m, operator(op)?)),
                        Type::Near,
                    ),
                    _ => return Err("an operation that the proofs don't have".into()),
                };
                said(code, gives)
            }
            Expr::If(i) => {
                let c = self.say(m, scope, &i.cond)?;
                let a = self.block(m, scope, &i.then_branch)?;
                let (_, other) = i.else_branch.as_ref().ok_or("an if without an else")?;
                let b = self.say(m, scope, other)?;
                said(format!("(if_ {} {} {})", c.code, a.code, b.code), a.of)
            }
            Expr::Call(c) => {
                let Expr::Path(p) = &*c.func else {
                    return Err("a call of something without a name".into());
                };
                let name = p.path.segments.last().ok_or("a call")?.ident.to_string();
                if name == "sum" {
                    let (list, x, of, body) = self.each(m, scope, &c.args)?;
                    let mut inner = scope.clone();
                    inner.insert(x.clone(), of.clone());
                    let body = self.say(m, &inner, body)?;
                    return said(
                        format!(
                            "(sum (λ ({} : {}). {}) {})",
                            named(&x),
                            self.type_name(m, &of),
                            body.code,
                            list.code
                        ),
                        Type::Near,
                    );
                }
                let args = self.say_all(m, scope, &c.args)?;
                if let Some((_, guess)) = GUESSES.iter().find(|g| g.0 == name) {
                    return said(
                        format!("(G.{guess} {})", args[0].code),
                        if *guess == "ln" {
                            Type::Float
                        } else {
                            Type::Count
                        },
                    );
                }
                let f = self.find(m, &name)?;
                self.apply(m, f, args)
            }
            Expr::MethodCall(c) => {
                let method = c.method.to_string();
                if let Some((list, x, of, body)) = self.every(m, scope, c)? {
                    let mut inner = scope.clone();
                    inner.insert(x.clone(), of.clone());
                    let body = self.say(m, &inner, body)?;
                    return said(
                        format!(
                            "(every (λ ({} : {}). {}) {})",
                            named(&x),
                            self.type_name(m, &of),
                            body.code,
                            list.code
                        ),
                        Type::Bool,
                    );
                }
                let this = self.say(m, scope, &c.receiver)?;
                if this.of == Type::Float {
                    return match method.as_str() {
                        "abs" => said(format!("(mag {})", this.code), Type::Float),
                        "sqrt" => said(format!("(root {})", this.code), Type::Float),
                        _ => Err(format!("f64::{method}")),
                    };
                }
                let mut args = vec![this];
                args.extend(self.say_all(m, scope, &c.args)?);
                let f = self.find(if args[0].of == Type::Near { "near" } else { m }, &method)?;
                self.apply(m, f, args)
            }
            Expr::Closure(_) => Err("a closure outside of sum and all".into()),
            _ => Err("an expression that the proofs don't have".into()),
        }
    }

    fn core(&self, m: &str, name: &str) -> String {
        if m == "near" {
            named(name)
        } else {
            format!("Near.{name}")
        }
    }

    fn apply(&self, m: &str, f: &Function, args: Vec<Said>) -> Result<Said> {
        let given: Vec<_> = args.iter().map(|a| &a.of).collect();
        if given != f.params.iter().map(|p| &p.1).collect::<Vec<_>>() {
            return Err(format!("{} given {given:?}", f.name));
        }
        let args: Vec<_> = args.into_iter().map(|a| a.code).collect();
        Ok(Said {
            code: format!("({} {})", self.called(m, f), args.join(" ")),
            of: f.gives.clone(),
        })
    }

    /// `sum(list, |x| body)`
    fn each<'a>(
        &self,
        m: &str,
        scope: &Scope,
        args: &'a Punctuated<Expr, Comma>,
    ) -> Result<(Said, String, Type, &'a Expr)> {
        let (Some(list), Some(Expr::Closure(f)), 2) = (args.first(), args.last(), args.len())
        else {
            return Err("sum takes a list and a closure".into());
        };
        let list = self.say(m, scope, list)?;
        let Type::List(of) = &list.of else {
            return Err("sum over something that isn't a list".into());
        };
        let of = (**of).clone();
        Ok((list, closure_of_one(f)?, of, &f.body))
    }

    /// `list.iter().all(|x| body)`
    #[allow(clippy::type_complexity)]
    fn every<'a>(
        &self,
        m: &str,
        scope: &Scope,
        c: &'a syn::ExprMethodCall,
    ) -> Result<Option<(Said, String, Type, &'a Expr)>> {
        if c.method != "all" {
            return Ok(None);
        }
        let (Expr::MethodCall(iter), Some(Expr::Closure(f))) = (&*c.receiver, c.args.first())
        else {
            return Err("all on something that isn't list.iter()".into());
        };
        if iter.method != "iter" {
            return Err("all on something that isn't list.iter()".into());
        }
        let list = self.say(m, scope, &iter.receiver)?;
        let Type::List(of) = &list.of else {
            return Err("all over something that isn't a list".into());
        };
        let of = (**of).clone();
        Ok(Some((list, closure_of_one(f)?, of, &f.body)))
    }

    /// The file that says what the code does.
    pub fn code(&self, module: &str) -> Result<String> {
        let mut out = format!(
            "-- Written from crates/processworks/src/proved/{module}.rs by `just processworks prove`: change that, not this.\n\n\
             from Prim.Native.Nat use ℕ, suc, zero\nfrom Proofs.Ieee use\n    Bool, Float, Guesses, List, down, eq, every, if_, infinite, le, lt, mag, neg, not, root, true, false, up, ◌&&◌, ◌||◌,\n    \
             ◌⊕◌, ◌⊖◌, ◌⊗◌, ◌⊘◌\n"
        );
        for other in self.modules.iter().take_while(|m| *m != module) {
            out += &format!("use Proofs.Code.{} as {}\n", title(other), title(other));
        }
        if module != "near" {
            out += "from Proofs.Sum use sum\n";
        }
        for name in &self.order {
            let (kind, name) = name.split_once(' ').unwrap_or_default();
            match kind {
                "struct" if self.structs[name].module == module => {
                    out += &format!("\npub record {name} : Type 0 where\n");
                    for (field, of) in &self.structs[name].fields {
                        out +=
                            &format!("  pub {} : {}\n", named(field), self.type_name(module, of));
                    }
                }
                "const" if self.constants[name].0 == module => {
                    let (_, of, value) = &self.constants[name];
                    let value = self
                        .say(module, &Scope::new(), value)
                        .map_err(|e| format!("{module}::{name}: {e}"))?;
                    out += &format!(
                        "\nabbrev pub {name} : {}\n{name} = {}\n",
                        self.type_name(module, of),
                        value.code
                    );
                }
                "fn" => {
                    let (of, name) = name.split_once("::").unwrap_or_default();
                    if of == module {
                        let f = self.find(module, name)?;
                        out += &self
                            .function_code(f)
                            .map_err(|e| format!("{module}::{name}: {e}"))?;
                    }
                }
                _ => (),
            }
        }
        Ok(out)
    }

    /// The name of every function of the model, with its file's in front.
    pub fn names(&self) -> Vec<String> {
        self.functions
            .iter()
            .map(|f| format!("{}.{}", title(&f.module), named(&f.name)))
            .collect()
    }

    fn function_code(&self, f: &Function) -> Result<String> {
        let m = &f.module;
        let name = named(&f.name);
        let guess = if f.guesses { "(G : Guesses) → " } else { "" };
        let g = if f.guesses { " G" } else { "" };
        let types = f
            .params
            .iter()
            .map(|(_, of)| self.type_name(m, of) + " → ")
            .collect::<String>();
        let mut out = format!(
            "\nunfoldable pub {name} : {guess}{types}{}\n",
            self.type_name(m, &f.gives)
        );
        let scope: Scope = f.params.iter().cloned().collect();
        let names = |with: &dyn Fn(&str) -> String| {
            f.params
                .iter()
                .map(|(p, _)| format!(" {}", with(p)))
                .collect::<String>()
        };
        if let Some((count, zero, more)) = recursion(f) {
            let zero = self.block(m, &scope, zero)?.code;
            let more = self.say(m, &scope, &less(more, &count))?.code;
            out += &format!(
                "{name}{g}{} = {zero}\n",
                names(&|p| if p == count { "zero".into() } else { named(p) })
            );
            out += &format!(
                "{name}{g}{} = {more}\n",
                names(&|p| if p == count {
                    format!("(suc {p})")
                } else {
                    named(p)
                })
            );
            return Ok(out);
        }
        let body = self.block(m, &scope, &f.body)?;
        if body.of != f.gives {
            return Err(format!("gives {:?}", body.of));
        }
        out += &format!("{name}{g}{} = {}\n", names(&|p| named(p)), body.code);
        Ok(out)
    }

    // ---- What it means.

    /// A `Near` as a formula over the reals, with the proof that it is as near as it says.
    fn mean(&self, m: &str, scope: &Scope, e: &Expr) -> Result<Meant> {
        let meant = |real: String, proof: String| Ok(Meant { real, proof });
        match e {
            Expr::Paren(p) => self.mean(m, scope, &p.expr),
            Expr::Reference(r) => self.mean(m, scope, &r.expr),
            Expr::Block(b) => self.mean_block(m, scope, &b.block, &|s, e| self.mean(m, s, e)),
            Expr::Path(p) => {
                let name = named(&path_of(&p.path));
                meant(format!("{name}ʳ"), format!("{name}ᵖ"))
            }
            Expr::Unary(u) if matches!(u.op, UnOp::Neg(_)) => {
                let x = self.mean(m, scope, &u.expr)?;
                meant(
                    format!("(neg {})", x.real),
                    format!("(minus_ok {})", x.proof),
                )
            }
            Expr::Binary(b) => {
                let (x, y) = (
                    self.mean(m, scope, &b.left)?,
                    self.mean(m, scope, &b.right)?,
                );
                let (x, y, p) = (x.real, y.real, format!("{} {}", x.proof, y.proof));
                match operator(&b.op)? {
                    "add" => meant(format!("({x} + {y})"), format!("(add_ok {p})")),
                    "sub" => meant(format!("({x} - {y})"), format!("(sub_ok {p})")),
                    "mul" => meant(format!("({x} * {y})"), format!("(mul_ok {p})")),
                    _ => meant(format!("(M.over {x} {y})"), format!("(div_ok M {p})")),
                }
            }
            Expr::If(i) => {
                let c = self.say(m, scope, &i.cond)?.code;
                let a = self.mean_block(m, scope, &i.then_branch, &|s, e| self.mean(m, s, e))?;
                let (_, other) = i.else_branch.as_ref().ok_or("an if without an else")?;
                let b = self.mean(m, scope, other)?;
                meant(
                    format!("(if_ {c} {} {})", a.real, b.real),
                    format!("(if_ok {c} {} {})", a.proof, b.proof),
                )
            }
            Expr::Call(c) => {
                let Expr::Path(p) = &*c.func else {
                    return Err("a call of something without a name".into());
                };
                let name = p.path.segments.last().ok_or("a call")?.ident.to_string();
                if name == "sum" {
                    let (list, x, of, body) = self.each(m, scope, &c.args)?;
                    let mut inner = scope.clone();
                    inner.insert(x.clone(), of.clone());
                    let body = self.mean(m, &inner, body)?;
                    let bound = format!("({} : {})", named(&x), self.type_name("", &of));
                    return meant(
                        format!("(total (λ {bound}. {}) {})", body.real, list.code),
                        format!("(sum_ok (λ {bound}. {}) {})", body.proof, list.code),
                    );
                }
                if name == "exact" {
                    let x = self.say(m, scope, &c.args[0])?.code;
                    return meant(format!("(real {x})"), format!("(exact_ok {x})"));
                }
                self.mean_apply(
                    m,
                    scope,
                    self.find(m, &name)?,
                    &c.args.iter().collect::<Vec<_>>(),
                )
            }
            Expr::MethodCall(c) => {
                let method = c.method.to_string();
                let mut args = vec![&*c.receiver];
                args.extend(&c.args);
                if self.say(m, scope, &c.receiver)?.of == Type::Near {
                    let x = self.mean(m, scope, &c.receiver)?;
                    match method.as_str() {
                        "sqrt" => {
                            return meant(
                                format!("(sqrt {})", x.real),
                                format!("(sqrt_ok {})", x.proof),
                            );
                        }
                        "abs" => {
                            return meant(
                                format!("(abs {})", x.real),
                                format!("(abs_ok {})", x.proof),
                            );
                        }
                        "powf" => {
                            let y = self.mean(m, scope, &c.args[0])?;
                            return meant(
                                format!("(exp ({} * M.ln {}))", y.real, x.real),
                                format!("(powf_ok M G {} {})", x.proof, y.proof),
                            );
                        }
                        "exp" => {
                            return meant(
                                format!("(exp {})", x.real),
                                format!("(exp_ok M G {})", x.proof),
                            );
                        }
                        "ln" => {
                            return meant(
                                format!("(M.ln {})", x.real),
                                format!("(ln_ok M G {})", x.proof),
                            );
                        }
                        _ => (),
                    }
                }
                self.mean_apply(m, scope, self.find(m, &method)?, &args)
            }
            _ => Err("an expression without a meaning over the reals".into()),
        }
    }

    fn mean_apply(&self, m: &str, scope: &Scope, f: &Function, args: &[&Expr]) -> Result<Meant> {
        let (mut real, mut proof) = (String::new(), String::new());
        for (a, (_, of)) in args.iter().zip(&f.params) {
            if *of == Type::Near {
                let x = self.mean(m, scope, a)?;
                real += &format!(" {}", x.real);
                proof += &format!(" {}", x.proof);
            } else {
                let x = self.say(m, scope, a)?.code;
                real += &format!(" {x}");
                proof += &format!(" {x}");
            }
        }
        let name = if f.module == m {
            f.name.clone()
        } else {
            format!("{}ᵐ.{}", title(&f.module), f.name)
        };
        Ok(Meant {
            real: format!("({name}-is M{real})"),
            proof: format!("({name}-ok M G{proof})"),
        })
    }

    fn mean_block(
        &self,
        m: &str,
        scope: &Scope,
        block: &syn::Block,
        last: &dyn Fn(&Scope, &Expr) -> Result<Meant>,
    ) -> Result<Meant> {
        let mut scope = scope.clone();
        let (mut reals, mut proofs) = (String::new(), String::new());
        for (i, stmt) in block.stmts.iter().enumerate() {
            match stmt {
                Stmt::Local(l) => {
                    let (name, value) = local(l)?;
                    let said = self.say(m, &scope, value)?;
                    let it = named(&name);
                    if said.of == Type::Near {
                        let x = self.mean(m, &scope, value)?;
                        reals += &format!("let {it}ʳ = {} in ", x.real);
                        proofs += &format!("let {it}ᵖ = {} in ", x.proof);
                    } else {
                        reals += &format!("let {it} = {} in ", said.code);
                        proofs += &format!("let {it} = {} in ", said.code);
                    }
                    scope.insert(name, said.of);
                }
                Stmt::Expr(e, None) if i + 1 == block.stmts.len() => {
                    let it = last(&scope, e)?;
                    return Ok(if reals.is_empty() {
                        it
                    } else {
                        Meant {
                            real: format!("({reals}{})", it.real),
                            proof: format!("({proofs}{})", it.proof),
                        }
                    });
                }
                _ => return Err("a statement that isn't a let".into()),
            }
        }
        Err("a block without a value".into())
    }

    /// What a `bool` claims of the reals where it is true. `proof` is a function of its being true.
    fn claim(&self, m: &str, scope: &Scope, e: &Expr) -> Result<Meant> {
        let plain = |code: String| {
            Ok(Meant {
                real: format!("({code} ≡ true)"),
                proof: "(λ h. h)".into(),
            })
        };
        match e {
            Expr::Paren(p) => self.claim(m, scope, &p.expr),
            Expr::Block(b) => self.mean_block(m, scope, &b.block, &|s, e| self.claim(m, s, e)),
            Expr::Binary(b) if matches!(b.op, BinOp::And(_)) => {
                let (x, y) = (
                    self.claim(m, scope, &b.left)?,
                    self.claim(m, scope, &b.right)?,
                );
                Ok(Meant {
                    real: format!("({} × {})", x.real, y.real),
                    proof: format!("(both_ok {} {})", x.proof, y.proof),
                })
            }
            Expr::MethodCall(c) => {
                if let Some((list, x, of, body)) = self.every(m, scope, c)? {
                    let mut inner = scope.clone();
                    inner.insert(x.clone(), of.clone());
                    let body = self.claim(m, &inner, body)?;
                    let bound = format!("({} : {})", named(&x), self.type_name("", &of));
                    return Ok(Meant {
                        real: format!("(All (λ {bound}. {}) {})", body.real, list.code),
                        proof: format!("(every_ok (λ {bound}. {}) {})", body.proof, list.code),
                    });
                }
                if self.say(m, scope, &c.receiver)?.of == Type::Near {
                    let x = self.mean(m, scope, &c.receiver)?;
                    return match c.method.to_string().as_str() {
                        "within" => {
                            let limit = self.say(m, scope, &c.args[0])?.code;
                            Ok(Meant {
                                real: format!("({} ≤± real {limit})", x.real),
                                proof: format!("(within_ok {} {limit})", x.proof),
                            })
                        }
                        "positive" => Ok(Meant {
                            real: format!("(𝟘 < {})", x.real),
                            proof: format!("(positive_ok {})", x.proof),
                        }),
                        "nonnegative" => Ok(Meant {
                            real: format!("(𝟘 ≤ {})", x.real),
                            proof: format!("(nonnegative_ok {})", x.proof),
                        }),
                        "known" => Ok(Meant {
                            real: "Unit".into(),
                            proof: "(λ _. tt)".into(),
                        }),
                        other => Err(format!("Near::{other} as a claim")),
                    };
                }
                let mut args = vec![&*c.receiver];
                args.extend(&c.args);
                self.claim_apply(m, scope, self.find(m, &c.method.to_string())?, &args)
            }
            Expr::Call(c) => {
                let Expr::Path(p) = &*c.func else {
                    return Err("a call of something without a name".into());
                };
                let name = p.path.segments.last().ok_or("a call")?.ident.to_string();
                self.claim_apply(
                    m,
                    scope,
                    self.find(m, &name)?,
                    &c.args.iter().collect::<Vec<_>>(),
                )
            }
            _ => plain(self.say(m, scope, e)?.code),
        }
    }

    fn claim_apply(&self, m: &str, scope: &Scope, f: &Function, args: &[&Expr]) -> Result<Meant> {
        let it = self.mean_apply(m, scope, f, args)?;
        Ok(Meant {
            real: it.real.replacen("-is ", "-says ", 1),
            proof: it.proof,
        })
    }

    /// The file that says what the code means.
    pub fn meaning(&self, module: &str) -> Result<String> {
        let mut out = format!(
            "-- Written from crates/processworks/src/proved/{module}.rs by `just processworks prove`: change that, not this.\n\n\
             from Prim.Native.Nat use ℕ\nfrom Proofs.Words use\n    {}\n",
            MEANINGS.join(", ")
        );
        let own = self.order.iter().filter_map(|item| {
            let (kind, name) = item.split_once(' ')?;
            let (of, name) = match kind {
                "fn" => name.split_once("::")?,
                "const" => (self.constants[name].0.as_str(), name),
                _ => (self.structs[name].module.as_str(), name),
            };
            (of == module).then(|| named(name))
        });
        out += &format!(
            "from Proofs.Code.{} use {}\n",
            title(module),
            own.collect::<Vec<_>>().join(", ")
        );
        let before = self.modules.iter().position(|m| m == module).unwrap_or(0);
        for other in &self.modules[..=before] {
            out += &format!("use Proofs.Code.{} as {}\n", title(other), title(other));
            if other != "near" && other != module {
                out += &format!("use Proofs.Meaning.{0} as {0}ᵐ\n", title(other));
            }
        }
        for f in self.functions.iter().filter(|f| f.module == module) {
            out += &self
                .function_meaning(f)
                .map_err(|e| format!("{module}::{}: {e}", f.name))?;
        }
        Ok(out)
    }

    fn function_meaning(&self, f: &Function) -> Result<String> {
        let (m, name) = (&f.module, &f.name);
        let scope: Scope = f.params.iter().cloned().collect();
        let (mut reals, mut real_args, mut proofs, mut proof_args, mut same) = (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            (String::new(), String::new()),
        );
        for (p, of) in &f.params {
            let (p, ty) = (named(p), self.type_name("", of));
            if *of == Type::Near {
                reals += "ℝ → ";
                real_args += &format!(" {p}ʳ");
                proofs += &format!("{{{p}ʳ : ℝ}} {{{p} : Near.Near}} → Sound {p}ʳ {p} → ");
                proof_args += &format!(" {{{p}ʳ}} {{{p}}} {p}ᵖ");
                same.0 += &format!(" {p}ʳ");
            } else {
                reals += &format!("{ty} → ");
                real_args += &format!(" {p}");
                proofs += &format!("({p} : {ty}) → ");
                proof_args += &format!(" {p}");
                same.0 += &format!(" {p}");
            }
            same.1 += &format!(" {p}");
        }
        let guess = if f.guesses { " G" } else { "" };
        let code = format!("{}.{}{guess}{}", title(m), named(name), same.1);
        match f.gives {
            Type::Near if let Some((count, zero, more)) = recursion(f) => {
                let zero = self.mean_block(m, &scope, zero, &|s, e| self.mean(m, s, e))?;
                let more = self.mean(m, &scope, &less(more, &count))?;
                let at = |args: &str, with: &str| {
                    let with = |a: &str| {
                        if a == count {
                            with.to_string()
                        } else {
                            a.to_string()
                        }
                    };
                    args.split(' ').map(with).collect::<Vec<_>>().join(" ")
                };
                let suc = format!("(suc {count})");
                Ok(format!(
                    "\nunfoldable pub {name}-is : (M : Maths) → {reals}ℝ\n{name}-is M{} = {}\n{name}-is M{} = {}\n\n\
                     pub {name}-ok : (M : Maths) (G : Guesses) → {proofs}Sound ({name}-is M{}) ({code})\n\
                     unfolding {}.{} {name}-is\n{name}-ok M G{} = {}\n{name}-ok M G{} = {}\n",
                    at(&real_args, "zero"),
                    zero.real,
                    at(&real_args, &suc),
                    more.real,
                    same.0,
                    title(m),
                    named(name),
                    at(&proof_args, "zero"),
                    zero.proof,
                    at(&proof_args, &suc),
                    more.proof,
                ))
            }
            Type::Near => {
                let it = self.mean_block(m, &scope, &f.body, &|s, e| self.mean(m, s, e))?;
                Ok(format!(
                    "\nabbrev pub {name}-is : (M : Maths) → {reals}ℝ\n{name}-is M{real_args} = {}\n\n\
                     pub {name}-ok : (M : Maths) (G : Guesses) → {proofs}Sound ({name}-is M{}) ({code})\n\
                     unfolding {}.{}\n{name}-ok M G{proof_args} = {}\n",
                    it.real,
                    same.0,
                    title(m),
                    named(name),
                    it.proof
                ))
            }
            Type::Bool => {
                let it = self.mean_block(m, &scope, &f.body, &|s, e| self.claim(m, s, e))?;
                Ok(format!(
                    "\nabbrev pub {name}-says : (M : Maths) → {reals}Type 0\n{name}-says M{real_args} = {}\n\n\
                     pub {name}-ok : (M : Maths) (G : Guesses) → {proofs}{code} ≡ true → {name}-says M{}\n\
                     unfolding {}.{}\n{name}-ok M G{proof_args} = {}\n",
                    it.real,
                    same.0,
                    title(m),
                    named(name),
                    it.proof
                ))
            }
            _ => Ok(String::new()),
        }
    }
}

fn operator(op: &BinOp) -> Result<&'static str> {
    match op {
        BinOp::Add(_) => Ok("add"),
        BinOp::Sub(_) => Ok("sub"),
        BinOp::Mul(_) => Ok("mul"),
        BinOp::Div(_) => Ok("div"),
        _ => Err("an operation on Near that the proofs don't have".into()),
    }
}

fn local(l: &syn::Local) -> Result<(String, &Expr)> {
    let pat = match &l.pat {
        Pat::Type(t) => &t.pat,
        other => other,
    };
    match (pat, &l.init) {
        (Pat::Ident(i), Some(init)) if init.diverge.is_none() && i.mutability.is_none() => {
            Ok((i.ident.to_string(), &init.expr))
        }
        _ => Err("a let that isn't `let name = value`".into()),
    }
}

fn closure_of_one(f: &syn::ExprClosure) -> Result<String> {
    match f.inputs.first() {
        Some(Pat::Ident(i)) if f.inputs.len() == 1 => Ok(i.ident.to_string()),
        _ => Err("a closure that doesn't take one plain name".into()),
    }
}

/// A body `if count == 0 { … } else { … }` that calls itself: the count, and both branches.
fn recursion(f: &Function) -> Option<(String, &syn::Block, &Expr)> {
    let [Stmt::Expr(Expr::If(i), None)] = f.body.stmts.as_slice() else {
        return None;
    };
    let Expr::Binary(c) = &*i.cond else {
        return None;
    };
    let (BinOp::Eq(_), Expr::Path(p)) = (&c.op, &*c.left) else {
        return None;
    };
    let count = path_of(&p.path);
    f.params
        .iter()
        .find(|(name, of)| *name == count && *of == Type::Count)?;
    Some((count, &i.then_branch, &i.else_branch.as_ref()?.1))
}

/// `e` with `count - 1` for `count`: what a pattern `suc count` calls it.
fn less(e: &Expr, count: &str) -> Expr {
    let mut e = e.clone();
    replace(&mut e, count);
    e
}

fn replace(e: &mut Expr, count: &str) {
    match e {
        Expr::Binary(b)
            if matches!(b.op, BinOp::Sub(_))
                && matches!(&*b.left, Expr::Path(p) if path_of(&p.path) == count) =>
        {
            *e = (*b.left).clone();
        }
        Expr::Binary(b) => {
            replace(&mut b.left, count);
            replace(&mut b.right, count);
        }
        Expr::Block(b) => b.block.stmts.iter_mut().for_each(|s| match s {
            Stmt::Local(l) => l.init.iter_mut().for_each(|i| replace(&mut i.expr, count)),
            Stmt::Expr(e, _) => replace(e, count),
            _ => (),
        }),
        Expr::Call(c) => c.args.iter_mut().for_each(|a| replace(a, count)),
        Expr::Paren(p) => replace(&mut p.expr, count),
        _ => (),
    }
}

/// Every name that a block mentions, as text.
fn words(block: &syn::Block) -> String {
    block.to_token_stream().to_string()
}
