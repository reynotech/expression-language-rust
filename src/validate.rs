//! Schema-aware validation: [`ExpressionLanguage::validate`].
//!
//! [`lint`](ExpressionLanguage::lint) tells whether an expression is
//! *syntactically* valid. `validate` goes one step further and checks it
//! against a [`Schema`], a description of the variables, object properties and
//! functions it may use, without evaluating anything. Hard syntax errors are
//! returned as `Err`, exactly like `lint`; everything else is a list of
//! [`Diagnostic`]s.
//!
//! ```
//! use expression_language::schema::{Object, Schema, Type};
//! use expression_language::{ExpressionLanguage, Severity};
//!
//! let schema = Schema::new()
//!     .number("order.total")
//!     .string("order.status")
//!     .optional("user", Type::Object(Object::new().boolean("active").string("name")))
//!     .closed();
//! let el = ExpressionLanguage::new();
//!
//! // a typo, with a suggestion
//! let found = el.validate("order.totl > 100", &schema)?;
//! assert_eq!((found[0].code, found[0].severity), ("EL002", Severity::Error));
//! assert_eq!(found[0].suggestion.as_deref(), Some("total"));
//!
//! // `user` may be null: a warning, unless the expression checks it first
//! assert_eq!(el.validate("user.active", &schema)?[0].code, "EL009");
//! assert!(el.validate("user && user.active", &schema)?.is_empty());
//! assert!(el.validate("user?.active", &schema)?.is_empty());
//! assert!(el.validate("order.total > 100 and order.status == 'open'", &schema)?.is_empty());
//! # Ok::<(), expression_language::Error>(())
//! ```
//!
//! # What it knows and what it does not
//!
//! PHP and JavaScript are dynamically typed, and so is this crate: a schema is
//! a *declaration of intent*, never a guarantee. The validator therefore
//! follows three rules.
//!
//! * **Provable failures are errors.** When, for every value the schema
//!   allows, evaluating the expression in the dialect of the instance fails,
//!   it is an `Error`: an unknown function, a call with the wrong number of
//!   arguments, `[1] + 1` or `'abc' * 2` in PHP, `x / 0`, a property read on
//!   a number, a property read on a value that is always `null`.
//! * **Uncertainty is a warning or a hint.** A value that is *sometimes*
//!   wrong (`Optional` read without a guard, a union where one alternative
//!   fails) is a `Warning`. An operation that works through an implicit
//!   coercion (`'5' + 3` is `8` in PHP and `"53"` in JavaScript) is a
//!   `Warning` or a `Hint` and never an error.
//! * **When in doubt, say nothing.** [`Type::Any`] and [`Type::Unknown`] are
//!   valid everywhere; an inferred type that cannot be determined is
//!   `Unknown`; an open schema accepts what it does not mention.
//!
//! ## Dialects
//!
//! The dialect of the [`ExpressionLanguage`] decides what is certain. For
//! instance `[1] + 1` fails in PHP but is a string in JavaScript; `'5' * 2` is
//! `10` in both; `n.length` where `n` is a number fails in both because the
//! property of a non-object cannot be read.
//!
//! ## `null` and short-circuits
//!
//! Reading a property, an item or calling a method on a value whose type
//! includes `null` is `EL009` (a warning; an error when the value is always
//! `null`) unless the expression guards it:
//!
//! * `a && a.b`, `a and a.b`, `a ? a.b : x`, `a != null && a.b`,
//!   `a == null || a.b`, `not a || a.b` (and `isset(a) && a.b` in the JS
//!   dialect): the guarded branch sees `a` as not null;
//! * `a?.b`: the access is skipped when `a` is `null`, and the rest of the
//!   chain (`a?.b.c`) with it;
//! * `a.b ?? x`: the chain on the left of `??` tolerates `null` and missing
//!   values, whatever their type.
//!
//! The value of an item of an array (`items[0]`) is assumed to exist: a
//! missing key is not reported.
//!
//! ## Literals
//!
//! A literal has the type of its value: `'abc'` is the enumeration of that one
//! string, so `status == 'bogus'` is found impossible for a status declared as
//! `'open' | 'closed'` (`EL008`), and `'abc' * 2` is found to fail in PHP.
//!
//! ## Functions
//!
//! A call is checked against the [`FunctionSignature`] declared in the schema
//! ([`Schema::function`]) or attached to the registered
//! [`ExpressionFunction`](crate::ExpressionFunction); the built-ins and the
//! providers of this crate have one. A function without a signature is only
//! checked for existing (`EL003`) and for being deprecated (`EL007`). Calling
//! a function that is neither registered nor declared is an error even in an
//! open schema, because it fails whatever the data.
//!
//! ## What is not checked
//!
//! Method calls are not checked beyond the type of the receiver (a schema has
//! no methods), and neither are the elements of array literals against each
//! other, the keys of arrays, regular expressions, ranges or the access policy
//! and limits of the instance (they apply when evaluating).

use crate::diagnostics::{code, Diagnostic, Severity};
use crate::error::{levenshtein, Result};
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::function::{Dialect, FunctionSignature, Functions};
use crate::language::ExpressionLanguage;
use crate::lexer::Lexer;
use crate::limits::check_tree;
use crate::node::{ArrayNode, ConstantNode, GetAttrNode, GetAttrType, Node};
use crate::ops;
use crate::parser::{Parser, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES};
use crate::schema::{Additional, EnumValue, Schema, Type};
use crate::span::{Span, SpanMap};
use crate::value::Value;

const FLAGS: u32 = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;

impl ExpressionLanguage {
    /// Checks an expression against a [`Schema`], in the dialect of this
    /// instance. Syntax errors (and exceeded parse limits) are `Err`, like in
    /// [`lint`](Self::lint); everything else is returned as [`Diagnostic`]s,
    /// ordered by position. See the [`validate` module](crate::validate) for
    /// what is checked.
    ///
    /// A [`ParsedExpression`] or a
    /// [`PreparedExpression`](crate::PreparedExpression) is accepted too, see
    /// [`validate_parsed`](Self::validate_parsed).
    ///
    /// ```
    /// use expression_language::schema::Schema;
    /// use expression_language::{Error, ExpressionLanguage};
    ///
    /// let el = ExpressionLanguage::new();
    /// let schema = Schema::new().string("name");
    /// assert!(el.validate("strtoupper(name)", &schema)?.iter().any(|d| d.code == "EL003"));
    /// assert!(matches!(el.validate("name +", &schema), Err(Error::Syntax(_))));
    /// # Ok::<(), Error>(())
    /// ```
    pub fn validate(
        &self,
        expression: impl ExpressionSource,
        schema: &Schema,
    ) -> Result<Vec<Diagnostic>> {
        if let Some(parsed) = expression.as_parsed() {
            return self.validate_parsed(parsed, schema);
        }
        let dialect = self.dialect();
        let stream = Lexer::with_dialect(dialect)
            .limited_by(self.limits())
            .tokenize_with_spans(expression.source())?;
        let (node, spans) = Parser::new(Vec::<String>::new())
            .with_dialect(dialect)
            .with_limits(self.limits())
            .parse_with_spans(stream, &[], FLAGS)?;
        Ok(run(&node, Some(&spans), self.functions(), schema))
    }

