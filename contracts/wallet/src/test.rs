#![cfg(test)]
extern crate std;

use crate::auth::WebAuthnSignature;
use crate::{ContractError, WalletContract, WalletContractClient};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use p256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
use policy::{PolicyContract, PolicyContractClient};
use sha2::{Digest, Sha256};
use soroban_sdk::{
    auth::{Context, ContractContext},
    symbol_short,
    testutils::{Address as _, Ledger, MockAuth, MockAuthInvoke},
    Address, Bytes, BytesN, Env, IntoVal, Map, Symbol, Val, Vec as SVec,
};

fn valid_pubkey(env: &Env, fill: u8) -> Bytes {
    let mut raw = [fill; 65];
    raw[0] = 0x04;
    Bytes::from_slice(env, &raw)
}

fn sign_payload_webauthn(
    env: &Env,
    signing_key: &SigningKey,
    credential_id: &Bytes,
    payload: &[u8; 32],
    flags_byte: u8,
    webauthn_type: &str,
) -> WebAuthnSignature {
    let challenge = URL_SAFE_NO_PAD.encode(payload);
    let client_data_json = std::format!(
        r#"{{"type":"{}","challenge":"{}","origin":"https://rayos-web.vercel.app","crossOrigin":false}}"#,
        webauthn_type,
        challenge
    );
    let mut authenticator_data = [0xABu8; 37];
    authenticator_data[32] = flags_byte;

    let cdj_hash = Sha256::digest(client_data_json.as_bytes());
    let mut msg = authenticator_data.to_vec();
    msg.extend_from_slice(&cdj_hash);
    let msg_hash = Sha256::digest(&msg);
    let sig: Signature = signing_key.sign_prehash(&msg_hash).unwrap();
    let sig = sig.normalize_s().unwrap_or(sig);

    WebAuthnSignature {
        credential_id: credential_id.clone(),
        authenticator_data: Bytes::from_slice(env, &authenticator_data),
        client_data_json: Bytes::from_slice(env, client_data_json.as_bytes()),
        signature: BytesN::from_array(env, &sig.to_bytes().into()),
    }
}

fn transfer_context(
    env: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> Context {
    Context::Contract(ContractContext {
        contract: token.clone(),
        fn_name: symbol_short!("transfer"),
        args: soroban_sdk::vec![env, from.to_val(), to.to_val(), amount.into_val(env)],
    })
}

#[test]
fn test_wallet_initialization_and_validation() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(WalletContract, ());
    let client = WalletContractClient::new(&env, &contract_id);

    let credential_id = Bytes::from_slice(&env, b"my_credential");
    let public_key = valid_pubkey(&env, 0x05);
    let policy_addr = Address::generate(&env);

    // Invalid credential_id / public key rejected
    assert_eq!(
        client.try_init(&Bytes::new(&env), &public_key, &None),
        Err(Ok(ContractError::InvalidInput))
    );
    assert_eq!(
        client.try_init(&credential_id, &Bytes::from_slice(&env, &[0u8; 65]), &None),
        Err(Ok(ContractError::InvalidPublicKey))
    );
    assert_eq!(
        client.try_init(&credential_id, &Bytes::from_slice(&env, &[4u8; 32]), &None),
        Err(Ok(ContractError::InvalidPublicKey))
    );

    // Initialize with policy
    client.init(&credential_id, &public_key, &Some(policy_addr.clone()));
    assert_eq!(client.get_policy(), Some(policy_addr));

    let signers = client.get_signers();
    assert_eq!(signers.len(), 1);
    assert_eq!(signers.get(credential_id.clone()).unwrap(), public_key);

    // Re-init fails
    assert_eq!(
        client.try_init(&credential_id, &public_key, &None),
        Err(Ok(ContractError::AlreadyInitialized))
    );
}

#[test]
fn test_add_remove_signer_edge_cases() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(WalletContract, ());
    let client = WalletContractClient::new(&env, &contract_id);

    let cred1 = Bytes::from_slice(&env, b"cred1");
    let pk1 = valid_pubkey(&env, 0x01);

    client.init(&cred1, &pk1, &None);

    // Cannot remove last signer
    assert_eq!(
        client.try_remove_signer(&cred1),
        Err(Ok(ContractError::CannotRemoveLastSigner))
    );

    // Duplicate signer fails
    assert_eq!(
        client.try_add_signer(&cred1, &pk1),
        Err(Ok(ContractError::SignerAlreadyExists))
    );

    // Remove unknown signer fails
    assert_eq!(
        client.try_remove_signer(&Bytes::from_slice(&env, b"missing")),
        Err(Ok(ContractError::SignerNotFound))
    );

    let cred2 = Bytes::from_slice(&env, b"cred2");
    let pk2 = valid_pubkey(&env, 0x02);
    client.add_signer(&cred2, &pk2);
    assert_eq!(client.get_signers().len(), 2);

    client.remove_signer(&cred1);
    assert_eq!(client.get_signers().len(), 1);
}

