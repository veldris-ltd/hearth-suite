//! The output contract for Formula and Query tasks.
//!
//! The model's reply is never trusted as-is. A Formula reply must be one line
//! starting with `=` that calls only functions in the Sheets catalogue; a Query
//! reply must be one Records filter expression over the 14 named operators.
//! Anything else is rejected with a user-facing message (`EV-2`, `EV-3`, `EV-8`).

use std::fmt;

/// Shown when a Formula reply breaks the contract (`EV-8`).
pub const FORMULA_REJECTED: &str = "Ember couldn't build that formula";
/// Shown when a Query reply breaks the contract.
pub const FILTER_REJECTED: &str = "Ember couldn't build that filter";

/// Every function the Sheets engine evaluates (`apps/sheets/src/core.mjs`
/// `FUNCTION_NAMES`). `apps/desktop/tests/ember_contract.test.mjs` keeps the
/// two lists identical.
const SHEETS_FUNCTIONS: &str = include_str!("sheets_functions.txt");

/// The Records filter operators: `(id, label)`, as `FILTER_OPS` in
/// `apps/records/src/core.mjs`. The last two take no value.
pub const FILTER_OPERATORS: [(&str, &str); 14] = [
    ("contains", "contains"),
    ("not_contains", "does not contain"),
    ("starts_with", "starts with"),
    ("ends_with", "ends with"),
    ("is", "is"),
    ("is_not", "is not"),
    ("gt", "is greater than"),
    ("lt", "is less than"),
    ("gte", "is at least"),
    ("lte", "is at most"),
    ("after", "is after"),
    ("before", "is before"),
    ("empty", "is empty"),
    ("not_empty", "is not empty"),
];

/// Why a reply was rejected. `Display` is the user-facing message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    /// The user-facing message.
    pub message: &'static str,
    /// A short technical reason, for tests and the local log (never content).
    pub reason: String,
}

impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for Rejected {}

fn formula_err(reason: impl Into<String>) -> Rejected {
    Rejected {
        message: FORMULA_REJECTED,
        reason: reason.into(),
    }
}

fn filter_err(reason: impl Into<String>) -> Rejected {
    Rejected {
        message: FILTER_REJECTED,
        reason: reason.into(),
    }
}

/// Whether `name` (any case) is a Sheets catalogue function.
pub fn is_sheets_function(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    SHEETS_FUNCTIONS.lines().any(|f| f == upper)
}

/// The number of functions in the Sheets catalogue.
pub fn sheets_function_count() -> usize {
    SHEETS_FUNCTIONS.lines().filter(|l| !l.is_empty()).count()
}

/// The single line a model meant as its answer: the first non-empty line,
/// with Markdown code fences and surrounding backticks removed.
fn answer_line(reply: &str) -> Option<&str> {
    reply
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```"))
        .map(|l| l.trim_matches('`').trim())
}

/// Check a Formula reply and return the formula line.
///
/// # Errors
/// [`Rejected`] with [`FORMULA_REJECTED`] if the reply is not one `=` line
/// with balanced quotes and brackets that calls only catalogue functions.
pub fn check_formula(reply: &str) -> Result<String, Rejected> {
    let line = answer_line(reply).ok_or_else(|| formula_err("empty reply"))?;
    if !line.starts_with('=') || line.len() < 2 {
        return Err(formula_err("does not start with ="));
    }
    let mut depth = 0_i32;
    let mut in_string = false;
    let mut ident = String::new();
    for ch in line.chars() {
        if in_string {
            if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                ident.clear();
            }
            '(' => {
                if !ident.is_empty() && !is_sheets_function(&ident) {
                    return Err(formula_err(format!("unknown function {ident}")));
                }
                ident.clear();
                depth += 1;
            }
            ')' => {
                depth -= 1;
                ident.clear();
                if depth < 0 {
                    return Err(formula_err("unbalanced brackets"));
                }
            }
            c if c.is_ascii_alphanumeric() || c == '_' || c == '.' => ident.push(c),
            _ => ident.clear(),
        }
    }
    if in_string {
        return Err(formula_err("unterminated string"));
    }
    if depth != 0 {
        return Err(formula_err("unbalanced brackets"));
    }
    Ok(line.to_owned())
}