    /// Like [`validate`](Self::validate) for a tree that is already parsed (a
    /// [`ParsedExpression`], or the
    /// [`parsed()`](crate::PreparedExpression::parsed) of a prepared one).
    ///
    /// The spans are recovered by parsing the source text again; when the
    /// source does not give back the same tree (a tree built by hand or
    /// deserialized from another text), the diagnostics have no span.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    /// use expression_language::ExpressionLanguage;
    ///
    /// let el = ExpressionLanguage::new();
    /// let source = "n > 1 and nn < 2";
    /// let parsed = el.parse(source, &[], 3)?;
    /// let schema = Schema::new().number("n").closed();
    /// let found = el.validate_parsed(&parsed, &schema)?;
    /// assert_eq!(found[0].span.unwrap().slice(source), "nn");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn validate_parsed(
        &self,
        parsed: &ParsedExpression,
        schema: &Schema,
    ) -> Result<Vec<Diagnostic>> {
        check_tree(parsed.nodes(), self.limits())?;
        let dialect = self.dialect();
        let spans = Lexer::with_dialect(dialect)
            .limited_by(self.limits())
            .tokenize_with_spans(ExpressionSource::source(parsed))
            .and_then(|stream| {
                Parser::new(Vec::<String>::new())
                    .with_dialect(dialect)
                    .with_limits(self.limits())
                    .parse_with_spans(stream, &[], FLAGS)
            })
            .ok()
            .filter(|(node, spans)| {
                spans.len() == parsed.nodes().node_count()
                    && node.dump_with(dialect) == parsed.nodes().dump_with(dialect)
            })
            .map(|(_, spans)| spans);
        Ok(run(
            parsed.nodes(),
            spans.as_ref(),
            self.functions(),
            schema,
        ))
    }
}

fn run(
    root: &Node,
    spans: Option<&SpanMap>,
    functions: &Functions,
    schema: &Schema,
) -> Vec<Diagnostic> {
    let mut checker = Checker {
        js: functions.dialect() == Dialect::Js,
        strict: functions.dialect() == Dialect::Strict,
        schema,
        functions,
        spans,
        diagnostics: Vec::new(),
        refined: Vec::new(),
        guarded_name: false,
        conditional: 0,
    };
    checker.visit(root, &mut 0);
    let mut diagnostics = checker.diagnostics;
    diagnostics.sort_by_key(|d| d.span.map_or(usize::MAX, |s| s.start));
    diagnostics
}

/// What the validator knows about the value of a node. `short` says that the
/// value may additionally be `null` because a `?.` earlier in the same chain
/// was skipped; it is added back (see [`Inferred::finish`]) when the chain
/// ends, and the links of the chain do not report it.
#[derive(Clone, Debug)]
struct Inferred {
    ty: Type,
    short: bool,
}

impl Inferred {
    fn of(ty: Type) -> Inferred {
        Inferred { ty, short: false }
    }

    fn finish(self) -> Type {
        if self.short {
            Type::union([self.ty, Type::Null])
        } else {
            self.ty
        }
    }
}

/// A type reduced to what the operators care about.
#[derive(Clone, Debug, PartialEq)]
enum Atom {
    /// Not known.
    Dyn,
    Null,
    Bool,
    Int,
    Float,
    /// Integer or float.
    Num,
    /// A string of unknown content.
    Str,
    /// A string literal that is a number.
    NumStr,
    /// A string literal that is not a number.
    NonNumStr,
    Arr(Type),
    Obj,
}

impl Atom {
    fn is_string(&self) -> bool {
        matches!(self, Atom::Str | Atom::NumStr | Atom::NonNumStr)
    }

    fn is_numeric(&self) -> bool {
        matches!(self, Atom::Int | Atom::Float | Atom::Num)
    }
}

/// How an atom fares as an operand.
enum Verdict {
    Fine,
    Note(Severity, String),
    Fatal(String),
}

/// How an argument fits a parameter.
enum Fit {
    Yes,
    Maybe(Severity, String),
    No,
}

/// The positions of the nodes of a binary operation.
struct Operands<'n> {
    right: &'n Node,
    node: usize,
    left_index: usize,
    right_index: usize,
}

struct Checker<'a> {
    js: bool,
    /// The Strict dialect: no implicit conversion, so a kind that an operator
    /// does not accept is a definite error.
    strict: bool,
    schema: &'a Schema,
    functions: &'a Functions,
    spans: Option<&'a SpanMap>,
    diagnostics: Vec<Diagnostic>,
    /// Paths known not to be null where the walk is.
    refined: Vec<String>,
    /// The next variable is the left side of a `??`.
    guarded_name: bool,
    /// How many short-circuited positions (the right side of `&&`, `||`,
    /// `??`, the branches of `?:`) the walk is in: what fails there only fails
    /// when that part is evaluated.
    conditional: usize,
}

