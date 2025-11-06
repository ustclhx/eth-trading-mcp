use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct BalanceRequest { pub address: String, pub token: Option<String> }

#[derive(Debug, Serialize)]
pub struct BalanceResponse { pub symbol: String, pub decimals: u8, pub amount: Decimal }
impl BalanceResponse {
    pub fn from_eth(wei: ethers::types::U256) -> Self { /* ... */ unimplemented!() }
    pub fn from_erc20(raw: ethers::types::U256, dec: u8) -> Self { /* ... */ unimplemented!() }
}

#[derive(Debug, Deserialize)]
pub struct PriceRequest { pub token: String, pub vs: Option<String>, pub fee: Option<u32> }

#[derive(Debug, Serialize)]
pub struct PriceResponse { pub token: String, pub vs: String, pub price: Decimal }

#[derive(Debug, Deserialize)]
pub struct SwapRequest {
    pub from_token: String,
    pub to_token: String,
    pub amount: String,
    pub slippage_bps: u32,
    pub use_v3: bool,
    pub v3_fee: Option<u32>,
    pub recipient: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SwapSimulation {
    pub router: String,
    pub method: String,
    pub estimated_output: String,
    pub gas_estimate: u128,
    pub gas_price_wei: String,
    pub route_hint: Option<String>,
}

