use soroban_sdk::{contracttype, Address, Bytes, Env};

pub(crate) const DAY_IN_LEDGERS: u32 = 17280; // ~5 seconds per ledger
pub(crate) const INSTANCE_BUMP_AMOUNT: u32 = 30 * DAY_IN_LEDGERS; // 30 days
pub(crate) const INSTANCE_LIFETIME_THRESHOLD: u32 = INSTANCE_BUMP_AMOUNT - DAY_IN_LEDGERS;

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Owner,
    SpendLimit(Address, Address),   // (wallet, token) -> SpendLimit
    SessionKey(Address, Bytes),     // (wallet, session_id) -> SessionKey
    AllowList(Address, Address),    // (wallet, target) -> bool
    AllowListEnabled(Address),      // wallet -> bool
    Guardian(Address, Address),     // (wallet, guardian) -> bool
    GuardianList(Address),          // wallet -> Vec<Address>
    RecoveryThreshold(Address),     // wallet -> u32
    RecoveryProposal(Address, u64), // (wallet, proposal_id) -> RecoveryProposal
    ProposalCounter(Address),       // wallet -> u64
    RecoveryTimelock(Address),      // wallet -> u64
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpendLimit {
    pub amount: i128,
    pub window_secs: u64,
    pub current_accumulated: i128,
    pub current_window_start: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionKey {
    pub public_key: Bytes, // secp256r1 uncompressed public key (65 bytes)
    pub scope: soroban_sdk::Vec<Address>,
    pub expiry: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoveryProposal {
    pub new_credential_id: Bytes,
    pub new_public_key: Bytes,
    pub approvals: soroban_sdk::Vec<Address>,
    pub status: ProposalStatus,
    pub execute_after: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProposalStatus {
    Active,
    Executed,
    Cancelled,
}

pub fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_LIFETIME_THRESHOLD, INSTANCE_BUMP_AMOUNT);
}

pub fn extend_persistent_ttl(env: &Env, key: &DataKey) {
    if env.storage().persistent().has(key) {
        env.storage().persistent().extend_ttl(
            key,
            INSTANCE_LIFETIME_THRESHOLD,
            INSTANCE_BUMP_AMOUNT,
        );
    }
}