/// How a filter's conditions combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// Every condition must hold (`and`).
    All,
    /// Any condition may hold (`or`).
    Any,
}

impl Match {
    /// The Records filter-set value (`"all"` or `"any"`).
    pub fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Any => "any",
        }
    }
}

/// One filter condition, in the shape Records' `applyFilterSet` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// The field name.
    pub field: String,
    /// The operator id (for example `gt`).
    pub op: &'static str,
    /// The comparison value; `None` for `is empty` and `is not empty`.
    pub value: Option<String>,
}

/// A parsed Records filter expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// How the conditions combine.
    pub matching: Match,
    /// The conditions, in order.
    pub conditions: Vec<Condition>,
}

/// Parse a Query reply into a Records filter.
///
/// The expression is one or more `Field operator value` conditions joined by
/// `and` or by `or` (not both). Field names and values may be double-quoted;
/// a quoted value may contain spaces and the words `and` / `or`. Operators are
/// the 14 labels of [`FILTER_OPERATORS`], case-insensitive.
///
/// # Errors
/// [`Rejected`] with [`FILTER_REJECTED`] on anything else.
pub fn parse_filter(reply: &str) -> Result<Filter, Rejected> {
    let line = answer_line(reply).ok_or_else(|| filter_err("empty reply"))?;
    let tokens = tokenise(line)?;
    let mut conditions = Vec::new();
    let mut matching = None;
    let mut rest = tokens.as_slice();
    loop {
        let (condition, after) = condition(rest)?;
        conditions.push(condition);
        rest = after;
        let Some((first, tail)) = rest.split_first() else {
            break;
        };
        let joiner = match first {
            Token::Word(w) if w.eq_ignore_ascii_case("and") => Match::All,
            Token::Word(w) if w.eq_ignore_ascii_case("or") => Match::Any,
            _ => return Err(filter_err("expected and / or between conditions")),
        };
        if matching.is_some_and(|m| m != joiner) {
            return Err(filter_err("mixes and with or"));
        }
        matching = Some(joiner);
        rest = tail;
    }
    Ok(Filter {
        matching: matching.unwrap_or(Match::All),
        conditions,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
}

fn tokenise(line: &str) -> Result<Vec<Token>, Rejected> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::new();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some(ch) => s.push(ch),
                    None => return Err(filter_err("unterminated quote")),
                }
            }
            out.push(Token::Quoted(s));
        } else {
            let mut s = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '"' {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            out.push(Token::Word(s));
        }
    }
    Ok(out)
}

fn is_joiner(t: &Token) -> bool {
    matches!(t, Token::Word(w) if w.eq_ignore_ascii_case("and") || w.eq_ignore_ascii_case("or"))
}

