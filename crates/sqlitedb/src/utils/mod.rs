// Copyright Alexandre D. Díaz
pub mod date;

/// `%text%` for `LIKE ? ESCAPE '\'`: `%`, `_` and `\` in `text` match themselves (a
/// search for `%` must not list everything).
pub fn like_contains(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('%');
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn like_contains_escapes_wildcards() {
        assert_eq!(super::like_contains("a_b%c\\"), "%a\\_b\\%c\\\\%");
        assert_eq!(super::like_contains(""), "%%");
    }
}