impl Checker<'_> {
    fn span(&self, index: usize) -> Option<Span> {
        self.spans.and_then(|s| s.get(index))
    }

    fn head(&self, index: usize) -> Option<Span> {
        self.spans
            .and_then(|s| s.head(index))
            .or_else(|| self.span(index))
    }

    fn push(&mut self, mut diagnostic: Diagnostic, span: Option<Span>) {
        diagnostic.span = span;
        // a failure in a part that may never run is not certain
        if self.conditional > 0
            && diagnostic.severity == Severity::Error
            && matches!(
                diagnostic.code,
                code::ARGUMENT_TYPE
                    | code::OPERATOR_TYPE
                    | code::POSSIBLY_NULL
                    | code::INVALID_ACCESS
            )
        {
            diagnostic.severity = Severity::Warning;
        }
        self.diagnostics.push(diagnostic);
    }

    fn visit_type(&mut self, node: &Node, index: &mut usize) -> Type {
        self.visit(node, index).finish()
    }

    /// Visits `node` (whose pre-order index is `*index`), leaving `*index` after
    /// its subtree.
    fn visit(&mut self, node: &Node, index: &mut usize) -> Inferred {
        let me = *index;
        *index += 1;
        let inferred = match node {
            Node::Constant(c) => Inferred::of(literal_type(c)),
            Node::Name(name) | Node::NullCoalescedName(name) => {
                let guarded = std::mem::take(&mut self.guarded_name)
                    || matches!(node, Node::NullCoalescedName(_));
                Inferred::of(self.variable(name, me, guarded))
            }
            Node::Unary {
                operator,
                node: operand,
            } => {
                let ty = self.visit_type(operand, index);
                Inferred::of(self.unary(operator, &ty, me + 1))
            }
            Node::Binary {
                operator,
                left,
                right,
            } => Inferred::of(self.binary(operator, left, right, me, index)),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                let condition = self.visit_type(expr1, index);
                let when_true = guards(expr1, true, self.js);
                let when_false = guards(expr1, false, self.js);
                let mut branches = Vec::new();
                self.conditional += 1;
                match expr2 {
                    Some(then) => branches.push(self.visit_refined(then, when_true, index)),
                    None => branches.extend(condition.without_null()),
                }
                branches.push(self.visit_refined(expr3, when_false, index));
                self.conditional -= 1;
                Inferred::of(Type::union(branches))
            }
            Node::NullCoalesce { expr1, expr2 } => {
                self.guarded_name = matches!(**expr1, Node::Name(_));
                let left = self.visit_type(expr1, index);
                self.guarded_name = false;
                self.conditional += 1;
                let right = self.visit_type(expr2, index);
                self.conditional -= 1;
                Inferred::of(Type::union(left.without_null().into_iter().chain([right])))
            }
            Node::GetAttr(g) => self.get_attr(g, me, index),
            Node::Function { name, arguments } => {
                Inferred::of(self.call(name, arguments, me, index))
            }
            Node::Array(a) => Inferred::of(self.array(a, index)),
        };
        if !self.refined.is_empty() {
            if let Some(path) = path_of(node) {
                if self.refined.contains(&path) {
                    if let Some(ty) = inferred.ty.without_null() {
                        return Inferred::of(ty);
                    }
                }
            }
        }
        inferred
    }

    /// Visits `node` where the paths of `known` are not null.
    fn visit_refined(&mut self, node: &Node, known: Vec<String>, index: &mut usize) -> Type {
        let mark = self.refined.len();
        self.refined.extend(known);
        let ty = self.visit_type(node, index);
        self.refined.truncate(mark);
        ty
    }

    fn variable(&mut self, name: &str, index: usize, guarded: bool) -> Type {
        if let Some(ty) = self.schema.variable(name) {
            return ty.clone();
        }
        if self.schema.is_closed() {
            let severity = if guarded {
                Severity::Warning
            } else {
                Severity::Error
            };
            let mut d = Diagnostic::new(
                severity,
                code::UNKNOWN_VARIABLE,
                format!("unknown variable \"{}\"", name),
            );
            d.suggestion = suggest(name, self.schema.variables().map(|(n, _)| n));
            let span = self.span(index);
            self.push(d, span);
        }
        Type::Unknown
    }

    // ------------------------------------------------------------------
    // Operators
    // ------------------------------------------------------------------

    fn unary(&mut self, operator: &str, ty: &Type, operand_index: usize) -> Type {
        match operator {
            "not" | "!" => Type::Boolean,
            "-" | "+" => {
                let atoms = self.atoms(ty);
                // `-x` and `+x` are `x * -1` and `x * 1`
                self.check_operand(operator, "*", &atoms, &[], ty, operand_index);
                self.numeric_result("*", &atoms, &atoms)
            }
            "~" if self.strict => {
                self.require("~", ty, operand_index, "an integer", |a| {
                    matches!(a, Atom::Int | Atom::Num)
                });
                Type::Integer
            }
            "~" => {
                let atoms = self.atoms(ty);
                if !self.js {
                    let verdicts: Vec<Verdict> = atoms
                        .iter()
                        .map(|a| match a {
                            Atom::Null | Atom::Bool | Atom::Arr(_) | Atom::Obj => Verdict::Fatal(
                                format!("bitwise not is not defined for {}", describe(a)),
                            ),
                            _ => Verdict::Fine,
                        })
                        .collect();
                    self.report_operand("~", ty, verdicts, operand_index);
                }
                Type::Integer
            }
            _ => Type::Unknown,
        }
    }

    fn binary(
        &mut self,
        operator: &str,
        left: &Node,
        right: &Node,
        me: usize,
        index: &mut usize,
    ) -> Type {
        let left_index = *index;
        let lt = self.visit_type(left, index);
        let known = match operator {
            "and" | "&&" => guards(left, true, self.js),
            "or" | "||" => guards(left, false, self.js),
            _ => Vec::new(),
        };
        let right_index = *index;
        let short_circuits = matches!(operator, "and" | "&&" | "or" | "||");
        self.conditional += usize::from(short_circuits);
        let rt = self.visit_refined(right, known, index);
        self.conditional -= usize::from(short_circuits);
        let operands = Operands {
            right,
            node: me,
            left_index,
            right_index,
        };
        match operator {
            "and" | "&&" | "or" | "||" if self.js => Type::union([lt, rt]),
            "and" | "&&" | "or" | "||" | "xor" => Type::Boolean,
            "==" | "!=" | "===" | "!==" => {
                self.comparison(operator, &lt, &rt, &operands);
                Type::Boolean
            }
            "<" | ">" | "<=" | ">=" => Type::Boolean,
            "in" | "not in" => {
                self.membership(operator, &lt, &rt, &operands);
                Type::Boolean
            }
            "+" | "-" | "*" | "/" | "%" | "**" => self.arithmetic(operator, &lt, &rt, &operands),
            "~" if self.strict => {
                for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                    self.require("~", ty, at, "a string", Atom::is_string);
                }
                Type::String
            }
            "&" | "|" | "^" | "<<" | ">>" if self.strict => {
                for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                    self.require(operator, ty, at, "an integer", |a| {
                        matches!(a, Atom::Int | Atom::Num)
                    });
                }
                Type::Integer
            }
            "matches" if self.strict => {
                for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                    self.require("matches", ty, at, "a string", Atom::is_string);
                }
                Type::Boolean
            }
            "contains" | "starts with" | "ends with" if self.strict => {
                for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                    self.require(operator, ty, at, "a string", Atom::is_string);
                }
                Type::Boolean
            }
            "~" => {
                if !self.js {
                    for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                        let verdicts = self
                            .atoms(ty)
                            .iter()
                            .map(|a| match a {
                                Atom::Arr(_) => Verdict::Note(
                                    Severity::Warning,
                                    "an array is converted to the string \"Array\"".into(),
                                ),
                                _ => Verdict::Fine,
                            })
                            .collect();
                        self.report_operand("~", ty, verdicts, at);
                    }
                }
                Type::String
            }
            "&" | "|" | "^" | "<<" | ">>" => {
                let (la, ra) = (self.atoms(&lt), self.atoms(&rt));
                if !self.js {
                    for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                        let verdicts = self
                            .atoms(ty)
                            .iter()
                            .map(|a| match a {
                                Atom::Arr(_) | Atom::Obj => Verdict::Fatal(format!(
                                    "bitwise operators are not defined for {}",
                                    describe(a)
                                )),
                                _ => Verdict::Fine,
                            })
                            .collect();
                        self.report_operand(operator, ty, verdicts, at);
                    }
                    if la.iter().all(|a| *a == Atom::Str) && ra.iter().all(|a| *a == Atom::Str) {
                        return Type::String;
                    }
                }
                Type::Integer
            }
            ".." => {
                let (la, ra) = (self.atoms(&lt), self.atoms(&rt));
                if la.iter().chain(&ra).all(|a| *a == Atom::Int) {
                    Type::array(Type::Integer)
                } else {
                    Type::array(Type::Unknown)
                }
            }
            "matches" => {
                if !self.js {
                    let verdicts =
                        |side: &str, bad: fn(&Atom) -> bool, ty: &Type, c: &Self| -> Vec<Verdict> {
                            c.atoms(ty)
                                .iter()
                                .map(|a| {
                                    if bad(a) {
                                        Verdict::Fatal(format!(
                                            "{} of `matches` cannot be {}",
                                            side,
                                            describe(a)
                                        ))
                                    } else {
                                        Verdict::Fine
                                    }
                                })
                                .collect()
                        };
                    let on_left = verdicts("the subject", |a| matches!(a, Atom::Arr(_)), &lt, self);
                    self.report_operand("matches", &lt, on_left, left_index);
                    let on_right = verdicts(
                        "the pattern",
                        |a| matches!(a, Atom::Null | Atom::Arr(_) | Atom::Obj),
                        &rt,
                        self,
                    );
                    self.report_operand("matches", &rt, on_right, right_index);
                    Type::Integer
                } else {
                    Type::Boolean
                }
            }
            "contains" | "starts with" | "ends with" => {
                for (ty, at) in [(&lt, left_index), (&rt, right_index)] {
                    let verdicts = self
                        .atoms(ty)
                        .iter()
                        .map(|a| match a {
                            Atom::Arr(_) => Verdict::Fatal(format!(
                                "`{}` needs strings, not {}",
                                operator,
                                describe(a)
                            )),
                            _ => Verdict::Fine,
                        })
                        .collect();
                    self.report_operand(operator, ty, verdicts, at);
                }
                Type::Boolean
            }
            _ => Type::Unknown,
        }
    }

    fn atoms(&self, ty: &Type) -> Vec<Atom> {
        let mut atoms: Vec<Atom> = Vec::new();
        let mut add = |atom: Atom| {
            if !atoms.contains(&atom) {
                atoms.push(atom);
            }
        };
        for atom in ty.atoms() {
            match atom {
                Type::Any | Type::Unknown => add(Atom::Dyn),
                Type::Null => add(Atom::Null),
                Type::Boolean => add(Atom::Bool),
                Type::Integer => add(Atom::Int),
                Type::Float => add(Atom::Float),
                Type::Number => add(Atom::Num),
                Type::String => add(Atom::Str),
                Type::Array(elem) => add(Atom::Arr(*elem)),
                Type::Object(_) => add(Atom::Obj),
                Type::Enum(values) => {
                    for value in values {
                        add(match value {
                            EnumValue::Bool(_) => Atom::Bool,
                            EnumValue::Int(_) => Atom::Int,
                            EnumValue::String(s) => self.classify_string(&s),
                        });
                    }
                }
                Type::Optional(_) | Type::Union(_) => {}
            }
        }
        atoms
    }

    /// Whether a string literal is a number, in the sense of the dialect.
    fn classify_string(&self, s: &str) -> Atom {
        let numeric = if self.js {
            ops::numeric_string(s.trim()).is_some()
        } else {
            ops::numeric_string(s).is_some() || ops::parse_numeric_prefix(s).is_some()
        };
        if numeric {
            Atom::NumStr
        } else {
            Atom::NonNumStr
        }
    }

    fn arithmetic(&mut self, operator: &str, lt: &Type, rt: &Type, at: &Operands<'_>) -> Type {
        let (la, ra) = (self.atoms(lt), self.atoms(rt));
        if self.js && operator == "+" {
            let strings = |atoms: &[Atom]| atoms.iter().any(Atom::is_string);
            let numbers = |atoms: &[Atom]| atoms.iter().any(|a| a.is_numeric() || *a == Atom::Bool);
            if (strings(&la) && numbers(&ra)) || (numbers(&la) && strings(&ra)) {
                let d = Diagnostic::new(
                    Severity::Warning,
                    code::OPERATOR_TYPE,
                    "`+` between a string and a number concatenates in JavaScript ('5' + 3 is \"53\")",
                )
                .expecting(Type::Number)
                .found(Type::union([lt.clone(), rt.clone()]));
                let span = self.span(at.node);
                self.push(d, span);
            }
        }
        self.check_operand(operator, operator, &la, &ra, lt, at.left_index);
        self.check_operand(operator, operator, &ra, &la, rt, at.right_index);
        if matches!(operator, "/" | "%") && is_zero_literal(at.right) {
            let d = Diagnostic::new(
                Severity::Error,
                code::OPERATOR_TYPE,
                if operator == "/" {
                    "division by zero"
                } else {
                    "modulo by zero"
                },
            );
            let span = self.span(at.right_index);
            self.push(d, span);
        }
        self.numeric_result(operator, &la, &ra)
    }

    /// The type of an arithmetic operation.
    fn numeric_result(&self, operator: &str, la: &[Atom], ra: &[Atom]) -> Type {
        let dynamic = la.iter().chain(ra).any(|a| *a == Atom::Dyn);
        if self.strict {
            let all =
                |atoms: &[Atom], atom: Atom| !atoms.is_empty() && atoms.iter().all(|a| *a == atom);
            return match operator {
                "%" => Type::Integer,
                "/" => Type::Float,
                _ if all(la, Atom::Int) && all(ra, Atom::Int) => Type::Integer,
                _ if all(la, Atom::Float) || all(ra, Atom::Float) => Type::Float,
                _ => Type::Number,
            };
        }
        if self.js {
            if operator != "+" {
                return Type::Number;
            }
            let all =
                |atoms: &[Atom], f: fn(&Atom) -> bool| !atoms.is_empty() && atoms.iter().all(f);
            if all(la, Atom::is_string) || all(ra, Atom::is_string) {
                return Type::String;
            }
            let plain = |a: &Atom| a.is_numeric() || matches!(a, Atom::Bool | Atom::Null);
            if all(la, plain) && all(ra, plain) {
                return Type::Number;
            }
            return Type::Unknown;
        }
        if operator == "+" {
            let all_arrays = |atoms: &[Atom]| {
                !atoms.is_empty() && atoms.iter().all(|a| matches!(a, Atom::Arr(_)))
            };
            if all_arrays(la) && all_arrays(ra) {
                let elems = la.iter().chain(ra).filter_map(|a| match a {
                    Atom::Arr(e) => Some(e.clone()),
                    _ => None,
                });
                return Type::array(Type::union(elems));
            }
            if dynamic || la.iter().chain(ra).any(|a| matches!(a, Atom::Arr(_))) {
                return Type::Unknown;
            }
        }
        if operator == "%" {
            return Type::Integer;
        }
        if operator == "/" || operator == "**" {
            return Type::Number;
        }
        let integral = |a: &Atom| matches!(a, Atom::Int | Atom::Bool | Atom::Null);
        if !dynamic && la.iter().chain(ra).all(integral) {
            return Type::Integer;
        }
        let floating =
            |atoms: &[Atom]| !atoms.is_empty() && atoms.iter().all(|a| *a == Atom::Float);
        if floating(la) || floating(ra) {
            return Type::Float;
        }
        Type::Number
    }

    /// Checks the operands of an arithmetic operator.
    fn check_operand(
        &mut self,
        operator: &str,
        rule: &str,
        atoms: &[Atom],
        other: &[Atom],
        ty: &Type,
        index: usize,
    ) {
        let verdicts: Vec<Verdict> = atoms
            .iter()
            .map(|atom| self.arithmetic_verdict(rule, atom, other))
            .collect();
        self.report_operand(operator, ty, verdicts, index);
    }

    fn arithmetic_verdict(&self, operator: &str, atom: &Atom, other: &[Atom]) -> Verdict {
        use Severity::{Hint, Warning};
        if self.strict {
            return match atom {
                Atom::Dyn | Atom::Num | Atom::Int => Verdict::Fine,
                Atom::Float if operator == "%" => {
                    Verdict::Fatal("`%` takes integers only in the Strict dialect".into())
                }
                Atom::Float => Verdict::Fine,
                other => Verdict::Fatal(format!(
                    "the Strict dialect does not convert {} to a number",
                    describe(other)
                )),
            };
        }
        if self.js {
            return match atom {
                Atom::Null => Verdict::Note(Hint, "null is treated as 0".into()),
                Atom::Bool => Verdict::Note(Hint, "a boolean is treated as 0 or 1".into()),
                _ if operator == "+" => match atom {
                    Atom::Arr(_) | Atom::Obj => Verdict::Note(
                        Warning,
                        format!("{} is converted to a string by `+`", describe(atom)),
                    ),
                    _ => Verdict::Fine,
                },
                Atom::NonNumStr => Verdict::Note(Warning, "a non-numeric string gives NaN".into()),
                Atom::NumStr => {
                    Verdict::Note(Hint, "a numeric string is converted to a number".into())
                }
                Atom::Str => Verdict::Note(
                    Hint,
                    "a string is converted to a number (NaN when it is not numeric)".into(),
                ),
                Atom::Arr(_) | Atom::Obj => {
                    Verdict::Note(Warning, format!("{} is converted to NaN", describe(atom)))
                }
                _ => Verdict::Fine,
            };
        }
        match atom {
            Atom::Null => Verdict::Note(Hint, "null is treated as 0".into()),
            Atom::Bool => Verdict::Note(Hint, "a boolean is treated as 0 or 1".into()),
            Atom::NumStr => Verdict::Note(
                Warning,
                "a numeric string is coerced to a number ('5' + 3 is 8 in PHP but \"53\" in JavaScript)"
                    .into(),
            ),
            Atom::Str => Verdict::Note(
                Warning,
                "a string is coerced to a number, and PHP throws a TypeError when it is not numeric"
                    .into(),
            ),
            Atom::NonNumStr => {
                Verdict::Fatal("PHP throws a TypeError for a non-numeric string".into())
            }
            Atom::Arr(_) if operator == "+" => {
                let others_arrays = other.iter().all(|a| matches!(a, Atom::Arr(_)));
                let others_open = other.iter().any(|a| matches!(a, Atom::Arr(_) | Atom::Dyn));
                if others_arrays {
                    Verdict::Fine
                } else if others_open {
                    Verdict::Note(Warning, "an array can only be added to an array".into())
                } else {
                    Verdict::Fatal("an array can only be added to an array".into())
                }
            }
            Atom::Arr(_) | Atom::Obj => Verdict::Fatal(format!(
                "unsupported operand type: {} in arithmetic",
                describe(atom)
            )),
            _ => Verdict::Fine,
        }
    }

    /// Strict dialect: the operand must be of the kinds `accept` allows (or
    /// not known); anything else is a definite error.
    fn require(
        &mut self,
        operator: &str,
        ty: &Type,
        index: usize,
        wanted: &str,
        accept: fn(&Atom) -> bool,
    ) {
        let verdicts: Vec<Verdict> = self
            .atoms(ty)
            .iter()
            .map(|a| {
                if *a == Atom::Dyn || accept(a) {
                    Verdict::Fine
                } else {
                    Verdict::Fatal(format!(
                        "the Strict dialect needs {} here, not {}",
                        wanted,
                        describe(a)
                    ))
                }
            })
            .collect();
        self.report_operand(operator, ty, verdicts, index);
    }

    /// Turns the verdicts on the atoms of an operand into one diagnostic.
    fn report_operand(&mut self, operator: &str, ty: &Type, verdicts: Vec<Verdict>, index: usize) {
        let total = verdicts.len();
        let fatal: Vec<&String> = verdicts
            .iter()
            .filter_map(|v| match v {
                Verdict::Fatal(m) => Some(m),
                _ => None,
            })
            .collect();
        let (severity, message) = if !fatal.is_empty() {
            if fatal.len() == total {
                (Severity::Error, fatal[0].clone())
            } else {
                (Severity::Warning, format!("may fail: {}", fatal[0]))
            }
        } else {
            let notes: Vec<(Severity, &String)> = verdicts
                .iter()
                .filter_map(|v| match v {
                    Verdict::Note(s, m) => Some((*s, m)),
                    _ => None,
                })
                .collect();
            let Some(best) = notes.iter().max_by_key(|(s, _)| *s) else {
                return;
            };
            let mut severity = best.0;
            // the operand is `null` for sure
            if total == 1 && *ty == Type::Null && severity < Severity::Warning {
                severity = Severity::Warning;
            }
            (severity, best.1.clone())
        };
        let d = Diagnostic::new(
            severity,
            code::OPERATOR_TYPE,
            format!("operand of `{}`: {}", operator, message),
        )
        .found(ty.clone());
        let span = self.span(index);
        self.push(d, span);
    }

    fn comparison(&mut self, operator: &str, lt: &Type, rt: &Type, at: &Operands<'_>) {
        let strict = matches!(operator, "===" | "!==");
        if self.never_equal(lt, rt, strict) {
            let negated = operator.starts_with('!');
            let d = Diagnostic::new(
                Severity::Warning,
                code::ALWAYS_BY_TYPE,
                format!(
                    "`{}` is always {} by type: {} and {} have no value in common",
                    operator,
                    if negated { "true" } else { "false" },
                    lt,
                    rt
                ),
            )
            .expecting(lt.clone())
            .found(rt.clone());
            let span = self.span(at.node);
            self.push(d, span);
        }
    }

    fn membership(&mut self, operator: &str, needle: &Type, haystack: &Type, at: &Operands<'_>) {
        let atoms = self.atoms(haystack);
        let verdicts: Vec<Verdict> = atoms
            .iter()
            .map(|a| match a {
                Atom::Arr(_) | Atom::Dyn => Verdict::Fine,
                Atom::Obj if self.js => Verdict::Fine,
                other => Verdict::Fatal(format!(
                    "the right side of `{}` must be an array, not {}",
                    operator,
                    describe(other)
                )),
            })
            .collect();
        self.report_operand(operator, haystack, verdicts, at.right_index);
        let arrays: Vec<&Atom> = atoms.iter().filter(|a| matches!(a, Atom::Arr(_))).collect();
        if !arrays.is_empty() && arrays.len() == atoms.len() {
            let possible = arrays.iter().any(|a| match a {
                Atom::Arr(elem) => !self.never_equal(needle, elem, true),
                _ => true,
            });
            if !possible {
                let d = Diagnostic::new(
                    Severity::Warning,
                    code::ALWAYS_BY_TYPE,
                    format!(
                        "`{}` is always {} by type: {} is never in {}",
                        operator,
                        if operator == "in" { "false" } else { "true" },
                        needle,
                        haystack
                    ),
                )
                .expecting(haystack.clone())
                .found(needle.clone());
                let span = self.span(at.node);
                self.push(d, span);
            }
        }
    }

    /// Whether no value of `a` can be equal to a value of `b` (never when
    /// something is not known).
    fn never_equal(&self, a: &Type, b: &Type, strict: bool) -> bool {
        let (xs, ys) = (a.atoms(), b.atoms());
        if xs
            .iter()
            .chain(&ys)
            .any(|t| matches!(t, Type::Any | Type::Unknown))
        {
            return false;
        }
        !xs.iter()
            .any(|x| ys.iter().any(|y| self.may_equal(x, y, strict)))
    }

    fn may_equal(&self, x: &Type, y: &Type, strict: bool) -> bool {
        let values = |t: &Type| -> Option<Vec<Value>> {
            match t {
                Type::Enum(vs) => Some(vs.iter().map(EnumValue::to_value).collect()),
                _ => None,
            }
        };
        match (values(x), values(y)) {
            (Some(xs), Some(ys)) => xs.iter().any(|a| {
                ys.iter().any(|b| match (strict, self.js) {
                    (true, false) => ops::strict_eq(a, b),
                    (true, true) => ops::js_strict_eq(a, b),
                    (false, false) => ops::loose_eq(a, b),
                    (false, true) => crate::jsops::loose_eq(a, b),
                })
            }),
            (Some(xs), None) => xs
                .iter()
                .any(|v| kinds_may_equal(value_kind(v), kind_of(y), strict, self.js)),
            (None, Some(ys)) => ys
                .iter()
                .any(|v| kinds_may_equal(kind_of(x), value_kind(v), strict, self.js)),
            (None, None) => kinds_may_equal(kind_of(x), kind_of(y), strict, self.js),
        }
    }

    // ------------------------------------------------------------------
    // Functions
    // ------------------------------------------------------------------

    fn call(&mut self, name: &str, arguments: &[Node], me: usize, index: &mut usize) -> Type {
        let mut args: Vec<(usize, Type)> = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let at = *index;
            let ty = self.visit_type(argument, index);
            args.push((at, ty));
        }
        let functions = self.functions;
        let registered = functions.get(name);
        let declared = self.schema.function_signature(name);
        if registered.is_none() && declared.is_none() {
            let mut d = Diagnostic::new(
                Severity::Error,
                code::UNKNOWN_FUNCTION,
                format!("unknown function \"{}\"", name),
            );
            let names = functions
                .keys()
                .map(String::as_str)
                .chain(self.schema.function_names());
            d.suggestion = suggest(name, names);
            let span = self.head(me);
            self.push(d, span);
            return Type::Unknown;
        }
        if let Some(message) = registered.and_then(|f| f.deprecation()) {
            let d = Diagnostic::new(
                Severity::Warning,
                code::DEPRECATED_FUNCTION,
                format!("the function \"{}\" is deprecated: {}", name, message),
            );
            let span = self.head(me);
            self.push(d, span);
        }
        let Some(signature) = declared.or_else(|| registered.and_then(|f| f.signature())) else {
            return Type::Unknown;
        };
        if signature.has_parameters() {
            self.check_arguments(name, signature, &args, me);
        }
        signature.return_type().clone()
    }

    fn check_arguments(
        &mut self,
        name: &str,
        signature: &FunctionSignature,
        args: &[(usize, Type)],
        me: usize,
    ) {
        let (min, max) = (signature.min_arguments(), signature.max_arguments());
        let given = args.len();
        let too_few = given < min;
        let too_many = max.is_some_and(|m| given > m);
        if too_few || too_many {
            let expected = match max {
                Some(m) if m == min => format!("exactly {}", plural(min)),
                Some(m) if too_many => format!("at most {}", plural(m)),
                _ => format!("at least {}", plural(min)),
            };
            let d = Diagnostic::new(
                Severity::Error,
                code::ARGUMENT_COUNT,
                format!("{}() expects {}, {} given", name, expected, given),
            );
            // too many arguments: point at the first extra one
            let span = match max {
                Some(m) if too_many => self.span(args[m].0),
                _ => self.span(me),
            };
            self.push(d, span);
        }
        for (i, (at, actual)) in args.iter().enumerate() {
            let Some(parameter) = signature.parameter_for(i) else {
                continue;
            };
            let label = format!("argument #{} (${}) of {}()", i + 1, parameter.name(), name);
            let (severity, detail) = match self.fit(parameter.ty(), actual) {
                Fit::Yes => continue,
                Fit::No => (Severity::Error, String::new()),
                Fit::Maybe(severity, why) => (severity, format!(": {}", why)),
            };
            let d = Diagnostic::new(
                severity,
                code::ARGUMENT_TYPE,
                format!(
                    "{} expects {}, {} given{}",
                    label,
                    parameter.ty(),
                    actual,
                    detail
                ),
            )
            .expecting(parameter.ty().clone())
            .found(actual.clone());
            let span = self.span(*at);
            self.push(d, span);
        }
    }

    /// Whether a value of type `actual` may be passed for `expected`, with the
    /// weak coercions of PHP's built-in functions.
    fn fit(&self, expected: &Type, actual: &Type) -> Fit {
        let expected_atoms = expected.atoms();
        if expected_atoms
            .iter()
            .any(|t| matches!(t, Type::Any | Type::Unknown))
        {
            return Fit::Yes;
        }
        let mut outcomes = Vec::new();
        for given in actual.atoms() {
            let alternatives = expected_atoms
                .iter()
                .map(|e| match (e, &given) {
                    (Type::Enum(allowed), Type::Enum(values)) => enum_fit(allowed, values),
                    _ => combine(
                        self.atoms(&given)
                            .iter()
                            .map(|a| self.fit_kind(e, a))
                            .collect(),
                    ),
                })
                .collect();
            outcomes.push(best(alternatives));
        }
        combine(outcomes)
    }

    /// One kind of argument against one alternative of the parameter.
    fn fit_kind(&self, expected: &Type, a: &Atom) -> Fit {
        use Severity::{Hint, Warning};
        let null = || {
            Fit::Maybe(
                Warning,
                "null is deprecated for a parameter that is not nullable".into(),
            )
        };
        match expected {
            Type::Any | Type::Unknown => Fit::Yes,
            Type::Null => match a {
                Atom::Null | Atom::Dyn => Fit::Yes,
                _ => Fit::No,
            },
            Type::Boolean => match a {
                Atom::Arr(_) | Atom::Obj => Fit::No,
                Atom::Null => null(),
                _ => Fit::Yes,
            },
            Type::Integer => match a {
                Atom::Dyn | Atom::Int | Atom::Bool | Atom::NumStr => Fit::Yes,
                Atom::Float | Atom::Num => Fit::Maybe(
                    Hint,
                    "a fractional number is deprecated for an integer parameter".into(),
                ),
                Atom::Str => Fit::Maybe(Warning, "the string may not be numeric".into()),
                Atom::Null => null(),
                Atom::NonNumStr | Atom::Arr(_) | Atom::Obj => Fit::No,
            },
            Type::Float | Type::Number => match a {
                Atom::Dyn | Atom::Int | Atom::Float | Atom::Num | Atom::Bool | Atom::NumStr => {
                    Fit::Yes
                }
                Atom::Str => Fit::Maybe(Warning, "the string may not be numeric".into()),
                Atom::Null => null(),
                Atom::NonNumStr | Atom::Arr(_) | Atom::Obj => Fit::No,
            },
            Type::String => match a {
                Atom::Arr(_) => Fit::No,
                Atom::Null => null(),
                Atom::Obj => Fit::Maybe(Hint, "an object needs a __toString method".into()),
                _ => Fit::Yes,
            },
            Type::Array(elem) => match a {
                Atom::Dyn | Atom::Obj => Fit::Yes,
                Atom::Arr(actual_elem) => match self.fit(elem, actual_elem) {
                    Fit::No => Fit::Maybe(Warning, "the elements do not fit".into()),
                    other => other,
                },
                _ => Fit::No,
            },
            Type::Object(_) => match a {
                Atom::Dyn | Atom::Obj | Atom::Arr(_) => Fit::Yes,
                _ => Fit::No,
            },
            Type::Enum(_) => match a {
                Atom::Dyn => Fit::Yes,
                Atom::Null | Atom::Arr(_) | Atom::Obj => Fit::No,
                _ => Fit::Maybe(
                    Warning,
                    "the value may not be one of the allowed ones".into(),
                ),
            },
            Type::Optional(_) | Type::Union(_) => Fit::Yes,
        }
    }

    // ------------------------------------------------------------------
    // Accesses
    // ------------------------------------------------------------------

    fn array(&mut self, array: &ArrayNode, index: &mut usize) -> Type {
        let mut values = Vec::new();
        for (key, value) in array.pairs() {
            self.visit_type(key, index);
            values.push(self.visit_type(value, index));
        }
        Type::array(Type::union(values))
    }

    fn get_attr(&mut self, g: &GetAttrNode, me: usize, index: &mut usize) -> Inferred {
        let base_index = *index;
        let base = self.visit(&g.node, index);
        let attribute_index = *index;
        let null_safe = match g.kind {
            GetAttrType::Array => g.is_null_safe,
            _ => matches!(&g.attribute, Node::Constant(c) if c.is_null_safe),
        };
        let key = match (&g.kind, &g.attribute) {
            (GetAttrType::Array, Node::Constant(c)) if !c.is_identifier => {
                *index += 1;
                match &c.value {
                    Value::String(s) => Key::Name(s.clone()),
                    Value::Int(i) => Key::Index(*i),
                    _ => Key::Dynamic,
                }
            }
            (GetAttrType::Array, other) => {
                self.visit_type(other, index);
                Key::Dynamic
            }
            (_, Node::Constant(c)) => {
                *index += 1;
                match &c.value {
                    Value::String(s) => Key::Name(s.clone()),
                    _ => Key::Dynamic,
                }
            }
            (_, other) => {
                *index += other.node_count();
                Key::Dynamic
            }
        };
        for argument in &g.arguments {
            self.visit_type(argument, index);
        }

        let method = g.kind == GetAttrType::Method;
        // under `??` an access that cannot be made is `null`, not an error
        let coalesced = !method && g.is_null_coalesce;
        let tolerant = null_safe || coalesced;
        let atoms = base.ty.atoms();
        let nullable = atoms.contains(&Type::Null);
        let non_null: Vec<&Type> = atoms.iter().filter(|t| **t != Type::Null).collect();

        if nullable && !tolerant {
            let always = non_null.is_empty() && !base.short;
            let what = match &key {
                Key::Name(n) if method => format!("call \"{}()\"", n),
                Key::Name(n) if g.kind == GetAttrType::Property => format!("read \"{}\"", n),
                _ => "read an item".to_owned(),
            };
            let d = Diagnostic::new(
                if always {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                code::POSSIBLY_NULL,
                match path_of(&g.node) {
                    Some(p) if always => format!("cannot {} of \"{}\": it is always null", what, p),
                    Some(p) => format!("cannot {} of \"{}\" when it is null", what, p),
                    None if always => format!("cannot {}: the value is always null", what),
                    None => format!("cannot {} when the value is null", what),
                },
            )
            .found(base.ty.clone());
            let span = self.span(base_index);
            self.push(d, span);
        }

        let mut results: Vec<Type> = Vec::new();
        let mut invalid: Vec<String> = Vec::new();
        for atom in &non_null {
            match self.resolve(atom, g, &key, attribute_index) {
                Ok(ty) => results.push(ty),
                Err(why) => invalid.push(why),
            }
        }
        let failed = !invalid.is_empty() && results.is_empty();
        if !invalid.is_empty() && !coalesced {
            let d = Diagnostic::new(
                if failed {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                code::INVALID_ACCESS,
                if failed {
                    invalid[0].clone()
                } else {
                    format!("{} for some of the possible types", invalid[0])
                },
            )
            .found(base.ty.clone());
            let span = self.span(me);
            self.push(d, span);
        }
        let mut ty = if non_null.is_empty() {
            if tolerant {
                Type::Null
            } else {
                Type::Unknown
            }
        } else if failed {
            Type::Unknown
        } else {
            Type::union(results)
        };
        if !method && g.is_null_coalesce && !ty.is_dynamic() {
            ty = Type::union([ty, Type::Null]);
        }
        Inferred {
            ty,
            short: base.short || (null_safe && nullable),
        }
    }

    /// The type found by reading `key` on one alternative of the base.
    /// `Err` says why it cannot be read.
    fn resolve(
        &mut self,
        base: &Type,
        g: &GetAttrNode,
        key: &Key,
        attribute_index: usize,
    ) -> std::result::Result<Type, String> {
        let method = g.kind == GetAttrType::Method;
        let indexing = g.kind == GetAttrType::Array;
        let what = |ty: &Type| match (&g.kind, key) {
            (GetAttrType::Property, Key::Name(n)) => {
                format!("cannot read the property \"{}\" of {}", n, article(ty))
            }
            (GetAttrType::Method, Key::Name(n)) => {
                format!("cannot call the method \"{}()\" on {}", n, article(ty))
            }
            _ => format!("cannot read an item of {}", article(ty)),
        };
        match base {
            Type::Any | Type::Unknown => Ok(Type::Unknown),
            Type::Object(object) => {
                if method {
                    return Ok(Type::Unknown);
                }
                let name = match key {
                    Key::Name(n) => n.clone(),
                    Key::Index(i) => i.to_string(),
                    Key::Dynamic => {
                        return Ok(match object.additional_policy() {
                            Some(Additional::Typed(t)) => (**t).clone(),
                            _ => Type::Unknown,
                        })
                    }
                };
                if let Some(ty) = object.property(&name) {
                    return Ok(ty.clone());
                }
                match object.additional_policy() {
                    Some(Additional::Allow) => Ok(Type::Unknown),
                    Some(Additional::Typed(t)) => Ok((**t).clone()),
                    Some(Additional::Deny) => {
                        Ok(self.unknown_property(&name, object, g, attribute_index))
                    }
                    None if self.schema.is_closed() => {
                        Ok(self.unknown_property(&name, object, g, attribute_index))
                    }
                    None => Ok(Type::Unknown),
                }
            }
            Type::Array(elem) => {
                if method {
                    return Err(what(base));
                }
                if indexing {
                    return Ok((**elem).clone());
                }
                if self.js {
                    return Ok(match key {
                        Key::Name(n) if n == "length" => Type::Integer,
                        _ => Type::Unknown,
                    });
                }
                Err(format!(
                    "{}: use an index, `[\"name\"]`, instead",
                    what(base)
                ))
            }
            _ => Err(what(base)),
        }
    }

    /// Reports an undeclared property (`EL002`); its type is not known.
    fn unknown_property(
        &mut self,
        name: &str,
        object: &crate::schema::Object,
        g: &GetAttrNode,
        attribute_index: usize,
    ) -> Type {
        let of = match path_of(&g.node) {
            Some(p) => format!("\"{}\"", p),
            None => format!("the object {}", object),
        };
        let mut d = Diagnostic::new(
            Severity::Error,
            code::UNKNOWN_PROPERTY,
            format!("unknown property \"{}\" of {}", name, of),
        );
        d.suggestion = suggest(name, object.properties().map(|(n, _)| n));
        let span = self.span(attribute_index);
        self.push(d, span);
        Type::Unknown
    }
}

/// How a property or an item is addressed.
#[derive(Debug)]
enum Key {
    Name(String),
    Index(i64),
    Dynamic,
}

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

/// A literal enumeration against another one.
fn enum_fit(allowed: &[EnumValue], given: &[EnumValue]) -> Fit {
    let inside = given.iter().filter(|v| allowed.contains(v)).count();
    if inside == given.len() {
        Fit::Yes
    } else if inside == 0 {
        Fit::No
    } else {
        Fit::Maybe(
            Severity::Warning,
            "some of the values are not allowed".into(),
        )
    }
}

/// The outcome for a value that may be any of several alternatives: it fits
/// when all of them do, fails when none does.
fn combine(outcomes: Vec<Fit>) -> Fit {
    let total = outcomes.len();
    let mut failures = 0;
    let mut worst: Option<(Severity, String)> = None;
    for outcome in outcomes {
        match outcome {
            Fit::Yes => {}
            Fit::No => failures += 1,
            Fit::Maybe(severity, why) => {
                if worst.as_ref().is_none_or(|(s, _)| severity > *s) {
                    worst = Some((severity, why));
                }
            }
        }
    }
    if total > 0 && failures == total {
        Fit::No
    } else if failures > 0 {
        Fit::Maybe(
            Severity::Warning,
            "some of the possible types do not fit".into(),
        )
    } else if let Some((severity, why)) = worst {
        Fit::Maybe(severity, why)
    } else {
        Fit::Yes
    }
}

/// The outcome for a value that must fit one of several alternatives.
fn best(alternatives: Vec<Fit>) -> Fit {
    let mut gentlest: Option<(Severity, String)> = None;
    for alternative in alternatives {
        match alternative {
            Fit::Yes => return Fit::Yes,
            Fit::No => {}
            Fit::Maybe(severity, why) => {
                if gentlest.as_ref().is_none_or(|(s, _)| severity < *s) {
                    gentlest = Some((severity, why));
                }
            }
        }
    }
    match gentlest {
        Some((severity, why)) => Fit::Maybe(severity, why),
        None => Fit::No,
    }
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 argument".to_owned()
    } else {
        format!("{} arguments", n)
    }
}

