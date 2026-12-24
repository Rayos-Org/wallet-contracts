use crate::errors::ContractError;
use crate::storage::{extend_instance_ttl, extend_persistent_ttl, DataKey};
use soroban_sdk::{Address, Env};

pub fn set_allow_list(
    env: &Env,
    wallet: Address,
    target: Address,
    allowed: bool,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    let key = DataKey::AllowList(wallet, target);
    if allowed {
        env.storage().persistent().set(&key, &true);
        extend_persistent_ttl(env, &key);
    } else {
        env.storage().persistent().remove(&key);
    }
    Ok(())
}

pub fn set_allow_list_enabled(
    env: &Env,
    wallet: Address,
    enabled: bool,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    let key = DataKey::AllowListEnabled(wallet);
    env.storage().persistent().set(&key, &enabled);
    extend_persistent_ttl(env, &key);
    Ok(())
}

pub fn is_allow_list_enabled(env: &Env, wallet: Address) -> bool {
    extend_instance_ttl(env);
    env.storage()
        .persistent()
        .get(&DataKey::AllowListEnabled(wallet))
        .unwrap_or(false)
}

pub fn is_allow_listed(env: &Env, wallet: Address, target: Address) -> bool {
    extend_instance_ttl(env);
    env.storage()
        .persistent()
        .get(&DataKey::AllowList(wallet, target))
        .unwrap_or(false)
}

pub fn check_allow_list(env: &Env, wallet: Address, target: Address) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    if is_allow_list_enabled(env, wallet.clone()) && !is_allow_listed(env, wallet, target) {
        return Err(ContractError::NotAllowListed);
    }
    Ok(())
}
