use std::{str::FromStr, sync::Arc};

use anyhow::{anyhow, Context, Result};
use ethers::prelude::*;
use ethers::providers::{Http, Provider};
use ethers::types::{Address, U256, I256};
use rust_decimal::{Decimal, prelude::FromPrimitive};
use bigdecimal::BigDecimal;
use num_bigint::BigInt;
use num_traits::ToPrimitive;


use crate::eth::erc20_decimals;

// ----------------------- Chainlink Aggregator (minimal) --------------------
abigen!(
    ChainlinkAggregatorV3,
    r#"[
        function decimals() external view returns (uint8)
        function latestRoundData() external view returns (uint80 roundId, int256 answer, uint256 startedAt, uint256 updatedAt, uint80 answeredInRound)
    ]"#,
);

// -------------------- Uniswap V3 Factory (minimal) -------------------------
abigen!(
    UniswapV3Factory,
    r#"[
        function getPool(address tokenA, address tokenB, uint24 fee) external view returns (address pool)
    ]"#,
);

// -------------------- Uniswap V3 Pool (minimal) ----------------------------
abigen!(
    UniswapV3Pool,
    r#"[
        function token0() external view returns (address)
        function token1() external view returns (address)
        function slot0() external view returns (uint160 sqrtPriceX96, int24 tick, uint16 observationIndex, uint16 observationCardinality, uint16 observationCardinalityNext, uint8 feeProtocol, bool unlocked)
    ]"#,
);

/// Convert a U256 integer to Decimal via string round-trip (lossless for integers).
fn u256_to_bigdecimal(v: U256) -> BigDecimal {
    // U256 → decimal string → BigDecimal (safe for arbitrarily large integers)
    BigDecimal::from_str(&v.to_string()).expect("BigDecimal parse from U256")
}

fn two_pow_192_bigdecimal() -> BigDecimal {
    // Build 2^192 via U256 bit-shift, then convert once to BigDecimal
    let val = U256::from(1u128) << 192;
    BigDecimal::from_str(&val.to_string()).expect("BigDecimal parse for 2^192")
}

fn pow10_big(n: u32) -> BigDecimal {
    // 10^n as BigDecimal using BigInt pow (no u64::pow limit)
    let ten = BigInt::from(10u8);
    BigDecimal::new(ten.pow(n), 0)
}

/// ------------------------------ Chainlink ----------------------------------

/// Read ETH/USD from Chainlink AggregatorV3 (already scaled by aggregator decimals).
pub async fn chainlink_eth_usd(
    provider: &Arc<Provider<Http>>,
    eth_usd_aggregator: &Address,
) -> Result<Decimal> {
    let agg = ChainlinkAggregatorV3::new(*eth_usd_aggregator, provider.clone());

    let dec = agg
        .decimals()
        .call()
        .await
        .context("chainlink: decimals() failed")?;

    let data = agg
        .latest_round_data()
        .call()
        .await
        .context("chainlink: latestRoundData() failed")?;

    let answer = data.1; // int256 price
    if answer <= I256::zero() {
        return Err(anyhow!("chainlink returned non-positive answer: {}", answer));
    }

    // Scale by aggregator decimals. Example: dec=8 => 1e8 scaling.
    let scaled = Decimal::from_i128_with_scale(
        answer
            .try_into()
            .map_err(|_| anyhow!("chainlink: answer does not fit in i128"))?,
        dec as u32,
    );
    Ok(scaled)
}

/// ------------------------------ Uniswap V3 ---------------------------------

/// Resolve a V3 pool address for (tokenA, tokenB, fee).
/// tokenA/tokenB order here is arbitrary — factory ensures canonical token0/token1.
async fn v3_get_pool(
    provider: &Arc<Provider<Http>>,
    factory: &Address,
    token_a: &Address,
    token_b: &Address,
    fee: u32, // 500 / 3000 / 10000 (basis points)
) -> Result<Address> {
    let f = UniswapV3Factory::new(*factory, provider.clone());
    let pool_addr: Address = f
        .get_pool(*token_a, *token_b, fee as u32)
        .call()
        .await
        .context("uniswap: getPool failed")?;

    if pool_addr == Address::zero() {
        return Err(anyhow!(
            "uniswap: no V3 pool for tokenA={:?}, tokenB={:?}, fee={}",
            token_a,
            token_b,
            fee
        ));
    }
    Ok(pool_addr)
}

