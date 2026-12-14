use std::fmt;

/// Why the server turned a request down, for a person to read; a refused
/// request changes nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

#[macro_export]
macro_rules! refused {
    ($($message:tt)*) => {
        $crate::Refused(format!($($message)*))
    };
}
