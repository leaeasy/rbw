//! Convenience-grade, machine-bound storage within the PIN state file.

pub fn retrieve_local_secret() -> anyhow::Result<crate::locked::Vec> {
    let state = crate::pin::flow::load_pin_state()?;
    retrieve_from_state(&state)
}

pub fn retrieve_from_state(
    state: &crate::pin::backend::PinState,
) -> anyhow::Result<crate::locked::Vec> {
    let stored = state.stored_pin().ok_or_else(|| {
        anyhow::anyhow!("plain backend is missing its encrypted PIN")
    })?;
    let (_, secret) = crate::pin::crypto::decrypt_stored_pin(stored)?;
    Ok(secret)
}