/// Compute **ETH per 1 token** from a Uniswap V3 pool containing (token, WETH).
///
/// Theory:
///   slot0.sqrtPriceX96 encodes sqrt(price1/price0) in Q96.96 fixed-point,
///   so: price1/price0 = (sqrtPriceX96^2) / 2^192 (before decimals adjustment).
///
/// After reading token0/token1 and slot0:
///   1) Derive raw price = (sqrt^2)/2^192.
///   2) Adjust for token decimals: multiply by 10^(dec1 - dec0).
///   3) If (token0, token1) == (token, WETH), result is WETH per token  (ETH/token)  
///      If (token0, token1) == (WETH, token), result is token per WETH  => invert to ETH/token.
/// Compose **USD per token** = (ETH per token) × (USD per ETH).
/// Chainlink returns USD/ETH; Uniswap provides ETH/token; multiply to get USD/token.
pub async fn univ3_eth_per_token(
    provider: &Arc<Provider<Http>>,
    factory: &Address,
    token: &Address,
    weth: &Address,
    fee: u32,
) -> Result<Decimal> {
    // 0) Resolve pool and build contract
    let pool_addr = v3_get_pool(provider, factory, token, weth, fee).await?;
    let pool = UniswapV3Pool::new(pool_addr, provider.clone());

    // 1) Identify sides & read slot0  (note: abigen generates snake_case for numbered funcs)
    let t0: Address = pool.token_0().call().await.context("uniswap: token0() failed")?;
    let t1: Address = pool.token_1().call().await.context("uniswap: token1() failed")?;
    let (sqrt_price_x96, _tick, ..) =
        pool.slot_0().call().await.context("uniswap: slot0() failed")?;

    // 2) price1/price0 = (sqrtPriceX96^2) / 2^192   (no decimals adjustment yet)
    let sqrt_bd = u256_to_bigdecimal(U256::from(sqrt_price_x96));
    let numerator = &sqrt_bd * &sqrt_bd;
    let denom = two_pow_192_bigdecimal();
    let mut price1_per_0 = &numerator / &denom; // BigDecimal

    // 3) Apply decimals: × 10^(dec1 - dec0)
    let dec0 = erc20_decimals(provider, &t0)
        .await
        .context("uniswap: decimals(token0) failed")?;
    let dec1 = erc20_decimals(provider, &t1)
        .await
        .context("uniswap: decimals(token1) failed")?;

    let adj = pow10_big(dec0 as u32) / pow10_big(dec1 as u32);
    price1_per_0 = price1_per_0 * adj;

    // 4) Map to ETH per token (canonical direction)
    let eth_per_token_big = if t0 == *token && t1 == *weth {
        // price1_per_0 == WETH per 1 token
        price1_per_0
    } else if t0 == *weth && t1 == *token {
        // price1_per_0 == token per 1 WETH  => invert
        BigDecimal::from(1u8) / price1_per_0
    } else {
        return Err(anyhow!(
            "uniswap: pool tokens are neither (token,weth) nor (weth,token): token0={:?}, token1={:?}",
            t0, t1
        ));
    };

    // 5) BigDecimal → rust_decimal::Decimal  (via f64; sufficient for price display & checks)
    let f = eth_per_token_big
        .to_f64()
        .ok_or_else(|| anyhow!("failed to convert BigDecimal to f64"))?;
    let out = Decimal::from_f64(f).ok_or_else(|| anyhow!("failed to convert f64 to Decimal"))?;

    Ok(out)
}

/// Compose token/USD = (ETH/USD) * (ETH per token).
pub async fn token_usd_via_univ3_and_chainlink(
    provider: &Arc<Provider<Http>>,
    factory: &Address,
    token: &Address,
    weth: &Address,
    fee: u32,
    chainlink_eth_usd_agg: &Address,
) -> Result<Decimal> {
    let eth_per_token = univ3_eth_per_token(provider, factory, token, weth, fee).await?;
    let usd_per_eth = chainlink_eth_usd(provider, chainlink_eth_usd_agg).await?;
    Ok(eth_per_token * usd_per_eth)
}

/// Convenience wrapper: fetch price in either "ETH" or "USD".
/// - vs = "ETH" -> returns ETH per token (Uniswap V3)
/// - vs = "USD" -> returns USD per token (Uniswap V3 × Chainlink)
pub async fn token_price(
    provider: &Arc<Provider<Http>>,
    factory: &Address,
    token: &Address,
    weth: &Address,
    fee: u32,
    vs: &str, // "ETH" | "USD"
    chainlink_eth_usd_agg: Option<&Address>,
) -> Result<Decimal> {
    match vs {
        "ETH" => univ3_eth_per_token(provider, factory, token, weth, fee).await,
        "USD" => {
            let agg = chainlink_eth_usd_agg
                .ok_or_else(|| anyhow!("chainlink aggregator address required for USD pricing"))?;
            token_usd_via_univ3_and_chainlink(provider, factory, token, weth, fee, agg).await
        }
        other => Err(anyhow!("unsupported quote currency '{}'; use 'ETH' or 'USD'", other)),
    }
}