fn article(ty: &Type) -> String {
    match ty {
        Type::Array(_) => "an array".to_owned(),
        Type::Integer | Type::Float | Type::Number | Type::Boolean | Type::String => {
            format!("a {} value", ty)
        }
        other => format!("a value of type {}", other),
    }
}

fn describe(atom: &Atom) -> &'static str {
    match atom {
        Atom::Dyn => "a value",
        Atom::Null => "null",
        Atom::Bool => "a boolean",
        Atom::Int => "an integer",
        Atom::Float => "a float",
        Atom::Num => "a number",
        Atom::Str | Atom::NumStr | Atom::NonNumStr => "a string",
        Atom::Arr(_) => "an array",
        Atom::Obj => "an object",
    }
}

fn literal_type(constant: &ConstantNode) -> Type {
    match &constant.value {
        Value::Null => Type::Null,
        Value::Bool(_) => Type::Boolean,
        Value::Int(i) => Type::Enum(vec![EnumValue::Int(*i)]),
        Value::Float(_) => Type::Float,
        Value::String(s) => Type::Enum(vec![EnumValue::String(s.clone())]),
        _ => Type::Unknown,
    }
}

fn is_zero_literal(node: &Node) -> bool {
    matches!(node, Node::Constant(c) if matches!(c.value, Value::Int(0))
        || matches!(c.value, Value::Float(f) if f == 0.0))
}

