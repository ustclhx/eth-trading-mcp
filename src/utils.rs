use anyhow::{anyhow, Result};
use ethers::types::{Address, U256};
use rust_decimal::Decimal;
use std::str::FromStr;

/// Parse a string into an Ethereum address (EIP-55 checksum tolerant).
pub fn parse_addr(input: &str) -> Result<Address> {
    let normalized = input.trim();
    if normalized.is_empty() {
        return Err(anyhow!("empty address string"));
    }

    let addr = Address::from_str(normalized)
        .map_err(|_| anyhow!("invalid address format: {}", normalized))?;
    Ok(addr)
}

/// Convert a human-readable decimal amount (e.g. `1.5` ETH)
/// into a raw on-chain integer (U256), scaled by token `decimals`.
pub fn to_wei(amount: Decimal, decimals: u8) -> Result<U256> {
    if amount.is_sign_negative() {
        return Err(anyhow!("amount cannot be negative"));
    }

    // Multiply by 10^decimals
    let factor = Decimal::from(10u64.pow(decimals as u32));
    let scaled = amount * factor;

    // Convert Decimal → string → U256
    let s = scaled.trunc().to_string(); // drop any fractional part
    let wei = U256::from_dec_str(&s)
        .map_err(|_| anyhow!("failed to convert Decimal '{}' to U256", s))?;
    Ok(wei)
}

/// Convert a raw on-chain integer (U256, e.g. Wei)
/// back into a human-readable decimal, using the given token `decimals`.
pub fn from_wei(value: U256, decimals: u8) -> Result<Decimal> {
    let factor = Decimal::from(10u64.pow(decimals as u32));
    let s = value.to_string(); // U256 → decimal string
    let base = Decimal::from_str(&s)
        .map_err(|_| anyhow!("failed to parse U256 value '{}' to Decimal", s))?;
    Ok(base / factor)
}
