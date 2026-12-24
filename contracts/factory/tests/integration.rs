#![cfg(test)]

use factory::{FactoryContract, FactoryContractClient};
use policy::{PolicyContract, PolicyContractClient};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    Address, Bytes, BytesN, Env,
};

mod wallet_wasm {
    #[allow(unused_imports)]
    use soroban_sdk::auth::Context;
    soroban_sdk::contractimport!(file = "../../target/wasm32v1-none/release/wallet.wasm");
}

#[test]
fn test_factory_deploys_wallet_with_bound_policy_and_recovers() {
    let env = Env::default();
    env.mock_all_auths();

    // 1. Upload compiled wallet.wasm and register Policy + Factory
    let wasm_hash = env.deployer().upload_contract_wasm(wallet_wasm::WASM);
    let policy_id = env.register(PolicyContract, ());
    let policy = PolicyContractClient::new(&env, &policy_id);
    policy.init(&Address::generate(&env));

    let factory_id = env.register(FactoryContract, ());
    let factory = FactoryContractClient::new(&env, &factory_id);
    factory.init(&wasm_hash, &Some(policy_id.clone()));

    // 2. Predict and deploy deterministic wallet
    let salt = BytesN::from_array(&env, &[7u8; 32]);
    let predicted = factory.predict_address(&salt);

    let cred_id = Bytes::from_slice(&env, b"cred1");
    let mut pk_bytes = [0x11u8; 65];
    pk_bytes[0] = 0x04;
    let pub_key = Bytes::from_slice(&env, &pk_bytes);

    let wallet_addr = factory.deploy_wallet(&salt, &cred_id, &pub_key);
    assert_eq!(wallet_addr, predicted);

    // 3. Verify wallet is automatically bound to PolicyContract
    let wallet = wallet_wasm::Client::new(&env, &wallet_addr);
    assert_eq!(wallet.get_policy(), Some(policy_id.clone()));
    assert_eq!(wallet.get_signers().len(), 1);

    // 4. Verify guardian recovery via PolicyContract works on the factory-deployed wallet
    let g1 = Address::generate(&env);
    let g2 = Address::generate(&env);
    policy.add_guardian(&wallet_addr, &g1);
    policy.add_guardian(&wallet_addr, &g2);
    policy.set_recovery_threshold(&wallet_addr, &2);
    policy.set_recovery_timelock(&wallet_addr, &60);

    let new_cred = Bytes::from_slice(&env, b"cred2");
    let mut new_pk_bytes = [0x22u8; 65];
    new_pk_bytes[0] = 0x04;
    let new_pub = Bytes::from_slice(&env, &new_pk_bytes);

    let prop_id = policy.propose_recovery(&wallet_addr, &g1, &new_cred, &new_pub);
    policy.approve_recovery(&wallet_addr, &g2, &prop_id);

    // Advance past timelock via env ledger snapshot
    env.ledger().with_mut(|li| {
        li.timestamp += 61;
    });

    policy.execute_recovery(&wallet_addr, &prop_id);
    assert!(wallet.get_signers().contains_key(new_cred));
}
