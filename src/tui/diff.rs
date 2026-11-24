//! Line diff between the current value and the edited one, for the
//! confirmation dialog. Secrets are small, so a plain LCS table is enough.
//! [`around_changes`] then keeps only the changes and a little context.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLine<'a> {
    Same(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

/// Above this many table cells the diff degrades to "all removed, all
/// added" instead of allocating a large table.
const MAX_CELLS: usize = 1_000_000;

/// The lines of `old` and `new` as kept, removed and added, in order.
pub fn diff_lines<'a>(old: &'a str, new: &'a str) -> Vec<DiffLine<'a>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    if (n + 1).saturating_mul(m + 1) > MAX_CELLS {
        let mut out: Vec<DiffLine> = a.into_iter().map(DiffLine::Removed).collect();
        out.extend(b.into_iter().map(DiffLine::Added));
        return out;
    }
    // lcs[i][j]: length of the longest common subsequence of a[i..] and b[j..]
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            out.push(DiffLine::Same(a[i]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(DiffLine::Removed(a[i]));
            i += 1;
        } else {
            out.push(DiffLine::Added(b[j]));
            j += 1;
        }
    }
    out
}

/// A diff line, or a run of unchanged lines left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown<'a> {
    Line(DiffLine<'a>),
    Skipped(usize),
}

/// Keeps every change and `context` unchanged lines on each side of it; the
/// other unchanged lines collapse into [`Shown::Skipped`].
pub fn around_changes<'a>(lines: &[DiffLine<'a>], context: usize) -> Vec<Shown<'a>> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l, DiffLine::Same(_)))
        .map(|(i, _)| i)
        .collect();
    let near = |i: usize| {
        let at = changed.partition_point(|&c| c < i);
        let after = changed.get(at).is_some_and(|&c| c - i <= context);
        let before = at > 0 && i - changed[at - 1] <= context;
        after || before
    };
    let mut out = Vec::new();
    let mut skipped = 0;
    for (i, l) in lines.iter().enumerate() {
        if matches!(l, DiffLine::Same(_)) && !near(i) {
            skipped += 1;
            continue;
        }
        if skipped > 0 {
            out.push(Shown::Skipped(skipped));
            skipped = 0;
        }
        out.push(Shown::Line(*l));
    }
    if skipped > 0 {
        out.push(Shown::Skipped(skipped));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::DiffLine::{Added, Removed, Same};
    use super::*;

    #[test]
    fn unchanged_lines_far_from_a_change_are_collapsed() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh";
        let new = "a\nb\nc\nd\nE\nf\ng\nh";
        let lines = diff_lines(old, new);
        assert_eq!(
            around_changes(&lines, 1),
            [
                Shown::Skipped(3),
                Shown::Line(Same("d")),
                Shown::Line(Removed("e")),
                Shown::Line(Added("E")),
                Shown::Line(Same("f")),
                Shown::Skipped(2),
            ]
        );
    }

    #[test]
    fn nothing_changed_is_one_skipped_run() {
        let lines = diff_lines("a\nb", "a\nb\n");
        assert_eq!(around_changes(&lines, 2), [Shown::Skipped(2)]);
    }

    #[test]
    fn single_line_change_is_one_removed_and_one_added() {
        assert_eq!(diff_lines("abc", "xyz"), [Removed("abc"), Added("xyz")]);
    }

    #[test]
    fn unchanged_lines_are_kept_in_order() {
        assert_eq!(
            diff_lines("a\nb\nc", "a\nB\nc\nd"),
            [Same("a"), Removed("b"), Added("B"), Same("c"), Added("d")]
        );
    }

    #[test]
    fn empty_previous_value_is_all_added() {
        assert_eq!(diff_lines("", "x\ny"), [Added("x"), Added("y")]);
    }

    #[test]
    fn huge_inputs_fall_back_to_replace_all() {
        let old = "a\n".repeat(2000);
        let new = "b\n".repeat(2000);
        let d = diff_lines(&old, &new);
        assert_eq!(d.len(), 4000);
        assert!(d[..2000].iter().all(|l| matches!(l, Removed("a"))));
        assert!(d[2000..].iter().all(|l| matches!(l, Added("b"))));
    }
}
