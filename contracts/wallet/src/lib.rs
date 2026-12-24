#![no_std]

use soroban_sdk::{
    auth::{Context, ContractContext, CustomAccountInterface},
    contract, contractimpl,
    crypto::Hash,
    symbol_short, Address, Bytes, Env, IntoVal, Map, Symbol, TryFromVal, Vec,
};

mod auth;
mod errors;
mod signers;
mod storage;

#[cfg(test)]
mod test;

use auth::{verify_signature, WebAuthnSignature};
use errors::ContractError;
use storage::{extend_instance_ttl, DataKey};

#[contract]
pub struct WalletContract;

fn extract_spend_amount(
    env: &Env,
    caller: &Address,
    ctx: &ContractContext,
) -> Result<Option<i128>, ContractError> {
    if ctx.fn_name == symbol_short!("transfer") && ctx.args.len() == 3 {
        let from = Address::try_from_val(env, &ctx.args.get(0).unwrap())
            .map_err(|_| ContractError::InvalidInput)?;
        if from == *caller {
            let amount = i128::try_from_val(env, &ctx.args.get(2).unwrap())
                .map_err(|_| ContractError::InvalidInput)?;
            if amount <= 0 {
                return Err(ContractError::InvalidInput);
            }
            return Ok(Some(amount));
        }
    } else if ctx.fn_name == Symbol::new(env, "transfer_from") && ctx.args.len() == 4 {
        let spender = Address::try_from_val(env, &ctx.args.get(0).unwrap())
            .map_err(|_| ContractError::InvalidInput)?;
        let from = Address::try_from_val(env, &ctx.args.get(1).unwrap())
            .map_err(|_| ContractError::InvalidInput)?;
        if spender == *caller || from == *caller {
            let amount = i128::try_from_val(env, &ctx.args.get(3).unwrap())
                .map_err(|_| ContractError::InvalidInput)?;
            if amount <= 0 {
                return Err(ContractError::InvalidInput);
            }
            return Ok(Some(amount));
        }
    } else if ctx.fn_name == symbol_short!("approve") && ctx.args.len() == 4 {
        let from = Address::try_from_val(env, &ctx.args.get(0).unwrap())
            .map_err(|_| ContractError::InvalidInput)?;
        if from == *caller {
            let amount = i128::try_from_val(env, &ctx.args.get(2).unwrap())
                .map_err(|_| ContractError::InvalidInput)?;
            if amount < 0 {
                return Err(ContractError::InvalidInput);
            }
            // Allow setting allowance to 0 (revocation) without consuming spend limit.
            if amount > 0 {
                return Ok(Some(amount));
            }
        }
    } else if ctx.fn_name == symbol_short!("burn") && ctx.args.len() == 2 {
        let from = Address::try_from_val(env, &ctx.args.get(0).unwrap())
            .map_err(|_| ContractError::InvalidInput)?;
        if from == *caller {
            let amount = i128::try_from_val(env, &ctx.args.get(1).unwrap())
                .map_err(|_| ContractError::InvalidInput)?;
            if amount <= 0 {
                return Err(ContractError::InvalidInput);
            }
            return Ok(Some(amount));
        }
    }

    Ok(None)
}

#[contractimpl]
impl CustomAccountInterface for WalletContract {
    type Signature = WebAuthnSignature;
    type Error = ContractError;

    #[allow(non_snake_case)]
    fn __check_auth(
        env: Env,
        signature_payload: Hash<32>,
        signature: WebAuthnSignature,
        auth_contexts: Vec<Context>,
    ) -> Result<(), ContractError> {
        extend_instance_ttl(&env);
        verify_signature(&env, &signature_payload, &signature)?;

        if let Some(policy_address) = env
            .storage()
            .instance()
            .get::<_, Address>(&DataKey::PolicyAddress)
        {
            let caller = env.current_contract_address();
            for context in auth_contexts.iter() {
                if let Context::Contract(contract_ctx) = context {
                    // Self-calls and direct policy calls remain available so the owner
                    // cannot be locked out of signer rotation or policy management.
                    if contract_ctx.contract != caller && contract_ctx.contract != policy_address {
                        let allow_res = env.try_invoke_contract::<(), soroban_sdk::Error>(
                            &policy_address,
                            &Symbol::new(&env, "check_allow_list"),
                            soroban_sdk::vec![
                                &env,
                                caller.to_val(),
                                contract_ctx.contract.to_val()
                            ],
                        );
                        match allow_res {
                            Ok(Ok(())) => {}
                            _ => return Err(ContractError::PolicyCallFailed),
                        }
                    }

                    if let Some(amount) = extract_spend_amount(&env, &caller, &contract_ctx)? {
                        let spend_res = env.try_invoke_contract::<(), soroban_sdk::Error>(
                            &policy_address,
                            &Symbol::new(&env, "check_spend"),
                            soroban_sdk::vec![
                                &env,
                                caller.to_val(),
                                contract_ctx.contract.to_val(),
                                amount.into_val(&env)
                            ],
                        );
                        match spend_res {
                            Ok(Ok(())) => {}
                            _ => return Err(ContractError::PolicyCallFailed),
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[contractimpl]
impl WalletContract {
    pub fn init(
        env: Env,
        credential_id: Bytes,
        public_key: Bytes,
        policy: Option<Address>,
    ) -> Result<(), ContractError> {
        if env.storage().instance().has(&DataKey::Signers) {
            return Err(ContractError::AlreadyInitialized);
        }
        signers::add_signer(&env, credential_id, public_key)?;
        if let Some(policy_addr) = policy {
            env.storage()
                .instance()
                .set(&DataKey::PolicyAddress, &policy_addr);
        }
        Ok(())
    }

    pub fn add_signer(
        env: Env,
        credential_id: Bytes,
        public_key: Bytes,
    ) -> Result<(), ContractError> {
        env.current_contract_address().require_auth();
        signers::add_signer(&env, credential_id, public_key)
    }

    pub fn remove_signer(env: Env, credential_id: Bytes) -> Result<(), ContractError> {
        env.current_contract_address().require_auth();
        signers::remove_signer(&env, credential_id)
    }

    pub fn recover_signer(
        env: Env,
        credential_id: Bytes,
        public_key: Bytes,
    ) -> Result<(), ContractError> {
        let policy_address: Address = env
            .storage()
            .instance()
            .get(&DataKey::PolicyAddress)
            .ok_or(ContractError::Unauthorized)?;

        policy_address.require_auth();

        signers::add_signer(&env, credential_id, public_key)
    }

    pub fn set_policy(env: Env, policy: Address) -> Result<(), ContractError> {
        env.current_contract_address().require_auth();
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .set(&DataKey::PolicyAddress, &policy);
        Ok(())
    }

    pub fn get_policy(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PolicyAddress)
    }

    pub fn get_signers(env: Env) -> Map<Bytes, Bytes> {
        signers::get_signers(&env)
    }
}
