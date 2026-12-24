#![cfg(test)]

use crate::{ContractError, PolicyContract, PolicyContractClient};
use soroban_sdk::{
    testutils::{Address as _, Ledger, MockAuth, MockAuthInvoke},
    Address, Bytes, Env, IntoVal, Vec,
};

fn valid_pubkey(env: &Env, fill: u8) -> Bytes {
    let mut raw = [fill; 65];
    raw[0] = 0x04;
    Bytes::from_slice(env, &raw)
}

#[test]
fn test_init_cannot_be_called_twice() {
    let env = Env::default();
    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);
    let owner = Address::generate(&env);

    client.init(&owner);
    let second = client.try_init(&Address::generate(&env));
    assert_eq!(second, Err(Ok(ContractError::AlreadyInitialized)));
}

#[test]
fn test_spend_limits_positive_negative_and_isolation() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);

    let wallet_a = Address::generate(&env);
    let wallet_b = Address::generate(&env);
    let token_x = Address::generate(&env);
    let token_y = Address::generate(&env);

    // Invalid inputs
    assert_eq!(
        client.try_set_spend_limit(&wallet_a, &token_x, &0, &3600),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_set_spend_limit(&wallet_a, &token_x, &-100, &3600),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_set_spend_limit(&wallet_a, &token_x, &1000, &59),
        Err(Ok(ContractError::InvalidInput))
    );

    client.set_spend_limit(&wallet_a, &token_x, &1000, &3600);

    // Negative/zero spend rejected
    assert_eq!(
        client.try_check_spend(&wallet_a, &token_x, &0),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_check_spend(&wallet_a, &token_x, &-50),
        Err(Ok(ContractError::InvalidInput))
    );

    // Under & exact limit
    client.check_spend(&wallet_a, &token_x, &600);
    client.check_spend(&wallet_a, &token_x, &400);

    // Exceeds limit
    assert_eq!(
        client.try_check_spend(&wallet_a, &token_x, &1),
        Err(Ok(ContractError::SpendLimitExceeded))
    );

    // Wallet B and Token Y remain unaffected
    client.check_spend(&wallet_b, &token_x, &50_000);
    client.check_spend(&wallet_a, &token_y, &50_000);

    // Overflow protection
    assert_eq!(
        client.try_check_spend(&wallet_a, &token_x, &i128::MAX),
        Err(Ok(ContractError::SpendLimitExceeded))
    );

    // Advance ledger past window_secs -> window resets
    env.ledger().with_mut(|li| {
        li.timestamp += 3600;
    });
    client.check_spend(&wallet_a, &token_x, &1000);
    assert_eq!(
        client.try_check_spend(&wallet_a, &token_x, &1),
        Err(Ok(ContractError::SpendLimitExceeded))
    );

    // Removing spend limit lifts the cap
    client.remove_spend_limit(&wallet_a, &token_x);
    assert!(client.get_spend_limit(&wallet_a, &token_x).is_none());
    client.check_spend(&wallet_a, &token_x, &99_999);
}

#[test]
fn test_check_spend_and_set_spend_limit_require_wallet_auth() {
    let env = Env::default();
    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);

    let wallet = Address::generate(&env);
    let attacker = Address::generate(&env);
    let token = Address::generate(&env);

    // Attacker trying to set spend limit for wallet fails auth
    let res = client
        .mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "set_spend_limit",
                args: (wallet.clone(), token.clone(), 100i128, 3600u64).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_set_spend_limit(&wallet, &token, &100, &3600);
    assert!(res.is_err());

    // Calling check_spend without wallet auth fails
    let res2 = client
        .mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "check_spend",
                args: (wallet.clone(), token.clone(), 10i128).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_check_spend(&wallet, &token, &10);
    assert!(res2.is_err());
}

