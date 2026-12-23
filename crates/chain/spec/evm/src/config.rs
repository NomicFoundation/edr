//! Configuration types for the EVM.

use edr_chain_spec::EvmSpecId;

use crate::CfgEnv;

/// Configuration options for the EVM.
#[derive(Clone, Debug)]
pub struct EvmConfig {
    /// Chain ID of the EVM. Used in CHAINID opcode and transaction's chain ID
    /// check.
    ///
    /// Chain ID was introduced in EIP-155.
    pub chain_id: u64,
    /// Whether to skip checking that the sender's balance covers the
    /// transaction's value and gas.
    pub disable_balance_check: bool,
    /// Whether to disable REVM's enforcement of the block gas limit.
    ///
    /// By default, it is set to `false`.
    pub disable_block_gas_limit: bool,
    /// EIP-3607 rejects transactions from senders with deployed code
    ///
    /// In development, it can be desirable to simulate calls from contracts,
    /// which this setting allows.
    ///
    /// By default, it is set to `false`.
    pub disable_eip3607: bool,
    /// Whether to skip checking the transaction's nonce against the sender's.
    pub disable_nonce_check: bool,
    /// Contract code size limit override.
    ///
    /// If None, the limit will be determined by the hardfork (EIP-170 or
    /// EIP-7954) at runtime. If Some, this specific limit will be used
    /// regardless of hardfork.
    pub limit_contract_code_size: Option<usize>,
    /// Configures the maximum gas a transaction may spend on execution.
    ///
    /// If `None`, default value defined by spec will be used.
    ///
    /// Introduced in [EIP-7825: Transaction Gas Limit Cap](https://eips.ethereum.org/EIPS/eip-7825).
    pub transaction_execution_gas_bound: Option<u64>,
}

impl EvmConfig {
    /// Creates a new EVM configuration with the specified chain ID.
    ///
    /// Does not disable EIP-3607 and does not set a contract code size limit.
    pub fn with_chain_id(chain_id: u64) -> Self {
        Self {
            chain_id,
            disable_balance_check: false,
            disable_block_gas_limit: false,
            disable_eip3607: false,
            disable_nonce_check: false,
            limit_contract_code_size: None,
            transaction_execution_gas_bound: None,
        }
    }

    /// Converts the EVM configuration into a `CfgEnv` for the specified
    /// hardfork.
    pub fn to_cfg_env<HardforkT: Clone + Into<EvmSpecId>>(
        &self,
        hardfork: HardforkT,
    ) -> CfgEnv<HardforkT> {
        let mut cfg_env = CfgEnv::new_with_spec(hardfork);
        cfg_env.chain_id = self.chain_id;
        cfg_env.disable_balance_check = self.disable_balance_check;
        cfg_env.disable_block_gas_limit = self.disable_block_gas_limit;
        cfg_env.disable_eip3607 = self.disable_eip3607;
        cfg_env.disable_nonce_check = self.disable_nonce_check;
        cfg_env.limit_contract_code_size = self.limit_contract_code_size;
        cfg_env.tx_gas_limit_cap = self.transaction_execution_gas_bound;

        cfg_env
    }
}
