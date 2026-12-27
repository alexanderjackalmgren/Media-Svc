//! Random OAuth `state` values. Pending sign-ins are stored in SQLite.

pub fn random_hex<const N: usize>() -> String {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("OS random source unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_state_is_hex() {
        let state = random_hex::<32>();
        assert_eq!(state.len(), 64);
        assert!(state.chars().all(|ch| ch.is_ascii_hexdigit()));
    }
}
