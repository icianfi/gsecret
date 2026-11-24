//! Geometry and search for the full-screen value view. Pure functions shared
//! by the state (scrolling, jumping to a match) and the drawing, so both
//! agree on what row a line lands on.

/// One screen row: chars `start..end` of line `line`. Long lines are cut
/// into several rows; an empty line is one empty row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualRow {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// A search hit: chars `start..end` of line `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// The text area of the view inside a terminal of `width` × `height`:
/// header and footer take a row each and the border one more on each side.
pub fn inner_size(width: u16, height: u16) -> (usize, usize) {
    (
        usize::from(width.saturating_sub(2)).max(1),
        usize::from(height.saturating_sub(4)).max(1),
    )
}

/// Cuts every line of `text` into rows of at most `width` chars.
pub fn wrap_rows(text: &str, width: usize) -> Vec<VisualRow> {
    let width = width.max(1);
    let mut rows = Vec::new();
    for (line, l) in text.lines().enumerate() {
        let len = l.chars().count();
        if len == 0 {
            rows.push(VisualRow {
                line,
                start: 0,
                end: 0,
            });
        }
        let mut start = 0;
        while start < len {
            let end = (start + width).min(len);
            rows.push(VisualRow { line, start, end });
            start = end;
        }
    }
    rows
}

/// Every non-overlapping occurrence of `query` in `text`, ignoring case.
pub fn find_matches(text: &str, query: &str) -> Vec<Match> {
    let needle: Vec<char> = query.chars().map(fold).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (line, l) in text.lines().enumerate() {
        let hay: Vec<char> = l.chars().map(fold).collect();
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            if hay[i..i + needle.len()] == needle[..] {
                out.push(Match {
                    line,
                    start: i,
                    end: i + needle.len(),
                });
                i += needle.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

/// One char to one char, so positions in the folded text are positions in
/// the original.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The row that holds char `pos` of line `line`.
pub fn row_of(rows: &[VisualRow], line: usize, pos: usize) -> usize {
    rows.iter()
        .position(|r| r.line == line && (pos < r.end || r.start == r.end))
        .or_else(|| rows.iter().rposition(|r| r.line == line))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(line: usize, start: usize, end: usize) -> VisualRow {
        VisualRow { line, start, end }
    }

    #[test]
    fn long_lines_are_cut_into_rows_and_empty_lines_kept() {
        assert_eq!(
            wrap_rows("abcdefg\n\nxy", 3),
            [r(0, 0, 3), r(0, 3, 6), r(0, 6, 7), r(1, 0, 0), r(2, 0, 2)]
        );
    }

    #[test]
    fn rows_count_chars_not_bytes() {
        assert_eq!(wrap_rows("ñandú", 3), [r(0, 0, 3), r(0, 3, 5)]);
    }

    #[test]
    fn matches_ignore_case_and_do_not_overlap() {
        assert_eq!(
            find_matches("Pass=aa\nxPASSaaa", "pass"),
            [
                Match {
                    line: 0,
                    start: 0,
                    end: 4
                },
                Match {
                    line: 1,
                    start: 1,
                    end: 5
                }
            ]
        );
        assert_eq!(find_matches("aaaa", "aa").len(), 2);
    }

    #[test]
    fn match_positions_are_chars() {
        assert_eq!(
            find_matches("ñu key", "key"),
            [Match {
                line: 0,
                start: 3,
                end: 6
            }]
        );
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(find_matches("abc", "").is_empty());
    }

    #[test]
    fn row_of_finds_the_row_of_a_char() {
        let rows = wrap_rows("abcdefg\nxy", 3);
        assert_eq!(row_of(&rows, 0, 4), 1);
        assert_eq!(row_of(&rows, 0, 6), 2);
        assert_eq!(row_of(&rows, 1, 1), 3);
    }
}