#[test]
fn test_session_keys_per_wallet_expiry_and_revocation() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|li| {
        li.timestamp = 1_000;
    });

    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);

    let wallet_a = Address::generate(&env);
    let wallet_b = Address::generate(&env);
    let target = Address::generate(&env);
    let session_id = Bytes::from_slice(&env, b"sess1");
    let pk = valid_pubkey(&env, 0x11);
    let scope = Vec::from_array(&env, [target]);

    // Invalid inputs
    assert_eq!(
        client.try_create_session_key(&wallet_a, &Bytes::new(&env), &pk, &scope, &2_000),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_create_session_key(&wallet_a, &session_id, &pk, &scope, &1_000),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_create_session_key(
            &wallet_a,
            &session_id,
            &Bytes::from_slice(&env, &[1u8; 65]),
            &scope,
            &2_000
        ),
        Err(Ok(ContractError::InvalidPublicKey))
    );

    client.create_session_key(&wallet_a, &session_id, &pk, &scope, &2_000);
    let session = client.get_session(&wallet_a, &session_id);
    assert_eq!(session.public_key, pk);
    assert_eq!(session.expiry, 2_000);

    // Wallet B cannot access Wallet A's session
    assert_eq!(
        client.try_get_session(&wallet_b, &session_id),
        Err(Ok(ContractError::SessionKeyRevoked))
    );

    // Expiry check
    env.ledger().with_mut(|li| {
        li.timestamp = 2_001;
    });
    assert_eq!(
        client.try_get_session(&wallet_a, &session_id),
        Err(Ok(ContractError::SessionKeyExpired))
    );

    // Revocation
    client.revoke_session_key(&wallet_a, &session_id);
    assert_eq!(
        client.try_get_session(&wallet_a, &session_id),
        Err(Ok(ContractError::SessionKeyRevoked))
    );
}

#[test]
fn test_allow_list_per_wallet_isolation() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);

    let wallet_a = Address::generate(&env);
    let wallet_b = Address::generate(&env);
    let target = Address::generate(&env);
    let other_target = Address::generate(&env);

    // Disabled by default
    client.check_allow_list(&wallet_a, &target);

    client.set_allow_list_enabled(&wallet_a, &true);
    assert!(client.is_allow_list_enabled(&wallet_a));
    assert!(!client.is_allow_list_enabled(&wallet_b));

    // Wallet A blocks unlisted targets, Wallet B remains unrestricted
    assert_eq!(
        client.try_check_allow_list(&wallet_a, &target),
        Err(Ok(ContractError::NotAllowListed))
    );
    client.check_allow_list(&wallet_b, &target);

    client.set_allow_list(&wallet_a, &target, &true);
    assert!(client.is_allow_listed(&wallet_a, &target));
    client.check_allow_list(&wallet_a, &target);
    assert_eq!(
        client.try_check_allow_list(&wallet_a, &other_target),
        Err(Ok(ContractError::NotAllowListed))
    );

    // Removing from allow list blocks again
    client.set_allow_list(&wallet_a, &target, &false);
    assert_eq!(
        client.try_check_allow_list(&wallet_a, &target),
        Err(Ok(ContractError::NotAllowListed))
    );
}

#[test]
fn test_guardian_management_edge_and_negative_cases() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);

    let wallet = Address::generate(&env);
    let other_wallet = Address::generate(&env);
    let g1 = Address::generate(&env);
    let g2 = Address::generate(&env);
    let outsider = Address::generate(&env);

    // Cannot add self as guardian
    assert_eq!(
        client.try_add_guardian(&wallet, &wallet),
        Err(Ok(ContractError::InvalidGuardian))
    );

    client.add_guardian(&wallet, &g1);
    // Duplicate rejected
    assert_eq!(
        client.try_add_guardian(&wallet, &g1),
        Err(Ok(ContractError::GuardianAlreadyExists))
    );

    client.add_guardian(&wallet, &g2);
    assert_eq!(client.get_guardians(&wallet).len(), 2);

    // Threshold validation
    assert_eq!(
        client.try_set_recovery_threshold(&wallet, &0),
        Err(Ok(ContractError::InvalidThreshold))
    );
    assert_eq!(
        client.try_set_recovery_threshold(&wallet, &3),
        Err(Ok(ContractError::InvalidThreshold))
    );
    client.set_recovery_threshold(&wallet, &2);

    // Cannot remove guardian while threshold == 2 without lowering threshold first
    assert_eq!(
        client.try_remove_guardian(&wallet, &g2),
        Err(Ok(ContractError::InvalidThreshold))
    );

    // Removing non-existent guardian fails
    assert_eq!(
        client.try_remove_guardian(&wallet, &outsider),
        Err(Ok(ContractError::InvalidGuardian))
    );

    // Timelock validation
    assert_eq!(
        client.try_set_recovery_timelock(&wallet, &59),
        Err(Ok(ContractError::InvalidTimelock))
    );
    assert_eq!(
        client.try_set_recovery_timelock(&wallet, &(31 * 86_400)),
        Err(Ok(ContractError::InvalidTimelock))
    );
    client.set_recovery_timelock(&wallet, &120);
    assert_eq!(client.get_recovery_timelock(&wallet), 120);

    // Outsider & guardian of another wallet cannot propose recovery
    let new_cred = Bytes::from_slice(&env, b"new_cred");
    let new_pub = valid_pubkey(&env, 0x22);
    assert_eq!(
        client.try_propose_recovery(&wallet, &outsider, &new_cred, &new_pub),
        Err(Ok(ContractError::InvalidGuardian))
    );
    client.add_guardian(&other_wallet, &outsider);
    assert_eq!(
        client.try_propose_recovery(&wallet, &outsider, &new_cred, &new_pub),
        Err(Ok(ContractError::InvalidGuardian))
    );

    // Invalid credential/pubkey rejected
    assert_eq!(
        client.try_propose_recovery(&wallet, &g1, &Bytes::new(&env), &new_pub),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_propose_recovery(
            &wallet,
            &g1,
            &new_cred,
            &Bytes::from_slice(&env, &[0u8; 65])
        ),
        Err(Ok(ContractError::InvalidPublicKey))
    );

    // Propose -> double approve fails -> execute before threshold fails -> approve g2 -> execute before timelock fails
    let proposal_id = client.propose_recovery(&wallet, &g1, &new_cred, &new_pub);
    assert_eq!(
        client.try_approve_recovery(&wallet, &g1, &proposal_id),
        Err(Ok(ContractError::AlreadyApproved))
    );
    assert_eq!(
        client.try_approve_recovery(&wallet, &outsider, &proposal_id),
        Err(Ok(ContractError::InvalidGuardian))
    );
    assert_eq!(
        client.try_execute_recovery(&wallet, &proposal_id),
        Err(Ok(ContractError::NotEnoughApprovals))
    );

    client.approve_recovery(&wallet, &g2, &proposal_id);
    assert_eq!(
        client.try_execute_recovery(&wallet, &proposal_id),
        Err(Ok(ContractError::TimelockNotExpired))
    );

    // Cancel prevents further approvals or execution
    client.cancel_recovery(&wallet, &proposal_id);
    assert_eq!(
        client.try_cancel_recovery(&wallet, &proposal_id),
        Err(Ok(ContractError::ProposalNotActive))
    );
    assert_eq!(
        client.try_execute_recovery(&wallet, &proposal_id),
        Err(Ok(ContractError::ProposalNotActive))
    );
}

