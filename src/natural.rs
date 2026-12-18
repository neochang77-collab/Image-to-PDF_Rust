//! Natural ("file2" < "file10") ordering, case-insensitive. std-only.
use std::cmp::Ordering;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Tok { Num(u128), Text(String) }

fn tokens(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut digits = false;
    let flush = |cur: &mut String, digits: bool, out: &mut Vec<Tok>| {
        if cur.is_empty() { return; }
        if digits { out.push(Tok::Num(cur.parse().unwrap_or(u128::MAX))); }
        else { out.push(Tok::Text(cur.to_lowercase())); }
        cur.clear();
    };
    for ch in s.chars() {
        let d = ch.is_ascii_digit();
        if !cur.is_empty() && d != digits { flush(&mut cur, digits, &mut out); }
        digits = d;
        cur.push(ch);
    }
    flush(&mut cur, digits, &mut out);
    out
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering { tokens(a).cmp(&tokens(b)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_naturally() {
        let mut v = vec!["img10.jpg", "IMG2.jpg", "img1.jpg", "a.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a.png", "img1.jpg", "IMG2.jpg", "img10.jpg"]);
    }
}
