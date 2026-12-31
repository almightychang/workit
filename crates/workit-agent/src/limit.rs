use jiff::Timestamp;

#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub name: String,
    pub used: u16,
    pub resets: Option<Timestamp>,
}

impl Limit {
    pub(crate) fn new(of: Option<&str>, span: &str, percent: f64, resets: Option<Timestamp>) -> Limit {
        let name = of.map_or_else(|| span.to_owned(), |of| format!("{of} {span}"));
        Limit { name, used: percent.round().clamp(0.0, f64::from(u16::MAX)) as u16, resets }
    }
}
