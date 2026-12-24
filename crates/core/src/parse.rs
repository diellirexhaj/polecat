//! Reads transfer functions the way people write them.
//!
//! All of these give the same system: `10/(s^2+2s)`, `10 / (s (s+2))`, `tf([10],[1 2 0])` as in MATLAB
//! or Python, and `zpk([],[0 -2],10)`. A dead time is written `exp(-0.1s)` or `e^(-0.1s)`.

use crate::poly;
use crate::tf::Tf;
use num_complex::Complex64 as C64;

pub fn parse(text: &str) -> Result<Tf, String> {
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err("Type a transfer function, for example 10/(s^2+2s).".into());
    }
    let mut p = Parser { tokens, at: 0, depth: 0 };
    let value = p.sum()?;
    if let Some(t) = p.peek() {
        return Err(format!("Did not expect {} here.", t.name()));
    }
    let tf = value.into_tf()?;
    if poly::is_zero(&tf.den) {
        return Err("This divides by zero.".into());
    }
    if !tf.is_valid() {
        return Err("The numbers are too large or too small to calculate with.".into());
    }
    Ok(tf)
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Sign(char),
    /// Inside square brackets a gap separates two numbers, so `[1 -2]` has two entries and `[1 - 2]` one.
    Gap,
}

impl Token {
    fn name(&self) -> String {
        match self {
            Token::Number(x) => format!("the number {x}"),
            Token::Name(n) => format!("\"{n}\""),
            Token::Sign(c) => format!("\"{c}\""),
            Token::Gap => "a space".into(),
        }
    }
}

/// Raised digits, as the app itself writes powers.
pub(crate) const RAISED: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut brackets = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() || ch == ';' {
            let mut j = i;
            while j < c.len() && (c[j].is_whitespace() || c[j] == ';') {
                j += 1;
            }
            let after = c.get(j).copied().unwrap_or(' ');
            let after_that = c.get(j + 1).copied().unwrap_or(' ');
            let value_before = matches!(out.last(), Some(Token::Number(_) | Token::Name(_) | Token::Sign(')')));
            let value_after = after.is_ascii_alphanumeric()
                || after == '.'
                || after == '('
                || (matches!(after, '-' | '+') && !after_that.is_whitespace());
            if brackets > 0 && value_before && value_after {
                out.push(Token::Gap);
            }
            i = j;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && matches!(c[i], 'e' | 'E') {
                let mut j = i + 1;
                if j < c.len() && matches!(c[j], '+' | '-') {
                    j += 1;
                }
                if j < c.len() && c[j].is_ascii_digit() {
                    while j < c.len() && c[j].is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let s: String = c[start..i].iter().collect();
            out.push(Token::Number(s.parse().map_err(|_| format!("\"{s}\" is not a number."))?));
            continue;
        }
        if ch.is_alphabetic() {
            let start = i;
            while i < c.len() && c[i].is_alphabetic() {
                i += 1;
            }
            out.push(Token::Name(c[start..i].iter().collect::<String>().to_lowercase()));
            continue;
        }
        i += 1;
        let sign = match ch {
            '+' | '-' | '/' | '^' | '(' | ')' | ',' => ch,
            '[' => {
                brackets += 1;
                ch
            }
            ']' => {
                brackets -= 1;
                ch
            }
            '*' if c.get(i) == Some(&'*') => {
                i += 1;
                '^'
            }
            '*' | '·' | '×' => '*',
            '−' | '–' => '-',
            _ if RAISED.contains(&ch) => {
                i -= 1;
                let mut n = 0.0;
                while let Some(d) = c.get(i).and_then(|c| RAISED.iter().position(|r| r == c)) {
                    n = n * 10.0 + d as f64;
                    i += 1;
                }
                out.push(Token::Sign('^'));
                out.push(Token::Number(n));
                continue;
            }
            '=' => return Err("Leave out the equals sign and type only the right side.".into()),
            _ => return Err(format!("\"{ch}\" is not understood here.")),
        };
        out.push(Token::Sign(sign));
    }
    Ok(out)
}

#[derive(Clone, Debug)]
enum Value {
    Tf(Tf),
    /// The letter e, waiting for its power.
    Euler,
}

