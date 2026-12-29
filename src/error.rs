use serde_json::Value;

/// Stable outcome codes. The numeric values are the process exit codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Invalid = 2,
    Unresolved = 3,
    ReviewRequired = 4,
    Conflict = 5,
    Io = 6,
    Unsupported = 7,
    RecoveryRequired = 8,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Code::Invalid => "invalid_input",
            Code::Unresolved => "unresolved_selection",
            Code::ReviewRequired => "review_required",
            Code::Conflict => "conflict",
            Code::Io => "io_failure",
            Code::Unsupported => "unsupported",
            Code::RecoveryRequired => "recovery_required",
        }
    }
}

#[derive(Debug)]
pub struct Fail {
    pub code: Code,
    pub msg: String,
    pub hint: Option<String>,
    /// Review text shown before the message (inventory, diff).
    pub preview: Option<String>,
    pub data: Value,
}

pub type Res<T> = Result<T, Fail>;

pub fn fail(code: Code, msg: impl Into<String>) -> Fail {
    Fail { code, msg: msg.into(), hint: None, preview: None, data: Value::Null }
}

impl Fail {
    pub fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = Some(h.into());
        self
    }
    pub fn preview(mut self, p: impl Into<String>) -> Self {
        self.preview = Some(p.into());
        self
    }
    pub fn data(mut self, d: Value) -> Self {
        self.data = d;
        self
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        fail(Code::Io, e.to_string())
    }
}
impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        fail(Code::Io, format!("catalog: {e}"))
    }
}
impl From<serde_json::Error> for Fail {
    fn from(e: serde_json::Error) -> Self {
        fail(Code::Invalid, format!("invalid JSON: {e}"))
    }
}