#[test]
fn test_recover_signer_unauthorized_without_policy_auth() {
    let env = Env::default();
    let contract_id = env.register(WalletContract, ());
    let client = WalletContractClient::new(&env, &contract_id);

    let cred1 = Bytes::from_slice(&env, b"cred1");
    let pk1 = valid_pubkey(&env, 0x01);
    client.init(&cred1, &pk1, &None);

    let cred2 = Bytes::from_slice(&env, b"cred2");
    let pk2 = valid_pubkey(&env, 0x02);

    // No policy configured -> Unauthorized
    assert_eq!(
        client.try_recover_signer(&cred2, &pk2),
        Err(Ok(ContractError::Unauthorized))
    );

    // Even when policy IS configured, an attacker cannot invoke recover_signer or set_policy
    let wallet2 = env.register(WalletContract, ());
    let client2 = WalletContractClient::new(&env, &wallet2);
    let policy_addr = Address::generate(&env);
    let attacker = Address::generate(&env);
    client2.init(&cred1, &pk1, &Some(policy_addr));

    let spoofed_recover = client2
        .mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &wallet2,
                fn_name: "recover_signer",
                args: (cred2.clone(), pk2.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_recover_signer(&cred2, &pk2);
    assert!(spoofed_recover.is_err());

    let spoofed_policy = client2
        .mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &wallet2,
                fn_name: "set_policy",
                args: (attacker.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_set_policy(&attacker);
    assert!(spoofed_policy.is_err());
}

#[test]
fn test_webauthn_negative_checks_and_raw_map_decoding() {
    let env = Env::default();
    let contract_id = env.register(WalletContract, ());
    let client = WalletContractClient::new(&env, &contract_id);

    let signing_key = SigningKey::from_bytes(&[0x42u8; 32].into()).unwrap();
    let pk_uncompressed = signing_key.verifying_key().to_encoded_point(false);
    let credential_id = Bytes::from_slice(&env, b"passkey-raw-id");
    client.init(
        &credential_id,
        &Bytes::from_slice(&env, pk_uncompressed.as_bytes()),
        &None,
    );

    let payload = [7u8; 32];
    let payload_bn = BytesN::from_array(&env, &payload);
    let contexts: SVec<Context> = SVec::new(&env);

    // 1. Valid signature succeeds
    let valid_sig = sign_payload_webauthn(
        &env,
        &signing_key,
        &credential_id,
        &payload,
        0x05,
        "webauthn.get",
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &payload_bn,
            valid_sig.clone().into_val(&env),
            &contexts,
        )
        .is_ok());

    // 2. Challenge mismatch rejected
    let other_payload = BytesN::from_array(&env, &[9u8; 32]);
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &other_payload,
            valid_sig.into_val(&env),
            &contexts,
        )
        .is_err());

    // 3. Wrong WebAuthn type ("webauthn.create") rejected
    let wrong_type_sig = sign_payload_webauthn(
        &env,
        &signing_key,
        &credential_id,
        &payload,
        0x05,
        "webauthn.create",
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &payload_bn,
            wrong_type_sig.into_val(&env),
            &contexts,
        )
        .is_err());

    // 4. User Present (UP) bit = 0 rejected
    let no_up_sig = sign_payload_webauthn(
        &env,
        &signing_key,
        &credential_id,
        &payload,
        0x00,
        "webauthn.get",
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &payload_bn,
            no_up_sig.into_val(&env),
            &contexts,
        )
        .is_err());

    // 5. Unknown credential rejected
    let unknown_sig = sign_payload_webauthn(
        &env,
        &signing_key,
        &Bytes::from_slice(&env, b"unknown-id"),
        &payload,
        0x05,
        "webauthn.get",
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &payload_bn,
            unknown_sig.into_val(&env),
            &contexts,
        )
        .is_err());

    // 6. Raw Map<Symbol, Val> decoding (JS SDK wire format)
    let sig_raw = sign_payload_webauthn(
        &env,
        &signing_key,
        &credential_id,
        &payload,
        0x05,
        "webauthn.get",
    );
    let mut map: Map<Symbol, Val> = Map::new(&env);
    map.set(
        Symbol::new(&env, "authenticator_data"),
        sig_raw.authenticator_data.into_val(&env),
    );
    map.set(
        Symbol::new(&env, "client_data_json"),
        sig_raw.client_data_json.into_val(&env),
    );
    map.set(
        Symbol::new(&env, "credential_id"),
        sig_raw.credential_id.into_val(&env),
    );
    map.set(
        Symbol::new(&env, "signature"),
        sig_raw.signature.into_val(&env),
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &contract_id,
            &payload_bn,
            map.into_val(&env),
            &contexts,
        )
        .is_ok());
}

