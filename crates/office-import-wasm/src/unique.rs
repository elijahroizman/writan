//! Names that may be there only once.

use std::collections::{HashMap, HashSet};

/// The names there are. Capitals don't make one another.
#[derive(Default)]
pub struct Unique {
    taken: HashSet<String>,
    /// The last number each name was given, so that a file of one name over and over doesn't start from
    /// the first again each time.
    last: HashMap<String, usize>,
}

impl Unique {
    /// `name`, or when that's taken, with `gap` and a number after it.
    pub fn add(&mut self, name: &str, gap: &str) -> String {
        let lower = name.to_lowercase();
        if self.taken.insert(lower.clone()) {
            return name.to_string();
        }
        let n = self.last.entry(lower.clone()).or_insert(1);
        loop {
            *n += 1;
            if self.taken.insert(format!("{lower}{gap}{n}")) {
                return format!("{name}{gap}{n}");
            }
        }
    }
}
