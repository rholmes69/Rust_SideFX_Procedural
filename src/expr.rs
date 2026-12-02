//! Parameter expressions: a small math language evaluated at cook time.
//!
//! `2 * sin($F * 0.1) + ch("../box1/size.y")`, comparisons and `c ? a : b`,
//! functions (sin, cos, sqrt, abs, min, max, clamp, lerp, fit, rand, noise, ...),
//! variables `$F` (frame), `$T` (seconds), `$PI`, and in per-point contexts
//! `$PT`, `$NPT`, `$TX/$TY/$TZ` and `@attr` / `@attr.y`.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f32),
    Str(String),
    Var(String),
    /// `@name` or `@name.x` (component 0-2)
    Attr(String, Option<usize>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f32),
    Str(String),
    Ident(String),
    Var(String),
    Attr(String, Option<usize>),
    Sym(&'static str),
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tok::Num(n) => write!(f, "{n}"),
            Tok::Str(s) => write!(f, "\"{s}\""),
            Tok::Ident(s) => write!(f, "{s}"),
            Tok::Var(s) => write!(f, "${s}"),
            Tok::Attr(s, _) => write!(f, "@{s}"),
            Tok::Sym(s) => write!(f, "{s}"),
        }
    }
}

fn component(c: char) -> Option<usize> {
    match c {
        'x' | 'r' | '0' => Some(0),
        'y' | 'g' | '1' => Some(1),
        'z' | 'b' | '2' => Some(2),
        _ => None,
    }
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    let ident = |c: &[char], mut i: usize| -> (String, usize) {
        let st = i;
        while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
            i += 1;
        }
        (c[st..i].iter().collect(), i)
    };
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && (c[i] == 'e' || c[i] == 'E') && c.get(i + 1).is_some_and(|d| d.is_ascii_digit() || *d == '-' || *d == '+') {
                i += 2;
                while i < c.len() && c[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let t: String = c[st..i].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("bad number '{t}'"))?));
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let (name, j) = ident(&c, i);
            i = j;
            out.push(Tok::Ident(name));
        } else if ch == '$' || ch == '@' {
            let (name, j) = ident(&c, i + 1);
            if name.is_empty() {
                return Err(format!("'{ch}' must be followed by a name"));
            }
            i = j;
            if ch == '$' {
                out.push(Tok::Var(name.to_ascii_uppercase()));
            } else {
                let mut comp = None;
                if c.get(i) == Some(&'.') {
                    comp = c.get(i + 1).and_then(|d| component(*d));
                    if comp.is_none() {
                        return Err(format!("@{name}. must be followed by x, y or z"));
                    }
                    i += 2;
                }
                out.push(Tok::Attr(name, comp));
            }
        } else if ch == '"' || ch == '\'' {
            let st = i + 1;
            let mut j = st;
            while j < c.len() && c[j] != ch {
                j += 1;
            }
            if j >= c.len() {
                return Err("unterminated string".into());
            }
            out.push(Tok::Str(c[st..j].iter().collect()));
            i = j + 1;
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let sym2 = ["<=", ">=", "==", "!=", "&&", "||", "**"].into_iter().find(|s| *s == two);
            if let Some(s) = sym2 {
                out.push(Tok::Sym(if s == "**" { "^" } else { s }));
                i += 2;
            } else {
                let s = match ch {
                    '+' => "+",
                    '-' => "-",
                    '*' => "*",
                    '/' => "/",
                    '%' => "%",
                    '^' => "^",
                    '(' => "(",
                    ')' => ")",
                    ',' => ",",
                    '<' => "<",
                    '>' => ">",
                    '!' => "!",
                    '?' => "?",
                    ':' => ":",
                    other => return Err(format!("unexpected character '{other}'")),
                };
                out.push(Tok::Sym(s));
                i += 1;
            }
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek_sym(&self, s: &str) -> bool {
        matches!(self.t.get(self.i), Some(Tok::Sym(x)) if *x == s)
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.peek_sym(s) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(match self.t.get(self.i) {
                Some(t) => format!("expected '{s}' but found '{t}'"),
                None => format!("expected '{s}' at the end"),
            })
        }
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let c = self.binary(0)?;
        if self.eat("?") {
            let a = self.ternary()?;
            self.expect(":")?;
            let b = self.ternary()?;
            return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[(&str, Op)]; 5] = [
            &[("||", Op::Or)],
            &[("&&", Op::And)],
            &[("<=", Op::Le), (">=", Op::Ge), ("==", Op::Eq), ("!=", Op::Ne), ("<", Op::Lt), (">", Op::Gt)],
            &[("+", Op::Add), ("-", Op::Sub)],
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        'outer: loop {
            for (s, op) in LEVELS[level] {
                if self.eat(s) {
                    let right = self.binary(level + 1)?;
                    left = Expr::Bin(*op, Box::new(left), Box::new(right));
                    continue 'outer;
                }
            }
            return Ok(left);
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("+") {
            return self.unary();
        }
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.power()
    }

    fn power(&mut self) -> Result<Expr, String> {
        let base = self.primary()?;
        if self.eat("^") {
            let exp = self.unary()?; // right associative, binds tighter than unary minus on the left
            return Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let Some(t) = self.t.get(self.i).cloned() else { return Err("the expression ends too early".into()) };
        self.i += 1;
        match t {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Var(v) => Ok(Expr::Var(v)),
            Tok::Attr(a, c) => Ok(Expr::Attr(a, c)),
            Tok::Ident(name) => {
                let lname = name.to_ascii_lowercase();
                if self.eat("(") {
                    let mut args = vec![];
                    if !self.eat(")") {
                        loop {
                            args.push(self.ternary()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    return Ok(Expr::Call(lname, args));
                }
                match lname.as_str() {
                    "pi" => Ok(Expr::Num(std::f32::consts::PI)),
                    "true" => Ok(Expr::Num(1.0)),
                    "false" => Ok(Expr::Num(0.0)),
                    _ => Err(format!("unknown name '{name}' (variables start with $, attributes with @)")),
                }
            }
            Tok::Sym("(") => {
                let e = self.ternary()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Sym(s) => Err(format!("unexpected '{s}'")),
        }
    }
}

pub fn parse(s: &str) -> Result<Expr, String> {
    let t = tokenize(s)?;
    if t.is_empty() {
        return Err("empty expression".into());
    }
    let mut p = Parser { t, i: 0 };
    let e = p.ternary()?;
    if p.i < p.t.len() {
        return Err(format!("unexpected '{}'", p.t[p.i]));
    }
    Ok(e)
}

/// What an expression can read from its surroundings.
pub trait Ctx {
    fn var(&self, name: &str) -> Option<f32>;
    fn attr(&self, _name: &str, _comp: Option<usize>) -> Option<f32> {
        None
    }
    fn ch(&self, _path: &str) -> Result<f32, String> {
        Err("ch() is not available here".into())
    }
}

/// Deterministic hash of a number to [0, 1).
pub fn rand01(x: f32) -> f32 {
    let mut h = x.to_bits().wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn truth(v: f32) -> bool {
    v != 0.0
}

pub fn eval(e: &Expr, ctx: &dyn Ctx) -> Result<f32, String> {
    Ok(match e {
        Expr::Num(n) => *n,
        Expr::Str(s) => return Err(format!("\"{s}\" is text, not a number")),
        Expr::Var(v) => match v.as_str() {
            "PI" => std::f32::consts::PI,
            "E" => std::f32::consts::E,
            _ => ctx.var(v).ok_or_else(|| format!("${v} is not available here"))?,
        },
        Expr::Attr(a, c) => ctx.attr(a, *c).ok_or_else(|| format!("no point attribute @{a} here"))?,
        Expr::Neg(a) => -eval(a, ctx)?,
        Expr::Not(a) => (!truth(eval(a, ctx)?)) as u8 as f32,
        Expr::Cond(c, a, b) => {
            if truth(eval(c, ctx)?) {
                eval(a, ctx)?
            } else {
                eval(b, ctx)?
            }
        }
        Expr::Bin(op, a, b) => {
            let x = eval(a, ctx)?;
            // short-circuit logic
            match op {
                Op::And if !truth(x) => return Ok(0.0),
                Op::Or if truth(x) => return Ok(1.0),
                _ => {}
            }
            let y = eval(b, ctx)?;
            let bool_ = |v: bool| v as u8 as f32;
            match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div => {
                    if y == 0.0 {
                        return Err("division by zero".into());
                    }
                    x / y
                }
                Op::Mod => {
                    if y == 0.0 {
                        return Err("modulo by zero".into());
                    }
                    x.rem_euclid(y)
                }
                Op::Pow => x.powf(y),
                Op::Lt => bool_(x < y),
                Op::Gt => bool_(x > y),
                Op::Le => bool_(x <= y),
                Op::Ge => bool_(x >= y),
                Op::Eq => bool_((x - y).abs() < 1e-6),
                Op::Ne => bool_((x - y).abs() >= 1e-6),
                Op::And | Op::Or => bool_(truth(y)),
            }
        }
        Expr::Call(name, args) => {
            if name == "ch" {
                let [Expr::Str(path)] = args.as_slice() else { return Err("ch() takes one quoted path, like ch(\"../box1/size.y\")".into()) };
                return ctx.ch(path);
            }
            let v: Vec<f32> = args.iter().map(|a| eval(a, ctx)).collect::<Result<_, _>>()?;
            let need = |n: usize| -> Result<(), String> {
                if v.len() == n {
                    Ok(())
                } else {
                    Err(format!("{name}() takes {n} argument{}", if n == 1 { "" } else { "s" }))
                }
            };
            match name.as_str() {
                "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "abs" | "floor" | "ceil" | "round" | "exp" | "log" | "deg" | "rad" | "sign" | "frac" => {
                    need(1)?;
                    let x = v[0];
                    match name.as_str() {
                        "sin" => x.sin(),
                        "cos" => x.cos(),
                        "tan" => x.tan(),
                        "asin" => x.clamp(-1.0, 1.0).asin(),
                        "acos" => x.clamp(-1.0, 1.0).acos(),
                        "atan" => x.atan(),
                        "sqrt" => {
                            if x < 0.0 {
                                return Err("sqrt of a negative number".into());
                            }
                            x.sqrt()
                        }
                        "abs" => x.abs(),
                        "floor" => x.floor(),
                        "ceil" => x.ceil(),
                        "round" => x.round(),
                        "exp" => x.exp(),
                        "log" => {
                            if x <= 0.0 {
                                return Err("log of a number <= 0".into());
                            }
                            x.ln()
                        }
                        "deg" => x.to_degrees(),
                        "rad" => x.to_radians(),
                        "sign" => x.signum(),
                        _ => x.fract(),
                    }
                }
                "atan2" => {
                    need(2)?;
                    v[0].atan2(v[1])
                }
                "pow" => {
                    need(2)?;
                    v[0].powf(v[1])
                }
                "min" | "max" => {
                    if v.is_empty() {
                        return Err(format!("{name}() needs at least one argument"));
                    }
                    v.iter().copied().fold(if name == "min" { f32::MAX } else { f32::MIN }, |a, b| if name == "min" { a.min(b) } else { a.max(b) })
                }
                "clamp" => {
                    need(3)?;
                    v[0].clamp(v[1].min(v[2]), v[1].max(v[2]))
                }
                "lerp" | "mix" => {
                    need(3)?;
                    v[0] + (v[1] - v[0]) * v[2]
                }
                "fit" => {
                    need(5)?;
                    let t = if v[2] == v[1] { 0.0 } else { ((v[0] - v[1]) / (v[2] - v[1])).clamp(0.0, 1.0) };
                    v[3] + (v[4] - v[3]) * t
                }
                "smooth" | "smoothstep" => {
                    need(3)?;
                    let t = if v[1] == v[0] { 0.0 } else { ((v[2] - v[0]) / (v[1] - v[0])).clamp(0.0, 1.0) };
                    t * t * (3.0 - 2.0 * t)
                }
                "rand" => {
                    need(1)?;
                    rand01(v[0])
                }
                "noise" => {
                    if v.is_empty() || v.len() > 3 {
                        return Err("noise() takes 1 to 3 arguments".into());
                    }
                    let p = glam::Vec3::new(v[0], *v.get(1).unwrap_or(&0.0), *v.get(2).unwrap_or(&0.0));
                    crate::ops::value_noise(p, 0)
                }
                "vector" | "set" | "normalize" | "length" | "dot" | "cross" | "distance" => {
                    return Err(format!("unknown function {name}(): expressions work on one number, not vectors; use $TX $TY $TZ and one PointExpression per component (P.x, P.y, P.z)"))
                }
                other => return Err(format!("unknown function {other}()")),
            }
        }
    })
}

/// Parses and evaluates in one go.
pub fn eval_str(s: &str, ctx: &dyn Ctx) -> Result<f32, String> {
    let e = parse(s)?;
    let v = eval(&e, ctx)?;
    if !v.is_finite() {
        return Err(format!("'{s}' is not a finite number"));
    }
    Ok(v)
}

/// Does the expression read time ($F / $T)? Then it must re-cook as the frame changes.
pub fn uses_time(s: &str) -> bool {
    tokenize(s).map(|t| t.iter().any(|t| matches!(t, Tok::Var(v) if v == "F" || v == "T"))).unwrap_or(false)
}

/// Simple variable map for tests.
#[cfg(test)]
pub struct Vars<'a>(pub &'a [(&'a str, f32)]);

#[cfg(test)]
impl Ctx for Vars<'_> {
    fn var(&self, name: &str) -> Option<f32> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> f32 {
        eval_str(s, &Vars(&[("F", 10.0), ("T", 0.5)])).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(ev("1 + 2 * 3"), 7.0);
        assert_eq!(ev("(1 + 2) * 3"), 9.0);
        assert_eq!(ev("2 ^ 3 ^ 2"), 512.0, "power is right associative");
        assert_eq!(ev("-2 ^ 2"), -4.0, "unary minus applies after power");
        assert_eq!(ev("7 % 3"), 1.0);
        assert_eq!(ev("-7 % 3"), 2.0, "modulo is always positive");
        assert_eq!(ev(".5 + 1e1"), 10.5);
        assert_eq!(ev("$F / 2"), 5.0);
        assert_eq!(ev("$PI"), std::f32::consts::PI);
    }

    #[test]
    fn logic_comparisons_and_ternary() {
        assert_eq!(ev("$F > 5 ? 100 : 200"), 100.0);
        assert_eq!(ev("1 < 2 && 2 < 1"), 0.0);
        assert_eq!(ev("1 < 2 || 1 / 0"), 1.0, "short-circuits");
        assert_eq!(ev("!(3 == 3)"), 0.0);
        assert_eq!(ev("0.1 + 0.2 == 0.3"), 1.0, "equality is tolerant");
    }

    #[test]
    fn functions() {
        assert!((ev("sin(pi / 2)") - 1.0).abs() < 1e-6);
        assert_eq!(ev("max(1, 5, 3)"), 5.0);
        assert_eq!(ev("clamp(12, 0, 10)"), 10.0);
        assert_eq!(ev("fit($F, 0, 20, 0, 1)"), 0.5);
        assert_eq!(ev("lerp(2, 4, 0.5)"), 3.0);
        assert_eq!(ev("deg(rad(90))"), 90.0);
        let r = ev("rand(3)");
        assert!((0.0..1.0).contains(&r) && r == ev("rand(3)") && r != ev("rand(4)"));
        assert!((-1.0..=1.0).contains(&ev("noise($F * 0.37, 1)")));
    }

    #[test]
    fn helpful_errors() {
        let bad = |s: &str| eval_str(s, &Vars(&[])).unwrap_err();
        assert!(bad("1 +").contains("ends too early"));
        assert!(bad("(1 + 2").contains("expected ')'"));
        assert!(bad("foo + 1").contains("unknown name 'foo'"));
        assert!(bad("$F").contains("$F is not available"));
        assert!(bad("bogus(1)").contains("unknown function"));
        assert!(bad("sqrt(1, 2)").contains("takes 1 argument"));
        assert!(bad("1 / 0").contains("division by zero"));
        assert!(bad("@pscale").contains("@pscale"));
        assert!(bad("1 # 2").contains("unexpected character"));
        assert!(bad("ch(1)").contains("quoted path"));
    }

    #[test]
    fn attributes_and_time_detection() {
        assert_eq!(parse("@N.y * 2").unwrap(), Expr::Bin(Op::Mul, Box::new(Expr::Attr("N".into(), Some(1))), Box::new(Expr::Num(2.0))));
        assert!(uses_time("sin($F)"));
        assert!(uses_time("$T*2"));
        assert!(!uses_time("$TX + $TY"));
        assert!(!uses_time("ch(\"../box1/size.y\")"));
    }
}
