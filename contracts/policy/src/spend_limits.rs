use crate::errors::ContractError;
use crate::storage::{extend_instance_ttl, extend_persistent_ttl, DataKey, SpendLimit};
use soroban_sdk::{Address, Env};

pub const MIN_WINDOW_SECS: u64 = 60;

pub fn set_spend_limit(
    env: &Env,
    wallet: Address,
    token: Address,
    amount: i128,
    window_secs: u64,
) -> Result<(), ContractError> {
    if amount <= 0 || window_secs < MIN_WINDOW_SECS {
        return Err(ContractError::InvalidInput);
    }

    extend_instance_ttl(env);

    let key = DataKey::SpendLimit(wallet, token);
    let limit = SpendLimit {
        amount,
        window_secs,
        current_accumulated: 0,
        current_window_start: env.ledger().timestamp(),
    };

    env.storage().persistent().set(&key, &limit);
    extend_persistent_ttl(env, &key);

    Ok(())
}

pub fn remove_spend_limit(env: &Env, wallet: Address, token: Address) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    let key = DataKey::SpendLimit(wallet, token);
    env.storage().persistent().remove(&key);
    Ok(())
}

pub fn check_spend(
    env: &Env,
    wallet: Address,
    token: Address,
    spend_amount: i128,
) -> Result<(), ContractError> {
    if spend_amount <= 0 {
        return Err(ContractError::InvalidInput);
    }

    extend_instance_ttl(env);

    let key = DataKey::SpendLimit(wallet, token);
    if let Some(mut limit) = env.storage().persistent().get::<_, SpendLimit>(&key) {
        let current_time = env.ledger().timestamp();

        // Reset window if it has elapsed
        if current_time >= limit.current_window_start.saturating_add(limit.window_secs) {
            limit.current_window_start = current_time;
            limit.current_accumulated = 0;
        }

        let new_accumulated = limit
            .current_accumulated
            .checked_add(spend_amount)
            .ok_or(ContractError::SpendLimitExceeded)?;
        if new_accumulated > limit.amount {
            return Err(ContractError::SpendLimitExceeded);
        }

        limit.current_accumulated = new_accumulated;
        env.storage().persistent().set(&key, &limit);
        extend_persistent_ttl(env, &key);
    }

    Ok(())
}

pub fn get_spend_limit(env: &Env, wallet: Address, token: Address) -> Option<SpendLimit> {
    extend_instance_ttl(env);
    let key = DataKey::SpendLimit(wallet, token);
    env.storage().persistent().get(&key)
}