impl Value {
    fn into_tf(self) -> Result<Tf, String> {
        match self {
            Value::Tf(t) => Ok(t),
            Value::Euler => Ok(Tf::gain(std::f64::consts::E)),
        }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn sign(&mut self, c: char) -> bool {
        if self.peek() == Some(&Token::Sign(c)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.sign(c) {
            return Ok(());
        }
        match self.peek() {
            Some(t) => Err(format!("Expected \"{c}\" before {}.", t.name())),
            None => Err(format!("A \"{c}\" is missing at the end.")),
        }
    }

    fn sum(&mut self) -> Result<Value, String> {
        let negative = self.sign('-');
        if !negative {
            self.sign('+');
        }
        let mut acc = self.product()?;
        if negative {
            acc = Value::Tf(acc.into_tf()?.scaled(-1.0));
        }
        loop {
            let k = if self.sign('+') {
                1.0
            } else if self.sign('-') {
                -1.0
            } else {
                return Ok(acc);
            };
            let right = self.product()?.into_tf()?.scaled(k);
            let sum = acc.into_tf()?.parallel(&right);
            acc = Value::Tf(sum.ok_or("Adding two parts with different dead times is not possible in one transfer function.")?);
        }
    }

    fn product(&mut self) -> Result<Value, String> {
        let mut acc = self.power()?;
        loop {
            if self.sign('*') {
                acc = Value::Tf(acc.into_tf()?.series(&self.power()?.into_tf()?));
            } else if self.sign('/') {
                let right = self.power()?.into_tf()?;
                acc = Value::Tf(divide(&acc.into_tf()?, &right)?);
            } else if matches!(self.peek(), Some(Token::Number(_) | Token::Name(_) | Token::Sign('('))) {
                // "2s" and "(s+1)(s+2)": a multiplication without a sign.
                acc = Value::Tf(acc.into_tf()?.series(&self.power()?.into_tf()?));
            } else {
                return Ok(acc);
            }
        }
    }

    fn power(&mut self) -> Result<Value, String> {
        let base = self.atom()?;
        if !self.sign('^') {
            return Ok(base);
        }
        let negative = self.sign('-');
        let exponent = self.atom()?.into_tf()?;
        let exponent = if negative { exponent.scaled(-1.0) } else { exponent };
        if let Value::Euler = base {
            return exponential(&exponent).map(Value::Tf);
        }
        let base = base.into_tf()?;
        if exponent.num.len() != 1 || exponent.den.len() != 1 {
            return Err("Only whole numbers can be used as a power.".into());
        }
        let n = exponent.num[0] / exponent.den[0];
        if let ([a], [b], 0.0) = (&base.num[..], &base.den[..], base.delay) {
            return Ok(Value::Tf(Tf::gain((a / b).powf(n))));
        }
        if n.fract() != 0.0 || n.abs() > 20.0 {
            return Err("Only whole numbers up to 20 can be used as a power.".into());
        }
        let mut out = Tf::gain(1.0);
        for _ in 0..n.abs() as u32 {
            out = out.series(&base);
        }
        Ok(Value::Tf(if n < 0.0 { divide(&Tf::gain(1.0), &out)? } else { out }))
    }

    fn atom(&mut self) -> Result<Value, String> {
        // Thousands of brackets would use up the memory for calls.
        if self.depth > 60 {
            return Err("This has too many brackets inside of each other.".into());
        }
        self.depth += 1;
        let v = self.part();
        self.depth -= 1;
        v
    }

    fn part(&mut self) -> Result<Value, String> {
        let Some(t) = self.peek().cloned() else {
            return Err("Something is missing at the end.".into());
        };
        self.at += 1;
        match t {
            Token::Number(x) => Ok(Value::Tf(Tf::gain(x))),
            Token::Sign('(') => {
                let v = self.sum()?;
                self.expect(')')?;
                Ok(v)
            }
            Token::Sign('-') => Ok(Value::Tf(self.power()?.into_tf()?.scaled(-1.0))),
            Token::Sign('[') => {
                self.at -= 1;
                let list = self.list()?;
                Ok(Value::Tf(Tf::new(&list, &[1.0])))
            }
            Token::Name(n) => self.name(&n),
            other => Err(format!("Did not expect {} here.", other.name())),
        }
    }

    fn name(&mut self, n: &str) -> Result<Value, String> {
        match n {
            "s" | "p" => Ok(Value::Tf(Tf::new(&[1.0, 0.0], &[1.0]))),
            "e" => Ok(Value::Euler),
            "pi" | "π" => Ok(Value::Tf(Tf::gain(std::f64::consts::PI))),
            "exp" => {
                self.expect('(')?;
                let v = self.sum()?.into_tf()?;
                self.expect(')')?;
                exponential(&v).map(Value::Tf)
            }
            "sqrt" => {
                self.expect('(')?;
                let v = self.sum()?.into_tf()?;
                self.expect(')')?;
                match (&v.num[..], &v.den[..]) {
                    ([a], [b]) => Ok(Value::Tf(Tf::with_delay(&[(a / b).sqrt()], &[1.0], v.delay / 2.0))),
                    _ => Err("A square root only works on plain numbers.".into()),
                }
            }
            "tf" => {
                self.expect('(')?;
                let num = self.list()?;
                self.expect(',')?;
                let den = self.list()?;
                self.expect(')')?;
                Ok(Value::Tf(Tf::new(&num, &den)))
            }
            "zpk" => {
                self.expect('(')?;
                let z = self.list()?;
                self.expect(',')?;
                let p = self.list()?;
                self.expect(',')?;
                let k = self.sum()?.into_tf()?;
                self.expect(')')?;
                let c = |v: Vec<f64>| v.into_iter().map(|x| C64::new(x, 0.0)).collect::<Vec<_>>();
                Ok(Value::Tf(Tf::zpk(&c(z), &c(p), k.dc_gain())))
            }
            "z" => Err("This works with s, not with z. Type the continuous model.".into()),
            _ => Err(format!("\"{n}\" is not known. Use s, numbers, exp(...), tf(...) or zpk(...).")),
        }
    }

    /// `[1 2 3]`, `[1, 2, 3]` or a single number.
    fn list(&mut self) -> Result<Vec<f64>, String> {
        let number = |t: Tf| match (&t.num[..], &t.den[..]) {
            ([a], [b]) => Ok(a / b),
            _ => Err("Only numbers can stand between square brackets.".to_string()),
        };
        if !self.sign('[') {
            return Ok(vec![number(self.sum()?.into_tf()?)?]);
        }
        let mut out = Vec::new();
        while !self.sign(']') {
            if self.at >= self.tokens.len() {
                return Err("A \"]\" is missing.".into());
            }
            out.push(number(self.sum()?.into_tf()?)?);
            while self.sign(',') || self.peek() == Some(&Token::Gap) {
                if self.peek() == Some(&Token::Gap) {
                    self.at += 1;
                }
            }
        }
        Ok(out)
    }
}

fn divide(a: &Tf, b: &Tf) -> Result<Tf, String> {
    if b.is_zero() {
        return Err("This divides by zero.".into());
    }
    let delay = a.delay - b.delay;
    if delay < -1e-15 {
        return Err("Dividing by a dead time would look into the future.".into());
    }
    let mut t = a.series(&b.inverse());
    t.delay = delay.max(0.0);
    Ok(t)
}

fn exponential(x: &Tf) -> Result<Tf, String> {
    let d = x.den[0];
    match (&x.num[..], x.den.len()) {
        ([a], 1) => Ok(Tf::gain((a / d).exp())),
        ([a, b], 1) if *b == 0.0 && a / d <= 0.0 => Ok(Tf::with_delay(&[1.0], &[1.0], -a / d)),
        ([_, b], 1) if *b == 0.0 => Err("A dead time needs a minus sign, for example exp(-0.1s).".into()),
        _ => Err("Only a dead time like exp(-0.1s) works here.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &str, b: &str) {
        let (x, y) = (parse(a).unwrap(), parse(b).unwrap());
        for w in [0.01, 0.7, 3.0, 40.0] {
            let (p, q) = (x.at(w), y.at(w));
            assert!((p - q).norm() < 1e-9 * q.norm(), "{a} is not {b}: {p} {q}");
        }
    }

    #[test]
    fn many_ways_to_write_one_system() {
        for t in [
            "10/(s(s+2))",
            "10 / (s*(s + 2))",
            "tf([10],[1 2 0])",
            "tf(10, [1, 2, 0])",
            "zpk([],[0 -2],10)",
            "5/(s(0.5s+1))",
            "10 (s² + 2s)^-1",
            "10/(s**2 + 2*s)",
        ] {
            same(t, "10/(s^2+2s)");
        }
    }

    #[test]
    fn dead_time() {
        let g = parse("2 e^(-0.1s)/(3s+1)").unwrap();
        assert!((g.delay - 0.1).abs() < 1e-15);
        assert!((parse("exp(-s*0.25)").unwrap().delay - 0.25).abs() < 1e-15);
        assert!(parse("exp(0.1s)").unwrap_err().contains("minus"));
    }

    #[test]
    fn powers_and_roots_of_a_dead_time() {
        for (t, delay) in [("exp(-0.1s)^2/(s+1)", 0.2), ("(2exp(-0.1s))^1/(s+1)", 0.1), ("sqrt(exp(-0.1s))/(s+1)", 0.05)] {
            assert!((parse(t).unwrap().delay - delay).abs() < 1e-15, "{t}");
        }
    }

    #[test]
    fn what_the_app_writes_can_be_typed_again() {
        let g = parse("3/(2s^12 + s^4 + 5s^2 + 1)").unwrap();
        assert_eq!(parse(&g.to_string()).unwrap(), g);
    }

    #[test]
    fn a_mountain_of_brackets_is_refused() {
        assert!(parse(&"(".repeat(100_000)).is_err());
        assert!(parse(&"-".repeat(100_000)).is_err());
        same(&format!("{}s+1{}", "(".repeat(40), ")".repeat(40)), "s+1");
    }

    #[test]
    fn numbers_and_signs() {
        same("1.5e-3/(2.5E2 s + 1)", "0.0015/(250s+1)");
        same("-(s-1)/(s+1)", "(1-s)/(1+s)");
        same("tf([1 -2],[1 - 2])", "-(s-2)");
        same("1/s + 1", "(s+1)/s");
    }

    #[test]
    fn mistakes_get_a_sentence() {
        for t in ["", "10/(s+1", "10/0", "G=1/s", "10/(s+k)", "1/(z-1)", "s^1.5", "1/s + exp(-s)", ")", "tf([1],[1 2", "[1 2"] {
            let e = parse(t).unwrap_err();
            assert!(e.ends_with('.'), "{t}: {e}");
        }
    }
}