#[test]
fn test_guardian_cap_and_removed_guardian_vote_invalidated() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(PolicyContract, ());
    let client = PolicyContractClient::new(&env, &contract_id);
    let wallet = Address::generate(&env);

    let mut guardians = Vec::new(&env);
    for _ in 0..10 {
        let g = Address::generate(&env);
        client.add_guardian(&wallet, &g);
        guardians.push_back(g);
    }
    assert_eq!(
        client.try_add_guardian(&wallet, &Address::generate(&env)),
        Err(Ok(ContractError::TooManyGuardians))
    );

    // Set threshold = 2, g0 proposes, g1 approves, then owner removes g1 before execution
    client.set_recovery_threshold(&wallet, &2);
    client.set_recovery_timelock(&wallet, &60);
    let pid = client.propose_recovery(
        &wallet,
        &guardians.get(0).unwrap(),
        &Bytes::from_slice(&env, b"cred_x"),
        &valid_pubkey(&env, 0x33),
    );
    client.approve_recovery(&wallet, &guardians.get(1).unwrap(), &pid);
    client.remove_guardian(&wallet, &guardians.get(1).unwrap());

    env.ledger().with_mut(|li| {
        li.timestamp += 61;
    });

    // Only 1 active guardian approval remains -> must fail NotEnoughApprovals
    assert_eq!(
        client.try_execute_recovery(&wallet, &pid),
        Err(Ok(ContractError::NotEnoughApprovals))
    );
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(50))]
    #[test]
    fn test_spend_limits_fuzz(
        limit_amount in 1000i128..10_000,
        window_secs in 3600u64..86400,
        spend1 in 1i128..5000,
        spend2 in 1i128..5000
    ) {
        let env = Env::default();
        env.mock_all_auths();

        let contract_id = env.register(PolicyContract, ());
        let client = PolicyContractClient::new(&env, &contract_id);

        let wallet = Address::generate(&env);
        let token = Address::generate(&env);

        client.set_spend_limit(&wallet, &token, &limit_amount, &window_secs);

        let res1 = client.try_check_spend(&wallet, &token, &spend1);
        if spend1 > limit_amount {
            assert!(res1.is_err());
        } else {
            assert!(res1.is_ok());

            let res2 = client.try_check_spend(&wallet, &token, &spend2);
            if spend1 + spend2 > limit_amount {
                assert!(res2.is_err());
            } else {
                assert!(res2.is_ok());
            }
        }
    }
}
