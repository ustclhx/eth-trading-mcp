use anyhow::{anyhow, Result};
use ethers::contract::abigen;
use ethers::providers::{Http, Provider};
use ethers::types::{Address, Bytes, U256};
use std::sync::Arc;

//
// ─────────────────────────────────────────────────────────────
//  Uniswap V3 QuoterV2 bytes-path ABI
// ─────────────────────────────────────────────────────────────
//
abigen!(
    IQuoterV2,
    r#"[{
      "inputs":[
        {"internalType":"bytes","name":"path","type":"bytes"},
        {"internalType":"uint256","name":"amountIn","type":"uint256"}
      ],
      "name":"quoteExactInput",
      "outputs":[
        {"internalType":"uint256","name":"amountOut","type":"uint256"},
        {"internalType":"uint160","name":"sqrtPriceX96After","type":"uint160"},
        {"internalType":"uint32","name":"initializedTicksCrossed","type":"uint32"},
        {"internalType":"uint256","name":"gasEstimate","type":"uint256"}
      ],
      "stateMutability":"nonpayable",
      "type":"function"
    }]"#
);

//
// ─────────────────────────────────────────────────────────────
//  Path builder helpers
// ─────────────────────────────────────────────────────────────
//

/// Build a single-hop path: tokenIn(20B) | fee(uint24, 3B) | tokenOut(20B)
pub fn encode_v3_path_single(token_in: Address, fee: u32, token_out: Address) -> Bytes {
    let mut v = Vec::with_capacity(43);
    v.extend_from_slice(token_in.as_bytes());
    let be = fee.to_be_bytes(); // u32 → [b0 b1 b2 b3]
    v.extend_from_slice(&be[1..4]); // take high 3 bytes = uint24
    v.extend_from_slice(token_out.as_bytes());
    v.into()
}

/// Multi-hop path builder: in0|fee0|mid1|fee1|out1|...
pub fn encode_v3_path(hops: &[(Address, u32, Address)]) -> Bytes {
    assert!(!hops.is_empty(), "empty hops");
    let mut v: Vec<u8> = Vec::new();
    for (i, (tin, fee, tout)) in hops.iter().enumerate() {
        if i == 0 {
            v.extend_from_slice(tin.as_bytes());
        }
        let be = fee.to_be_bytes();
        v.extend_from_slice(&be[1..4]);
        v.extend_from_slice(tout.as_bytes());
    }
    v.into()
}

//
// ─────────────────────────────────────────────────────────────
//  Main quoting API
// ─────────────────────────────────────────────────────────────
//

/// Quote amountOut via Uniswap V3 QuoterV2 (bytes-path overload)
pub async fn quote_v3_exact_input_amount_bytes_path(
    provider: &Arc<Provider<Http>>,
    quoter_v2: Address,
    hops: &[(Address, u32, Address)],
    amount_in: U256,
) -> Result<U256> {
    if hops.is_empty() {
        return Err(anyhow!("empty hops"));
    }

    let path = encode_v3_path(hops);
    let q = IQuoterV2::new(quoter_v2, provider.clone());

    let mut call = q.quote_exact_input(path, amount_in);
    call.tx.set_gas(U256::from(10_000_000u64)); // explicit gas avoids underestimation

    let res: std::result::Result<(U256, U256, u32, U256), _> = call.call().await;
    match res {
        Ok((amount_out, _, _, _)) => Ok(amount_out),
        Err(e) => Err(anyhow!("QuoterV2 quoteExactInput(bytes) failed: {e}")),
    }
}

