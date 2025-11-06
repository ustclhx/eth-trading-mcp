use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use ethers::prelude::*;
use ethers::providers::{Http, Provider};
use ethers::types::{Address, U256};

abigen!(
    ERC20Minimal,
    r#"[
        function decimals() external view returns (uint8)
        function symbol() external view returns (string)
        function balanceOf(address account) external view returns (uint256)
    ]"#,
);

/// Build a basic HTTP Provider with a short polling interval.
pub fn make_http_provider(rpc_url: &str) -> Result<Arc<Provider<Http>>> {
    let provider = Provider::<Http>::try_from(rpc_url.to_string())
        .with_context(|| format!("failed to build Provider from url: {rpc_url}"))?
        .interval(Duration::from_millis(200));
    Ok(Arc::new(provider))
}

/// Build a Provider automatically from the `ETH_RPC_URL` environment variable.
pub fn make_http_provider_from_env() -> Result<Arc<Provider<Http>>> {
    let url = std::env::var("ETH_RPC_URL").context("missing ETH_RPC_URL")?;
    make_http_provider(&url)
}

/// Query an ETH balance for a given address (returns raw Wei as `U256`).
pub async fn eth_balance(provider: &Arc<Provider<Http>>, addr: &Address) -> Result<U256> {
    let bal = provider
        .get_balance(*addr, None)
        .await
        .with_context(|| format!("eth_getBalance failed for {addr:?}"))?;
    Ok(bal)
}

/// Query the balance of an ERC-20 token for a specific wallet address.
/// Returns the raw integer (unscaled, before dividing by `decimals`).
pub async fn erc20_balance(
    provider: &Arc<Provider<Http>>,
    token: &Address,
    owner: &Address,
) -> Result<U256> {
    let c = ERC20Minimal::new(*token, provider.clone());
    let bal = c
        .balance_of(*owner)
        .call()
        .await
        .with_context(|| format!("balanceOf failed for token={token:?} owner={owner:?}"))?;
    Ok(bal)
}

/// Fetch the token’s number of decimals.
pub async fn erc20_decimals(provider: &Arc<Provider<Http>>, token: &Address) -> Result<u8> {
    let c = ERC20Minimal::new(*token, provider.clone());
    let d = c
        .decimals()
        .call()
        .await
        .with_context(|| format!("decimals() failed for token={token:?}"))?;
    Ok(d)
}

/// Fetch the token symbol (e.g. `"USDC"`).
pub async fn erc20_symbol(provider: &Arc<Provider<Http>>, token: &Address) -> Result<String> {
    let c = ERC20Minimal::new(*token, provider.clone());
    let s = c
        .symbol()
        .call()
        .await
        .with_context(|| format!("symbol() failed for token={token:?}"))?;
    Ok(s)
}

/// Retrieve the current suggested gas price (in Wei).
pub async fn gas_price_wei(provider: &Arc<Provider<Http>>) -> Result<U256> {
    let g = provider
        .get_gas_price()
        .await
        .context("eth_gasPrice failed")?;
    Ok(g)
}