#[test]
fn test_cross_contract_spend_limit_and_allow_list_enforcement() {
    let env = Env::default();
    env.mock_all_auths();

    let policy_id = env.register(PolicyContract, ());
    let policy_client = PolicyContractClient::new(&env, &policy_id);
    policy_client.init(&Address::generate(&env));

    let wallet_id = env.register(WalletContract, ());
    let wallet_client = WalletContractClient::new(&env, &wallet_id);

    let signing_key = SigningKey::from_bytes(&[0x55u8; 32].into()).unwrap();
    let pk = signing_key.verifying_key().to_encoded_point(false);
    let cred_id = Bytes::from_slice(&env, b"passkey-policy-test");

    wallet_client.init(
        &cred_id,
        &Bytes::from_slice(&env, pk.as_bytes()),
        &Some(policy_id.clone()),
    );

    let token_a = Address::generate(&env);
    let token_b = Address::generate(&env);
    let dest = Address::generate(&env);

    // Configure spend limit: 1000 per 3600s on token_a
    policy_client.set_spend_limit(&wallet_id, &token_a, &1000, &3600);

    let payload = [0x12u8; 32];
    let payload_bn = BytesN::from_array(&env, &payload);
    let sig = sign_payload_webauthn(&env, &signing_key, &cred_id, &payload, 0x05, "webauthn.get");

    // 1. Transfer 600 -> succeeds
    let ctx1 = SVec::from_array(
        &env,
        [transfer_context(&env, &token_a, &wallet_id, &dest, 600)],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &ctx1,
        )
        .is_ok());

    // 2. Transfer 400 (reaches 1000) -> succeeds
    let ctx2 = SVec::from_array(
        &env,
        [transfer_context(&env, &token_a, &wallet_id, &dest, 400)],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &ctx2,
        )
        .is_ok());

    // 3. Transfer 1 (1001 > 1000) -> REJECTED by PolicyContract inside __check_auth
    let ctx3 = SVec::from_array(
        &env,
        [transfer_context(&env, &token_a, &wallet_id, &dest, 1)],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &ctx3,
        )
        .is_err());

    // 4. Bypass attempt via `approve` > remaining limit -> REJECTED
    let approve_ctx = SVec::from_array(
        &env,
        [Context::Contract(ContractContext {
            contract: token_a.clone(),
            fn_name: symbol_short!("approve"),
            args: soroban_sdk::vec![
                &env,
                wallet_id.to_val(),
                dest.to_val(),
                500i128.into_val(&env),
                100u32.into_val(&env)
            ],
        })],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &approve_ctx,
        )
        .is_err());

    // 5. Revoking approval (amount == 0) -> ALLOWED even when cap is reached
    let revoke_ctx = SVec::from_array(
        &env,
        [Context::Contract(ContractContext {
            contract: token_a.clone(),
            fn_name: symbol_short!("approve"),
            args: soroban_sdk::vec![
                &env,
                wallet_id.to_val(),
                dest.to_val(),
                0i128.into_val(&env),
                100u32.into_val(&env)
            ],
        })],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &revoke_ctx,
        )
        .is_ok());

    // 5b. Negative transfer amount -> REJECTED inside __check_auth
    let neg_ctx = SVec::from_array(
        &env,
        [transfer_context(&env, &token_a, &wallet_id, &dest, -5)],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &neg_ctx,
        )
        .is_err());

    // 5c. Bypass attempts via transfer_from and burn -> REJECTED
    let transfer_from_ctx = SVec::from_array(
        &env,
        [Context::Contract(ContractContext {
            contract: token_a.clone(),
            fn_name: Symbol::new(&env, "transfer_from"),
            args: soroban_sdk::vec![
                &env,
                wallet_id.to_val(),
                dest.to_val(),
                dest.to_val(),
                100i128.into_val(&env)
            ],
        })],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &transfer_from_ctx,
        )
        .is_err());

    let burn_ctx = SVec::from_array(
        &env,
        [Context::Contract(ContractContext {
            contract: token_a.clone(),
            fn_name: symbol_short!("burn"),
            args: soroban_sdk::vec![&env, wallet_id.to_val(), 100i128.into_val(&env)],
        })],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &burn_ctx,
        )
        .is_err());

    // 6. Enable allow-list allowing only token_a -> token_b is BLOCKED inside __check_auth
    policy_client.set_allow_list_enabled(&wallet_id, &true);
    policy_client.set_allow_list(&wallet_id, &token_a, &true);

    let ctx_b = SVec::from_array(
        &env,
        [transfer_context(&env, &token_b, &wallet_id, &dest, 50)],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &ctx_b,
        )
        .is_err());

    // Self-management & PolicyModule calls remain allowed even when allow-list is enabled
    let policy_mgmt_ctx = SVec::from_array(
        &env,
        [Context::Contract(ContractContext {
            contract: policy_id.clone(),
            fn_name: Symbol::new(&env, "set_allow_list_enabled"),
            args: soroban_sdk::vec![&env, wallet_id.to_val(), false.into_val(&env)],
        })],
    );
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.clone().into_val(&env),
            &policy_mgmt_ctx,
        )
        .is_ok());

    // 7. Advance time past window -> token_a works again
    env.ledger().with_mut(|li| {
        li.timestamp += 3601;
    });
    assert!(env
        .try_invoke_contract_check_auth::<ContractError>(
            &wallet_id,
            &payload_bn,
            sig.into_val(&env),
            &ctx1,
        )
        .is_ok());
}

