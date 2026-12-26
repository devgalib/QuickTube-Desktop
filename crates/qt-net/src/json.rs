//! Short, forgiving access to JSON of unknown shape.
use serde_json::Value;

static NULL: Value = Value::Null;

pub trait Jx {
    /// The value at a slash path ("a/0/b"); null when any step is missing.
    fn at(&self, path: &str) -> &Value;
    /// Text at the path: strings and numbers, never blank.
    fn text(&self, path: &str) -> Option<String>;
    fn num(&self, path: &str) -> Option<f64>;
    fn int(&self, path: &str) -> Option<i64>;
    fn flag(&self, path: &str) -> bool;
    fn list(&self, path: &str) -> &[Value];
}

impl Jx for Value {
    fn at(&self, path: &str) -> &Value {
        path.split('/').filter(|p| !p.is_empty()).fold(self, |v, p| match v {
            Value::Object(o) => o.get(p).unwrap_or(&NULL),
            Value::Array(a) => p.parse::<usize>().ok().and_then(|i| a.get(i)).unwrap_or(&NULL),
            _ => &NULL,
        })
    }
    fn text(&self, path: &str) -> Option<String> {
        match self.at(path) {
            Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
    fn num(&self, path: &str) -> Option<f64> {
        match self.at(path) {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    fn int(&self, path: &str) -> Option<i64> {
        match self.at(path) {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    fn flag(&self, path: &str) -> bool {
        self.at(path).as_bool().unwrap_or(false)
    }
    fn list(&self, path: &str) -> &[Value] {
        self.at(path).as_array().map(Vec::as_slice).unwrap_or(&[])
    }
}