/// The longest operator label starting at `tokens[0]`, with its token count.
fn operator_at(tokens: &[Token]) -> Option<(&'static str, usize)> {
    let mut best: Option<(&'static str, usize)> = None;
    for (id, label) in FILTER_OPERATORS {
        let words: Vec<&str> = label.split(' ').collect();
        let fits = words.len() <= tokens.len()
            && words
                .iter()
                .zip(tokens)
                .all(|(w, t)| matches!(t, Token::Word(tok) if tok.eq_ignore_ascii_case(w)));
        if fits && best.is_none_or(|(_, n)| words.len() > n) {
            best = Some((id, words.len()));
        }
    }
    best
}

fn condition(tokens: &[Token]) -> Result<(Condition, &[Token]), Rejected> {
    // Field: one quoted token, or bare words up to the operator.
    let (field, mut i) = match tokens.first() {
        Some(Token::Quoted(f)) => (f.clone(), 1),
        Some(Token::Word(_)) => {
            let mut words = Vec::new();
            let mut i = 0;
            while i < tokens.len() && operator_at(&tokens[i..]).is_none() {
                match &tokens[i] {
                    Token::Word(w) if !is_joiner(&tokens[i]) => words.push(w.clone()),
                    _ => return Err(filter_err("field name not followed by an operator")),
                }
                i += 1;
            }
            (words.join(" "), i)
        }
        None => return Err(filter_err("missing condition")),
    };
    if field.is_empty() {
        return Err(filter_err("missing field name"));
    }
    let (op, n) = operator_at(&tokens[i..]).ok_or_else(|| filter_err("unknown operator"))?;
    i += n;
    if op == "empty" || op == "not_empty" {
        return Ok((
            Condition {
                field,
                op,
                value: None,
            },
            &tokens[i..],
        ));
    }
    let value = match tokens.get(i) {
        Some(Token::Quoted(v)) => {
            i += 1;
            v.clone()
        }
        Some(Token::Word(_)) => {
            let mut words = Vec::new();
            while let Some(Token::Word(w)) = tokens.get(i) {
                if is_joiner(&tokens[i]) {
                    break;
                }
                words.push(w.clone());
                i += 1;
            }
            words.join(" ")
        }
        None => String::new(),
    };
    if value.is_empty() {
        return Err(filter_err("missing value"));
    }
    Ok((
        Condition {
            field,
            op,
            value: Some(value),
        },
        &tokens[i..],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_accepts_catalogue_calls() {
        assert_eq!(
            check_formula("=SUMIF(A2:A20,\"London\",B2:B20)").unwrap(),
            "=SUMIF(A2:A20,\"London\",B2:B20)"
        );
        assert_eq!(
            check_formula("```\n=sum(B:B)\n```").unwrap(),
            "=sum(B:B)",
            "fences and case are tolerated"
        );
        assert!(
            check_formula("=IF(A1>0,\"FOO(\",0)").is_ok(),
            "brackets in strings"
        );
    }

    #[test]
    fn formula_rejects_everything_else() {
        for bad in [
            "",
            "SUM(A1:A3)",
            "The formula is =SUM(A1)",
            "=XLOOKUP(A1,B:B,C:C)",
            "=SUM(A1",
            "=SUM(A1))",
            "=\"open",
            "=",
        ] {
            let err = check_formula(bad).unwrap_err();
            assert_eq!(err.message, FORMULA_REJECTED, "{bad:?} should be rejected");
        }
    }

    #[test]
    fn filter_parses_named_operators() {
        let f = parse_filter("City is \"Leeds\" and Added is after 2026-01-01").unwrap();
        assert_eq!(f.matching, Match::All);
        assert_eq!(f.conditions.len(), 2);
        assert_eq!(f.conditions[0].field, "City");
        assert_eq!(f.conditions[0].op, "is");
        assert_eq!(f.conditions[0].value.as_deref(), Some("Leeds"));
        assert_eq!(f.conditions[1].op, "after");
        assert_eq!(f.conditions[1].value.as_deref(), Some("2026-01-01"));

        let f = parse_filter("Total Due is greater than 100 or Notes is empty").unwrap();
        assert_eq!(f.matching, Match::Any);
        assert_eq!(f.conditions[0].field, "Total Due");
        assert_eq!(f.conditions[0].op, "gt");
        assert_eq!(f.conditions[1].op, "empty");
        assert_eq!(f.conditions[1].value, None);

        let f = parse_filter("\"Name\" does not contain \"Smith and Sons\"").unwrap();
        assert_eq!(f.conditions[0].op, "not_contains");
        assert_eq!(f.conditions[0].value.as_deref(), Some("Smith and Sons"));
    }

    #[test]
    fn filter_rejects_everything_else() {
        for bad in [
            "",
            "SELECT * FROM customers WHERE city = 'Leeds'",
            "City = Leeds",
            "City is Leeds and Added is after 2026 or Notes is empty",
            "City is",
            "is Leeds",
            "City is \"Leeds",
        ] {
            let err = parse_filter(bad).unwrap_err();
            assert_eq!(err.message, FILTER_REJECTED, "{bad:?} should be rejected");
        }
    }

    #[test]
    fn there_are_fourteen_operators() {
        assert_eq!(FILTER_OPERATORS.len(), 14);
        assert!(sheets_function_count() >= 75);
    }
}
