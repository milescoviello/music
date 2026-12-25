pub fn rounded(value: f64, places: usize) -> f64 {
    format!("{value:.places$}").parse().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tie_goes_by_the_exact_value_as_python_rounds() {
        assert_eq!(rounded(2.675, 2), 2.67);
        assert_eq!(rounded(0.5, 0), 0.0);
        assert_eq!(rounded(1.5, 0), 2.0);
        assert_eq!(rounded(-14.374999, 2), -14.37);
        assert_eq!(rounded(1e22, 3), 1e22);
    }
}
