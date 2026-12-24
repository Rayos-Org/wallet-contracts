use crate::errors::ContractError;
use crate::storage::{
    extend_instance_ttl, extend_persistent_ttl, DataKey, ProposalStatus, RecoveryProposal,
};
use soroban_sdk::{Address, Bytes, Env, IntoVal, Symbol, Vec};

pub const MAX_GUARDIANS: u32 = 10;
pub const MIN_TIMELOCK_SECS: u64 = 60;
pub const MAX_TIMELOCK_SECS: u64 = 30 * 86_400; // 30 days
pub const DEFAULT_TIMELOCK_SECS: u64 = 172_800; // 48 hours
pub const DEFAULT_THRESHOLD: u32 = 2;

fn is_valid_p256_public_key(public_key: &Bytes) -> bool {
    public_key.len() == 65 && public_key.get(0) == Some(0x04)
}

pub fn get_guardians(env: &Env, wallet: Address) -> Vec<Address> {
    extend_instance_ttl(env);
    let list_key = DataKey::GuardianList(wallet);
    env.storage()
        .persistent()
        .get(&list_key)
        .unwrap_or_else(|| Vec::new(env))
}

pub fn add_guardian(env: &Env, wallet: Address, guardian: Address) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    wallet.require_auth();

    if guardian == wallet {
        return Err(ContractError::InvalidGuardian);
    }

    let guardian_key = DataKey::Guardian(wallet.clone(), guardian.clone());
    if env.storage().persistent().has(&guardian_key) {
        return Err(ContractError::GuardianAlreadyExists);
    }

    let list_key = DataKey::GuardianList(wallet);
    let mut guardians: Vec<Address> = env
        .storage()
        .persistent()
        .get(&list_key)
        .unwrap_or_else(|| Vec::new(env));

    if guardians.len() >= MAX_GUARDIANS {
        return Err(ContractError::TooManyGuardians);
    }

    guardians.push_back(guardian);
    env.storage().persistent().set(&guardian_key, &true);
    env.storage().persistent().set(&list_key, &guardians);
    extend_persistent_ttl(env, &guardian_key);
    extend_persistent_ttl(env, &list_key);

    Ok(())
}

pub fn remove_guardian(env: &Env, wallet: Address, guardian: Address) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    wallet.require_auth();

    let guardian_key = DataKey::Guardian(wallet.clone(), guardian.clone());
    if !env.storage().persistent().has(&guardian_key) {
        return Err(ContractError::InvalidGuardian);
    }

    let list_key = DataKey::GuardianList(wallet.clone());
    let guardians: Vec<Address> = env
        .storage()
        .persistent()
        .get(&list_key)
        .unwrap_or_else(|| Vec::new(env));

    let mut updated = Vec::new(env);
    for g in guardians.iter() {
        if g != guardian {
            updated.push_back(g);
        }
    }

    let threshold_key = DataKey::RecoveryThreshold(wallet);
    if let Some(current_threshold) = env.storage().persistent().get::<_, u32>(&threshold_key) {
        if updated.is_empty() {
            env.storage().persistent().remove(&threshold_key);
        } else if current_threshold > updated.len() {
            return Err(ContractError::InvalidThreshold);
        }
    }

    env.storage().persistent().remove(&guardian_key);
    env.storage().persistent().set(&list_key, &updated);
    extend_persistent_ttl(env, &list_key);

    Ok(())
}

pub fn is_guardian(env: &Env, wallet: Address, guardian: Address) -> bool {
    extend_instance_ttl(env);
    env.storage()
        .persistent()
        .has(&DataKey::Guardian(wallet, guardian))
}

pub fn set_recovery_threshold(
    env: &Env,
    wallet: Address,
    threshold: u32,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    wallet.require_auth();

    let guardians = get_guardians(env, wallet.clone());
    if threshold == 0 || threshold > guardians.len() {
        return Err(ContractError::InvalidThreshold);
    }

    let key = DataKey::RecoveryThreshold(wallet);
    env.storage().persistent().set(&key, &threshold);
    extend_persistent_ttl(env, &key);
    Ok(())
}

pub fn get_recovery_threshold(env: &Env, wallet: Address) -> u32 {
    extend_instance_ttl(env);
    env.storage()
        .persistent()
        .get(&DataKey::RecoveryThreshold(wallet))
        .unwrap_or(DEFAULT_THRESHOLD)
}

pub fn set_recovery_timelock(
    env: &Env,
    wallet: Address,
    delay_secs: u64,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    wallet.require_auth();

    if !(MIN_TIMELOCK_SECS..=MAX_TIMELOCK_SECS).contains(&delay_secs) {
        return Err(ContractError::InvalidTimelock);
    }

    let key = DataKey::RecoveryTimelock(wallet);
    env.storage().persistent().set(&key, &delay_secs);
    extend_persistent_ttl(env, &key);
    Ok(())
}

pub fn get_recovery_timelock(env: &Env, wallet: Address) -> u64 {
    extend_instance_ttl(env);
    env.storage()
        .persistent()
        .get(&DataKey::RecoveryTimelock(wallet))
        .unwrap_or(DEFAULT_TIMELOCK_SECS)
}

