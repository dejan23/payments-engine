use std::fmt;

/// What happened to the rows of one input, for reporting to the operator.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    applied: u64,
    skipped: u64,
    /// The first few skipped rows and why they were skipped. Never more than
    /// `skipped`, because only `add` changes either of them.
    samples: Vec<(u64, String)>,
}

impl Summary {
    const MAX_SAMPLES: usize = 10;
    const MAX_REASON_CHARS: usize = 200;

    /// Rows that changed the ledger.
    pub fn applied(&self) -> u64 {
        self.applied
    }

    /// Rows that were malformed or refused by the ledger.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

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
    fn counts_and_report_agree_after_every_row() {
        let mut summary = Summary::default();
        assert_eq!(summary.to_string(), "skipped 0 of 0 rows");

        summary.add(1, Ok::<_, String>(()));
        for skipped in 1..=12 {
            summary.add(skipped + 1, Err("bad"));
            assert_eq!((summary.applied(), summary.skipped()), (1, skipped));

            let report = summary.to_string();
            let total = skipped + 1;
            assert!(report.starts_with(&format!("skipped {skipped} of {total} rows\n")));
            let listed = report.matches("\n  row ").count() as u64;
            assert_eq!(listed, skipped.min(10));
            let hidden = format!("\n  and {} more", skipped - listed);
            assert_eq!(report.ends_with(&hidden), skipped > 10);
        }
    }

    #[test]
    fn long_reasons_are_cut() {
        let mut summary = Summary::default();
        summary.add(1, Err("x".repeat(100_000)));
        assert!(summary.to_string().len() < 300);
    }
}
