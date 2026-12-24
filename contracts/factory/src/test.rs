#![cfg(test)]

use crate::storage::ContractError;
use crate::{FactoryContract, FactoryContractClient};
use soroban_sdk::{testutils::Address as _, Address, Bytes, BytesN, Env};

#[test]
fn test_factory_init_guards_and_predict() {
    let env = Env::default();
    env.mock_all_auths();

    let factory_id = env.register(FactoryContract, ());
    let factory_client = FactoryContractClient::new(&env, &factory_id);

    let wasm_hash = BytesN::from_array(&env, &[1; 32]);
    let policy_id = Address::generate(&env);

    // Deploying before init must fail
    let salt = BytesN::from_array(&env, &[2; 32]);
    let cred = Bytes::from_slice(&env, b"cred1");
    let mut pk_raw = [0xAA; 65];
    pk_raw[0] = 0x04;
    let pk = Bytes::from_slice(&env, &pk_raw);

    assert_eq!(
        factory_client.try_deploy_wallet(&salt, &cred, &pk),
        Err(Ok(ContractError::NotInitialized))
    );

    factory_client.init(&wasm_hash, &Some(policy_id.clone()));
    assert_eq!(factory_client.get_policy(), Some(policy_id.clone()));
    assert_eq!(factory_client.get_wasm_hash(), Some(wasm_hash.clone()));

    // Second init call must fail (no hijack)
    assert_eq!(
        factory_client.try_init(&BytesN::from_array(&env, &[9; 32]), &None),
        Err(Ok(ContractError::AlreadyInitialized))
    );

    let predicted1 = factory_client.predict_address(&salt);
    let predicted2 = factory_client.predict_address(&salt);
    assert_eq!(predicted1, predicted2);
}