pub fn propose_recovery(
    env: &Env,
    wallet: Address,
    caller: Address,
    new_credential_id: Bytes,
    new_public_key: Bytes,
) -> Result<u64, ContractError> {
    extend_instance_ttl(env);
    caller.require_auth();

    if new_credential_id.is_empty() {
        return Err(ContractError::InvalidInput);
    }
    if !is_valid_p256_public_key(&new_public_key) {
        return Err(ContractError::InvalidPublicKey);
    }
    if !is_guardian(env, wallet.clone(), caller.clone()) {
        return Err(ContractError::InvalidGuardian);
    }

    let counter_key = DataKey::ProposalCounter(wallet.clone());
    let mut proposal_id: u64 = env.storage().persistent().get(&counter_key).unwrap_or(0);
    proposal_id += 1;
    env.storage().persistent().set(&counter_key, &proposal_id);
    extend_persistent_ttl(env, &counter_key);

    let timelock: u64 = env
        .storage()
        .persistent()
        .get(&DataKey::RecoveryTimelock(wallet.clone()))
        .unwrap_or(DEFAULT_TIMELOCK_SECS);
    let execute_after = env.ledger().timestamp().saturating_add(timelock);

    let mut approvals = Vec::new(env);
    approvals.push_back(caller);

    let proposal = RecoveryProposal {
        new_credential_id,
        new_public_key,
        approvals,
        status: ProposalStatus::Active,
        execute_after,
    };

    let proposal_key = DataKey::RecoveryProposal(wallet, proposal_id);
    env.storage().persistent().set(&proposal_key, &proposal);
    extend_persistent_ttl(env, &proposal_key);
    Ok(proposal_id)
}

pub fn approve_recovery(
    env: &Env,
    wallet: Address,
    caller: Address,
    proposal_id: u64,
) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    caller.require_auth();

    if !is_guardian(env, wallet.clone(), caller.clone()) {
        return Err(ContractError::InvalidGuardian);
    }

    let key = DataKey::RecoveryProposal(wallet, proposal_id);
    let mut proposal: RecoveryProposal = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(ContractError::ProposalNotFound)?;

    if proposal.status != ProposalStatus::Active {
        return Err(ContractError::ProposalNotActive);
    }

    if proposal.approvals.contains(caller.clone()) {
        return Err(ContractError::AlreadyApproved);
    }

    proposal.approvals.push_back(caller);
    env.storage().persistent().set(&key, &proposal);
    extend_persistent_ttl(env, &key);

    Ok(())
}

pub fn execute_recovery(env: &Env, wallet: Address, proposal_id: u64) -> Result<(), ContractError> {
    extend_instance_ttl(env);

    let key = DataKey::RecoveryProposal(wallet.clone(), proposal_id);
    let mut proposal: RecoveryProposal = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(ContractError::ProposalNotFound)?;

    if proposal.status != ProposalStatus::Active {
        return Err(ContractError::ProposalNotActive);
    }

    let threshold: u32 = env
        .storage()
        .persistent()
        .get(&DataKey::RecoveryThreshold(wallet.clone()))
        .unwrap_or(DEFAULT_THRESHOLD);

    // Count only approvals from addresses that are currently active guardians.
    let mut valid_approvals: u32 = 0;
    for approver in proposal.approvals.iter() {
        if is_guardian(env, wallet.clone(), approver) {
            valid_approvals += 1;
        }
    }

    if threshold == 0 || valid_approvals < threshold {
        return Err(ContractError::NotEnoughApprovals);
    }

    if env.ledger().timestamp() < proposal.execute_after {
        return Err(ContractError::TimelockNotExpired);
    }

    proposal.status = ProposalStatus::Executed;
    env.storage().persistent().set(&key, &proposal);
    extend_persistent_ttl(env, &key);

    env.invoke_contract::<()>(
        &wallet,
        &Symbol::new(env, "recover_signer"),
        (
            proposal.new_credential_id.clone(),
            proposal.new_public_key.clone(),
        )
            .into_val(env),
    );

    Ok(())
}

pub fn cancel_recovery(env: &Env, wallet: Address, proposal_id: u64) -> Result<(), ContractError> {
    extend_instance_ttl(env);
    wallet.require_auth();

    let key = DataKey::RecoveryProposal(wallet, proposal_id);
    let mut proposal: RecoveryProposal = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(ContractError::ProposalNotFound)?;

    if proposal.status != ProposalStatus::Active {
        return Err(ContractError::ProposalNotActive);
    }

    proposal.status = ProposalStatus::Cancelled;
    env.storage().persistent().set(&key, &proposal);
    extend_persistent_ttl(env, &key);

    Ok(())
}

pub fn get_recovery_status(
    env: &Env,
    wallet: Address,
    proposal_id: u64,
) -> Option<RecoveryProposal> {
    extend_instance_ttl(env);
    let key = DataKey::RecoveryProposal(wallet, proposal_id);
    env.storage().persistent().get(&key)
}
