use crate::errors::ContractError;
use crate::storage::{extend_instance_ttl, extend_persistent_ttl, DataKey, SessionKey};
use soroban_sdk::{Address, Bytes, Env, Vec};

pub fn create_session_key(
    env: &Env,
    wallet: Address,
    session_id: Bytes,
    public_key: Bytes,
    scope: Vec<Address>,
    expiry: u64,
) -> Result<(), ContractError> {
    if session_id.is_empty() || expiry <= env.ledger().timestamp() {
        return Err(ContractError::InvalidInput);
    }
    if public_key.len() != 65 || public_key.get(0) != Some(0x04) {
        return Err(ContractError::InvalidPublicKey);
    }

    extend_instance_ttl(env);

    let key = DataKey::SessionKey(wallet, session_id);
    let session = SessionKey {
        public_key,
        scope,
        expiry,
    };

    env.storage().persistent().set(&key, &session);
    extend_persistent_ttl(env, &key);

    Ok(())
}

pub fn revoke_session_key(
    env: &Env,
    wallet: Address,
    session_id: Bytes,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);

    let key = DataKey::SessionKey(wallet, session_id);
    env.storage().persistent().remove(&key);

    Ok(())
}

pub fn get_session(
    env: &Env,
    wallet: Address,
    session_id: Bytes,
) -> Result<SessionKey, ContractError> {
    extend_instance_ttl(env);

    let key = DataKey::SessionKey(wallet, session_id);
    let session: SessionKey = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(ContractError::SessionKeyRevoked)?;

    let current_time = env.ledger().timestamp();
    if current_time > session.expiry {
        return Err(ContractError::SessionKeyExpired);
    }

    Ok(session)
}
