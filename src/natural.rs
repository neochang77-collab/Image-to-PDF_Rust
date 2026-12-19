//! Natural ("file2" < "file10") ordering, case-insensitive. std-only.
use std::cmp::Ordering;

/// Case-insensitive natural order, compared character by character like Windows Explorer:
/// when both sides are at a run of digits the runs compare as numbers (2 < 10 < 100), otherwise
/// characters compare case-insensitively. Ties ("01" vs "1", "A" vs "a") fall back to a plain
/// comparison so the order is always total and stable.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < x.len() && x[i].is_ascii_digit() { i += 1; }
            while j < y.len() && y[j].is_ascii_digit() { j += 1; }
            let da: String = x[si..i].iter().collect::<String>();
            let db: String = y[sj..j].iter().collect::<String>();
            let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
            // more significant digits = bigger number; equal length compares lexicographically
            let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if o != Ordering::Equal { return o; }
        } else {
            let (ca, cb) = (x[i].to_lowercase().next().unwrap_or(x[i]), y[j].to_lowercase().next().unwrap_or(y[j]));
            if ca != cb { return ca.cmp(&cb); }
            i += 1;
            j += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_naturally() {
        let mut v = vec!["img10.jpg", "IMG2.jpg", "img1.jpg", "a.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a.png", "img1.jpg", "IMG2.jpg", "img10.jpg"]);
    }

    #[test]
    fn handles_hundreds_and_thousands() {
        let want: Vec<String> = (1..=1200).map(|i| format!("page_{}.jpg", i)).collect();
        let mut v = want.clone();
        v.reverse();
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, want);
        // plain text sort would give 1, 10, 100, 101 ... : make sure we do not
        let mut t = vec!["9.png", "100.png", "10.png", "1.png", "99.png", "101.png"];
        t.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(t, vec!["1.png", "9.png", "10.png", "99.png", "100.png", "101.png"]);
    }

    #[test]
    fn leading_zeros_and_mixed() {
        let mut v = vec!["scan 010.jpg", "scan 2.jpg", "scan 001.jpg", "scan 100.jpg", "scan (3).jpg"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["scan (3).jpg", "scan 001.jpg", "scan 2.jpg", "scan 010.jpg", "scan 100.jpg"]);
        assert_ne!(natural_cmp("01.jpg", "1.jpg"), std::cmp::Ordering::Equal);
    }
}
