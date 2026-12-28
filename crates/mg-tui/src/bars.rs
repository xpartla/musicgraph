//! Labelled vertical bars (step 07).

#[cfg(test)]
mod tests {
    #[test]
    fn label() {
        insta::assert_snapshot!("label", "new text");
    }
}
