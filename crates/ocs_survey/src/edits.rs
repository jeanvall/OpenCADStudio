//! Edits of a job's raw observations, kept beside the controller file and
//! never in it (#4613): the controller file stays as it came in, and the
//! edits file next to it (`<job>.jxl.edits`) lists what was changed, one
//! edit a line, so it reads and diffs as plain text:
//!
//! ```text
//! # Edits of the raw observations of SITE.jxl (the controller file is not changed)
//! target-height 00000028 1.800
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The edits of one job.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edits {
    /// Target heights by field book record id (metres).
    pub target_heights: BTreeMap<String, f64>,
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.target_heights.is_empty()
    }

    /// The edits file as text; `job_file` names the controller file in its
    /// heading.
    pub fn to_text(&self, job_file: &str) -> String {
        let mut out = format!(
            "# Edits of the raw observations of {job_file} (the controller file is not changed)\n"
        );
        for (record, height) in &self.target_heights {
            out.push_str(&format!("target-height {record} {height:.4}\n"));
        }
        out
    }

    /// Reads an edits file. Blank lines and `#` comments are skipped; a
    /// line that is not an edit is an error naming its line number.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut edits = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                ["target-height", record, height] if is_record_id(record) => {
                    let height: f64 = height
                        .parse()
                        .ok()
                        .filter(|h: &f64| h.is_finite())
                        .ok_or_else(|| format!("line {}: not a height: {height}", n + 1))?;
                    edits.target_heights.insert((*record).to_string(), height);
                }
                _ => return Err(format!("line {}: not an edit: {line}", n + 1)),
            }
        }
        Ok(edits)
    }
}

fn is_record_id(word: &str) -> bool {
    !word.is_empty() && word.len() <= 16 && word.chars().all(|c| c.is_ascii_hexdigit())
}

/// The edits file of controller file `job`: `<job>.edits` beside it.
pub fn edits_path(job: &Path) -> PathBuf {
    let mut name = job.as_os_str().to_owned();
    name.push(".edits");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_read_back_as_written() {
        let mut e = Edits::default();
        e.target_heights.insert("00000028".into(), 1.8);
        e.target_heights.insert("0000002A".into(), 0.0);
        let text = e.to_text("SITE.jxl");
        assert_eq!(
            text,
            "# Edits of the raw observations of SITE.jxl (the controller file is not changed)\n\
             target-height 00000028 1.8000\n\
             target-height 0000002A 0.0000\n"
        );
        assert_eq!(Edits::parse(&text), Ok(e));
    }

    #[test]
    fn a_line_that_is_not_an_edit_is_refused() {
        assert_eq!(
            Edits::parse("\n# a note\ntarget-height 28 x\n"),
            Err("line 3: not a height: x".into())
        );
        assert_eq!(
            Edits::parse("target-height ../x 1.0"),
            Err("line 1: not an edit: target-height ../x 1.0".into())
        );
        assert_eq!(
            Edits::parse("target-height 28 inf").map(|_| ()),
            Err("line 1: not a height: inf".into())
        );
    }

    #[test]
    fn the_edits_file_sits_beside_the_job() {
        assert_eq!(
            edits_path(Path::new("C:/jobs/SITE 1.jxl")),
            PathBuf::from("C:/jobs/SITE 1.jxl.edits")
        );
    }
}
