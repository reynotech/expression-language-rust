//! PHP-style (weak mode) argument parsing for the internal functions.

use crate::error::{Error, Result};
use crate::ops::{numeric_string, Num};
use crate::value::{float_to_int, Array, Value};

pub(crate) struct Args<'a> {
    func: &'static str,
    args: &'a [Value],
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        "argument"
    } else {
        "arguments"
    }
}

impl<'a> Args<'a> {
    /// Checks the argument count like PHP's `ZEND_PARSE_PARAMETERS_START(min, max)`.
    pub fn new(func: &'static str, args: &'a [Value], min: usize, max: usize) -> Result<Self> {
        let n = args.len();
        if n < min || n > max {
            let (kind, bound) = if min == max {
                ("exactly", min)
            } else if n < min {
                ("at least", min)
            } else {
                ("at most", max)
            };
            return Err(Error::Type(format!(
                "{}() expects {} {} {}, {} given",
                func,
                kind,
                bound,
                plural(bound),
                n
            )));
        }
        Ok(Args { func, args })
    }

    pub fn len(&self) -> usize {
        self.args.len()
    }

    /// The raw argument, or `None` when it was not passed.
    pub fn get(&self, i: usize) -> Option<&'a Value> {
        self.args.get(i)
    }

    /// The raw argument, `None` when missing or `null`.
    pub fn get_nonnull(&self, i: usize) -> Option<&'a Value> {
        match self.args.get(i) {
            None | Some(Value::Null) => None,
            Some(v) => Some(v),
        }
    }

    pub fn type_error(&self, i: usize, name: &str, expected: &str) -> Error {
        Error::Type(format!(
            "{}(): Argument #{} (${}) must be of type {}, {} given",
            self.func,
            i + 1,
            name,
            expected,
            self.args[i].zend_type_name()
        ))
    }

    pub fn string(&self, i: usize, name: &str) -> Result<String> {
        crate::ops::string_arg(&self.args[i], self.func, i + 1, name)
    }

    pub fn opt_string(&self, i: usize, name: &str, default: &str) -> Result<String> {
        match self.args.get(i) {
            None => Ok(default.to_owned()),
            Some(_) => self.string(i, name),
        }
    }

    pub fn array(&self, i: usize, name: &str) -> Result<&'a Array> {
        match &self.args[i] {
            Value::Array(a) => Ok(a),
            _ => Err(self.type_error(i, name, "array")),
        }
    }

    pub fn boolean(&self, i: usize, name: &str) -> Result<bool> {
        match &self.args[i] {
            Value::Array(_) | Value::Object(_) => Err(self.type_error(i, name, "bool")),
            v => Ok(crate::ops::to_bool(v)),
        }
    }

    pub fn opt_bool(&self, i: usize, name: &str, default: bool) -> Result<bool> {
        match self.args.get(i) {
            None => Ok(default),
            Some(_) => self.boolean(i, name),
        }
    }

    /// An `int` parameter.
    pub fn int(&self, i: usize, name: &str) -> Result<i64> {
        self.int_as(i, name, "int")
    }

    /// An `int` parameter, with the type shown in the error message.
    pub fn int_as(&self, i: usize, name: &str, expected: &str) -> Result<i64> {
        let err = || self.type_error(i, name, expected);
        match &self.args[i] {
            Value::Int(n) => Ok(*n),
            Value::Bool(b) => Ok(i64::from(*b)),
            Value::Null => Ok(0),
            Value::Float(f) => float_arg_to_int(*f).ok_or_else(err),
            Value::String(s) => match numeric_string(s) {
                Some(Num::Int(n)) => Ok(n),
                Some(Num::Float(f)) => float_arg_to_int(f).ok_or_else(err),
                None => Err(err()),
            },
            Value::Array(_) | Value::Object(_) => Err(err()),
        }
    }

    pub fn opt_int(&self, i: usize, name: &str, default: i64) -> Result<i64> {
        match self.args.get(i) {
            None => Ok(default),
            Some(_) => self.int(i, name),
        }
    }

    /// A `?int` parameter: missing or `null` give `None`.
    pub fn nullable_int(&self, i: usize, name: &str) -> Result<Option<i64>> {
        match self.args.get(i) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.int_as(i, name, "?int").map(Some),
        }
    }

    /// A `float` parameter.
    pub fn float(&self, i: usize, name: &str) -> Result<f64> {
        match &self.args[i] {
            Value::Int(n) => Ok(*n as f64),
            Value::Float(f) => Ok(*f),
            Value::Bool(b) => Ok(f64::from(u8::from(*b))),
            Value::Null => Ok(0.0),
            Value::String(s) => numeric_string(s)
                .map(Num::as_f64)
                .ok_or_else(|| self.type_error(i, name, "float")),
            Value::Array(_) | Value::Object(_) => Err(self.type_error(i, name, "float")),
        }
    }

    /// An `int|float` parameter.
    pub fn num(&self, i: usize, name: &str) -> Result<Num> {
        match &self.args[i] {
            Value::Int(n) => Ok(Num::Int(*n)),
            Value::Float(f) => Ok(Num::Float(*f)),
            Value::Bool(b) => Ok(Num::Int(i64::from(*b))),
            Value::Null => Ok(Num::Int(0)),
            Value::String(s) => {
                numeric_string(s).ok_or_else(|| self.type_error(i, name, "int|float"))
            }
            Value::Array(_) | Value::Object(_) => Err(self.type_error(i, name, "int|float")),
        }
    }
}

/// Weak-mode float to int for parameters: fractional parts are truncated
/// (deprecated in PHP, still works); non-finite / out of range is a TypeError.
fn float_arg_to_int(f: f64) -> Option<i64> {
    if !f.is_finite() || !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f) {
        return None;
    }
    Some(float_to_int(f))
}
