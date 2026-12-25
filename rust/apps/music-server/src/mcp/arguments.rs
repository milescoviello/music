use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Whole,
    Number,
    Flag,
    Texts,
    Wholes,
    Object,
    Anything,
}

#[derive(Debug)]
pub struct Argument {
    pub name: &'static str,
    kind: Kind,
    default: Option<Value>,
}

pub fn needed(name: &'static str, kind: Kind) -> Argument {
    Argument {
        name,
        kind,
        default: None,
    }
}

pub fn with(name: &'static str, kind: Kind, default: impl Into<Value>) -> Argument {
    Argument {
        name,
        kind,
        default: Some(default.into()),
    }
}

pub fn maybe(name: &'static str, kind: Kind) -> Argument {
    with(name, kind, Value::Null)
}

fn is_whole(value: &Value) -> bool {
    value.is_i64() || value.as_f64().is_some_and(|number| number.fract() == 0.0)
}

fn all(value: &Value, is_right: fn(&Value) -> bool) -> bool {
    value.as_array().is_some_and(|items| items.iter().all(is_right))
}

impl Kind {
    fn schema(self) -> Value {
        match self {
            Kind::Text => json!({"type": "string"}),
            Kind::Whole => json!({"type": "integer"}),
            Kind::Number => json!({"type": "number"}),
            Kind::Flag => json!({"type": "boolean"}),
            Kind::Texts => json!({"type": "array", "items": {"type": "string"}}),
            Kind::Wholes => json!({"type": "array", "items": {"type": "integer"}}),
            Kind::Object => json!({"type": "object", "additionalProperties": true}),
            Kind::Anything => json!({}),
        }
    }

    fn named(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Whole => "a whole number",
            Kind::Number => "a number",
            Kind::Flag => "true or false",
            Kind::Texts => "a list of texts",
            Kind::Wholes => "a list of whole numbers",
            Kind::Object => "an object",
            Kind::Anything => "anything",
        }
    }

    fn is_right(self, value: &Value) -> bool {
        match self {
            Kind::Text => value.is_string(),
            Kind::Whole => is_whole(value),
            Kind::Number => value.is_number(),
            Kind::Flag => value.is_boolean(),
            Kind::Texts => all(value, Value::is_string),
            Kind::Wholes => all(value, is_whole),
            Kind::Object => value.is_object(),
            Kind::Anything => true,
        }
    }

    /// Models write numbers and lists as text ("3", "[1, 2]") often enough to be read as meant.
    fn read(self, given: Value) -> Option<Value> {
        let given = match &given {
            Value::String(text) if self != Kind::Text => serde_json::from_str(text).unwrap_or(given),
            _ => given,
        };
        let given = match given.as_f64() {
            Some(number) if self == Kind::Whole && is_whole(&given) => json!(number as i64),
            _ => given,
        };
        self.is_right(&given).then_some(given)
    }
}

impl Argument {
    fn schema(&self) -> Value {
        let mut schema = self.kind.schema();
        if self.default == Some(Value::Null) && self.kind != Kind::Anything {
            schema = json!({"anyOf": [schema, {"type": "null"}]});
        }
        if let Some(default) = &self.default {
            schema["default"] = default.clone();
        }
        schema
    }

    fn read(&self, given: Option<Value>) -> Result<Value, String> {
        match (given, &self.default) {
            (None, Some(default)) => Ok(default.clone()),
            (None, None) => Err(format!("{} is needed", self.name)),
            (Some(Value::Null), Some(Value::Null)) => Ok(Value::Null),
            (Some(given), _) => {
                let wrong = format!("{} is not {}: {given}", self.name, self.kind.named());
                self.kind.read(given).ok_or(wrong)
            }
        }
    }
}

pub fn schema(arguments: &[Argument]) -> Value {
    let properties: Map<String, Value> = arguments
        .iter()
        .map(|argument| (argument.name.to_string(), argument.schema()))
        .collect();
    let mut schema = json!({"type": "object", "properties": properties});
    let needed: Vec<&str> = arguments
        .iter()
        .filter(|argument| argument.default.is_none())
        .map(|argument| argument.name)
        .collect();
    if !needed.is_empty() {
        schema["required"] = json!(needed);
    }
    schema
}

pub struct Given(Value);

impl Given {
    pub fn read(arguments: &[Argument], mut given: Map<String, Value>) -> Result<Given, String> {
        let read = arguments.iter().map(|argument| {
            let value = argument.read(given.remove(argument.name))?;
            Ok((argument.name.to_string(), value))
        });
        Ok(Given(Value::Object(read.collect::<Result<_, String>>()?)))
    }

    pub fn value(&self, name: &str) -> Value {
        self.0[name].clone()
    }

    pub fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or("")
    }

    pub fn unless_empty(&self, name: &str) -> Value {
        match self.text(name) {
            "" => Value::Null,
            text => json!(text),
        }
    }

    pub fn is_on(&self, name: &str) -> bool {
        self.0[name] == true
    }
}
