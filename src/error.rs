use std::fmt::{self, Display};

#[derive(Debug)]
pub(crate) struct Error {
    kind: ErrorKind,
}

impl Error {
    pub(crate) fn subprocess(cmd: &str) -> Self {
        Self { kind: ErrorKind::Subprocess { cmd: cmd.into(), msg: Message::None } }
    }
    pub(crate) fn subprocess_with_err<E>(cmd: &str, e: E) -> Self
    where E: std::error::Error + 'static,
    {
        Self { kind: ErrorKind::Subprocess { cmd: cmd.into(), msg: Message::Error(Box::new(e)) } }
    }
    pub(crate) fn subprocess_with_str(cmd: &str, s: &str) -> Self {
        Self { kind: ErrorKind::Subprocess { cmd: cmd.into(), msg: Message::String(s.into()) } }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "{}", self.kind) }
}

impl std::error::Error for Error {}

#[derive(Debug)]
enum ErrorKind {
    Subprocess { cmd: String, msg: Message },
}

impl Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ErrorKind::Subprocess { cmd, msg } => match msg {
                Message::None => write!(f, "Failed to execute `{cmd}`."),
                Message::Error(e) => write!(f, "Failed to execute `{cmd}`. Error: {e}"),
                Message::String(s) => write!(f, "Failed to execute `{cmd}`. Error: {s}"),
            },
        }
    }
}

#[derive(Debug)]
enum Message {
    None,
    String(String),
    Error(Box<dyn std::error::Error + 'static>),
}
