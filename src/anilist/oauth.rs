//! Pending OAuth `state` values: single use, short-lived, kept in memory.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 64;

struct Pending {
    issued: Instant,
    local_user_id: Option<i64>,
}

#[derive(Default)]
pub struct OAuthStates(Mutex<HashMap<String, Pending>>);

impl OAuthStates {
    pub fn issue(&self, local_user_id: Option<i64>) -> String {
        let state = random_hex::<32>();
        let now = Instant::now();
        let mut pending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|_, item| now.duration_since(item.issued) < TTL);
        if pending.len() >= MAX_PENDING {
            let oldest = pending.iter().min_by_key(|(_, item)| item.issued).map(|(s, _)| s.clone());
            oldest.map(|s| pending.remove(&s));
        }
        pending.insert(state.clone(), Pending { issued: now, local_user_id });
        state
    }

    /// Local user id once for each unexpired state this process issued.
    /// `None` means this sign-in is enrolling an AniList account.
    pub fn consume(&self, state: &str) -> Option<Option<i64>> {
        let mut pending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        pending.remove(state).filter(|item| item.issued.elapsed() < TTL).map(|item| item.local_user_id)
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

pub fn random_hex<const N: usize>() -> String {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("OS random source unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_single_use_and_bounded() {
        let states = OAuthStates::default();
        let first = states.issue(Some(7));
        assert_eq!(first.len(), 64);
        assert_eq!(states.consume(&first), Some(Some(7)));
        assert!(states.consume(&first).is_none() && states.consume("made-up").is_none());
        for _ in 0..MAX_PENDING * 2 {
            states.issue(None);
        }
        assert_eq!(states.0.lock().unwrap().len(), MAX_PENDING);
    }
}