#[test]
fn test_cross_contract_recovery_grants_new_passkey_auth() {
    let env = Env::default();
    env.mock_all_auths();

    let policy_id = env.register(PolicyContract, ());
    let policy_client = PolicyContractClient::new(&env, &policy_id);
    policy_client.init(&Address::generate(&env));

    let wallet_id = env.register(WalletContract, ());
    let wallet_client = WalletContractClient::new(&env, &wallet_id);

    let old_key = SigningKey::from_bytes(&[0x11u8; 32].into()).unwrap();
    let old_cred = Bytes::from_slice(&env, b"old-passkey");
    wallet_client.init(
        &old_cred,
        &Bytes::from_slice(
            &env,
            old_key.verifying_key().to_encoded_point(false).as_bytes(),
        ),
        &Some(policy_id.clone()),
    );

    let g1 = Address::generate(&env);
    let g2 = Address::generate(&env);
    policy_client.add_guardian(&wallet_id, &g1);
    policy_client.add_guardian(&wallet_id, &g2);
    policy_client.set_recovery_threshold(&wallet_id, &2);
    policy_client.set_recovery_timelock(&wallet_id, &60);

    let new_key = SigningKey::from_bytes(&[0x99u8; 32].into()).unwrap();
    let new_cred = Bytes::from_slice(&env, b"recovered-passkey");
    let new_pk = Bytes::from_slice(
        &env,
        new_key.verifying_key().to_encoded_point(false).as_bytes(),
    );

    let prop_id = policy_client.propose_recovery(&wallet_id, &g1, &new_cred, &new_pk);
    policy_client.approve_recovery(&wallet_id, &g2, &prop_id);

    env.ledger().with_mut(|li| {
        li.timestamp += 61;
    });

    policy_client.execute_recovery(&wallet_id, &prop_id);

    // Double execution rejected
    assert!(policy_client
        .try_execute_recovery(&wallet_id, &prop_id)
        .is_err());

    // Recovered passkey can now authenticate via __check_auth
    let payload = [0x33u8; 32];
    let sig = sign_payload_webauthn(&env, &new_key, &new_cred, &payload, 0x05, "webauthn.get");
    let res = env.try_invoke_contract_check_auth::<ContractError>(
        &wallet_id,
        &BytesN::from_array(&env, &payload),
        sig.into_val(&env),
        &SVec::new(&env),
    );
    assert!(res.is_ok(), "recovered passkey must verify: {:?}", res);
}