/// The dotted path of a chain of property and constant item accesses rooted at
/// a variable.
fn path_of(node: &Node) -> Option<String> {
    match node {
        Node::Name(name) | Node::NullCoalescedName(name) => Some(name.clone()),
        Node::GetAttr(g) => {
            let base = path_of(&g.node)?;
            let name = match (&g.kind, &g.attribute) {
                (GetAttrType::Method, _) => return None,
                (GetAttrType::Property, Node::Constant(c)) => match &c.value {
                    Value::String(s) => s.clone(),
                    _ => return None,
                },
                (GetAttrType::Array, Node::Constant(c)) => match &c.value {
                    Value::String(s) => s.clone(),
                    Value::Int(i) => i.to_string(),
                    _ => return None,
                },
                _ => return None,
            };
            Some(format!("{}.{}", base, name))
        }
        _ => None,
    }
}

/// `a.b.c` and the paths that must not be null for it not to be: `a.b`, `a`.
fn with_prefixes(path: String) -> Vec<String> {
    let mut paths = vec![path.clone()];
    let mut current = path.as_str();
    while let Some((head, _)) = current.rsplit_once('.') {
        paths.push(head.to_owned());
        current = head;
    }
    paths
}

/// The paths known not to be null when `node` evaluates to `truthy` (the
/// condition holds, or does not).
fn guards(node: &Node, truthy: bool, js: bool) -> Vec<String> {
    let is_null =
        |n: &Node| matches!(n, Node::Constant(c) if c.value == Value::Null && !c.is_identifier);
    match node {
        Node::Name(_) | Node::GetAttr(_) => {
            if truthy {
                path_of(node).map(with_prefixes).unwrap_or_default()
            } else {
                Vec::new()
            }
        }
        Node::Unary { operator, node } if operator == "not" || operator == "!" => {
            guards(node, !truthy, js)
        }
        Node::Binary {
            operator,
            left,
            right,
        } => match operator.as_str() {
            "and" | "&&" if truthy => {
                let mut paths = guards(left, true, js);
                paths.extend(guards(right, true, js));
                paths
            }
            "or" | "||" if !truthy => {
                let mut paths = guards(left, false, js);
                paths.extend(guards(right, false, js));
                paths
            }
            "!=" | "!==" | "==" | "===" => {
                // `x != null` holds, or `x == null` does not
                let holds = operator.starts_with('!') == truthy;
                if !holds {
                    return Vec::new();
                }
                let other = match (is_null(left), is_null(right)) {
                    (false, true) => left,
                    (true, false) => right,
                    _ => return Vec::new(),
                };
                path_of(other).map(with_prefixes).unwrap_or_default()
            }
            _ => Vec::new(),
        },
        Node::Function { name, arguments } if js && name == "isset" && truthy => arguments
            .iter()
            .filter_map(path_of)
            .flat_map(with_prefixes)
            .collect(),
        _ => Vec::new(),
    }
}

