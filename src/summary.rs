use std::fmt;

/// What happened to the rows of one input, for reporting to the operator.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Rows that changed the ledger.
    pub applied: u64,
    /// Rows that were malformed or refused by the ledger.
    pub skipped: u64,
    /// The first few skipped rows and why they were skipped.
    samples: Vec<(u64, String)>,
}

impl Summary {
    const MAX_SAMPLES: usize = 10;
    const MAX_REASON_CHARS: usize = 200;

    /// Counts one row. Rows are numbered from 1, without the header and blank
    /// lines, and must be added in order.
    pub(crate) fn add<E: fmt::Display>(&mut self, row: u64, result: Result<(), E>) {
        let Err(reason) = result else {
            self.applied += 1;
            return;
        };
        self.skipped += 1;
        if self.samples.len() < Self::MAX_SAMPLES {
            // A reason can quote the bad field, which may be very long.
            let reason = reason.to_string();
            let reason = reason.chars().take(Self::MAX_REASON_CHARS).collect();
            self.samples.push((row, reason));
        }
    }

    /// Adds the summary of other rows from the same input.
    pub(crate) fn merge(&mut self, other: Summary) {
        self.applied += other.applied;
        self.skipped += other.skipped;
        self.samples.extend(other.samples);
        self.samples.sort();
        self.samples.truncate(Self::MAX_SAMPLES);
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total = self.applied + self.skipped;
        write!(f, "skipped {} of {total} rows", self.skipped)?;
        for (row, reason) in &self.samples {
            write!(f, "\n  row {row}: {reason}")?;
        }
        let hidden = self.skipped - self.samples.len() as u64;
        if hidden > 0 {
            write!(f, "\n  and {hidden} more")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_the_first_skipped_rows() {
        let mut summary = Summary::default();
        summary.add(1, Ok::<_, String>(()));
        for row in 2..=13 {
            summary.add(row, Err("bad"));
        }
        let text = summary.to_string();
        assert!(text.starts_with("skipped 12 of 13 rows\n  row 2: bad\n"));
        assert!(text.ends_with("\n  row 11: bad\n  and 2 more"));
    }

    #[test]
    fn long_reasons_are_cut() {
        let mut summary = Summary::default();
        summary.add(1, Err("x".repeat(100_000)));
        assert!(summary.to_string().len() < 300);
    }

    #[test]
    fn merging_keeps_the_earliest_rows() {
        let mut odd = Summary::default();
        let mut even = Summary::default();
        let mut all = Summary::default();
        for row in 1..=30 {
            let part = if row % 2 == 0 { &mut even } else { &mut odd };
            part.add(row, Err("bad"));
            all.add(row, Err("bad"));
        }
        even.merge(odd);
        assert_eq!(even, all);
    }
}
