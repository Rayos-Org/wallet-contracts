#![no_std]

use soroban_sdk::{contract, contractimpl, Address, Bytes, BytesN, Env, IntoVal, Symbol};

mod storage;

#[cfg(test)]
mod test;

use storage::{extend_instance_ttl, ContractError, DataKey};

#[contract]
pub struct FactoryContract;

#[contractimpl]
impl FactoryContract {
    pub fn init(
        env: Env,
        wasm_hash: BytesN<32>,
        policy: Option<Address>,
    ) -> Result<(), ContractError> {
        if env.storage().instance().has(&DataKey::WasmHash) {
            return Err(ContractError::AlreadyInitialized);
        }
        extend_instance_ttl(&env);
        env.storage().instance().set(&DataKey::WasmHash, &wasm_hash);
        if let Some(policy_addr) = policy {
            env.storage()
                .instance()
                .set(&DataKey::PolicyAddress, &policy_addr);
        }
        Ok(())
    }

    pub fn deploy_wallet(
        env: Env,
        salt: BytesN<32>,
        credential_id: Bytes,
        public_key: Bytes,
    ) -> Result<Address, ContractError> {
        extend_instance_ttl(&env);

        let wasm_hash: BytesN<32> = env
            .storage()
            .instance()
            .get(&DataKey::WasmHash)
            .ok_or(ContractError::NotInitialized)?;
        let policy: Option<Address> = env.storage().instance().get(&DataKey::PolicyAddress);

        // Deploy the wallet contract deterministically
        let deployer = env.deployer().with_current_contract(salt);
        #[allow(deprecated)]
        let wallet_address = deployer.deploy(wasm_hash);

        // Invoke `init` on the deployed wallet, binding the policy module atomically
        env.invoke_contract::<()>(
            &wallet_address,
            &Symbol::new(&env, "init"),
            (credential_id, public_key, policy).into_val(&env),
        );

        Ok(wallet_address)
    }

    pub fn predict_address(env: Env, salt: BytesN<32>) -> Address {
        env.deployer()
            .with_current_contract(salt)
            .deployed_address()
    }

    pub fn get_policy(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PolicyAddress)
    }

    pub fn get_wasm_hash(env: Env) -> Option<BytesN<32>> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::WasmHash)
    }
}