/// The closest of `candidates` to `subject`, when it is close enough to be a typo.
fn suggest<'a>(subject: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let lowered = subject.to_lowercase();
    let mut best: Option<(&str, usize)> = None;
    for candidate in candidates {
        if candidate == subject {
            continue;
        }
        let distance = levenshtein(&lowered, &candidate.to_lowercase());
        if best.is_none_or(|(_, d)| distance < d) {
            best = Some((candidate, distance));
        }
    }
    best.filter(|(_, d)| *d < 3 && d * 2 <= subject.chars().count())
        .map(|(c, _)| c.to_owned())
}

/// What an operand can be, for equality.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Null,
    Bool,
    Num,
    Str,
    Arr,
    Obj,
}

fn kind_of(ty: &Type) -> Kind {
    match ty {
        Type::Null => Kind::Null,
        Type::Boolean => Kind::Bool,
        Type::Integer | Type::Float | Type::Number => Kind::Num,
        Type::String => Kind::Str,
        Type::Array(_) => Kind::Arr,
        _ => Kind::Obj,
    }
}

fn value_kind(value: &Value) -> Kind {
    match value {
        Value::Bool(_) => Kind::Bool,
        Value::Int(_) => Kind::Num,
        _ => Kind::Str,
    }
}

fn kinds_may_equal(a: Kind, b: Kind, strict: bool, js: bool) -> bool {
    // a shape is an object or an array
    let container = |k: Kind| matches!(k, Kind::Obj | Kind::Arr);
    if strict {
        if a == Kind::Obj || b == Kind::Obj {
            return container(a) && container(b);
        }
        return a == b;
    }
    if a == Kind::Obj || b == Kind::Obj || js {
        return true;
    }
    // PHP: an array is never loosely equal to a number or a string
    !matches!(
        (a, b),
        (Kind::Arr, Kind::Num | Kind::Str) | (Kind::Num | Kind::Str, Kind::Arr)
    )
}
